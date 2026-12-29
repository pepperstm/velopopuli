use std::sync::Arc;

use velopopuli_core::fit::{encode_fit, fit_crc, FitSample, FitSession};
use velopopuli_core::gamify::{apply_ride, level_for, RideFacts};
use velopopuli_core::gpx::{build_route, demo_route, haversine, parse_gpx, RawPoint, Route, M_PER_DEG};
use velopopuli_core::physics::{step_speed, PhysicsParams};
use velopopuli_core::ride::{freewheel_grade, GhostTrace, RideEngine, RideInput, RideOptions, RivalKind};
use velopopuli_core::segments::{Segment, SegmentSource};
use velopopuli_core::types::{BotSettings, PersonalBest, Profile, Settings};
use velopopuli_core::world::{align_dem, Dem, Surface, Trail, World, CELLS, CHUNK, FAR_CELLS, TILE, TREE_FLOATS};

/// A straight road heading north with a given elevation profile.
fn straight(length_m: f64, ele_at: impl Fn(f64) -> Option<f64>) -> Vec<RawPoint> {
    (0..=(length_m / 10.0) as usize)
        .map(|i| {
            let d = i as f64 * 10.0;
            RawPoint { lat: 45.0 + d / M_PER_DEG, lon: 7.0, ele: ele_at(d) }
        })
        .collect()
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

mod gpx {
    use super::*;

    #[test]
    fn a_route_can_be_ridden_reversed_or_out_and_back() {
        use velopopuli_core::gpx::Direction;
        // Flat for a kilometre, then a kilometre's climb at 6%.
        let points = straight(2000.0, |d| Some(100.0 + (d - 1000.0).max(0.0) * 0.06));
        let forward = build_route("Col", &Direction::Forward.apply(&points)).unwrap();
        let reverse = build_route("Col", &Direction::Reverse.apply(&points)).unwrap();
        let both = build_route("Col", &Direction::OutAndBack.apply(&points)).unwrap();

        assert!(close(reverse.total, forward.total, 1.0));
        assert!(close(reverse.ascent, forward.descent, 2.0) && close(reverse.descent, forward.ascent, 2.0), "the climb is a descent the other way");
        assert_eq!(forward.climbs.len(), 1);
        assert!(reverse.climbs.is_empty());
        assert!(close(reverse.sample_at(0.0).ele, forward.sample_at(forward.total).ele, 1.0));
        assert!(reverse.sample_at(100.0).grade < -0.05);

        // Rounding the turn at the far end cuts it a little short.
        assert!(close(both.total, 2.0 * forward.total, 30.0), "{} vs {}", both.total, forward.total);
        assert!(close(both.ascent, forward.ascent, 3.0) && close(both.descent, forward.ascent, 3.0));
        let (start, end) = (both.sample_at(0.0), both.sample_at(both.total));
        assert!(haversine(start.lat, start.lon, end.lat, end.lon) < 15.0, "it finishes where it started");
        assert!(both.closed, "so it can be ridden for laps, like a loop");
        assert_eq!(both.climbs.len(), 1, "the climb is on the way out; the way back goes down it");
        assert!(both.climbs[0].end <= forward.total + 10.0);
    }

    #[test]
    fn parses_track_points_elevation_and_name() {
        let gpx = r#"<?xml version="1.0"?><gpx xmlns="http://www.topografix.com/GPX/1/1"><metadata><name>meta</name></metadata><trk><name>Col &amp; Back</name><trkseg>
          <trkpt lat="45.0" lon="7.0"><ele>100.5</ele><time>2024-01-01T00:00:00Z</time></trkpt>
          <trkpt lon='7.001' lat='45.001'><ele>110</ele></trkpt>
          <trkpt lat="45.002" lon="7.002"/>
        </trkseg></trk></gpx>"#;
        let (name, points) = parse_gpx(gpx).unwrap();
        assert_eq!(name, "Col & Back");
        assert_eq!(points, vec![RawPoint { lat: 45.0, lon: 7.0, ele: Some(100.5) }, RawPoint { lat: 45.001, lon: 7.001, ele: Some(110.0) }, RawPoint { lat: 45.002, lon: 7.002, ele: None },]);
    }

    #[test]
    fn falls_back_to_route_points_and_rejects_bad_files() {
        let rte = r#"<gpx><rte><rtept lat="1" lon="2"/><rtept lat="1.1" lon="2"/></rte></gpx>"#;
        assert_eq!(parse_gpx(rte).unwrap().1.len(), 2);
        assert!(parse_gpx("<gpx></gpx>").is_err());
        assert!(parse_gpx("not xml at all").is_err());
    }

    #[test]
    fn resamples_to_a_fixed_step_with_correct_length_and_gradient() {
        let route = build_route("ramp", &straight(2000.0, |d| Some(100.0 + d * 0.05))).unwrap();
        assert_eq!(route.step, 5.0);
        assert!(route.total > 1990.0 && route.total <= 2001.0);
        assert!(close(route.grade[200] as f64, 0.05, 0.001));
        assert!(route.ascent > 90.0 && route.ascent < 101.0);
        let p = route.sample_at(1000.0);
        assert!(close(p.ele, 150.0, 0.5));
        // Heading north = −Z in the 3D frame.
        assert!(route.z[route.n - 1] < route.z[0] - 1900.0);
        assert!(route.x.iter().all(|x| x.abs() < 0.01));
    }

    #[test]
    fn detects_and_categorises_a_climb() {
        // 2 km flat, 5 km at 8%, 2 km flat.
        let route = build_route("col", &straight(9000.0, |d| Some(200.0 + (d - 2000.0).clamp(0.0, 5000.0) * 0.08))).unwrap();
        assert_eq!(route.climbs.len(), 1);
        let c = &route.climbs[0];
        assert!(c.start > 1900.0 && c.start < 2150.0, "start {}", c.start);
        assert!(c.end > 6900.0 && c.end < 7150.0, "end {}", c.end);
        assert!(c.gain > 385.0);
        assert_eq!(c.category, "2");
    }

    #[test]
    fn handles_routes_without_elevation() {
        let route = build_route("flat", &straight(1000.0, |_| None)).unwrap();
        assert!(!route.has_elevation);
        assert_eq!(route.ascent, 0.0);
        assert!(route.climbs.is_empty());
    }

    #[test]
    fn rounds_sharp_corners() {
        // 500 m north then a 90° turn east.
        let mut pts = straight(500.0, |_| Some(0.0));
        let corner = *pts.last().unwrap();
        pts.extend((1..=50).map(|i| RawPoint { lon: corner.lon + i as f64 * 10.0 / (M_PER_DEG * 45f64.to_radians().cos()), ..corner }));
        let route = build_route("corner", &pts).unwrap();
        // No single 5 m step turns by more than ~30°, where the raw polyline turned 90° at once.
        let mut worst = 0.0f64;
        for i in 1..route.n - 1 {
            let h1 = (route.x[i] - route.x[i - 1]).atan2(route.z[i] - route.z[i - 1]);
            let h2 = (route.x[i + 1] - route.x[i]).atan2(route.z[i + 1] - route.z[i]);
            let d = (h2 - h1).sin().atan2((h2 - h1).cos()).abs();
            worst = worst.max(d);
        }
        assert!(worst < 0.55, "worst turn {worst}");
        assert!(route.total > 985.0 && route.total < 1001.0);
    }

    #[test]
    fn builds_the_demo_loop() {
        let route = demo_route();
        assert!(route.total > 10_000.0);
        assert!(!route.climbs.is_empty());
        assert!(route.grade.iter().cloned().fold(0.0f32, f32::max) < 0.16);
    }
}

mod physics {
    use super::*;

    fn settle(power: f64, grade: f64) -> f64 {
        let p = PhysicsParams { mass: 84.0, crr: 0.004, cda: 0.32, max_speed: 25.0 };
        let mut v = 0.0;
        for _ in 0..6000 {
            v = step_speed(v, power, grade, 0.0, &p, 0.1);
        }
        v * 3.6
    }

    #[test]
    fn gives_realistic_steady_state_speeds() {
        let flat = settle(250.0, 0.0);
        assert!(flat > 33.0 && flat < 38.0, "flat {flat}");
        let climb = settle(250.0, 0.08);
        assert!(climb > 11.0 && climb < 14.0, "climb {climb}");
    }

    /// Where power meets gravity, rolling resistance and drag: the speed the model should settle at.
    fn balance(power: f64, grade: f64) -> f64 {
        let cos = 1.0 / (1.0 + grade * grade).sqrt();
        let (mut lo, mut hi) = (0.0, 30.0);
        for _ in 0..60 {
            let v = (lo + hi) / 2.0;
            let resist = 84.0 * 9.80665 * (grade * cos + 0.004 * cos) + 0.5 * 1.225 * 0.32 * v * v;
            if resist * v < power * 0.975 {
                lo = v
            } else {
                hi = v
            }
        }
        lo * 3.6
    }

    #[test]
    fn climbs_steep_grades_slowly_instead_of_stalling() {
        // #92: at 140 W a floor on speed in the pedalling force stopped the rider dead from about 10.5%.
        for grade in [0.08, 0.10, 0.11, 0.12, 0.14, 0.20, 0.30] {
            let (got, want) = (settle(140.0, grade), balance(140.0, grade));
            assert!(close(got, want, 0.01 * want), "{}%: {got} km/h, expected {want}", grade * 100.0);
        }
        // From a standstill, and from a speed already too slow for the old floor.
        let p = PhysicsParams { mass: 84.0, crr: 0.004, cda: 0.32, max_speed: 22.0 };
        for start in [0.0, 0.5] {
            let mut v = start;
            for _ in 0..6000 {
                v = step_speed(v, 140.0, 0.11, 630.0, &p, 0.1);
            }
            assert!(v > 1.0, "from {start} m/s: {v}");
        }
    }

    #[test]
    fn coasts_downhill_stalls_uphill_and_respects_the_speed_cap() {
        assert!(settle(0.0, -0.05) > 40.0);
        assert_eq!(settle(0.0, 0.05), 0.0);
        assert!(close(settle(400.0, -0.15), 90.0, 1e-6));
    }
}

mod fit {
    use super::*;

    #[test]
    fn computes_the_reference_crc() {
        // CRC-16/ARC check value.
        assert_eq!(fit_crc(b"123456789"), 0xbb3d);
    }

    #[test]
    fn writes_a_file_an_independent_decoder_reads_back() {
        let t0: u64 = 1_768_500_000_000; // 2026-01-15T18:00:00Z
        let samples: Vec<FitSample> = (0..120)
            .map(|i| FitSample {
                time: t0 + i * 1000,
                lat: 46.2 + i as f64 * 1e-5,
                lon: -7.6 - i as f64 * 1e-5,
                ele: 620.0 + i as f64 * 0.1,
                dist: i as f64 * 8.0,
                speed: 8.0,
                power: 200.0 + i as f64,
                hr: (i != 0).then_some(140.0),
                cadence: Some(88.0),
                target_power: (i % 2 == 0).then_some(250.0 + i as f64),
            })
            .collect();
        let session = FitSession {
            start_time: t0,
            end_time: t0 + 119_000,
            timer_s: 119.0,
            distance_m: 952.0,
            ascent_m: 12.0,
            avg_power: 259.0,
            max_power: 319.0,
            np: 262.0,
            avg_hr: 140.0,
            max_hr: 140.0,
            avg_cadence: 88.0,
            max_cadence: 88.0,
            max_speed: 8.0,
            kj: 30.8,
            ..Default::default()
        };
        let bytes = encode_fit(&samples, &session);
        let records = fitparser::from_bytes(&bytes).expect("valid FIT file");

        let field = |r: &fitparser::FitDataRecord, name: &str| -> Option<String> { r.fields().iter().find(|f| f.name() == name).map(|f| f.value().to_string()) };
        let num = |r: &fitparser::FitDataRecord, name: &str| -> f64 { field(r, name).unwrap_or_else(|| panic!("missing {name}")).parse().unwrap() };
        let of_kind = |kind: fitparser::profile::MesgNum| -> Vec<&fitparser::FitDataRecord> { records.iter().filter(|r| r.kind() == kind).collect() };

        let recs = of_kind(fitparser::profile::MesgNum::Record);
        assert_eq!(recs.len(), 120);
        let r = recs[60];
        assert_eq!(num(r, "power"), 260.0);
        assert_eq!(num(r, "cadence"), 88.0);
        assert_eq!(num(r, "heart_rate"), 140.0);
        assert!(close(num(r, "distance"), 480.0, 0.01));
        assert!(close(num(r, "enhanced_altitude").max(field(r, "altitude").and_then(|v| v.parse().ok()).unwrap_or(0.0)), 626.0, 0.3));
        // Positions come back in semicircles.
        let semi = 2_147_483_648.0 / 180.0;
        assert!(close(num(r, "position_lat") / semi, 46.2006, 1e-4));
        assert!(close(num(r, "position_long") / semi, -7.6006, 1e-4));
        // The developer field carries the trainer's target, and is absent when there was none.
        assert_eq!(field(recs[60], "target_power").as_deref(), Some("310"));
        assert!(field(recs[61], "target_power").is_none());
        assert_eq!(of_kind(fitparser::profile::MesgNum::DeveloperDataId).len(), 1);
        // application_id is VeloPopuli's fixed UUID d15c7f0c-de7b-4272-8c63-37ff17f724f6; changing it would orphan old files.
        let app_id = [0xd1, 0x5c, 0x7f, 0x0c, 0xde, 0x7b, 0x42, 0x72, 0x8c, 0x63, 0x37, 0xff, 0x17, 0xf7, 0x24, 0xf6];
        assert!(bytes.windows(16).any(|w| w == app_id), "developer_data_id must carry the VeloPopuli UUID");
        let desc = of_kind(fitparser::profile::MesgNum::FieldDescription);
        assert_eq!(desc.len(), 1);
        assert_eq!(field(desc[0], "field_name").as_deref(), Some("target_power"));
        assert_eq!(field(desc[0], "units").as_deref(), Some("watts"));
        let n = bytes.len();
        assert_eq!(fit_crc(&bytes[..n - 2]), u16::from_le_bytes([bytes[n - 2], bytes[n - 1]]));
        assert!(field(recs[0], "heart_rate").is_none(), "missing HR must be encoded as invalid");

        let sessions = of_kind(fitparser::profile::MesgNum::Session);
        let s = sessions[0];
        assert_eq!(field(s, "sport").as_deref(), Some("cycling"));
        assert_eq!(field(s, "sub_sport").as_deref(), Some("virtual_activity"));
        assert!(close(num(s, "total_distance"), 952.0, 0.01));
        assert!(close(num(s, "total_timer_time"), 119.0, 0.01));
        assert_eq!(num(s, "avg_power"), 259.0);
        assert_eq!(num(s, "normalized_power"), 262.0);
        assert_eq!(num(s, "total_ascent"), 12.0);
        assert_eq!(of_kind(fitparser::profile::MesgNum::Lap).len(), 1);
        assert_eq!(field(of_kind(fitparser::profile::MesgNum::FileId)[0], "type").as_deref(), Some("activity"));
    }
}

mod ride {
    use super::*;

    fn settings() -> Settings {
        Settings { bots: BotSettings { enabled: true, wkg: vec![2.0] }, ..Default::default() }
    }

    fn run(engine: &mut RideEngine, seconds: u32, power: f64, clock: &mut u64) {
        for _ in 0..seconds * 10 {
            if engine.finished {
                break;
            }
            *clock += 100;
            engine.tick(0.1, RideInput { power, cadence: Some(90.0), hr: Some(150.0) }, *clock);
        }
    }

    fn flat() -> Arc<Route> {
        Arc::new(build_route("flat", &straight(3000.0, |_| Some(100.0))).unwrap())
    }

    /// A closed loop of about `length_m`, a circle of points every ~10 m, with a height by distance round it.
    fn ring_with(length_m: f64, ele_at: impl Fn(f64) -> f64) -> Arc<Route> {
        let r = length_m / std::f64::consts::TAU;
        let n = (length_m / 10.0) as usize;
        let pts: Vec<RawPoint> = (0..=n)
            .map(|i| {
                let a = i as f64 / n as f64 * std::f64::consts::TAU;
                RawPoint { lat: 45.0 + r * a.sin() / M_PER_DEG, lon: 7.0 + r * a.cos() / (M_PER_DEG * 45f64.to_radians().cos()), ele: Some(ele_at(a / std::f64::consts::TAU * length_m)) }
            })
            .collect();
        Arc::new(build_route("ring", &pts).unwrap())
    }

    fn ring(length_m: f64) -> Arc<Route> {
        ring_with(length_m, |_| 100.0)
    }

    fn lap_engine(route: Arc<Route>, laps: Option<u32>, pb: Option<PersonalBest>) -> RideEngine {
        RideEngine::with_options(route, &settings(), pb, RideOptions { laps, ..Default::default() })
    }

    /// Rides at `power` until the engine is on lap `lap` (or stops), so one lap can be ridden harder than the next.
    fn ride_until_lap(engine: &mut RideEngine, lap: u32, power: f64, clock: &mut u64) {
        for _ in 0..200_000 {
            if engine.finished || engine.lap >= lap {
                return;
            }
            *clock += 100;
            engine.tick(0.1, RideInput { power, cadence: Some(90.0), hr: Some(150.0) }, *clock);
        }
        panic!("never reached lap {lap}");
    }

    #[test]
    fn laps_wrap_at_the_line_and_count_up() {
        let route = ring(1000.0);
        assert!(route.closed);
        let mut clock = 1_700_000_000_000;
        let mut engine = lap_engine(route.clone(), Some(0), None);
        run(&mut engine, 300, 250.0, &mut clock);
        assert!(!engine.finished);
        assert!(engine.lap >= 2);
        assert!(engine.distance < route.total);
        assert!(close(engine.ridden, (engine.lap - 1) as f64 * route.total + engine.distance, 1e-6));
        assert!(engine.samples.windows(2).all(|w| w[1].dist > w[0].dist));
        assert!(close(engine.samples.last().unwrap().dist, engine.ridden, 1e-6));
        assert_eq!(engine.session(clock, 0).distance_m, engine.ridden);
    }

    #[test]
    fn finishes_after_the_chosen_laps() {
        let route = ring(1000.0);
        let mut clock = 0;
        let mut engine = lap_engine(route.clone(), Some(2), None);
        run(&mut engine, 3600, 250.0, &mut clock);
        assert!(engine.finished);
        assert_eq!(engine.lap, 2);
        assert_eq!(engine.distance, route.total);
        assert!(close(engine.ridden, 2.0 * route.total, 1e-6));
        assert!(!engine.counts_for_route_best());
    }

    #[test]
    fn without_laps_a_loop_finishes_once_as_before() {
        let route = ring(1000.0);
        let mut clock = 0;
        let mut engine = lap_engine(route.clone(), None, None);
        run(&mut engine, 3600, 250.0, &mut clock);
        assert!(engine.finished);
        assert_eq!(engine.lap, 1);
        assert_eq!(engine.ridden, engine.distance);
        assert_eq!(engine.distance, route.total);
        assert!(engine.counts_for_route_best());
    }

    #[test]
    fn an_open_route_ignores_laps() {
        let route = flat();
        let mut clock = 0;
        let mut engine = lap_engine(route.clone(), Some(3), None);
        assert!(engine.laps.is_none());
        run(&mut engine, 3600, 250.0, &mut clock);
        assert!(engine.finished);
        assert_eq!(engine.ridden, route.total);
    }

    #[test]
    fn a_weak_bot_keeps_climbing_a_steep_hill() {
        // #92: bots ride at a fixed power, so one that stalled never moved again.
        let route = Arc::new(build_route("wall", &straight(3000.0, |d| Some(100.0 + 0.12 * d))).unwrap());
        let weak = Settings { bots: BotSettings { enabled: true, wkg: vec![1.5] }, ..Default::default() };
        let mut engine = RideEngine::new(route, &weak, None);
        let mut clock = 0;
        run(&mut engine, 600, 300.0, &mut clock);
        let bot = engine.rivals.iter().find(|r| r.kind == RivalKind::Bot).unwrap();
        assert!(bot.speed > 0.8, "bot speed {}", bot.speed);
        assert!(bot.distance > 400.0, "bot only got {} m", bot.distance);
    }

    #[test]
    fn bots_go_round_on_a_lap_ride() {
        let route = ring(1000.0);
        let mut clock = 0;
        let mut engine = lap_engine(route.clone(), Some(0), None);
        run(&mut engine, 600, 250.0, &mut clock);
        let bot = engine.rivals.iter().find(|r| r.kind == RivalKind::Bot).unwrap();
        assert!(bot.distance < route.total);
        assert!(bot.speed > 1.0);
    }

    #[test]
    fn no_ghosts_on_a_lap_ride() {
        let route = ring(1000.0);
        let pb = PersonalBest { time_s: 100.0, trace: vec![0.0, 10.0], ..Default::default() };
        let mut clock = 0;
        let mut engine = lap_engine(route.clone(), Some(0), Some(pb));
        run(&mut engine, 30, 250.0, &mut clock);
        assert!(engine.rivals.iter().all(|r| r.kind != RivalKind::Ghost));
        assert!(engine.ghost_gap().is_none());

        let ghost = GhostTrace { id: "g".into(), name: "Friend".into(), color: 1, trace: Arc::new(vec![0.0, 10.0]) };
        let engine = RideEngine::with_options(route, &settings(), None, RideOptions { laps: Some(0), ghosts: vec![ghost], ..Default::default() });
        assert!(engine.rivals.iter().all(|r| r.kind != RivalKind::Ghost));
    }

    #[test]
    fn segments_are_timed_each_lap_and_keep_the_fastest() {
        let route = ring(1000.0);
        let segment =
            Segment { id: "whole".into(), name: "Whole lap".into(), source: SegmentSource::Remote, connector: Some("strava".into()), start: 0.0, end: route.total, avg_grade: 0.0, record: None };
        let mut engine = RideEngine::with_options(route, &settings(), None, RideOptions { laps: Some(0), segments: vec![segment], ..Default::default() });
        let mut clock = 0;
        ride_until_lap(&mut engine, 2, 300.0, &mut clock);
        let first = engine.last_segment_result.as_ref().expect("timed on the first crossing").time_s;
        ride_until_lap(&mut engine, 3, 150.0, &mut clock);
        let second = engine.last_segment_result.as_ref().unwrap().time_s;
        assert!(second > first);
        assert_eq!(engine.new_segment_bests["whole"].time_s, first);
    }

    #[test]
    fn climbs_are_timed_again_each_lap() {
        let route = ring_with(3000.0, |d| 100.0 + (d.clamp(500.0, 1500.0) - 500.0) * 0.06 - (d.clamp(1500.0, 2500.0) - 1500.0) * 0.06);
        assert!(route.closed);
        assert_eq!(route.climbs.len(), 1);
        let mut engine = lap_engine(route, Some(0), None);
        let mut clock = 0;
        ride_until_lap(&mut engine, 2, 300.0, &mut clock);
        let first = engine.last_climb_result.as_ref().expect("climb timed on lap 1").time_s;
        let seen = engine.last_climb_result.as_ref().unwrap().time_s;
        assert_eq!(seen, first);
        // Keep riding into lap 2 and past its climb.
        let mut second = None;
        for _ in 0..200_000 {
            clock += 100;
            engine.tick(0.1, RideInput { power: 180.0, cadence: Some(90.0), hr: Some(150.0) }, clock);
            if engine.lap >= 3 {
                break;
            }
            let t = engine.last_climb_result.as_ref().unwrap().time_s;
            if t != first {
                second = Some(t);
                break;
            }
        }
        let second = second.expect("climb timed again on lap 2");
        assert!(second > first);
        assert_eq!(engine.climb_times[&0], first);
    }

    #[test]
    fn stays_put_until_the_rider_pedals_then_records_one_sample_per_second() {
        let mut clock = 1_700_000_000_000;
        let mut engine = RideEngine::new(flat(), &settings(), None);
        run(&mut engine, 5, 0.0, &mut clock);
        assert_eq!(engine.distance, 0.0);
        assert_eq!(engine.elapsed, 0.0);
        run(&mut engine, 60, 200.0, &mut clock);
        assert_eq!(engine.samples.len(), 60);
        assert!(close(engine.elapsed, 60.0, 1e-6));
        assert!(engine.distance > 350.0);
        assert_eq!(engine.avg_power(), 200.0);
        assert!(close(engine.np(), 200.0, 1e-6));
        assert!(close(engine.kj(), 12.0, 1e-6));
        assert!(engine.rivals[0].distance > 200.0);
        assert!(engine.samples.windows(2).all(|w| w[1].time > w[0].time));
    }

    #[test]
    fn finishes_the_route_times_climbs_and_reports_the_gap_to_the_ghost() {
        let route = Arc::new(build_route("hill", &straight(3000.0, |d| Some(100.0 + (d - 1000.0).clamp(0.0, 1000.0) * 0.06))).unwrap());
        assert_eq!(route.climbs.len(), 1);
        let mut clock = 1_700_000_000_000;
        let mut first = RideEngine::new(route.clone(), &settings(), None);
        run(&mut first, 3600, 220.0, &mut clock);
        assert!(first.finished);
        assert_eq!(first.distance, route.total);
        assert!(first.climb_times[&0] > 60.0);
        assert!(first.ghost_gap().is_none());
        assert!(first.ascent > 50.0);

        let pb = PersonalBest { time_s: first.elapsed, trace: first.trace.clone(), climbs: first.climb_times.clone(), ..Default::default() };
        let mut second = RideEngine::new(route, &settings(), Some(pb));
        assert_eq!(second.rivals[0].kind, RivalKind::Ghost);
        run(&mut second, 120, 300.0, &mut clock);
        // More power than the PB ride → ahead of the ghost → negative gap.
        assert!(second.ghost_gap().unwrap() < -3.0);
        assert!(second.rivals[0].distance < second.distance);
        run(&mut second, 3600, 300.0, &mut clock);
        assert!(second.elapsed < first.elapsed);
        let result = second.last_climb_result.as_ref().unwrap();
        assert!(close(result.previous_best.unwrap(), first.climb_times[&0], 1e-9));
        assert!(result.time_s < first.climb_times[&0]);
    }

    #[test]
    fn pauses_on_request() {
        let mut clock = 0;
        let mut engine = RideEngine::new(flat(), &settings(), None);
        run(&mut engine, 10, 200.0, &mut clock);
        let d = engine.distance;
        engine.user_paused = true;
        run(&mut engine, 10, 200.0, &mut clock);
        assert_eq!(engine.distance, d);
        assert_eq!(engine.trainer_grade(&Default::default()), 0.0);
    }

    #[test]
    fn stopping_pedalling_is_told_from_a_flywheel_spinning_down() {
        let input = |power: f64, cadence: Option<f64>| RideInput { power, cadence, hr: None };
        assert!(input(25.0, Some(0.0)).coasting(), "watts with still cranks are the flywheel");
        assert!(!input(120.0, Some(0.0)).coasting(), "a cadence sensor that dropped out isn't a stop");
        assert!(!input(25.0, Some(70.0)).coasting(), "soft pedalling is still pedalling");
        assert!(input(2.0, None).coasting());
        assert!(!input(25.0, None).coasting());
    }

    #[test]
    fn freewheeling_coasts_downhill_and_ignores_the_flywheel() {
        // 4 km falling at 6%.
        let route = Arc::new(build_route("descent", &straight(4000.0, |d| Some(500.0 - d * 0.06))).unwrap());
        let ride = |freewheel: bool| {
            let mut s = settings();
            s.trainer.freewheel = freewheel;
            let mut engine = RideEngine::new(route.clone(), &s, None);
            let mut clock = 0;
            run(&mut engine, 20, 200.0, &mut clock);
            let pedalled = engine.speed;
            // The rider stops pedalling; the trainer reports 30 W as its flywheel slows.
            for _ in 0..100 {
                clock += 100;
                engine.tick(0.1, RideInput { power: 30.0, cadence: Some(0.0), hr: None }, clock);
            }
            (pedalled, engine)
        };
        let (pedalled, coasting) = ride(true);
        assert!(coasting.freewheeling);
        assert!(coasting.speed > pedalled, "picks up speed downhill: {pedalled} -> {}", coasting.speed);
        assert_eq!(coasting.power, 0.0, "the flywheel's watts aren't counted");
        assert_eq!(coasting.resistance_share(), 0.0);

        let (_, counted) = ride(false);
        assert!(!counted.freewheeling);
        assert_eq!(counted.power, 30.0);
        assert!(counted.speed > coasting.speed, "without freewheel the 30 W still pushes");
    }

    #[test]
    fn the_trainer_resistance_comes_back_smoothly() {
        let mut engine = RideEngine::new(flat(), &settings(), None);
        let mut clock = 0;
        run(&mut engine, 10, 200.0, &mut clock);
        assert_eq!(engine.resistance_share(), 1.0);
        clock += 100;
        engine.tick(0.1, RideInput { power: 0.0, cadence: Some(0.0), hr: None }, clock);
        assert!(engine.freewheeling);
        assert_eq!(engine.resistance_share(), 0.0);
        assert_eq!(freewheel_grade(0.05, engine.resistance_share()), 0.0, "no climbing resistance while coasting");
        assert_eq!(freewheel_grade(-0.04, 0.0), -0.04, "descents pass through");
        run(&mut engine, 1, 200.0, &mut clock);
        assert!(!engine.freewheeling);
        let share = engine.resistance_share();
        assert!(share > 0.4 && share < 0.6, "half way back after a second: {share}");
        run(&mut engine, 2, 200.0, &mut clock);
        assert_eq!(engine.resistance_share(), 1.0);
    }

    #[test]
    fn rough_surfaces_roll_heavier_on_screen_and_on_the_trainer() {
        let route = flat();
        let ride = |surface: Surface, feel: bool| {
            let mut s = settings();
            s.physics.road_surfaces = feel;
            let mut engine = RideEngine::new(route.clone(), &s, None);
            engine.set_surfaces(vec![surface; route.n]);
            let mut clock = 0;
            run(&mut engine, 120, 200.0, &mut clock);
            (engine.distance, engine.trainer_grade(&Default::default()), engine.surface(), engine.rivals[0].distance)
        };
        let (tarmac, tarmac_grade, _, tarmac_bot) = ride(Surface::Asphalt, true);
        let (gravel, gravel_grade, surface, gravel_bot) = ride(Surface::Gravel, true);
        let (cobbles, cobbles_grade, _, _) = ride(Surface::Cobbles, true);
        let (unfelt, unfelt_grade, _, _) = ride(Surface::Cobbles, false);
        assert_eq!(surface, Surface::Gravel);
        // Same power, slower on rougher ground; pace riders too.
        assert!(gravel < tarmac - 50.0 && cobbles < gravel - 20.0, "{tarmac} {gravel} {cobbles}");
        assert!(gravel_bot < tarmac_bot - 20.0);
        // The trainer gets the extra rolling resistance as gradient: 0.004 × (2.5 − 1).
        assert_eq!(tarmac_grade, 0.0);
        assert!(close(gravel_grade, 0.006, 1e-9));
        assert!(cobbles_grade > gravel_grade);
        // Turned off, every surface rides like tarmac.
        assert!(close(unfelt, tarmac, 1e-9));
        assert_eq!(unfelt_grade, 0.0);
    }

    #[test]
    fn harder_trails_roll_heavier() {
        let route = flat();
        let ride = |trail: Option<Trail>| {
            let mut engine = RideEngine::new(route.clone(), &settings(), None);
            engine.set_surfaces(vec![Surface::Dirt; route.n]);
            engine.set_trails(vec![trail; route.n]);
            let mut clock = 0;
            run(&mut engine, 120, 200.0, &mut clock);
            (engine.distance, engine.trainer_grade(&Default::default()), engine.trail())
        };
        let (dirt, dirt_grade, _) = ride(None);
        let (ungraded, _, _) = ride(Some(Trail::default()));
        let (easy, _, _) = ride(Some(Trail { grade: Some(1), estimated: false }));
        let (hard, hard_grade, on) = ride(Some(Trail { grade: Some(3), estimated: false }));
        assert_eq!(on, Some(Trail { grade: Some(3), estimated: false }));
        // An ungraded trail rides as its surface; graded ones get harder with the grade.
        assert!(close(ungraded, dirt, 1e-9));
        assert!(easy < dirt && hard < easy - 50.0, "{dirt} {easy} {hard}");
        // The trainer feels it: 0.004 × (8 − 1) for S3, against 0.004 × (3.5 − 1) on plain earth.
        assert!(close(hard_grade, 0.028, 1e-9) && close(dirt_grade, 0.010, 1e-9));
    }

    #[test]
    fn graded_trails_are_ridden_no_faster_than_their_grade_allows() {
        // A steep descent: on a road the rider would reach the descent limit.
        let route = Arc::new(build_route("descent", &straight(3000.0, |d| Some(1000.0 - d * 0.08))).unwrap());
        let ride = |trail: Option<Trail>| {
            let mut engine = RideEngine::new(route.clone(), &settings(), None);
            engine.set_trails(vec![trail; route.n]);
            let mut clock = 0;
            run(&mut engine, 60, 200.0, &mut clock);
            engine.speed * 3.6
        };
        assert!(ride(None) > 60.0);
        assert!(close(ride(Some(Trail { grade: Some(2), estimated: false })), 22.0, 0.01));
        assert!(close(ride(Some(Trail { grade: Some(4), estimated: false })), 10.0, 0.01));
        assert!(ride(Some(Trail::default())) > 60.0);
    }

    #[test]
    fn the_surface_changes_where_the_road_does() {
        let route = flat();
        let mut engine = RideEngine::new(route.clone(), &settings(), None);
        let half = route.n / 2;
        engine.set_surfaces((0..route.n).map(|i| if i < half { Surface::Asphalt } else { Surface::Cobbles }).collect());
        assert_eq!(engine.surface(), Surface::Asphalt);
        engine.distance = (half + 2) as f64 * route.step;
        assert_eq!(engine.surface(), Surface::Cobbles);
        // Past the end of the list: the last surface; no list at all: tarmac.
        engine.distance = route.total + 100.0;
        assert_eq!(engine.surface(), Surface::Cobbles);
        engine.set_surfaces(Vec::new());
        assert_eq!(engine.surface(), Surface::Asphalt);
    }

    #[test]
    fn remote_riders_move_on_between_updates() {
        let route = ring(1000.0);
        let mut engine = lap_engine(route, Some(0), None);
        engine.set_remote("r1", "Anna", 0xffffff, 100.0, 10.0);
        let d = |e: &RideEngine| e.rivals.iter().find(|r| r.id == "r1").unwrap().distance;
        let mut clock = 0;
        // The next update is a second away: move on at the last speed in between.
        for _ in 0..10 {
            clock += 100;
            engine.tick(0.1, RideInput { power: 150.0, cadence: Some(90.0), hr: None }, clock);
        }
        assert!((d(&engine) - 110.0).abs() < 0.5, "after 1 s: {}", d(&engine));
        // Two seconds after the last update they stop, so a silent rider doesn't ride off.
        for _ in 0..20 {
            clock += 100;
            engine.tick(0.1, RideInput { power: 150.0, cadence: Some(90.0), hr: None }, clock);
        }
        assert!((d(&engine) - 120.0).abs() < 0.5, "after 3 s: {}", d(&engine));
    }

    #[test]
    fn remote_riders_ride_on_while_this_rider_stands_still() {
        let mut engine = lap_engine(ring(1000.0), Some(0), None);
        engine.set_remote("r1", "Anna", 0xffffff, 100.0, 10.0);
        let d = |e: &RideEngine| e.rivals.iter().find(|r| r.id == "r1").unwrap().distance;
        // Not pedalling: the moving time stands still, the other rider doesn't.
        for i in 0..10 {
            engine.tick(0.1, RideInput { power: 0.0, cadence: None, hr: None }, i * 100);
        }
        assert_eq!(engine.elapsed, 0.0);
        assert!((d(&engine) - 110.0).abs() < 0.5, "standing: {}", d(&engine));
        engine.set_remote("r1", "Anna", 0xffffff, 110.0, 10.0);
        engine.user_paused = true;
        for i in 0..10 {
            engine.tick(0.1, RideInput { power: 150.0, cadence: None, hr: None }, 1000 + i * 100);
        }
        assert!((d(&engine) - 120.0).abs() < 0.5, "paused: {}", d(&engine));
    }

    #[test]
    fn remote_riders_go_round_a_loop_on_a_once_round_ride() {
        let route = ring(1000.0);
        assert!(route.closed);
        let total = route.total;
        let mut engine = lap_engine(route, None, None);
        engine.set_remote("r1", "Anna", 0xffffff, total - 5.0, 10.0);
        for i in 0..10 {
            engine.tick(0.1, RideInput { power: 0.0, cadence: None, hr: None }, i * 100);
        }
        let d = engine.rivals.iter().find(|r| r.id == "r1").unwrap().distance;
        assert!((d - 5.0).abs() < 0.5, "{d}");
    }

    mod laps {
        use super::*;
        use velopopuli_core::workout::{Step, StepKind, Workout};

        type Records = Vec<fitparser::FitDataRecord>;

        fn decode(engine: &RideEngine) -> Records {
            fitparser::from_bytes(&encode_fit(&engine.samples, &engine.session(0, 0))).expect("valid FIT file")
        }

        fn of(records: &Records, kind: fitparser::profile::MesgNum) -> Vec<&fitparser::FitDataRecord> {
            records.iter().filter(|r| r.kind() == kind).collect()
        }

        fn field(r: &fitparser::FitDataRecord, name: &str) -> Option<String> {
            r.fields().iter().find(|f| f.name() == name).map(|f| f.value().to_string())
        }

        fn num(r: &fitparser::FitDataRecord, name: &str) -> f64 {
            field(r, name).unwrap_or_else(|| panic!("missing {name}")).parse().unwrap()
        }

        #[test]
        fn the_lap_button_splits_the_ride_into_laps_in_the_fit_file() {
            let mut clock = 1_700_000_000_000;
            let mut engine = RideEngine::new(flat(), &settings(), None);
            run(&mut engine, 60, 200.0, &mut clock);
            assert!(engine.lap());
            assert!(!engine.lap(), "a second press straight away makes no empty lap");
            run(&mut engine, 30, 300.0, &mut clock);
            assert!(engine.lap());
            let last = engine.last_lap.clone().unwrap();
            assert_eq!((last.number, last.manual), (2, true));
            assert!(close(last.avg_power, 300.0, 1e-6) && close(last.time_s, 30.0, 0.2));
            assert_eq!(last.avg_hr, Some(150.0));
            run(&mut engine, 20, 250.0, &mut clock);
            assert_eq!(engine.laps_finished(), 2);

            let records = decode(&engine);
            let laps = of(&records, fitparser::profile::MesgNum::Lap);
            assert_eq!(laps.len(), 3);
            let triggers: Vec<_> = laps.iter().map(|l| field(l, "lap_trigger").unwrap()).collect();
            assert_eq!(triggers, ["manual", "manual", "session_end"]);
            let powers: Vec<f64> = laps.iter().map(|l| num(l, "avg_power")).collect();
            assert_eq!(powers, [200.0, 300.0, 250.0]);
            // The laps add up to the ride.
            let timer: f64 = laps.iter().map(|l| num(l, "total_timer_time")).sum();
            assert!(close(timer, engine.elapsed, 0.01));
            let distance: f64 = laps.iter().map(|l| num(l, "total_distance")).sum();
            assert!(close(distance, engine.ridden, 0.1));
            assert!(laps.windows(2).all(|w| field(w[0], "timestamp") == field(w[1], "start_time")), "each lap starts where the last ended");
            assert_eq!(num(of(&records, fitparser::profile::MesgNum::Session)[0], "num_laps"), 3.0);
            assert!(of(&records, fitparser::profile::MesgNum::Workout).is_empty());
        }

        #[test]
        fn each_workout_step_is_its_own_lap_and_names_its_step() {
            let step = |kind, duration_s, from, to| Step { kind, duration_s, from, to, cadence: None };
            let workout = Workout {
                id: "w".into(),
                name: "Tempo blocks".into(),
                description: String::new(),
                steps: vec![step(StepKind::Power, 30.0, 0.5, 0.5), step(StepKind::Power, 20.0, 0.5, 0.8), step(StepKind::Free, 10.0, 0.0, 0.0), step(StepKind::Power, 20.0, 0.9, 0.9)],
                cues: Vec::new(),
            };
            let mut clock = 1_700_000_000_000;
            let mut engine = RideEngine::with_options(flat(), &settings(), None, RideOptions { workout: Some(workout), ..Default::default() });
            run(&mut engine, 30, 150.0, &mut clock);
            run(&mut engine, 20, 200.0, &mut clock);
            run(&mut engine, 5, 180.0, &mut clock);
            // Skip the rest of the free step, then skip the next one at once: no empty lap for it.
            let left = engine.workout_pos().unwrap().step_left_s;
            engine.workout_time += left + 0.01;
            engine.tick(0.1, RideInput { power: 0.0, cadence: None, hr: None }, clock);
            let left = engine.workout_pos().unwrap().step_left_s;
            engine.workout_time += left + 0.01;
            // Riding on after the workout makes one more lap, with no step.
            run(&mut engine, 15, 120.0, &mut clock);

            let records = decode(&engine);
            let laps = of(&records, fitparser::profile::MesgNum::Lap);
            let steps: Vec<Option<String>> = laps.iter().map(|l| field(l, "wkt_step_index")).collect();
            assert_eq!(steps, [Some("0".into()), Some("1".into()), Some("2".into()), None]);
            let triggers: Vec<_> = laps.iter().map(|l| field(l, "lap_trigger").unwrap()).collect();
            assert_eq!(triggers, ["time", "time", "time", "session_end"]);
            assert_eq!(num(laps[0], "avg_power"), 150.0);
            assert_eq!(num(laps[1], "avg_power"), 200.0);

            let workout = of(&records, fitparser::profile::MesgNum::Workout);
            assert_eq!(field(workout[0], "wkt_name").as_deref(), Some("Tempo blocks"));
            assert_eq!(num(workout[0], "num_valid_steps"), 4.0);
            let steps = of(&records, fitparser::profile::MesgNum::WorkoutStep);
            let names: Vec<_> = steps.iter().map(|s| field(s, "wkt_step_name").unwrap()).collect();
            assert_eq!(names, ["50% FTP", "Ramp 50-80% FTP", "Free ride", "90% FTP"]);
            assert_eq!(field(steps[1], "duration_type").as_deref(), Some("time"));
            assert!(close(num(steps[1], "duration_time"), 20.0, 1e-6));
        }

        #[test]
        fn each_time_round_a_loop_is_a_lap() {
            let mut clock = 1_700_000_000_000;
            let mut engine = lap_engine(ring(800.0), Some(2), None);
            run(&mut engine, 600, 250.0, &mut clock);
            assert!(engine.finished);
            let records = decode(&engine);
            let laps = of(&records, fitparser::profile::MesgNum::Lap);
            let triggers: Vec<_> = laps.iter().map(|l| field(l, "lap_trigger").unwrap()).collect();
            assert_eq!(triggers, ["position_lap", "session_end"]);
            for l in &laps {
                assert!(close(num(l, "total_distance"), engine.route.total, 15.0), "each lap is once round");
            }
            assert_eq!(engine.last_lap.as_ref().map(|l| l.manual), Some(false));
        }
    }

    mod checkpoints {
        use super::*;
        use velopopuli_core::ride::RideProgress;

        #[test]
        fn a_ride_carries_on_from_a_checkpoint_as_if_it_had_paused() {
            let mut clock = 1_700_000_000_000;
            let mut whole = RideEngine::new(flat(), &settings(), None);
            run(&mut whole, 60, 200.0, &mut clock);
            assert!(whole.lap());
            run(&mut whole, 30, 300.0, &mut clock);

            // The checkpoint goes through JSON on disk, then onto a new engine for the same route.
            let saved = serde_json::to_string(&whole.progress()).unwrap();
            let mut resumed = RideEngine::new(flat(), &settings(), None);
            resumed.resume(serde_json::from_str::<RideProgress>(&saved).unwrap());
            assert_eq!(resumed.samples.len(), whole.samples.len());
            assert_eq!((resumed.elapsed, resumed.ridden, resumed.distance), (whole.elapsed, whole.ridden, whole.distance));
            assert_eq!(resumed.laps_finished(), 1);
            assert!(close(resumed.np(), whole.np(), 1e-9) && close(resumed.kj(), whole.kj(), 1e-9));
            assert_eq!(resumed.speed, 0.0, "it starts from a standstill");

            // Ten minutes later, the same riding on both.
            let mut later = clock + 600_000;
            run(&mut whole, 20, 250.0, &mut clock);
            run(&mut resumed, 20, 250.0, &mut later);
            assert!(close(resumed.avg_power(), whole.avg_power(), 2.0), "{} vs {}", resumed.avg_power(), whole.avg_power());
            assert!(close(resumed.elapsed, whole.elapsed, 1.0));

            let session = resumed.session(0, 0);
            assert_eq!(session.laps.len(), 2, "the lap before the crash, then the one after");
            let times: Vec<u64> = resumed.samples.iter().map(|s| s.time).collect();
            assert!(times.windows(2).all(|w| w[1] > w[0]));
            assert!(times.windows(2).any(|w| w[1] - w[0] > 500_000), "the time away is a gap in the file");
            assert!(session.timer_s < (session.end_time - session.start_time) as f64 / 1000.0 - 500.0, "and isn't counted as riding");
            fitparser::from_bytes(&encode_fit(&resumed.samples, &session)).expect("valid FIT file");
        }

        #[test]
        fn a_checkpoint_from_a_changed_route_is_trimmed_to_fit() {
            let mut clock = 1_700_000_000_000;
            let mut engine = RideEngine::new(flat(), &settings(), None);
            run(&mut engine, 30, 200.0, &mut clock);
            let mut progress = engine.progress();
            progress.distance = 1e9;
            progress.climb_times.insert(99, 10.0);
            let short = Arc::new(build_route("short", &straight(500.0, |_| Some(100.0))).unwrap());
            let mut resumed = RideEngine::new(short.clone(), &settings(), None);
            resumed.resume(progress);
            assert_eq!(resumed.distance, short.total);
            assert!(resumed.climb_times.is_empty());
        }
    }
}

mod gamify {
    use super::*;

    #[test]
    fn awards_xp_levels_and_badges_once() {
        let ride =
            RideFacts { distance_m: 40_000.0, ascent_m: 600.0, duration_s: 5400.0, completed: true, beat_pb: false, np: 150.0, ftp: 200.0, climb_categories: vec!["3".into()], ..Default::default() };
        let mut profile = Profile::default();
        let (xp, mut badges) = apply_ride(&mut profile, &ride);
        assert_eq!(xp, 400 + 120 + 50);
        badges.sort();
        assert_eq!(badges, ["climber", "finisher", "first-ride", "hour"]);
        let (_, again) = apply_ride(&mut profile, &ride);
        assert!(again.is_empty());
        assert_eq!(profile.rides, 2);
        assert_eq!(level_for(0).0, 1);
        assert_eq!(level_for(200).0, 2);
        assert_eq!(level_for(799), (2, 599, 600));
    }
}

mod world {
    use super::*;

    #[test]
    fn terrain_is_pinned_to_the_road_and_meshes_have_the_expected_shape() {
        let route = Arc::new(demo_route());
        let world = World::new(route.clone(), None, 0.0);
        // Just below road level on the centreline, all along the route.
        for i in (0..route.n).step_by(97) {
            let (h, d) = world.field.height(route.x[i], route.z[i]);
            assert!(d < 6.0);
            let below = route.ele[i] as f64 - h;
            assert!(below > 0.1 && below < 0.9, "sample {i}: road {} ground {h}", route.ele[i]);
        }
        let row = CELLS + 1;
        let cx = (route.x[0] / CHUNK).floor() as i32;
        let cz = (route.z[0] / CHUNK).floor() as i32;
        let chunk = world.chunk(cx, cz);
        assert_eq!(chunk.positions.len(), row * row * 3);
        assert_eq!(chunk.normals.len(), row * row * 3);
        assert_eq!(chunk.colors.len(), row * row * 3);
        assert_eq!(chunk.trees.len() % TREE_FLOATS, 0);
        assert!(chunk.positions.iter().chain(&chunk.normals).chain(&chunk.colors).all(|v| v.is_finite()));
        // Neighbouring chunks share their edge exactly, so there are no cracks.
        let next = world.chunk(cx + 1, cz);
        for j in 0..row {
            let a = (j * row + CELLS) * 3;
            let b = (j * row) * 3;
            assert_eq!(chunk.positions[a + 1], next.positions[b + 1]);
            assert_eq!(chunk.normals[a + 1], next.normals[b + 1]);
        }
        let far = world.far(route.x[0], route.z[0]);
        assert_eq!(far.positions.len(), (FAR_CELLS + 1).pow(2) * 3);
        let road = world.road();
        // The demo loop is closed: one more section, the first again, joins the road up at the line.
        assert!(route.closed);
        assert_eq!(road.positions.len(), (route.n + 1) * 18);
        assert_eq!(road.uvs.len(), (route.n + 1) * 12);
        assert_eq!(road.looks.len(), route.n + 1);
        assert_eq!(road.positions[route.n * 18..], road.positions[..18]);
        // The texture carries on along the closing stretch rather than jumping back.
        assert!(road.uvs[route.n * 12 + 1] > road.uvs[(route.n - 1) * 12 + 1]);
    }

    #[test]
    fn elevation_is_filled_in_from_terrain_tiles() {
        // A route with no elevation over a synthetic tile set that slopes up to the north.
        let mut route = build_route("planner", &straight(3000.0, |_| None)).unwrap();
        let (zoom, keys) = Dem::plan(&route).unwrap();
        assert!(!keys.is_empty() && keys.len() <= 64);
        let mut dem = Dem::new(zoom);
        for key in &keys {
            let mut px = vec![0u8; TILE * TILE * 3];
            for y in 0..TILE {
                // Height rises with latitude: 1 m per pixel row going north (decreasing y).
                let h = 2000.0 - (key.1 as f64 * TILE as f64 + y as f64 - keys[0].1 as f64 * TILE as f64);
                let v = (h + 32768.0) as u32;
                for x in 0..TILE {
                    let o = (y * TILE + x) * 3;
                    px[o] = (v / 256) as u8;
                    px[o + 1] = (v % 256) as u8;
                }
            }
            assert!(dem.insert_rgb(*key, &px, 3));
        }
        let offset = align_dem(&mut route, &dem);
        assert_eq!(offset, 0.0);
        assert!(route.has_elevation);
        assert!(route.ele[route.n - 1] > route.ele[0] + 20.0, "{} → {}", route.ele[0], route.ele[route.n - 1]);
        assert!(route.grade.iter().all(|g| *g > -0.01));
        assert!(route.ascent > 20.0);
    }
}

#[test]
fn hairpin_ground_never_buries_the_lower_arm() {
    // Up a 10% ramp heading north, a tight U-turn, and back south 8 m to the east:
    // two arms of road side by side, climbing in opposite directions.
    let m_lon = M_PER_DEG * 45f64.to_radians().cos();
    let mut pts: Vec<RawPoint> = (0..=40).map(|i| RawPoint { lat: 45.0 + i as f64 * 5.0 / M_PER_DEG, lon: 7.0, ele: Some(i as f64 * 0.5) }).collect();
    pts.extend((1..=40).map(|i| RawPoint { lat: 45.0 + (200.0 - i as f64 * 5.0) / M_PER_DEG, lon: 7.0 + 8.0 / m_lon, ele: Some(20.0 + i as f64 * 0.5) }));
    let route = Arc::new(build_route("hairpin", &pts).unwrap());
    let world = World::new(route.clone(), None, 0.0);
    // Everywhere on the tarmac of either arm, the ground must be below the road surface.
    // (The U-turn itself is excluded: with a 4 m radius its inside edge is one patch
    // of tarmac shared by both directions.)
    let apex = route.n / 2;
    for i in (0..route.n).step_by(3).filter(|i| i.abs_diff(apex) > 4) {
        for side in [-3.0, 0.0, 3.0] {
            let (h, _) = world.field.height(route.x[i] + side, route.z[i]);
            assert!(h < route.ele[i] as f64, "sample {i} side {side}: ground {h} above road {}", route.ele[i]);
        }
    }
}

#[test]
fn hairpins_get_a_fence_round_the_outside() {
    use velopopuli_core::world::{barrier_model, BARRIER_FENCE};
    // North for 300 m, a U-turn of 12 m radius, and back south: a hairpin.
    let m_lon = M_PER_DEG * 45f64.to_radians().cos();
    let at = |x: f64, z: f64| RawPoint { lat: 45.0 + z / M_PER_DEG, lon: 7.0 + x / m_lon, ele: Some(100.0) };
    let mut pts: Vec<RawPoint> = (0..=30).map(|i| at(0.0, i as f64 * 10.0)).collect();
    pts.extend((1..12).map(|k| {
        let a = std::f64::consts::PI * k as f64 / 12.0;
        at(12.0 - 12.0 * a.cos(), 300.0 + 12.0 * a.sin())
    }));
    pts.extend((0..=30).map(|i| at(24.0, 300.0 - i as f64 * 10.0)));
    let route = Arc::new(build_route("hairpin", &pts).unwrap());
    let world = World::new(route.clone(), None, 0.0);
    let b = world.barriers();
    assert!(b.windows(2).all(|w| w[0][4] <= w[1][4]));
    let fence: Vec<_> = b.iter().filter(|s| s[5] as usize == BARRIER_FENCE).collect();
    // Only round the bend (about 300 to 340 m along), none on the straights.
    assert!(fence.len() >= 20, "{}", fence.len());
    assert!(fence.iter().all(|s| s[4] > 280.0 && s[4] < 360.0), "{:?}", fence.iter().map(|s| s[4]).collect::<Vec<_>>());
    // No rigid sections at the apex of the bend.
    assert!(!b.iter().any(|s| s[5] as usize != BARRIER_FENCE && s[4] > 305.0 && s[4] < 335.0));
    // Straights still have their barriers on both sides.
    assert!(b.iter().filter(|s| s[4] > 100.0 && s[4] < 200.0).count() >= 70);
    // Every panel is clear of the road, and on the outside: farther from the middle of the
    // bend than the nearest bit of road is.
    let arc: Vec<usize> = (0..route.n).filter(|&i| (i as f64 * route.step - 320.0).abs() < 20.0).collect();
    let (cx, cz) = (arc.iter().map(|&i| route.x[i]).sum::<f64>() / arc.len() as f64, arc.iter().map(|&i| route.z[i]).sum::<f64>() / arc.len() as f64);
    for s in fence.iter() {
        let (x, z) = (s[0] as f64, s[2] as f64);
        let near = (0..route.n).min_by(|&a, &b| (route.x[a] - x).hypot(route.z[a] - z).total_cmp(&(route.x[b] - x).hypot(route.z[b] - z))).unwrap();
        let clear = (route.x[near] - x).hypot(route.z[near] - z);
        assert!(clear > world.half_width(near) + 0.15, "panel at {} only {clear} m from the road", s[4]);
        if (305.0..335.0).contains(&s[4]) {
            assert!((x - cx).hypot(z - cz) > (route.x[near] - cx).hypot(route.z[near] - cz), "panel at {} is inside the bend", s[4]);
        }
    }
    let ends = |s: &[f32; 7]| {
        let (half, yaw) = (1.0f64, s[3] as f64);
        [-half, half].map(|z| (s[0] as f64 + z * yaw.sin(), s[2] as f64 + z * yaw.cos()))
    };
    // Neighbouring panels meet end to end, with no gap and no pile-up.
    for w in fence.windows(2) {
        let (a, b) = (ends(w[0]), ends(w[1]));
        let gap = [a[0], a[1]].iter().flat_map(|p| [b[0], b[1]].map(|q| (p.0 - q.0).hypot(p.1 - q.1))).fold(f64::MAX, f64::min);
        assert!(gap < 0.15, "{gap} between panels at {} and {}", w[0][4], w[1][4]);
    }
    // The fence's model: posts and netting, standing on the ground, 2 m long.
    let m = barrier_model(BARRIER_FENCE);
    assert!(m.vertices() > 300);
    assert!(m.positions.chunks(3).all(|p| p[1] >= 0.0 && p[1] <= 1.41 && p[2].abs() <= 1.0 + 1e-6));
}

mod buildings {
    use super::*;
    use velopopuli_core::world::{overpass_query, parse_overpass, Footprint};

    #[test]
    fn parses_overpass_ways_relations_and_heights() {
        let json = r#"{"version":0.6,"elements":[
          {"type":"way","id":1,"tags":{"building":"house"},"geometry":[{"lat":45.0,"lon":7.0},{"lat":45.0001,"lon":7.0},{"lat":45.0001,"lon":7.0001},{"lat":45.0,"lon":7.0}]},
          {"type":"way","id":2,"tags":{"building":"yes","height":"12.5 m"},"geometry":[{"lat":45.0,"lon":7.0},{"lat":45.0001,"lon":7.0},{"lat":45.0001,"lon":7.0001},{"lat":45.0,"lon":7.0}]},
          {"type":"way","id":3,"tags":{"building":"yes","building:levels":"4"},"geometry":[{"lat":45.0,"lon":7.0},{"lat":45.0001,"lon":7.0},{"lat":45.0001,"lon":7.0001},{"lat":45.0,"lon":7.0}]},
          {"type":"way","id":4,"tags":{"building":"roof"},"geometry":[{"lat":45.0,"lon":7.0},{"lat":45.0001,"lon":7.0},{"lat":45.0001,"lon":7.0001},{"lat":45.0,"lon":7.0}]},
          {"type":"way","id":5,"tags":{"building":"yes"},"geometry":[{"lat":45.0,"lon":7.0},{"lat":45.0001,"lon":7.0},{"lat":45.0001,"lon":7.0001}]},
          {"type":"way","id":6,"tags":{"building":"yes"},"geometry":[{"lat":45.0,"lon":7.0},null,{"lat":45.0001,"lon":7.0001},{"lat":45.0,"lon":7.0}]},
          {"type":"relation","id":7,"tags":{"building":"church","type":"multipolygon"},"members":[
            {"type":"way","ref":70,"role":"outer","geometry":[{"lat":45.0,"lon":7.0},{"lat":45.0002,"lon":7.0},{"lat":45.0002,"lon":7.0002},{"lat":45.0,"lon":7.0}]},
            {"type":"way","ref":71,"role":"inner","geometry":[{"lat":45.0,"lon":7.0},{"lat":45.0001,"lon":7.0},{"lat":45.0001,"lon":7.0001},{"lat":45.0,"lon":7.0}]}]}
        ]}"#;
        let found = parse_overpass(json).unwrap();
        // The canopy, the open outline and the outline with a missing node are skipped.
        assert_eq!(found.iter().map(|f| f.height).collect::<Vec<_>>(), [6.5, 12.5, 13.0, 14.0]);
        assert_eq!(found[0].ring.len(), 4);
        assert!(parse_overpass("<html>rate limited</html>").is_err());
    }

    #[test]
    fn builds_a_query_along_the_route() {
        let route = build_route("flat", &straight(1000.0, |_| Some(100.0))).unwrap();
        let q = overpass_query(&route, 0, route.n, 350.0, 100.0);
        assert!(q.starts_with("[out:json][timeout:25];(way[\"building\"](around:350,45.00000,7.00000,"));
        assert!(q.ends_with("out geom;"));
        // ~11 points at 100 m spacing plus the end point, used once for ways and once for relations.
        assert_eq!(q.matches("7.00000").count(), 24);
    }

    /// A rectangle (or any outline) given in local metres, as an OSM-style footprint.
    fn footprint(route: &Route, id: u64, height: f32, outline: &[(f64, f64)]) -> Footprint {
        let mut ring: Vec<[f64; 2]> = outline.iter().map(|(x, z)| route.to_lat_lon(*x, *z)).map(|(lat, lon)| [lat, lon]).collect();
        ring.push(ring[0]);
        Footprint { id, height, ring }
    }

    #[test]
    fn extrudes_buildings_onto_the_terrain_and_keeps_the_road_clear() {
        let route = Arc::new(build_route("flat", &straight(1000.0, |_| Some(100.0))).unwrap());
        // The road runs along x = 0. One house 30 m to the side, an L-shaped barn 60 m away, and one mapped across the road.
        let (z0, _) = (route.z[100], ());
        let house = [(30.0, z0), (40.0, z0), (40.0, z0 + 8.0), (30.0, z0 + 8.0)];
        let barn = [(60.0, z0), (80.0, z0), (80.0, z0 + 10.0), (70.0, z0 + 10.0), (70.0, z0 + 20.0), (60.0, z0 + 20.0)];
        let on_road = [(-4.0, z0 + 40.0), (6.0, z0 + 40.0), (6.0, z0 + 50.0), (-4.0, z0 + 50.0)];
        let prints = [footprint(&route, 1, 6.0, &house), footprint(&route, 2, 8.0, &barn), footprint(&route, 3, 6.0, &on_road)];
        let world = World::new(route.clone(), None, 0.0).with_buildings(&prints);
        assert_eq!(world.buildings.count(), 2);
        assert!(world.buildings.covers(35.0, z0 + 4.0));
        assert!(!world.buildings.covers(75.0, z0 + 15.0), "the notch of the L is outside");
        assert!(!world.buildings.covers(0.0, z0 + 45.0));

        let (cx, cz) = ((35.0 / CHUNK).floor() as i32, ((z0 + 4.0) / CHUNK).floor() as i32);
        let all = world.chunk(cx, cz).buildings;
        // Just the two buildings (field boundaries keep their distance from houses).
        let near: Vec<usize> = (0..all.positions.len() / 9)
            .filter(|&t| (0..3).all(|k| (20.0..90.0).contains(&(all.positions[t * 9 + k * 3] as f64)) && (z0 - 10.0..z0 + 30.0).contains(&(all.positions[t * 9 + k * 3 + 2] as f64))))
            .collect();
        let pick = |v: &[f32], w: usize| near.iter().flat_map(|&t| v[t * 3 * w..(t + 1) * 3 * w].to_vec()).collect::<Vec<f32>>();
        let mesh = velopopuli_core::world::TriMesh { positions: pick(&all.positions, 3), normals: pick(&all.normals, 3), colors: pick(&all.colors, 3), uvs: pick(&all.uvs, 2) };
        // House: 4 walls × 2 triangles, a pitched roof of 4 and 2 gable ends. Barn: 6 walls × 2,
        // plus its L-shaped flat roof in 3 or 4 triangles depending on how it is cut up.
        assert!([29 * 9, 30 * 9].contains(&mesh.positions.len()), "{} floats", mesh.positions.len());
        assert_eq!(mesh.normals.len(), mesh.positions.len());
        assert_eq!(mesh.colors.len(), mesh.positions.len());
        assert_eq!(mesh.uvs.len(), mesh.positions.len() / 3 * 2);
        assert!(mesh.positions.iter().chain(&mesh.colors).chain(&mesh.uvs).all(|v| v.is_finite()));
        // The house's 10 m walls carry three window bays; no wall has a fraction of one.
        assert!(mesh.uvs.chunks(2).any(|uv| uv[0] == 3.0) && mesh.uvs.chunks(2).all(|uv| uv[0] == 0.04 || uv[0].fract() == 0.0));

        let tri = |t: usize| -> [[f64; 3]; 3] { [0, 1, 2].map(|k| [0, 1, 2].map(|c| mesh.positions[t + k * 3 + c] as f64)) };
        let mut flat_roof_area = 0.0f64;
        let mut ridge = f64::MIN;
        let mut walls_facing_out = 0;
        for t in (0..mesh.positions.len()).step_by(9) {
            let p = tri(t);
            let (u, v) = ([p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]], [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]]);
            let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            let stored = [mesh.normals[t] as f64, mesh.normals[t + 1] as f64, mesh.normals[t + 2] as f64];
            // The stored normal agrees with the winding, so the renderer lights the outside.
            assert!(n[0] * stored[0] + n[1] * stored[1] + n[2] * stored[2] > 0.0, "triangle {} {p:?}: winding normal {n:?}, stored {stored:?}", t / 9);
            // No face of a building looks downward.
            assert!(stored[1] >= -1e-6);
            if stored[1] > 0.999 {
                flat_roof_area += (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt() / 2.0;
            } else if stored[1].abs() < 1e-6 {
                // A wall: its normal must point away from the middle of its own building.
                let mid = [(p[0][0] + p[1][0] + p[2][0]) / 3.0, (p[0][2] + p[1][2] + p[2][2]) / 3.0];
                let centre = if mid[0] < 50.0 { (35.0, z0 + 4.0) } else { (66.0, z0 + 7.0) };
                if (mid[0] - centre.0) * stored[0] + (mid[1] - centre.1) * stored[2] > 0.0 {
                    walls_facing_out += 1;
                }
            }
            ridge = ridge.max(p.iter().map(|q| q[1]).fold(f64::MIN, f64::max));
        }
        // Only the barn has a flat roof (300 m²); the house's is pitched.
        assert!(close(flat_roof_area, 300.0, 0.5), "flat roof area {flat_roof_area}");
        // All 20 wall triangles of the two buildings, plus the house's two gable ends.
        assert!(walls_facing_out >= 21, "{walls_facing_out} wall faces point outward");

        // Eaves sit the building's height above the average ground at its corners
        // (or just clear of the highest corner on a steep slope).
        let eaves_for = |outline: &[(f64, f64)], height: f64| {
            let g: Vec<f64> = outline.iter().map(|p| world.field.height(p.0, p.1).0).collect();
            (g.iter().sum::<f64>() / g.len() as f64 + height).max(g.iter().cloned().fold(f64::MIN, f64::max) + 2.5)
        };
        // The house is 10 × 8 m, so its ridge rises 0.32 × 8 m above the eaves.
        let expected = (eaves_for(&house, 6.0) + 2.56).max(eaves_for(&barn, 8.0));
        assert!(close(ridge, expected, 0.01), "highest point {ridge} expected {expected}");
        // No tree grows through a building.
        let trees = world.chunk(cx, cz).trees;
        assert!(trees.chunks(TREE_FLOATS).all(|t| !world.buildings.covers(t[0] as f64, t[2] as f64)));
    }
}

mod vector_tiles {
    use super::*;
    use velopopuli_core::world::{corridor_tiles, parse_building_tile, parse_tile, AreaKind, RoadKind, WaterwayKind, MAP_ZOOM};

    // A tiny protobuf writer, enough to assemble a vector tile by hand.
    fn varint(mut v: u64, out: &mut Vec<u8>) {
        while v >= 0x80 {
            out.push((v as u8 & 0x7f) | 0x80);
            v >>= 7;
        }
        out.push(v as u8);
    }
    fn field_varint(field: u64, v: u64, out: &mut Vec<u8>) {
        varint(field << 3, out);
        varint(v, out);
    }
    fn field_bytes(field: u64, bytes: &[u8], out: &mut Vec<u8>) {
        varint(field << 3 | 2, out);
        varint(bytes.len() as u64, out);
        out.extend_from_slice(bytes);
    }
    fn zig(v: i64) -> u64 {
        ((v << 1) ^ (v >> 63)) as u64
    }
    /// A polygon feature from rings given as absolute tile coordinates.
    fn polygon(rings: &[&[(i64, i64)]]) -> Vec<u8> {
        let mut geometry = Vec::new();
        let (mut x, mut y) = (0, 0);
        for ring in rings {
            varint(1 << 3 | 1, &mut geometry); // MoveTo ×1
            varint(zig(ring[0].0 - x), &mut geometry);
            varint(zig(ring[0].1 - y), &mut geometry);
            (x, y) = ring[0];
            varint(((ring.len() - 1) as u64) << 3 | 2, &mut geometry); // LineTo ×(n−1)
            for p in &ring[1..] {
                varint(zig(p.0 - x), &mut geometry);
                varint(zig(p.1 - y), &mut geometry);
                (x, y) = *p;
            }
            varint(1 << 3 | 7, &mut geometry); // ClosePath
        }
        feature(3, &geometry, &[])
    }
    /// A line feature through the given absolute tile coordinates.
    fn line(points: &[(i64, i64)], tags: &[u64]) -> Vec<u8> {
        let mut geometry = Vec::new();
        varint(1 << 3 | 1, &mut geometry);
        varint(zig(points[0].0), &mut geometry);
        varint(zig(points[0].1), &mut geometry);
        varint(((points.len() - 1) as u64) << 3 | 2, &mut geometry);
        for w in points.windows(2) {
            varint(zig(w[1].0 - w[0].0), &mut geometry);
            varint(zig(w[1].1 - w[0].1), &mut geometry);
        }
        feature(2, &geometry, tags)
    }
    /// `tags` are alternating indices into the layer's keys and values.
    fn feature(kind: u64, geometry: &[u8], tags: &[u64]) -> Vec<u8> {
        let mut feature = Vec::new();
        field_varint(1, 99, &mut feature);
        let mut packed = Vec::new();
        tags.iter().for_each(|t| varint(*t, &mut packed));
        field_bytes(2, &packed, &mut feature);
        field_varint(3, kind, &mut feature);
        field_bytes(4, geometry, &mut feature);
        feature
    }
    fn tagged(mut feature: Vec<u8>, tags: &[u64]) -> Vec<u8> {
        let mut packed = Vec::new();
        tags.iter().for_each(|t| varint(*t, &mut packed));
        field_bytes(2, &packed, &mut feature);
        feature
    }
    fn layer(name: &str, features: &[Vec<u8>]) -> Vec<u8> {
        layer_with(name, &[], &[], features)
    }
    /// A layer with attribute tables. Values are text, or `true`/`false` for flags.
    fn layer_with(name: &str, keys: &[&str], values: &[&str], features: &[Vec<u8>]) -> Vec<u8> {
        let mut layer = Vec::new();
        field_varint(15, 2, &mut layer);
        field_bytes(1, name.as_bytes(), &mut layer);
        features.iter().for_each(|f| field_bytes(2, f, &mut layer));
        keys.iter().for_each(|k| field_bytes(3, k.as_bytes(), &mut layer));
        for v in values {
            let mut value = Vec::new();
            match *v {
                "true" | "false" => field_varint(7, (*v == "true") as u64, &mut value),
                text => field_bytes(1, text.as_bytes(), &mut value),
            }
            field_bytes(4, &value, &mut layer);
        }
        field_varint(5, 4096, &mut layer);
        let mut tile = Vec::new();
        field_bytes(3, &layer, &mut tile);
        tile
    }

    #[test]
    fn decodes_building_outlines_from_a_tile() {
        // Outer rings run clockwise on screen (y down), which is positive area in tile units.
        let house: &[(i64, i64)] = &[(1000, 1000), (1100, 1000), (1100, 1080), (1000, 1080)];
        let courtyard: &[(i64, i64)] = &[(1020, 1020), (1020, 1060), (1080, 1060), (1080, 1020)];
        let in_buffer: &[(i64, i64)] = &[(-60, 500), (-10, 500), (-10, 550), (-60, 550)];
        let mut tile = layer("streets", &[polygon(&[house])]);
        tile.extend(layer("buildings", &[polygon(&[house, courtyard]), polygon(&[in_buffer])]));

        let (z, x, y) = (MAP_ZOOM, 8466, 5890);
        let found = parse_building_tile(&tile, z, x, y).unwrap();
        // Only the "buildings" layer counts; the courtyard and the neighbour's building are dropped.
        assert_eq!(found.len(), 1);
        let ring = &found[0].ring;
        assert_eq!(ring.len(), 5);
        assert_eq!(ring[0], ring[4]);

        // Corner (1000, 1000) of tile (x, y): check against the Web Mercator formulas directly.
        let n = 2f64.powi(z as i32);
        let lon = (x as f64 + 1000.0 / 4096.0) / n * 360.0 - 180.0;
        let lat = (std::f64::consts::PI * (1.0 - 2.0 * (y as f64 + 1000.0 / 4096.0) / n)).sinh().atan().to_degrees();
        assert!(close(ring[0][0], lat, 1e-7) && close(ring[0][1], lon, 1e-7));
        assert!(lat > 44.0 && lat < 47.0 && lon > 5.0 && lon < 7.0, "tile is in the Alps: {lat}, {lon}");
        // 100 × 80 tile units is roughly 42 × 34 m here: a large house or small block.
        assert!(found[0].height > 6.0 && found[0].height < 12.0, "height {}", found[0].height);

        assert!(parse_building_tile(&[0xff, 0xff, 0xff], z, x, y).is_none(), "garbage is rejected, not misread");
        assert_eq!(parse_building_tile(&[], z, x, y), Some(vec![]));
    }

    #[test]
    fn decodes_forests_water_bridges_and_tunnels_from_a_tile() {
        let square: &[(i64, i64)] = &[(1000, 1000), (1400, 1000), (1400, 1400), (1000, 1400)];
        let clearing: &[(i64, i64)] = &[(1100, 1100), (1100, 1200), (1200, 1200), (1200, 1100)];
        // land: keys [kind], values [forest, meadow]
        let mut tile = layer_with("land", &["kind"], &["forest", "meadow"], &[tagged(polygon(&[square, clearing]), &[0, 0]), tagged(polygon(&[square]), &[0, 1])]);
        tile.extend(layer_with("water_polygons", &["kind"], &["water"], &[tagged(polygon(&[square]), &[0, 0])]));
        // water_lines: keys [kind, tunnel], values [stream, ditch, true, false]
        let brook: &[(i64, i64)] = &[(100, 100), (300, 100), (300, 300)];
        tile.extend(layer_with("water_lines", &["kind", "tunnel"], &["stream", "ditch", "true", "false"], &[line(brook, &[0, 0, 1, 3]), line(brook, &[0, 1, 1, 3]), line(brook, &[0, 0, 1, 2])]));
        // streets: keys [kind, bridge, tunnel, rail], values [primary, rail, true, false]
        let across: &[(i64, i64)] = &[(3900, 2000), (4300, 2000)];
        let (bridge, tunnel, plain, railway) = ([0, 0, 1, 2, 2, 3, 3, 3], [0, 0, 1, 3, 2, 2, 3, 3], [0, 0, 1, 3, 2, 3, 3, 3], [0, 1, 1, 2, 2, 3, 3, 2]);
        tile.extend(layer_with(
            "streets",
            &["kind", "bridge", "tunnel", "rail"],
            &["primary", "rail", "true", "false"],
            &[line(across, &bridge), line(brook, &tunnel), line(brook, &plain), line(brook, &railway)],
        ));

        let found = parse_tile(&tile, MAP_ZOOM, 8466, 5890).unwrap();
        assert!(found.footprints.is_empty());
        // Every sort of way is something to draw, slip roads and all; a runway is not.
        let kinds = ["motorway", "trunk_link", "secondary", "residential", "service", "pedestrian", "track", "cycleway", "path", "tram", "runway"];
        let ways: Vec<Vec<u8>> = (0..kinds.len() as u64).map(|k| line(brook, &[0, k])).collect();
        let all = parse_tile(&layer_with("streets", &["kind"], &kinds, &ways), MAP_ZOOM, 8466, 5890).unwrap();
        use RoadKind::*;
        assert_eq!(all.roads.iter().map(|r| r.kind).collect::<Vec<_>>(), [Major, Main, Main, Minor, Service, Pedestrian, Track, Footway, Path, Tram]);
        // The meadow is not scenery; the forest keeps its clearing as a second ring.
        assert_eq!(found.areas.len(), 2);
        assert_eq!((found.areas[0].kind, found.areas[0].rings.len()), (AreaKind::Forest, 2));
        assert_eq!((found.areas[1].kind, found.areas[1].rings.len()), (AreaKind::Water, 1));
        // The ditch and the culverted stream are dropped.
        assert_eq!(found.waterways.len(), 1);
        assert_eq!((found.waterways[0].kind, found.waterways[0].line.len()), (WaterwayKind::Stream, 3));
        // Bridges and tunnels are kept apart from road that lies on the ground, each with what it is.
        assert_eq!(found.crossings.len(), 3);
        let c = &found.crossings;
        assert!(!c[0].tunnel && c[0].kind == RoadKind::Main);
        assert!(c[1].tunnel && !c[1].kind.is_rail());
        assert!(!c[2].tunnel && c[2].kind == RoadKind::Rail);
        assert_eq!(found.roads.len(), 1);
        assert_eq!((found.roads[0].kind, found.roads[0].line.len()), (RoadKind::Main, 3));
        // The bridge runs off the tile's edge at x = 4096 and is cut there, for the next tile to continue.
        let n = 2f64.powi(MAP_ZOOM as i32);
        let edge = 8467.0 / n * 360.0 - 180.0;
        assert_eq!(c[0].line.len(), 2);
        assert!(close(c[0].line[1][1], edge, 1e-6), "{} vs {edge}", c[0].line[1][1]);
        assert!(c[0].line[0][1] < edge);
    }

    #[test]
    fn lists_the_tiles_along_a_route() {
        let route = build_route("flat", &straight(3000.0, |_| Some(100.0))).unwrap();
        let tiles = corridor_tiles(&route, 350.0);
        // 3 km of road plus margins spans only a handful of ~1.7 km tiles, each listed once.
        assert!((2..=9).contains(&tiles.len()), "{} tiles", tiles.len());
        let mut unique = tiles.clone();
        unique.dedup();
        assert_eq!(unique.len(), tiles.len());
        // Every point of the route falls in one of them.
        let n = 2f64.powi(MAP_ZOOM as i32);
        for i in (0..route.n).step_by(50) {
            let rad = route.lat[i].to_radians();
            let key = (((route.lon[i] + 180.0) / 360.0 * n) as u32, ((1.0 - (rad.tan() + 1.0 / rad.cos()).ln() / std::f64::consts::PI) / 2.0 * n) as u32);
            assert!(tiles.contains(&key));
        }
    }
}

mod scenery {
    use super::*;
    use velopopuli_core::world::{
        barrier_model, corridor_tiles, highway_marked, highway_width, hiking_grade, is_trail, mtb_grade, parse_boundaries, parse_ways, surface_runs, tagged_width, way_query, Area, AreaKind, Boundary,
        Crossing, GridMesh, MappedBoundary, MappedWay, Road, RoadKind, Scenery, Surface, Waterway, WaterwayKind, BRIDGE, OPEN, ROAD_SECTION, TUNNEL, UNMARKED, WAY_TAGS,
    };

    /// Terrain tiles at a constant height, covering the route.
    fn level_ground(route: &Route, height: f64) -> Dem {
        let (zoom, keys) = Dem::plan(route).unwrap();
        let mut dem = Dem::new(zoom);
        let v = (height + 32768.0) as u32;
        let px: Vec<u8> = (0..TILE * TILE).flat_map(|_| [(v / 256) as u8, (v % 256) as u8, 0]).collect();
        for key in &keys {
            assert!(dem.insert_rgb(*key, &px, 3));
        }
        dem
    }

    /// Local z of the point `along` metres up the road, which heads north (−z) and has its origin half-way.
    fn z(along: f64) -> f64 {
        1500.0 - along
    }

    /// Geographic points for `(x metres east of the road, metres along it)`.
    fn geo(route: &Route, points: &[(f64, f64)]) -> Vec<[f64; 2]> {
        points
            .iter()
            .map(|&(x, along)| {
                let (lat, lon) = route.to_lat_lon(x, z(along));
                [lat, lon]
            })
            .collect()
    }

    fn road(route: &Route, tunnel: bool, rail: bool, points: &[(f64, f64)]) -> Crossing {
        Crossing { tunnel, kind: if rail { RoadKind::Rail } else { RoadKind::Minor }, line: geo(route, points) }
    }

    /// A roundabout as the map has it: a ring of main road, twenty metres in radius and 300 m east of
    /// the route at 1500 m, in four separate ways, with a lane leading off from each place they meet.
    fn roundabout(route: &Route) -> Vec<Road> {
        let on_ring = |turn: f64, r: f64| (300.0 + r * turn.to_radians().cos(), 1500.0 + r * turn.to_radians().sin());
        (0..4)
            .flat_map(|q| {
                let from = q as f64 * 90.0;
                let arc: Vec<(f64, f64)> = (0..=6).map(|k| on_ring(from + k as f64 * 15.0, 20.0)).collect();
                [Road { kind: RoadKind::Main, oneway: false, line: geo(route, &arc) }, Road { kind: RoadKind::Minor, oneway: false, line: geo(route, &[on_ring(from, 20.0), on_ring(from, 80.0)]) }]
            })
            .collect()
    }

    /// 3 km of level road with: a bridge at 500–600 m, a long tunnel at 1000–1400 m, a short one at
    /// 1800–1830 m, a road crossing overhead at 2200 m and a railway bridge alongside at 2500–2600 m;
    /// a wood to the east and a lake to the west near the start, and a stream beyond the lake.
    fn world() -> (Arc<Route>, World) {
        let route = Arc::new(build_route("scenic", &straight(3000.0, |_| Some(100.0))).unwrap());
        let scenery = Scenery {
            tiles: Vec::new(),
            areas: vec![
                Area { kind: AreaKind::Forest, rings: vec![geo(&route, &[(40.0, 100.0), (200.0, 100.0), (200.0, 300.0), (40.0, 300.0)])] },
                Area {
                    kind: AreaKind::Water,
                    rings: vec![geo(&route, &[(-200.0, 100.0), (-40.0, 100.0), (-40.0, 300.0), (-200.0, 300.0)]), geo(&route, &[(-130.0, 190.0), (-110.0, 190.0), (-110.0, 210.0), (-130.0, 210.0)])],
                },
            ],
            waterways: vec![Waterway { kind: WaterwayKind::Stream, line: geo(&route, &[(-300.0, 320.0), (-60.0, 380.0), (60.0, 380.0)]) }],
            crossings: vec![
                // Mapped three metres to one side of the track, as a GPS trace would have it.
                road(&route, false, false, &[(3.0, 500.0), (3.0, 600.0)]),
                road(&route, true, false, &[(-3.0, 1000.0), (-3.0, 1400.0)]),
                road(&route, true, false, &[(0.0, 1800.0), (0.0, 1830.0)]),
                road(&route, false, false, &[(-20.0, 2195.0), (20.0, 2205.0)]),
                road(&route, false, true, &[(6.0, 2500.0), (6.0, 2600.0)]),
                // A side road's bridge, well clear of the route.
                road(&route, false, false, &[(300.0, 2700.0), (360.0, 2700.0)]),
            ],
            roads: vec![
                // The road the route itself follows, as mapped; a main road across it at 700 m;
                // a lane through the wood; a railway beside the lake; and the road to that far bridge.
                Road { kind: RoadKind::Minor, oneway: false, line: geo(&route, &[(2.0, 0.0), (2.0, 480.0)]) },
                Road { kind: RoadKind::Main, oneway: false, line: geo(&route, &[(-400.0, 660.0), (0.0, 700.0), (400.0, 740.0)]) },
                Road { kind: RoadKind::Track, oneway: false, line: geo(&route, &[(40.0, 200.0), (200.0, 200.0)]) },
                Road { kind: RoadKind::Rail, oneway: false, line: geo(&route, &[(-260.0, 100.0), (-260.0, 600.0)]) },
                Road { kind: RoadKind::Minor, oneway: false, line: geo(&route, &[(100.0, 2700.0), (300.0, 2700.0)]) },
            ]
            .into_iter()
            .chain(roundabout(&route))
            .collect(),
            labels: Vec::new(),
            ways: vec![
                // Cobbles on the first 300 m of the route's own road (a residential street, mapped a metre
                // to one side), a gravel road across it at 900 m, a short patch of concrete at 1500 m,
                // and a main road 9 m wide from 2000 to 2400 m.
                MappedWay { highway: "residential".into(), surface: Some(Surface::Cobbles), width: None, mtb: None, hiking: None, line: geo(&route, &[(1.0, 0.0), (1.0, 300.0)]) },
                MappedWay { highway: "unclassified".into(), surface: Some(Surface::Gravel), width: None, mtb: None, hiking: None, line: geo(&route, &[(-300.0, 900.0), (300.0, 900.0)]) },
                MappedWay { highway: "service".into(), surface: Some(Surface::Concrete), width: None, mtb: None, hiking: None, line: geo(&route, &[(0.0, 1500.0), (0.0, 1510.0)]) },
                MappedWay { highway: "primary".into(), surface: None, width: Some(9.0), mtb: None, hiking: None, line: geo(&route, &[(0.0, 2000.0), (0.0, 2400.0)]) },
            ],
            boundaries: Vec::new(),
            way_tags: WAY_TAGS,
        };
        let dem = level_ground(&route, 100.0);
        let world = World::with_map(route.clone(), Some(dem), 0.0, Some(&scenery), &[]);
        (route, world)
    }

    #[test]
    fn knows_the_road_surface_along_the_route() {
        let (route, world) = world();
        let s = &world.scene.surfaces;
        assert_eq!(s.len(), route.n);
        let at = |m: f64| s[(m / route.step) as usize];
        assert_eq!(at(10.0), Surface::Cobbles);
        assert_eq!(at(250.0), Surface::Cobbles);
        // Past the cobbles the mapped road is a plain lane: tarmac.
        assert_eq!(at(400.0), Surface::Asphalt);
        // A road crossing the route doesn't lend it its surface, nor does a patch shorter than 30 m.
        assert_eq!(at(900.0), Surface::Asphalt);
        assert_eq!(at(1505.0), Surface::Asphalt);
        let runs = surface_runs(s);
        assert_eq!(runs.first().map(|r| (r.0, r.2)), Some((0, Surface::Cobbles)));
        assert_eq!(runs.last().map(|r| (r.1, r.2)), Some((route.n, Surface::Asphalt)));
        assert_eq!(world.road().looks[(100.0 / route.step) as usize], Surface::Cobbles as u8);
    }

    #[test]
    fn rides_trails_narrow_without_barriers() {
        // 3 km: a lane, then from 1000 to 2000 m a graded singletrack (mapped only in the tags,
        // as many trails are), then a paved shared path from 2000 m.
        let route = Arc::new(build_route("trail", &straight(3000.0, |_| Some(100.0))).unwrap());
        let way = |highway: &str, surface: Option<Surface>, mtb: Option<u8>, from: f64, to: f64| MappedWay {
            highway: highway.into(),
            surface,
            width: None,
            mtb,
            hiking: None,
            line: geo(&route, &[(1.0, from), (1.0, to)]),
        };
        let scenery = Scenery {
            tiles: corridor_tiles(&route, 500.0).into_iter().map(|(x, y)| [x, y]).collect(),
            roads: vec![Road { kind: RoadKind::Minor, oneway: false, line: geo(&route, &[(2.0, 0.0), (2.0, 1000.0)]) }],
            ways: vec![way("path", None, Some(2), 1000.0, 2000.0), way("path", Some(Surface::Asphalt), None, 2000.0, 3000.0)],
            way_tags: WAY_TAGS,
            ..Default::default()
        };
        let world = World::with_map(route.clone(), None, 0.0, Some(&scenery), &[]);
        let at = |m: f64| (m / route.step) as usize;
        let scene = &world.scene;
        // The singletrack: a graded trail of earth, a metre and a half wide, no centre line.
        assert_eq!(scene.trails[at(1500.0)], Some(Trail { grade: Some(2), estimated: false }));
        assert_eq!(scene.surfaces[at(1500.0)], Surface::Dirt);
        assert!((scene.widths[at(1500.0)] - 1.5).abs() < 0.05, "{}", scene.widths[at(1500.0)]);
        assert!(!scene.marked[at(1500.0)]);
        // The lane and the paved path are not trails.
        assert_eq!((scene.trails[at(500.0)], scene.trails[at(2500.0)]), (None, None));
        assert_eq!(scene.surfaces[at(2500.0)], Surface::Asphalt);
        // Barriers line the lane and the path, but not the singletrack.
        let barriers = world.barriers();
        let near = |m: f64| barriers.iter().any(|b| (b[4] as f64 - m).abs() < 5.0);
        assert!(near(500.0) && near(2500.0));
        assert!(!near(1500.0));
        assert_eq!(Trail { grade: Some(2), estimated: false }.name(), "S2");
        assert_eq!(Trail { grade: Some(2), estimated: true }.name(), "~S2");
        // A walking trail's hiking grade stands in for a mountain-bike one, marked as estimated.
        let mut hike = scenery.clone();
        hike.ways[0] = MappedWay { highway: "footway".into(), surface: Some(Surface::Dirt), width: None, mtb: None, hiking: Some(1), line: geo(&route, &[(1.0, 1000.0), (1.0, 2000.0)]) };
        let world = World::with_map(route.clone(), None, 0.0, Some(&hike), &[]);
        assert_eq!(world.scene.trails[at(1500.0)], Some(Trail { grade: Some(1), estimated: true }));
        assert!(Trail { grade: Some(3), estimated: false }.rolling_factor() > Trail { grade: Some(1), estimated: false }.rolling_factor());
        assert_eq!(Trail::default().rolling_factor(), None);
    }

    #[test]
    fn banks_tight_turns_on_mountain_bike_trails() {
        // North 400 m, a right-hand turn of 8 m radius, then east 400 m.
        let r = 8.0;
        let ll = |north: f64, east: f64| [45.0 + north / M_PER_DEG, 7.0 + east / (M_PER_DEG * 45f64.to_radians().cos())];
        let mut pts: Vec<[f64; 2]> = (0..=40).map(|k| ll(k as f64 * 10.0, 0.0)).collect();
        pts.extend((1..=9).map(|k| {
            let a = k as f64 * 10.0_f64.to_radians();
            ll(400.0 + r * a.sin(), r - r * a.cos())
        }));
        pts.extend((1..=40).map(|k| ll(400.0 + r, r + k as f64 * 10.0)));
        let raw: Vec<RawPoint> = pts.iter().map(|p| RawPoint { lat: p[0], lon: p[1], ele: Some(100.0) }).collect();
        let route = Arc::new(build_route("berm", &raw).unwrap());
        let trail = |mtb: Option<u8>, hiking: Option<u8>| Scenery {
            tiles: corridor_tiles(&route, 500.0).into_iter().map(|(x, y)| [x, y]).collect(),
            ways: vec![MappedWay { highway: "path".into(), surface: None, width: None, mtb, hiking, line: pts.clone() }],
            way_tags: WAY_TAGS,
            ..Default::default()
        };
        let world = World::with_map(route.clone(), None, 0.0, Some(&trail(Some(2), None)), &[]);
        // The bend's centre, and the sample where the bank is steepest.
        let c = route.to_local(ll(400.0, r)[0], ll(400.0, r)[1]);
        let i = (0..route.n).max_by(|&a, &b| world.bank(a).abs().total_cmp(&world.bank(b).abs())).unwrap();
        assert!(world.bank(i).abs() > 15f64.to_radians().tan(), "{}", world.bank(i));
        assert!((route.x[i] - c.0).hypot(route.z[i] - c.1) < 20.0, "steepest at the turn");
        // Flat on the straights.
        assert_eq!(world.bank((150.0 / route.step) as usize), 0.0);
        assert_eq!(world.bank(route.n - 20), 0.0);
        // The inside edge stays at the trail's height; the outside, away from the bend's centre, is raised.
        let (a, b) = (i - 1, i + 1);
        let (tx, tz) = (route.x[b] - route.x[a], route.z[b] - route.z[a]);
        let len = tx.hypot(tz);
        let inside = ((c.0 - route.x[i]) * tz / len - (c.1 - route.z[i]) * tx / len).signum();
        let h = world.half_width(i);
        assert!(world.surface_lift(i, inside * h).abs() < 1e-9);
        assert!(world.surface_lift(i, -inside * h) > 0.4);
        assert!(world.surface_lift(i, -inside * h) <= 1.0 + 1e-9);
        // The road mesh follows: its outside edge stands higher than its inside edge there.
        let road = world.road();
        let y = |k: usize| road.positions[(i * ROAD_SECTION + k) * 3 + 1] as f64;
        let (left, right) = (y(2), y(3));
        assert!(if inside > 0.0 { left > right + 0.4 } else { right > left + 0.4 }, "{left} {right}");
        // A rider at the centre stands half-way up, leaning in.
        let (bank, lift) = world.bank_at(i as f64 * route.step, 0.0);
        assert!((lift - world.bank(i).abs() * h).abs() < 1e-9 && bank == world.bank(i));
        // Walking paths (an estimated grade) and roads have no berms.
        let walk = World::with_map(route.clone(), None, 0.0, Some(&trail(None, Some(2))), &[]);
        assert!((0..route.n).all(|i| walk.bank(i) == 0.0));
        let plain = World::with_map(route.clone(), None, 0.0, Some(&Scenery::default()), &[]);
        assert!((0..route.n).all(|i| plain.bank(i) == 0.0));
    }

    #[test]
    fn a_trail_crosses_on_a_log_bridge() {
        // 3 km of graded singletrack with a 30 m bridge at 1000 m; and the same on a road.
        let route = Arc::new(build_route("bridge", &straight(3000.0, |_| Some(100.0))).unwrap());
        let scenery = |trail: bool| Scenery {
            tiles: corridor_tiles(&route, 500.0).into_iter().map(|(x, y)| [x, y]).collect(),
            crossings: vec![road(&route, false, false, &[(0.0, 985.0), (0.0, 1015.0)])],
            roads: vec![Road { kind: RoadKind::Minor, oneway: false, line: geo(&route, &[(2.0, 0.0), (2.0, 3000.0)]) }],
            ways: if trail { vec![MappedWay { highway: "path".into(), surface: None, width: None, mtb: Some(1), hiking: None, line: geo(&route, &[(1.0, 0.0), (1.0, 3000.0)]) }] } else { Vec::new() },
            way_tags: WAY_TAGS,
            ..Default::default()
        };
        let (logs, concrete) = (
            World::with_map(route.clone(), Some(level_ground(&route, 96.0)), 0.0, Some(&scenery(true)), &[]),
            World::with_map(route.clone(), Some(level_ground(&route, 96.0)), 0.0, Some(&scenery(false)), &[]),
        );
        let i = (1000.0 / route.step) as usize;
        assert_eq!(logs.field.kinds()[i], BRIDGE);
        // Planks on the trail's bridge, singletrack either side of it; the road's bridge keeps its surface.
        assert_eq!(logs.road().looks[i], velopopuli_core::world::TIMBER);
        assert_eq!(logs.road().looks[(900.0 / route.step) as usize], velopopuli_core::world::SINGLETRACK);
        assert_ne!(concrete.road().looks[i], velopopuli_core::world::TIMBER);
        // How far from the route's line anything on the bridge reaches.
        let reach = |w: &World| {
            let s = w.structures();
            (0..s.lit.vertices())
                .filter_map(|v| {
                    let (x, z) = (s.lit.positions[v * 3] as f64, s.lit.positions[v * 3 + 2] as f64);
                    let k = (0..route.n).min_by(|&a, &b| (route.x[a] - x).hypot(route.z[a] - z).total_cmp(&(route.x[b] - x).hypot(route.z[b] - z)))?;
                    ((980.0..1020.0).contains(&(k as f64 * route.step))).then(|| (route.x[k] - x).hypot(route.z[k] - z))
                })
                .fold(0.0, f64::max)
        };
        // The log bridge is no wider than its handrail; the road bridge has a broad deck and parapets.
        let h = logs.half_width(i);
        assert!(reach(&logs) < h + 0.4, "{} vs half-width {h}", reach(&logs));
        assert!(reach(&concrete) > concrete.half_width(i) + 2.5);
        // Its deck is barely wider than the trail.
        let road = logs.road();
        let edge = |k: usize| (road.positions[(i * ROAD_SECTION + k) * 3] as f64 - route.x[i]).abs();
        assert!(edge(0) < h + 0.4);
    }

    #[test]
    fn a_trail_fords_a_stream() {
        // 3 km of graded singletrack on flat ground; a stream crosses it at 1000 m, another
        // crosses at a slant (40°) at 1800 m, and a third runs alongside it from 2000 to 2400 m,
        // 1 m off. Then the same on a road.
        let route = Arc::new(build_route("ford", &straight(3000.0, |_| Some(100.0))).unwrap());
        let scenery = |trail: bool| Scenery {
            tiles: corridor_tiles(&route, 500.0).into_iter().map(|(x, y)| [x, y]).collect(),
            waterways: vec![
                Waterway { kind: WaterwayKind::Stream, line: geo(&route, &[(-60.0, 1000.0), (60.0, 1000.0)]) },
                Waterway { kind: WaterwayKind::Stream, line: geo(&route, &[(-15.0, 1782.0), (15.0, 1818.0)]) },
                Waterway { kind: WaterwayKind::Stream, line: geo(&route, &[(1.0, 2000.0), (1.0, 2400.0)]) },
            ],
            roads: vec![Road { kind: RoadKind::Minor, oneway: false, line: geo(&route, &[(0.0, 0.0), (0.0, 3000.0)]) }],
            ways: if trail { vec![MappedWay { highway: "path".into(), surface: None, width: None, mtb: Some(1), hiking: None, line: geo(&route, &[(0.0, 0.0), (0.0, 3000.0)]) }] } else { Vec::new() },
            way_tags: WAY_TAGS,
            ..Default::default()
        };
        let world = World::with_map(route.clone(), Some(level_ground(&route, 100.0)), 0.0, Some(&scenery(true)), &[]);
        let i = (1000.0 / route.step).round() as usize;
        // A ford at each crossing; nothing where the stream runs beside the trail.
        assert_eq!(world.fords().len(), 2, "{:?}", world.fords());
        let f = world.fords()[0];
        assert!(f.abs_diff(i) <= 1, "{f} vs {i}");
        assert!(world.fords()[1].abs_diff((1800.0 / route.step).round() as usize) <= 1);
        assert_eq!(world.scene.counts.fords, 2);
        // The trail dips there, its bed is stones, and riders sink with it.
        assert_eq!(world.dip(f), velopopuli_core::world::FORD_DEPTH);
        assert_eq!(world.dip(f + 3), 0.0);
        assert_eq!(world.road().looks[f], velopopuli_core::world::FORD);
        assert_eq!(world.road().looks[f + 3], velopopuli_core::world::SINGLETRACK);
        let road = world.road();
        let y = |s: usize| road.positions[(s * ROAD_SECTION + 2) * 3 + 1] as f64;
        assert!((y(f + 4) - y(f) - velopopuli_core::world::FORD_DEPTH).abs() < 1e-3, "{} {}", y(f), y(f + 4));
        assert!((world.bank_at(f as f64 * route.step, 0.0).1 + velopopuli_core::world::FORD_DEPTH).abs() < 1e-9);
        // The stream runs across the trail: above its dipped bed, below its surface either side.
        let (cx, cz) = ((route.x[f] / CHUNK).floor() as i32, (route.z[f] / CHUNK).floor() as i32);
        let water = world.chunk(cx, cz).water;
        let over: Vec<f64> = water.chunks(3).filter(|p| (p[0] as f64 - route.x[f]).hypot(p[2] as f64 - route.z[f]) < 4.0).map(|p| p[1] as f64).collect();
        assert!(!over.is_empty());
        assert!(over.iter().all(|&h| h > y(f) && h < y(f + 4)), "{over:?} between {} and {}", y(f), y(f + 4));
        // A rider is slowed through it, and only near it.
        let wet = world.in_ford();
        assert!(wet[f] && wet[f + 1] && !wet[f + 3]);
        // A road over the same stream keeps its culvert.
        let road = World::with_map(route.clone(), Some(level_ground(&route, 100.0)), 0.0, Some(&scenery(false)), &[]);
        assert!(road.fords().is_empty());
    }

    #[test]
    fn leaves_the_mapped_roads_on_a_dirt_track() {
        // 3 km: a lane from 0 to 1000 m, a 60 m gap, the lane again to 1500 m, nothing mapped
        // from 1500 to 2500 m, then the lane to the end.
        let route = Arc::new(build_route("off the map", &straight(3000.0, |_| Some(100.0))).unwrap());
        let lane = |from: f64, to: f64| Road { kind: RoadKind::Minor, oneway: false, line: geo(&route, &[(2.0, from), (2.0, to)]) };
        let scenery = |tiles: Vec<[u32; 2]>| Scenery { tiles, roads: vec![lane(0.0, 1000.0), lane(1060.0, 1500.0), lane(2500.0, 3000.0)], way_tags: WAY_TAGS, ..Default::default() };
        let tiles: Vec<[u32; 2]> = corridor_tiles(&route, 500.0).into_iter().map(|(x, y)| [x, y]).collect();
        let world = World::with_map(route.clone(), None, 0.0, Some(&scenery(tiles)), &[]);
        let at = |m: f64| (m / route.step) as usize;
        let (s, w) = (&world.scene.surfaces, &world.scene.widths);
        // Off the map: dirt, a track's width, no centre line, a trail (so no barriers).
        assert_eq!(s[at(2000.0)], Surface::Dirt);
        assert_eq!(world.scene.trails[at(2000.0)], Some(Trail::default()));
        assert!((w[at(2000.0)] - 3.0).abs() < 0.05, "{}", w[at(2000.0)]);
        // A track, not singletrack: it is wider, with two ruts.
        assert_eq!(world.road().looks[at(2000.0)], Surface::Dirt as u8);
        // On the lane, and across the short gap in it, still tarmac.
        assert_eq!(s[at(500.0)], Surface::Asphalt);
        assert_eq!(s[at(1030.0)], Surface::Asphalt);
        assert_eq!(s[at(2800.0)], Surface::Asphalt);
        // A road with tags but missing from the tiles is still a road.
        let mut tagged = scenery(corridor_tiles(&route, 500.0).into_iter().map(|(x, y)| [x, y]).collect());
        tagged.ways = vec![MappedWay { highway: "unclassified".into(), surface: None, width: None, mtb: None, hiking: None, line: geo(&route, &[(0.0, 1500.0), (0.0, 2500.0)]) }];
        let world = World::with_map(route.clone(), None, 0.0, Some(&tagged), &[]);
        assert_eq!(world.scene.surfaces[at(2000.0)], Surface::Asphalt);
        // Where no map was loaded, nothing is known: no dirt.
        let world = World::with_map(route.clone(), None, 0.0, Some(&scenery(Vec::new())), &[]);
        assert_eq!(world.scene.surfaces[at(2000.0)], Surface::Asphalt);
    }

    #[test]
    fn makes_the_road_as_wide_as_the_mapped_one() {
        let (route, world) = world();
        let w = &world.scene.widths;
        assert_eq!(w.len(), route.n);
        let at = |m: f64| w[(m / route.step) as usize];
        // A residential street of cobbles; then the lane the tiles say it is; a 9 m main road at 2200 m.
        assert!((at(150.0) - 5.0).abs() < 0.2, "{}", at(150.0));
        assert!((at(400.0) - 5.5).abs() < 0.3, "{}", at(400.0));
        assert!((at(2200.0) - 9.0).abs() < 0.2, "{}", at(2200.0));
        // It widens gradually, never in a step.
        assert!(w.windows(2).all(|p| (p[0] - p[1]).abs() < 0.6));
        // The road, the barriers and the half-width all agree.
        let i = (2200.0 / route.step) as usize;
        assert!((world.half_width(i) - 4.5).abs() < 0.1);
        let road = world.road();
        let edge = road.positions[(i * ROAD_SECTION + 3) * 3] as f64;
        assert!(((edge - route.x[i]).abs() - 4.5).abs() < 0.15, "{edge}");
        let barrier = world.barriers().into_iter().find(|b| (b[4] - 2210.0).abs() < 1.3).unwrap();
        assert!(((barrier[0] as f64).abs() - 5.05).abs() < 0.15, "{}", barrier[0]);
        // Centre lines on main roads only: none on the lane at 400 m, one on the main road at 2200 m.
        let looks = road.looks;
        assert_eq!(looks[(400.0 / route.step) as usize], UNMARKED);
        assert_eq!(looks[(2200.0 / route.step) as usize], Surface::Asphalt as u8);
        assert!(highway_marked("secondary") && highway_marked("primary_link") && !highway_marked("residential"));
        // Widths from tags: metres as written, else lanes, else the road class.
        assert_eq!(tagged_width(Some("5.5 m"), Some("2")), Some(5.5));
        assert_eq!(tagged_width(Some("abc"), Some("2")), Some(7.0));
        assert_eq!(tagged_width(None, None), None);
        assert_eq!(highway_width("track"), Some(3.0));
    }

    #[test]
    fn closes_the_road_with_barriers() {
        let (route, world) = world();
        let b = world.barriers();
        // Both sides, every 2.5 m, in order along the route.
        assert!(b.len() > 1800, "{}", b.len());
        assert!(b.windows(2).all(|w| w[0][4] <= w[1][4]));
        // None on the bridge (500–600 m) or in the tunnel (1000–1400 m); plenty either side of them.
        let near = |from: f32, to: f32| b.iter().filter(|s| s[4] > from && s[4] < to).count();
        assert_eq!(near(520.0, 580.0), 0);
        assert_eq!(near(1050.0, 1350.0), 0);
        assert!(near(300.0, 400.0) >= 70, "{}", near(300.0, 400.0));
        // Standing on the shoulder, just clear of the tarmac, on both sides; some with banners.
        for s in b.iter().filter(|s| s[4] > 300.0 && s[4] < 400.0) {
            let off = (s[0] as f64).abs();
            let half = world.half_width(((s[4] as f64) / route.step).round() as usize);
            assert!((off - half - 0.55).abs() < 0.1, "{off} {half}");
        }
        assert!(b.iter().any(|s| s[0] > 0.0) && b.iter().any(|s| s[0] < 0.0));
        assert!(b.iter().any(|s| s[5] > 0.0) && b.iter().any(|s| s[5] == 0.0));
        // Every look of barrier has a model, and a banner faces the road with the texture on it.
        let plain = barrier_model(0);
        let banner = barrier_model(1);
        assert!(plain.vertices() > 100 && banner.vertices() > plain.vertices());
        assert!(banner.uvs.chunks(2).any(|uv| uv == [1.0, 1.0]));
    }

    #[test]
    fn trees_of_many_kinds_grow_where_they_belong() {
        use velopopuli_core::world::{sprite_frame, tree_model, TreeClimate, BIRCH, BROADLEAF, BUSH, COLUMN, PINE, SPRUCE, TREE_KINDS};
        // Every kind has a model, standing on the ground, of its own size.
        let top = |k: u8| tree_model(k).positions.chunks(3).map(|p| p[1] as f64).fold(f64::MIN, f64::max);
        for k in 0..TREE_KINDS as u8 {
            let m = tree_model(k);
            assert!(m.vertices() >= 60 && m.positions.chunks(3).all(|p| p[1] > -0.4), "kind {k}");
        }
        assert!(top(BUSH) < 2.5 && top(SPRUCE) > 9.5 && top(COLUMN) > 11.0 && top(BIRCH) > top(BUSH) * 4.0);

        // How often each kind turns up over a wide area at one latitude and height.
        let mix = |lat: f64, height_below_tree_line: f64, wood: bool| {
            let climate = TreeClimate { lat, tree_line: (3600.0 - lat * 38.0).max(600.0) };
            let mut n = [0usize; TREE_KINDS];
            for i in 0..4000 {
                let at = ((i % 80) as f64 * 97.0, (i / 80) as f64 * 113.0);
                let (roll, pick) = ((i as f64 * 0.618_034).fract(), (i as f64 * 0.414_214 + 0.3).fract());
                n[climate.kind_at(at, climate.tree_line - height_below_tree_line, wood, roll, pick) as usize] += 1;
            }
            n.map(|c| c as f64 / 4000.0)
        };
        let conifers = |m: [f64; TREE_KINDS]| m[SPRUCE as usize] + m[PINE as usize];
        // A temperate lowland wood: mostly broadleaf, with stands of conifers, some birch and undergrowth.
        let lowland = mix(48.0, 1500.0, true);
        assert!(lowland[BROADLEAF as usize] > 0.35 && (0.15..0.55).contains(&conifers(lowland)), "{lowland:?}");
        assert!(lowland[BIRCH as usize] > 0.03 && lowland[BUSH as usize] > 0.02);
        // Near the tree line: conifers, mostly spruce.
        let alpine = mix(46.0, 300.0, true);
        assert!(conifers(alpine) > 0.9 && alpine[SPRUCE as usize] > alpine[PINE as usize], "{alpine:?}");
        // The south: pines rather than spruce, and cypresses.
        let south = mix(38.0, 2000.0, true);
        assert!(south[PINE as usize] > south[SPRUCE as usize] && south[COLUMN as usize] > 0.02, "{south:?}");
        // The north: mostly conifers, and more birch than broadleaf.
        let north = mix(63.0, 500.0, true);
        assert!(conifers(north) > 0.5 && north[BIRCH as usize] > north[BROADLEAF as usize], "{north:?}");
        // Trees on their own in farmland: many bushes, few conifers.
        let fields = mix(48.0, 1500.0, false);
        assert!(fields[BUSH as usize] > 0.2 && conifers(fields) < 0.2, "{fields:?}");

        // In a mapped wood: several kinds, grouped by kind, each with a shade.
        let (_, world) = world();
        let woods = world.chunk(0, 5);
        let kinds: Vec<f32> = woods.trees.chunks(TREE_FLOATS).map(|t| t[6]).collect();
        assert!(kinds.windows(2).all(|w| w[0] <= w[1]));
        let mut distinct = kinds.clone();
        distinct.dedup();
        assert!(distinct.len() >= 3, "{distinct:?}");
        assert!(woods.trees.chunks(TREE_FLOATS).all(|t| (0.8..1.2).contains(&t[7])));
        // Each kind's sprite frame holds its whole model: as wide, as low and as tall.
        for k in 0..TREE_KINDS as u8 {
            let [half, bottom, top] = sprite_frame(k);
            let m = tree_model(k);
            assert!(m.positions.chunks(3).all(|p| (p[0] as f64).abs() <= half && p[1] as f64 >= bottom && p[1] as f64 <= top));
            assert!(half > 0.5 && top - bottom > 1.5, "kind {k}: {half} {bottom} {top}");
        }
    }

    #[test]
    fn barriers_lean_with_the_road() {
        // A steady 10% climb, then flat.
        let route = Arc::new(build_route("climb", &straight(1000.0, |d| Some(100.0 + 0.1 * d.min(600.0)))).unwrap());
        let world = World::new(route.clone(), None, 0.0);
        let b = world.barriers();
        let feet = |s: &[f32; 7]| {
            // The ends of the section's feet in the world, as the renderers place it
            // (tipped about its x axis by the pitch, then turned by the yaw).
            let (half, pitch, yaw) = (1.175f64, s[6] as f64, s[3] as f64);
            [-half, half].map(|z| {
                let (y, z) = (-z * pitch.sin(), z * pitch.cos());
                (s[0] as f64 + z * yaw.sin(), s[1] as f64 + y, s[2] as f64 + z * yaw.cos())
            })
        };
        let lift = |m: f64| route.sample_at(m).ele + velopopuli_core::world::ROAD_LIFT - 0.12;
        let on_climb: Vec<_> = b.iter().filter(|s| s[4] > 100.0 && s[4] < 500.0).collect();
        assert!(on_climb.len() > 200, "{}", on_climb.len());
        for s in &on_climb {
            // Both feet stand on the road's level where they are, uphill and down.
            for (_, y, z) in feet(s) {
                // The route runs due north (−z) from its start.
                let along = route.z[0] - z;
                assert!((y - lift(along)).abs() < 0.02, "{} {y} {}", s[4], lift(along));
            }
            // About 5.7° either way: the two sides face opposite ways along the road.
            assert!(((s[6] as f64).abs() - 0.1f64.atan()).abs() < 0.01, "{}", s[6]);
        }
        assert!(on_climb.iter().any(|s| s[6] > 0.0) && on_climb.iter().any(|s| s[6] < 0.0));
        // Upright on the flat.
        assert!(b.iter().filter(|s| s[4] > 700.0 && s[4] < 950.0).all(|s| s[6].abs() < 1e-4));
    }

    #[test]
    fn reads_surfaces_from_overpass() {
        let json = r#"{"elements":[
            {"type":"way","id":1,"tags":{"highway":"track","surface":"fine_gravel"},"geometry":[{"lat":45.0,"lon":6.0},{"lat":45.001,"lon":6.0}]},
            {"type":"way","id":2,"tags":{"highway":"residential","surface":"sett"},"geometry":[{"lat":45.0,"lon":6.0},{"lat":45.0,"lon":6.001}]},
            {"type":"way","id":3,"tags":{"highway":"service","surface":"something_odd"},"geometry":[{"lat":45.0,"lon":6.0},{"lat":45.0,"lon":6.001}]},
            {"type":"way","id":4,"tags":{"highway":"path","surface":"ground"},"geometry":[{"lat":45.0,"lon":6.0}]}
        ]}"#;
        let ways = parse_ways(json).unwrap();
        assert_eq!(ways.iter().map(|w| w.surface).collect::<Vec<_>>(), vec![Some(Surface::Gravel), Some(Surface::Cobbles), None]);
        assert_eq!(ways[1].highway, "residential");
        assert_eq!(Surface::from_osm("concrete:plates"), Some(Surface::Concrete));
        assert_eq!(Surface::from_osm("dirt;grass"), Some(Surface::Dirt));
        // Mountain-bike grades: mtb:scale with its +/- refinements, else the IMBA scale.
        let graded = r#"{"elements":[
            {"type":"way","id":5,"tags":{"highway":"path","mtb:scale":"2+"},"geometry":[{"lat":45.0,"lon":6.0},{"lat":45.001,"lon":6.0}]},
            {"type":"way","id":6,"tags":{"highway":"track","mtb:scale:imba":"1"},"geometry":[{"lat":45.0,"lon":6.0},{"lat":45.001,"lon":6.0}]},
            {"type":"way","id":7,"tags":{"highway":"path","mtb:scale":"steep"},"geometry":[{"lat":45.0,"lon":6.0},{"lat":45.001,"lon":6.0}]}
        ]}"#;
        assert_eq!(parse_ways(graded).unwrap().iter().map(|w| w.mtb).collect::<Vec<_>>(), vec![Some(2), Some(1), None]);
        assert_eq!(mtb_grade(Some("3-"), Some("1")), Some(3));
        assert_eq!(mtb_grade(Some("9"), None), None);
        // Trails: anything graded, and paths and bridleways unless paved.
        assert!(is_trail("path", None, None, None) && is_trail("bridleway", Some(Surface::Dirt), None, None) && is_trail("track", None, Some(1), None));
        assert!(!is_trail("path", Some(Surface::Asphalt), None, None) && !is_trail("track", None, None, None) && !is_trail("cycleway", None, None, None));
        // Walking trails: an unpaved or hiking-graded footway, and steps; but not a town pavement.
        assert!(is_trail("footway", Some(Surface::Dirt), None, None) && is_trail("footway", None, None, Some(1)) && is_trail("steps", Some(Surface::Concrete), None, None));
        assert!(!is_trail("footway", None, None, None) && !is_trail("footway", Some(Surface::Asphalt), None, Some(0)));
        // Hiking grades become estimated mountain-bike grades; steps are S2 unless graded.
        let walking = r#"{"elements":[
            {"type":"way","id":8,"tags":{"highway":"path","sac_scale":"demanding_mountain_hiking"},"geometry":[{"lat":45.0,"lon":6.0},{"lat":45.001,"lon":6.0}]},
            {"type":"way","id":9,"tags":{"highway":"steps"},"geometry":[{"lat":45.0,"lon":6.0},{"lat":45.001,"lon":6.0}]},
            {"type":"way","id":10,"tags":{"highway":"path","sac_scale":"hiking","mtb:scale":"3"},"geometry":[{"lat":45.0,"lon":6.0},{"lat":45.001,"lon":6.0}]}
        ]}"#;
        let ways = parse_ways(walking).unwrap();
        assert_eq!(ways.iter().map(|w| (w.mtb, w.hiking)).collect::<Vec<_>>(), vec![(None, Some(2)), (None, Some(2)), (Some(3), Some(0))]);
        assert_eq!((hiking_grade(Some("alpine_hiking")), hiking_grade(Some("strolling"))), (Some(3), None));
        let route = build_route("q", &straight(1000.0, |_| Some(100.0))).unwrap();
        let q = way_query(&route, 0, route.n, 12.0, 40.0);
        assert!(q.contains("way[\"highway\"](around:12,") && q.contains("way[\"barrier\"") && q.ends_with("out tags geom;"), "{q}");
    }

    #[test]
    fn finds_the_bridges_and_tunnels_the_route_uses() {
        let (route, world) = world();
        let kinds = world.field.kinds();
        let at = |m: f64| kinds[(m / route.step) as usize];
        assert_eq!([at(400.0), at(550.0), at(700.0)], [OPEN, BRIDGE, OPEN]);
        assert_eq!([at(900.0), at(1200.0), at(1500.0)], [OPEN, TUNNEL, OPEN]);
        // The short tunnel is open road under a slab; the railway alongside is not the cyclist's bridge.
        assert_eq!([at(1815.0), at(2550.0)], [OPEN, OPEN]);
        let c = world.scene.counts;
        assert_eq!((c.forests, c.bridges, c.tunnels, c.overbridges), (1, 1, 1, 2));
        // Both tunnels count as under cover, for the camera.
        assert_eq!(world.scene.covered.len(), 2);
        assert!(close(world.scene.covered[0][0], 1000.0, 10.0) && close(world.scene.covered[0][1], 1400.0, 10.0));
        assert!(close(world.scene.covered[1][0], 1800.0, 10.0));
        // What crosses overhead leaves headroom, and its supports stand back from the road.
        for over in &world.scene.overbridges {
            assert!(over.deck > 105.0);
            let ends = [over.line[0], *over.line.last().unwrap()];
            assert!(ends.iter().all(|e| e.0.abs() > 8.0), "{ends:?}");
        }
    }

    #[test]
    fn shapes_the_ground_for_bridges_and_tunnels() {
        let (_, world) = world();
        let f = &world.field;
        // Open road: ground at road level beside it.
        assert!(close(f.height(5.0, z(300.0)).0, 99.65, 0.1));
        // Under the middle of the bridge the ground has dropped away, and the deck is still "the road" to anything nearby.
        let under = f.probe(0.0, z(550.0), 1.0);
        assert!(under.ground < 96.0 && under.road < 3.0, "{} {}", under.ground, under.road);
        assert!(under.open > 40.0);
        // In the tunnel the mesh is a trench under the road, and the land you would stand on is above the bore.
        let inside = f.probe(0.0, z(1200.0), 1.0);
        assert!(inside.trench && inside.ground < 99.0 && inside.surface > 106.5, "{} {}", inside.ground, inside.surface);
        // The trench is no wider than it needs to be: thirty metres out the mesh is back at the surface.
        let beside = f.probe(30.0, z(1200.0), 1.0);
        assert!(!beside.trench && close(beside.ground, beside.surface, 1e-9) && beside.surface > 106.0);
        // Nothing overhead is "the road" for the purposes of keeping trees and houses off it.
        assert!(f.surface(0.0, z(1200.0)).1 > 80.0);
        // Approaching the mouth, the open road's cutting is trench-sized, so the land beside it is already up.
        assert!(f.height(30.0, z(990.0)).0 > 105.0);
        assert!(close(f.height(5.0, z(990.0)).0, 99.65, 0.3));
    }

    #[test]
    fn fills_lakes_plants_forests_and_lays_streams() {
        let (_, world) = world();
        // 100–300 m along is z 1200–1400, all in chunk row 5 (z 1200–1440): chunk (0, 5) east of the road, (−1, 5) west.
        let woods = world.chunk(0, 5);
        let lake = world.chunk(-1, 5);
        let trees = |m: &velopopuli_core::world::GridMesh| m.trees.chunks(TREE_FLOATS).map(|t| (t[0] as f64, t[2] as f64)).collect::<Vec<_>>();
        let in_forest = trees(&woods).iter().filter(|t| t.0 >= 40.0 && t.0 <= 200.0 && t.1 >= 1200.0 && t.1 <= 1400.0).count();
        // 160 m × 200 m of forest at about 300 trees a hectare (less any on the stream's banks).
        assert!(in_forest > 750, "{in_forest} trees");
        assert!(woods.water.is_empty());

        assert!(!lake.water.is_empty());
        assert_eq!(lake.water.len(), lake.water_colors.len());
        // Still water: one level throughout, just below the banks.
        for v in lake.water.chunks(3) {
            assert!(v[1] > 99.0 && v[1] < 99.8, "water at {}", v[1]);
            assert!(v[0] >= -211.0 && v[0] <= -29.0 && v[2] >= 1189.0 && v[2] <= 1411.0, "water at {}, {}", v[0], v[2]);
        }
        // The bed is below the surface, the island in the middle is dry, and no tree stands in the lake.
        let ground = |m: &velopopuli_core::world::GridMesh, x: f32, z: f32| m.positions.chunks(3).find(|p| p[0] == x && p[2] == z).unwrap()[1];
        assert!(ground(&lake, -80.0, 1300.0) < 98.6);
        assert!(ground(&lake, -120.0, 1300.0) > 99.9);
        assert!(trees(&lake).iter().all(|t| !(t.0 > -200.0 && t.0 < -40.0 && t.1 > 1200.0 && t.1 < 1400.0) || ((t.0 + 120.0).abs() < 15.0 && (t.1 - 1300.0).abs() < 15.0)), "{:?}", trees(&lake));

        // The stream is a ribbon on the ground, stopping short of the road it would otherwise cross.
        let (far_west, west, east) = (world.chunk(-2, 4), world.chunk(-1, 4), world.chunk(0, 4));
        let ribbon: Vec<&[f32]> = far_west.water.chunks(3).chain(west.water.chunks(3)).chain(east.water.chunks(3)).collect();
        assert!(ribbon.len() > 100, "{} vertices", ribbon.len());
        assert!(ribbon.iter().all(|v| v[1] > 99.5 && v[1] < 101.5 && v[0].abs() > 5.0));
        assert!(ribbon.iter().any(|v| v[0] < -200.0) && ribbon.iter().any(|v| v[0] > 30.0));
        // Every water triangle, lake or stream, faces up: the renderer only draws that side.
        for mesh in [&lake, &far_west, &west, &east] {
            for t in mesh.water.chunks(9) {
                let (u, v) = ([t[3] - t[0], t[5] - t[2]], [t[6] - t[0], t[8] - t[2]]);
                assert!(u[1] * v[0] - u[0] * v[1] > 0.0, "triangle faces down: {t:?}");
            }
        }
    }

    #[test]
    fn lays_the_other_roads_on_the_ground() {
        let (_, world) = world();
        let c = world.scene.counts;
        // The four quarters of the roundabout count as one road.
        assert_eq!((c.roads, c.road_bridges), (10, 1));
        let vertices = |m: &GridMesh| m.roads.positions.chunks(3).map(|v| [v[0] as f64, v[1] as f64, v[2] as f64]).collect::<Vec<_>>();
        // The main road crosses at 700 m (z 800): chunk row 3 holds z 720–960.
        let (west, east) = (world.chunk(-1, 3), world.chunk(0, 3));
        for (mesh, cx) in [(&west, -1.0), (&east, 0.0)] {
            let r = &mesh.roads;
            assert!(r.vertices() > 100, "{} vertices", r.vertices());
            assert_eq!((r.normals.len(), r.colors.len(), r.uvs.len()), (r.positions.len(), r.positions.len(), r.vertices() * 2));
            for (k, t) in vertices(mesh).chunks(3).enumerate() {
                // Cut to the chunk, lying on the ground (road level by the route, natural beyond), facing up.
                assert!(t.iter().all(|v| v[0] >= cx * CHUNK - 1e-3 && v[0] <= (cx + 1.0) * CHUNK + 1e-3 && v[2] >= 3.0 * CHUNK - 1e-3 && v[2] <= 4.0 * CHUNK + 1e-3), "{t:?}");
                for v in t {
                    let ground = on_ground(mesh, v[0], v[2]);
                    // …except at the junction, where it comes up off the verge to the route's tarmac
                    // and stops a little way onto it rather than running underneath.
                    let top = if v[0].abs() < 7.0 { 100.12 } else { ground + 0.08 };
                    assert!(v[1] > ground + 0.02 && v[1] < top, "road at {} over ground at {ground}", v[1]);
                    assert!(v[0].abs() > 1.7, "road under the route at x = {}", v[0]);
                }
                let (u, w) = ([t[1][0] - t[0][0], t[1][2] - t[0][2]], [t[2][0] - t[0][0], t[2][2] - t[0][2]]);
                assert!(u[1] * w[0] - u[0] * w[1] > 0.0, "triangle faces down: {t:?}");
                assert!(r.normals[k * 9 + 1] > 0.5);
            }
            // A main road is painted twice: white, full width, for its edge lines; then tarmac a little
            // narrower on top, whose texture coordinates span the part of the texture with the centre line.
            let paint: Vec<bool> = (0..r.vertices() / 3).map(|k| r.colors[k * 9] > 0.7 && r.uvs[k * 6] > 0.8).collect();
            let first_tarmac = paint.iter().position(|p| !p).expect("tarmac");
            assert!(first_tarmac > 0 && paint[first_tarmac..].iter().all(|p| !p));
            assert!(r.uvs[first_tarmac * 6..].chunks(2).all(|uv| (0.0..=0.376).contains(&uv[0])));
            // Seven and a half metres wide, all the way across the chunk.
            let across = vertices(mesh).iter().filter(|v| (v[0] - (cx * CHUNK + 100.0)).abs() < 20.0).map(|v| v[2]).fold((f64::MAX, f64::MIN), |(lo, hi), z| (lo.min(z), hi.max(z)));
            assert!(across.1 - across.0 > 7.5 && across.1 - across.0 < 13.0, "{across:?}");
            assert!(vertices(mesh).iter().any(|v| v[0] < cx * CHUNK + 10.0) && vertices(mesh).iter().any(|v| v[0] > if cx < 0.0 { -10.0 } else { 230.0 }));
            // It meets the route's tarmac (at 100.07) at its edge.
            assert!(vertices(mesh).iter().any(|v| v[0].abs() < 3.5 && v[1] > 100.07));
        }
        // The roundabout is one ring: no centre line (traffic goes one way round it), an unbroken edge
        // line inside and out, and nothing in the island in the middle.
        for cz in [-1, 0] {
            let mesh = world.chunk(1, cz);
            let r = &mesh.roads;
            let (mut tarmac, mut paint) = (0, 0);
            for (k, t) in vertices(&mesh).chunks(3).enumerate() {
                let from_centre = t.iter().map(|v| (v[0] - 300.0).hypot(v[2] - z(1500.0))).fold(0.0, f64::max);
                if from_centre > 24.5 {
                    continue;
                }
                assert!(t.iter().all(|v| (v[0] - 300.0).hypot(v[2] - z(1500.0)) > 15.5), "road in the island: {t:?}");
                if r.uvs[k * 6] < 0.5 {
                    tarmac += 1;
                    assert!(r.uvs[k * 6..k * 6 + 6].chunks(2).all(|uv| uv[1] == 0.3), "a centre line on the roundabout");
                } else if r.colors[k * 9] > 0.7 {
                    paint += 1;
                }
            }
            assert!(tarmac > 50 && paint > 50, "{tarmac} {paint}");
        }
        // Nothing of the route's own road in the chunks it runs through; only the track in the wood.
        let woods = world.chunk(0, 5);
        assert!(woods.roads.vertices() > 0);
        assert!(vertices(&woods).iter().all(|v| v[0] > 38.0 && (v[2] - z(200.0)).abs() < 2.0), "something besides the track");
        // …and no tree stands on the track.
        assert!(woods.trees.chunks(TREE_FLOATS).all(|t| !(t[0] > 40.0 && t[0] < 200.0 && (t[2] as f64 - z(200.0)).abs() < 2.5)));
        // The railway is a bed with two rails on top, drawn after it.
        let rail = world.chunk(-2, 5);
        let dark = rail.roads.colors.chunks(3).position(|c| c[0] < 0.05).expect("rails");
        assert!(dark > 0 && rail.roads.colors.chunks(3).skip(dark).all(|c| c[0] < 0.05));
        assert!(vertices(&rail).iter().all(|v| (v[0] + 260.0).abs() < 1.8));
    }

    /// Height of a chunk's ground mesh under a point.
    fn on_ground(mesh: &GridMesh, x: f64, z: f64) -> f64 {
        let (cell, row) = (CHUNK / 24.0, 25);
        let (x0, z0) = (mesh.positions[0] as f64, mesh.positions[2] as f64);
        let (fx, fz) = (((x - x0) / cell).clamp(0.0, 24.0 - 1e-9), ((z - z0) / cell).clamp(0.0, 24.0 - 1e-9));
        let (i, j) = (fx as usize, fz as usize);
        let (u, v) = (fx - i as f64, fz - j as f64);
        let h = |di: usize, dj: usize| mesh.positions[((j + dj) * row + i + di) * 3 + 1] as f64;
        if u + v <= 1.0 {
            h(0, 0) + (h(1, 0) - h(0, 0)) * u + (h(0, 1) - h(0, 0)) * v
        } else {
            h(1, 1) + (h(0, 1) - h(1, 1)) * (1.0 - u) + (h(1, 0) - h(1, 1)) * (1.0 - v)
        }
    }

    #[test]
    fn builds_decks_bores_and_overbridges() {
        let (route, world) = world();
        // On the bridge the road's edge is a slab, not a retaining wall.
        let ribbon = world.road();
        let edge = |m: f64| ribbon.positions[(m / route.step) as usize * ROAD_SECTION * 3 + 1];
        assert!(edge(300.0) < 90.0 && edge(550.0) > 98.0);

        let s = world.structures();
        assert_eq!(s.lit.positions.len(), s.lit.normals.len());
        assert_eq!(s.lit.positions.len(), s.lit.colors.len());
        assert!(s.lit.normals.iter().all(|v| v.is_finite()));
        // The unlit mesh is the long tunnel's bore and lamps, and nothing else.
        assert!(s.unlit.vertices() > 400);
        for v in s.unlit.positions.chunks(3) {
            assert!(v[2] <= z(985.0) as f32 && v[2] >= z(1415.0) as f32 && v[0].abs() < 5.0 && v[1] < 106.0, "{v:?}");
        }
        let lit: Vec<&[f32]> = s.lit.positions.chunks(3).collect();
        let between = |v: &[f32], from: f64, to: f64| v[2] < z(from) as f32 && v[2] > z(to) as f32;
        // Land over the tunnel, above the bore.
        assert!(lit.iter().any(|v| between(v, 1100.0, 1300.0) && v[0].abs() < 4.0 && v[1] > 106.0));
        // Parapets on the bridge; a slab over the short tunnel; the road crossing at 2200 m.
        assert!(lit.iter().any(|v| between(v, 510.0, 590.0) && v[1] > 100.5 && v[1] < 101.2));
        assert!(lit.iter().any(|v| between(v, 1790.0, 1840.0) && v[0].abs() < 30.0 && v[1] > 105.0));
        assert!(lit.iter().any(|v| between(v, 2180.0, 2220.0) && v[0].abs() < 40.0 && v[1] > 105.0));
        // The side road's bridge at 2700 m, three hundred metres off: a deck at ground level with parapets.
        let deck: Vec<&&[f32]> = lit.iter().filter(|v| v[0] > 295.0 && v[0] < 365.0 && between(v, 2690.0, 2710.0)).collect();
        assert!(deck.len() >= 24 * 10, "{} vertices", deck.len());
        let ground = world.field.surface(330.0, z(2700.0)).0 as f32;
        assert!(deck.iter().all(|v| v[1] > ground - 3.0 && v[1] < ground + 3.0) && deck.iter().any(|v| v[1] > ground + 0.9));
        // Nothing hangs in the bore of the open road: no structure intrudes on the space riders use, outside the bridge parapets.
        assert!(lit.iter().all(|v| !(v[0].abs() < 3.0 && v[1] > 100.3 && v[1] < 104.5)), "something is in the road");
    }

    #[test]
    fn a_road_with_no_elevation_runs_level_through_a_hill_and_over_a_valley() {
        use velopopuli_core::world::{align_dem_with, route_structures};
        // Terrain that is flat at 1000 m, with a 100 m ridge across the road at 1000–1400 m along
        // and a 60 m deep valley at 2000–2200 m. (North is up; a tile row is about 27 m here.)
        let mut route = build_route("planner", &straight(3000.0, |_| None)).unwrap();
        let (zoom, keys) = Dem::plan(&route).unwrap();
        let m_per_row = 40_075_016.7 * 45f64.to_radians().cos() / 2f64.powi(zoom as i32) / TILE as f64;
        let n = 2f64.powi(zoom as i32);
        let row_of = |lat: f64| (1.0 - (lat.to_radians().tan() + 1.0 / lat.to_radians().cos()).ln() / std::f64::consts::PI) / 2.0 * n * TILE as f64;
        let start_row = row_of(route.lat[0]);
        let mut dem = Dem::new(zoom);
        for key in &keys {
            let mut px = vec![0u8; TILE * TILE * 3];
            for y in 0..TILE {
                let along = (start_row - (key.1 as f64 * TILE as f64 + y as f64)) * m_per_row;
                let h = 1000.0
                    + if (1000.0..1400.0).contains(&along) {
                        100.0
                    } else if (2000.0..2200.0).contains(&along) {
                        -60.0
                    } else {
                        0.0
                    };
                let v = (h + 32768.0) as u32;
                for x in 0..TILE {
                    px[(y * TILE + x) * 3] = (v / 256) as u8;
                    px[(y * TILE + x) * 3 + 1] = (v % 256) as u8;
                }
            }
            assert!(dem.insert_rgb(*key, &px, 3));
        }
        let scenery = Scenery { crossings: vec![road(&route, true, false, &[(0.0, 950.0), (0.0, 1450.0)]), road(&route, false, false, &[(0.0, 1950.0), (0.0, 2250.0)])], ..Default::default() };
        // Without knowing about them, the road goes over the ridge and down into the valley.
        let mut naive = route.clone();
        align_dem(&mut naive, &dem);
        let at = |r: &Route, m: f64| r.ele[(m / r.step) as usize] as f64;
        assert!(at(&naive, 1200.0) > 1080.0 && at(&naive, 2100.0) < 960.0, "{} {}", at(&naive, 1200.0), at(&naive, 2100.0));
        // Knowing, it stays level through the tunnel and across the bridge.
        let structures = route_structures(&route, &scenery);
        assert_eq!(structures[(1200.0 / route.step) as usize], TUNNEL);
        align_dem_with(&mut route, &dem, &structures);
        assert!(close(at(&route, 1200.0), 1000.0, 3.0) && close(at(&route, 2100.0), 1000.0, 3.0), "{} {}", at(&route, 1200.0), at(&route, 2100.0));
        assert!(route.ascent < 10.0 && route.climbs.is_empty(), "ascent {}", route.ascent);
    }

    #[test]
    fn a_world_without_scenery_is_unchanged() {
        let route = Arc::new(build_route("plain", &straight(1000.0, |_| Some(100.0))).unwrap());
        let (plain, mapped) = (World::new(route.clone(), None, 0.0), World::with_map(route.clone(), None, 0.0, Some(&Scenery::default()), &[]));
        let (a, b) = (plain.chunk(0, -1), mapped.chunk(0, -1));
        assert_eq!(a.positions, b.positions);
        assert_eq!(a.trees, b.trees);
        assert!(b.water.is_empty() && b.roads.vertices() == 0 && mapped.structures().lit.vertices() == 0);
    }

    #[test]
    fn side_roads_are_level_across_and_banked_into_hillsides() {
        // A lane running north 150 m east of the route, along a hillside rising 0.5 m a metre to the east.
        let mut route = build_route("hillside", &straight(3000.0, |_| None)).unwrap();
        let first = super::hillside(&route, 0.5);
        let offset = align_dem(&mut route, &first);
        let (natural, dem) = (super::hillside(&route, 0.5), super::hillside(&route, 0.5));
        let route = Arc::new(route);
        let lane = Road { kind: RoadKind::Minor, oneway: false, line: geo(&route, &[(150.0, 1000.0), (150.0, 2000.0)]) };
        let scenery = Scenery {
            tiles: Vec::new(),
            areas: Vec::new(),
            waterways: Vec::new(),
            crossings: Vec::new(),
            roads: vec![lane],
            labels: Vec::new(),
            ways: Vec::new(),
            boundaries: Vec::new(),
            way_tags: WAY_TAGS,
        };
        let world = World::with_map(route.clone(), Some(dem), offset, Some(&scenery), &[]);
        let mid = route.n / 2;
        let x = route.x[mid] + 150.0;
        let (row, points) = super::across(&world, x, z(1500.0));
        let hill = |px: f64| natural.height_at(&route, px, row) + offset;
        let (level, side): (f64, Vec<(f64, f64)>) = (hill(x), points.iter().map(|&(px, g)| (px - x, g - hill(px))).collect());
        // Across the lane and several metres either side the ground is level, where the hillside rises 10 m in 20.
        let shelf: Vec<f64> = points.iter().filter(|p| (p.0 - x).abs() <= 10.0).map(|p| p.1).collect();
        assert!(shelf.len() >= 2 && shelf.iter().all(|g| (g - level).abs() < 1.0), "not level across: {shelf:?} for {level:.1}");
        // A cutting above it (ground below the hillside) and an embankment below (ground above it).
        assert!(side.iter().any(|&(d, above)| d > 10.0 && d < 30.0 && above < -1.5), "no cutting: {side:?}");
        assert!(side.iter().any(|&(d, above)| d < -10.0 && d > -30.0 && above > 1.5), "no embankment: {side:?}");
        // The hillside again further out, and untouched along the route.
        assert!(side.iter().filter(|p| p.0.abs() >= 35.0 && p.0.abs() <= 60.0).all(|p| p.1.abs() < 1.0), "not back on the hillside: {side:?}");
    }

    #[test]
    fn reads_mapped_hedges_walls_and_fences() {
        let json = r#"{"elements":[
            {"tags":{"barrier":"hedge"},"geometry":[{"lat":50.7,"lon":-3.5},{"lat":50.701,"lon":-3.5}]},
            {"tags":{"barrier":"wall","wall":"retaining"},"geometry":[{"lat":50.7,"lon":-3.5},{"lat":50.701,"lon":-3.5}]},
            {"tags":{"barrier":"wall","wall":"dry_stone"},"geometry":[{"lat":50.7,"lon":-3.5},{"lat":50.701,"lon":-3.5}]},
            {"tags":{"barrier":"gate"},"geometry":[{"lat":50.7,"lon":-3.5},{"lat":50.701,"lon":-3.5}]},
            {"tags":{"barrier":"fence"},"geometry":[{"lat":50.7,"lon":-3.5}]},
            {"tags":{"highway":"track","barrier":"fence"},"geometry":[{"lat":50.7,"lon":-3.5},{"lat":50.701,"lon":-3.5}]}
        ]}"#;
        let found = parse_boundaries(json).unwrap();
        // Not the retaining wall, the gate, or the fence with only one point.
        assert_eq!(found.iter().map(|b| b.kind).collect::<Vec<_>>(), vec![Boundary::Hedge, Boundary::Wall, Boundary::Fence]);
        // A boundary is not a road, though the same reply carries both.
        assert_eq!(parse_ways(json).unwrap().len(), 1);
    }

    /// The boundaries' triangles (all the "buildings" there are, with no houses) in the chunks
    /// around a stretch of route, as (x, along the route, height, green enough to be a hedge).
    fn boundary_points(world: &World, from: f64, to: f64) -> Vec<(f64, f64, f64, bool)> {
        let (zs, ze) = (z(to), z(from));
        let mut out = Vec::new();
        for cz in (zs / CHUNK).floor() as i32..=(ze / CHUNK).floor() as i32 {
            for cx in -3..3 {
                let b = world.chunk(cx, cz).buildings;
                for (p, c) in b.positions.chunks(3).zip(b.colors.chunks(3)) {
                    let (x, along) = (p[0] as f64, z(0.0) - p[2] as f64);
                    out.push((x, along, p[1] as f64, c[1] > c[0] * 1.3));
                }
            }
        }
        out.retain(|p| p.1 >= from && p.1 <= to);
        out
    }

    #[test]
    fn fields_are_hedged_in_hedge_country_and_mapped_walls_win() {
        // A level lane in Devon, 100 m up: hedgerow country.
        let points: Vec<RawPoint> = (0..=300).map(|i| RawPoint { lat: 50.7 + i as f64 * 10.0 / M_PER_DEG, lon: -3.5, ele: None }).collect();
        let route = Arc::new(build_route("devon", &points).unwrap());
        let made_up = World::new(route.clone(), Some(level_ground(&route, 100.0)), 0.0);
        let found = boundary_points(&made_up, 500.0, 2500.0);
        assert!(found.iter().filter(|p| p.3).count() > 600, "too few hedges: {}", found.len());
        // None on the road or its verges.
        assert!(found.iter().all(|p| p.0.abs() > 12.0), "a boundary on the road: {:?}", found.iter().find(|p| p.0.abs() <= 12.0));

        // A mapped stone wall 60 m east of the lane: drawn where it is, and no made-up hedges right next to it.
        let wall = MappedBoundary { kind: Boundary::Wall, line: geo(&route, &[(60.0, 1000.0), (60.0, 1300.0)]) };
        let scenery = Scenery { boundaries: vec![wall], way_tags: WAY_TAGS, ..Scenery::default() };
        let mapped = World::with_map(route.clone(), Some(level_ground(&route, 100.0)), 0.0, Some(&scenery), &[]);
        let found = boundary_points(&mapped, 1000.0, 1300.0);
        assert!(found.iter().filter(|p| !p.3 && (p.0 - 60.0).abs() < 1.0).count() > 60, "no wall");
        assert!(found.iter().all(|p| !(p.3 && (p.0 - 60.0).abs() < 15.0)), "a made-up hedge beside the mapped wall");
    }

    #[test]
    fn devon_lanes_run_between_hedge_banks() {
        // A 5 m lane through Devon fields, with a lane joining from the east at 1500 m.
        let points: Vec<RawPoint> = (0..=300).map(|i| RawPoint { lat: 50.7 + i as f64 * 10.0 / M_PER_DEG, lon: -3.5, ele: None }).collect();
        let route = Arc::new(build_route("devon", &points).unwrap());
        let lane = MappedWay { highway: "unclassified".into(), surface: None, width: None, mtb: None, hiking: None, line: geo(&route, &[(0.0, 0.0), (0.0, 3000.0)]) };
        let joining = Road { kind: RoadKind::Minor, oneway: false, line: geo(&route, &[(2.5, 1500.0), (300.0, 1500.0)]) };
        let scenery = Scenery { roads: vec![joining], ways: vec![lane], way_tags: WAY_TAGS, ..Scenery::default() };
        let world = World::with_map(route.clone(), Some(level_ground(&route, 100.0)), 0.0, Some(&scenery), &[]);
        assert!((world.half_width(route.n / 2) - 2.5).abs() < 0.01);
        let found = boundary_points(&world, 1000.0, 2000.0);
        // High banks just beyond the barriers both sides: earth and hedge, about 3 m high.
        let bank = |p: &&(f64, f64, f64, bool)| (3.5..6.5).contains(&p.0.abs());
        for side in [-1.0, 1.0] {
            let tops: Vec<f64> = found.iter().filter(|p| bank(p) && p.0 * side > 0.0).map(|p| p.2).collect();
            let rise = tops.iter().cloned().fold(f64::MIN, f64::max) - tops.iter().cloned().fold(f64::MAX, f64::min);
            assert!(tops.len() > 300 && rise > 2.9, "no bank on side {side}: {} points, {rise:.2} m from foot to top", tops.len());
        }
        // Open where the side lane comes in, and banks along that lane instead.
        assert!(!found.iter().any(|p| bank(&p) && p.0 > 0.0 && (p.1 - 1500.0).abs() < 3.0), "the junction is walled off");
        // (The banks' earthen feet aren't green enough to be a hedge on its own.)
        assert!(found.iter().filter(|p| p.0 > 20.0 && (2.5..6.0).contains(&(p.1 - 1500.0).abs()) && !p.3).count() > 100, "no banks along the side lane");
    }
}

mod waymarked {
    use super::*;
    use velopopuli_core::waymarked::{area_query, join, parse_area, parse_route, route_query, to_gpx, Kind};

    /// A point `north` and `east` metres from 45° N, 7° E.
    fn at(north: f64, east: f64) -> [f64; 2] {
        [45.0 + north / M_PER_DEG, 7.0 + east / (M_PER_DEG * 45f64.to_radians().cos())]
    }

    #[test]
    fn joins_ways_in_any_order_and_direction() {
        // Three ways of a 3 km line heading north, out of order, the middle one pointing south.
        let a = vec![at(0.0, 0.0), at(500.0, 0.0), at(1000.0, 0.0)];
        let b = vec![at(2000.0, 0.0), at(1500.0, 0.0), at(1000.0, 0.0)];
        let c = vec![at(2000.0, 0.0), at(3000.0, 0.0)];
        let (line, gaps) = join(vec![c, a, b]);
        assert_eq!(gaps, 0);
        // End to end, no point repeated where ways meet.
        assert_eq!(line.len(), 6);
        let north = |p: [f64; 2]| (p[0] - 45.0) * M_PER_DEG;
        assert!(line.windows(2).all(|w| north(w[1]) > north(w[0])) || line.windows(2).all(|w| north(w[1]) < north(w[0])));
        // A way that doesn't meet the rest is joined across a counted gap.
        let (line, gaps) = join(vec![vec![at(0.0, 0.0), at(1000.0, 0.0)], vec![at(1300.0, 0.0), at(2000.0, 0.0)]]);
        assert_eq!((gaps, line.len()), (1, 4));
    }

    #[test]
    fn reads_routes_from_overpass() {
        let area = r#"{"elements":[
            {"type":"relation","id":7,"bounds":{"minlat":44.1,"minlon":8.2,"maxlat":44.2,"maxlon":8.3},"tags":{"route":"mtb","ref":"12","network":"lcn"}},
            {"type":"relation","id":5,"tags":{"route":"mtb","name":"Anello del Melogno","distance":"23,5 km"}}
        ]}"#;
        // Longest first: 23.5 km mapped, against a box about 14 km across.
        let routes = parse_area(Kind::Mtb, area).unwrap();
        assert_eq!(routes.iter().map(|r| r.id).collect::<Vec<_>>(), vec![5, 7]);
        assert_eq!(routes[0].distance, Some(23_500.0));
        assert_eq!((routes[1].name.as_str(), routes[1].reference.as_str()), ("MTB route 12", "12"));
        assert_eq!(routes[1].bounds, Some([44.1, 8.2, 44.2, 8.3]));

        let p = |n: f64| format!(r#"{{"lat":{},"lon":{}}}"#, at(n, 0.0)[0], at(n, 0.0)[1]);
        let route = format!(
            r#"{{"elements":[{{"type":"relation","id":5,"tags":{{"name":"Anello"}},"members":[
                {{"type":"node","role":"","lat":45.0,"lon":7.0}},
                {{"type":"way","role":"","geometry":[{},{}]}},
                {{"type":"way","role":"excursion","geometry":[{},{}]}},
                {{"type":"way","role":"forward","geometry":[{},{}]}}
            ]}}]}}"#,
            p(1000.0),
            p(0.0),
            p(5000.0),
            p(6000.0),
            p(1000.0),
            p(2000.0)
        );
        let joined = parse_route(Kind::Mtb, &route).unwrap();
        // The side trip is left out; the rest is one line 2 km long.
        assert_eq!((joined.name.as_str(), joined.gaps, joined.line.len(), joined.clipped), ("Anello", 0, 3, false));
        assert!(parse_route(Kind::Mtb, r#"{"elements":[{"type":"relation","id":1,"members":[]}]}"#).is_err());
        assert!(area_query(Kind::Mtb, [44.0, 8.0, 44.5, 8.5]).contains(r#"relation["type"="route"]["route"="mtb"](44.00000,8.00000,44.50000,8.50000)"#));
        assert!(route_query(5, None).contains("relation(5);out geom;"));
    }

    #[test]
    fn road_routes_are_bicycle_routes_fetched_for_the_area() {
        assert!(area_query(Kind::Road, [51.0, -2.5, 51.5, -2.0]).contains(r#"relation["type"="route"]["route"="bicycle"](51.00000,-2.50000,51.50000,-2.00000)"#));
        assert!(route_query(9, Some([51.0, -2.5, 51.5, -2.0])).contains("relation(9);out geom(51.00000,-2.50000,51.50000,-2.00000);"));
        let area = r#"{"elements":[{"type":"relation","id":3,"tags":{"route":"bicycle","ref":"4","network":"ncn"}}]}"#;
        assert_eq!(parse_area(Kind::Road, area).unwrap()[0].name, "Cycle route 4");
    }

    #[test]
    fn a_clipped_route_keeps_its_longest_stretch_in_the_area() {
        // A route clipped to the area: a way that leaves and comes back (nulls where it is outside),
        // a way wholly outside (no geometry), and a short piece far off. The longest run is 3 km.
        let p = |n: f64| format!(r#"{{"lat":{},"lon":{}}}"#, at(n, 0.0)[0], at(n, 0.0)[1]);
        let route = format!(
            r#"{{"elements":[{{"type":"relation","id":4,"tags":{{"name":"National Route 4"}},"members":[
                {{"type":"way","role":"","geometry":[{},{},null,null,{},{}]}},
                {{"type":"way","role":"","geometry":[{},{}]}},
                {{"type":"way","role":""}},
                {{"type":"way","role":"","geometry":[{},{}]}}
            ]}}]}}"#,
            p(0.0),
            p(1000.0),
            p(9000.0),
            p(9500.0),
            p(1000.0),
            p(3000.0),
            p(20000.0),
            p(20400.0)
        );
        let joined = parse_route(Kind::Road, &route).unwrap();
        assert!(joined.clipped);
        assert_eq!(joined.gaps, 0, "no jumps inside the stretch kept");
        let north = |q: [f64; 2]| (q[0] - 45.0) * M_PER_DEG;
        let span = joined.line.iter().map(|&q| north(q)).fold((f64::MAX, f64::MIN), |(lo, hi), n| (lo.min(n), hi.max(n)));
        assert!(span.0.abs() < 1.0 && (span.1 - 3000.0).abs() < 1.0, "kept {span:?}");
        // A route with nothing in the area says so.
        let outside = r#"{"elements":[{"type":"relation","id":4,"members":[{"type":"way","role":""}]}]}"#;
        assert_eq!(parse_route(Kind::Road, outside).unwrap_err(), "None of this route is in the area searched.");
    }

    #[test]
    fn writes_a_gpx_the_library_can_read() {
        let points: Vec<([f64; 2], Option<f64>)> = (0..=100).map(|i| (at(i as f64 * 20.0, 0.0), Some(100.0 + i as f64))).collect();
        let (name, raw) = parse_gpx(&to_gpx("Up & over", &points)).unwrap();
        assert_eq!(name, "Up & over");
        assert_eq!(raw.len(), 101);
        assert_eq!(raw[100].ele, Some(200.0));
        let flat: Vec<([f64; 2], Option<f64>)> = points.iter().map(|(p, _)| (*p, None)).collect();
        assert!(parse_gpx(&to_gpx("No heights", &flat)).unwrap().1.iter().all(|p| p.ele.is_none()));
    }
}

/// Terrain tiles for a hillside rising `rise` metres a metre to the east, 1000 m high under a
/// road along longitude 7°.
fn hillside(route: &Route, rise: f64) -> Dem {
    let (zoom, keys) = Dem::plan(route).unwrap();
    let mut dem = Dem::new(zoom);
    let world_px = TILE as f64 * 2f64.powi(zoom as i32);
    let metres_per_px = 2.0 * std::f64::consts::PI * 6_378_137.0 * route.lat0.to_radians().cos() / world_px;
    let road_px = (7.0 + 180.0) / 360.0 * world_px;
    for key in &keys {
        let mut px = vec![0u8; TILE * TILE * 3];
        for x in 0..TILE {
            let east = ((key.0 * TILE as i64 + x as i64) as f64 + 0.5 - road_px) * metres_per_px;
            let v = (1000.0 + rise * east + 32768.0) * 256.0;
            for y in 0..TILE {
                let o = (y * TILE + x) * 3;
                px[o..o + 3].copy_from_slice(&[(v / 65536.0) as u8, ((v / 256.0) as u32 % 256) as u8, (v as u32 % 256) as u8]);
            }
        }
        assert!(dem.insert_rgb(*key, &px, 3));
    }
    dem
}

/// The terrain mesh's heights along the grid row nearest `z`, from the chunks around `x`, as (x, height).
fn across(world: &World, x: f64, z: f64) -> (f64, Vec<(f64, f64)>) {
    let row = (z / (CHUNK / CELLS as f64)).round() * (CHUNK / CELLS as f64);
    let (cx, cz) = ((x / CHUNK).floor() as i32, (row / CHUNK).floor() as i32);
    let mut points: Vec<(f64, f64)> = [cx - 1, cx, cx + 1]
        .iter()
        .flat_map(|&c| world.chunk(c, cz).positions.chunks(3).map(|p| (p[0] as f64, p[1] as f64, p[2] as f64)).collect::<Vec<_>>())
        .filter(|p| (p.2 - row).abs() < 0.5)
        .map(|p| (p.0, p.1))
        .collect();
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    points.dedup_by(|a, b| a.0 == b.0);
    (row, points)
}

#[test]
fn hillside_roads_sit_in_cuttings_and_on_embankments() {
    // A road heading north across a hillside that rises 0.6 m a metre to the east (31°).
    let mut route = build_route("hillside", &straight(3000.0, |_| None)).unwrap();
    let first = hillside(&route, 0.6);
    let offset = align_dem(&mut route, &first);
    let (natural, dem) = (hillside(&route, 0.6), hillside(&route, 0.6));
    let route = Arc::new(route);
    let world = World::new(route.clone(), Some(dem), offset);
    let mid = route.n / 2;
    let (xr, zr, level) = (route.x[mid], route.z[mid], route.ele[mid] as f64 - 0.35);
    // The ground across the road, from the chunks either side of it, on the grid row nearest the middle.
    let (row, points) = across(&world, xr, zr);
    let across: Vec<(f64, f64)> = points.into_iter().map(|(x, g)| (x - xr, g)).collect();
    let hill = |d: f64| natural.height_at(&route, xr + d, row) + offset;
    // The shelf the road stands on is level, out to the edge of the cutting.
    for &(d, g) in across.iter().filter(|p| p.0 >= -5.0 && p.0 <= 10.0) {
        assert!((g - level).abs() < 1.0, "shelf at {d:.0} m: {g:.1} for a road at {level:.1}");
    }
    let between = |lo: f64, hi: f64, test: &dyn Fn(f64, f64) -> bool| across.iter().any(|&(d, g)| d > lo && d < hi && test(d, g));
    // Uphill, a cutting face: well above where a gentle blend would be, but still below the hillside.
    assert!(between(16.0, 40.0, &|d, g| g > level + 5.0 && g < hill(d) - 1.0), "no cutting: {across:?}");
    // Downhill, an embankment: well below the road, but above the slope below it.
    assert!(between(-20.0, -8.0, &|d, g| g < level - 1.5 && g > hill(d) + 1.0), "no embankment: {across:?}");
    // Nowhere does the ground dip below both, or rise above both.
    for &(d, g) in &across {
        assert!(g > level.min(hill(d)) - 1.5 && g < level.max(hill(d)) + 1.5, "at {d:.0} m: {g:.1} (road {level:.1}, hillside {:.1})", hill(d));
    }
    // Faces are at most a few metres high (more is blended away), and the ground is the hillside
    // again by the edge of the road's reach.
    assert!(across.iter().all(|&(d, g)| d.abs() > 30.0 || (g - level).abs() < 10.0), "too tall a face: {across:?}");
    for &(d, g) in across.iter().filter(|p| p.0.abs() >= 90.0 && p.0.abs() <= 120.0) {
        assert!((g - hill(d)).abs() < 1.5, "at {d:.0} m: {g:.1}, hillside {:.1}", hill(d));
    }
}

#[test]
fn settings_saved_before_themes_open_in_glass() {
    use velopopuli_core::types::{Settings, Theme};
    let old: Settings = serde_json::from_str(r#"{"units":"imperial"}"#).unwrap();
    assert_eq!(old.theme, Theme::Glass);
    let simple: Settings = serde_json::from_str(r#"{"theme":"simple"}"#).unwrap();
    assert_eq!(simple.theme, Theme::Simple);
}

#[test]
fn short_rides_ask_before_uploading_by_default() {
    use velopopuli_core::types::Settings;
    let old: Settings = serde_json::from_str(r#"{"autoUpload":["strava"]}"#).unwrap();
    assert_eq!(old.auto_upload_min_minutes, 15.0);
    let off: Settings = serde_json::from_str(r#"{"autoUploadMinMinutes":0}"#).unwrap();
    assert_eq!(off.auto_upload_min_minutes, 0.0);
}
