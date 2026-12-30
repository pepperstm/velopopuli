//! Climates and the plants that grow in them (`world/climate.rs`, `world/trees.rs`).

use std::sync::Arc;

use velopopuli_core::gpx::{build_route, RawPoint, Route, M_PER_DEG};
use velopopuli_core::world::{climate_at, dryness_at, World, CHUNK, TREE_FLOATS};

#[test]
fn places_have_their_climates() {
    for (place, lat, lon, want) in [
        ("London", 51.51, -0.13, "Cfb"),
        ("Seville", 37.39, -5.98, "Csa"),
        ("Phoenix", 33.45, -112.07, "BWh"),
        ("Alice Springs", -23.70, 133.88, "BWh"),
        ("Manaus", -3.12, -60.02, "Af"),
        ("Helsinki", 60.17, 24.94, "Dfb"),
    ] {
        assert_eq!(climate_at(lat, lon).map(|k| k.code()), Some(want), "{place}");
    }
    assert_eq!(climate_at(30.0, -40.0), None, "mid-Atlantic");
}

#[test]
fn deserts_look_parched_and_oceanic_climates_green() {
    assert!(dryness_at(33.45, -112.07) > 0.7, "Phoenix");
    assert!(dryness_at(51.51, -0.13) < 0.05, "London");
}

/// A straight 3 km route north from `(lat, lon)`, with no map.
fn world_at(lat: f64, lon: f64) -> (Arc<Route>, World) {
    let pts: Vec<RawPoint> = (0..=300).map(|i| RawPoint { lat: lat + i as f64 * 10.0 / M_PER_DEG, lon, ele: Some(300.0) }).collect();
    let route = Arc::new(build_route("climate", &pts).unwrap());
    (route.clone(), World::new(route, None, 0.0))
}

/// The kinds of tree grown in the chunks along the route, and how many trees in all.
fn trees(lat: f64, lon: f64) -> (Vec<u8>, usize) {
    let (route, world) = world_at(lat, lon);
    let mut kinds = Vec::new();
    for d in [500.0, 1500.0, 2500.0] {
        let p = route.sample_at(d);
        let (cx, cz) = ((p.x / CHUNK).floor() as i32, (p.z / CHUNK).floor() as i32);
        for c in cx - 1..=cx + 1 {
            kinds.extend(world.chunk(c, cz).trees.chunks(TREE_FLOATS).map(|t| t[6] as u8));
        }
    }
    let n = kinds.len();
    kinds.sort();
    kinds.dedup();
    (kinds, n)
}

#[test]
fn each_climate_grows_its_own_plants() {
    use velopopuli_core::world::{TREE_ACACIA as ACACIA, TREE_BAMBOO as BAMBOO, TREE_CACTUS as CACTUS, TREE_EUCALYPTUS as EUCALYPTUS, TREE_OLIVE as OLIVE};
    assert!(trees(33.45, -112.3).0.contains(&CACTUS), "cacti near Phoenix");
    assert!(trees(-35.30, 149.13).0.contains(&EUCALYPTUS), "gum trees near Canberra");
    assert!(trees(37.60, -4.8).0.contains(&OLIVE), "olives in Andalusia");
    assert!(trees(-1.5, 36.9).0.contains(&ACACIA), "acacias on the savanna near Nairobi");
    assert!(trees(25.0, 113.0).0.contains(&BAMBOO), "bamboo in southern China");
    let (kinds, _) = trees(47.0, 8.0);
    assert!(kinds.iter().all(|&k| k <= 5), "the Swiss lowlands keep their trees: {kinds:?}");
}

#[test]
fn deserts_have_few_trees() {
    let (_, desert) = trees(33.45, -112.3);
    let (_, green) = trees(47.0, 8.0);
    assert!(desert * 3 < green, "{desert} in the desert, {green} in Switzerland");
}

#[test]
fn the_new_plants_have_their_shapes() {
    use velopopuli_core::world::{sprite_frame, TREE_ACACIA, TREE_BAMBOO, TREE_CACTUS, TREE_DRY_SHRUB, TREE_EUCALYPTUS, TREE_OLIVE};
    let [_, _, top] = sprite_frame(TREE_EUCALYPTUS);
    assert!(top > 11.0, "a gum tree stands tall: {top}");
    let [w, _, top] = sprite_frame(TREE_ACACIA);
    assert!(w > 3.5 && top < 6.0, "an acacia is wide and flat: {w} by {top}");
    let [_, _, top] = sprite_frame(TREE_OLIVE);
    assert!(top < 6.0, "an olive is low: {top}");
    let [w, _, top] = sprite_frame(TREE_CACTUS);
    assert!(w < 1.5 && top > 5.0, "a cactus is a column: {w} by {top}");
    let [_, _, top] = sprite_frame(TREE_DRY_SHRUB);
    assert!(top < 2.0, "scrub is low: {top}");
    let [_, _, top] = sprite_frame(TREE_BAMBOO);
    assert!(top > 8.0, "bamboo is tall: {top}");
}
