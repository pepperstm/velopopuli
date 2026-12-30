//! Which country a point is in, and what follows from that: which side of the road traffic keeps
//! to, and the continent. The regional choices in the world builder (field boundaries, road
//! paint) start from here rather than from boxes of latitude and longitude.
//!
//! The borders are Natural Earth's 1:10m countries (public domain), simplified to about 500 m
//! and built into the app as `data/countries.bin` by `scripts/countries.py`, which describes the
//! file. They are read once, the first time a place is looked up.

use std::sync::OnceLock;

/// The file `scripts/countries.py` writes.
static DATA: &[u8] = include_bytes!("../../data/countries.bin");

/// Natural Earth's `CONTINENT`, in the order `scripts/countries.py` numbers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Continent {
    Africa,
    Antarctica,
    Asia,
    Europe,
    NorthAmerica,
    Oceania,
    /// Natural Earth's "Seven seas (open ocean)": islands far out at sea.
    Ocean,
    SouthAmerica,
}

const CONTINENTS: [Continent; 8] =
    [Continent::Africa, Continent::Antarctica, Continent::Asia, Continent::Europe, Continent::NorthAmerica, Continent::Oceania, Continent::Ocean, Continent::SouthAmerica];

/// Where traffic keeps to the left, by ISO 3166-1 alpha-2 code. Source: the country table in
/// Wikipedia's "Left- and right-hand traffic" (read 29 December 2026); the codes are ours. Ascension
/// and Tristan da Cunha are left-hand too and come under SH. Gibraltar and the British Indian
/// Ocean Territory keep to the right, unlike the rest of the UK's territories.
const LEFT_HAND: [&str; 72] = [
    "AG", "AI", "AU", "BB", "BD", "BM", "BN", "BS", "BT", "BW", "CK", "CY", "DM", "FJ", "FK", "GB", "GD", "GG", "GS", "GY", "HK", "ID", "IE", "IM", "IN", "JE", "JM", "JP", "KE", "KI", "KN", "KY",
    "LC", "LK", "LS", "MO", "MS", "MT", "MU", "MV", "MW", "MY", "MZ", "NA", "NP", "NR", "NU", "NZ", "PG", "PK", "PN", "SB", "SC", "SG", "SH", "SR", "SZ", "TC", "TH", "TL", "TO", "TT", "TV", "TZ",
    "UG", "VC", "VG", "VI", "WS", "ZA", "ZM", "ZW",
];

/// The file's coordinates are in units of 1/SCALE degree (`scripts/countries.py`).
const SCALE: f64 = 10_000.0;
/// Each ring's edges are filed in bands of latitude this tall, so a lookup only tests the edges
/// near it. Judgement call: small enough that a band of a big country holds a few hundred edges.
const BAND_DEG: f64 = 0.25;
/// A point outside every country but this close to one (about 2 km) is taken to be in it: a road
/// along a coast can fall just outside the simplified (500 m) coastline, and a pier or causeway
/// stands out over the water. Judgement call.
const NEAR_DEG: f64 = 0.02;

/// A country from the built-in borders.
#[derive(Debug)]
pub struct Country {
    code: [u8; 2],
    pub continent: Continent,
    rings: Vec<Ring>,
}

impl Country {
    /// Its ISO 3166-1 alpha-2 code, such as "GB" or "EC".
    pub fn code(&self) -> &str {
        std::str::from_utf8(&self.code).unwrap_or("")
    }

    /// Whether its traffic keeps to the left (`LEFT_HAND`).
    pub fn drives_left(&self) -> bool {
        LEFT_HAND.contains(&self.code())
    }

    /// Whether it is in North or South America (Central America and the Caribbean count as North).
    pub fn in_americas(&self) -> bool {
        matches!(self.continent, Continent::NorthAmerica | Continent::SouthAmerica)
    }

    /// Whether a point is inside: an odd number of its rings contain it, so a hole (Lesotho
    /// inside South Africa) is outside.
    fn contains(&self, lon: f64, lat: f64) -> bool {
        self.rings.iter().filter(|r| r.contains(lon, lat)).count() % 2 == 1
    }
}

/// One outline or hole, as `(lon, lat)` points, closed (the last point is the first).
#[derive(Debug)]
struct Ring {
    points: Vec<(f64, f64)>,
    min: (f64, f64),
    max: (f64, f64),
    /// Per `BAND_DEG` band of latitude from `min.1`, the edges (by their first point) that reach into it.
    bands: Vec<Vec<u32>>,
}

impl Ring {
    fn new(points: Vec<(f64, f64)>) -> Ring {
        let min = points.iter().fold((f64::MAX, f64::MAX), |m, p| (m.0.min(p.0), m.1.min(p.1)));
        let max = points.iter().fold((f64::MIN, f64::MIN), |m, p| (m.0.max(p.0), m.1.max(p.1)));
        let mut ring = Ring { min, max, bands: vec![Vec::new(); ((max.1 - min.1) / BAND_DEG) as usize + 1], points };
        for k in 0..ring.points.len().saturating_sub(1) {
            let (a, b) = (ring.points[k].1, ring.points[k + 1].1);
            for band in ring.band(a.min(b))..=ring.band(a.max(b)) {
                ring.bands[band].push(k as u32);
            }
        }
        ring
    }

    fn band(&self, lat: f64) -> usize {
        (((lat - self.min.1) / BAND_DEG).max(0.0) as usize).min(self.bands.len() - 1)
    }

    /// Even-odd ray casting eastwards, over the edges in the point's band.
    fn contains(&self, lon: f64, lat: f64) -> bool {
        if lon < self.min.0 || lon > self.max.0 || lat < self.min.1 || lat > self.max.1 {
            return false;
        }
        let mut inside = false;
        for &k in &self.bands[self.band(lat)] {
            let ((x1, y1), (x2, y2)) = (self.points[k as usize], self.points[k as usize + 1]);
            if (y1 > lat) != (y2 > lat) && x1 + (lat - y1) * (x2 - x1) / (y2 - y1) > lon {
                inside = !inside;
            }
        }
        inside
    }

    /// The distance in degrees (longitude scaled by `lon_scale`) from a point to the nearest
    /// edge within `reach` of it, if any is.
    fn distance(&self, lon: f64, lat: f64, lon_scale: f64, reach: f64) -> Option<f64> {
        let reach_lon = reach / lon_scale.max(0.01);
        if lon < self.min.0 - reach_lon || lon > self.max.0 + reach_lon || lat < self.min.1 - reach || lat > self.max.1 + reach {
            return None;
        }
        let mut best: Option<f64> = None;
        for band in self.band(lat - reach)..=self.band(lat + reach) {
            for &k in &self.bands[band] {
                let ((x1, y1), (x2, y2)) = (self.points[k as usize], self.points[k as usize + 1]);
                let (ax, ay, bx, by) = ((x1 - lon) * lon_scale, y1 - lat, (x2 - lon) * lon_scale, y2 - lat);
                let (dx, dy) = (bx - ax, by - ay);
                let t = (-(ax * dx + ay * dy) / (dx * dx + dy * dy).max(1e-18)).clamp(0.0, 1.0);
                let d = (ax + t * dx).hypot(ay + t * dy);
                if d <= reach && best.is_none_or(|b| d < b) {
                    best = Some(d);
                }
            }
        }
        best
    }
}

/// A read position in `DATA`.
struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn byte(&mut self) -> u8 {
        self.at += 1;
        self.data[self.at - 1]
    }

    fn varint(&mut self) -> u64 {
        let (mut v, mut shift) = (0u64, 0);
        loop {
            let b = self.byte();
            v |= u64::from(b & 0x7F) << shift;
            if b & 0x80 == 0 {
                return v;
            }
            shift += 7;
        }
    }

    fn signed(&mut self) -> i64 {
        let v = self.varint();
        (v >> 1) as i64 ^ -((v & 1) as i64)
    }
}

/// Reads `DATA` (see `scripts/countries.py` for its layout).
fn parse(data: &[u8]) -> Vec<Country> {
    assert_eq!(&data[..4], b"VPC1", "countries.bin is not the format this reads");
    let mut r = Reader { data, at: 4 };
    (0..r.varint())
        .map(|_| {
            let code = [r.byte(), r.byte()];
            let continent = CONTINENTS[usize::from(r.byte()).min(CONTINENTS.len() - 1)];
            let rings = (0..r.varint())
                .map(|_| {
                    let (mut x, mut y) = (0i64, 0i64);
                    let points = (0..r.varint())
                        .map(|_| {
                            x += r.signed();
                            y += r.signed();
                            (x as f64 / SCALE, y as f64 / SCALE)
                        })
                        .collect();
                    Ring::new(points)
                })
                .collect();
            Country { code, continent, rings }
        })
        .collect()
}

/// All the countries in the built-in borders.
fn countries() -> &'static [Country] {
    static COUNTRIES: OnceLock<Vec<Country>> = OnceLock::new();
    COUNTRIES.get_or_init(|| parse(DATA))
}

/// The country a point is in, or the nearest within about 2 km (`NEAR_DEG`); `None` out at sea.
pub fn country_at(lat: f64, lon: f64) -> Option<&'static Country> {
    let all = countries();
    if let Some(c) = all.iter().find(|c| c.contains(lon, lat)) {
        return Some(c);
    }
    let lon_scale = lat.to_radians().cos();
    all.iter().filter_map(|c| c.rings.iter().filter_map(|r| r.distance(lon, lat, lon_scale, NEAR_DEG)).reduce(f64::min).map(|d| (c, d))).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(c, _)| c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(lat: f64, lon: f64) -> Option<&'static str> {
        country_at(lat, lon).map(Country::code)
    }

    #[test]
    fn places_are_in_their_countries() {
        for (lat, lon, want) in [
            (51.507, -0.128, "GB"), // London
            (50.951, 1.858, "FR"),  // Calais
            (46.204, 6.143, "CH"),  // Geneva, on the French border
            (46.193, 6.236, "FR"),  // Annemasse, just across it
            (45.050, 6.031, "FR"),  // Bourg-d'Oisans
            (59.913, 10.752, "NO"), // Oslo
            (59.329, 18.069, "SE"), // Stockholm
            (-29.31, 27.48, "LS"),  // Maseru: Lesotho, a hole in South Africa
            (-26.20, 28.04, "ZA"),  // Johannesburg
            (-2.170, -79.86, "EC"), // Samborondón
            (35.68, 139.69, "JP"),  // Tokyo
            (-18.14, 178.44, "FJ"), // Suva, near the antimeridian
            (36.14, -5.35, "GI"),   // Gibraltar
            (43.94, 12.45, "SM"),   // San Marino
            (40.71, -74.01, "US"),  // New York
            (4.93, -52.33, "FR"),   // Cayenne, French Guiana
        ] {
            assert_eq!(code(lat, lon), Some(want), "{lat}, {lon}");
        }
    }

    #[test]
    fn a_coast_road_just_off_the_simplified_coast_is_still_in_the_country() {
        // The seafront at Brighton, a few hundred metres either side of the coastline.
        assert_eq!(code(50.818, -0.137), Some("GB"));
        assert_eq!(code(50.812, -0.137), Some("GB"));
    }

    #[test]
    fn out_at_sea_is_nowhere() {
        assert_eq!(code(30.0, -40.0), None);
        assert_eq!(code(0.0, 0.0), None);
    }

    #[test]
    fn traffic_keeps_left_where_wikipedia_says() {
        let left = |lat, lon| country_at(lat, lon).unwrap().drives_left();
        assert!(left(51.507, -0.128) && left(35.68, 139.69) && left(-26.20, 28.04) && left(-33.87, 151.21));
        assert!(!left(36.14, -5.35), "Gibraltar keeps right");
        assert!(!left(48.86, 2.35) && !left(40.71, -74.01) && !left(-2.17, -79.86));
    }

    #[test]
    fn the_continent_is_the_home_countrys() {
        assert_eq!(country_at(48.86, 2.35).unwrap().continent, Continent::Europe);
        assert!(country_at(-2.17, -79.86).unwrap().in_americas());
        assert!(!country_at(4.93, -52.33).unwrap().in_americas(), "French Guiana is France");
    }

    #[test]
    fn every_left_hand_code_is_a_country_in_the_borders() {
        let all: Vec<&str> = countries().iter().map(Country::code).collect();
        for c in LEFT_HAND {
            assert!(all.contains(&c), "{c}");
        }
    }
}
