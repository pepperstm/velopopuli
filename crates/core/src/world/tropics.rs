//! Where the lowland tropics are, and the Americas: what decides palms and rain trees, and
//! the tropical roadside, and yellow road paint. Outside both, nothing changes.

use super::height::smoothstep;

/// Latitudes (degrees from the equator) over which the tropics fade out: either side of the
/// tropics of Cancer and Capricorn (23.4°). The fade is a judgement call, so a route just over
/// the line isn't a different world from one just inside it.
const TROPIC_LAT: (f64, f64) = (21.0, 25.0);
/// Heights (metres) over which the lowlands give way to highland country. Judgement call: #98
/// put the line at about 1,200 m, and the fade either side keeps it from being a hard edge.
const LOWLAND_M: (f64, f64) = (900.0, 1500.0);
/// Longitudes of the Americas, west to east, roughly: clear of Asia and the Pacific on one
/// side, and of Europe and Africa on the other. Judgement call, and only for a point that is in
/// no country (out at sea): anywhere else the country decides.
const AMERICAS_LON: (f64, f64) = (-170.0, -30.0);

/// How tropical a place is, from 0 (not at all) to 1: in the lowland tropics, blending out
/// towards the tropics' edge and up into the highlands. `lat_abs` is degrees from the equator.
pub fn tropical_weight(lat_abs: f64, height: f64) -> f64 {
    (1.0 - smoothstep(TROPIC_LAT.0, TROPIC_LAT.1, lat_abs)) * (1.0 - smoothstep(LOWLAND_M.0, LOWLAND_M.1, height))
}

/// Whether a place is in the Americas, where roads are painted with yellow centre lines: its
/// country's continent (`country.rs`), so French Guiana, which is France, is not.
pub fn in_americas(lat: f64, lon: f64) -> bool {
    super::country::country_at(lat, lon).map_or_else(|| (AMERICAS_LON.0..=AMERICAS_LON.1).contains(&lon), |c| c.in_americas())
}
