//! One ride in progress: owns the simulation, drives the trainer, streams
//! state to the UI and, at the end, writes the recording and updates progress.
//!
//! The flow: [`Session::prepare`] loads the route and builds its world (downloading map
//! and terrain data if needed); [`Session::start`] spawns the simulation thread (`run`) and
//! the checkpoint saver (`crate::checkpoint`); commands from the page (pause, shift, lap…)
//! change the shared [`RideEngine`] under its mutex; [`Session::finish`] stops both threads
//! and calls [`save_ride`]. The engine itself, and everything it computes, is in
//! `velopopuli_core::ride`; this file only wires it to the devices, the page and the store.
//!
//! The simulation runs on a plain thread, not an async task, so a busy async runtime
//! (downloads, Bluetooth) can't delay a physics tick.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use chrono::{Local, Offset, TimeZone};
use serde::Serialize;
use tauri::{AppHandle, Emitter};
use velopopuli_core::devices::{obc, TrainerCommand};
use velopopuli_core::fit::encode_fit;
use velopopuli_core::fitness::{estimate_ftp, power_curve};
use velopopuli_core::gamify::{apply_ride, streaks, RideFacts};
use velopopuli_core::gearing;
use velopopuli_core::gpx::{build_route, demo_points, demo_route, parse_gpx, Climb, Direction, Route};
use velopopuli_core::ride::{freewheel_grade, ClimbResult, LapResult, RideEngine, RideInput, RideOptions, RideProgress, Rival, RivalKind, SegmentLive, SegmentResult};
use velopopuli_core::segments::{Segment, SegmentSource};
use velopopuli_core::types::{PersonalBest, Profile, RideSummary, Settings, TrainerMode};
use velopopuli_core::workout::{Workout, WorkoutPos};
use velopopuli_core::world::{align_dem_with, landmarks, route_structures, Landmark, SceneryCounts, World, WorldLayout, LAYOUT};

use crate::checkpoint;
use crate::devices::sim::DemoRider;
use crate::devices::Devices;
use crate::group::GroupLink;
use crate::library;
use crate::obn::OBNLink;
use crate::smart::SmartLink;
use crate::store::Store;
use crate::{mapdata, now_ms, terrain};

pub const DEMO_ROUTE_ID: &str = "demo";
/// Rides shorter than this many seconds aren't worth a file, a history entry or an upload.
/// (The engine records one sample a second.) Judgement call: a minute.
pub const MIN_SAMPLES: usize = 60;
/// 50 Hz physics. Judgement call: smooth enough that speed and position never visibly step,
/// cheap enough to be nothing next to drawing. The real interval is measured each tick, so a
/// late wake-up only means a slightly bigger step, not lost time.
const TICK: Duration = Duration::from_millis(20);
/// 20 Hz state to the page. Judgement call: faster than any number on screen needs, and the
/// ride screen glides the rider between states itself (`web/src/ui/Ride.tsx`).
const EMIT_EVERY: Duration = Duration::from_millis(50);

#[derive(serde::Deserialize)]
struct StoredRoute {
    name: String,
    gpx: String,
}

/// What the rider chose before setting off.
#[derive(serde::Deserialize, Serialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct RideRequest {
    pub route_id: String,
    pub workout_id: Option<String>,
    /// Imported ghosts to race, by id.
    pub ghost_ids: Vec<String>,
    /// Join or host this group-ride room.
    pub group_room: Option<String>,
    /// Laps on a closed route: absent for none, 0 to keep going until stopped.
    pub laps: Option<u32>,
    /// Which way to ride the route. A velodrome's track and group rides go forward.
    pub direction: Direction,
    /// Carry on the ride in the checkpoint (whose own request is used instead of this one).
    /// Not serialised, so the request stored in a checkpoint never asks to resume itself.
    #[serde(skip_serializing)]
    pub resume: bool,
}

/// Days since the Unix epoch in local time.
pub fn local_day(ms: u64) -> i64 {
    let t = Local.timestamp_millis_opt(ms as i64).single().unwrap_or_else(Local::now);
    (t.date_naive() - chrono::NaiveDate::from_ymd_opt(1970, 1, 1).unwrap()).num_days()
}

/// A route ridden in `direction`: reversed, or there and back.
pub fn load_route_in(store: &Store, id: &str, direction: Direction) -> Result<Route, String> {
    if direction == Direction::Forward {
        return load_route(store, id);
    }
    if velopopuli_core::velodrome::track_for(id).is_some() {
        return Err("A velodrome's track is ridden in its own direction.".into());
    }
    let (name, points) = if id == DEMO_ROUTE_ID {
        ("Demo Loop".to_string(), demo_points())
    } else {
        let stored: StoredRoute = store.get(&format!("route-{id}")).ok_or("This route is no longer in your library.")?;
        (stored.name, parse_gpx(&stored.gpx)?.1)
    };
    build_route(&format!("{name}{}", direction.suffix()), &direction.apply(&points))
}

pub fn load_route(store: &Store, id: &str) -> Result<Route, String> {
    if id == DEMO_ROUTE_ID {
        return Ok(demo_route());
    }
    if let Some((track, clockwise)) = velopopuli_core::velodrome::track_for(id) {
        return Ok(track.route(clockwise));
    }
    let stored: StoredRoute = store.get(&format!("route-{id}")).ok_or("This route is no longer in your library.")?;
    build_route(&stored.name, &parse_gpx(&stored.gpx)?.1)
}

/// Everything the UI needs to set up the ride screen.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RideInit {
    name: String,
    step: f64,
    n: usize,
    total: f64,
    climbs: Vec<Climb>,
    real_terrain: bool,
    /// How many OpenStreetMap buildings were placed along the route.
    buildings: usize,
    /// What other OpenStreetMap scenery the route has.
    scenery: SceneryCounts,
    /// Stretches of the route in a tunnel or under cover, as `[from, to]` in metres.
    covered: Vec<[f64; 2]>,
    layout: WorldLayout,
    rivals: Vec<Rival>,
    pb_climbs: BTreeMap<usize, f64>,
    workout: Option<Workout>,
    segments: Vec<Segment>,
    /// The route's centre, for weather and photos.
    centre: [f64; 2],
    /// Local hour when the ride started (for "real time of day").
    hour: f64,
    landmarks: Vec<Landmark>,
    /// Laps as the engine understands them (none on an open route).
    laps: Option<u32>,
    /// The route is a velodrome's track: no start and finish arches, it has its own line.
    venue: bool,
}

#[derive(Serialize)]
struct RivalState<'a> {
    id: &'a str,
    name: &'a str,
    kind: RivalKind,
    color: u32,
    distance: f64,
    speed: f64,
}

/// The virtual gear, for the HUD.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GearHud {
    /// From 0, easiest first.
    index: usize,
    count: usize,
    label: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RideState<'a> {
    /// Position on the route; on a lap ride, on the loop.
    distance: f64,
    /// Current lap, from 1.
    lap: u32,
    /// The lap just finished, shown for a few seconds.
    lap_result: Option<&'a LapResult>,
    /// Total distance ridden, over all laps.
    ridden: f64,
    speed: f64,
    power: f64,
    hr: Option<f64>,
    cadence: Option<f64>,
    /// True when `cadence` is worked out from speed and the virtual gear (no cadence sensor).
    cadence_estimated: bool,
    gear: Option<GearHud>,
    /// The trail the rider is on, if any.
    trail: Option<velopopuli_core::world::Trail>,
    /// Riding through a ford.
    ford: bool,
    elapsed: f64,
    grade: f64,
    ele: f64,
    ascent: f64,
    moving: bool,
    /// Rolling along without pedalling.
    freewheeling: bool,
    paused: bool,
    finished: bool,
    has_power: bool,
    no_sensors: bool,
    has_trainer: bool,
    lat: f64,
    lon: f64,
    gap: Option<f64>,
    climb_index: Option<usize>,
    climb_elapsed: f64,
    climb_result: Option<&'a ClimbResult>,
    rivals: Vec<RivalState<'a>>,
    demo_target: Option<f64>,
    samples: usize,
    workout: Option<WorkoutPos>,
    workout_time: f64,
    workout_target: Option<f64>,
    intensity: f64,
    cue: Option<&'a str>,
    segment: Option<SegmentLive>,
    segment_result: Option<&'a SegmentResult>,
    group_status: Option<String>,
}

pub struct Session {
    pub route_id: String,
    pub world: Arc<World>,
    engine: Arc<Mutex<RideEngine>>,
    settings: Arc<Mutex<Settings>>,
    stop: Arc<AtomicBool>,
    group: Option<Arc<GroupLink>>,
    /// Riders of other apps on a shared track, when the rider turned OpenBikeNet on.
    obn: Option<Arc<OBNLink>>,
    imported_ghosts: Vec<String>,
    thread: Mutex<Option<JoinHandle<()>>>,
    /// Saves the ride now and then, so it survives the app quitting.
    checkpointer: Mutex<Option<JoinHandle<()>>>,
}

/// A ride set up and ready to ride: the route, its world and the engine.
pub struct Prepared {
    route: Arc<Route>,
    world: Arc<World>,
    pub engine: RideEngine,
    pub settings: Settings,
    init: RideInit,
    pub imported_ghosts: Vec<String>,
    /// The route's id with its direction: personal bests and best times are kept under it.
    pub ride_key: String,
}

impl Session {
    /// Sets a ride up: loads the route, builds its world and the engine, without starting it.
    pub async fn prepare(app: &AppHandle, store: &Store, http: &reqwest::Client, req: &RideRequest) -> Result<Prepared, String> {
        let route_id = req.route_id.as_str();
        let settings: Settings = store.get("settings").unwrap_or_default();
        // A velodrome's track has its own direction, and everyone in a group ride rides the same way.
        let group_ride = req.group_room.as_deref().is_some_and(|r| !r.trim().is_empty());
        let direction = if group_ride || velopopuli_core::velodrome::track_for(route_id).is_some() { Direction::Forward } else { req.direction };
        let forward = direction == Direction::Forward;
        let ride_key = format!("{route_id}{}", direction.key());
        let mut route = load_route_in(store, route_id, direction)?;

        // The demo loop is synthetic, so there is no real place to fetch data for.
        let real_place = route_id != DEMO_ROUTE_ID;
        let want_dem = settings.real_terrain && real_place;
        let (want_buildings, want_scenery) = (settings.buildings && real_place, settings.scenery && real_place);
        if want_dem || want_buildings || want_scenery {
            let _ = app.emit("ride:loading", "Downloading terrain and map data for this area…");
        }
        // Terrain tiles and map data come from different servers; fetch them side by side.
        let (dem, map) = tokio::join!(
            async {
                if want_dem {
                    terrain::load_dem(http, &route).await
                } else {
                    None
                }
            },
            mapdata::load(http, store, route_id, &route, want_buildings, want_scenery)
        );
        // A route with no elevation of its own takes it from the terrain — except on bridges and in tunnels.
        let structures = map.scenery.as_ref().map(|s| route_structures(&route, s)).unwrap_or_default();
        let dem_offset = dem.as_ref().map_or(0.0, |d| align_dem_with(&mut route, d, &structures));
        let _ = app.emit("ride:loading", "Building the world…");

        // Bests are kept per direction (`ride_key`): a route ridden reversed is a different ride.
        let pb: Option<PersonalBest> = store.get(&format!("pb-{ride_key}"));
        let route = Arc::new(route);
        let real_terrain = dem.is_some();
        // A built-in track: the velodrome round it takes the place of what the map has there.
        let track = velopopuli_core::velodrome::track_for(route_id);
        let mut world = match track {
            Some((track, clockwise)) => {
                let world = World::with_map(route.clone(), dem, dem_offset, map.scenery.as_ref(), &[]).with_venue(track, clockwise);
                let grounds = &world.venue.as_ref().expect("just added").grounds;
                let footprints: Vec<_> = map
                    .footprints
                    .iter()
                    .filter(|f| {
                        let n = f.ring.len().max(1) as f64;
                        let (lat, lon) = (f.ring.iter().map(|p| p[0]).sum::<f64>() / n, f.ring.iter().map(|p| p[1]).sum::<f64>() / n);
                        let (x, z) = route.to_local(lat, lon);
                        grounds.outside(x, z) > 0.0
                    })
                    .cloned()
                    .collect();
                world.with_buildings(&footprints)
            }
            None => World::with_map(route.clone(), dem, dem_offset, map.scenery.as_ref(), &map.footprints),
        };
        // Automated check only: VP_SMOKE_SURFACE=<0–4> lays the whole route in one surface.
        // Everything below gated on VP_SMOKE is for the smoke harness (docs/developers/building-and-testing.md)
        // and prints to stderr so a run's log says what the world contains where.
        if let Some(s) = std::env::var("VP_SMOKE_SURFACE")
            .ok()
            .filter(|_| std::env::var_os("VP_SMOKE").is_some())
            .and_then(|v| v.parse::<usize>().ok())
            .and_then(|i| velopopuli_core::world::Surface::ALL.get(i).copied())
        {
            world.scene.surfaces = vec![s; route.n];
        }
        let world = Arc::new(world);
        if std::env::var_os("VP_SMOKE").is_some() {
            // For the automated check: where along the route the bridges and tunnels are.
            let kinds = world.field.kinds();
            let mut from = 0;
            for i in 1..=kinds.len() {
                if i == kinds.len() || kinds[i] != kinds[from] {
                    if kinds[from] != 0 {
                        eprintln!("{} from {:.0} m to {:.0} m", if kinds[from] == 1 { "Bridge" } else { "Tunnel" }, from as f64 * route.step, (i - 1) as f64 * route.step);
                    }
                    from = i;
                }
            }
            eprintln!("Under cover: {:?}", world.scene.covered);
            for &f in world.fords() {
                eprintln!("Ford at {:.0} m", f as f64 * route.step);
            }
            for (from, to, banked) in velopopuli_core::world::surface_runs(&(0..route.n).map(|i| world.bank(i) != 0.0).collect::<Vec<_>>()) {
                if banked {
                    let steepest = (from..to).map(|i| world.bank(i).abs().atan().to_degrees()).fold(0.0, f64::max);
                    eprintln!("Berm from {:.0} m to {:.0} m, up to {steepest:.0}°", from as f64 * route.step, to as f64 * route.step);
                }
            }
            let c = world.scene.counts;
            eprintln!("Other roads: {} drawn, {} of their bridges", c.roads, c.road_bridges);
            for deck in &world.scene.decks {
                let mid = deck.line[deck.line.len() / 2];
                let (d, nearest) = (0..route.n).map(|i| ((route.x[i] - mid.0).hypot(route.z[i] - mid.1), i)).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap_or((0.0, 0));
                if d < 60.0 {
                    eprintln!("Bridge on a {:?} {d:.0} m from the route near {:.0} m", deck.kind, nearest as f64 * route.step);
                }
            }
            // How much the roads add to what is on screen at once, at the place the check looks at.
            let at = std::env::var("VP_SMOKE_AT").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
            let i = ((at / route.step) as usize).min(route.n - 1);
            let (cx, cz) = ((route.x[i] / LAYOUT.chunk).floor() as i32, (route.z[i] / LAYOUT.chunk).floor() as i32);
            let began = std::time::Instant::now();
            let (mut ways, mut most, mut chunks) = (0, 0, 0);
            for dx in -LAYOUT.view_chunks..=LAYOUT.view_chunks {
                for dz in -LAYOUT.view_chunks..=LAYOUT.view_chunks {
                    let n = world.chunk(cx + dx, cz + dz).roads.vertices();
                    ways += n;
                    most = most.max(n);
                    chunks += 1;
                }
            }
            eprintln!("Road vertices in view at {at:.0} m: {ways} in {chunks} chunks (most in one: {most}); all chunks built in {:.0} ms", began.elapsed().as_secs_f64() * 1000.0);
            for over in &world.scene.overbridges {
                let mid = over.line[over.line.len() / 2];
                let nearest = (0..route.n).min_by(|&a, &b| (route.x[a] - mid.0).hypot(route.z[a] - mid.1).total_cmp(&(route.x[b] - mid.0).hypot(route.z[b] - mid.1))).unwrap_or(0);
                eprintln!("Crossed overhead near {:.0} m by a {:.0} m wide {}", nearest as f64 * route.step, over.width, if over.rail { "railway" } else { "road" });
            }
        }
        // Segments: the route's own climbs, plus any segments a connector found along it.
        let mut segments: Vec<Segment> = route
            .climbs
            .iter()
            .enumerate()
            .map(|(i, c)| Segment {
                id: format!("climb-{i}"),
                name: format!("Climb {}{}", i + 1, if c.category.is_empty() { String::new() } else { format!(" · Cat {}", c.category) }),
                source: SegmentSource::Climb,
                connector: None,
                start: c.start,
                end: c.end,
                avg_grade: c.avg_grade,
                record: None,
            })
            .collect();
        // Segments and ghosts are measured along the route as drawn, so they only count going that way.
        if forward {
            segments.extend(library::route_segments(store, route_id));
        }
        let workout = match &req.workout_id {
            Some(id) => Some(library::load_workout(store, id).ok_or("That workout is no longer in your library.")?),
            None => None,
        };
        let ghosts = if forward { library::load_ghosts(store, route_id, &req.ghost_ids) } else { Vec::new() };
        let imported_ghosts = ghosts.iter().map(|g| g.id.clone()).collect();
        let options = RideOptions { workout: workout.clone(), ghosts, segments: segments.clone(), segment_bests: pb.as_ref().map(|p| p.segments.clone()).unwrap_or_default(), laps: req.laps };
        let mut engine = RideEngine::with_options(route.clone(), &settings, pb.clone(), options);
        engine.set_surfaces(world.scene.surfaces.clone());
        engine.set_trails(world.scene.trails.clone());
        engine.set_fords(world.in_ford());
        // The automated check can start part-way along, to look at a particular spot.
        if let Some(at) = std::env::var("VP_SMOKE_AT").ok().filter(|_| std::env::var_os("VP_SMOKE").is_some()).and_then(|v| v.parse::<f64>().ok()) {
            engine.distance = at.clamp(0.0, route.total - 50.0);
            engine.pos = route.sample_at(engine.distance);
            engine.ridden = engine.distance;
        }
        let init = RideInit {
            name: route.name.clone(),
            step: route.step,
            n: route.n,
            total: route.total,
            climbs: route.climbs.clone(),
            real_terrain,
            buildings: world.buildings.count(),
            scenery: world.scene.counts,
            covered: world.scene.covered.clone(),
            layout: LAYOUT,
            rivals: engine.rivals.clone(),
            pb_climbs: pb.map(|p| p.climbs).unwrap_or_default(),
            workout,
            segments,
            centre: {
                let m = route.sample_at(route.total / 2.0);
                [m.lat, m.lon]
            },
            hour: {
                use chrono::Timelike;
                let t = Local::now();
                t.hour() as f64 + t.minute() as f64 / 60.0
            },
            // No village signs on a velodrome's track.
            landmarks: if settings.look.landmarks && track.is_none() { landmarks(&route, map.scenery.as_ref()) } else { Vec::new() },
            laps: engine.laps,
            venue: track.is_some(),
        };
        if std::env::var_os("VP_SMOKE").is_some() {
            for m in &init.landmarks {
                eprintln!("Landmark at {:.0} m ({}): {} {} {}", m.distance, if m.side > 0.0 { "+" } else { "-" }, m.kind, m.name, m.detail);
            }
        }
        Ok(Prepared { route, world, engine, settings, init, imported_ghosts, ride_key })
    }

    /// Starts riding: `resume` carries on a ride from its checkpoint.
    pub async fn start(
        app: &AppHandle,
        store: &Store,
        http: &reqwest::Client,
        devices: Arc<Devices>,
        demo: Arc<DemoRider>,
        req: &RideRequest,
        resume: Option<RideProgress>,
    ) -> Result<(Arc<Session>, RideInit), String> {
        let Prepared { route, world, mut engine, settings, init, imported_ghosts, ride_key } = Self::prepare(app, store, http, req).await?;
        let route_id = req.route_id.as_str();
        if let Some(progress) = resume {
            engine.resume(progress);
            crate::diag::event("ride", format!("carried on from a checkpoint: {:.0} m and {:.0} s ridden", engine.ridden, engine.elapsed));
        }
        // OpenBikeNet and a group-ride room are alternatives on a shared track, so a room is
        // ignored while it is on: decide that first, so the room is never joined at all. The
        // track's length is what OpenBikeNet publishes.
        let obn = if settings.open_bike_net.enabled && !settings.open_bike_net.server.trim().is_empty() {
            velopopuli_core::obn::shared_route(route_id).map(|shared| {
                OBNLink::join(
                    &settings.open_bike_net.server,
                    shared,
                    velopopuli_core::velodrome::track_for(route_id).map_or(0.0, |(t, _)| t.length),
                    &settings.rider.name,
                    settings.open_bike_net.share_power,
                )
            })
        } else {
            None
        };
        let group = req
            .group_room
            .as_ref()
            .filter(|r| obn.is_none() && !r.trim().is_empty())
            .map(|room| GroupLink::join(app.clone(), &settings.group.relay_url, room.trim(), &settings.rider.name, route_id, store));
        crate::diag::event(
            "ride",
            format!(
                "surfaces {} trails {} berms {} fords {} widths {}",
                velopopuli_core::world::surface_runs(&world.scene.surfaces)
                    .iter()
                    .map(|(a, b, s)| format!("{}:{:.0}-{:.0}m", s.name(), *a as f64 * route.step, *b as f64 * route.step))
                    .collect::<Vec<_>>()
                    .join(" "),
                velopopuli_core::world::surface_runs(&world.scene.trails)
                    .iter()
                    .filter_map(|(a, b, t)| t.map(|t| format!("{}:{:.0}-{:.0}m", t.name(), *a as f64 * route.step, *b as f64 * route.step)))
                    .reduce(|a, b| format!("{a} {b}"))
                    .unwrap_or_else(|| "none".into()),
                velopopuli_core::world::surface_runs(&(0..route.n).map(|i| world.bank(i) != 0.0).collect::<Vec<_>>()).iter().filter(|r| r.2).count(),
                world.fords().len(),
                world.scene.widths.iter().step_by(((250.0 / route.step) as usize).max(1)).map(|w| format!("{w:.1}")).collect::<Vec<_>>().join(",")
            ),
        );
        crate::diag::event(
            "ride",
            format!(
                "start route_km={:.1} ascent_m={:.0} mode={:?} virtual_power={} workout={} group={} obn={} devices={}",
                route.total / 1000.0,
                route.ascent,
                settings.trainer.mode,
                settings.trainer.virtual_power,
                req.workout_id.as_deref().unwrap_or("-"),
                group.is_some(),
                obn.is_some(),
                devices.snapshot().devices.iter().map(|d| format!("{}({:?},{:?},control={})", d.id, d.kind, d.status, d.controllable)).collect::<Vec<_>>().join(" ")
            ),
        );
        // Sent once, before the first simulation command, so a trainer that simulates the road
        // itself (FE-C) uses the rider's real mass from the start.
        devices.command_trainer(TrainerCommand::UserConfig { rider_kg: settings.rider.weight_kg, bike_kg: settings.rider.bike_kg });

        let session = Arc::new(Session {
            route_id: ride_key,
            world,
            engine: Arc::new(Mutex::new(engine)),
            settings: Arc::new(Mutex::new(settings)),
            stop: Arc::new(AtomicBool::new(false)),
            group,
            obn,
            imported_ghosts,
            thread: Mutex::new(None),
            checkpointer: Mutex::new(None),
        });
        let thread = std::thread::spawn({
            let (engine, settings, stop, app, group, obn) = (session.engine.clone(), session.settings.clone(), session.stop.clone(), app.clone(), session.group.clone(), session.obn.clone());
            let smart = SmartLink::start(store.dir(), session.settings.lock().unwrap().smart.clone());
            move || run(engine, settings, stop, app, devices, demo, group, obn, smart)
        });
        *session.thread.lock().unwrap() = Some(thread);
        if checkpoint::enabled() {
            let saver = checkpoint::spawn(store.dir().to_path_buf(), req.clone(), session.engine.clone(), session.stop.clone());
            *session.checkpointer.lock().unwrap() = Some(saver);
        }
        Ok((session, init))
    }

    pub fn engine(&self) -> Arc<Mutex<RideEngine>> {
        self.engine.clone()
    }

    pub fn toggle_pause(&self) {
        let mut engine = self.engine.lock().unwrap();
        engine.user_paused = !engine.user_paused;
    }

    /// Applies settings changed mid-ride (trainer mode, ERG target, difficulty).
    pub fn update_settings(&self, settings: Settings) {
        self.engine.lock().unwrap().set_ftp(settings.rider.ftp);
        *self.settings.lock().unwrap() = settings;
    }

    /// Makes the workout harder or easier, in steps of 5%.
    pub fn nudge_intensity(&self, delta: f64) {
        let mut engine = self.engine.lock().unwrap();
        // Judgement call: half to one and a half times the plan covers any sensible adjustment.
        engine.intensity = (engine.intensity + delta).clamp(0.5, 1.5);
    }

    /// Shifts the virtual gear: positive is harder. Does nothing with real gears.
    pub fn shift(&self, delta: i32) {
        let count = gearing::gears(&self.settings.lock().unwrap().gears).len();
        if count == 0 {
            return;
        }
        let mut engine = self.engine.lock().unwrap();
        let next = (engine.gear as i64 + delta as i64).clamp(0, count as i64 - 1) as usize;
        if next != engine.gear {
            engine.gear = next;
            engine.gear_shifted = true;
            crate::diag::raw("ride", format!("shift to gear {}/{count}", next + 1));
        }
    }

    /// What decides between the actions one controller press can mean.
    pub fn controller_context(&self) -> obc::Context {
        let (virtual_gears, trainer) = {
            let s = self.settings.lock().unwrap();
            (!gearing::gears(&s.gears).is_empty(), s.trainer.clone())
        };
        // The same rule as the trainer commands in `run`: workouts hold their targets in ERG if set to.
        let erg = if self.engine.lock().unwrap().workout.is_some() { trainer.workout_erg } else { trainer.mode == TrainerMode::Erg };
        obc::Context { virtual_gears, erg }
    }

    /// Marks a lap without ending the ride.
    pub fn lap(&self) {
        let mut engine = self.engine.lock().unwrap();
        if engine.lap() {
            crate::diag::raw("ride", format!("lap {} marked", engine.laps_finished()));
        }
    }

    /// Skips to the next workout step.
    pub fn skip_step(&self) {
        let mut engine = self.engine.lock().unwrap();
        if let Some(pos) = engine.workout_pos() {
            // Just past the step's end, so the clock lands inside the next step, not on the boundary.
            engine.workout_time += pos.step_left_s + 0.01;
        }
    }

    /// Stops the simulation loop. Safe to call more than once.
    pub fn halt(&self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(g) = &self.group {
            g.leave();
        }
        if let Some(o) = &self.obn {
            o.leave();
        }
        if let Some(thread) = self.thread.lock().unwrap().take() {
            let _ = thread.join();
        }
        if let Some(thread) = self.checkpointer.lock().unwrap().take() {
            let _ = thread.join();
        }
    }

    /// Ends the ride: writes the FIT file and updates bests, profile and history.
    /// Returns `None` (and saves nothing) for rides too short to keep.
    pub fn finish(&self, store: &Store) -> Result<Option<RideSummary>, String> {
        self.halt();
        let engine = self.engine.lock().unwrap();
        let settings = self.settings.lock().unwrap().clone();
        let summary = save_ride(store, &engine, &settings, &self.route_id, self.group.is_some(), &self.imported_ghosts)?;
        // Saved (or too short to keep), so there's nothing left to carry on.
        checkpoint::clear(store);
        Ok(summary)
    }
}

/// Ends a ride: writes the FIT file and updates bests, profile and history.
/// Returns `None` (and saves nothing) for rides too short to keep.
pub fn save_ride(store: &Store, engine: &RideEngine, settings: &Settings, route_id: &str, group: bool, imported_ghosts: &[String]) -> Result<Option<RideSummary>, String> {
    if engine.samples.len() < MIN_SAMPLES {
        return Ok(None);
    }
    let session = engine.session(now_ms(), Local::now().offset().fix().local_minus_utc() as i64);

    let stamp = Local.timestamp_millis_opt(session.start_time as i64).single().unwrap_or_else(Local::now).format("%Y-%m-%d-%H%M");
    let slug: String = engine.route.name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let slug: String = slug.split('-').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("-").chars().take(40).collect();
    let file_name = format!("velopopuli-{stamp}-{}.fit", if slug.is_empty() { "ride" } else { &slug });
    let path = store.save_activity(&file_name, &encode_fit(&engine.samples, &session), &settings.export_dir)?;

    let completed = engine.finished;
    let prev = engine.pb.clone().unwrap_or_default();
    let had_time = prev.time_s > 0.0;
    // Only a whole ride of the route, ridden the way bests are kept, can set the route's best.
    let is_pb = engine.counts_for_route_best() && (!had_time || engine.elapsed < prev.time_s);
    let mut climbs = prev.climbs.clone();
    for (i, t) in &engine.climb_times {
        let best = climbs.entry(*i).or_insert(*t);
        *best = best.min(*t);
    }
    let mut segment_bests = prev.segments.clone();
    let mut segment_prs = Vec::new();
    for (id, best) in &engine.new_segment_bests {
        segment_bests.insert(id.clone(), best.clone());
        if let Some(seg) = engine.segments.iter().find(|s| &s.id == id && s.source == SegmentSource::Remote) {
            segment_prs.push(seg.name.clone());
        }
    }
    let pb = if is_pb {
        // The trace (distance each second) becomes the "best self" ghost. Rounded to 10 cm, which
        // is plenty for a ghost and keeps the stored JSON short.
        PersonalBest { time_s: engine.elapsed, trace: engine.trace.iter().map(|d| (d * 10.0).round() / 10.0).collect(), climbs, segments: segment_bests }
    } else {
        PersonalBest { climbs, segments: segment_bests, ..prev }
    };
    store.set(&format!("pb-{route_id}"), &pb)?;
    if is_pb {
        let mut bests: BTreeMap<String, f64> = store.get("bests").unwrap_or_default();
        bests.insert(route_id.to_string(), engine.elapsed);
        store.set("bests", &bests)?;
    }

    let rides: Vec<RideSummary> = store.get("rides").unwrap_or_default();
    let today = local_day(session.start_time);
    let mut days: Vec<i64> = rides.iter().map(|r| local_day(r.started_at)).collect();
    days.push(today);
    let mut routes: Vec<&str> = rides.iter().map(|r| r.route_id.as_str()).chain([route_id]).collect();
    routes.sort_unstable();
    routes.dedup();
    let goal_before = library::goal_progress(&settings.goal, &rides, 0.0);
    let goal_after = library::goal_progress(&settings.goal, &rides, engine.ridden);
    let ramp_test = engine.workout.as_ref().is_some_and(|w| w.id == "builtin-ramp-test");
    let workout_done = engine.workout.is_some() && engine.workout_pos().is_none();
    let curve = power_curve(&engine.samples.iter().map(|s| s.power).collect::<Vec<_>>());
    // Only suggest a new FTP when it is higher than the current one by more than rounding
    // (2 W, a judgement call), or after a finished ramp test, whose result stands either way.
    let ftp_estimate = estimate_ftp(&curve, ramp_test).filter(|e| e.watts > settings.rider.ftp + 2.0 || (ramp_test && workout_done));
    let hour = {
        use chrono::Timelike;
        Local.timestamp_millis_opt(session.start_time as i64).single().map_or(12, |t| t.hour())
    };
    let beat_other_ghost = completed && engine.rivals.iter().any(|r| r.kind == RivalKind::Ghost && imported_ghosts.contains(&r.id) && r.distance < engine.route.total);
    let facts = RideFacts {
        distance_m: engine.ridden,
        ascent_m: engine.ascent,
        duration_s: engine.elapsed,
        completed,
        beat_pb: is_pb && had_time,
        np: engine.np(),
        ftp: settings.rider.ftp,
        climb_categories: engine.climb_times.keys().filter_map(|i| engine.route.climbs.get(*i)).map(|c| c.category.clone()).collect(),
        workout_done,
        ramp_test,
        beat_other_ghost,
        segment_prs: segment_prs.len(),
        group,
        // For the night-rider badge: starting between 9 pm and 5 am (a judgement call).
        night: !(5..21).contains(&hour),
        week_streak: streaks(&days, today).weeks,
        routes_ridden: routes.len(),
        goal_reached: goal_before < 1.0 && goal_after >= 1.0,
    };
    let mut profile: Profile = store.get("profile").unwrap_or_default();
    let (xp, new_badges) = apply_ride(&mut profile, &facts);
    store.set("profile", &profile)?;

    let summary = RideSummary {
        id: session.start_time.to_string(),
        route_id: route_id.to_string(),
        route_name: engine.route.name.clone(),
        started_at: session.start_time,
        duration_s: engine.elapsed,
        distance_m: engine.ridden,
        ascent_m: engine.ascent,
        avg_power: session.avg_power,
        max_power: session.max_power,
        np: session.np,
        avg_hr: session.avg_hr,
        max_hr: session.max_hr,
        avg_cadence: session.avg_cadence,
        avg_speed: if engine.elapsed > 0.0 { engine.ridden / engine.elapsed } else { 0.0 },
        kj: session.kj,
        tss: engine.tss(),
        completed,
        is_pb,
        xp,
        new_badges,
        file_path: path.to_string_lossy().into_owned(),
        uploads: Default::default(),
        strava_activity_id: None,
        curve,
        workout: engine.workout.as_ref().map(|w| w.name.clone()),
        ftp_estimate,
        segment_prs,
        group,
    };
    let mut rides = rides;
    rides.insert(0, summary.clone());
    // The whole history is one store entry, rewritten after every ride. Judgement call: 1000
    // rides is years of riding while keeping the entry a manageable size. The FIT files are kept.
    rides.truncate(1000);
    store.set("rides", &rides)?;
    Ok(Some(summary))
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// The simulation loop: 50 Hz physics, 20 Hz state to the UI, 1 Hz commands to the trainer.
#[allow(clippy::too_many_arguments)]
fn run(
    engine: Arc<Mutex<RideEngine>>,
    settings: Arc<Mutex<Settings>>,
    stop: Arc<AtomicBool>,
    app: AppHandle,
    devices: Arc<Devices>,
    demo: Arc<DemoRider>,
    group: Option<Arc<GroupLink>>,
    obn: Option<Arc<OBNLink>>,
    smart: Option<SmartLink>,
) {
    let mut last = Instant::now();
    let mut emitted = last;
    // Set in the past so the first trainer command and group update go out on the first tick.
    let mut commanded = last - Duration::from_secs(2);
    // A finished climb's result is shown for a few seconds.
    let mut result_shown: Option<(usize, Instant)> = None;
    let mut segment_shown: Option<(String, Instant)> = None;
    let mut lap_shown: Option<(usize, Instant)> = None;
    let mut shared = last - Duration::from_secs(2);
    let mut obn_shared = last - Duration::from_secs(2);

    while !stop.load(Ordering::SeqCst) {
        std::thread::sleep(TICK);
        let now = Instant::now();
        let dt = (now - last).as_secs_f64();
        last = now;
        let (trainer, rider_ftp) = {
            let s = settings.lock().unwrap();
            (s.trainer.clone(), s.rider.ftp)
        };
        let tel = devices.telemetry(trainer.virtual_power);

        let mut engine = engine.lock().unwrap();
        engine.freewheel = trainer.freewheel;
        let was_freewheeling = engine.freewheeling;
        engine.tick(dt, RideInput { power: tel.power, cadence: tel.cadence, hr: tel.hr }, now_ms());
        // The resistance eases off as soon as the rider stops pedalling, and comes back in steps.
        let share = engine.resistance_share();
        let easing = engine.freewheeling != was_freewheeling || (engine.moving && share > 0.0 && share < 1.0);

        // Once a second, and straight away (but no more than four times a second) after a shift
        // or while freewheeling starts and ends.
        // Once a second is a judgement call from the first version. The 4/s cap is from #2:
        // shifts are sent at once, rate-limited so a burst of presses doesn't flood the trainer.
        // #140 uses the same rate while resistance comes back after freewheeling.
        if now - commanded >= Duration::from_secs(1) || ((engine.gear_shifted || easing) && now - commanded >= Duration::from_millis(250)) {
            commanded = now;
            engine.gear_shifted = false;
            // A workout holds its targets in ERG only if the rider chose that; otherwise it is ridden
            // on the road, as a guide. Paused, the trainer isn't held at a target.
            // During a workout the plain ERG setting doesn't apply: the workout decides.
            let workout_target = engine.workout_target().filter(|_| trainer.workout_erg && !engine.user_paused);
            let cmd = match (workout_target, trainer.mode) {
                (Some(w), _) => TrainerCommand::TargetPower(w),
                (None, TrainerMode::Erg) if engine.workout.is_none() => TrainerCommand::TargetPower(trainer.erg_watts),
                _ => {
                    let (crr, gear_set, mass) = {
                        let s = settings.lock().unwrap();
                        (s.physics.crr, s.gears.clone(), s.rider.weight_kg + s.rider.bike_kg)
                    };
                    let (grade, cw) = (engine.trainer_grade(&trainer), engine.wind_coefficient());
                    // Virtual gears: the gradient that makes the trainer feel like the chosen gear.
                    let list = gearing::gears(&gear_set);
                    let grade =
                        if list.is_empty() { grade } else { gearing::effective_grade(&gear_set, &list, engine.gear.min(list.len() - 1), engine.speed, &gearing::Load { grade, crr, cw, mass }) };
                    // Freewheeling: the flywheel spins down freely, as the cranks would outdoors.
                    let grade = freewheel_grade(grade, engine.resistance_share());
                    TrainerCommand::Simulation { grade, crr, cw }
                }
            };
            engine.target_power = match cmd {
                TrainerCommand::TargetPower(w) => Some(w),
                _ => None,
            };
            let gear_note = {
                let n = gearing::gears(&settings.lock().unwrap().gears).len();
                if n == 0 {
                    "real".to_string()
                } else {
                    format!("{}/{n}", engine.gear.min(n - 1) + 1)
                }
            };
            devices.command_trainer(cmd);
            // One line a second: what the ride used, what was sent, and what each device said.
            let f = |v: Option<f64>| v.map_or_else(|| "-".to_string(), |v| format!("{v:.0}"));
            let per_device: Vec<String> = devices.snapshot().devices.iter().map(|d| format!("{}:{:?}:{}", d.id, d.status, crate::diag::readings(&d.readings).replace(' ', ","))).collect();
            crate::diag::event(
                "ride",
                format!(
                    "t={:.0} power={} cad={} spd={:.1} dist={:.0} grade={:.1} surface={}{}{} has_power={} cmd={} gear={gear_note} devices={}",
                    engine.elapsed,
                    if tel.has_power { format!("{:.0}", tel.power) } else { "-".into() },
                    f(tel.cadence),
                    engine.speed * 3.6,
                    engine.distance,
                    engine.pos.grade * 100.0,
                    engine.surface().name(),
                    engine.trail().map(|t| format!(" trail={}", t.name())).unwrap_or_default(),
                    if engine.freewheeling { " freewheeling" } else { "" },
                    tel.has_power,
                    match cmd {
                        TrainerCommand::Simulation { grade, .. } => format!("sim:{:.1}%", grade * 100.0),
                        TrainerCommand::TargetPower(w) => format!("erg:{w:.0}W"),
                        TrainerCommand::UserConfig { .. } => "config".into(),
                    },
                    per_device.join(" ")
                ),
            );
            if let Some(smart) = &smart {
                smart.update(engine.speed * 3.6, tel.power, tel.hr, rider_ftp);
            }
        }
        // Paused, finished or not pedalling, the engine keeps its last speed (it stops ticking),
        // but to everyone else the rider is standing still.
        let shared_speed = if engine.moving { engine.speed } else { 0.0 };
        if let Some(g) = &group {
            // Twice a second, a judgement call: often enough to see the others move, little
            // enough to keep the relay's traffic small. Their positions aren't moved between updates.
            if now - shared >= Duration::from_millis(500) {
                shared = now;
                g.send(engine.distance, shared_speed, tel.power);
            }
            for update in g.take_updates() {
                match update {
                    crate::group::Update::Rider { id, name, color, distance, speed } => engine.set_remote(&id, &name, color, distance, speed),
                    crate::group::Update::Left(id) => engine.remove_remote(&id),
                }
            }
        }
        if let Some(o) = &obn {
            // OpenBikeNet asks for about one update a second (spec 9 recommends at most 4 Hz).
            if now - obn_shared >= Duration::from_secs(1) {
                obn_shared = now;
                o.send(engine.distance, velopopuli_core::obn::lap(engine.lap), shared_speed, tel.power, tel.cadence);
            }
            for update in o.take_updates() {
                match update {
                    // Prefixed, so a remote id can never match one of our own rivals.
                    crate::obn::Update::Rider { id, name, app, distance, speed } => {
                        engine.set_remote(&format!("{}{id}", crate::obn::ID_PREFIX), &format!("{name} · {app}"), crate::obn::app_color(&app), distance, speed);
                    }
                    crate::obn::Update::Left(id) => engine.remove_remote(&format!("{}{id}", crate::obn::ID_PREFIX)),
                }
            }
        }

        if now - emitted >= EMIT_EVERY {
            emitted = now;
            if let Some(r) = &engine.last_climb_result {
                if result_shown.is_none_or(|(i, _)| i != r.index) {
                    result_shown = Some((r.index, now));
                }
            }
            // How long the result banners stay up: judgement calls, long enough to read at effort
            // (9 s for a climb or segment, 6 s for a lap, #133).
            let show_result = result_shown.is_some_and(|(_, at)| now - at < Duration::from_secs(9));
            if let Some(r) = &engine.last_segment_result {
                if segment_shown.as_ref().is_none_or(|(id, _)| id != &r.id) {
                    segment_shown = Some((r.id.clone(), now));
                }
            }
            let show_segment = segment_shown.as_ref().is_some_and(|(_, at)| now - *at < Duration::from_secs(9));
            if let Some(l) = &engine.last_lap {
                if lap_shown.is_none_or(|(n, _)| n != l.number) {
                    lap_shown = Some((l.number, now));
                }
            }
            let show_lap = lap_shown.is_some_and(|(_, at)| now - at < Duration::from_secs(6));
            let workout_pos = engine.workout_pos();
            let (gear_set, gear_list) = {
                let s = settings.lock().unwrap();
                (s.gears.clone(), gearing::gears(&s.gears))
            };
            let gear = (!gear_list.is_empty()).then(|| {
                let i = engine.gear.min(gear_list.len() - 1);
                GearHud { index: i, count: gear_list.len(), label: gear_list[i].label.clone() }
            });
            // With virtual gears and no cadence sensor, the gear and speed say what the cadence is.
            let (cadence, cadence_estimated) = match (tel.cadence, &gear) {
                (None, Some(g)) if engine.moving && !engine.freewheeling => (Some(gearing::cadence(engine.speed, gear_list[g.index].ratio, gear_set.wheel_mm)), true),
                (c, _) => (c, false),
            };
            let state = RideState {
                distance: engine.distance,
                lap: engine.lap,
                lap_result: engine.last_lap.as_ref().filter(|_| show_lap),
                ridden: engine.ridden,
                speed: engine.speed,
                // What the ride counts: nothing while freewheeling, whatever the trainer says.
                power: if engine.freewheeling { 0.0 } else { tel.power },
                hr: tel.hr,
                cadence,
                cadence_estimated,
                gear,
                trail: engine.trail(),
                ford: engine.ford(),
                elapsed: engine.elapsed,
                grade: engine.pos.grade,
                ele: engine.pos.ele,
                ascent: engine.ascent,
                moving: engine.moving,
                freewheeling: engine.freewheeling,
                paused: engine.user_paused,
                finished: engine.finished,
                has_power: tel.has_power,
                no_sensors: devices.is_empty(),
                has_trainer: devices.has_trainer(),
                lat: engine.pos.lat,
                lon: engine.pos.lon,
                gap: engine.ghost_gap(),
                climb_index: engine.climb_index,
                climb_elapsed: engine.climb_elapsed(),
                climb_result: engine.last_climb_result.as_ref().filter(|_| show_result),
                rivals: engine.rivals.iter().map(|r| RivalState { id: &r.id, name: &r.name, kind: r.kind, color: r.color, distance: r.distance, speed: r.speed }).collect(),
                demo_target: demo.target(&devices),
                samples: engine.samples.len(),
                workout: workout_pos,
                workout_time: engine.workout_time,
                workout_target: workout_pos.map(|p| p.target * rider_ftp * engine.intensity),
                intensity: engine.intensity,
                cue: engine.workout.as_ref().and_then(|w| w.cue_at(engine.workout_time)),
                segment: engine.segment_live(),
                segment_result: engine.last_segment_result.as_ref().filter(|_| show_segment),
                group_status: group.as_ref().map(|g| g.status()).or_else(|| obn.as_ref().map(|o| o.status())),
            };
            let _ = app.emit("ride:state", &state);
        }
    }
    {
        let e = engine.lock().unwrap();
        crate::diag::event("ride", format!("end distance_m={:.0} elapsed_s={:.0}", e.ridden, e.elapsed));
    }
    // Leave the trainer on a flat road rather than stuck on the last gradient.
    // 0.004 and 0.2 are the default rolling resistance and roughly the default CdA's wind
    // coefficient at sea level, so the trainer feels like an ordinary flat road.
    devices.command_trainer(TrainerCommand::Simulation { grade: 0.0, crr: 0.004, cw: 0.2 });
    if let Some(smart) = smart {
        smart.stop();
    }
}
