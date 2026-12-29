//! The real things along a route that the map tiles don't carry: power lines on their towers
//! and poles, street lamps, cycle lanes, concrete median barriers and water towers, from
//! OpenStreetMap (a second Overpass request, `extras_query`), and street lamps and utility poles
//! seen in Mapillary's photos (only when the rider has street photos turned on).
//!
//! Where they come from: part 2 of #98. vacagrande wrote the drawing side (#96), reading the
//! same things from a pack made by a separate Python script; here the app fetches them itself.
//! They are drawn on every route, since they come from the map: the made-up roadside props stay
//! for the tropics only, and give way to these where they meet (`roadside.rs`). The flow:
//! `src-tauri/src/extras.rs` fetches and caches an `OpenData`; `World::with_open_data` turns it
//! into an `OpenScene` in local metres before `with_roadside`; `World::barriers` stands the
//! lamps, supports, barriers and towers (`roadside::real_props`), the chunks hang the wires and
//! the scene lays the cycle lanes.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::CHUNK;
use crate::gpx::Route;

/// A power line as mapped: its points, and what holds the wires up at each.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct PowerLine {
    /// `"line"` (high voltage, on towers) or `"minor_line"` (on poles), as OSM's `power` tag.
    pub voltage_kind: String,
    /// `[lat, lon]` points.
    pub points: Vec<[f64; 2]>,
    /// Per point: `"tower"`, `"pole"` or `""` (a bend with nothing mapped).
    pub supports: Vec<String>,
}

/// A cycle lane or track, as a `[lat, lon]` line.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Cycleway {
    pub line: Vec<[f64; 2]>,
    /// `None` for a track of its own (`highway=cycleway`) beside the road. For a lane tagged on
    /// the road itself (`cycleway=lane`, `cycleway:right=track`…): which sides of that road,
    /// `[right, left]` as the way is drawn.
    pub on_road: Option<[bool; 2]>,
}

/// What the map (and Mapillary) has along a route beyond what the tiles bring. Every list may
/// be empty.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct OpenData {
    pub power_lines: Vec<PowerLine>,
    /// Street lamps, `[lat, lon]`.
    pub lamps: Vec<[f64; 2]>,
    /// Utility poles not on a mapped power line (seen by Mapillary), `[lat, lon]`.
    pub poles: Vec<[f64; 2]>,
    pub cycleways: Vec<Cycleway>,
    /// Concrete median barriers (`barrier=jersey_barrier`), as lines.
    pub jersey: Vec<Vec<[f64; 2]>>,
    pub water_towers: Vec<[f64; 2]>,
}

impl OpenData {
    pub fn is_empty(&self) -> bool {
        self == &OpenData::default()
    }

    /// How many of each, for the diagnostics log.
    pub fn counts(&self) -> String {
        format!(
            "{} power lines, {} lamps, {} poles, {} cycle lanes, {} median barriers, {} water towers",
            self.power_lines.len(),
            self.lamps.len(),
            self.poles.len(),
            self.cycleways.len(),
            self.jersey.len(),
            self.water_towers.len()
        )
    }

    /// Adds what Mapillary saw: its lamps where OpenStreetMap has none nearby, and its poles
    /// where no mapped power line stands. Detections are placed from photos, so only a few
    /// metres out; the reaches are judgement calls a little wider than that.
    pub fn add_seen(&mut self, seen: &Seen) {
        const SAME_LAMP_M: f64 = 8.0;
        const SAME_POLE_M: f64 = 10.0;
        let close = |a: &[f64; 2], b: &[f64; 2], m: f64| metres(a, b) < m;
        let mapped_lamps = self.lamps.clone();
        self.lamps.extend(seen.lamps.iter().filter(|p| !mapped_lamps.iter().any(|q| close(p, q, SAME_LAMP_M))));
        let supports: Vec<[f64; 2]> = self.power_lines.iter().flat_map(|l| l.points.iter().zip(&l.supports).filter(|(_, s)| !s.is_empty()).map(|(p, _)| *p)).collect();
        self.poles.extend(seen.poles.iter().filter(|p| !supports.iter().any(|q| close(p, q, SAME_POLE_M))));
    }
}

/// Roughly how many metres apart two `[lat, lon]` points are (fine for a few hundred metres).
fn metres(a: &[f64; 2], b: &[f64; 2]) -> f64 {
    let dy = (a[0] - b[0]) * crate::gpx::M_PER_DEG;
    let dx = (a[1] - b[1]) * crate::gpx::M_PER_DEG * a[0].to_radians().cos();
    dx.hypot(dy)
}

/// The Overpass query for the extras near the stretch `from..to` of the route, traced every
/// `spacing_m`. Each kind is asked within the distance it can be seen and matter at:
/// judgement calls, matched to the reaches `roadside::real_props` draws them within.
pub fn extras_query(route: &Route, from: usize, to: usize, spacing_m: f64) -> String {
    let stride = ((spacing_m / route.step).round() as usize).max(1);
    let mut line: Vec<String> = (from..to).step_by(stride).map(|i| format!("{:.5},{:.5}", route.lat[i], route.lon[i])).collect();
    line.push(format!("{:.5},{:.5}", route.lat[to - 1], route.lon[to - 1]));
    let line = line.join(",");
    let power = SUPPORT_REACH_M;
    let lamps = REAL_LAMP_REACH_M + 10.0;
    let water = WATER_TOWER_REACH_M;
    // Power lines with their nodes (`out body geom`), then the towers and poles among those nodes;
    // a lane tagged on a road (`cycleway`, `cycleway:left`, … = lane or track) is asked of roads
    // close enough to be the route's own.
    format!(
        "[out:json][timeout:25];\
         way[\"power\"~\"^(line|minor_line)$\"](around:{power:.0},{line})->.p;.p out body geom;\
         node(w.p)[\"power\"~\"^(tower|pole)$\"];out;\
         node[\"highway\"=\"street_lamp\"](around:{lamps:.0},{line});out;\
         way[\"highway\"=\"cycleway\"](around:25,{line});out tags geom;\
         way[\"highway\"][~\"^cycleway(:(left|right|both))?$\"~\"^(lane|track)$\"](around:15,{line});out tags geom;\
         way[\"barrier\"=\"jersey_barrier\"](around:{jersey:.0},{line});out geom;\
         nwr[\"man_made\"=\"water_tower\"](around:{water:.0},{line});out center;",
        jersey = MAPPED_JERSEY_REACH_M
    )
}

#[derive(Deserialize)]
struct Reply {
    elements: Vec<Element>,
}

#[derive(Deserialize)]
struct Element {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    id: u64,
    #[serde(default)]
    tags: HashMap<String, String>,
    lat: Option<f64>,
    lon: Option<f64>,
    center: Option<LatLon>,
    #[serde(default)]
    nodes: Vec<u64>,
    #[serde(default)]
    geometry: Vec<LatLon>,
}

#[derive(Deserialize)]
struct LatLon {
    lat: f64,
    lon: f64,
}

/// The value of tag `k` on `e`, or `""`.
fn tag<'a>(e: &'a Element, k: &str) -> &'a str {
    e.tags.get(k).map(String::as_str).unwrap_or("")
}

/// The extras in an Overpass reply to `extras_query`.
pub fn parse_extras(json: &str) -> Result<OpenData, String> {
    let reply: Reply = serde_json::from_str(json).map_err(|e| format!("Unexpected reply from the OpenStreetMap server: {e}"))?;
    // The towers and poles, by node id, to mark the power lines' points with.
    let supports: HashMap<u64, String> = reply.elements.iter().filter(|e| e.kind == "node" && matches!(tag(e, "power"), "tower" | "pole")).map(|e| (e.id, tag(e, "power").to_string())).collect();
    let line = |e: &Element| e.geometry.iter().map(|p| [p.lat, p.lon]).collect::<Vec<_>>();
    let mut out = OpenData::default();
    let mut seen: HashSet<(String, u64)> = HashSet::new();
    for e in &reply.elements {
        // Neighbouring stretches overlap, so the same element can come back twice.
        if e.id != 0 && !seen.insert((e.kind.clone(), e.id)) {
            continue;
        }
        let point = e.lat.zip(e.lon).or(e.center.as_ref().map(|c| (c.lat, c.lon))).map(|(lat, lon)| [lat, lon]);
        match e.kind.as_str() {
            "way" if matches!(tag(e, "power"), "line" | "minor_line") && e.geometry.len() >= 2 => {
                let supports = e.nodes.iter().map(|id| supports.get(id).cloned().unwrap_or_default()).chain(std::iter::repeat(String::new())).take(e.geometry.len()).collect();
                out.power_lines.push(PowerLine { voltage_kind: tag(e, "power").to_string(), points: line(e), supports });
            }
            "way" if tag(e, "highway") == "cycleway" && e.geometry.len() >= 2 => out.cycleways.push(Cycleway { line: line(e), on_road: None }),
            "way" if !tag(e, "highway").is_empty() && e.geometry.len() >= 2 => {
                let lane = |k: &str| matches!(tag(e, k), "lane" | "track");
                let both = lane("cycleway") || lane("cycleway:both");
                let sides = [both || lane("cycleway:right"), both || lane("cycleway:left")];
                if sides[0] || sides[1] {
                    out.cycleways.push(Cycleway { line: line(e), on_road: Some(sides) });
                }
            }
            "way" if tag(e, "barrier") == "jersey_barrier" && e.geometry.len() >= 2 => out.jersey.push(line(e)),
            _ if tag(e, "man_made") == "water_tower" => out.water_towers.extend(point),
            "node" if tag(e, "highway") == "street_lamp" => out.lamps.extend(point),
            _ => {}
        }
    }
    Ok(out)
}

/// Street lamps and utility poles seen in Mapillary's photos, `[lat, lon]`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Seen {
    pub lamps: Vec<[f64; 2]>,
    pub poles: Vec<[f64; 2]>,
}

/// Mapillary's names for the two kinds of map feature asked for (its point feature list).
pub const SEEN_LAMP: &str = "object--street-light";
pub const SEEN_POLE: &str = "object--support--utility-pole";

#[derive(Deserialize)]
struct FeatureReply {
    #[serde(default)]
    data: Vec<Feature>,
}

#[derive(Deserialize)]
struct Feature {
    #[serde(default)]
    object_value: String,
    geometry: Option<GeoPoint>,
}

#[derive(Deserialize)]
struct GeoPoint {
    /// GeoJSON order: `[lon, lat]`.
    coordinates: [f64; 2],
}

/// Adds the lamps and poles in a reply from Mapillary's `map_features` search to `seen`.
pub fn parse_map_features(json: &str, seen: &mut Seen) -> Result<(), String> {
    let reply: FeatureReply = serde_json::from_str(json).map_err(|e| format!("Unexpected reply from Mapillary: {e}"))?;
    for f in reply.data {
        let Some(g) = f.geometry else { continue };
        let at = [g.coordinates[1], g.coordinates[0]];
        match f.object_value.as_str() {
            SEEN_LAMP => seen.lamps.push(at),
            SEEN_POLE => seen.poles.push(at),
            _ => {}
        }
    }
    Ok(())
}

/// A power line's support in local metres: a lattice tower or a pole, turned to the line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Support {
    pub at: (f64, f64),
    pub tower: bool,
    /// The line's direction here (radians, as a model's yaw: its z axis along the line).
    pub heading: f64,
    /// Close enough to the route to be drawn.
    pub near: bool,
    /// The route sample nearest it, when `near`.
    pub sample: usize,
}

/// The wires between two neighbouring supports of one line, as indices into `supports`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    pub a: usize,
    pub b: usize,
    pub tower: bool,
}

/// A point thing in local metres, with the route sample nearest it and how far away that is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub at: (f64, f64),
    pub sample: usize,
    pub dist: f64,
}

// The reaches below are judgement calls by vacagrande (#96), kept as they were: what can be
// made out from the road, without filling a ride with things no one would notice.

/// Power line supports are drawn within this of the route.
pub const SUPPORT_REACH_M: f64 = 300.0;
/// Street lamps and poles stand within this of the route's centre line.
pub const REAL_LAMP_REACH_M: f64 = 30.0;
/// Mapped median barriers are drawn within this of the route, water towers within this.
pub const MAPPED_JERSEY_REACH_M: f64 = 60.0;
pub const WATER_TOWER_REACH_M: f64 = 2000.0;
/// A support mapped on the road (a mapping or position error) is moved this far beyond its edge.
const OFF_ROAD_M: f64 = 2.0;
/// Where the wires hang on a tower and on a pole: `(across the line, height)`, matching the arms
/// of `barriers::tower_model` and `pole_model`.
const TOWER_WIRES: [(f64, f64); 3] = [(-6.0, 26.0), (6.0, 26.0), (0.0, 29.5)];
const POLE_WIRES: [(f64, f64); 3] = [(-1.0, 10.4), (1.0, 10.4), (0.0, 10.9)];
/// How far the wires sag at mid-span, as a share of the span, and how many pieces draw one.
/// Judgement calls: a visible sag, smooth enough at a distance.
const SAG: f64 = 0.03;
const WIRE_PIECES: usize = 8;
const WIRE_THICKNESS: f64 = 0.06;
/// A cycle track counts as running along the route within this of the road's edge, this nearly
/// parallel (as a cosine, about 20°), for at least this far. A lane tagged on a road counts
/// where that road is within `ON_ROAD_M` of the route's centre line: it is the route's road.
const CYCLE_REACH_M: f64 = 12.0;
const CYCLE_PARALLEL_COS: f64 = 0.94;
const CYCLE_MIN_M: f64 = 40.0;
const ON_ROAD_M: f64 = 3.0;

/// The route's samples binned in squares, to find the nearest one to a point quickly: a long
/// route has tens of thousands of samples and a city thousands of lamps.
struct Nearest<'a> {
    route: &'a Route,
    cells: HashMap<(i32, i32), Vec<u32>>,
}

impl<'a> Nearest<'a> {
    const CELL: f64 = 100.0;

    fn new(route: &'a Route) -> Self {
        let mut cells: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
        for i in 0..route.n {
            cells.entry(Self::cell(route.x[i], route.z[i])).or_default().push(i as u32);
        }
        Self { route, cells }
    }

    fn cell(x: f64, z: f64) -> (i32, i32) {
        ((x / Self::CELL).floor() as i32, (z / Self::CELL).floor() as i32)
    }

    /// The nearest sample within `reach` of `p`, and how far it is.
    fn find(&self, p: (f64, f64), reach: f64) -> Option<(usize, f64)> {
        let (cx, cz) = Self::cell(p.0, p.1);
        let r = (reach / Self::CELL).ceil() as i32;
        let mut best: Option<(usize, f64)> = None;
        for ix in cx - r..=cx + r {
            for iz in cz - r..=cz + r {
                for &i in self.cells.get(&(ix, iz)).map_or(&[][..], |v| v) {
                    let d = (self.route.x[i as usize] - p.0).hypot(self.route.z[i as usize] - p.1);
                    if d <= reach && best.is_none_or(|(_, b)| d < b) {
                        best = Some((i as usize, d));
                    }
                }
            }
        }
        best
    }

    fn spot(&self, p: (f64, f64), reach: f64) -> Option<Spot> {
        self.find(p, reach).map(|(sample, dist)| Spot { at: p, sample, dist })
    }
}

/// The route's direction at sample `i`, as a unit vector in `(x, z)`.
fn tangent(route: &Route, i: usize) -> (f64, f64) {
    let (a, b) = (i.saturating_sub(1), (i + 1).min(route.n - 1));
    let (tx, tz) = (route.x[b] - route.x[a], route.z[b] - route.z[a]);
    let len = tx.hypot(tz).max(1e-9);
    (tx / len, tz / len)
}

/// The extras in the route's local metres, kept to what is near enough to draw.
#[derive(Debug, Clone, Default)]
pub struct OpenScene {
    pub lamps: Vec<Spot>,
    pub poles: Vec<Spot>,
    pub supports: Vec<Support>,
    pub spans: Vec<Span>,
    /// Median barrier sections, `SECTION_M` long: where each stands and which way it runs.
    pub jersey: Vec<(Spot, f64)>,
    pub water_towers: Vec<Spot>,
    /// Per route sample, whether a cycle lane runs along its right and its left: `[right, left]`.
    pub cycle_sides: Vec<[bool; 2]>,
}

impl OpenScene {
    /// The extras near the route, `half_width(i)` being the road's half width at sample `i`.
    pub fn new(route: &Route, data: &OpenData, half_width: impl Fn(usize) -> f64) -> Self {
        let near = Nearest::new(route);
        let local = |p: &[f64; 2]| route.to_local(p[0], p[1]);
        let mut scene = OpenScene {
            lamps: data.lamps.iter().filter_map(|p| near.spot(local(p), REAL_LAMP_REACH_M)).collect(),
            poles: data.poles.iter().filter_map(|p| near.spot(local(p), REAL_LAMP_REACH_M)).collect(),
            // Few, and far out: a plain search.
            water_towers: data
                .water_towers
                .iter()
                .filter_map(|p| {
                    let at = local(p);
                    let (sample, dist) = (0..route.n).map(|i| (i, (route.x[i] - at.0).hypot(route.z[i] - at.1))).min_by(|a, b| a.1.total_cmp(&b.1))?;
                    (dist <= WATER_TOWER_REACH_M).then_some(Spot { at, sample, dist })
                })
                .collect(),
            ..Default::default()
        };
        let section = super::barriers::SECTION_M;
        for line in &data.jersey {
            let pts: Vec<(f64, f64)> = line.iter().map(local).collect();
            for w in pts.windows(2) {
                let (dx, dz) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
                let len = dx.hypot(dz);
                for k in 0..(len / section).floor() as usize {
                    let t = (k as f64 + 0.5) * section / len.max(1e-9);
                    if let Some(s) = near.spot((w[0].0 + dx * t, w[0].1 + dz * t), MAPPED_JERSEY_REACH_M) {
                        scene.jersey.push((s, dx.atan2(dz)));
                    }
                }
            }
        }
        for power in &data.power_lines {
            let tower = power.voltage_kind != "minor_line";
            let held: Vec<(f64, f64)> = power.points.iter().zip(&power.supports).filter(|(_, s)| matches!(s.as_str(), "tower" | "pole")).map(|(p, _)| local(p)).collect();
            let first = scene.supports.len();
            for (k, &at) in held.iter().enumerate() {
                let (prev, next) = (held[k.saturating_sub(1)], held[(k + 1).min(held.len() - 1)]);
                let heading = (next.0 - prev.0).atan2(next.1 - prev.1);
                let mut s = Support { at, tower, heading, near: false, sample: 0 };
                if let Some((i, dist)) = near.find(at, SUPPORT_REACH_M) {
                    (s.near, s.sample) = (true, i);
                    // Mapped on the road itself, or within a metre of it: moved off to its side.
                    let half = half_width(i);
                    if dist < half + 1.0 {
                        let (tx, tz) = tangent(route, i);
                        let (rx, rz) = (-tz, tx);
                        let right = (at.0 - route.x[i]) * rx + (at.1 - route.z[i]) * rz;
                        let side = if right >= 0.0 { 1.0 } else { -1.0 };
                        s.at = (route.x[i] + rx * side * (half + OFF_ROAD_M), route.z[i] + rz * side * (half + OFF_ROAD_M));
                    }
                }
                scene.supports.push(s);
            }
            for k in 1..held.len() {
                scene.spans.push(Span { a: first + k - 1, b: first + k, tower });
            }
        }
        scene.cycle_sides = cycle_sides(route, &near, &data.cycleways, local, half_width);
        scene
    }

    /// The real lamps, supports and poles standing near the route, where nothing else should grow.
    pub(super) fn standing(&self) -> impl Iterator<Item = (f64, f64)> + '_ {
        self.lamps.iter().chain(&self.poles).map(|s| s.at).chain(self.supports.iter().filter(|s| s.near).map(|s| s.at))
    }

    /// The wires of the power lines whose pieces have their middle in chunk `(cx, cz)`, sagging
    /// between their supports, added to `mesh`. `ground(x, z)` is the height of the ground.
    pub(super) fn wires(&self, cx: i32, cz: i32, ground: impl Fn(f64, f64) -> f64, mesh: &mut super::mesh::TriMesh) {
        let colour = [0.05f32, 0.05, 0.05];
        let (lo, hi) = ((cx as f64 * CHUNK, cz as f64 * CHUNK), ((cx + 1) as f64 * CHUNK, (cz + 1) as f64 * CHUNK));
        for span in &self.spans {
            let (a, b) = (self.supports[span.a], self.supports[span.b]);
            if !(a.near || b.near) {
                continue;
            }
            // Spans that can't reach this chunk are skipped before any ground is looked up.
            let reach = 10.0;
            if a.at.0.max(b.at.0) < lo.0 - reach || a.at.0.min(b.at.0) > hi.0 + reach || a.at.1.max(b.at.1) < lo.1 - reach || a.at.1.min(b.at.1) > hi.1 + reach {
                continue;
            }
            let length = (b.at.0 - a.at.0).hypot(b.at.1 - a.at.1);
            let (ga, gb) = (ground(a.at.0, a.at.1), ground(b.at.0, b.at.1));
            let hung = |s: &Support, g: f64, (across, up): (f64, f64)| [s.at.0 + s.heading.cos() * across, g + up, s.at.1 - s.heading.sin() * across];
            for &wire in if span.tower { &TOWER_WIRES } else { &POLE_WIRES } {
                let (p, q) = (hung(&a, ga, wire), hung(&b, gb, wire));
                let at = |t: f64| [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t - 4.0 * SAG * length * t * (1.0 - t), p[2] + (q[2] - p[2]) * t];
                for k in 0..WIRE_PIECES {
                    let (u, v) = (at(k as f64 / WIRE_PIECES as f64), at((k + 1) as f64 / WIRE_PIECES as f64));
                    let mid = ((u[0] + v[0]) / 2.0, (u[2] + v[2]) / 2.0);
                    if (mid.0 / CHUNK).floor() as i32 == cx && (mid.1 / CHUNK).floor() as i32 == cz {
                        tube(mesh, u, v, colour);
                    }
                }
            }
        }
    }
}

/// Which sides of the route a cycle lane runs along, sample by sample (`[right, left]`): a track
/// within `CYCLE_REACH_M` of the road's edge and nearly parallel to it, or a lane tagged on the
/// route's own road; then kept only where it runs for at least `CYCLE_MIN_M`.
fn cycle_sides(route: &Route, near: &Nearest, cycleways: &[Cycleway], local: impl Fn(&[f64; 2]) -> (f64, f64), half_width: impl Fn(usize) -> f64) -> Vec<[bool; 2]> {
    let mut sides = vec![[false; 2]; route.n];
    for way in cycleways {
        let pts: Vec<(f64, f64)> = way.line.iter().map(&local).collect();
        for w in pts.windows(2) {
            let (dx, dz) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
            let len = dx.hypot(dz);
            if len < 1e-6 {
                continue;
            }
            let pieces = (len / route.step).ceil().max(1.0) as usize;
            for k in 0..pieces {
                let t = (k as f64 + 0.5) / pieces as f64;
                let p = (w[0].0 + dx * t, w[0].1 + dz * t);
                let Some((i, _)) = near.find(p, CYCLE_REACH_M + 15.0) else { continue };
                let (tx, tz) = tangent(route, i);
                let along = (dx * tx + dz * tz) / len;
                if along.abs() < CYCLE_PARALLEL_COS {
                    continue;
                }
                let right = (p.0 - route.x[i]) * -tz + (p.1 - route.z[i]) * tx;
                match way.on_road {
                    // The route's own road: its tagged sides, swapped if it is drawn the other way.
                    Some([r, l]) if right.abs() <= ON_ROAD_M => {
                        let (r, l) = if along > 0.0 { (r, l) } else { (l, r) };
                        sides[i][0] |= r;
                        sides[i][1] |= l;
                    }
                    Some(_) => {}
                    None => {
                        let gap = right.abs() - half_width(i);
                        if (-1.0..=CYCLE_REACH_M).contains(&gap) {
                            sides[i][usize::from(right < 0.0)] = true;
                        }
                    }
                }
            }
        }
    }
    // Close gaps of a sample or two (a way traced more coarsely than the route), then keep only
    // lanes alongside for a good stretch: a cycle track crossing at a junction is not a lane.
    let (fill, min_run) = (2, (CYCLE_MIN_M / route.step).ceil() as usize);
    for k in 0..2 {
        let mut side: Vec<bool> = sides.iter().map(|s| s[k]).collect();
        for (from, to, on) in super::surface::runs(&side.clone()) {
            if !on && to - from <= fill && from > 0 && to < route.n {
                side[from..to].fill(true);
            }
        }
        for (from, to, on) in super::surface::runs(&side.clone()) {
            if on && to - from < min_run {
                side[from..to].fill(false);
            }
        }
        for (s, on) in sides.iter_mut().zip(side) {
            s[k] = on;
        }
    }
    sides
}

/// A thin square tube from `a` to `b`, for a wire.
fn tube(mesh: &mut super::mesh::TriMesh, a: [f64; 3], b: [f64; 3], colour: [f32; 3]) {
    let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-9);
    let flat = (-d[2]).hypot(d[0]).max(1e-9);
    let side = [-d[2] / flat, 0.0, d[0] / flat];
    let up = [(side[1] * d[2] - side[2] * d[1]) / len, (side[2] * d[0] - side[0] * d[2]) / len, (side[0] * d[1] - side[1] * d[0]) / len];
    let h = WIRE_THICKNESS / 2.0;
    let corner = |p: [f64; 3], s: f64, u: f64| [p[0] + (side[0] * s + up[0] * u) * h, p[1] + (side[1] * s + up[1] * u) * h, p[2] + (side[2] * s + up[2] * u) * h];
    let faces = [((1.0, 1.0), (1.0, -1.0), side), ((-1.0, -1.0), (-1.0, 1.0), side.map(|c| -c)), ((-1.0, 1.0), (1.0, 1.0), up), ((1.0, -1.0), (-1.0, -1.0), up.map(|c| -c))];
    for ((s0, u0), (s1, u1), facing) in faces {
        mesh.quad([corner(a, s0, u0), corner(a, s1, u1), corner(b, s1, u1), corner(b, s0, u0)], facing, [colour; 4]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_overpass_reply_becomes_extras() {
        let json = r#"{"elements":[
            {"type":"way","id":1,"nodes":[10,11,12],"tags":{"power":"line"},"geometry":[{"lat":0,"lon":0},{"lat":0,"lon":0.001},{"lat":0,"lon":0.002}]},
            {"type":"node","id":10,"lat":0,"lon":0,"tags":{"power":"tower"}},
            {"type":"node","id":12,"lat":0,"lon":0.002,"tags":{"power":"tower"}},
            {"type":"node","id":20,"lat":0.1,"lon":0.1,"tags":{"highway":"street_lamp"}},
            {"type":"node","id":20,"lat":0.1,"lon":0.1,"tags":{"highway":"street_lamp"}},
            {"type":"way","id":2,"tags":{"highway":"cycleway"},"geometry":[{"lat":0,"lon":0},{"lat":0.001,"lon":0}]},
            {"type":"way","id":3,"tags":{"highway":"primary","cycleway:right":"lane"},"geometry":[{"lat":0,"lon":0},{"lat":0.001,"lon":0}]},
            {"type":"way","id":4,"tags":{"highway":"primary","cycleway":"no"},"geometry":[{"lat":0,"lon":0},{"lat":0.001,"lon":0}]},
            {"type":"way","id":5,"tags":{"barrier":"jersey_barrier"},"geometry":[{"lat":0,"lon":0},{"lat":0.001,"lon":0}]},
            {"type":"way","id":6,"tags":{"man_made":"water_tower"},"center":{"lat":0.5,"lon":0.5}}
        ]}"#;
        let d = parse_extras(json).unwrap();
        assert_eq!(d.power_lines.len(), 1);
        assert_eq!(d.power_lines[0].supports, ["tower", "", "tower"]);
        assert_eq!(d.lamps, [[0.1, 0.1]], "the repeated lamp counted once");
        assert_eq!(d.cycleways.len(), 2);
        assert_eq!(d.cycleways[0].on_road, None);
        assert_eq!(d.cycleways[1].on_road, Some([true, false]));
        assert_eq!(d.jersey.len(), 1);
        assert_eq!(d.water_towers, [[0.5, 0.5]]);
    }

    #[test]
    fn mapillary_adds_only_what_the_map_lacks() {
        let json = format!(
            r#"{{"data":[
                {{"id":"1","object_value":"{SEEN_LAMP}","geometry":{{"type":"Point","coordinates":[0.00001,0.0]}}}},
                {{"id":"2","object_value":"{SEEN_LAMP}","geometry":{{"type":"Point","coordinates":[0.01,0.0]}}}},
                {{"id":"3","object_value":"{SEEN_POLE}","geometry":{{"type":"Point","coordinates":[0.00002,0.0]}}}},
                {{"id":"4","object_value":"object--fire-hydrant","geometry":{{"type":"Point","coordinates":[0.0,0.0]}}}}
            ]}}"#
        );
        let mut seen = Seen::default();
        parse_map_features(&json, &mut seen).unwrap();
        assert_eq!((seen.lamps.len(), seen.poles.len()), (2, 1));
        assert_eq!(seen.lamps[1], [0.0, 0.01], "GeoJSON's [lon, lat] turned round");
        let mut d = OpenData {
            lamps: vec![[0.0, 0.0]],
            power_lines: vec![PowerLine { voltage_kind: "minor_line".into(), points: vec![[0.0, 0.0], [0.0, 0.001]], supports: vec!["pole".into(), "pole".into()] }],
            ..Default::default()
        };
        d.add_seen(&seen);
        assert_eq!(d.lamps.len(), 2, "the lamp a metre from a mapped one is the same lamp");
        assert!(d.poles.is_empty(), "the pole is the mapped line's");
    }
}
