//! The real things from the map along a route (`world/opendata.rs`): lamps, power lines, cycle
//! lanes, median barriers and water towers. They are drawn on any route, so these tests ride in
//! the Alps; how the tropics' made-up props give way to them is in `tropics.rs`. Most of these
//! are vacagrande's tests from #96, moved here.

use std::sync::Arc;

use velopopuli_core::gpx::{build_route, RawPoint, Route, M_PER_DEG};
use velopopuli_core::types::Course;
use velopopuli_core::world::{Cycleway, OpenData, PowerLine, Road, RoadKind, Scenery, World, BARRIER_JERSEY, BARRIER_LAMP_SINGLE, BARRIER_POLE, BARRIER_TOWER, BARRIER_WATER_TOWER, CHUNK};

const ALPS: (f64, f64) = (45.0, 7.0);

/// A straight road heading north for 3 km.
fn straight() -> Arc<Route> {
    let pts: Vec<RawPoint> = (0..=300).map(|i| RawPoint { lat: ALPS.0 + i as f64 * 10.0 / M_PER_DEG, lon: ALPS.1, ele: Some(500.0) }).collect();
    Arc::new(build_route("straight", &pts).unwrap())
}

/// `(x metres east of the road, metres along it)` → `[lat, lon]`.
fn geo(route: &Route, pts: &[(f64, f64)]) -> Vec<[f64; 2]> {
    pts.iter()
        .map(|&(x, along)| {
            let p = route.sample_at(along);
            let (lat, lon) = route.to_lat_lon(p.x + x, p.z);
            [lat, lon]
        })
        .collect()
}

/// The route's own road on the map, so the world knows its width.
fn map(route: &Route) -> Scenery {
    Scenery { roads: vec![Road { kind: RoadKind::Main, oneway: false, line: geo(route, &[(0.0, 0.0), (0.0, 3000.0)]) }], ..Default::default() }
}

fn world_with(extras: impl Fn(&Route) -> OpenData, course: Course) -> (Arc<Route>, World) {
    let route = straight();
    let data = extras(&route);
    let world = World::with_map(route.clone(), None, 0.0, Some(&map(&route)), &[]).with_open_data(&data).with_roadside(course);
    (route, world)
}

fn at(route: &Route, d: f64) -> usize {
    ((d / route.step).round() as usize).min(route.n - 1)
}

fn chunk_row(route: &Route, d: f64) -> i32 {
    (route.sample_at(d).z / CHUNK).floor() as i32
}

fn of_look(world: &World, look: usize) -> Vec<[f32; 7]> {
    world.barriers().into_iter().filter(|e| e[5] as usize == look).collect()
}

fn near(e: &[f32; 7], x: f64, z: f64) -> bool {
    ((e[0] as f64) - x).abs() < 0.5 && ((e[2] as f64) - z).abs() < 0.5
}

mod lamps {
    use super::*;

    fn three(route: &Route) -> OpenData {
        OpenData { lamps: geo(route, &[(-12.0, 200.0), (-12.0, 260.0), (-12.0, 320.0)]), ..Default::default() }
    }

    #[test]
    fn real_lamps_stand_where_mapped_outside_the_tropics_too() {
        let (route, world) = world_with(three, Course::Race);
        let singles = of_look(&world, BARRIER_LAMP_SINGLE);
        for d in [200.0, 260.0, 320.0] {
            let p = route.sample_at(d);
            assert!(singles.iter().any(|l| near(l, p.x - 12.0, p.z)), "a lamp at {d} m");
        }
    }

    #[test]
    fn a_lamp_mapped_in_the_road_is_left_out() {
        let (route, world) = world_with(|r| OpenData { lamps: geo(r, &[(1.0, 1500.0)]), ..Default::default() }, Course::Race);
        let p = route.sample_at(1500.0);
        assert!(!of_look(&world, BARRIER_LAMP_SINGLE).iter().any(|e| near(e, p.x + 1.0, p.z)));
    }

    #[test]
    fn nothing_from_the_map_means_nothing_new() {
        let (_, with) = world_with(|_| OpenData::default(), Course::Race);
        assert!(with.open().is_none());
        let plain = World::with_map(straight(), None, 0.0, Some(&map(&straight())), &[]).with_roadside(Course::Race);
        assert_eq!(with.barriers().len(), plain.barriers().len());
    }
}

mod power_lines {
    use super::*;

    fn a_line(route: &Route) -> OpenData {
        let pts = [(40.0, 100.0), (40.0, 400.0), (40.0, 700.0), (0.0, 1500.0)];
        OpenData {
            power_lines: vec![PowerLine { voltage_kind: "line".into(), points: geo(route, &pts), supports: vec!["tower".into(); 4] }],
            poles: geo(route, &[(9.0, 2200.0)]),
            ..Default::default()
        }
    }

    #[test]
    fn towers_stand_on_their_mapped_spots() {
        let (route, world) = world_with(a_line, Course::Race);
        let towers = of_look(&world, BARRIER_TOWER);
        for d in [100.0, 400.0, 700.0] {
            let p = route.sample_at(d);
            assert!(towers.iter().any(|t| near(t, p.x + 40.0, p.z)), "a tower at {d} m");
        }
        assert_eq!(of_look(&world, BARRIER_POLE).len(), 1, "the pole seen by Mapillary");
    }

    #[test]
    fn wires_hang_between_towers() {
        let (route, world) = world_with(a_line, Course::Race);
        let (x, z0, z1) = (route.sample_at(250.0).x + 40.0, route.sample_at(100.0).z, route.sample_at(400.0).z);
        let cx = (x / CHUNK).floor() as i32;
        let high = (cx - 1..=cx + 1).any(|c| {
            world
                .chunk(c, chunk_row(&route, 250.0))
                .buildings
                .positions
                .chunks(3)
                .any(|q| ((q[0] as f64) - x).abs() < 8.0 && q[1] as f64 > 520.0 && (q[2] as f64) > z0.min(z1) && (q[2] as f64) < z0.max(z1))
        });
        assert!(high, "wires overhead between the towers");
    }

    #[test]
    fn no_tower_in_the_road() {
        let (route, world) = world_with(a_line, Course::Race);
        let i = at(&route, 1500.0);
        let tower = of_look(&world, BARRIER_TOWER).into_iter().min_by(|a, b| ((a[2] as f64) - route.z[i]).abs().total_cmp(&((b[2] as f64) - route.z[i]).abs())).unwrap();
        assert!(((tower[0] as f64) - route.x[i]).abs() >= world.half_width(i) + 1.0, "moved off the road: {}", tower[0]);
    }
}

mod cycle_lanes {
    use super::*;

    /// The laid-road vertices beside the route at 500 m, as `(metres out from the road's edge, west side?, green?)`.
    fn beside_500(route: &Route, world: &World) -> Vec<(f64, bool, bool)> {
        let i = at(route, 500.0);
        let (x, z, half) = (route.x[i], route.z[i], world.half_width(i));
        let cx = (x / CHUNK).floor() as i32;
        (cx - 1..=cx + 1)
            .flat_map(|c| {
                let m = world.chunk(c, chunk_row(route, 500.0)).roads;
                m.positions
                    .chunks(3)
                    .zip(m.colors.chunks(3))
                    .filter(|(p, _)| ((p[2] as f64) - z).abs() < 15.0)
                    .map(|(p, c)| ((p[0] as f64 - x).abs() - half, (p[0] as f64) < x, c[1] > 0.15 && c[1] > 2.0 * c[0] && c[1] > 2.0 * c[2]))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    #[test]
    fn a_cycle_track_beside_the_road_is_drawn_on_its_side() {
        let (route, world) = world_with(|r| OpenData { cycleways: vec![Cycleway { line: geo(r, &[(-6.0, 100.0), (-6.0, 900.0)]), on_road: None }], ..Default::default() }, Course::Race);
        let v = beside_500(&route, &world);
        assert!(v.iter().any(|&(out, west, green)| green && west && out > 0.0 && out < 1.9), "a green lane on the west side");
        assert!(!v.iter().any(|&(_, west, green)| green && !west), "none on the east side");
    }

    #[test]
    fn a_lane_tagged_on_the_road_follows_the_way_it_is_drawn() {
        // The route's own road, drawn south (against the ride), with a lane on its right: the rider's left (west).
        let (route, world) = world_with(|r| OpenData { cycleways: vec![Cycleway { line: geo(r, &[(0.0, 900.0), (0.0, 100.0)]), on_road: Some([true, false]) }], ..Default::default() }, Course::Race);
        let v = beside_500(&route, &world);
        assert!(v.iter().any(|&(_, west, green)| green && west), "the lane on the west side");
        assert!(!v.iter().any(|&(_, west, green)| green && !west), "none on the east side");
    }

    #[test]
    fn a_lane_on_another_road_nearby_is_not_the_routes() {
        let (route, world) =
            world_with(|r| OpenData { cycleways: vec![Cycleway { line: geo(r, &[(-20.0, 100.0), (-20.0, 900.0)]), on_road: Some([true, true]) }], ..Default::default() }, Course::Race);
        assert!(!beside_500(&route, &world).iter().any(|&(_, _, green)| green));
    }
}

mod mapped_barriers {
    use super::*;

    #[test]
    fn mapped_median_barriers_and_water_towers_stand_where_mapped() {
        let (route, world) = world_with(|r| OpenData { jersey: vec![geo(r, &[(9.0, 1200.0), (9.0, 1300.0)])], water_towers: geo(r, &[(300.0, 1500.0)]), ..Default::default() }, Course::Race);
        let x = route.sample_at(1250.0).x + 9.0;
        let sections: Vec<[f32; 7]> = of_look(&world, BARRIER_JERSEY);
        assert!(sections.len() >= 33 && sections.len() <= 40, "{} sections along 100 m", sections.len());
        assert!(sections.iter().all(|s| ((s[0] as f64) - x).abs() < 0.6), "all on the mapped line");
        let p = route.sample_at(1500.0);
        assert!(of_look(&world, BARRIER_WATER_TOWER).iter().any(|e| near(e, p.x + 300.0, p.z)));
    }
}
