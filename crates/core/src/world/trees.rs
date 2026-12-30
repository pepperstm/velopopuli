//! Trees: a handful of kinds, each one shared low-poly model drawn many times over, and
//! which kind grows where.
//!
//! The mix follows the climate and continent first (`Climate::regional`: deserts, steppe, the
//! Mediterranean climates, Australia, the African savanna, tropical and subtropical Asia), and
//! otherwise altitude and latitude: conifers towards the tree line and in the north, broadleaf
//! woods in temperate lowlands, umbrella pines and cypresses in the south. Woods grow in stands
//! (a spruce plantation, a beech wood) rather than as a random mixture.

use super::climate::Koppen;
use super::country::{Continent, Country};
use super::height::{fbm, hash2, smoothstep};
use super::mesh::TriMesh;

/// Spruce or fir: a narrow stack of dark cones.
pub const SPRUCE: u8 = 0;
/// Pine: a tall bare trunk and a flattened crown at the top (Scots pine, or a stone pine in the south).
pub const PINE: u8 = 1;
/// Oak, beech and the like: a stout trunk and a broad rounded crown.
pub const BROADLEAF: u8 = 2;
/// Birch: a slim pale trunk and a light, narrow crown.
pub const BIRCH: u8 = 3;
/// A tall narrow column: cypress in the south, poplar elsewhere.
pub const COLUMN: u8 = 4;
/// A bush: no trunk, low and round.
pub const BUSH: u8 = 5;
/// A tall palm (coconut or royal palm): a slender leaning trunk and a crown of drooping fronds.
pub const PALM: u8 = 6;
/// A low palm, as planted in gardens and along roads: a short trunk and a wide spray of fronds.
pub const FAN_PALM: u8 = 7;
/// A rain tree (samán) or fig: a short thick trunk under a very wide, flat crown.
pub const RAIN_TREE: u8 = 8;
/// Eucalyptus (gum tree): a tall pale trunk and a thin, open, grey-green crown high up.
pub const EUCALYPTUS: u8 = 9;
/// Umbrella acacia, as on the savanna: a short forked trunk under a wide flat crown.
pub const ACACIA: u8 = 10;
/// Olive (and holm oak): a short thick trunk and a round silvery crown.
pub const OLIVE: u8 = 11;
/// A columnar cactus with two arms (saguaro, cardón).
pub const CACTUS: u8 = 12;
/// Dry scrub: low, grey-olive, sparse.
pub const DRY_SHRUB: u8 = 13;
/// A clump of bamboo: thin tall stems with feathery tops.
pub const BAMBOO: u8 = 14;
pub const KINDS: usize = 15;

/// Numbers per tree in a chunk's list: x, y, z, yaw, width scale, height scale, kind, shade.
pub const TREE_FLOATS: usize = 8;

fn linear(c: [f64; 3]) -> [f32; 3] {
    c.map(|v| v.powf(2.2) as f32)
}

/// A ring of `sides` quads from radius `r0` at height `y0` to radius `r1` at `y0 + h`,
/// closed underneath (crowns are seen from below on a slope); a point when `r1` is 0.
fn frustum(m: &mut TriMesh, y0: f64, h: f64, (r0, r1): (f64, f64), sides: usize, colour: [f32; 3]) {
    let at = |k: usize, r: f64, y: f64| {
        let a = k as f64 / sides as f64 * std::f64::consts::TAU;
        [a.sin() * r, y, a.cos() * r]
    };
    for k in 0..sides {
        let mid = (k as f64 + 0.5) / sides as f64 * std::f64::consts::TAU;
        let out = [mid.sin(), (r0 - r1) / h.max(1e-6), mid.cos()];
        let (b0, b1, t0, t1) = (at(k, r0, y0), at(k + 1, r0, y0), at(k, r1, y0 + h), at(k + 1, r1, y0 + h));
        m.triangle([b0, b1, t1], out, [colour; 3], [[0.5; 2]; 3]);
        if r1 > 0.0 {
            m.triangle([b0, t1, t0], out, [colour; 3], [[0.5; 2]; 3]);
        }
        m.triangle([[0.0, y0, 0.0], b1, b0], [0.0, -1.0, 0.0], [colour; 3], [[0.5; 2]; 3]);
    }
}

/// A lumpy round mass of leaves: an icosahedron stretched to `radii`, each corner pushed in
/// or out a little (by `seed`) so no two clumps match.
fn clump(m: &mut TriMesh, centre: [f64; 3], radii: [f64; 3], colour: [f32; 3], seed: i32) {
    let t = (1.0 + 5f64.sqrt()) / 2.0;
    let corners: [[f64; 3]; 12] = [
        [-1.0, t, 0.0],
        [1.0, t, 0.0],
        [-1.0, -t, 0.0],
        [1.0, -t, 0.0],
        [0.0, -1.0, t],
        [0.0, 1.0, t],
        [0.0, -1.0, -t],
        [0.0, 1.0, -t],
        [t, 0.0, -1.0],
        [t, 0.0, 1.0],
        [-t, 0.0, -1.0],
        [-t, 0.0, 1.0],
    ];
    const FACES: [[usize; 3]; 20] = [
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];
    let norm = (1.0 + t * t).sqrt();
    let p: Vec<[f64; 3]> = corners
        .iter()
        .enumerate()
        .map(|(k, c)| {
            let bump = 0.86 + hash2(seed, k as i32) * 0.28;
            [centre[0] + c[0] / norm * radii[0] * bump, centre[1] + c[1] / norm * radii[1] * bump, centre[2] + c[2] / norm * radii[2] * bump]
        })
        .collect();
    for f in FACES {
        let tri = [p[f[0]], p[f[1]], p[f[2]]];
        let mid = [0, 1, 2].map(|a| (tri[0][a] + tri[1][a] + tri[2][a]) / 3.0 - centre[a]);
        m.triangle(tri, mid, [colour; 3], [[0.5; 2]; 3]);
    }
}

/// A palm frond from `base`, heading out at `yaw` (radians about y): a leaf `length` long that
/// rises by `rise` and falls by `droop` along a parabola, widest (`width`) in the middle. Both
/// faces are drawn, since a frond is seen from above and below.
fn frond(m: &mut TriMesh, base: [f64; 3], yaw: f64, (length, rise, droop, width): (f64, f64, f64, f64), colour: [f32; 3]) {
    const SEGMENTS: usize = 4;
    let (dx, dz) = (yaw.sin(), yaw.cos());
    let at = |t: f64, side: f64| {
        let half = width / 2.0 * (std::f64::consts::PI * t).sin().max(0.05);
        [base[0] + dx * length * t + dz * half * side, base[1] + rise * t - droop * t * t, base[2] + dz * length * t - dx * half * side]
    };
    for k in 0..SEGMENTS {
        let (t0, t1) = (k as f64 / SEGMENTS as f64, (k + 1) as f64 / SEGMENTS as f64);
        let (l0, r0, l1, r1) = (at(t0, -1.0), at(t0, 1.0), at(t1, -1.0), at(t1, 1.0));
        for tri in [[l0, r0, r1], [l0, r1, l1]] {
            let (u, v) = ([0, 1, 2].map(|a| tri[1][a] - tri[0][a]), [0, 1, 2].map(|a| tri[2][a] - tri[0][a]));
            let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            m.triangle(tri, n, [colour; 3], [[0.5; 2]; 3]);
            m.triangle([tri[0], tri[2], tri[1]], n.map(|c| -c), [colour; 3], [[0.5; 2]; 3]);
        }
    }
}

/// One kind of tree in its own frame, standing on y = 0, about life size (instances scale it
/// by roughly 0.75–1.3). Colours are linear; each instance's shade multiplies them.
pub fn tree_model(kind: u8) -> TriMesh {
    let mut m = TriMesh::default();
    let bark = linear([0.36, 0.26, 0.18]);
    match kind {
        SPRUCE => {
            frustum(&mut m, 0.0, 2.0, (0.26, 0.18), 5, bark);
            frustum(&mut m, 1.3, 5.0, (2.3, 0.0), 7, linear([0.15, 0.30, 0.19]));
            frustum(&mut m, 4.0, 4.4, (1.8, 0.0), 7, linear([0.16, 0.33, 0.2]));
            frustum(&mut m, 6.6, 3.8, (1.2, 0.0), 7, linear([0.18, 0.37, 0.22]));
        }
        PINE => {
            frustum(&mut m, 0.0, 7.6, (0.26, 0.15), 5, linear([0.48, 0.30, 0.2]));
            let needles = linear([0.2, 0.36, 0.2]);
            clump(&mut m, [0.0, 8.4, 0.0], [2.8, 1.3, 2.8], needles, 1);
            clump(&mut m, [1.0, 9.3, -0.5], [1.7, 0.95, 1.7], linear([0.23, 0.4, 0.22]), 2);
            clump(&mut m, [-1.1, 9.0, 0.7], [1.6, 0.9, 1.6], needles, 3);
        }
        BROADLEAF => {
            frustum(&mut m, 0.0, 4.0, (0.38, 0.26), 6, linear([0.32, 0.25, 0.19]));
            let (leaf, light) = (linear([0.28, 0.45, 0.19]), linear([0.33, 0.5, 0.21]));
            clump(&mut m, [0.0, 6.6, 0.0], [3.6, 2.9, 3.6], leaf, 4);
            clump(&mut m, [1.8, 5.7, 0.9], [2.4, 2.0, 2.4], light, 5);
            clump(&mut m, [-1.5, 5.9, -1.1], [2.5, 2.1, 2.5], leaf, 6);
            clump(&mut m, [0.3, 8.3, -0.4], [2.3, 1.8, 2.3], light, 7);
        }
        BIRCH => {
            frustum(&mut m, 0.0, 7.5, (0.15, 0.09), 5, linear([0.86, 0.84, 0.78]));
            clump(&mut m, [0.0, 7.4, 0.0], [1.9, 3.4, 1.9], linear([0.45, 0.58, 0.25]), 8);
            clump(&mut m, [0.5, 9.6, 0.3], [1.2, 1.9, 1.2], linear([0.5, 0.62, 0.28]), 9);
        }
        COLUMN => {
            frustum(&mut m, 0.0, 1.2, (0.22, 0.2), 5, bark);
            let dark = linear([0.16, 0.31, 0.18]);
            frustum(&mut m, 0.8, 3.0, (0.7, 1.25), 8, dark);
            frustum(&mut m, 3.8, 8.0, (1.25, 0.0), 8, dark);
        }
        PALM => {
            let trunk = linear([0.52, 0.45, 0.36]);
            frustum(&mut m, 0.0, 2.6, (0.24, 0.21), 6, trunk);
            frustum(&mut m, 2.5, 2.6, (0.21, 0.19), 6, linear([0.48, 0.42, 0.34]));
            frustum(&mut m, 5.0, 2.4, (0.19, 0.17), 6, trunk);
            frustum(&mut m, 7.3, 2.3, (0.17, 0.15), 6, linear([0.48, 0.42, 0.34]));
            let leaf = [linear([0.30, 0.50, 0.18]), linear([0.26, 0.45, 0.16])];
            for k in 0..8 {
                let yaw = k as f64 / 8.0 * std::f64::consts::TAU + 0.2 * (k % 2) as f64;
                frond(&mut m, [0.0, 9.5, 0.0], yaw, (3.5, 0.7, 2.6, 0.9), leaf[k % 2]);
            }
            clump(&mut m, [0.0, 9.3, 0.0], [0.5, 0.4, 0.5], linear([0.36, 0.33, 0.16]), 12);
        }
        FAN_PALM => {
            frustum(&mut m, 0.0, 2.2, (0.26, 0.22), 6, linear([0.50, 0.43, 0.34]));
            let leaf = [linear([0.32, 0.52, 0.2]), linear([0.27, 0.47, 0.17])];
            for k in 0..10 {
                let yaw = k as f64 / 10.0 * std::f64::consts::TAU;
                frond(&mut m, [0.0, 2.2, 0.0], yaw, (2.4, 2.4, 1.4, 0.75), leaf[k % 2]);
            }
        }
        RAIN_TREE => {
            frustum(&mut m, 0.0, 3.4, (0.55, 0.4), 7, linear([0.38, 0.31, 0.24]));
            let (leaf, light) = (linear([0.20, 0.42, 0.16]), linear([0.25, 0.48, 0.18]));
            clump(&mut m, [0.0, 5.6, 0.0], [6.0, 1.6, 6.0], leaf, 13);
            clump(&mut m, [2.5, 6.4, 1.0], [3.5, 1.2, 3.5], light, 14);
            clump(&mut m, [-2.6, 6.2, -1.2], [3.8, 1.3, 3.8], leaf, 15);
            clump(&mut m, [0.5, 6.9, -0.4], [3.0, 1.0, 3.0], light, 16);
        }
        // The six below were added with the climates (`climate.rs`). Their shapes and colours are
        // judgement calls, made to read as the plant from the saddle, like the others.
        EUCALYPTUS => {
            frustum(&mut m, 0.0, 6.0, (0.32, 0.22), 6, linear([0.80, 0.77, 0.68]));
            frustum(&mut m, 5.9, 4.5, (0.22, 0.12), 5, linear([0.74, 0.70, 0.62]));
            let (leaf, light) = (linear([0.40, 0.48, 0.38]), linear([0.47, 0.55, 0.43]));
            clump(&mut m, [0.6, 10.6, 0.2], [2.2, 1.5, 2.0], leaf, 17);
            clump(&mut m, [-1.6, 9.2, -0.6], [1.6, 1.2, 1.5], light, 18);
            clump(&mut m, [1.4, 8.4, -1.2], [1.3, 1.0, 1.3], leaf, 19);
            clump(&mut m, [-0.4, 12.0, 0.8], [1.4, 1.0, 1.3], light, 20);
        }
        ACACIA => {
            let bark = linear([0.36, 0.30, 0.24]);
            frustum(&mut m, 0.0, 2.2, (0.24, 0.18), 5, bark);
            // Two limbs forking up and out: offset stubs under each side of the crown.
            for (x, z) in [(0.9, 0.3), (-0.8, -0.4)] {
                let mut limb = TriMesh::default();
                frustum(&mut limb, 2.0, 2.0, (0.13, 0.09), 5, bark);
                for p in limb.positions.chunks_mut(3) {
                    let up = (p[1] as f64 - 2.0).max(0.0) / 2.0;
                    p[0] += (x * up) as f32;
                    p[2] += (z * up) as f32;
                }
                m.append(&limb);
            }
            let (leaf, light) = (linear([0.38, 0.46, 0.22]), linear([0.44, 0.52, 0.25]));
            clump(&mut m, [0.2, 4.4, 0.0], [4.2, 0.65, 3.8], leaf, 21);
            clump(&mut m, [1.4, 4.7, 0.6], [2.4, 0.45, 2.2], light, 22);
        }
        OLIVE => {
            frustum(&mut m, 0.0, 1.7, (0.42, 0.30), 6, linear([0.42, 0.38, 0.32]));
            let (leaf, light) = (linear([0.48, 0.54, 0.40]), linear([0.56, 0.62, 0.47]));
            clump(&mut m, [0.0, 3.2, 0.0], [2.4, 1.7, 2.4], leaf, 23);
            clump(&mut m, [1.0, 3.8, 0.6], [1.5, 1.1, 1.5], light, 24);
            clump(&mut m, [-1.1, 3.6, -0.7], [1.5, 1.2, 1.5], leaf, 25);
        }
        CACTUS => {
            let (green, dark) = (linear([0.36, 0.47, 0.30]), linear([0.31, 0.42, 0.27]));
            frustum(&mut m, 0.0, 6.4, (0.34, 0.30), 8, green);
            clump(&mut m, [0.0, 6.4, 0.0], [0.30, 0.22, 0.30], green, 26);
            // Arms: an elbow out from the trunk, then upright.
            for (x, from, height) in [(0.95, 2.6, 2.4), (-0.85, 3.3, 1.9)] {
                clump(&mut m, [x / 2.0, from, 0.0], [x.abs() / 2.0 + 0.2, 0.24, 0.24], dark, 27);
                let mut arm = TriMesh::default();
                frustum(&mut arm, from, height, (0.24, 0.21), 7, dark);
                for p in arm.positions.chunks_mut(3) {
                    p[0] += x as f32;
                }
                m.append(&arm);
                clump(&mut m, [x, from + height, 0.0], [0.21, 0.16, 0.21], dark, 28);
            }
        }
        DRY_SHRUB => {
            let (leaf, light) = (linear([0.48, 0.46, 0.33]), linear([0.55, 0.52, 0.38]));
            clump(&mut m, [0.0, 0.85, 0.0], [1.1, 0.85, 1.0], leaf, 29);
            clump(&mut m, [0.7, 0.55, 0.4], [0.7, 0.55, 0.7], light, 30);
            clump(&mut m, [-0.6, 0.5, -0.5], [0.6, 0.5, 0.6], leaf, 31);
        }
        BAMBOO => {
            let stem = linear([0.55, 0.58, 0.30]);
            let (leaf, light) = (linear([0.34, 0.50, 0.20]), linear([0.40, 0.56, 0.24]));
            for k in 0..7 {
                let a = k as f64 / 7.0 * std::f64::consts::TAU;
                let (x, z, tall) = (a.sin() * 0.7, a.cos() * 0.7, 7.5 + hash2(32, k) * 3.0);
                let mut cane = TriMesh::default();
                frustum(&mut cane, 0.0, tall, (0.07, 0.04), 4, stem);
                // Leaning out a little towards the top.
                for p in cane.positions.chunks_mut(3) {
                    let t = p[1] as f64 / tall;
                    p[0] += (x * (1.0 + t)) as f32;
                    p[2] += (z * (1.0 + t)) as f32;
                }
                m.append(&cane);
                clump(&mut m, [x * 2.0, tall - 1.6, z * 2.0], [1.1, 2.2, 1.1], if k % 2 == 0 { leaf } else { light }, 33 + k);
            }
        }
        _ => {
            let leaf = linear([0.3, 0.44, 0.2]);
            clump(&mut m, [0.0, 0.85, 0.0], [1.5, 1.05, 1.5], leaf, 10);
            clump(&mut m, [0.9, 0.7, 0.5], [1.0, 0.8, 1.0], linear([0.34, 0.48, 0.22]), 11);
        }
    }
    m
}

/// Which part of the world's plant life a place belongs to: the same climate grows different
/// plants on different continents (eucalyptus in Australia, cacti in the Americas).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flora {
    Australian,
    African,
    American,
    Asian,
    /// Europe, the Pacific islands and New Zealand, and the sea.
    Other,
}

impl Flora {
    pub fn of(country: Option<&Country>) -> Flora {
        match country {
            Some(c) if c.code() == "AU" => Flora::Australian,
            Some(c) => match c.continent {
                Continent::Africa => Flora::African,
                Continent::NorthAmerica | Continent::SouthAmerica => Flora::American,
                Continent::Asia => Flora::Asian,
                _ => Flora::Other,
            },
            None => Flora::Other,
        }
    }
}

/// A mix of kinds and their shares, adding up to 1.
type Mix = &'static [(u8, f64)];

// The mixes by climate and flora. Which plants are typical of each comes from general knowledge
// of the biomes (Köppen's classes are defined by temperature and rainfall, not plants); the shares
// are judgement calls, and so is drawing a plant as its nearest model (mesquite as an acacia,
// holm oak as an olive, juniper as a column). Safe to tune.
const AUSTRALIAN_DRY: Mix = &[(DRY_SHRUB, 0.6), (EUCALYPTUS, 0.4)];
const AUSTRALIAN_WOOD: Mix = &[(EUCALYPTUS, 0.85), (BUSH, 0.15)];
const AUSTRALIAN_OPEN: Mix = &[(EUCALYPTUS, 0.6), (DRY_SHRUB, 0.25), (BUSH, 0.15)];
const AMERICAN_HOT_DESERT: Mix = &[(DRY_SHRUB, 0.55), (CACTUS, 0.35), (ACACIA, 0.1)];
const COLD_DESERT: Mix = &[(DRY_SHRUB, 0.85), (COLUMN, 0.15)];
const OLD_WORLD_HOT_DESERT: Mix = &[(DRY_SHRUB, 0.65), (ACACIA, 0.25), (PALM, 0.1)];
const AMERICAN_HOT_STEPPE: Mix = &[(DRY_SHRUB, 0.5), (ACACIA, 0.3), (CACTUS, 0.1), (BUSH, 0.1)];
const OLD_WORLD_HOT_STEPPE: Mix = &[(ACACIA, 0.45), (DRY_SHRUB, 0.45), (BUSH, 0.1)];
const COLD_STEPPE: Mix = &[(DRY_SHRUB, 0.5), (PINE, 0.2), (BUSH, 0.15), (BROADLEAF, 0.15)];
const MEDITERRANEAN_WOOD: Mix = &[(PINE, 0.35), (OLIVE, 0.3), (BROADLEAF, 0.15), (COLUMN, 0.1), (BUSH, 0.1)];
const MEDITERRANEAN_OPEN: Mix = &[(OLIVE, 0.4), (PINE, 0.2), (COLUMN, 0.15), (BUSH, 0.15), (DRY_SHRUB, 0.1)];
const AMERICAN_MEDITERRANEAN: Mix = &[(BROADLEAF, 0.4), (DRY_SHRUB, 0.25), (PINE, 0.2), (EUCALYPTUS, 0.15)];
const CAPE: Mix = &[(DRY_SHRUB, 0.5), (PINE, 0.2), (EUCALYPTUS, 0.15), (BUSH, 0.15)];
const AFRICAN_SAVANNA: Mix = &[(ACACIA, 0.4), (RAIN_TREE, 0.2), (BROADLEAF, 0.2), (BUSH, 0.1), (PALM, 0.1)];
const ASIAN_TROPICAL_WOOD: Mix = &[(BROADLEAF, 0.4), (RAIN_TREE, 0.2), (PALM, 0.15), (BAMBOO, 0.15), (BUSH, 0.1)];
const ASIAN_TROPICAL_OPEN: Mix = &[(RAIN_TREE, 0.3), (PALM, 0.25), (BAMBOO, 0.15), (FAN_PALM, 0.15), (BUSH, 0.15)];
const ASIAN_SUBTROPICAL: Mix = &[(BROADLEAF, 0.5), (BAMBOO, 0.2), (PINE, 0.2), (BUSH, 0.1)];
const AMERICAN_SUBTROPICAL: Mix = &[(PINE, 0.45), (BROADLEAF, 0.45), (BUSH, 0.1)];

/// Where trees are growing, for choosing their kinds.
#[derive(Clone, Copy)]
pub struct Climate {
    /// Latitude, degrees from the equator.
    pub lat: f64,
    /// Height above which no trees grow, metres.
    pub tree_line: f64,
    /// South of the equator.
    pub southern: bool,
    /// The Köppen-Geiger class (`climate.rs`), if known.
    pub koppen: Option<Koppen>,
    pub flora: Flora,
}

impl Climate {
    /// The mix of plants for the climate and flora, where it differs from the rules below
    /// (temperate and boreal woods, and the American tropics, which keep those).
    fn regional(self, wood: bool) -> Option<Mix> {
        let k = self.koppen?;
        let (flora, hot) = (self.flora, k.hot());
        Some(match () {
            _ if k.0 >= 29 => return None,
            _ if flora == Flora::Australian && (k.desert() || k.steppe()) => AUSTRALIAN_DRY,
            _ if flora == Flora::Australian => {
                if wood {
                    AUSTRALIAN_WOOD
                } else {
                    AUSTRALIAN_OPEN
                }
            }
            _ if k.desert() && !hot => COLD_DESERT,
            _ if k.desert() && flora == Flora::American => AMERICAN_HOT_DESERT,
            _ if k.desert() => OLD_WORLD_HOT_DESERT,
            _ if k.steppe() && !hot => COLD_STEPPE,
            _ if k.steppe() && flora == Flora::American => AMERICAN_HOT_STEPPE,
            _ if k.steppe() => OLD_WORLD_HOT_STEPPE,
            _ if k.mediterranean() && flora == Flora::American => AMERICAN_MEDITERRANEAN,
            // The Cape's fynbos, not North Africa's olive country.
            _ if k.mediterranean() && flora == Flora::African && self.southern => CAPE,
            _ if k.mediterranean() => {
                if wood {
                    MEDITERRANEAN_WOOD
                } else {
                    MEDITERRANEAN_OPEN
                }
            }
            _ if k.tropical() && flora == Flora::African => AFRICAN_SAVANNA,
            _ if k.tropical() && flora == Flora::Asian => {
                if wood {
                    ASIAN_TROPICAL_WOOD
                } else {
                    ASIAN_TROPICAL_OPEN
                }
            }
            _ if k.humid_subtropical() && flora == Flora::Asian => ASIAN_SUBTROPICAL,
            _ if k.humid_subtropical() && flora == Flora::American => AMERICAN_SUBTROPICAL,
            _ => return None,
        })
    }

    /// How much of the usual scattering of trees outside mapped woods grows here: little in a
    /// desert, some on the steppe. Judgement calls.
    pub fn cover(self) -> f64 {
        match self.koppen {
            Some(k) if k.desert() => 0.12,
            Some(k) if k.steppe() => 0.4,
            _ => 1.0,
        }
    }

    /// The kind of tree at a point `height` metres up, in a mapped or generated wood
    /// (`wood`) or standing on its own; `roll` and `pick` are the tree's own random numbers
    /// in [0, 1).
    pub fn kind_at(self, (x, z): (f64, f64), height: f64, wood: bool, roll: f64, pick: f64) -> u8 {
        // The climate's own plants, except near the tree line, where the mountain rules below
        // take over.
        let alpine = smoothstep(self.tree_line - 1300.0, self.tree_line - 350.0, height);
        if let Some(mix) = self.regional(wood).filter(|_| roll >= alpine) {
            let mut upto = 0.0;
            for &(kind, share) in mix {
                upto += share;
                if pick < upto {
                    return kind;
                }
            }
            return mix[mix.len() - 1].0;
        }
        // In the lowland tropics, rain trees, palms and broadleaf evergreens. Outside them the
        // weight is 0 and `roll` passes through unchanged, so nothing below changes. The shares
        // are a judgement call, set by eye on the test route in Ecuador (#96).
        let tropic = super::tropics::tropical_weight(self.lat, height);
        if roll < tropic {
            let mix: &[(u8, f64)] = if wood { &[(BROADLEAF, 0.45), (RAIN_TREE, 0.25), (PALM, 0.15)] } else { &[(RAIN_TREE, 0.35), (PALM, 0.25), (FAN_PALM, 0.15)] };
            let mut upto = 0.0;
            for &(kind, share) in mix {
                upto += share;
                if pick < upto {
                    return kind;
                }
            }
            return BUSH;
        }
        let roll = if tropic > 0.0 { (roll - tropic) / (1.0 - tropic) } else { roll };
        let boreal = smoothstep(52.0, 62.0, self.lat);
        let south = (1.0 - smoothstep(40.0, 46.0, self.lat)) * (1.0 - alpine);
        // Woods come in stands: a few hundred metres of mostly one thing.
        let stand = (fbm(x / 210.0 + 3.1, z / 210.0 - 7.7) + 1.0) / 2.0;
        let conifers = if wood { (0.2 + 0.5 * boreal + (stand - 0.5) * 1.6).clamp(0.0, 1.0).max(alpine) } else { (0.08 + 0.3 * boreal).max(alpine * 0.9) };
        if roll < conifers {
            // Pines on dry southern slopes and among northern spruce; spruce in the mountains.
            let pines = 0.2 + 0.55 * south + 0.15 * boreal - 0.15 * alpine;
            return if pick < pines { PINE } else { SPRUCE };
        }
        let bushes = if wood { 0.07 } else { 0.3 };
        let columns = if wood { 0.08 * south } else { 0.06 + 0.16 * south };
        let birches = 0.08 + 0.4 * boreal + 0.1 * alpine;
        if pick < bushes {
            BUSH
        } else if pick < bushes + columns {
            COLUMN
        } else if pick < bushes + columns + birches {
            BIRCH
        } else {
            BROADLEAF
        }
    }
}

/// Trees further than this from the camera (metres, along the ground) are drawn as sprites:
/// a picture of their model, turned to face the camera, two triangles instead of a hundred.
/// Each tree switches at its own distance, up to `SPRITE_SPREAD / 2` either side, so there is
/// no line where the woods change. Both renderers use the same rule (`spriteFrom` in the
/// page's `trees.ts`, `sprite_from` in the native shader).
pub const SPRITES_FROM: f64 = 200.0;
pub const SPRITE_SPREAD: f64 = 30.0;

/// The rectangle a kind's sprite covers in its own frame: half its width across the picture
/// (x), and its lowest and highest points. The sprite pictures are drawn to fit it exactly,
/// one per kind side by side in the atlas (`kind / KINDS` to `(kind + 1) / KINDS` across).
pub fn sprite_frame(kind: u8) -> [f64; 3] {
    let m = tree_model(kind);
    m.positions.chunks(3).fold([0.0f64, f64::MAX, f64::MIN], |[w, lo, hi], p| [w.max((p[0] as f64).abs()), lo.min(p[1] as f64), hi.max(p[1] as f64)])
}
