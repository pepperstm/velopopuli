//! Road paint by country (`world/paint.rs`): each family on a real place, a road over a border,
//! and solid yellow on the bends where yellow means no overtaking.

use std::sync::Arc;

use velopopuli_core::gpx::{build_route, RawPoint, Route, M_PER_DEG};
use velopopuli_core::types::Course;
use velopopuli_core::world::{country_at, paint_of, Paint, Road, RoadKind, Scenery, Surface, World, DOUBLE_YELLOW, SOLID_YELLOW, YELLOW, YELLOW_SHOULDERS};

fn paint(lat: f64, lon: f64) -> Paint {
    paint_of(country_at(lat, lon))
}

#[test]
fn each_country_paints_as_wikipedia_says() {
    let yellow_median = Paint::YellowCentre { median: true };
    for (place, lat, lon, want) in [
        ("Paris", 48.86, 2.35, Paint::White),
        ("Stockholm", 59.33, 18.07, Paint::White),
        ("London", 51.51, -0.13, Paint::White),
        ("Oslo", 59.91, 10.75, yellow_median),
        ("Denver", 39.74, -104.99, yellow_median),
        ("Toronto", 43.65, -79.38, yellow_median),
        ("Quito", -0.18, -78.47, yellow_median),
        ("Seoul", 37.57, 126.98, Paint::YellowCentre { median: false }),
        ("Helsinki", 60.17, 24.94, Paint::YellowNoPassing),
        ("Tokyo", 35.68, 139.69, Paint::YellowNoPassing),
        ("Wellington", -41.29, 174.78, Paint::YellowNoPassing),
        ("Buenos Aires", -34.60, -58.38, Paint::YellowNoPassing),
        ("Dublin", 53.35, -6.26, Paint::YellowShoulders),
        ("Tel Aviv", 32.09, 34.78, Paint::YellowShoulders),
        ("Santiago", -33.45, -70.67, Paint::White),
        ("Cayenne, France", 4.93, -52.33, Paint::White),
    ] {
        assert_eq!(paint(lat, lon), want, "{place}");
    }
    assert_eq!(paint_of(None), Paint::White, "out at sea");
}

/// A route through `(lat, lon)` points, interpolated every 10 m, on a mapped main road.
fn ride(points: &[(f64, f64)]) -> (Arc<Route>, World) {
    let mut pts = Vec::new();
    for w in points.windows(2) {
        let ((a_lat, a_lon), (b_lat, b_lon)) = (w[0], w[1]);
        let metres = ((b_lat - a_lat) * M_PER_DEG).hypot((b_lon - a_lon) * M_PER_DEG * a_lat.to_radians().cos());
        let n = (metres / 10.0).ceil() as usize;
        for k in 0..n {
            let t = k as f64 / n as f64;
            pts.push(RawPoint { lat: a_lat + (b_lat - a_lat) * t, lon: a_lon + (b_lon - a_lon) * t, ele: Some(50.0) });
        }
    }
    let &(lat, lon) = points.last().unwrap();
    pts.push(RawPoint { lat, lon, ele: Some(50.0) });
    let route = Arc::new(build_route("paint", &pts).unwrap());
    let line = route.lat.iter().zip(&route.lon).step_by(5).map(|(&lat, &lon)| [lat, lon]).collect();
    let map = Scenery { roads: vec![Road { kind: RoadKind::Main, oneway: false, line }], ..Default::default() };
    let world = World::with_map(route.clone(), None, 0.0, Some(&map), &[]).with_roadside(Course::Road);
    (route, world)
}

fn look_at(route: &Route, world: &World, d: f64) -> u8 {
    world.road().looks[((d / route.step).round() as usize).min(route.n - 1)]
}

#[test]
fn the_paint_changes_at_the_border() {
    // North over the Swedish-Norwegian border east of Halden, about 11 km, crossing at about 59.00° N.
    let (route, world) = ride(&[(58.95, 11.70), (59.05, 11.70)]);
    let first = look_at(&route, &world, 500.0);
    let last = look_at(&route, &world, route.total - 500.0);
    assert_eq!(first, Surface::Asphalt as u8, "white in Sweden");
    assert!(last == YELLOW || last == DOUBLE_YELLOW, "yellow in Norway: {last}");
}

#[test]
fn irish_shoulders_are_yellow() {
    let (route, world) = ride(&[(53.30, -7.50), (53.32, -7.50)]);
    assert_eq!(look_at(&route, &world, 1000.0), YELLOW_SHOULDERS);
}

#[test]
fn where_yellow_means_no_overtaking_it_is_on_the_bends() {
    // In Finland: 1.5 km north, a sharp turn east, 1.5 km east.
    let (route, world) = ride(&[(61.50, 25.00), (61.5135, 25.00), (61.5135, 25.03)]);
    let bend = route.total / 2.0;
    assert_eq!(look_at(&route, &world, bend), SOLID_YELLOW, "yellow on the bend");
    assert_eq!(look_at(&route, &world, 600.0), Surface::Asphalt as u8, "white on the straight");
    assert_eq!(look_at(&route, &world, route.total - 600.0), Surface::Asphalt as u8);
}
