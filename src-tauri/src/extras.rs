//! Fetches and caches a route's extras: the real lamps, power lines, cycle lanes, median
//! barriers and water towers along it (`velopopuli_core::world::OpenData`, part 2 of #98).
//!
//! Two sources, each cached in the one store entry with its own date, so either can be fetched
//! again without the other:
//! - **OpenStreetMap**, through a second Overpass request kept apart from the road tags in
//!   `mapdata.rs`: in #98 the bigger combined query sometimes timed out on public servers, and
//!   losing the road tags to that would be worse than one more request.
//! - **Mapillary's map features** (street lamps and utility poles seen in its photos), only when
//!   the rider has street photos turned on with a token: riders who haven't opted in to photos
//!   make no Mapillary requests (#98).
//!
//! Never fails: offline, or with the servers down, a route just has fewer extras, and the
//! attempt is remembered so the next ride doesn't wait on a down server again that day.

use std::time::Duration;

use futures::stream::{self, StreamExt};
use serde::{Deserialize, Serialize};
use velopopuli_core::gpx::Route;
use velopopuli_core::world::{extras_query, parse_extras, parse_map_features, OpenData, Seen, SEEN_LAMP, SEEN_POLE};

use crate::now_ms;
use crate::store::Store;

/// The cache's version. Bump it whenever `OpenData`, `Seen` or what they mean changes, or old
/// caches will be read wrongly (HANDOFF.md, "Caches have versions").
const EXTRAS_FORMAT: u32 = 1;
/// Refreshed as often as the rest of the map (`mapdata.rs`, 180 days).
const MAX_AGE_MS: u64 = 180 * 86_400_000;
/// After a failed fetch, wait this long before trying that source again: the same rule as the
/// road tags (`SURFACE_RETRY_MS` in `mapdata.rs`).
const RETRY_MS: u64 = 86_400_000;
/// The route is asked of Overpass in stretches this long, traced every `SPACING_M`. Judgement
/// calls: shorter than the 20 km stretches for buildings, since the power line and water tower
/// reaches make each stretch's area large.
const STRETCH_M: f64 = 10_000.0;
const SPACING_M: f64 = 50.0;
/// Mapillary only answers for boxes under 0.01 square degrees (its API docs): the route is cut
/// into pieces this long, each padded by `MAPILLARY_PAD_DEG` (about 40 m, past the 30 m within
/// which lamps and poles are drawn). How many are asked at once, and how long it may all take:
/// judgement calls, as in `photos.rs`.
const MAPILLARY_PIECE_M: f64 = 1000.0;
const MAPILLARY_PAD_DEG: f64 = 0.0004;
const MAPILLARY_AT_ONCE: usize = 6;
const MAPILLARY_BUDGET: Duration = Duration::from_secs(30);

#[derive(Serialize, Deserialize, Default)]
struct Cached {
    format: u32,
    /// From Overpass, when it last answered.
    osm: Option<OpenData>,
    osm_fetched_at: u64,
    osm_tried_at: u64,
    /// From Mapillary, when it last answered.
    seen: Option<Seen>,
    seen_fetched_at: u64,
    seen_tried_at: u64,
}

/// Whether a source needs fetching: never had, or old, and not tried in the last `RETRY_MS`.
fn due(have: bool, fetched_at: u64, tried_at: u64) -> bool {
    let now = now_ms();
    (!have || now.saturating_sub(fetched_at) > MAX_AGE_MS) && now.saturating_sub(tried_at) > RETRY_MS
}

/// The extras along a route, from the cache where present and fresh, otherwise fetched.
/// `mapillary_token` is the rider's token when street photos are on, else `None`.
pub async fn load(http: &reqwest::Client, store: &Store, route_id: &str, route: &Route, mapillary_token: Option<&str>) -> OpenData {
    let name = format!("extras-{route_id}");
    let mut cached: Cached = store.get(&name).filter(|c: &Cached| c.format == EXTRAS_FORMAT).unwrap_or_default();
    cached.format = EXTRAS_FORMAT;
    let token = mapillary_token.map(str::trim).filter(|t| !t.is_empty());
    let need_osm = due(cached.osm.is_some(), cached.osm_fetched_at, cached.osm_tried_at);
    let need_seen = token.is_some() && due(cached.seen.is_some(), cached.seen_fetched_at, cached.seen_tried_at);

    let (osm, seen) = tokio::join!(
        async {
            if need_osm {
                Some(from_overpass(http, route).await)
            } else {
                None
            }
        },
        async {
            match token {
                Some(token) if need_seen => Some(from_mapillary(http, route, token).await),
                _ => None,
            }
        }
    );
    let now = now_ms();
    let changed = osm.is_some() || seen.is_some();
    match osm {
        Some(Ok(data)) => {
            crate::diag::event("map", format!("extras from OpenStreetMap: {}", data.counts()));
            (cached.osm, cached.osm_fetched_at, cached.osm_tried_at) = (Some(data), now, now);
        }
        Some(Err(why)) => {
            crate::diag::event("map", format!("extras unavailable from OpenStreetMap: {why}"));
            cached.osm_tried_at = now;
        }
        None => {}
    }
    match seen {
        Some(Ok(found)) => {
            crate::diag::event("map", format!("extras from Mapillary: {} lamps, {} poles", found.lamps.len(), found.poles.len()));
            (cached.seen, cached.seen_fetched_at, cached.seen_tried_at) = (Some(found), now, now);
        }
        Some(Err(why)) => {
            crate::diag::event("map", format!("extras unavailable from Mapillary: {why}"));
            cached.seen_tried_at = now;
        }
        None => {}
    }
    if changed {
        if let Err(e) = store.set(&name, &cached) {
            crate::diag::event("map", format!("caching extras failed: {e}"));
        }
    }
    let mut data = cached.osm.unwrap_or_default();
    // What Mapillary saw only while photos are on, even if it was fetched before.
    if let (Some(seen), Some(_)) = (&cached.seen, token) {
        data.add_seen(seen);
    }
    data
}

async fn from_overpass(http: &reqwest::Client, route: &Route) -> Result<OpenData, String> {
    let per_stretch = ((STRETCH_M / route.step) as usize).max(1);
    let queries: Vec<String> = (0..route.n).step_by(per_stretch).map(|from| extras_query(route, from, (from + per_stretch).min(route.n), SPACING_M)).collect();
    let replies = crate::mapdata::overpass_stretches(http, &queries).await?;
    let mut all = OpenData::default();
    for reply in replies {
        let part = parse_extras(&reply)?;
        all.power_lines.extend(part.power_lines);
        all.lamps.extend(part.lamps);
        all.poles.extend(part.poles);
        all.cycleways.extend(part.cycleways);
        all.jersey.extend(part.jersey);
        all.water_towers.extend(part.water_towers);
    }
    // Neighbouring stretches overlap: the same lamp or tower can come back from both.
    for list in [&mut all.lamps, &mut all.water_towers] {
        list.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
        list.dedup();
    }
    Ok(all)
}

/// Boxes `[west, south, east, north]` covering the route in `MAPILLARY_PIECE_M` pieces.
fn boxes(route: &Route) -> Vec<[f64; 4]> {
    let per_piece = ((MAPILLARY_PIECE_M / route.step) as usize).max(1);
    (0..route.n)
        .step_by(per_piece)
        .map(|a| {
            let b = (a + per_piece).min(route.n - 1);
            let (lat, lon) = (&route.lat[a..=b], &route.lon[a..=b]);
            let pad = MAPILLARY_PAD_DEG;
            [
                lon.iter().copied().fold(180.0, f64::min) - pad,
                lat.iter().copied().fold(90.0, f64::min) - pad,
                lon.iter().copied().fold(-180.0, f64::max) + pad,
                lat.iter().copied().fold(-90.0, f64::max) + pad,
            ]
        })
        .collect()
}

async fn fetch_box(http: &reqwest::Client, token: &str, b: [f64; 4]) -> Result<String, String> {
    let url = format!(
        "https://graph.mapillary.com/map_features?access_token={token}&fields=id,object_value,geometry&object_values={SEEN_LAMP},{SEEN_POLE}&bbox={:.6},{:.6},{:.6},{:.6}&limit=5000",
        b[0], b[1], b[2], b[3]
    );
    let res = http.get(&url).send().await.map_err(|e| e.to_string())?;
    if res.status() == reqwest::StatusCode::UNAUTHORIZED || res.status() == reqwest::StatusCode::FORBIDDEN {
        return Err("Mapillary refused the client token".into());
    }
    if !res.status().is_success() {
        return Err(format!("Mapillary answered {}", res.status()));
    }
    res.text().await.map_err(|e| e.to_string())
}

/// Every lamp and pole Mapillary has seen along the route. All or nothing: a route half
/// fetched would be cached as if it were whole.
async fn from_mapillary(http: &reqwest::Client, route: &Route, token: &str) -> Result<Seen, String> {
    let fetch = async {
        let replies: Vec<Result<String, String>> = stream::iter(boxes(route)).map(|b| fetch_box(http, token, b)).buffer_unordered(MAPILLARY_AT_ONCE).collect().await;
        let mut seen = Seen::default();
        for reply in replies {
            parse_map_features(&reply?, &mut seen)?;
        }
        Ok::<_, String>(seen)
    };
    tokio::time::timeout(MAPILLARY_BUDGET, fetch).await.map_err(|_| "Mapillary took too long".to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use velopopuli_core::gpx::{build_route, RawPoint, M_PER_DEG};

    #[test]
    fn mapillary_boxes_stay_under_its_size_limit_and_cover_the_route() {
        let pts: Vec<RawPoint> = (0..=1000).map(|i| RawPoint { lat: 45.0 + i as f64 * 10.0 / M_PER_DEG, lon: 7.0 + i as f64 * 5.0 / M_PER_DEG, ele: Some(100.0) }).collect();
        let route = build_route("diagonal", &pts).unwrap();
        let boxes = boxes(&route);
        assert!(boxes.iter().all(|b| (b[2] - b[0]) * (b[3] - b[1]) < 0.01), "every box under 0.01 square degrees");
        for i in (0..route.n).step_by(7) {
            assert!(boxes.iter().any(|b| (b[0]..=b[2]).contains(&route.lon[i]) && (b[1]..=b[3]).contains(&route.lat[i])), "sample {i} in a box");
        }
    }

    /// Needs the network: `cargo test -p velopopuli -- --ignored`. Checks the query against a
    /// real Overpass server, along Berlin's Unter den Linden, whose street lamps and cycle lanes
    /// are mapped.
    #[tokio::test]
    #[ignore]
    async fn overpass_answers_the_extras_query() {
        let http = reqwest::Client::builder().user_agent("VeloPopuli/0.4 (open-source indoor cycling app)").build().unwrap();
        let pts: Vec<RawPoint> = (0..=10).map(|i| RawPoint { lat: 52.5170 - i as f64 * 0.00007, lon: 13.3889 - i as f64 * 0.00112, ele: Some(35.0) }).collect();
        let route = build_route("unter den linden", &pts).unwrap();
        let found = from_overpass(&http, &route).await.unwrap();
        eprintln!("{}", found.counts());
        assert!(!found.lamps.is_empty() && !found.cycleways.is_empty(), "{}", found.counts());
    }

    #[test]
    fn a_source_is_fetched_when_missing_or_old_but_not_again_the_same_day() {
        let now = now_ms();
        assert!(due(false, 0, 0));
        assert!(!due(true, now, now));
        assert!(due(true, now - MAX_AGE_MS - 1, now - MAX_AGE_MS - 1));
        assert!(!due(false, 0, now - 1000), "tried an hour ago and failed: not again yet");
    }
}
