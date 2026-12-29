//! The VeloPopuli app: a Tauri 2 shell around `velopopuli_core`. Rust decides, the page draws:
//! everything that computes, or talks to hardware or the network, is in this crate or the core,
//! and the page (`web/`) only shows what it is told and sends back what the rider pressed.
//!
//! Where things are: `commands` is every call the page can make, each a thin adapter;
//! `session` runs a ride; `devices` connects trainers and sensors; `mapdata`, `terrain`, `geo`
//! and `photos` fetch and cache what the world is built from; `connectors` are the services a
//! ride is uploaded to; `store` and `secrets` keep data and credentials; `diag` keeps the logs
//! riders send in reports; `native` is the optional Metal renderer on macOS. The developer pages
//! (docs/developers) explain each in full.

// No console window alongside the app on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

/// The version riders see in reports: the release tag CI builds from (0.4.0-rc.1, say), or the
/// crate version for any other build. Installers can't carry a suffix like -rc.1, so it's kept here.
pub const VERSION: &str = match option_env!("VP_RELEASE_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

mod checkpoint;
mod commands;
mod connectors;
mod devices;
mod diag;
mod extras;
mod geo;
mod group;
mod issues;
mod library;
mod mapdata;
mod native;
mod overlay;
mod photos;
mod secrets;
mod session;
mod smart;
mod snapshot;
mod store;
mod terrain;
mod webgl;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::Manager;

use devices::ant::Ant;
use devices::ble::Ble;
use devices::sim::DemoRider;
use devices::Devices;
use session::Session;
use store::Store;

/// Unix time in milliseconds.
pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub struct AppState {
    pub store: Store,
    pub devices: Arc<Devices>,
    pub ble: Ble,
    pub ant: Ant,
    pub demo: Arc<DemoRider>,
    pub session: Mutex<Option<Arc<Session>>>,
    /// The native renderer, while a ride uses it.
    pub native: Mutex<Option<native::Native>>,
    /// The ordinary window, while the ride is shown as a floating overlay.
    pub overlay: Mutex<Option<overlay::Normal>>,
    pub http: reqwest::Client,
    /// Held while the ride list is read, changed and written back by an upload, so two connectors
    /// finishing at once don't overwrite each other's record.
    pub rides_lock: Mutex<()>,
}

impl AppState {
    pub fn current_session(&self) -> Result<Arc<Session>, String> {
        self.session.lock().unwrap().clone().ok_or_else(|| "No ride in progress.".to_string())
    }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            // VP_DATA_DIR redirects all storage, for tests and portable installs.
            let data_dir = match std::env::var_os("VP_DATA_DIR") {
                Some(dir) => PathBuf::from(dir),
                None => app.path().app_data_dir()?,
            };
            diag::init(&data_dir);
            let store = Store::new(data_dir);
            diag::set_detailed(store.get::<velopopuli_core::types::Settings>("settings").unwrap_or_default().diagnostics);
            let default_hook = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                diag::event("panic", info.to_string());
                default_hook(info);
            }));
            let http = reqwest::Client::builder().user_agent("VeloPopuli/0.2 (open-source indoor cycling app)").connect_timeout(std::time::Duration::from_secs(8)).build()?;
            app.manage(AppState {
                store,
                devices: Arc::new(Devices::new(app.handle().clone())),
                ble: Ble::default(),
                ant: Ant::default(),
                demo: Arc::new(DemoRider::default()),
                session: Mutex::new(None),
                native: Mutex::new(None),
                overlay: Mutex::new(None),
                http,
                rides_lock: Mutex::new(()),
            });
            // Some older macOS web views keep WebGL 2 switched off (#93); the 3D view needs it.
            if let Some(window) = app.get_webview_window("main") {
                webgl::ensure_webgl2(&window);
            }
            // Reconnect the sensors from last time: the ANT+ stick if it was on, and the
            // Bluetooth sensors connected before, as they wake up.
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let state = handle.state::<AppState>();
                let remembered = state.devices.remembered();
                if remembered.ant {
                    state.ant.start(state.devices.clone());
                }
                if let Err(e) = state.ble.look_for_known(state.devices.clone()).await {
                    diag::event("ble", format!("could not look for remembered sensors: {e}"));
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::kv_get,
            commands::kv_set,
            commands::diag_report,
            commands::diag_open_folder,
            commands::diag_issue,
            commands::kv_del,
            commands::routes_import_dialog,
            commands::routes_import_text,
            commands::demo_meta,
            commands::tracks_meta,
            commands::badges,
            commands::choose_dir,
            commands::reveal_file,
            commands::open_external,
            commands::devices_list,
            commands::devices_look_for_known,
            commands::device_forget,
            commands::ble_scan_start,
            commands::ble_scan_stop,
            commands::ble_connect,
            commands::ant_start,
            commands::ant_stop,
            commands::demo_add,
            commands::demo_nudge,
            commands::device_remove,
            commands::ride_start,
            commands::ride_route_data,
            commands::ride_road_mesh,
            commands::ride_structures,
            commands::ride_barriers,
            commands::tree_models,
            commands::terrain_chunk,
            commands::terrain_far,
            commands::ride_toggle_pause,
            commands::ride_update_settings,
            commands::ride_intensity,
            commands::ride_skip_step,
            commands::ride_lap,
            commands::connector_planned_workouts,
            commands::workout_import_connector,
            commands::ride_checkpoint,
            commands::ride_checkpoint_save,
            commands::ride_checkpoint_discard,
            commands::ride_shift,
            commands::gears_preview,
            commands::segments_fetch,
            commands::route_is_loop,
            commands::segments_list,
            commands::workouts_list,
            commands::workouts_import_dialog,
            commands::workout_import_text,
            commands::workout_delete,
            commands::ghosts_list,
            commands::ghost_import_file,
            commands::ghost_import_connector,
            commands::ghost_delete,
            commands::fitness_overview,
            commands::group_fetch_route,
            commands::smart_set_token,
            commands::smart_test,
            commands::geo_search,
            commands::geo_plan,
            commands::geo_round_trip,
            commands::geo_classics,
            commands::geo_waymarked_routes,
            commands::geo_waymarked_route,
            commands::weather_now,
            commands::ride_photos,
            commands::photo_image,
            commands::native_start,
            commands::native_stop,
            commands::native_camera,
            commands::native_look,
            commands::native_capture,
            commands::native_saving,
            commands::native_available,
            commands::native_pause,
            commands::overlay_set,
            commands::ride_finish,
            commands::ride_abort,
            commands::connectors_list,
            commands::connector_status,
            commands::connector_configure,
            commands::connector_connect,
            commands::connector_disconnect,
            commands::connector_upload,
            commands::connector_rides,
            commands::connector_routes,
            commands::connector_route,
            commands::connector_ride_list,
            commands::route_import_connector,
            commands::smoke_config,
            commands::smoke_done,
            commands::smoke_frame,
            commands::log,
        ])
        .run(tauri::generate_context!())
        .expect("error while running VeloPopuli");
}
