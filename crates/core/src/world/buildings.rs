//! Buildings from OpenStreetMap: parsing footprints out of an Overpass API
//! reply and extruding them into simple blocks standing on the terrain.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::height::{hash2, HeightField};
pub use super::mesh::TriMesh as BuildingMesh;
use super::styles::{is_shed, muted, parse_colour, roof_material, tagged_roof, wall_material, Roof, Style, Tags, SHED_WALLS};
use super::CHUNK;
use crate::gpx::Route;

/// A building outline as mapped: a closed ring of `[lat, lon]` and a height in metres.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Footprint {
    pub id: u64,
    pub height: f32,
    pub ring: Vec<[f64; 2]>,
    /// What the map says of its look (`styles.rs`). Empty from the vector tiles, and in caches
    /// saved before it was read, which then take their region's style until refreshed.
    #[serde(default, skip_serializing_if = "Tags::is_empty")]
    pub tags: Tags,
}

#[derive(Deserialize)]
struct Reply {
    elements: Vec<Element>,
}

#[derive(Deserialize)]
struct Element {
    id: u64,
    #[serde(default)]
    tags: HashMap<String, String>,
    /// Present on ways. Entries can be null where a node fell outside the query.
    #[serde(default)]
    geometry: Vec<Option<LatLon>>,
    /// Present on multipolygon relations.
    #[serde(default)]
    members: Vec<Member>,
}

#[derive(Deserialize)]
struct Member {
    #[serde(default)]
    role: String,
    #[serde(default)]
    geometry: Vec<Option<LatLon>>,
}

#[derive(Deserialize, Clone, Copy)]
struct LatLon {
    lat: f64,
    lon: f64,
}

/// Reads the number at the start of a tag value such as `"12"`, `"7.5 m"` or `"3;4"`.
fn leading_number(s: &str) -> Option<f32> {
    let s = s.trim();
    let end = s.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(s.len());
    s[..end].parse().ok()
}

/// Height in metres from the mapped tags, falling back to a typical height for the building type.
fn height_from_tags(tags: &HashMap<String, String>) -> f32 {
    if let Some(h) = tags.get("height").and_then(|v| leading_number(v)) {
        return h.clamp(2.5, 150.0);
    }
    if let Some(levels) = tags.get("building:levels").and_then(|v| leading_number(v)) {
        return (levels * 3.0 + 1.0).clamp(2.5, 150.0);
    }
    match tags.get("building").map(String::as_str).unwrap_or("yes") {
        "garage" | "garages" | "shed" | "hut" | "cabin" | "carport" | "kiosk" | "greenhouse" | "static_caravan" => 3.0,
        "house" | "detached" | "semidetached_house" | "bungalow" | "farm" | "terrace" | "chalet" => 6.5,
        "residential" | "barn" | "farm_auxiliary" | "retail" | "supermarket" | "industrial" | "warehouse" | "school" => 8.0,
        "apartments" | "hotel" | "office" | "commercial" | "hospital" | "university" | "public" | "civic" => 13.0,
        "church" | "cathedral" | "chapel" | "mosque" | "temple" => 14.0,
        _ => 7.0,
    }
}

fn closed_ring(geometry: &[Option<LatLon>]) -> Option<Vec<[f64; 2]>> {
    let pts: Vec<LatLon> = geometry.iter().flatten().copied().collect();
    let (first, last) = (pts.first()?, pts.last()?);
    // An outline must come back to where it started; anything else is a fragment.
    (pts.len() >= 4 && pts.len() == geometry.len() && first.lat == last.lat && first.lon == last.lon).then(|| pts.iter().map(|p| [p.lat, p.lon]).collect())
}

/// Extracts building footprints from an Overpass API reply produced with `out geom`.
pub fn parse_overpass(json: &str) -> Result<Vec<Footprint>, String> {
    let reply: Reply = serde_json::from_str(json).map_err(|e| format!("Unexpected reply from the OpenStreetMap server: {e}"))?;
    let mut out = Vec::new();
    for e in reply.elements {
        let underground = e.tags.get("location").is_some_and(|v| v == "underground") || e.tags.get("layer").is_some_and(|v| v.trim_start().starts_with('-'));
        // "roof" is a canopy with no walls (petrol station forecourts, shelters).
        if underground || e.tags.get("building").is_some_and(|v| v == "roof" || v == "no") {
            continue;
        }
        let height = height_from_tags(&e.tags);
        let tags = Tags::from_osm(&e.tags);
        if let Some(ring) = closed_ring(&e.geometry) {
            out.push(Footprint { id: e.id, height, ring, tags: tags.clone() });
        }
        // Multipolygons: each closed outer ring becomes a block; courtyards are ignored.
        for (k, m) in e.members.iter().enumerate().filter(|(_, m)| m.role == "outer") {
            if let Some(ring) = closed_ring(&m.geometry) {
                out.push(Footprint { id: e.id.wrapping_mul(31).wrapping_add(k as u64), height, ring, tags: tags.clone() });
            }
        }
    }
    Ok(out)
}

/// The Overpass QL query for every building within `radius_m` of a stretch of the route.
pub fn overpass_query(route: &Route, from: usize, to: usize, radius_m: f64, spacing_m: f64) -> String {
    let stride = ((spacing_m / route.step).round() as usize).max(1);
    let mut line: Vec<String> = (from..to).step_by(stride).map(|i| format!("{:.5},{:.5}", route.lat[i], route.lon[i])).collect();
    line.push(format!("{:.5},{:.5}", route.lat[to - 1], route.lon[to - 1]));
    let line = line.join(",");
    format!("[out:json][timeout:25];(way[\"building\"](around:{radius_m:.0},{line});relation[\"building\"](around:{radius_m:.0},{line}););out geom;")
}

struct Building {
    /// Outline in local metres (x, z), without a repeated closing point, wound so the area is positive.
    ring: Vec<(f64, f64)>,
    /// Terrain height under each outline vertex.
    ground: Vec<f64>,
    height: f64,
    centre: (f64, f64),
    radius: f64,
    seed: i32,
    /// Wall and roof colours (sRGB) and the roof's shape, decided once (`Buildings::new`).
    wall: [f64; 3],
    roof_colour: [f64; 3],
    roof: Roof,
}

/// A building's wall and roof colours (sRGB) and roof shape: what the map says, then the
/// region's style. `area` in square metres; the ring wound with positive area.
fn look(tags: &Tags, style: &Style, seed: i32, ring: &[(f64, f64)], area: f64) -> ([f64; 3], [f64; 3], Roof) {
    let pick = |list: &[[f64; 3]], channel: i32| list[(hash2(seed, channel) * list.len() as f64) as usize % list.len()];
    let shed = is_shed(tags.building.as_deref());
    let wall = tags.wall_colour.as_deref().and_then(parse_colour).map(muted).or_else(|| tags.wall_material.as_deref().and_then(wall_material)).unwrap_or_else(|| {
        if shed {
            pick(&SHED_WALLS, 1)
        } else {
            pick(style.walls, 1)
        }
    });
    let n = ring.len();
    let convex = (0..n).all(|i| cross(ring[i], ring[(i + 1) % n], ring[(i + 2) % n]) >= -1e-6);
    let roof = match tags.roof_shape.as_deref().and_then(tagged_roof) {
        Some(Roof::Gabled | Roof::Hipped) if n == 4 && area < TAGGED_PITCH_M2 => tags.roof_shape.as_deref().and_then(tagged_roof).unwrap_or(Roof::Gabled),
        Some(Roof::Hipped | Roof::Pyramidal) if convex && area < TAGGED_PITCH_M2 => Roof::Pyramidal,
        Some(_) => Roof::Flat,
        None if shed => Roof::Flat,
        None if n == 4 && area < HOUSE_M2 => {
            if hash2(seed, 3) < style.flat {
                Roof::Flat
            } else if hash2(seed, 4) < style.hipped {
                Roof::Hipped
            } else {
                Roof::Gabled
            }
        }
        None => Roof::Flat,
    };
    let roof_colour = tags.roof_colour.as_deref().and_then(parse_colour).map(muted).or_else(|| tags.roof_material.as_deref().and_then(roof_material)).unwrap_or_else(|| match style.flat_roof {
        Some(flat) if area > BIG_ROOF_M2 || roof == Roof::Flat => flat,
        None if area > BIG_ROOF_M2 => BIG_ROOF,
        _ => pick(style.roofs, 2),
    });
    (wall, roof_colour, roof)
}

fn signed_area(ring: &[(f64, f64)]) -> f64 {
    let n = ring.len();
    (0..n).map(|i| ring[i].0 * ring[(i + 1) % n].1 - ring[(i + 1) % n].0 * ring[i].1).sum::<f64>() / 2.0
}

fn cross(a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> f64 {
    (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0)
}

fn in_triangle(p: (f64, f64), a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> bool {
    cross(a, b, p) >= 0.0 && cross(b, c, p) >= 0.0 && cross(c, a, p) >= 0.0
}

/// Ear-clipping triangulation of a simple polygon with positive signed area.
pub(super) fn triangulate(ring: &[(f64, f64)]) -> Vec<[usize; 3]> {
    let mut idx: Vec<usize> = (0..ring.len()).collect();
    let mut out = Vec::with_capacity(ring.len().saturating_sub(2));
    while idx.len() > 3 {
        let m = idx.len();
        let ear = (0..m).find(|&k| {
            let (a, b, c) = (idx[(k + m - 1) % m], idx[k], idx[(k + 1) % m]);
            // A convex corner with no other vertex inside its triangle can be cut off.
            cross(ring[a], ring[b], ring[c]) > 1e-9 && !idx.iter().any(|&j| j != a && j != b && j != c && in_triangle(ring[j], ring[a], ring[b], ring[c]))
        });
        // Self-intersecting or degenerate outlines can run out of ears; close what is left as a fan.
        let Some(k) = ear else { break };
        out.push([idx[(k + m - 1) % m], idx[k], idx[(k + 1) % m]]);
        idx.remove(k);
    }
    for k in 1..idx.len().saturating_sub(1) {
        out.push([idx[0], idx[k], idx[k + 1]]);
    }
    out
}

fn inside(ring: &[(f64, f64)], x: f64, z: f64) -> bool {
    let n = ring.len();
    let mut hit = false;
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        if (a.1 > z) != (b.1 > z) && x < (b.0 - a.0) * (z - a.1) / (b.1 - a.1) + a.0 {
            hit = !hit;
        }
    }
    hit
}

/// The roof of a big building (over `BIG_ROOF_M2`), where the region has no flat-roof colour.
const BIG_ROOF: [f64; 3] = [0.50, 0.50, 0.50];
const BIG_ROOF_M2: f64 = 600.0;
/// A plain four-cornered outline smaller than this gets a pitched roof unless the map or the
/// region says otherwise…
const HOUSE_M2: f64 = 450.0;
/// …and one tagged with a pitched roof gets it up to this size. Judgement calls.
const TAGGED_PITCH_M2: f64 = 2000.0;
/// Storey height, and the rough width of one window bay, in metres.
const STOREY: f64 = 3.0;
const BAY: f64 = 3.2;
/// A spot on the window tile that is plain wall, for roofs and gables.
const PLAIN: [f32; 2] = [0.04, 0.04];
/// Nothing is built this close to the road centreline: a mapped outline there means
/// the GPS track and the map disagree, and a wall across the road helps no one.
const ROAD_CLEARANCE: f64 = 5.5;

#[derive(Default)]
pub struct Buildings {
    by_chunk: HashMap<(i32, i32), Vec<Building>>,
    count: usize,
}

fn chunk_of(x: f64, z: f64) -> (i32, i32) {
    ((x / CHUNK).floor() as i32, (z / CHUNK).floor() as i32)
}

impl Buildings {
    /// Places footprints in the route's local frame, dropping any that are
    /// implausible or that would stand on the road.
    /// `widths` is the route's road width per sample (empty: the standard width throughout).
    pub fn new(route: &Route, field: &HeightField, widths: &[f64], footprints: &[Footprint]) -> Self {
        // Clear of the road and the barriers beside it, however wide the road is there.
        let clear = |x: f64, z: f64| match field.nearest_sample(x, z) {
            Some((d, i)) => d >= ROAD_CLEARANCE.max(widths.get(i).map_or(0.0, |w| w / 2.0 + 1.8)),
            None => true,
        };
        let mut out = Buildings::default();
        let mut styles: HashMap<(i32, i32), &'static Style> = HashMap::new();
        for f in footprints {
            let mut ring: Vec<(f64, f64)> = f.ring.iter().map(|p| route.to_local(p[0], p[1])).collect();
            if ring.len() > 1 && ring.first() == ring.last() {
                ring.pop();
            }
            ring.dedup();
            // Mappers often add extra points along a straight wall; without them a plain
            // rectangle is recognisable as one (and gets a pitched roof).
            let mut k = 0;
            while ring.len() > 3 && k < ring.len() {
                let m = ring.len();
                let (a, p, c) = (ring[(k + m - 1) % m], ring[k], ring[(k + 1) % m]);
                let off_line = ((c.0 - a.0) * (p.1 - a.1) - (c.1 - a.1) * (p.0 - a.0)).abs() / (c.0 - a.0).hypot(c.1 - a.1).max(1e-9);
                if off_line < 0.25 {
                    ring.remove(k);
                } else {
                    k += 1;
                }
            }
            if ring.len() < 3 {
                continue;
            }
            let area = signed_area(&ring);
            if !(8.0..=60_000.0).contains(&area.abs()) {
                continue;
            }
            if area < 0.0 {
                ring.reverse();
            }
            let n = ring.len();
            let centre = (ring.iter().map(|p| p.0).sum::<f64>() / n as f64, ring.iter().map(|p| p.1).sum::<f64>() / n as f64);
            let ground: Vec<(f64, f64)> = ring.iter().map(|p| field.surface(p.0, p.1)).collect();
            // Corners, wall midpoints and the middle must all be clear of the road.
            let mid_clear = (0..n).all(|i| {
                let (a, b) = (ring[i], ring[(i + 1) % n]);
                clear((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0)
            });
            if ground.iter().any(|g| g.1 < ROAD_CLEARANCE) || !ring.iter().all(|p| clear(p.0, p.1)) || !mid_clear || !clear(centre.0, centre.1) {
                continue;
            }
            let radius = ring.iter().map(|p| (p.0 - centre.0).hypot(p.1 - centre.1)).fold(0.0, f64::max);
            let seed = (f.id ^ (f.id >> 32)) as i32;
            let (lat, lon) = route.to_lat_lon(centre.0, centre.1);
            // One country lookup per tenth of a degree (about 10 km), not per building.
            let style = *styles.entry(((lat * 10.0).floor() as i32, (lon * 10.0).floor() as i32)).or_insert_with(|| Style::at(lat, lon));
            let (wall, roof_colour, roof) = look(&f.tags, style, seed, &ring, area.abs());
            let building = Building { ground: ground.iter().map(|g| g.0).collect(), ring, height: f.height as f64, centre, radius, seed, wall, roof_colour, roof };
            out.by_chunk.entry(chunk_of(centre.0, centre.1)).or_default().push(building);
            out.count += 1;
        }
        out
    }

    pub fn count(&self) -> usize {
        self.count
    }

    /// True if the point is inside a building's outline (used to keep trees out of houses).
    pub fn covers(&self, x: f64, z: f64) -> bool {
        let (cx, cz) = chunk_of(x, z);
        // A building belongs to the chunk holding its centre but may reach into a neighbour.
        (cx - 1..=cx + 1)
            .flat_map(|ix| (cz - 1..=cz + 1).map(move |iz| (ix, iz)))
            .filter_map(|key| self.by_chunk.get(&key))
            .flatten()
            .any(|b| (x - b.centre.0).hypot(z - b.centre.1) <= b.radius + 1.5 && inside(&b.ring, x, z))
    }

    /// True if a building stands within about `reach` metres of the point.
    pub(super) fn near(&self, x: f64, z: f64, reach: f64) -> bool {
        let (cx, cz) = chunk_of(x, z);
        (cx - 1..=cx + 1)
            .flat_map(|ix| (cz - 1..=cz + 1).map(move |iz| (ix, iz)))
            .filter_map(|key| self.by_chunk.get(&key))
            .flatten()
            .any(|b| (x - b.centre.0).hypot(z - b.centre.1) <= b.radius + reach)
    }

    /// Whether at least `enough` buildings stand within about `reach` metres of the point
    /// (`reach` up to a chunk). Stops counting at `enough`: the roadside plan asks this of every
    /// route sample, every ride, and a city chunk can hold thousands of buildings (#99 review).
    pub(super) fn at_least_near(&self, x: f64, z: f64, reach: f64, enough: usize) -> bool {
        let (cx, cz) = chunk_of(x, z);
        (cx - 1..=cx + 1)
            .flat_map(|ix| (cz - 1..=cz + 1).map(move |iz| (ix, iz)))
            .filter_map(|key| self.by_chunk.get(&key))
            .flatten()
            .filter(|b| (x - b.centre.0).hypot(z - b.centre.1) <= b.radius + reach)
            .take(enough)
            .count()
            == enough
    }

    /// Extrudes the buildings whose centre lies in chunk `(cx, cz)`.
    pub fn mesh(&self, cx: i32, cz: i32) -> BuildingMesh {
        let mut mesh = BuildingMesh::default();
        let Some(list) = self.by_chunk.get(&(cx, cz)) else { return mesh };
        for b in list {
            let n = b.ring.len();
            let lowest = b.ground.iter().cloned().fold(f64::INFINITY, f64::min);
            let highest = b.ground.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
            let mean = b.ground.iter().sum::<f64>() / n as f64;
            // On a slope the walls reach down past the lowest corner. The eaves sit a
            // building's height above the average ground, so the uphill side is dug in
            // (as real hillside buildings are) but always shows at least a low wall.
            let (base, top) = (lowest - 1.5, (mean + b.height).max(highest + 2.5));
            let linear = |c: [f64; 3], k: f64| c.map(|v| ((v * k).clamp(0.0, 1.0)).powf(2.2) as f32);
            // A slight per-building brightness shift keeps a terrace from reading as one slab.
            let shade = 0.92 + hash2(b.seed, 7) * 0.16;
            // Darker at the foot, lighter at the eaves: cheap depth without textures.
            let (wall_top, wall_base, roof) = (linear(b.wall, shade), linear(b.wall, shade * 0.8), linear(b.roof_colour, shade));

            let at = |p: (f64, f64), y: f64| [p.0, y, p.1];
            for i in 0..n {
                let (a, c) = (b.ring[i], b.ring[(i + 1) % n]);
                // The ring has positive area in (x, z), which puts "outside" on this side of each edge.
                let out = [c.1 - a.1, 0.0, a.0 - c.0];
                // A whole number of window bays per wall, so no window is cut by a corner.
                let bays = ((c.0 - a.0).hypot(c.1 - a.1) / BAY).round().max(1.0) as f32;
                let down = ((top - base) / STOREY) as f32;
                mesh.triangle([at(a, base), at(c, base), at(c, top)], out, [wall_base, wall_base, wall_top], [[0.0, down], [bays, down], [bays, 0.0]]);
                mesh.triangle([at(a, base), at(c, top), at(a, top)], out, [wall_base, wall_top, wall_top], [[0.0, down], [bays, 0.0], [0.0, 0.0]]);
            }

            let up = [0.0, 1.0, 0.0];
            match b.roof {
                Roof::Gabled | Roof::Hipped if n == 4 => {
                    // Pitched: the ridge along the longer side. Gabled ends are triangular walls
                    // in the wall colour; hipped ends slope up to the ridge, which is shortened by
                    // half the short side at each end (45° hips), keeping at least a metre of ridge.
                    let long = |i: usize| (b.ring[(i + 1) % 4].0 - b.ring[i].0).hypot(b.ring[(i + 1) % 4].1 - b.ring[i].1);
                    let r = if long(0) >= long(1) { 0 } else { 1 };
                    let q = |i: usize| b.ring[(i + r) % 4];
                    let mid = |a: (f64, f64), c: (f64, f64)| ((a.0 + c.0) / 2.0, (a.1 + c.1) / 2.0);
                    let ridge = top + (long(r + 1) * 0.32).min(3.2);
                    let (e1, e2) = (mid(q(1), q(2)), mid(q(3), q(0)));
                    let inset = if b.roof == Roof::Hipped { (long(r + 1) / 2.0 / long(r).max(1e-9)).min(0.5 - 0.5 / long(r).max(1.0)).max(0.0) } else { 0.0 };
                    let towards = |p: (f64, f64), o: (f64, f64)| (p.0 + (o.0 - p.0) * inset, p.1 + (o.1 - p.1) * inset);
                    let (m1, m2) = (at(towards(e1, e2), ridge), at(towards(e2, e1), ridge));
                    let eave = |i: usize| at(q(i), top);
                    for (a, c, ra, rc) in [(eave(0), eave(1), m2, m1), (eave(2), eave(3), m1, m2)] {
                        mesh.triangle([a, c, rc], up, [roof; 3], [PLAIN; 3]);
                        mesh.triangle([a, rc, ra], up, [roof; 3], [PLAIN; 3]);
                    }
                    for (i, m) in [(1, m1), (3, m2)] {
                        let (a, c) = (q(i), q((i + 1) % 4));
                        if b.roof == Roof::Hipped {
                            mesh.triangle([at(a, top), at(c, top), m], up, [roof; 3], [PLAIN; 3]);
                        } else {
                            mesh.triangle([at(a, top), at(c, top), m], [c.1 - a.1, 0.0, a.0 - c.0], [wall_top; 3], [PLAIN; 3]);
                        }
                    }
                }
                Roof::Pyramidal => {
                    // Every wall slopes up to a point over the middle (`look` only allows this on a
                    // convex outline). Judgement call: about a third as high as it is wide, up to 6 m.
                    let apex = at(b.centre, top + (b.radius * 0.6).min(6.0));
                    for i in 0..n {
                        mesh.triangle([at(b.ring[i], top), at(b.ring[(i + 1) % n], top), apex], up, [roof; 3], [PLAIN; 3]);
                    }
                }
                _ => {
                    for tri in triangulate(&b.ring) {
                        mesh.triangle(tri.map(|k| at(b.ring[k], top)), up, [roof; 3], [PLAIN; 3]);
                    }
                }
            }
        }
        mesh
    }
}

#[cfg(test)]
mod tests {
    use super::super::styles::TEMPERATE;
    use super::*;

    /// A 10 m by 8 m house, wound with positive area.
    fn house() -> Vec<(f64, f64)> {
        vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)]
    }

    fn tags(pairs: &[(&str, &str)]) -> Tags {
        Tags::from_osm(&pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())
    }

    #[test]
    fn the_map_s_colours_materials_and_roof_come_first() {
        let t = tags(&[("building", "house"), ("building:colour", "#ffffff"), ("roof:material", "slate"), ("roof:shape", "hipped")]);
        let (wall, roof_colour, roof) = look(&t, &TEMPERATE, 7, &house(), 80.0);
        assert_eq!(wall, muted([1.0, 1.0, 1.0]));
        assert_eq!(roof_colour, roof_material("slate").unwrap());
        assert_eq!(roof, Roof::Hipped);
        let brick = look(&tags(&[("building:material", "brick")]), &TEMPERATE, 7, &house(), 80.0).0;
        assert_eq!(brick, wall_material("brick").unwrap());
    }

    #[test]
    fn untagged_european_houses_look_as_they_did() {
        for seed in 0..200 {
            let (wall, roof_colour, roof) = look(&Tags::default(), &TEMPERATE, seed, &house(), 80.0);
            assert!(TEMPERATE.walls.contains(&wall) && TEMPERATE.roofs.contains(&roof_colour));
            assert_eq!(roof, Roof::Gabled);
        }
        let big: Vec<(f64, f64)> = vec![(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (0.0, 20.0)];
        assert_eq!(look(&Tags::default(), &TEMPERATE, 1, &big, 800.0), (look(&Tags::default(), &TEMPERATE, 1, &big, 800.0).0, BIG_ROOF, Roof::Flat));
    }

    #[test]
    fn regions_have_their_own_looks() {
        let shares = |lat: f64, lon: f64| {
            let style = Style::at(lat, lon);
            let roofs: Vec<Roof> = (0..400).map(|seed| look(&Tags::default(), style, seed, &house(), 80.0).2).collect();
            let share = |r: Roof| roofs.iter().filter(|&&x| x == r).count() as f64 / 400.0;
            (style.name, share(Roof::Flat), share(Roof::Hipped))
        };
        let (name, flat, _) = shares(30.04, 31.24); // Cairo
        assert_eq!(name, "arid");
        assert!(flat > 0.8, "mostly flat roofs: {flat}");
        let (name, flat, hipped) = shares(-33.87, 151.21); // Sydney
        assert_eq!(name, "australasian");
        assert!(flat == 0.0 && hipped > 0.4, "{hipped}");
        assert_eq!(Style::at(59.33, 18.07).name, "nordic");
        assert_eq!(Style::at(43.30, 5.37).name, "mediterranean", "Marseille");
        assert_eq!(Style::at(48.86, 2.35).name, "temperate", "Paris");
        assert_eq!(Style::at(-2.17, -79.86).name, "latin");
        assert_eq!(Style::at(4.93, -52.33).name, "temperate", "Cayenne is France");
    }

    #[test]
    fn sheds_are_grey_and_flat_wherever_they_are() {
        let (wall, _, roof) = look(&tags(&[("building", "warehouse")]), Style::at(59.33, 18.07), 3, &house(), 80.0);
        assert!(SHED_WALLS.contains(&wall));
        assert_eq!(roof, Roof::Flat);
    }

    #[test]
    fn a_tagged_hipped_roof_on_an_odd_outline_becomes_a_pyramid_or_flat() {
        let hexagon: Vec<(f64, f64)> = (0..6).map(|k| (k as f64 * std::f64::consts::TAU / 6.0).sin_cos()).map(|(s, c)| (6.0 * c, 6.0 * s)).collect();
        assert_eq!(look(&tags(&[("roof:shape", "hipped")]), &TEMPERATE, 1, &hexagon, 94.0).2, Roof::Pyramidal);
        let ell = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 4.0), (4.0, 4.0), (4.0, 10.0), (0.0, 10.0)];
        assert_eq!(look(&tags(&[("roof:shape", "hipped")]), &TEMPERATE, 1, &ell, 64.0).2, Roof::Flat);
    }

    #[test]
    fn colours_parse_by_name_and_hex() {
        assert_eq!(parse_colour("#ff8000"), Some([1.0, 128.0 / 255.0, 0.0]));
        assert_eq!(parse_colour("#fff"), Some([1.0, 1.0, 1.0]));
        assert_eq!(parse_colour("Light Grey"), parse_colour("lightgrey"));
        assert_eq!(parse_colour("sky-ish"), None);
    }
}
