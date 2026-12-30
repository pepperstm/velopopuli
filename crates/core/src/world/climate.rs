//! The climate at a place: its Köppen-Geiger class, from Beck et al. (2023), "High-resolution
//! (1 km) Köppen-Geiger maps for 1901–2099 based on constrained CMIP6 projections", Scientific
//! Data 10, 724 (CC BY 4.0), the 1991–2020 map. Built into the app as `data/climate.bin` by
//! `scripts/climate.py`, which says how the file is laid out and how it was made.
//!
//! The class decides which plants grow (`trees.rs`) and how dry the ground looks (`World::shade`).

use std::sync::OnceLock;

static DATA: &[u8] = include_bytes!("../../data/climate.bin");

/// A Köppen-Geiger class, numbered as in Beck et al.'s legend (1 Af to 30 EF).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Koppen(pub u8);

/// Beck et al.'s legend, in order from 1.
const CODES: [&str; 30] = [
    "Af", "Am", "Aw", "BWh", "BWk", "BSh", "BSk", "Csa", "Csb", "Csc", "Cwa", "Cwb", "Cwc", "Cfa", "Cfb", "Cfc", "Dsa", "Dsb", "Dsc", "Dsd", "Dwa", "Dwb", "Dwc", "Dwd", "Dfa", "Dfb", "Dfc", "Dfd",
    "ET", "EF",
];

impl Koppen {
    /// Its symbol, such as "Csa".
    pub fn code(self) -> &'static str {
        CODES.get(usize::from(self.0).wrapping_sub(1)).copied().unwrap_or("")
    }

    /// Tropical (A).
    pub fn tropical(self) -> bool {
        (1..=3).contains(&self.0)
    }

    /// Hot or cold desert (BW).
    pub fn desert(self) -> bool {
        matches!(self.0, 4 | 5)
    }

    /// Hot or cold steppe (BS).
    pub fn steppe(self) -> bool {
        matches!(self.0, 6 | 7)
    }

    /// Hot (h) rather than cold (k), for the dry climates.
    pub fn hot(self) -> bool {
        matches!(self.0, 4 | 6)
    }

    /// Dry summers (Cs): the Mediterranean climates, also California's, central Chile's, the
    /// Cape's and southern and western Australia's.
    pub fn mediterranean(self) -> bool {
        (8..=10).contains(&self.0)
    }

    /// Humid subtropical (Cfa, Cwa).
    pub fn humid_subtropical(self) -> bool {
        matches!(self.0, 11 | 14)
    }

    /// How parched the ground looks, from 0 (green all year) to 1 (desert). Judgement calls by
    /// group: deserts nearly bare, steppe dry grass, dry-summer and dry-winter climates a little
    /// browned, a savanna (Aw) between.
    pub fn dryness(self) -> f64 {
        match self.0 {
            4 | 5 => 0.9,
            6 | 7 => 0.55,
            3 => 0.3,
            8 | 17 => 0.3,
            9 | 11 | 12 | 18 | 21 => 0.15,
            _ => 0.0,
        }
    }
}

/// The class grid: `width` by `height` cells from 90° N and 180° W, each row as runs of
/// `(first column, class)`, sorted.
struct Grid {
    width: usize,
    height: usize,
    rows: Vec<Vec<(u32, u8)>>,
}

impl Grid {
    fn cell(&self, row: usize, col: usize) -> u8 {
        let runs = &self.rows[row];
        let k = runs.partition_point(|&(start, _)| start as usize <= col);
        runs.get(k.wrapping_sub(1)).map_or(0, |r| r.1)
    }

    /// Row and column of a place, and the fraction across the cell (for blending).
    fn locate(&self, lat: f64, lon: f64) -> (f64, f64) {
        let row = (90.0 - lat) / 180.0 * self.height as f64;
        let col = (lon + 180.0).rem_euclid(360.0) / 360.0 * self.width as f64;
        (row, col)
    }
}

fn varint(data: &[u8], at: &mut usize) -> u64 {
    let (mut v, mut shift) = (0u64, 0);
    loop {
        let b = data[*at];
        *at += 1;
        v |= u64::from(b & 0x7F) << shift;
        if b & 0x80 == 0 {
            return v;
        }
        shift += 7;
    }
}

/// Reads `DATA` (see `scripts/climate.py` for its layout).
fn parse(data: &[u8]) -> Grid {
    assert_eq!(&data[..4], b"VPK1", "climate.bin is not the format this reads");
    let mut at = 4;
    let width = varint(data, &mut at) as usize;
    let height = varint(data, &mut at) as usize;
    let rows = (0..height)
        .map(|_| {
            let runs = varint(data, &mut at) as usize;
            let mut col = 0u32;
            (0..runs)
                .map(|_| {
                    let class = data[at];
                    at += 1;
                    let start = col;
                    col += varint(data, &mut at) as u32;
                    (start, class)
                })
                .collect()
        })
        .collect();
    Grid { width, height, rows }
}

fn grid() -> &'static Grid {
    static GRID: OnceLock<Grid> = OnceLock::new();
    GRID.get_or_init(|| parse(DATA))
}

/// A sea cell this close (in cells) to land takes the nearest land's class: coasts and small
/// islands fall between cells. Judgement call.
const COAST_CELLS: i64 = 3;

/// The climate at a place, or `None` far out at sea.
pub fn climate_at(lat: f64, lon: f64) -> Option<Koppen> {
    let g = grid();
    let (row, col) = g.locate(lat, lon);
    let (row, col) = ((row as i64).clamp(0, g.height as i64 - 1), col as i64);
    let at = |dr: i64, dc: i64| {
        let r = (row + dr).clamp(0, g.height as i64 - 1) as usize;
        let c = (col + dc).rem_euclid(g.width as i64) as usize;
        g.cell(r, c)
    };
    if at(0, 0) != 0 {
        return Some(Koppen(at(0, 0)));
    }
    for reach in 1..=COAST_CELLS {
        let mut best: Option<(i64, u8)> = None;
        for dr in -reach..=reach {
            for dc in -reach..=reach {
                let class = at(dr, dc);
                let d = dr * dr + dc * dc;
                if class != 0 && best.is_none_or(|(b, _)| d < b) {
                    best = Some((d, class));
                }
            }
        }
        if let Some((_, class)) = best {
            return Some(Koppen(class));
        }
    }
    None
}

/// How parched the ground looks at a place (`Koppen::dryness`), blended between the four
/// nearest cells so there is no line where one class meets another.
pub fn dryness_at(lat: f64, lon: f64) -> f64 {
    let g = grid();
    let (row, col) = g.locate(lat, lon);
    let (r0, c0) = ((row - 0.5).floor(), (col - 0.5).floor());
    let (fr, fc) = (row - 0.5 - r0, col - 0.5 - c0);
    let dry = |dr: f64, dc: f64| {
        let r = ((r0 + dr) as i64).clamp(0, g.height as i64 - 1) as usize;
        let c = ((c0 + dc) as i64).rem_euclid(g.width as i64) as usize;
        match g.cell(r, c) {
            0 => None,
            k => Some(Koppen(k).dryness()),
        }
    };
    let corners = [(dry(0.0, 0.0), (1.0 - fr) * (1.0 - fc)), (dry(0.0, 1.0), (1.0 - fr) * fc), (dry(1.0, 0.0), fr * (1.0 - fc)), (dry(1.0, 1.0), fr * fc)];
    let (sum, weight) = corners.iter().filter_map(|&(d, w)| d.map(|d| (d * w, w))).fold((0.0, 0.0), |a, b| (a.0 + b.0, a.1 + b.1));
    if weight > 0.0 {
        sum / weight
    } else {
        climate_at(lat, lon).map_or(0.0, Koppen::dryness)
    }
}
