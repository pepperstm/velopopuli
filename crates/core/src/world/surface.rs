//! What the route's road is like: what it is made of (tarmac, concrete, cobbles, gravel or
//! dirt) and how wide it is.
//!
//! OpenStreetMap records these in each road's `highway`, `surface`, `width` and `lanes` tags.
//! The vector tiles carry only a coarse road class, so the tags are asked of the Overpass API
//! for the roads along the route; where no answer is to be had, both are guessed from the
//! class (a track is gravel and narrow, a main road tarmac and wide).

use serde::{Deserialize, Serialize};

use crate::gpx::Route;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[repr(u8)]
pub enum Surface {
    #[default]
    Asphalt = 0,
    Concrete = 1,
    /// Setts, cobblestones and paving stones.
    Cobbles = 2,
    /// Gravel, compacted or loose, and other unpaved but made-up surfaces.
    Gravel = 3,
    /// Earth, grass, mud and sand; also the track drawn where the route leaves the mapped roads.
    Dirt = 4,
}

impl Surface {
    pub const ALL: [Surface; 5] = [Surface::Asphalt, Surface::Concrete, Surface::Cobbles, Surface::Gravel, Surface::Dirt];

    /// From an OpenStreetMap `surface` value; `None` for values that say nothing useful.
    pub fn from_osm(value: &str) -> Option<Surface> {
        Some(match value.split(';').next().unwrap_or("").trim() {
            "asphalt" | "paved" | "chipseal" | "metal" | "wood" | "rubber" | "tartan" => Surface::Asphalt,
            "concrete" | "concrete:plates" | "concrete:lanes" => Surface::Concrete,
            "sett" | "cobblestone" | "unhewn_cobblestone" | "cobblestone:flattened" | "paving_stones" | "paving_stones:lanes" | "bricks" | "stone" | "grass_paver" => Surface::Cobbles,
            "compacted" | "fine_gravel" | "gravel" | "unpaved" | "pebblestone" | "rock" | "shells" => Surface::Gravel,
            "dirt" | "ground" | "earth" | "grass" | "mud" | "sand" | "soil" | "woodchips" | "snow" | "ice" => Surface::Dirt,
            _ => return None,
        })
    }

    /// How much harder the surface is to roll over than smooth tarmac, as a multiple of the
    /// rider's own rolling resistance (their tyres on tarmac), from #9. Typical road-tyre values:
    /// tarmac 0.004, concrete 0.005, compacted gravel 0.008–0.012, setts 0.012–0.020,
    /// firm earth and grass 0.012–0.020.
    pub fn rolling_factor(self) -> f64 {
        match self {
            Surface::Asphalt => 1.0,
            Surface::Concrete => 1.25,
            Surface::Gravel => 2.5,
            Surface::Cobbles => 3.5,
            Surface::Dirt => 3.5,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Surface::Asphalt => "asphalt",
            Surface::Concrete => "concrete",
            Surface::Cobbles => "cobbles",
            Surface::Gravel => "gravel",
            Surface::Dirt => "dirt",
        }
    }
}

/// A stretch of the route on a trail rather than a road: an unpaved path, bridleway or footway,
/// steps, anything graded for mountain bikes, or the route's own track off the mapped network. Trails are narrow,
/// have no race barriers, and roll heavier the harder they are graded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Trail {
    /// Mountain-bike difficulty on OpenStreetMap's `mtb:scale`, S0 (easy) to S6, if known.
    pub grade: Option<u8>,
    /// The grade is estimated from a walking trail's hiking grade (or from steps), not mapped.
    #[serde(default)]
    pub estimated: bool,
}

impl Trail {
    /// How much harder than smooth tarmac a graded trail rolls, as a multiple of the rider's own
    /// rolling resistance: roots, rocks and steps cost more the higher the grade. `None` when
    /// ungraded, so the surface decides.
    pub fn rolling_factor(self) -> Option<f64> {
        self.grade.map(|g| match g {
            0 => 4.0,
            1 => 5.0,
            2 => 6.5,
            3 => 8.0,
            _ => 10.0,
        })
    }

    /// The fastest a graded trail is ridden, in m/s. Like the descent speed limit, it stands in
    /// for braking — here for roots, rocks, steps and tight turns — which the model can't see.
    pub fn max_speed(self) -> Option<f64> {
        self.grade.map(|g| {
            (match g {
                0 => 40.0,
                1 => 30.0,
                2 => 22.0,
                3 => 15.0,
                _ => 10.0,
            }) / 3.6
        })
    }

    /// "S2" for a graded trail, "~S2" for an estimated grade, "trail" otherwise.
    pub fn name(self) -> String {
        match (self.grade, self.estimated) {
            (Some(g), false) => format!("S{g}"),
            (Some(g), true) => format!("~S{g}"),
            (None, _) => "trail".to_string(),
        }
    }
}

/// The mountain-bike grade from `mtb:scale` ("2", "2+", "3-") or else `mtb:scale:imba` (0–4).
pub fn mtb_grade(scale: Option<&str>, imba: Option<&str>) -> Option<u8> {
    let first_digit = |v: &str, max: u32| v.trim().chars().next().and_then(|c| c.to_digit(10)).filter(|&d| d <= max).map(|d| d as u8);
    scale.and_then(|v| first_digit(v, 6)).or_else(|| imba.and_then(|v| first_digit(v, 4)))
}

/// A mountain-bike grade estimated from a walking trail's hiking grade (`sac_scale`). The scales
/// measure different things, but rough, steep, rocky paths are hard on either.
pub fn hiking_grade(sac_scale: Option<&str>) -> Option<u8> {
    Some(match sac_scale?.trim() {
        "hiking" => 0,
        "mountain_hiking" => 1,
        "demanding_mountain_hiking" => 2,
        "alpine_hiking" => 3,
        "demanding_alpine_hiking" | "difficult_alpine_hiking" => 4,
        _ => return None,
    })
}

/// Whether a mapped way is a trail: graded for mountain bikes; steps; a path or bridleway that
/// isn't paved (a tarmac shared path is ridden like a lane); or a footway that is plainly a
/// walking trail — unpaved by its tags, or with a hiking grade. (Most footways are town
/// pavements with no surface tagged, and stay roads.)
pub fn is_trail(highway: &str, surface: Option<Surface>, mtb: Option<u8>, hiking: Option<u8>) -> bool {
    let paved = matches!(surface, Some(Surface::Asphalt | Surface::Concrete | Surface::Cobbles));
    mtb.is_some()
        || match highway {
            "steps" => true,
            "path" | "bridleway" => !paved,
            "footway" => !paved && (matches!(surface, Some(Surface::Gravel | Surface::Dirt)) || hiking.is_some()),
            _ => false,
        }
}

/// The grade given to steps with none mapped: S2 is where the mountain-bike scale puts small steps.
pub const STEPS_GRADE: u8 = 2;

/// Width of a trail with no width mapped (singletrack), and the narrowest a trail is drawn.
pub const TRAIL_WIDTH: f64 = 1.5;
pub const TRAIL_MIN_WIDTH: f64 = 1.2;

/// A mapped road near the route and what its tags say, as `[lat, lon]` points.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MappedWay {
    /// The `highway` value: "primary", "residential", "track"…
    pub highway: String,
    #[serde(default)]
    pub surface: Option<Surface>,
    /// Carriageway width in metres, from `width` or else `lanes`.
    #[serde(default)]
    pub width: Option<f64>,
    /// Mountain-bike grade (`mtb:scale`), if mapped.
    #[serde(default)]
    pub mtb: Option<u8>,
    /// A mountain-bike grade estimated from the hiking grade (`sac_scale`), or for steps.
    #[serde(default)]
    pub hiking: Option<u8>,
    pub line: Vec<[f64; 2]>,
}

/// Version of what `MappedWay` holds, and of the boundaries asked for with them; caches from
/// older versions are fetched again.
pub const WAY_TAGS: u32 = 4;

/// Usual carriageway width in metres for an OpenStreetMap `highway` class.
pub fn highway_width(highway: &str) -> Option<f64> {
    Some(match highway {
        "motorway" | "trunk" => 7.5,
        "primary" => 7.0,
        "secondary" => 6.5,
        "tertiary" => 6.0,
        "motorway_link" | "trunk_link" | "primary_link" | "secondary_link" | "tertiary_link" => 4.5,
        "unclassified" | "residential" | "busway" => 5.0,
        "living_street" | "pedestrian" => 4.5,
        "service" => 3.5,
        "track" => 3.0,
        "cycleway" => 2.5,
        "path" | "footway" | "bridleway" | "steps" => 2.0,
        _ => return None,
    })
}

/// Whether a road of this OpenStreetMap `highway` class has a line painted down the middle.
pub fn highway_marked(highway: &str) -> bool {
    matches!(highway.trim_end_matches("_link"), "motorway" | "trunk" | "primary" | "secondary" | "tertiary")
}

/// How the route's road is drawn at each sample: `Surface as u8`, or `UNMARKED` for
/// tarmac without a centre line (anything smaller than a main road).
pub const UNMARKED: u8 = 5;
/// …or `TIMBER` for the planks of a log bridge on a trail.
pub const TIMBER: u8 = 6;
/// …or `SINGLETRACK` for a narrow earth trail: one worn line rather than a track's two ruts.
pub const SINGLETRACK: u8 = 7;
/// …or `FORD` for the stones of a ford's bed, under its water.
pub const FORD: u8 = 8;
/// …or `TRACK` for a velodrome's track: the côte d'azur, the measuring, sprinters' and stayers'
/// lines, painted with the inside of the track at the +offset edge (mirrored when ridden clockwise).
pub const TRACK: u8 = 9;
/// …or, in the Americas, tarmac with a broken yellow centre line (a two-way road),
pub const YELLOW: u8 = 10;
/// …a double solid yellow centre line (a two-way road in the country),
pub const DOUBLE_YELLOW: u8 = 11;
/// …one carriageway of a divided road: a yellow line along its left edge, a broken white lane line,
pub const ONEWAY_AMERICAS: u8 = 12;
/// …or the same with the other carriageway on the rider's right (a route drawn along the left-hand
/// carriageway), so the yellow line is along its right edge, still next to the median (#99 review).
pub const ONEWAY_AMERICAS_RIGHT: u8 = 13;
/// …or, where yellow means no overtaking (`paint.rs`), a solid yellow centre line,
pub const SOLID_YELLOW: u8 = 14;
/// …or, where the shoulders are yellow (Ireland, Israel), a broken white centre line and yellow
/// edge lines,
pub const YELLOW_SHOULDERS: u8 = 15;
/// …one carriageway of a divided road there: yellow along the outer edge (its right, away from
/// the median), white along the median, a broken white lane line,
pub const ONEWAY_SHOULDER: u8 = 16;
/// …or the same with the median on the rider's right, so the yellow is along its left edge.
pub const ONEWAY_SHOULDER_RIGHT: u8 = 17;
/// Earth trails narrower than this are singletrack; the off-map dirt track (3 m) is wider.
pub const SINGLETRACK_WIDTH: f64 = 2.5;

/// Width in metres from a `width` tag ("5", "5.5 m", "6m") or, failing that, a `lanes` tag.
pub fn tagged_width(width: Option<&str>, lanes: Option<&str>) -> Option<f64> {
    let metres = width.and_then(|w| w.trim().trim_end_matches('m').trim().replace(',', ".").parse::<f64>().ok()).filter(|w| (1.0..40.0).contains(w));
    let from_lanes = lanes.and_then(|l| l.trim().parse::<f64>().ok()).filter(|l| (1.0..=8.0).contains(l)).map(|l| l * 3.25 + 0.5);
    metres.or(from_lanes)
}

/// The narrowest and widest the route's road is drawn, whatever the map says.
pub const MIN_WIDTH: f64 = 2.4;
pub const MAX_WIDTH: f64 = 11.0;

/// Hedges, walls and fences are asked for this far either side of the route.
pub const BOUNDARY_RADIUS_M: f64 = 120.0;

/// The Overpass QL query for every road within `radius_m` of a stretch of the route, and every
/// hedge, wall and fence within `BOUNDARY_RADIUS_M` (read with [`parse_ways`] and
/// [`super::parse_boundaries`]).
pub fn way_query(route: &Route, from: usize, to: usize, radius_m: f64, spacing_m: f64) -> String {
    let stride = ((spacing_m / route.step).round() as usize).max(1);
    let mut line: Vec<String> = (from..to).step_by(stride).map(|i| format!("{:.5},{:.5}", route.lat[i], route.lon[i])).collect();
    line.push(format!("{:.5},{:.5}", route.lat[to - 1], route.lon[to - 1]));
    let line = line.join(",");
    format!("[out:json][timeout:25];(way[\"highway\"](around:{radius_m:.0},{line});way[\"barrier\"~\"^(hedge|hedge_bank|wall|fence)$\"](around:{BOUNDARY_RADIUS_M:.0},{line}););out tags geom;")
}

#[derive(Deserialize)]
pub(super) struct Reply {
    pub elements: Vec<Element>,
}

#[derive(Deserialize)]
pub(super) struct Element {
    #[serde(default)]
    pub tags: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub geometry: Vec<Point>,
}

#[derive(Deserialize)]
pub(super) struct Point {
    pub lat: f64,
    pub lon: f64,
}

/// Roads and their tags from an Overpass reply produced with `out tags geom`.
pub fn parse_ways(json: &str) -> Result<Vec<MappedWay>, String> {
    let reply: Reply = serde_json::from_str(json).map_err(|e| format!("Unexpected reply from the OpenStreetMap server: {e}"))?;
    Ok(reply
        .elements
        .into_iter()
        .filter(|e| e.geometry.len() >= 2)
        .filter_map(|e| {
            let tag = |k: &str| e.tags.get(k).map(String::as_str);
            Some(MappedWay {
                highway: tag("highway")?.to_string(),
                surface: tag("surface").and_then(Surface::from_osm),
                width: tagged_width(tag("width").or(tag("est_width")), tag("lanes")),
                mtb: mtb_grade(tag("mtb:scale"), tag("mtb:scale:imba")),
                hiking: hiking_grade(tag("sac_scale")).or((tag("highway") == Some("steps")).then_some(STEPS_GRADE)),
                line: e.geometry.iter().map(|p| [p.lat, p.lon]).collect(),
            })
        })
        .collect())
}

/// Evens out a width per sample: a median over `window` samples drops stray values, then a
/// running mean over the same span tapers the changes from one width to the next.
pub fn smooth_widths(widths: &mut [f64], window: usize) {
    let n = widths.len();
    let half = window / 2;
    if n == 0 || half == 0 {
        return;
    }
    let median: Vec<f64> = (0..n)
        .map(|i| {
            let mut w: Vec<f64> = widths[i.saturating_sub(half)..(i + half + 1).min(n)].to_vec();
            w.sort_by(f64::total_cmp);
            w[w.len() / 2]
        })
        .collect();
    let mut sum = vec![0.0; n + 1];
    for i in 0..n {
        sum[i + 1] = sum[i] + median[i];
    }
    for (i, w) in widths.iter_mut().enumerate() {
        let (a, b) = (i.saturating_sub(half), (i + half + 1).min(n));
        *w = (sum[b] - sum[a]) / (b - a) as f64;
    }
}

/// Stretches shorter than this are taken to be mapping noise (a patch at a junction,
/// a bridge deck tagged differently) and given the surface of the road either side.
pub const MIN_RUN_M: f64 = 30.0;

/// Merges runs of the same surface shorter than `min_samples` into what comes before them
/// (or, at the very start, after them).
pub fn tidy<T: Copy + PartialEq>(surfaces: &mut [T], min_samples: usize) {
    let n = surfaces.len();
    let mut i = 0;
    while i < n {
        let mut j = i;
        while j < n && surfaces[j] == surfaces[i] {
            j += 1;
        }
        if j - i < min_samples && n > j - i {
            let fill = if i > 0 { surfaces[i - 1] } else { surfaces[j.min(n - 1)] };
            surfaces[i..j].fill(fill);
        }
        i = j;
    }
}

/// `(first sample, one past the last, value)` for each stretch of one surface (or look).
pub fn runs<T: Copy + PartialEq>(surfaces: &[T]) -> Vec<(usize, usize, T)> {
    let mut out: Vec<(usize, usize, T)> = Vec::new();
    for (i, &s) in surfaces.iter().enumerate() {
        match out.last_mut() {
            Some(last) if last.2 == s => last.1 = i + 1,
            _ => out.push((i, i + 1, s)),
        }
    }
    out
}
