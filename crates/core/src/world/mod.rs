//! Landscape generation. The UI only uploads these buffers to the GPU; all the
//! geometry — road ribbon, terrain chunks, the distant sheet — is computed here,
//! off the render thread.
//!
//! **How to read the numbers in this folder.** Sizes, colours, offsets and densities of things
//! drawn (a parapet's height, a hedge bank's width, a tree's shade) were chosen by eye, looking
//! at the result with the smoke harness (`VP_SMOKE_WINDOW=1`, `VP_SMOKE_AT`, `VP_SMOKE_CAM`).
//! They are judgement calls and safe to tune, so they aren't each marked. Comments do mark
//! the numbers that are something else: a value fixed by a file format or a data source's
//! schema, one that came from a report or issue, one that changes what the rider feels (fords,
//! berms, surfaces), and one that sets how much is drawn, and so the frame rate.
//!
//! The per-chunk costs have only been measured on Apple silicon (about 0.6 M triangles a frame
//! on a wooded climb, HANDOFF.md). Raise a density or a view distance only after checking a
//! weaker GPU.

mod barriers;
mod berms;
mod buildings;
mod climate;
mod country;
mod dem;
mod fields;
mod fords;
mod height;
mod landmarks;
mod mesh;
mod mvt;
mod opendata;
mod paint;
mod roads;
mod roadside;
mod scenery;
mod structures;
mod styles;
mod surface;
mod trees;
mod tropics;
mod venue;

pub use barriers::{
    barrier_model, BANNER_COLOURS, FENCE as BARRIER_FENCE, JERSEY as BARRIER_JERSEY, LAMP_DOUBLE as BARRIER_LAMP_DOUBLE, LAMP_SINGLE as BARRIER_LAMP_SINGLE, LOOKS as BARRIER_LOOKS,
    POLE as BARRIER_POLE, SECTION_M as BARRIER_SECTION_M, TOWER as BARRIER_TOWER, WATER_TOWER as BARRIER_WATER_TOWER,
};
pub use buildings::{overpass_query, parse_overpass, BuildingMesh, Buildings, Footprint};
pub use climate::{climate_at, dryness_at, Koppen};
pub use country::{country_at, Continent, Country};
pub use dem::{align_dem, align_dem_with, Dem, TILE};
pub use fields::{parse_boundaries, Boundary, MappedBoundary};
pub use fords::{FORD_DEPTH, FORD_MAX_SPEED, FORD_REACH, FORD_ROLLING};
pub use height::{HeightField, Probe, BRIDGE, OPEN, TUNNEL};
pub use landmarks::{landmarks, Landmark};
pub use mesh::TriMesh;
pub use mvt::{corridor_tiles, parse_building_tile, parse_tile, route_corridor, Label, MapTile, MAP_ZOOM};
pub use opendata::{extras_query, parse_extras, parse_map_features, Cycleway, OpenData, OpenScene, PowerLine, Seen, SEEN_LAMP, SEEN_POLE};
pub use paint::{paint_of, Paint};
pub use roadside::{RoadsidePlan, Stretch};
pub use scenery::{route_structures, Area, AreaKind, Crossing, Deck, Overbridge, Road, RoadKind, Scene, Scenery, SceneryCounts, Waterway, WaterwayKind};
pub use structures::Structures;
pub use styles::{parse_colour, Roof, Style, Tags as BuildingTags};
pub use surface::{
    highway_marked, highway_width, hiking_grade, is_trail, mtb_grade, parse_ways, runs as surface_runs, smooth_widths, tagged_width, way_query, MappedWay, Surface, Trail, DOUBLE_YELLOW, FORD,
    ONEWAY_AMERICAS, ONEWAY_AMERICAS_RIGHT, ONEWAY_SHOULDER, ONEWAY_SHOULDER_RIGHT, SINGLETRACK, SINGLETRACK_WIDTH, SOLID_YELLOW, TIMBER, TRACK, UNMARKED, WAY_TAGS, YELLOW, YELLOW_SHOULDERS,
};
pub use trees::{
    sprite_frame, tree_model, Climate as TreeClimate, Flora, ACACIA as TREE_ACACIA, BAMBOO as TREE_BAMBOO, BIRCH, BROADLEAF, BUSH, CACTUS as TREE_CACTUS, COLUMN, DRY_SHRUB as TREE_DRY_SHRUB,
    EUCALYPTUS as TREE_EUCALYPTUS, FAN_PALM, KINDS as TREE_KINDS, OLIVE as TREE_OLIVE, PALM, PINE, RAIN_TREE, SPRITES_FROM, SPRITE_SPREAD, SPRUCE, TREE_FLOATS,
};
pub use tropics::{in_americas, tropical_weight};
pub use venue::Venue;

use std::sync::Arc;

use serde::Serialize;

use crate::gpx::Route;
use crate::types::Course;
use height::{fbm, hash2, smoothstep, BLEND};

/// Side of a square terrain chunk in metres, and cells along each side.
/// These and the rest of [`LAYOUT`] go to both renderers (the page in `RideInit`, the native
/// renderer by import), so changing one here changes both. Judgement calls: 10 m cells, and
/// chunks small enough that building one never holds up a frame.
pub const CHUNK: f64 = 240.0;
pub const CELLS: usize = 24;
/// The distant sheet: cells per side and cell size in metres.
pub const FAR_CELLS: usize = 96;
pub const FAR_CELL: f64 = 150.0;
/// The far sheet is at full height from here outward; chunks always reach beyond this.
const FAR_INNER: f64 = 1050.0;
/// Chunks drawn either side of the rider's: 6 × 240 m, so detailed terrain reaches about 1.4 km,
/// past `FAR_INNER` where the distant sheet takes over. A judgement call between view and cost.
pub const VIEW_CHUNKS: i32 = 6;
pub const ROAD_WIDTH: f64 = 6.5;
pub const ROAD_LIFT: f64 = 0.07;
/// Spots tried per chunk for trees outside mapped forest. Sets the frame rate as much as anything
/// here (see the module note on cost). (woods where there is no map; a
/// quarter of them as trees in fields and hedges where there is).
const TREES_PER_CHUNK: i32 = 180;
/// Parched ground in a dry climate (sRGB): sandy earth with dry grass. Judgement call.
const DRY_GROUND: [f64; 3] = [0.66, 0.57, 0.40];
/// A mapped forest is planted on a lattice of 5 m squares (four to a terrain cell); this
/// share of them get a tree, about 300 a hectare.
const FOREST_DENSITY: f64 = 0.75;
/// Vertices across the road ribbon.
pub const ROAD_SECTION: usize = 6;
/// How far the retaining wall under the embankment reaches down. It is buried on
/// level ground and shows only where the terrain falls away (hairpins, cuttings).
const WALL_DEPTH: f64 = 14.0;
/// Thickness of a bridge deck.
pub(crate) const DECK_DEPTH: f64 = 1.6;

/// Layout constants the renderer needs to interpret the mesh buffers.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldLayout {
    pub road_section: usize,
    pub chunk: f64,
    pub cells: usize,
    pub far_cells: usize,
    pub far_cell: f64,
    pub view_chunks: i32,
    pub road_width: f64,
    pub road_lift: f64,
}

pub const LAYOUT: WorldLayout =
    WorldLayout { road_section: ROAD_SECTION, chunk: CHUNK, cells: CELLS, far_cells: FAR_CELLS, far_cell: FAR_CELL, view_chunks: VIEW_CHUNKS, road_width: ROAD_WIDTH, road_lift: ROAD_LIFT };

/// Vertex buffers for a grid mesh; the index pattern is fixed, so the renderer builds it.
#[derive(Default)]
pub struct GridMesh {
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
    pub colors: Vec<f32>,
    /// Trees as `[x, y, z, yaw, width scale, height scale, kind, shade]` each (`TREE_FLOATS`),
    /// grouped by kind (so a renderer can draw each kind's run with its own model).
    pub trees: Vec<f32>,
    pub buildings: BuildingMesh,
    /// Water surfaces as loose triangles: positions, and a colour per vertex.
    pub water: Vec<f32>,
    pub water_colors: Vec<f32>,
    /// Other roads, paths and railways, lying on the ground. Painted in order, over the ground.
    pub roads: TriMesh,
}

pub struct RoadMesh {
    /// `ROAD_SECTION` vertices per route sample, left to right: wall base, embankment
    /// foot, tarmac edge, tarmac edge, embankment foot, wall base. A closed loop has one
    /// more section after the last sample: the first again, so the road joins up at the line.
    pub positions: Vec<f32>,
    pub uvs: Vec<f32>,
    /// How the road is drawn per route sample: `Surface as u8`, or `UNMARKED` for tarmac
    /// without a centre line.
    pub looks: Vec<u8>,
}

pub struct World {
    pub route: Arc<Route>,
    pub field: HeightField,
    pub buildings: Buildings,
    pub scene: Scene,
    tree_line: f64,
    /// A velodrome round the route, when the route is a built-in track.
    pub venue: Option<Venue>,
    /// The tropical roadside rules' plan of the route, once asked for (`with_roadside`).
    roadside: Option<RoadsidePlan>,
    /// The map's extras along the route in local metres, once given (`with_open_data`).
    open: Option<OpenScene>,
}

/// Made-up field boundaries are drawn in chunks whose middle is this close to the route.
const FIELDS_REACH: f64 = 1000.0;
/// In hedge country the route runs between hedge banks where it is this narrow or narrower (a
/// lane; side roads from the map tiles carry no width, so every minor road and track there
/// gets them), and only below this height: higher up, the lanes cross open moor.
const HOLLOWAY_WIDTH: f64 = 6.0;
const HOLLOWAY_TOP: f64 = 260.0;
/// …centred this far beyond the route's edge (clear of its barriers) or a side lane's.
const ROUTE_BANK_OFFSET: f64 = 2.4;
const SIDE_BANK_OFFSET: f64 = 1.6;
/// The share of a bank's pieces left open as a gateway.
const GATEWAYS: f64 = 0.03;
/// The share of a hedgerow's points (one every six metres) with a tree growing out of it.
const HEDGEROW_TREES: f64 = 0.05;

/// Depth of water over a lake or river bed, and how far its surface lies below the banks.
const WATER_DEPTH: f64 = 1.6;
const WATER_DROP: f64 = 0.5;
/// Near a ford (within this many metres), a stream is brought down to the ford's water level.
const FORD_STREAM_M: f64 = 15.0;
// Water colours, authored in sRGB: open water, and the shallows at the edge.
const WATER: [f64; 3] = [0.17, 0.36, 0.47];
const SHALLOWS: [f64; 3] = [0.30, 0.50, 0.55];
const FOREST_FLOOR: [f64; 3] = [0.20, 0.33, 0.16];
const BED: [f64; 3] = [0.36, 0.36, 0.30];

fn linear(c: [f64; 3]) -> [f32; 3] {
    c.map(|v| v.powf(2.2) as f32)
}

/// Height of the terrain mesh inside a padded chunk grid at `(fx, fz)` cells from its
/// corner, interpolated over the same two triangles per cell that the renderer draws.
fn on_mesh(grid: &[f64], pad: usize, fx: f64, fz: f64) -> f64 {
    let top = (pad - 1) as f64 - 1e-6;
    let (fx, fz) = (fx.clamp(0.0, top), fz.clamp(0.0, top));
    let (i, j) = (fx as usize, fz as usize);
    let (u, v) = (fx - i as f64, fz - j as f64);
    let at = |di: usize, dj: usize| grid[(j + dj) * pad + i + di];
    if u + v <= 1.0 {
        at(0, 0) + (at(1, 0) - at(0, 0)) * u + (at(0, 1) - at(0, 0)) * v
    } else {
        at(1, 1) + (at(0, 1) - at(1, 1)) * (1.0 - u) + (at(1, 0) - at(1, 1)) * (1.0 - v)
    }
}

impl World {
    pub fn new(route: Arc<Route>, dem: Option<Dem>, dem_offset: f64) -> Self {
        // Rough alpine tree line, falling with latitude.
        let tree_line = (3600.0 - route.lat0.abs() * 38.0).max(600.0);
        let field = HeightField::new(route.clone(), dem, dem_offset);
        Self { route, field, buildings: Buildings::default(), scene: Scene::default(), tree_line, venue: None, roadside: None, open: None }
    }

    /// A world with OpenStreetMap scenery (forests, water, bridges, tunnels) and buildings.
    /// The scenery comes first: bridges and tunnels reshape the ground the buildings stand on.
    pub fn with_map(route: Arc<Route>, dem: Option<Dem>, dem_offset: f64, scenery: Option<&Scenery>, footprints: &[Footprint]) -> Self {
        let Some(scenery) = scenery else { return Self::new(route, dem, dem_offset).with_buildings(footprints) };
        let scene = Scene::new(&route, scenery);
        let tree_line = (3600.0 - route.lat0.abs() * 38.0).max(600.0);
        let field = HeightField::with_kinds(route.clone(), dem, dem_offset, scene.kinds.clone());
        Self { route, field, buildings: Buildings::default(), scene, tree_line, venue: None, roadside: None, open: None }.with_buildings(footprints)
    }

    /// Makes the route a velodrome's track: banked, painted and as wide as the track, with its
    /// grounds laid level and built on. Before the buildings, which stand on the ground.
    pub fn with_venue(mut self, track: crate::velodrome::Track, clockwise: bool) -> Self {
        let venue = Venue::new(track, clockwise, &self.route);
        let n = self.route.n;
        self.scene.widths = vec![track.width; n];
        self.scene.marked = vec![false; n];
        self.scene.trails = vec![None; n];
        self.scene.surfaces = vec![Surface::Asphalt; n];
        self.scene.fords.clear();
        self.scene.banks = venue.banks(&self.route);
        self.field.set_grounds(venue.grounds.clone());
        self.venue = Some(venue);
        self
    }

    /// Whether `(x, z)` is on a velodrome's grounds, where nothing grows or is made up.
    fn on_grounds(&self, x: f64, z: f64) -> bool {
        self.venue.as_ref().is_some_and(|v| v.grounds.outside(x, z) < 2.0)
    }

    /// Takes in the map's extras along the route (`opendata.rs`): real lamps, power lines,
    /// cycle lanes, median barriers and water towers, drawn on any route. Before `with_roadside`,
    /// whose made-up props give way to them and whose pavements go beyond the cycle lanes.
    pub fn with_open_data(mut self, data: &OpenData) -> Self {
        if data.is_empty() {
            return self;
        }
        let widths = self.scene.widths.clone();
        let half = |i: usize| widths.get(i).copied().unwrap_or(ROAD_WIDTH) / 2.0;
        let open = OpenScene::new(&self.route, data, half);
        let route = self.route.clone();
        self.scene.add_cycle_lanes(&route, &open.cycle_sides, half);
        self.open = Some(open);
        self
    }

    /// The map's extras in local metres, if any were taken in.
    pub fn open(&self) -> Option<&OpenScene> {
        self.open.as_ref()
    }

    /// Works out the roadside (stretch kinds, medians) for the kind of ride chosen and for the
    /// tropical roadside rules: a road ride has pavements where it is built up, and no crowd
    /// barriers. After the buildings, which say where the route is built up.
    pub fn with_roadside(mut self, course: Course) -> Self {
        let plan = roadside::plan(&self.route, &self.scene, &self.buildings, course);
        if course == Course::Road {
            let widths = self.scene.widths.clone();
            let half = |i: usize| widths.get(i).copied().unwrap_or(ROAD_WIDTH) / 2.0;
            let route = self.route.clone();
            let cycle_sides = self.open.as_ref().map(|o| o.cycle_sides.clone()).unwrap_or_default();
            // On a side with a cycle lane, the pavement starts beyond it.
            let past_cycle_lane = |i: usize, side: f64| if cycle_sides.get(i).is_some_and(|s| s[usize::from(side < 0.0)]) { scenery::CYCLE_LANE_M + 0.1 } else { 0.0 };
            self.scene.add_pavements(&route, &plan, half, past_cycle_lane);
        }
        self.roadside = Some(plan);
        self
    }

    /// The roadside plan, if `with_roadside` was called.
    pub fn roadside(&self) -> Option<&RoadsidePlan> {
        self.roadside.as_ref()
    }

    /// Adds buildings (OpenStreetMap footprints) to the landscape.
    pub fn with_buildings(mut self, footprints: &[Footprint]) -> Self {
        self.buildings = Buildings::new(&self.route, &self.field, &self.scene.widths, footprints);
        self
    }

    /// Ground colour for a vertex: meadow, rock on steep faces, scree and snow up high.
    fn shade(&self, x: f64, z: f64, height: f64, ny: f64, road_distance: f64, cover: Option<([f64; 3], f64)>) -> [f32; 3] {
        let steep = smoothstep(0.35, 0.75, 1.0 - ny * ny);
        let high = smoothstep(self.tree_line + 200.0, self.tree_line + 900.0, height);
        let tint = fbm(x / 130.0, z / 130.0) * 0.5 + 0.5;
        let mut c = [0.3 + 0.16 * tint, 0.5 + 0.08 * tint, 0.2 + 0.04 * tint];
        let mut mix = |target: [f64; 3], amount: f64| {
            for k in 0..3 {
                c[k] += (target[k] - c[k]) * amount;
            }
        };
        if let Some((colour, amount)) = cover {
            mix(colour, amount);
        }
        // Dry country: grass browned towards bare earth (`climate::dryness_at`).
        let (lat, lon) = self.route.to_lat_lon(x, z);
        mix(DRY_GROUND, climate::dryness_at(lat, lon));
        mix([0.5, 0.48, 0.45], steep.max(high * 0.7));
        mix([0.95, 0.96, 1.0], smoothstep(self.tree_line + 1000.0, self.tree_line + 1500.0, height) * (1.0 - steep));
        // A worn verge beside the tarmac; a velodrome's grass is kept right up to the track.
        if !self.on_grounds(x, z) {
            mix([0.47, 0.44, 0.3], (1.0 - smoothstep(4.0, 13.0, road_distance)) * 0.6);
        }
        // The palette is authored in sRGB; vertex colours are linear.
        c.map(|v| v.powf(2.2) as f32)
    }

    /// Builds the terrain chunk at chunk coordinates `(cx, cz)`.
    pub fn chunk(&self, cx: i32, cz: i32) -> GridMesh {
        let cell = CHUNK / CELLS as f64;
        let (x0, z0) = (cx as f64 * CHUNK, cz as f64 * CHUNK);
        let scene = &self.scene;
        // Water needs real terrain to lie in: on generated hills a lake would be draped over the slopes.
        let watery = self.field.has_dem() && scene.water.touches(cx, cz);
        // Heights on a grid padded by a margin: one cell so that normals match across chunk
        // seams, and more where there is water, whose level is settled between neighbours.
        let m = if watery { 3 } else { 1 };
        let pad = CELLS + 1 + 2 * m;
        // Lattice coordinates of the padded grid's corner.
        let (li0, lj0) = (cx * CELLS as i32 - m as i32, cz * CELLS as i32 - m as i32);
        let mut h = vec![0.0f64; pad * pad];
        let mut near = vec![0.0f64; pad * pad];
        let mut open = vec![0.0f64; pad * pad];
        let mut trench = vec![false; pad * pad];
        // Where water stands (0 to 1: it shallows to nothing against a road), and the level of its surface.
        let mut lake = vec![0.0f64; pad * pad];
        let mut level = vec![f64::INFINITY; pad * pad];
        // Under a road the ground loses its fine unevenness, or the road would ripple with it.
        let mut roughness = vec![1.0f64; pad * pad];
        for strip in scene.roads_in(cx, cz) {
            let reach = strip.half + scenery::CALM_TO;
            let span = |a: f64, b: f64, origin: f64| {
                ((((a.min(b) - reach - origin) / cell).ceil() + m as f64).max(0.0) as usize, ((((a.max(b) + reach - origin) / cell).floor() + m as f64 + 1.0).max(0.0) as usize).min(pad))
            };
            let ((i0, i1), (j0, j1)) = (span(strip.a.0, strip.b.0, x0), span(strip.a.1, strip.b.1, z0));
            for j in j0..j1 {
                for i in i0..i1 {
                    let d = scenery::to_segment((x0 + (i as f64 - m as f64) * cell, z0 + (j as f64 - m as f64) * cell), strip.a, strip.b);
                    let k = j * pad + i;
                    roughness[k] = roughness[k].min(smoothstep(strip.half + scenery::CALM_FROM, reach, d));
                }
            }
        }
        for j in 0..pad {
            for i in 0..pad {
                let (li, lj) = (li0 + i as i32, lj0 + j as i32);
                let mapped_water = watery && scene.water.get(li, lj);
                // The fine roughness of the ground is left out at the water's edge, or the shoreline would wander with it.
                let shore = watery && (mapped_water || (-1..=1).any(|di| (-1..=1).any(|dj| scene.water.get(li + di, lj + dj))));
                let p = self.field.probe(x0 + (i as f64 - m as f64) * cell, z0 + (j as f64 - m as f64) * cell, if shore { 0.0 } else { roughness[j * pad + i] });
                let k = j * pad + i;
                h[k] = p.ground;
                near[k] = p.road;
                open[k] = p.open;
                trench[k] = p.trench;
                // A road that crosses water without a mapped bridge stays on a causeway.
                if mapped_water && !p.trench {
                    lake[k] = smoothstep(4.0, 12.0, p.open);
                    level[k] = p.surface - WATER_DROP;
                }
            }
        }
        let wet: Vec<bool> = lake.iter().map(|&l| l > 0.0).collect();
        if watery {
            let around = |k: usize| {
                let (i, j) = (k % pad, k / pad);
                (j.saturating_sub(1)..=(j + 1).min(pad - 1)).flat_map(move |jj| (i.saturating_sub(1)..=(i + 1).min(pad - 1)).map(move |ii| jj * pad + ii))
            };
            // Terrain data is coarse and a mapped shoreline exact, so water near a steep bank would
            // start part-way up it. Each point takes the lowest level nearby: still water finds its own.
            for _ in 0..2 {
                let before = level.clone();
                for k in (0..pad * pad).filter(|&k| wet[k]) {
                    level[k] = around(k).filter(|&n| wet[n]).map(|n| before[n]).fold(before[k], f64::min);
                }
            }
            for k in (0..pad * pad).filter(|&k| wet[k]) {
                h[k] = h[k].min(level[k] + WATER_DROP - WATER_DEPTH * lake[k]);
            }
            // The sheet of water runs on to the first dry point beyond the shore, at the water's
            // level — or just under the ground there, if the ground is lower (the face of a dam).
            let settled = level.clone();
            for k in (0..pad * pad).filter(|&k| !wet[k]) {
                level[k] = around(k).filter(|&n| wet[n]).map(|n| settled[n]).fold(f64::INFINITY, f64::min).min(h[k] - 0.3);
            }
        }
        // Other roads and railways are level across, cut into hillsides and carried on
        // embankments, like the route; close to the route its own cross-section wins.
        let banked: Vec<&scenery::RoadStrip> = scene.roads_in(cx, cz).filter(|s| s.kind.banked() && !s.steel && !s.casing && !s.cap).collect();
        if !banked.is_empty() {
            for j in 0..pad {
                for i in 0..pad {
                    let k = j * pad + i;
                    let weight = smoothstep(18.0, 40.0, near[k]);
                    if wet[k] || trench[k] || weight <= 0.0 {
                        continue;
                    }
                    let at = (x0 + (i as f64 - m as f64) * cell, z0 + (j as f64 - m as f64) * cell);
                    let nearest = banked
                        .iter()
                        .map(|s| (s, scenery::nearest_on_segment(at, s.a, s.b)))
                        .map(|(s, q)| (s, q, (at.0 - q.0).hypot(at.1 - q.1)))
                        .filter(|(s, _, d)| *d < height::Bank::side(s.half).reach)
                        .min_by(|a, b| a.2.total_cmp(&b.2));
                    if let Some((s, q, d)) = nearest {
                        // The road is as high as the smooth ground under its centre.
                        let level = self.field.probe(q.0, q.1, 0.0).ground;
                        h[k] += (height::bank(d, level, h[k], &height::Bank::side(s.half)) - h[k]) * weight;
                    }
                }
            }
        }
        let row = CELLS + 1;
        let mut mesh = GridMesh {
            positions: Vec::with_capacity(row * row * 3),
            normals: Vec::with_capacity(row * row * 3),
            colors: Vec::with_capacity(row * row * 3),
            buildings: self.buildings.mesh(cx, cz),
            ..Default::default()
        };
        for j in 0..row {
            for i in 0..row {
                let p = (j + m) * pad + (i + m);
                let (x, z) = (x0 + i as f64 * cell, z0 + j as f64 * cell);
                let nx = h[p - 1] - h[p + 1];
                let nz = h[p - pad] - h[p + pad];
                let len = (nx * nx + 4.0 * cell * cell + nz * nz).sqrt();
                let ny = 2.0 * cell / len;
                let cover = if wet[p] {
                    Some((BED, 0.8))
                } else if scene.forest.get(li0 + (m + i) as i32, lj0 + (m + j) as i32) {
                    Some((FOREST_FLOOR, 0.7))
                } else {
                    None
                };
                mesh.positions.extend_from_slice(&[x as f32, h[p] as f32, z as f32]);
                mesh.normals.extend_from_slice(&[(nx / len) as f32, ny as f32, (nz / len) as f32]);
                mesh.colors.extend_from_slice(&self.shade(x, z, h[p], ny, near[p], cover));
            }
        }

        // Lakes and wide rivers: a sheet over every cell that touches water, on the same
        // triangles as the ground, so the two meet in a clean shoreline.
        if watery {
            let (deep, shallow) = (linear(WATER), linear(SHALLOWS));
            for j in 0..CELLS {
                for i in 0..CELLS {
                    let corners = [(i, j), (i, j + 1), (i + 1, j), (i + 1, j), (i, j + 1), (i + 1, j + 1)].map(|(ci, cj)| ((cj + m) * pad + ci + m, ci, cj));
                    if !corners.iter().any(|c| wet[c.0]) || corners.iter().any(|c| trench[c.0]) {
                        continue;
                    }
                    for (k, ci, cj) in corners {
                        mesh.water.extend_from_slice(&[(x0 + ci as f64 * cell) as f32, level[k] as f32, (z0 + cj as f64 * cell) as f32]);
                        mesh.water_colors.extend_from_slice(if wet[k] { &deep } else { &shallow });
                    }
                }
            }
        }
        // Rivers and streams mapped as lines: ribbons laid on the terrain mesh.
        if let Some(strips) = scene.strips.get(&(cx, cz)).filter(|_| self.field.has_dem()) {
            let colour = linear(WATER);
            for s in strips {
                let mid = ((s.a.0 + s.b.0) / 2.0, (s.a.1 + s.b.1) / 2.0);
                let k = (((mid.1 - z0) / cell).round() as usize + m).min(pad - 1) * pad + (((mid.0 - x0) / cell).round() as usize + m).min(pad - 1);
                // Near a ford, the stream comes down to the ford's water level and runs on across
                // the trail, over its dipped bed and under its surface either side.
                let ford = self.scene.fords.iter().copied().find(|&f| (self.route.x[f] - mid.0).hypot(self.route.z[f] - mid.1) < FORD_STREAM_M);
                let cap = ford.map_or(f64::INFINITY, |f| self.ford_level(f));
                // Not where a lake already covers it, nor across the road (a culvert), nor over a tunnel.
                if wet[k] || trench[k] || (open[k] < 7.0 && ford.is_none()) {
                    continue;
                }
                let corner = |p: (f64, f64), n: (f64, f64), side: f64| {
                    let (x, z) = (p.0 + n.0 * s.half * side, p.1 + n.1 * s.half * side);
                    [x as f32, (on_mesh(&h, pad, (x - x0) / cell + m as f64, (z - z0) / cell + m as f64) + 0.3).min(cap) as f32, z as f32]
                };
                let (a0, a1, b0, b1) = (corner(s.a, s.na, -1.0), corner(s.a, s.na, 1.0), corner(s.b, s.nb, -1.0), corner(s.b, s.nb, 1.0));
                // Wound to face upward, like the lake sheets.
                for p in [a0, b0, a1, b0, b1, a1] {
                    mesh.water.extend_from_slice(&p);
                    mesh.water_colors.extend_from_slice(&colour);
                }
            }
        }

        // The rest of the road network.
        let beside_route = |p: (f64, f64)| scene.beside_route(&self.route, p);
        let ground = roads::Ground { x0, z0, cell, m, pad, h: &h, normals: &mesh.normals, wet: &wet, trench: &trench, route: &beside_route };
        let mut laid = TriMesh::default();
        for strip in scene.roads_in(cx, cz) {
            ground.lay(&mut laid, strip);
        }
        mesh.roads = laid;

        let streams = scene.strips.get(&(cx, cz)).map_or(&[][..], |v| v);
        let ways = scene.roads_in(cx, cz);
        // Where a tree would stand: `None` if the spot is on the road, in water, in a house, on a cliff or above the tree line.
        let plant = |tx: f64, tz: f64| -> Option<f64> {
            let (fx, fz) = ((tx - x0) / cell + m as f64, (tz - z0) / cell + m as f64);
            let k = (fz as usize).min(pad - 2) * pad + (fx as usize).min(pad - 2);
            let corners = [k, k + 1, k + pad, k + pad + 1];
            if corners.iter().any(|&c| wet[c]) || streams.iter().any(|s| scenery::to_segment((tx, tz), s.a, s.b) < s.half + 1.5) {
                return None;
            }
            if ways.clone().any(|s| !s.steel && scenery::to_segment((tx, tz), s.a, s.b) < s.half + 1.6) {
                return None;
            }
            // Over a tunnel the mesh is the floor of its trench; the trees belong on the land above.
            let (ty, d) = if corners.iter().any(|&c| trench[c]) { self.field.surface(tx, tz) } else { (on_mesh(&h, pad, fx, fz), on_mesh(&near, pad, fx, fz)) };
            let drop = corners.iter().map(|&c| h[c]).fold(f64::MIN, f64::max) - corners.iter().map(|&c| h[c]).fold(f64::MAX, f64::min);
            (d >= 9.0 && ty <= self.tree_line && (drop <= 8.0 || corners.iter().any(|&c| trench[c])) && !self.buildings.covers(tx, tz) && !self.on_grounds(tx, tz)).then_some(ty)
        };
        let mapped = scene.covers(&self.route, x0 + CHUNK / 2.0, z0 + CHUNK / 2.0);

        // The climate and flora at the middle of the chunk (`climate.rs`, `trees::Flora`).
        let (clat, clon) = self.route.to_lat_lon(x0 + CHUNK / 2.0, z0 + CHUNK / 2.0);
        let climate = trees::Climate {
            lat: self.route.lat0.abs(),
            tree_line: self.tree_line,
            southern: clat < 0.0,
            koppen: climate::climate_at(clat, clon),
            flora: trees::Flora::of(country::country_at(clat, clon)),
        };
        let mut planted: Vec<(u8, [f32; TREE_FLOATS])> = Vec::new();
        // `seed` makes each tree's random numbers; `wood` says whether it stands among others.
        let mut grow = |tx: f64, tz: f64, ty: f64, wood: bool, seed: (i32, i32)| {
            let r = |salt: i32| hash2(seed.0.wrapping_mul(31).wrapping_add(salt), seed.1.wrapping_mul(17).wrapping_sub(salt.wrapping_mul(7)));
            let kind = climate.kind_at((tx, tz), ty, wood, r(1), r(2));
            let width = 0.75 + r(3) * 0.55;
            let tall = width * (0.88 + r(4) * 0.3);
            let shade = 0.82 + r(5) * 0.36;
            planted.push((kind, [tx as f32, (ty - 0.2) as f32, tz as f32, (r(7) * std::f64::consts::TAU) as f32, width as f32, tall as f32, kind as f32, shade as f32]));
        };

        // Field boundaries: the mapped ones, and made-up ones in open country near the route,
        // away from the mapped ones. They are drawn with the buildings, in plain colours.
        let countryside = fields::Countryside::new(self.route.lat0, self.route.lon0, self.tree_line);
        let centre = (x0 + CHUNK / 2.0, z0 + CHUNK / 2.0);
        let farmed = (0..self.route.n).step_by(((20.0 / self.route.step) as usize).max(1)).any(|i| (self.route.x[i] - centre.0).hypot(self.route.z[i] - centre.1) < FIELDS_REACH);
        // Whether a piece from `p` to `q` can stand: not on a road, the route or water, nor in a house;
        // made-up ones not in a wood, on a cliff or near a town either.
        let clear = |p: (f64, f64), q: (f64, f64), made_up: bool| -> bool {
            let mid = ((p.0 + q.0) / 2.0, (p.1 + q.1) / 2.0);
            let (fx, fz) = ((mid.0 - x0) / cell + m as f64, (mid.1 - z0) / cell + m as f64);
            let k = (fz.max(0.0) as usize).min(pad - 2) * pad + (fx.max(0.0) as usize).min(pad - 2);
            let corners = [k, k + 1, k + pad, k + pad + 1];
            // In hedge country the lanes' own banks stand in for the hedges mapped right beside them.
            let banked = countryside.lanes_banked();
            if corners.iter().any(|&c| wet[c] || trench[c])
                || on_mesh(&near, pad, fx, fz)
                    < if made_up {
                        16.0
                    } else if banked {
                        9.0
                    } else {
                        6.0
                    }
            {
                return false;
            }
            let margin = |s: &scenery::RoadStrip| {
                if made_up {
                    2.5
                } else if banked && matches!(s.kind, scenery::RoadKind::Minor | scenery::RoadKind::Track) {
                    3.0
                } else {
                    0.8
                }
            };
            if ways.clone().any(|s| [p, mid, q].iter().any(|&e| scenery::to_segment(e, s.a, s.b) < s.half + margin(s))) || streams.iter().any(|s| scenery::to_segment(mid, s.a, s.b) < s.half + 1.0) {
                return false;
            }
            if self.buildings.covers(mid.0, mid.1) || self.on_grounds(mid.0, mid.1) {
                return false;
            }
            let drop = corners.iter().map(|&c| h[c]).fold(f64::MIN, f64::max) - corners.iter().map(|&c| h[c]).fold(f64::MAX, f64::min);
            !made_up || !(scene.forest.at(mid.0, mid.1) || drop > 6.0 || self.buildings.near(mid.0, mid.1, 15.0) || scene.near_mapped_boundary(mid.0, mid.1))
        };
        let ground_at = |p: &(f64, f64)| on_mesh(&h, pad, (p.0 - x0) / cell + m as f64, (p.1 - z0) / cell + m as f64);
        for (n, run) in scene.boundaries.get(&(cx, cz)).into_iter().flatten().enumerate() {
            for points in fields::runs(&run.points, |p, q| clear(p, q, false)) {
                let ys: Vec<f64> = points.iter().map(ground_at).collect();
                fields::draw(&mut mesh.buildings, run.kind, &points, &ys, cx.wrapping_mul(7919) ^ cz.wrapping_mul(104_729) ^ n as i32, fields::Stone::of(countryside.warm()));
            }
        }
        // Power lines from the map: the wires between their towers and poles.
        if let Some(open) = &self.open {
            open.wires(cx, cz, |x, z| self.field.surface(x, z).0, &mut mesh.buildings);
        }
        // The tropical roadside: cream walls along housing estates that face the road.
        if let Some(plan) = self.roadside.as_ref().filter(|p| p.tropical) {
            for (n, points) in roadside::walls(self, plan, cx, cz).iter().enumerate() {
                let ys: Vec<f64> = points.iter().map(ground_at).collect();
                fields::draw(&mut mesh.buildings, fields::Boundary::Wall, points, &ys, cx.wrapping_mul(4421) ^ cz.wrapping_mul(7177) ^ n as i32, fields::Stone::Plaster);
            }
        }
        if farmed {
            let hedgerow_trees = matches!(countryside.region, fields::Region::Hedgerows | fields::Region::Bocage);
            for edge in countryside.edges(cx, cz) {
                let Some(kind) = countryside.kind(self.field.surroundings(edge.middle.0, edge.middle.1), edge.roll) else { continue };
                let seed = ((edge.middle.0 * 3.0) as i32).wrapping_mul(92_821) ^ (edge.middle.1 * 3.0) as i32;
                for points in fields::runs(&edge.points, |p, q| clear(p, q, true)) {
                    let ys: Vec<f64> = points.iter().map(ground_at).collect();
                    fields::draw(&mut mesh.buildings, kind, &points, &ys, seed, fields::Stone::of(countryside.warm()));
                    // Now and then a tree grows out of a hedge.
                    if kind == fields::Boundary::Hedge && hedgerow_trees {
                        for (k, p) in points.iter().enumerate() {
                            let spot = ((p.0 * 4.0) as i32, (p.1 * 4.0) as i32);
                            if hash2(spot.0.wrapping_mul(13) ^ seed, spot.1) < HEDGEROW_TREES {
                                if let Some(ty) = plant(p.0, p.1) {
                                    grow(p.0, p.1, ty, false, (spot.0.wrapping_add(k as i32), spot.1));
                                }
                            }
                        }
                    }
                }
            }
        }

        // Holloways: in hedge country, narrow lanes run between high hedge banks, the route
        // (just behind its barriers) and the side lanes alike. Gaps where another road, a
        // stream or a house meets the lane, and now and then for a gateway.
        if farmed && countryside.lanes_banked() {
            let chunk_of = |p: (f64, f64), q: (f64, f64)| ((((p.0 + q.0) / 2.0) / CHUNK).floor() as i32, (((p.1 + q.1) / 2.0) / CHUNK).floor() as i32);
            let bank_clear = |p: (f64, f64), q: (f64, f64), lane: Option<&scenery::RoadStrip>| -> bool {
                let mid = ((p.0 + q.0) / 2.0, (p.1 + q.1) / 2.0);
                let (fx, fz) = ((mid.0 - x0) / cell + m as f64, (mid.1 - z0) / cell + m as f64);
                let k = (fz.max(0.0) as usize).min(pad - 2) * pad + (fx.max(0.0) as usize).min(pad - 2);
                if [k, k + 1, k + pad, k + pad + 1].iter().any(|&c| wet[c] || trench[c]) || self.field.surroundings(mid.0, mid.1) > HOLLOWAY_TOP {
                    return false;
                }
                if lane.is_some() && on_mesh(&near, pad, fx, fz) < 12.0 {
                    return false;
                }
                let other = |s: &scenery::RoadStrip| lane.is_none_or(|l| !std::ptr::eq(l, s));
                !(ways.clone().any(|s| other(s) && [p, mid, q].iter().any(|&e| scenery::to_segment(e, s.a, s.b) < s.half + 1.0))
                    || streams.iter().any(|s| scenery::to_segment(mid, s.a, s.b) < s.half + 1.0)
                    || self.buildings.near(mid.0, mid.1, 4.0)
                    || scene.forest.at(mid.0, mid.1))
            };
            let gateway = |p: (f64, f64)| hash2((p.0 * 2.0) as i32, (p.1 * 2.0) as i32) < GATEWAYS;
            let mut bank = |points: &[(f64, f64)], seed: i32| {
                let ys: Vec<f64> = points.iter().map(ground_at).collect();
                fields::draw(&mut mesh.buildings, fields::Boundary::HedgeBank, points, &ys, seed, fields::Stone::Grey);
            };
            // Along the route, where it is a narrow lane on open ground.
            let r = &self.route;
            let lane = |i: usize| self.half_width(i) * 2.0 <= HOLLOWAY_WIDTH && scene.kinds.get(i).is_none_or(|&k| k == OPEN);
            for side in [-1.0f64, 1.0] {
                let beside = |i: usize| {
                    let (a, b) = (i.saturating_sub(1), (i + 1).min(r.n - 1));
                    let (tx, tz) = (r.x[b] - r.x[a], r.z[b] - r.z[a]);
                    let len = tx.hypot(tz).max(1e-9);
                    let off = side * (self.half_width(i) + ROUTE_BANK_OFFSET);
                    (r.x[i] + tz / len * off, r.z[i] - tx / len * off)
                };
                let mut run: Vec<(f64, f64)> = Vec::new();
                let mut last = usize::MAX;
                for i in 0..r.n.saturating_sub(1) {
                    let near_chunk = (r.x[i] - centre.0).abs() < CHUNK && (r.z[i] - centre.1).abs() < CHUNK;
                    if !near_chunk || !lane(i) || !lane(i + 1) {
                        continue;
                    }
                    let (p, q) = (beside(i), beside(i + 1));
                    // Inside a bend tighter than the offset, the bank would fold back on itself.
                    let forward = (q.0 - p.0) * (r.x[i + 1] - r.x[i]) + (q.1 - p.1) * (r.z[i + 1] - r.z[i]) > 0.0;
                    if !forward || chunk_of(p, q) != (cx, cz) || gateway(p) || !bank_clear(p, q, None) {
                        continue;
                    }
                    if last.wrapping_add(1) != i && run.len() >= 2 {
                        bank(&run, i as i32 * 2 + side as i32);
                        run.clear();
                    }
                    if run.is_empty() || last.wrapping_add(1) != i {
                        run = vec![p];
                    }
                    run.push(q);
                    last = i;
                }
                if run.len() >= 2 {
                    bank(&run, last as i32 * 2 + side as i32);
                }
            }
            // Along the minor roads and tracks around it.
            for s in ways.clone().filter(|s| matches!(s.kind, scenery::RoadKind::Minor | scenery::RoadKind::Track) && !s.steel && !s.casing && !s.cap) {
                let len = (s.b.0 - s.a.0).hypot(s.b.1 - s.a.1).max(1e-9);
                let n = ((s.a.1 - s.b.1) / len, (s.b.0 - s.a.0) / len);
                for side in [-1.0f64, 1.0] {
                    let off = side * (s.half + SIDE_BANK_OFFSET);
                    // In pieces, as a strip can be long: each piece is then near enough its own chunk to stand on its ground.
                    let pieces = (len / fields::PIECE).ceil().max(1.0) as usize;
                    let line: Vec<(f64, f64)> = (0..=pieces)
                        .map(|k| {
                            let t = k as f64 / pieces as f64;
                            (s.a.0 + (s.b.0 - s.a.0) * t + n.0 * off, s.a.1 + (s.b.1 - s.a.1) * t + n.1 * off)
                        })
                        .collect();
                    for run in fields::runs(&line, |p, q| chunk_of(p, q) == (cx, cz) && !gateway(p) && bank_clear(p, q, Some(s))) {
                        bank(&run, (run[0].0 * 3.0) as i32 ^ (run[0].1 * 7.0) as i32);
                    }
                }
            }
        }

        // Mapped forest: most of a lattice of 5 m squares, each tree somewhere in its square.
        if scene.forest.touches(cx, cz) {
            for j in 0..CELLS as i32 {
                for i in 0..CELLS as i32 {
                    let (li, lj) = (li0 + m as i32 + i, lj0 + m as i32 + j);
                    if !scene.forest.get(li, lj) {
                        continue;
                    }
                    for q in 0..4 {
                        let (si, sj) = (li.wrapping_mul(2) + q % 2, lj.wrapping_mul(2) + q / 2);
                        if hash2(si.wrapping_mul(3), sj.wrapping_mul(5)) > FOREST_DENSITY {
                            continue;
                        }
                        let tx = x0 + (i as f64 + ((q % 2) as f64 + hash2(si, sj.wrapping_mul(7))) / 2.0) * cell;
                        let tz = z0 + (j as f64 + ((q / 2) as f64 + hash2(si.wrapping_mul(11), sj)) / 2.0) * cell;
                        let Some(ty) = plant(tx, tz) else { continue };
                        grow(tx, tz, ty, true, (si, sj));
                    }
                }
            }
        }

        // Elsewhere: deterministic per chunk, clustered into woods by a low-frequency mask.
        // Where the map says what is forest and what is not, only a scattering is kept.
        for k in 0..TREES_PER_CHUNK {
            if mapped && k % 4 != 0 {
                continue;
            }
            let tx = x0 + hash2(cx.wrapping_mul(131).wrapping_add(k), cz.wrapping_mul(17).wrapping_sub(k)) * CHUNK;
            let tz = z0 + hash2(cx.wrapping_mul(29).wrapping_sub(k), cz.wrapping_mul(113).wrapping_add(k * 7)) * CHUNK;
            let wood = fbm(tx / 260.0 + 9.0, tz / 260.0 - 4.0);
            if wood < -0.05 + hash2(k, cx.wrapping_add(cz)) * 0.25 || scene.forest.at(tx, tz) {
                continue;
            }
            // Fewer in a dry climate (`Climate::cover`).
            if hash2(k.wrapping_mul(13), cx.wrapping_sub(cz)) >= climate.cover() {
                continue;
            }
            let Some(ty) = plant(tx, tz) else { continue };
            grow(tx, tz, ty, !mapped, (cx.wrapping_mul(4099).wrapping_add(k), cz.wrapping_mul(8191).wrapping_sub(k)));
        }
        // The tropical roadside: palms down an avenue's median and along its side.
        if let Some(plan) = self.roadside.as_ref().filter(|p| p.tropical) {
            planted.extend(roadside::median_plants(self, plan, cx, cz));
        }
        planted.sort_by_key(|t| t.0);
        mesh.trees = planted.iter().flat_map(|t| t.1).collect();
        mesh
    }

    /// The distant landscape: one coarse sheet several kilometres wide centred on
    /// `(cx, cz)`. It is pushed down under the detailed chunks so the two never
    /// fight, leaving it visible only beyond them — as the mountains on the horizon.
    pub fn far(&self, cx: f64, cz: f64) -> GridMesh {
        let row = FAR_CELLS + 1;
        let half = FAR_CELLS as f64 / 2.0 * FAR_CELL;
        let at = |i: usize, j: usize| (cx - half + i as f64 * FAR_CELL, cz - half + j as f64 * FAR_CELL);
        let mut h = vec![0.0f64; row * row];
        for j in 0..row {
            for i in 0..row {
                let (x, z) = at(i, j);
                h[j * row + i] = self.field.surroundings(x, z);
            }
        }
        let mut mesh = GridMesh {
            positions: Vec::with_capacity(row * row * 3),
            normals: Vec::with_capacity(row * row * 3),
            colors: Vec::with_capacity(row * row * 3),
            trees: Vec::new(),
            buildings: BuildingMesh::default(),
            ..Default::default()
        };
        for j in 0..row {
            for i in 0..row {
                let (x, z) = at(i, j);
                let nx = h[j * row + i.saturating_sub(1)] - h[j * row + (i + 1).min(row - 1)];
                let nz = h[j.saturating_sub(1) * row + i] - h[(j + 1).min(row - 1) * row + i];
                let len = (nx * nx + 4.0 * FAR_CELL * FAR_CELL + nz * nz).sqrt();
                let ny = 2.0 * FAR_CELL / len;
                let height = h[j * row + i];
                let sink = 1.0 - smoothstep(FAR_INNER - 160.0, FAR_INNER, (x - cx).hypot(z - cz));
                mesh.positions.extend_from_slice(&[x as f32, (height - 4.0 - sink * 60.0) as f32, z as f32]);
                mesh.normals.extend_from_slice(&[(nx / len) as f32, ny as f32, (nz / len) as f32]);
                mesh.colors.extend_from_slice(&self.shade(x, z, height, ny, BLEND, None));
            }
        }
        mesh
    }

    /// The road ribbon along the whole route.
    /// Half the route's road width at sample `i`: the road is as wide as the mapped one.
    pub fn half_width(&self, i: usize) -> f64 {
        self.scene.widths.get(i).copied().unwrap_or(ROAD_WIDTH) / 2.0
    }

    pub fn road(&self) -> RoadMesh {
        // A log bridge's deck: planks, and a timber edge a little below them.
        const PLANKS: [f64; 6] = [-0.3, -0.1, 0.0, 0.0, -0.1, -0.3];
        let r = &self.route;
        let n = r.n;
        let drops = [-0.9 - WALL_DEPTH, -0.9, 0.0, 0.0, -0.9, -0.9 - WALL_DEPTH];
        // A bridge deck has a kerb and a slab edge in place of an embankment and retaining wall.
        let deck = [-DECK_DEPTH, -0.25, 0.0, 0.0, -0.25, -DECK_DEPTH];
        let kinds = self.field.kinds();
        // Texture columns: gravel shoulder on the outer 20/256ths, tarmac between.
        let us = [0.0f32, 0.0, 20.0 / 256.0, 236.0 / 256.0, 1.0, 1.0];
        let venue = self.venue.as_ref();
        let looks = (0..n)
            .map(|i| match self.scene.surfaces.get(i) {
                _ if venue.is_some() => TRACK,
                _ if self.timber(i) => TIMBER,
                // Stones under the water, from a sample before the crossing to one after.
                _ if self.scene.fords.iter().any(|&f| f.abs_diff(i) <= 1) => FORD,
                Some(Surface::Dirt) if self.scene.trails.get(i).is_some_and(Option::is_some) && self.half_width(i) * 2.0 < SINGLETRACK_WIDTH => SINGLETRACK,
                Some(Surface::Asphalt) if !self.scene.marked.get(i).copied().unwrap_or(true) => UNMARKED,
                Some(s) => *s as u8,
                None => 0,
            })
            .enumerate()
            .map(|(i, look)| match self.roadside.as_ref() {
                // A main road takes its country's paint (`paint.rs`): yellow centre lines in
                // the Americas and Norway, yellow shoulders in Ireland, and so on.
                Some(p) if look == Surface::Asphalt as u8 => {
                    let median = p.median.get(i).copied().flatten().map(|_| p.median_side.get(i).copied().unwrap_or(-1.0));
                    let paint = p.paint.get(i).copied().unwrap_or(Paint::White);
                    paint::look(paint, median, p.stretch.get(i) == Some(&Stretch::Rural), p.no_passing.get(i).copied().unwrap_or(false)).unwrap_or(look)
                }
                _ => look,
            })
            .collect::<Vec<_>>();
        // A closed loop gets one more section, a copy of the first, so the road runs on across the line.
        let sections = n + usize::from(r.closed);
        let looks = (0..sections).map(|j| looks[j % n]).collect();
        let mut mesh = RoadMesh { positions: Vec::with_capacity(sections * ROAD_SECTION * 3), uvs: Vec::with_capacity(sections * ROAD_SECTION * 2), looks };
        for j in 0..sections {
            let i = j % n;
            let (a, b) = (i.saturating_sub(1), (i + 1).min(n - 1));
            let (mut tx, mut tz) = (r.x[b] - r.x[a], r.z[b] - r.z[a]);
            let len = tx.hypot(tz).max(1e-9);
            tx /= len;
            tz /= len;
            // Signed curvature (1/m), positive when the bend's centre is on the +offset side.
            // On the inside of a hairpin tighter than the road is wide, the edge would
            // cross over itself, so it is pulled in to just short of the bend's centre.
            let curvature = if i > 0 && i + 1 < n { ((r.x[i + 1] - 2.0 * r.x[i] + r.x[i - 1]) * tz - (r.z[i + 1] - 2.0 * r.z[i] + r.z[i - 1]) * tx) / (r.step * r.step) } else { 0.0 };
            let inside = if curvature.abs() > 1e-6 { 0.8 / curvature.abs() } else { f64::INFINITY };
            // A log bridge is barely wider than the trail: planks on a thin timber edge. The slim
            // section carries on a sample past each end, so the embankment narrows over firm ground.
            let slim = self.timber(i) || self.timber(i.saturating_sub(1)) || self.timber((i + 1).min(n - 1));
            let edge = self.half_width(i);
            let (foot, beyond) = if slim { (edge + 0.3, 0.05) } else { (edge + 2.6, 0.4) };
            let mut offsets = [-foot - beyond, -foot, -edge, edge, foot, foot + beyond];
            // A velodrome's grass bank falls away from the raised outside edge as steeply as it
            // rises; on the inside the infield meets the track almost at once.
            if let Some(v) = venue {
                let outside = edge + 0.6 + 1.0 * self.surface_lift(i, -v.inside() * edge);
                let inside = edge + 0.8;
                let (minus, plus) = if v.inside() > 0.0 { (outside, inside) } else { (inside, outside) };
                offsets = [-minus - 0.4, -minus, -edge, edge, plus, plus + 0.4];
            }
            let mirrored = venue.is_some_and(|v| v.clockwise);
            for k in 0..ROAD_SECTION {
                let offset = if offsets[k] * curvature > 0.0 { offsets[k].signum() * offsets[k].abs().min(inside) } else { offsets[k] };
                // A berm raises the outside edge of the riding surface; the embankment falls from it.
                let berm = if k == 2 || k == 3 { self.surface_lift(i, offset) } else { 0.0 };
                mesh.positions.extend_from_slice(&[
                    (r.x[i] + tz * offset) as f32,
                    (r.ele[i] as f64
                        + ROAD_LIFT
                        + berm
                        + if slim {
                            PLANKS[k]
                        } else if kinds[i] == BRIDGE {
                            deck[k]
                        } else {
                            drops[k]
                        }) as f32,
                    (r.z[i] - tx * offset) as f32,
                ]);
                mesh.uvs.extend_from_slice(&[if mirrored { 1.0 - us[k] } else { us[k] }, (j as f64 * r.step / 12.0) as f32]);
            }
        }
        mesh
    }
}
