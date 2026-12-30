//! The roadside of a tropical route: what kind of road each stretch is (a built-up avenue,
//! an open divided road, a rural road, a town street), worked out from what the world already
//! knows, so that palms, lamps and barriers can be placed the way they are there.
//!
//! The kinds come only from the map: whether the route runs on one carriageway of a divided
//! road (another one-way carriageway close beside it, nearly parallel) and whether buildings
//! stand nearby. Nothing here changes a route outside the tropics: the rules that use the
//! plan look at `tropical` first. (Road ride pavements use the plan on every
//! route, through `Scene::add_pavements`.)
//!
//! Where the numbers come from: vacagrande tuned them by eye against one real route, Plaza Lagos
//! to Samborondón near Guayaquil, Ecuador (28 km, #96 and #99), checked against how its avenues,
//! divided roads and town streets look. None is from a standard. So all of them are judgement
//! calls and safe to tune, but check a change on that route (in the smoke harness) and on a
//! European one such as Sa Calobra, which must come out unchanged. Other tropical places may
//! well want different values. The flow: `World::with_roadside` calls `plan` once per ride;
//! `props`, `median_plants` and `walls` read the plan as chunks are built; `World::road` reads
//! it with `paint` for the country's road paint (`paint.rs`).

use std::collections::HashMap;

use super::buildings::Buildings;
use super::paint::{no_passing, paint_along, Paint};
use super::scenery::Scene;
use super::surface::{runs, tidy};
use super::tropics::tropical_weight;
use super::ROAD_WIDTH;
use crate::gpx::Route;
use crate::types::Course;

/// What kind of road a stretch of the route is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stretch {
    /// A divided road through a built-up area: a planted median, lamps, pavements.
    Avenue,
    /// A divided road through open country: a concrete barrier down the middle.
    Periurban,
    /// A single carriageway through open country.
    Rural,
    /// A single carriageway through a built-up area.
    Town,
}

/// The roadside along the route, one entry per route sample.
#[derive(Clone, Debug)]
pub struct RoadsidePlan {
    pub stretch: Vec<Stretch>,
    /// Where the route is one carriageway of a divided road: metres between the two
    /// carriageways' inner edges.
    pub median: Vec<Option<f64>>,
    /// Which side the other carriageway is on: `1.0` the rider's right, `-1.0` the left, `0.0` none.
    pub median_side: Vec<f64>,
    /// In the lowland tropics.
    pub tropical: bool,
    /// How the country under each sample paints its roads (`paint.rs`).
    pub paint: Vec<Paint>,
    /// Where overtaking would be marked as banned, per sample (`paint::no_passing`).
    pub no_passing: Vec<bool>,
    /// What the rider chose: a closed race or a road ride.
    pub course: Course,
}

/// Another carriageway counts if it is this nearly parallel to the route (as a cosine, about 20°)…
const PARALLEL_COS: f64 = 0.94;
/// …its centre line this far beyond the route's edge…
const MEDIAN_REACH: (f64, f64) = (1.0, 40.0);
/// …for at least this far along the route.
/// Judgement call: loose enough for a median that wanders and a carriageway that bends away a
/// little, tight enough that a slip road or a crossing street isn't a median (and `DIVIDED_MIN_M`
/// drops what's alongside only briefly). The route's own road must also be mapped one-way.
const DIVIDED_MIN_M: f64 = 60.0;
/// A sample is built up when this many buildings stand within `URBAN_REACH_M` of it.
/// Judgement call: a few houses along a country road stay rural; a row of them makes a town.
/// The test route has few mapped buildings (#96), so housing land use counts too, below.
const URBAN_BUILDINGS: usize = 6;
const URBAN_REACH_M: f64 = 150.0;
/// Where to look for housing on the map round a sample: `(distance, angle)`, out to 120 m.
/// Judgement call: sixteen points, enough not to miss an estate beside the road, few enough to
/// ask at every sample.
const HOUSING_PROBES: [(f64, f64); 16] = {
    const Q: f64 = std::f64::consts::FRAC_PI_4;
    [
        (40.0, 0.0),
        (40.0, 2.0 * Q),
        (40.0, 4.0 * Q),
        (40.0, 6.0 * Q),
        (80.0, 0.0),
        (80.0, Q),
        (80.0, 2.0 * Q),
        (80.0, 3.0 * Q),
        (80.0, 4.0 * Q),
        (80.0, 5.0 * Q),
        (80.0, 6.0 * Q),
        (80.0, 7.0 * Q),
        (120.0, 0.0),
        (120.0, 2.0 * Q),
        (120.0, 4.0 * Q),
        (120.0, 6.0 * Q),
    ]
};
/// Changes of stretch shorter than this are smoothed away.
/// Judgement call: a gap between two houses or one missing building shouldn't flick the roadside
/// from town to country and back.
const STRETCH_MIN_M: f64 = 200.0;
/// Route samples are binned in squares this wide to find the ones near a carriageway. Only for
/// speed: any size gives the same plan, since each strip searches every bin it could reach.
const BIN_M: f64 = 50.0;

/// The route's direction at sample `i`, as a unit vector in `(x, z)`.
fn tangent(route: &Route, i: usize) -> (f64, f64) {
    let (a, b) = (i.saturating_sub(1), (i + 1).min(route.n - 1));
    let (tx, tz) = (route.x[b] - route.x[a], route.z[b] - route.z[a]);
    let len = tx.hypot(tz).max(1e-9);
    (tx / len, tz / len)
}

/// Works out the roadside along the route from its scenery and buildings.
pub fn plan(route: &Route, scene: &Scene, buildings: &Buildings, course: Course) -> RoadsidePlan {
    let n = route.n;
    let half = |i: usize| scene.widths.get(i).copied().unwrap_or(ROAD_WIDTH) / 2.0;
    // A divided road's carriageways are each mapped one-way. Asking it of the route's own road
    // keeps hairpins stacked close together, and the return leg of an out-and-back on an ordinary
    // two-way road, from passing as a divided road by their shape alone; it also keeps a one-way
    // frontage road beside a two-way road from counting as the other half of it (#99 review).
    let oneway = |i: usize| scene.route_oneway.get(i).copied().unwrap_or(false);

    // The nearest other carriageway beside each sample: (signed offset to the right, its half width).
    let mut bins: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    for i in 0..n {
        bins.entry(((route.x[i] / BIN_M).floor() as i32, (route.z[i] / BIN_M).floor() as i32)).or_default().push(i);
    }
    let mut beside: Vec<Option<(f64, f64)>> = vec![None; n];
    for (a, b, strip_half) in scene.oneway_strips() {
        let (dx, dz) = (b.0 - a.0, b.1 - a.1);
        let len = dx.hypot(dz);
        if len < 1e-6 {
            continue;
        }
        let (ux, uz) = (dx / len, dz / len);
        let reach = len / 2.0 + MEDIAN_REACH.1 + BIN_M;
        let mid = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        let (bx0, bx1) = (((mid.0 - reach) / BIN_M).floor() as i32, ((mid.0 + reach) / BIN_M).floor() as i32);
        let (bz0, bz1) = (((mid.1 - reach) / BIN_M).floor() as i32, ((mid.1 + reach) / BIN_M).floor() as i32);
        for bx in bx0..=bx1 {
            for bz in bz0..=bz1 {
                for &i in bins.get(&(bx, bz)).into_iter().flatten().filter(|&&i| oneway(i)) {
                    let (tx, tz) = tangent(route, i);
                    if (tx * ux + tz * uz).abs() < PARALLEL_COS {
                        continue;
                    }
                    // The foot of the sample on the strip must fall within it.
                    let (px, pz) = (route.x[i] - a.0, route.z[i] - a.1);
                    let along = px * ux + pz * uz;
                    if !(-2.0..=len + 2.0).contains(&along) {
                        continue;
                    }
                    let (fx, fz) = (a.0 + ux * along, a.1 + uz * along);
                    // To the rider's right is (−tz, tx).
                    let right = (fx - route.x[i]) * -tz + (fz - route.z[i]) * tx;
                    let gap = right.abs() - half(i);
                    if !(MEDIAN_REACH.0..=MEDIAN_REACH.1).contains(&gap) {
                        continue;
                    }
                    if beside[i].is_none_or(|(o, _)| right.abs() < o.abs()) {
                        beside[i] = Some((right, strip_half));
                    }
                }
            }
        }
    }
    // An out-and-back ride on a divided road comes back on the other carriageway: that is the
    // route itself, not a road in the scene, so look among the route's own samples too, for one
    // running the other way well along it (not the stretch either side of this sample).
    let far_apart = (2.0 * MEDIAN_REACH.1 / route.step).ceil() as usize;
    for i in (0..n).filter(|&i| oneway(i)) {
        let (tx, tz) = tangent(route, i);
        let (bx, bz) = ((route.x[i] / BIN_M).floor() as i32, (route.z[i] / BIN_M).floor() as i32);
        for j in (bx - 1..=bx + 1).flat_map(|x| (bz - 1..=bz + 1).map(move |z| (x, z))).filter_map(|key| bins.get(&key)).flatten().copied() {
            if j.abs_diff(i) < far_apart || !oneway(j) {
                continue;
            }
            let (ux, uz) = tangent(route, j);
            if tx * ux + tz * uz > -PARALLEL_COS {
                continue;
            }
            let right = (route.x[j] - route.x[i]) * -tz + (route.z[j] - route.z[i]) * tx;
            let gap = right.abs() - half(i);
            if (MEDIAN_REACH.0..=MEDIAN_REACH.1).contains(&gap) && beside[i].is_none_or(|(o, _)| right.abs() < o.abs()) {
                beside[i] = Some((right, half(j)));
            }
        }
    }
    // Only carriageways alongside for a good stretch: a slip road or junction is not a median.
    let min_divided = (DIVIDED_MIN_M / route.step).ceil() as usize;
    let alongside: Vec<bool> = beside.iter().map(Option::is_some).collect();
    for (from, to, on) in runs(&alongside) {
        if on && to - from < min_divided {
            beside[from..to].fill(None);
        }
    }
    let median: Vec<Option<f64>> = (0..n).map(|i| beside[i].map(|(o, h)| (o.abs() - half(i) - h).max(0.0))).collect();
    let median_side: Vec<f64> = beside.iter().map(|b| b.map_or(0.0, |(o, _)| o.signum())).collect();

    // Built up: enough buildings nearby, or housing or shops on the map within reach (the map
    // often has an estate's outline long before anyone has drawn its houses).
    let housing_near = |i: usize| {
        let (x, z) = (route.x[i], route.z[i]);
        HOUSING_PROBES.iter().any(|&(r, a): &(f64, f64)| {
            let (px, pz) = (x + r * a.cos(), z + r * a.sin());
            scene.residential.at(px, pz) || scene.commercial.at(px, pz)
        })
    };
    let urban: Vec<bool> = (0..n).map(|i| buildings.at_least_near(route.x[i], route.z[i], URBAN_REACH_M, URBAN_BUILDINGS) || housing_near(i)).collect();
    let mut stretch: Vec<Stretch> = (0..n)
        .map(|i| match (median[i].is_some(), urban[i]) {
            (true, true) => Stretch::Avenue,
            (true, false) => Stretch::Periurban,
            (false, true) => Stretch::Town,
            (false, false) => Stretch::Rural,
        })
        .collect();
    tidy(&mut stretch, (STRETCH_MIN_M / route.step).ceil() as usize);

    let mut heights: Vec<f64> = route.ele.iter().map(|&e| e as f64).collect();
    heights.sort_by(f64::total_cmp);
    let typical = heights.get(heights.len() / 2).copied().unwrap_or(0.0);
    RoadsidePlan { stretch, median, median_side, tropical: tropical_weight(route.lat0.abs(), typical) > 0.5, paint: paint_along(route), no_passing: no_passing(route), course }
}

// The props' sizes and spacings below are judgement calls, matched by eye to the test route's
// streets (see the module comment). The spacing of lamps and palms is a look, not a measurement.

/// Lamps stand this far apart along an avenue or a town street, the first this far in.
const LAMP_SPACING_M: f64 = 38.0;
const LAMP_START_M: f64 = 19.0;
/// An avenue's median needs to be this wide for lamps, and for palms.
const LAMP_MEDIAN_M: f64 = 1.5;
const PALM_MEDIAN_M: f64 = 2.0;
/// Palms down the median, the first this far in; a bush halfway between where it is wide enough.
const PALM_SPACING_M: f64 = 12.0;
const PALM_START_M: f64 = 6.0;
const BUSH_MEDIAN_M: f64 = 3.0;
/// No median palm this close (along the road) to a lamp.
const LAMP_CLEAR_M: f64 = 3.0;
/// Palms along an avenue's outer side: this far apart, this far beyond the road's edge.
const OUTER_SPACING_M: f64 = 24.0;
const OUTER_SET_BACK_M: f64 = 5.0;
/// A town street's lamps stand this far beyond the road's edge (beyond the pavement on a road ride).
const TOWN_LAMP_SET_BACK: (f64, f64) = (0.8, 2.8);
/// A median barrier stands at this offset where the median is too narrow to be centred in.
const JERSEY_NARROW_M: f64 = 1.0;
const JERSEY_SET_BACK_M: f64 = 0.5;

/// Where a prop stands `offset` metres to one side (`side`: +1 the rider's right) of the route,
/// `d` metres along it: its position and the yaw that turns a model's −x towards the road.
fn beside_route(route: &Route, d: f64, side: f64, offset: f64) -> ((f64, f64), f64) {
    let i = ((d / route.step).round() as usize).min(route.n - 1);
    let (tx, tz) = tangent(route, i);
    let p = route.sample_at(d);
    let heading = tx.atan2(tz);
    // Models have the road on their −x side: turned by `heading` that faces the rider's right,
    // so a prop on the right is turned round.
    let yaw = if side > 0.0 { heading + std::f64::consts::PI } else { heading };
    ((p.x - tz * side * offset, p.z + tx * side * offset), yaw)
}

/// The distances `start, start + spacing, …` along the route, short of its end. On a loop
/// they carry on round past the line and wrap, stopping short of the first one again, so the
/// spacing holds across the line and nothing doubles up there.
fn every(route: &Route, start: f64, spacing: f64) -> impl Iterator<Item = f64> {
    let (total, closed) = (route.total, route.closed);
    let end = if closed { total + start } else { total };
    (0..).map(move |k| start + k as f64 * spacing).take_while(move |&d| d < end).map(move |d| if closed && d >= total { d - total } else { d })
}

/// Whether a prop at `p` stands clear of the roads that cross or leave the route there: not
/// within a metre of any road strip that is not running alongside the route (the carriageways
/// alongside — the other side of a divided road — are what lamps and palms stand between).
fn clear_of_side_roads(world: &super::World, i: usize, p: (f64, f64)) -> bool {
    use super::scenery::to_segment;
    use super::CHUNK;
    let (tx, tz) = tangent(&world.route, i);
    let (cx, cz) = ((p.0 / CHUNK).floor() as i32, (p.1 / CHUNK).floor() as i32);
    world.scene.roads_in(cx, cz).all(|s| {
        let (dx, dz) = (s.b.0 - s.a.0, s.b.1 - s.a.1);
        let len = dx.hypot(dz);
        let alongside = len > 1e-6 && ((dx * tx + dz * tz) / len).abs() >= PARALLEL_COS;
        alongside || to_segment(p, s.a, s.b) > s.half + 1.0
    })
}

/// The sample index at `d` metres along.
fn sample(route: &Route, d: f64) -> usize {
    ((d / route.step).round() as usize).min(route.n - 1)
}

/// Where a made-up median barrier gives way to a mapped one: any mapped section this close.
/// Judgement call (vacagrande, #96): about a barrier section's length.
const MAPPED_JERSEY_CLEAR_M: f64 = 5.0;

/// The real things from the map (`opendata.rs`) standing along the route, laid out like
/// `World::barriers()`: street lamps (their arm over the road), power line towers and poles,
/// poles seen by Mapillary, mapped median barriers and water towers. On every route; each is left
/// out where it would stand in the road (a position error) or on a bridge, in a tunnel or by a trail.
pub(super) fn real_props(world: &super::World) -> Vec<[f32; 7]> {
    use super::barriers::{JERSEY, LAMP_SINGLE, POLE, TOWER, WATER_TOWER};
    use super::OPEN;
    let Some(o) = world.open() else { return Vec::new() };
    let route = &*world.route;
    let kinds = world.field.kinds();
    let open = |i: usize| kinds.get(i).is_none_or(|&k| k == OPEN) && world.scene.trails.get(i).is_none_or(Option::is_none);
    let mut out = Vec::new();
    let mut stand = |(x, z): (f64, f64), i: usize, yaw: f64, look: usize| {
        out.push([x as f32, world.field.surface(x, z).0 as f32, z as f32, yaw as f32, (i as f64 * route.step) as f32, look as f32, 0.0]);
    };
    for s in &o.lamps {
        if s.dist < world.half_width(s.sample) + 0.5 || !open(s.sample) {
            continue;
        }
        let (tx, tz) = tangent(route, s.sample);
        let right = (s.at.0 - route.x[s.sample]) * -tz + (s.at.1 - route.z[s.sample]) * tx;
        // Models have the road on their −x side: one on the right is turned round (`beside_route`).
        let heading = tx.atan2(tz);
        stand(s.at, s.sample, if right > 0.0 { heading + std::f64::consts::PI } else { heading }, LAMP_SINGLE);
    }
    for (s, heading) in &o.jersey {
        if s.dist >= world.half_width(s.sample) + 0.3 {
            stand(s.at, s.sample, *heading, JERSEY);
        }
    }
    for s in &o.water_towers {
        stand(s.at, s.sample, 0.0, WATER_TOWER);
    }
    for s in o.supports.iter().filter(|s| s.near) {
        stand(s.at, s.sample, s.heading, if s.tower { TOWER } else { POLE });
    }
    for s in &o.poles {
        if s.dist >= world.half_width(s.sample) + 1.0 && open(s.sample) {
            let (tx, tz) = tangent(route, s.sample);
            stand(s.at, s.sample, tx.atan2(tz), POLE);
        }
    }
    out
}

/// The tropical roadside props along the route, laid out like `World::barriers()`
/// (`[x, y, z, yaw, distance along, look, pitch]`): double lamps down an avenue's median,
/// single lamps along a town street, concrete barriers down an open divided road.
pub(super) fn props(world: &super::World, plan: &RoadsidePlan) -> Vec<[f32; 7]> {
    use super::barriers::{JERSEY, LAMP_DOUBLE, LAMP_SINGLE, SECTION_M};
    use super::OPEN;
    let route = &*world.route;
    let kinds = world.field.kinds();
    // Open ground, and a road rather than a trail.
    let open = |i: usize| kinds.get(i).is_none_or(|&k| k == OPEN) && world.scene.trails.get(i).is_none_or(Option::is_none);
    let mut out = Vec::new();
    // Real lamps and median barriers (`real_props`) stand where they are mapped; the made-up
    // ones only fill the gaps between them.
    let real_lamps: Vec<f64> = world.open().map_or_else(Vec::new, |o| o.lamps.iter().map(|s| s.sample as f64 * route.step).collect());
    let near_real_lamp = |d: f64| real_lamps.iter().any(|&r| (r - d).abs() < LAMP_SPACING_M / 2.0);
    let mapped_jersey: Vec<(f64, f64)> = world.open().map_or_else(Vec::new, |o| o.jersey.iter().map(|(s, _)| s.at).collect());
    let mut put = |d: f64, side: f64, offset: f64, look: usize, pitch: f64| {
        let ((x, z), yaw) = beside_route(route, d, side, offset);
        if !clear_of_side_roads(world, sample(route, d), (x, z)) {
            return;
        }
        let y = world.field.surface(x, z).0;
        out.push([x as f32, y as f32, z as f32, yaw as f32, d as f32, look as f32, pitch as f32]);
    };
    for d in every(route, LAMP_START_M, LAMP_SPACING_M) {
        let i = sample(route, d);
        if !open(i) || near_real_lamp(d) {
            continue;
        }
        match plan.stretch[i] {
            Stretch::Avenue => {
                if let Some(m) = plan.median[i].filter(|&m| m >= LAMP_MEDIAN_M) {
                    put(d, plan.median_side[i], world.half_width(i) + m / 2.0, LAMP_DOUBLE, 0.0);
                }
            }
            Stretch::Town => {
                let set_back = if plan.course == Course::Road { TOWN_LAMP_SET_BACK.1 } else { TOWN_LAMP_SET_BACK.0 };
                put(d, 1.0, world.half_width(i) + set_back, LAMP_SINGLE, 0.0);
            }
            _ => {}
        }
    }
    for d in every(route, SECTION_M / 2.0, SECTION_M) {
        let i = sample(route, d);
        if !open(i) || plan.stretch[i] != Stretch::Periurban || plan.median_side[i] == 0.0 {
            continue;
        }
        let offset = match plan.median[i] {
            Some(m) if m >= JERSEY_NARROW_M => world.half_width(i) + m / 2.0,
            _ => world.half_width(i) + JERSEY_SET_BACK_M,
        };
        let climb = (route.sample_at(d + SECTION_M / 2.0).ele - route.sample_at(d - SECTION_M / 2.0).ele).atan2(SECTION_M);
        let side = plan.median_side[i];
        let (spot, _) = beside_route(route, d, side, offset);
        if mapped_jersey.iter().any(|m| (m.0 - spot.0).hypot(m.1 - spot.1) < MAPPED_JERSEY_CLEAR_M) {
            continue;
        }
        put(d, side, offset, JERSEY, if side > 0.0 { climb } else { -climb });
    }
    out
}

/// The palms and bushes of the tropical roadside standing in chunk `(cx, cz)`, as tree
/// entries (`[x, y, z, yaw, width scale, height scale, kind, shade]`): down an avenue's median
/// (bushes instead where it is too high for palms), and along its outer side.
pub(super) fn median_plants(world: &super::World, plan: &RoadsidePlan, cx: i32, cz: i32) -> Vec<(u8, [f32; super::TREE_FLOATS])> {
    use super::height::hash2;
    use super::trees::{BUSH, PALM};
    use super::{CHUNK, OPEN};
    let route = &*world.route;
    let kinds = world.field.kinds();
    let in_chunk = |(x, z): (f64, f64)| (x / CHUNK).floor() as i32 == cx && (z / CHUNK).floor() as i32 == cz;
    let lamp_near = |d: f64| {
        let k = ((d - LAMP_START_M) / LAMP_SPACING_M).round();
        (d - (LAMP_START_M + k * LAMP_SPACING_M)).abs() < LAMP_CLEAR_M
    };
    let mut out = Vec::new();
    let mut grow = |(x, z): (f64, f64), kind: u8, d: f64| {
        let seed = (d * 10.0) as i32;
        let r = |salt: i32| hash2(seed.wrapping_mul(31).wrapping_add(salt), cx.wrapping_mul(17) ^ cz.wrapping_sub(salt));
        let y = world.field.surface(x, z).0 - 0.2;
        let width = 0.85 + r(3) * 0.3;
        let tall = width * (0.92 + r(4) * 0.2);
        out.push((kind, [x as f32, y as f32, z as f32, (r(7) * std::f64::consts::TAU) as f32, width as f32, tall as f32, kind as f32, (0.85 + r(5) * 0.3) as f32]));
    };
    // No plant grows through a real lamp, tower or pole.
    let real: Vec<(f64, f64)> = world.open().map_or_else(Vec::new, |o| o.standing().collect());
    let clear_of_real = |p: (f64, f64)| real.iter().all(|r| (r.0 - p.0).hypot(r.1 - p.1) >= LAMP_CLEAR_M);
    let palm_or_bush = |i: usize| if tropical_weight(route.lat0.abs(), route.ele[i] as f64) > 0.5 { PALM } else { BUSH };
    for d in every(route, PALM_START_M, PALM_SPACING_M / 2.0) {
        let i = sample(route, d);
        if plan.stretch[i] != Stretch::Avenue || kinds.get(i).is_some_and(|&k| k != OPEN) {
            continue;
        }
        let Some(m) = plan.median[i].filter(|&m| m >= PALM_MEDIAN_M) else { continue };
        // Every other spot is a palm; the ones between are bushes where the median is wide.
        let palm_spot = ((d - PALM_START_M) / (PALM_SPACING_M / 2.0)).round() as i64 % 2 == 0;
        let kind = if palm_spot { palm_or_bush(i) } else { BUSH };
        if (!palm_spot && m < BUSH_MEDIAN_M) || (palm_spot && lamp_near(d)) {
            continue;
        }
        let (p, _) = beside_route(route, d, plan.median_side[i], world.half_width(i) + m / 2.0);
        if in_chunk(p) && clear_of_side_roads(world, i, p) && clear_of_real(p) {
            grow(p, kind, d);
        }
    }
    for d in every(route, PALM_START_M, OUTER_SPACING_M) {
        let i = sample(route, d);
        if plan.stretch[i] != Stretch::Avenue || plan.median_side[i] == 0.0 || kinds.get(i).is_some_and(|&k| k != OPEN) {
            continue;
        }
        let (p, _) = beside_route(route, d, -plan.median_side[i], world.half_width(i) + OUTER_SET_BACK_M);
        if !in_chunk(p) {
            continue;
        }
        let clear = !world.buildings.near(p.0, p.1, 2.0) && world.scene.roads_in(cx, cz).all(|s| super::scenery::to_segment(p, s.a, s.b) > s.half + 1.6);
        if clear && clear_of_real(p) {
            grow(p, palm_or_bush(i), d);
        }
    }
    out
}

/// Walls along housing estates: looked for every `WALL_STEP_M` along the route, from
/// `WALL_FROM_M` to `WALL_TO_M` beyond the road's edge in 1 m steps.
/// Judgement call: fine enough that a wall follows an estate's edge as it bends, and short
/// runs are dropped so a corner of housing land doesn't get a stub of wall.
const WALL_STEP_M: f64 = 2.5;
const WALL_FROM_M: f64 = 3.0;
const WALL_TO_M: f64 = 60.0;
/// Wall points further apart than this start a new run; runs shorter than this are dropped.
const WALL_JOIN_M: f64 = 4.0;
const WALL_MIN_M: f64 = 20.0;

/// The pieces of `run` whose segments have their middle in chunk `(cx, cz)`.
fn pieces_in(run: &[(f64, f64)], cx: i32, cz: i32) -> Vec<Vec<(f64, f64)>> {
    use super::CHUNK;
    let mut out: Vec<Vec<(f64, f64)>> = Vec::new();
    let mut open = false;
    for w in run.windows(2) {
        let mid = ((w[0].0 + w[1].0) / 2.0, (w[0].1 + w[1].1) / 2.0);
        let inside = (mid.0 / CHUNK).floor() as i32 == cx && (mid.1 / CHUNK).floor() as i32 == cz;
        match (inside, open) {
            (true, true) => out.last_mut().expect("an open piece").push(w[1]),
            (true, false) => out.push(vec![w[0], w[1]]),
            _ => {}
        }
        open = inside;
    }
    out
}

/// Walls along the edge of housing estates that face the road, standing in chunk `(cx, cz)`,
/// as runs of points: on an avenue, an open divided road or a town street, never on the median
/// side, at the first spot out from the road that is in a residential area and clear of roads,
/// buildings and mapped walls and hedges.
pub(super) fn walls(world: &super::World, plan: &RoadsidePlan, cx: i32, cz: i32) -> Vec<Vec<(f64, f64)>> {
    use super::scenery::to_segment;
    use super::{CHUNK, OPEN};
    let route = &*world.route;
    let (kinds, scene) = (world.field.kinds(), &world.scene);
    // Only route samples near the chunk can put a wall in it.
    let margin = WALL_TO_M + 15.0;
    let (x0, z0) = (cx as f64 * CHUNK - margin, cz as f64 * CHUNK - margin);
    let (x1, z1) = ((cx + 1) as f64 * CHUNK + margin, (cz + 1) as f64 * CHUNK + margin);
    let near = |i: usize| (x0..=x1).contains(&route.x[i]) && (z0..=z1).contains(&route.z[i]);
    let clear = |p: (f64, f64)| {
        let (qx, qz) = ((p.0 / CHUNK).floor() as i32, (p.1 / CHUNK).floor() as i32);
        !world.buildings.covers(p.0, p.1) && !scene.near_mapped_boundary(p.0, p.1) && scene.roads_in(qx, qz).all(|s| to_segment(p, s.a, s.b) > s.half + 1.0)
    };
    let length = |run: &[(f64, f64)]| run.windows(2).map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1)).sum::<f64>();
    let mut out = Vec::new();
    for side in [1.0f64, -1.0] {
        let mut run: Vec<(f64, f64)> = Vec::new();
        let mut finish = |run: &mut Vec<(f64, f64)>| {
            if length(run) >= WALL_MIN_M {
                out.extend(pieces_in(run, cx, cz));
            }
            run.clear();
        };
        for d in every(route, 0.0, WALL_STEP_M) {
            let i = sample(route, d);
            let here = near(i) && matches!(plan.stretch[i], Stretch::Avenue | Stretch::Periurban | Stretch::Town) && kinds.get(i).is_none_or(|&k| k == OPEN) && plan.median_side[i] != side;
            // The estate's edge: the first step out from the road that goes from outside the
            // housing to inside it. Where the road itself is in the housing (a village mapped
            // whole), there is no edge facing it.
            let spot = if here {
                let probes: Vec<(f64, f64)> = (0..).map(|k| WALL_FROM_M + k as f64).take_while(|&o| o <= WALL_TO_M).map(|o| beside_route(route, d, side, world.half_width(i) + o).0).collect();
                let inside: Vec<bool> = probes.iter().map(|p| scene.residential.at(p.0, p.1)).collect();
                if inside.first().copied().unwrap_or(true) {
                    None
                } else {
                    (1..probes.len()).find(|&k| inside[k] && !inside[k - 1]).map(|k| probes[k]).filter(|&p| clear(p))
                }
            } else {
                None
            };
            match spot {
                Some(p) if run.last().is_none_or(|q| (q.0 - p.0).hypot(q.1 - p.1) <= WALL_JOIN_M) => run.push(p),
                Some(p) => {
                    finish(&mut run);
                    run.push(p);
                }
                None => finish(&mut run),
            }
        }
        finish(&mut run);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpx::{build_route, RawPoint, M_PER_DEG};

    fn ring(length_m: f64) -> Route {
        let r = length_m / std::f64::consts::TAU;
        let steps = (length_m / 2.0) as usize;
        let pts: Vec<RawPoint> = (0..=steps)
            .map(|k| {
                let a = k as f64 / steps as f64 * std::f64::consts::TAU;
                RawPoint { lat: -2.07 + r * a.sin() / M_PER_DEG, lon: -79.87 + r * a.cos() / M_PER_DEG, ele: Some(5.0) }
            })
            .collect();
        build_route("ring", &pts).unwrap()
    }

    #[test]
    fn spacing_round_a_loop_leaves_no_gap_at_the_seam() {
        let route = ring(1000.0);
        assert!(route.closed);
        let mut ds: Vec<f64> = every(&route, 19.0, 38.0).collect();
        ds.sort_by(f64::total_cmp);
        // Every gap round the loop, the one across the line included, is at most one spacing.
        let gaps: Vec<f64> = ds.windows(2).map(|w| w[1] - w[0]).chain([route.total - ds[ds.len() - 1] + ds[0]]).collect();
        assert!(gaps.iter().all(|&g| g > 0.0 && g <= 38.0 + 1e-6), "gaps {gaps:?}");
    }
}
