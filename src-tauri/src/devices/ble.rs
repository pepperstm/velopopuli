//! Bluetooth Low Energy sensors and trainers, using the operating system's
//! native stack (CoreBluetooth, WinRT, BlueZ) through btleplug.
//!
//! A device's life: the rider's search ([`Ble::scan_start`]) or the search for remembered
//! sensors ([`Ble::look_for_known`]) finds it; [`Radio::connect`] connects it, on Linux with the
//! scan paused; [`Link::open`] works out what it is from its services, subscribes, and takes
//! control of a trainer; then [`Link::run`] pumps notifications into the hub and commands out
//! to the trainer, and reconnects whenever the link drops, until the rider removes the device.
//!
//! Most of the time limits and retries here were added after riders' diagnostics logs showed
//! a device stalling or refusing a step (#70, #138, #142). Each one names its issue. The
//! intervals without one are judgement calls and safe to tune.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use btleplug::api::{bleuuid::uuid_from_u16, Central, CharPropFlags, Characteristic, Manager as _, Peripheral as _, ScanFilter, ValueNotification, WriteType};
use btleplug::platform::{Adapter, Manager, Peripheral};
use futures::stream::BoxStream;
use futures::StreamExt;
use serde::Serialize;
use tauri::Emitter;
use tokio::sync::{mpsc, watch, OnceCell};
use uuid::Uuid;
use velopopuli_core::devices::ant::{encode_message, msg};
use velopopuli_core::devices::ble::*;
use velopopuli_core::devices::obc::{self, Buttons, CHR_OBC_APP_INFO, CHR_OBC_BUTTONS, SVC_OBC};
use velopopuli_core::devices::profiles::{decode_fec, fec_pages};
use velopopuli_core::devices::{DeviceInfo, DeviceKind, DeviceStatus, Readings, RevCounter, TrainerCommand, Transport, WHEEL_CIRCUMFERENCE};

use super::{Devices, Handle};
use crate::{diag, now_ms};

#[derive(Serialize, Clone, PartialEq)]
pub struct Candidate {
    id: String,
    name: String,
}

#[derive(Default)]
pub struct Ble {
    adapter: OnceCell<Adapter>,
    /// The rider is searching for a device to add.
    scanning: Arc<AtomicBool>,
    /// The app is looking for remembered sensors to connect again.
    looking: Arc<AtomicBool>,
    /// Connections being made right now.
    connecting: Arc<AtomicUsize>,
}

/// What a connection attempt needs to know about the radio: the adapter, whether a search
/// still wants it scanning, and how many other connections are under way.
#[derive(Clone)]
struct Radio {
    adapter: Adapter,
    scanning: Arc<AtomicBool>,
    looking: Arc<AtomicBool>,
    connecting: Arc<AtomicUsize>,
}

impl Radio {
    /// Connects to a peripheral (see `open_link`). On Linux the radio is quiet while it does:
    /// the scan stops first and starts again once no connection is under way, if a search
    /// still wants it.
    async fn connect(&self, devices: Arc<Devices>, peripheral: Peripheral, peripheral_id: &str) -> Result<(), String> {
        self.connecting.fetch_add(1, Ordering::SeqCst);
        if QUIET_TO_CONNECT {
            let _ = self.adapter.stop_scan().await;
            diag::event("ble", format!("scan paused to connect id={peripheral_id}"));
        }
        let result = open_link(devices, peripheral, peripheral_id).await;
        let still = self.connecting.fetch_sub(1, Ordering::SeqCst) - 1;
        if QUIET_TO_CONNECT && still == 0 && (self.scanning.load(Ordering::SeqCst) || self.looking.load(Ordering::SeqCst)) {
            let _ = self.adapter.start_scan(ScanFilter::default()).await;
            diag::event("ble", "scan resumed");
        }
        result
    }
}

/// How many times to connect and look before giving up on a discovery that comes back short.
const DISCOVERY_TRIES: u32 = 3;

/// Why a discovery looks short of what the device offers, or None when it looks whole.
/// `services` lists each service with its characteristics. An empty trainer or power service
/// only counts when nothing else gave the trainer or power it would have.
fn incomplete(services: &[(Uuid, Vec<Uuid>)], expect: Option<DeviceKind>) -> Option<&'static str> {
    let has = |svc: Uuid, chr: Uuid| services.iter().any(|(s, c)| *s == svc && c.contains(&chr));
    let empty = |svc: Uuid| services.iter().any(|(s, c)| *s == svc && c.is_empty());
    let (ftms, tacx, cp) = (uuid_from_u16(SVC_FTMS), Uuid::from_u128(SVC_TACX_FEC), uuid_from_u16(SVC_CYCLING_POWER));
    // A trainer on Wahoo's own control (a KICKR SNAP, #146) has its controls in the power service.
    let trainer = has(ftms, uuid_from_u16(CHR_INDOOR_BIKE_DATA)) || has(tacx, Uuid::from_u128(CHR_TACX_NOTIFY)) || has(cp, Uuid::from_u128(CHR_WAHOO_CONTROL));
    let power = trainer || has(cp, uuid_from_u16(CHR_CYCLING_POWER));
    if !trainer && (empty(ftms) || empty(tacx)) {
        return Some("its trainer controls came back empty");
    }
    if !power && empty(cp) {
        return Some("its power service came back empty");
    }
    match expect {
        Some(DeviceKind::Trainer) if !trainer => Some("it no longer offers the trainer controls it had last time"),
        Some(DeviceKind::Power) if !power => Some("it no longer sends the power it did last time"),
        _ => None,
    }
}

/// How much a kind of device does, so a remembered kind only ever moves up.
fn rank(kind: DeviceKind) -> u8 {
    match kind {
        DeviceKind::Trainer => 3,
        DeviceKind::Power => 2,
        _ => 1,
    }
}

/// How long to look for remembered sensors after launch: long enough to wake them.
/// Judgement call (#79): long enough to switch a trainer on and start pedalling after opening
/// the app, short enough not to keep the radio scanning for the whole session.
const LOOK_FOR: Duration = Duration::from_secs(180);
/// How soon to try a remembered sensor again after a failed attempt. Judgement call: longer
/// than one whole connection attempt usually takes, so attempts don't pile up.
const RETRY_AFTER: Duration = Duration::from_secs(15);
/// BlueZ often aborts a connection made while the radio is scanning
/// ("le-connection-abort-by-local", "Service discovery timed out"), so on Linux the scan is
/// stopped first. CoreBluetooth and WinRT connect fine while scanning.
const QUIET_TO_CONNECT: bool = cfg!(target_os = "linux");

/// What a device must advertise to be listed: a cycling sensor, or an OpenBikeControl controller.
fn sensor_services() -> [Uuid; 6] {
    [uuid_from_u16(SVC_FTMS), uuid_from_u16(SVC_CYCLING_POWER), uuid_from_u16(SVC_HEART_RATE), uuid_from_u16(SVC_CSC), Uuid::from_u128(SVC_TACX_FEC), Uuid::from_u128(SVC_OBC)]
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// How long one connection may take, including a second try when the device stops answering
/// and looking again when a discovery comes back short.
/// Was 25 s; raised to 40 s in #139 to leave room for the retry.
const OPEN_TIMEOUT: Duration = Duration::from_secs(40);
/// How long finding a device's services may take before the link counts as stuck.
const DISCOVER_TIMEOUT: Duration = Duration::from_secs(10);
/// How long each step of setting a device up (a subscription, a write) may take before the
/// link counts as stuck. They take well under a second when the device answers.
const STEP_TIMEOUT: Duration = Duration::from_secs(5);
/// How many times to connect to a device that stops answering part-way through.
/// Observed: in #138 and #142, connecting a second time by hand worked, so one retry is enough.
const OPEN_TRIES: u32 = 2;

/// A step the device never answered, named for the log and the message shown.
struct Stalled(&'static str);

enum OpenError {
    Stalled(&'static str),
    /// The device turned a request down part-way through; it usually accepts it the next time
    /// (a KICKR CORE on Linux answered a subscription with ATT error 0x0e once, #142).
    Refused(String),
    Failed(String),
}

impl From<Stalled> for OpenError {
    fn from(s: Stalled) -> Self {
        OpenError::Stalled(s.0)
    }
}

impl From<String> for OpenError {
    fn from(e: String) -> Self {
        OpenError::Failed(e)
    }
}

impl From<&str> for OpenError {
    fn from(e: &str) -> Self {
        OpenError::Failed(e.into())
    }
}

/// Runs one Bluetooth step with a time limit. The operating system waits for ever on a device
/// that has stopped answering (seen with an Elite Direto X on macOS, #138), so give up on it.
async fn step<T>(limit: Duration, what: &'static str, fut: impl std::future::Future<Output = Result<T, btleplug::Error>>) -> Result<Result<T, btleplug::Error>, Stalled> {
    tokio::time::timeout(limit, fut).await.map_err(|_| Stalled(what))
}

impl Ble {
    async fn radio(&self) -> Result<Radio, String> {
        Ok(Radio { adapter: self.adapter().await?.clone(), scanning: self.scanning.clone(), looking: self.looking.clone(), connecting: self.connecting.clone() })
    }

    async fn adapter(&self) -> Result<&Adapter, String> {
        self.adapter
            .get_or_try_init(|| async {
                let manager = Manager::new().await.map_err(err)?;
                let adapter = manager.adapters().await.map_err(err)?.into_iter().next().ok_or_else(|| "No Bluetooth adapter found on this computer.".to_string());
                match &adapter {
                    Ok(a) => diag::event("ble", format!("adapter {}", a.adapter_info().await.unwrap_or_default())),
                    Err(e) => diag::event("ble", format!("adapter error: {e}")),
                }
                adapter
            })
            .await
    }

    /// Starts scanning and streams the cycling sensors found to the UI as `ble:candidates`.
    pub async fn scan_start(&self, devices: Arc<Devices>) -> Result<(), String> {
        let adapter = self.adapter().await?.clone();
        // No service filter at the radio level: platforms disagree on whether several
        // services mean "any" or "all". Advertised services are matched below instead.
        if let Err(e) = adapter.start_scan(ScanFilter::default()).await {
            diag::event("ble", format!("scan start failed: {e}"));
            return Err(format!("Could not start a Bluetooth scan: {e}. Is Bluetooth switched on and allowed for this app?"));
        }
        diag::event("ble", "scan started");
        if self.scanning.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        let (scanning, looking) = (self.scanning.clone(), self.looking.clone());
        tauri::async_runtime::spawn(async move {
            let wanted = sensor_services();
            let mut sent: Vec<Candidate> = Vec::new();
            let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
            while scanning.load(Ordering::SeqCst) {
                let mut found = Vec::new();
                for p in adapter.peripherals().await.unwrap_or_default() {
                    let Ok(Some(props)) = p.properties().await else { continue };
                    // Everything heard once per scan, cycling sensor or not: shows what the radio could see.
                    if seen.insert(p.id().to_string()) {
                        let services: Vec<String> = props.services.iter().map(short_uuid).collect();
                        diag::event(
                            "ble",
                            format!(
                                "heard id={} name={:?} rssi={} services=[{}]",
                                p.id(),
                                props.local_name.clone().unwrap_or_default(),
                                props.rssi.map_or("-".into(), |r| r.to_string()),
                                services.join(",")
                            ),
                        );
                    }
                    if !props.services.iter().any(|s| wanted.contains(s)) || devices.contains(&format!("ble:{}", p.id())) {
                        continue;
                    }
                    found.push(Candidate { id: p.id().to_string(), name: props.local_name.unwrap_or_default() });
                }
                if found != sent {
                    let _ = devices.app().emit("ble:candidates", &found);
                    sent = found;
                }
                // Judgement call: often enough that a sensor appears in the list almost as it
                // wakes, rarely enough not to busy the OS's Bluetooth stack.
                tokio::time::sleep(Duration::from_millis(600)).await;
            }
            // Leave the radio on while remembered sensors are still being looked for.
            if !looking.load(Ordering::SeqCst) {
                let _ = adapter.stop_scan().await;
            }
            diag::event("ble", "scan stopped");
        });
        Ok(())
    }

    /// Looks for the remembered sensors for a few minutes and connects each one as it is heard.
    /// Does nothing when none are missing or a search is already running.
    pub async fn look_for_known(&self, devices: Arc<Devices>) -> Result<(), String> {
        let missing = |devices: &Devices| devices.remembered().ble.into_iter().filter(|k| !devices.contains(&format!("ble:{}", k.id))).collect::<Vec<_>>();
        if missing(&devices).is_empty() || self.looking.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        let radio = match self.radio().await {
            Ok(r) => r,
            Err(e) => {
                self.looking.store(false, Ordering::SeqCst);
                return Err(e);
            }
        };
        let adapter = radio.adapter.clone();
        if let Err(e) = adapter.start_scan(ScanFilter::default()).await {
            self.looking.store(false, Ordering::SeqCst);
            diag::event("ble", format!("scan for remembered sensors failed: {e}"));
            return Err(format!("Could not start a Bluetooth scan: {e}"));
        }
        diag::event("ble", "looking for remembered sensors");
        let (scanning, looking) = (self.scanning.clone(), self.looking.clone());
        tauri::async_runtime::spawn(async move {
            let until = tokio::time::Instant::now() + LOOK_FOR;
            let mut tried: std::collections::HashMap<String, tokio::time::Instant> = std::collections::HashMap::new();
            loop {
                let pending = missing(&devices);
                devices.set_looking_for(pending.clone());
                if pending.is_empty() || tokio::time::Instant::now() > until {
                    break;
                }
                for p in adapter.peripherals().await.unwrap_or_default() {
                    let pid = p.id().to_string();
                    if !pending.iter().any(|k| k.id == pid) || tried.get(&pid).is_some_and(|t| t.elapsed() < RETRY_AFTER) {
                        continue;
                    }
                    tried.insert(pid.clone(), tokio::time::Instant::now());
                    diag::event("ble", format!("heard remembered sensor id={pid}, connecting"));
                    let (radio, devices) = (radio.clone(), devices.clone());
                    tauri::async_runtime::spawn(async move {
                        if let Err(e) = radio.connect(devices, p, &pid).await {
                            diag::event("ble", format!("remembered sensor id={pid}: {e}"));
                        }
                    });
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            devices.set_looking_for(Vec::new());
            looking.store(false, Ordering::SeqCst);
            if !scanning.load(Ordering::SeqCst) && radio.connecting.load(Ordering::SeqCst) == 0 {
                let _ = adapter.stop_scan().await;
            }
            diag::event("ble", "stopped looking for remembered sensors");
        });
        Ok(())
    }

    pub fn scan_stop(&self) {
        self.scanning.store(false, Ordering::SeqCst);
    }

    /// Connects to a scanned peripheral and keeps it connected until it is removed.
    pub async fn connect(&self, devices: Arc<Devices>, peripheral_id: &str) -> Result<(), String> {
        let radio = self.radio().await?;
        let peripheral = radio.adapter.peripherals().await.map_err(err)?.into_iter().find(|p| p.id().to_string() == peripheral_id).ok_or("That sensor is no longer in range.")?;
        radio.connect(devices, peripheral, peripheral_id).await
    }
}

/// Connects to a peripheral, remembers it once the first connection works, and keeps it
/// connected until it is removed.
async fn open_link(devices: Arc<Devices>, peripheral: Peripheral, peripheral_id: &str) -> Result<(), String> {
    let name = peripheral.properties().await.ok().flatten().and_then(|p| p.local_name).filter(|n| !n.is_empty()).unwrap_or_else(|| "Bluetooth sensor".into());
    let id = format!("ble:{peripheral_id}");
    diag::event("dev", format!("dev={id} name={name:?} connecting"));

    let (control_tx, control_rx) = mpsc::unbounded_channel::<TrainerCommand>();
    let (stop_tx, stop_rx) = watch::channel(false);
    // Listed straight away as "connecting" so the rider sees something happen. The kind is a
    // placeholder until `open_once` has seen the services; it is set there.
    let info = DeviceInfo { id: id.clone(), name, transport: Transport::Ble, kind: DeviceKind::Hr, status: DeviceStatus::Connecting, controllable: false, readings: Readings::default() };
    let handle = Handle {
        control: Some(Box::new(move |cmd| {
            let _ = control_tx.send(cmd);
        })),
        stop: Box::new(move || {
            let _ = stop_tx.send(true);
        }),
    };
    if !devices.add(info, handle) {
        // Already listed: another connection to it is under way or done.
        return Ok(());
    }

    let expect = devices.remembered().kind_of(peripheral_id);
    let mut link = Link { peripheral, devices: devices.clone(), id: id.clone(), control_rx, stop_rx, expect, wahoo: WahooControl::default() };
    let failed = match tokio::time::timeout(OPEN_TIMEOUT, link.open()).await {
        Ok(Ok(session)) => Ok(session),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(format!("Timed out connecting to the sensor after {} s.", OPEN_TIMEOUT.as_secs())),
    };
    let first = match failed {
        Ok(session) => session,
        Err(e) => {
            diag::event("dev", format!("dev={id} first connection failed: {e}"));
            devices.remove(&id);
            devices.set_problem(peripheral_id, Some(e.clone()));
            let _ = link.peripheral.disconnect().await;
            return Err(e);
        }
    };
    devices.set_problem(peripheral_id, None);
    // Remembered only once a connection has worked, so a device that was never usable isn't
    // looked for at every launch.
    let name = devices.snapshot().devices.into_iter().find(|d| d.id == id).map(|d| d.name).unwrap_or_default();
    if let Some(kind) = link.expect {
        devices.change_remembered(|r| r.add_ble(peripheral_id, &name, kind));
    }
    tauri::async_runtime::spawn(link.run(first));
    Ok(())
}

/// What a connected peripheral offers, resolved once per connection.
struct Session {
    notifications: BoxStream<'static, ValueNotification>,
    /// Where trainer commands are written, and in which dialect.
    control: Option<(Characteristic, Dialect)>,
    crank: RevCounter,
    wheel: RevCounter,
    power_wheel: RevCounter,
    buttons: Buttons,
}

#[derive(Clone, Copy, PartialEq)]
enum Dialect {
    Ftms,
    TacxFec,
    Wahoo,
}

/// How long a Wahoo trainer is left alone between writes.
const WAHOO_PAUSE: Duration = Duration::from_millis(100);
/// Refusals in a row before the log says that the trainer can't be controlled.
const WAHOO_REFUSALS: u32 = 5;

/// Writes to a Wahoo trainer, which refuses a write while it is still busy with the last one.
async fn write_retrying(p: &Peripheral, ch: &Characteristic, packet: &[u8], write_type: WriteType) -> btleplug::Result<()> {
    let mut tries = 1;
    loop {
        match p.write(ch, packet, write_type).await {
            Err(_) if tries < 4 => tokio::time::sleep(WAHOO_PAUSE).await,
            done => return done,
        }
        tries += 1;
    }
}

struct Link {
    peripheral: Peripheral,
    devices: Arc<Devices>,
    id: String,
    control_rx: mpsc::UnboundedReceiver<TrainerCommand>,
    stop_rx: watch::Receiver<bool>,
    /// What the device was when it last connected. A trainer that comes back offering less is
    /// tried again rather than set up as a lesser sensor.
    expect: Option<DeviceKind>,
    /// What a trainer on Wahoo's own control was last told.
    wahoo: WahooControl,
}

impl Link {
    /// Connects, discovers what the device is, and subscribes to its measurements. A device that
    /// stops answering or turns a subscription down part-way is disconnected and tried once more:
    /// a trainer still holding on to a connection from moments before usually answers the second time.
    /// The 1.5 s pause before that try is a judgement call (#139): a moment for the device to let
    /// go of the connection that just failed.
    async fn open(&mut self) -> Result<Session, String> {
        let mut tries = 1;
        loop {
            let last = tries == OPEN_TRIES;
            match self.open_once(last).await {
                Ok(session) => return Ok(session),
                Err(OpenError::Failed(e)) => return Err(e),
                Err(OpenError::Refused(e)) => {
                    diag::event("ble", format!("dev={} {e} ({tries} of {OPEN_TRIES})", self.id));
                    let _ = self.peripheral.disconnect().await;
                    if last {
                        return Err(e);
                    }
                    tokio::time::sleep(Duration::from_millis(1500)).await;
                    tries += 1;
                }
                Err(OpenError::Stalled(what)) => {
                    diag::event("ble", format!("dev={} stopped answering while {what} ({tries} of {OPEN_TRIES})", self.id));
                    let _ = self.peripheral.disconnect().await;
                    if last {
                        return Err(format!("The sensor stopped answering while {what}. Turn it off and on again, then try again."));
                    }
                    tokio::time::sleep(Duration::from_millis(1500)).await;
                    tries += 1;
                }
            }
        }
    }

    /// One try at [`Link::open`]. On the `last` try, a trainer whose controls stop answering is
    /// kept for its measurements rather than lost altogether.
    async fn open_once(&mut self, last: bool) -> Result<Session, OpenError> {
        let p = &self.peripheral;
        let id = self.id.clone();
        let started = std::time::Instant::now();
        if !p.is_connected().await.unwrap_or(false) {
            p.connect().await.map_err(|e| format!("Could not connect: {e}"))?;
        }
        diag::event("ble", format!("dev={id} link up after {} ms", started.elapsed().as_millis()));
        // Windows sometimes hands back a trainer's services with nothing in them, most often
        // while another app on the computer is connected to it. Connect again and look again.
        let mut tries = 1;
        let chars = loop {
            step(DISCOVER_TIMEOUT, "finding its services", p.discover_services()).await?.map_err(err)?;
            let mut found = Vec::new();
            for s in p.services() {
                let list: Vec<String> = s.characteristics.iter().map(|c| format!("{}({})", short_uuid(&c.uuid), props(c.properties))).collect();
                diag::event("ble", format!("dev={id} service {} chars=[{}]", short_uuid(&s.uuid), list.join(" ")));
                found.push((s.uuid, s.characteristics.iter().map(|c| c.uuid).collect::<Vec<_>>()));
            }
            let Some(why) = incomplete(&found, self.expect) else { break p.characteristics() };
            if tries >= DISCOVERY_TRIES {
                return Err(format!("The sensor connected, but {why}. Another app on this computer may be connected to it: close other cycling apps, then try again.").into());
            }
            diag::event("ble", format!("dev={id} {why}; connecting again ({tries} of {DISCOVERY_TRIES})"));
            let _ = p.disconnect().await;
            tokio::time::sleep(Duration::from_millis(1500)).await;
            p.connect().await.map_err(|e| format!("Could not connect: {e}"))?;
            tries += 1;
        };
        let find = |service: Uuid, characteristic: Uuid| chars.iter().find(|c| c.service_uuid == service && c.uuid == characteristic).cloned();

        let ibd = find(uuid_from_u16(SVC_FTMS), uuid_from_u16(CHR_INDOOR_BIKE_DATA));
        let ftms_cp = find(uuid_from_u16(SVC_FTMS), uuid_from_u16(CHR_FTMS_CONTROL_POINT));
        let tacx_rx = find(Uuid::from_u128(SVC_TACX_FEC), Uuid::from_u128(CHR_TACX_NOTIFY));
        let tacx_tx = find(Uuid::from_u128(SVC_TACX_FEC), Uuid::from_u128(CHR_TACX_WRITE));
        let power = find(uuid_from_u16(SVC_CYCLING_POWER), uuid_from_u16(CHR_CYCLING_POWER));
        let wahoo_cp = find(uuid_from_u16(SVC_CYCLING_POWER), Uuid::from_u128(CHR_WAHOO_CONTROL));
        let hr = find(uuid_from_u16(SVC_HEART_RATE), uuid_from_u16(CHR_HEART_RATE));
        let csc = find(uuid_from_u16(SVC_CSC), uuid_from_u16(CHR_CSC));
        let obc_buttons = find(Uuid::from_u128(SVC_OBC), Uuid::from_u128(CHR_OBC_BUTTONS));
        let obc_app_info = find(Uuid::from_u128(SVC_OBC), Uuid::from_u128(CHR_OBC_APP_INFO));

        // Tacx's FE-C tunnel is only used when the trainer has no standard FTMS service.
        let tacx_rx = if ibd.is_some() { None } else { tacx_rx };
        // Likewise Wahoo's own control, which newer KICKRs offer next to FTMS.
        let wahoo_cp = if ibd.is_some() || tacx_rx.is_some() { None } else { wahoo_cp };
        // A device offering several services is listed as the most capable thing it is: a
        // trainer with power and heart rate is a trainer. Its other readings are still used.
        // With Wahoo's control it counts as a power meter until that control is set up, below.
        let mut kind = if ibd.is_some() || tacx_rx.is_some() {
            DeviceKind::Trainer
        } else if power.is_some() || wahoo_cp.is_some() {
            DeviceKind::Power
        } else if hr.is_some() {
            DeviceKind::Hr
        } else if csc.is_some() {
            DeviceKind::Cadence
        } else if obc_buttons.is_some() {
            // Buttons on a trainer or sensor are used too; only a device with nothing else is a controller.
            DeviceKind::Controller
        } else {
            return Err("This device has no cycling sensors.".into());
        };
        diag::event(
            "ble",
            format!(
                "dev={id} kind={kind:?} using ftms={} tacx_fec={} wahoo={} power={} hr={} csc={} obc={}",
                ibd.is_some(),
                tacx_rx.is_some(),
                wahoo_cp.is_some(),
                power.is_some(),
                hr.is_some(),
                csc.is_some(),
                obc_buttons.is_some()
            ),
        );
        // Every measurement the device offers is subscribed, not only the one its kind suggests:
        // the hub picks the best source for each metric across all devices.
        for c in [&ibd, &tacx_rx, &power, &hr, &csc].into_iter().flatten() {
            if let Err(e) = step(STEP_TIMEOUT, "subscribing to its measurements", p.subscribe(c)).await? {
                diag::event("ble", format!("dev={id} subscribe chr={} failed: {e}", short_uuid(&c.uuid)));
                return Err(OpenError::Refused(format!("Could not subscribe to measurements: {e}")));
            }
        }

        let mut control = None;
        if let (Some(cp), true) = (&ftms_cp, ibd.is_some()) {
            // The control point answers by indication; it must be subscribed before any write.
            let ready = async {
                if let Err(e) = step(STEP_TIMEOUT, "subscribing to the trainer controls", p.subscribe(cp)).await? {
                    return Ok(Err(e));
                }
                if let Err(e) = step(STEP_TIMEOUT, "asking for control of the trainer", p.write(cp, &FTMS_REQUEST_CONTROL, WriteType::WithResponse)).await? {
                    return Ok(Err(e));
                }
                // Some trainers reject "start" when already started; that is fine.
                let _ = step(STEP_TIMEOUT, "starting the trainer", p.write(cp, &FTMS_START, WriteType::WithResponse)).await?;
                Ok::<_, Stalled>(Ok(()))
            };
            match ready.await {
                Ok(Ok(())) => control = Some((cp.clone(), Dialect::Ftms)),
                // Read-only FTMS (some spin bikes): still useful as a power/cadence source.
                Ok(Err(e)) => diag::event("ble", format!("dev={id} FTMS control failed: {e}")),
                Err(Stalled(what)) if last => diag::event("ble", format!("dev={id} stopped answering while {what}; using it for measurements only")),
                Err(stalled) => return Err(stalled.into()),
            }
        } else if let (Some(tx), true) = (&tacx_tx, tacx_rx.is_some()) {
            // The tunnel needs no set-up: pages written to it go straight to the trainer.
            control = Some((tx.clone(), Dialect::TacxFec));
        } else if let Some(cp) = &wahoo_cp {
            self.wahoo.reset();
            // It answers by indication too, so subscribe before any write.
            let ready = async {
                if let Err(e) = step(STEP_TIMEOUT, "subscribing to the trainer controls", p.subscribe(cp)).await? {
                    return Ok(Err(e));
                }
                step(STEP_TIMEOUT, "asking for control of the trainer", write_retrying(p, cp, &WAHOO_UNLOCK, WriteType::WithResponse)).await
            };
            match ready.await {
                Ok(Ok(())) => {
                    control = Some((cp.clone(), Dialect::Wahoo));
                    kind = DeviceKind::Trainer;
                }
                Ok(Err(e)) => diag::event("ble", format!("dev={id} Wahoo control failed: {e}")),
                Err(Stalled(what)) if last => diag::event("ble", format!("dev={id} stopped answering while {what}; using it for measurements only")),
                Err(stalled) => return Err(stalled.into()),
            }
        }

        // Remembered once control is set up: a trainer on Wahoo's own control only becomes one there.
        if self.expect.is_none_or(|e| rank(kind) >= rank(e)) {
            self.expect = Some(kind);
        }

        // A trainer or sensor whose buttons fail is still worth keeping for its measurements.
        let obc_buttons = match &obc_buttons {
            Some(c) => match step(STEP_TIMEOUT, "subscribing to its buttons", p.subscribe(c)).await {
                Ok(Ok(())) => obc_buttons,
                Err(stalled) if kind == DeviceKind::Controller => return Err(stalled.into()),
                Ok(Err(e)) if kind == DeviceKind::Controller => return Err(format!("Could not subscribe to the buttons: {e}").into()),
                Ok(Err(e)) => {
                    diag::event("ble", format!("dev={id} subscribe chr={} failed: {e}", short_uuid(&c.uuid)));
                    None
                }
                Err(Stalled(what)) => {
                    diag::event("ble", format!("dev={id} stopped answering while {what}; carrying on without them"));
                    None
                }
            },
            None => None,
        };
        // OpenBikeControl: tell the controller which app this is and which buttons it uses.
        if let (Some(c), true) = (&obc_app_info, obc_buttons.is_some()) {
            let info = obc::app_info("velopopuli", crate::VERSION);
            let write_type = if c.properties.contains(CharPropFlags::WRITE) { WriteType::WithResponse } else { WriteType::WithoutResponse };
            match step(STEP_TIMEOUT, "telling the controller about the app", p.write(c, &info, write_type)).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => diag::event("ble", format!("dev={id} OpenBikeControl app info failed: {e}")),
                Err(Stalled(what)) => diag::event("ble", format!("dev={id} stopped answering while {what}; carrying on")),
            }
        }

        let notifications = p.notifications().await.map_err(err)?;
        let controllable = control.is_some();
        diag::event(
            "ble",
            format!(
                "dev={id} ready in {} ms, control={}",
                started.elapsed().as_millis(),
                match &control {
                    Some((c, Dialect::Ftms)) => format!("ftms via {}", short_uuid(&c.uuid)),
                    Some((c, Dialect::TacxFec)) => format!("tacx-fec via {}", short_uuid(&c.uuid)),
                    Some((c, Dialect::Wahoo)) => format!("wahoo via {}", short_uuid(&c.uuid)),
                    None => "none".into(),
                }
            ),
        );
        self.devices.update(&self.id, |d| {
            d.kind = kind;
            d.controllable = controllable;
            d.status = DeviceStatus::Connected;
        });
        // Spec: crank revolutions are 16 bits and wheel revolutions 32 bits in both profiles;
        // event times tick at 1/1024 s, except the Cycling Power wheel time at 1/2048 s.
        Ok(Session {
            notifications,
            control,
            crank: RevCounter::new(65536, 1024.0),
            wheel: RevCounter::new(1 << 32, 1024.0),
            power_wheel: RevCounter::new(1 << 32, 2048.0),
            buttons: Buttons::default(),
        })
    }

    /// Pumps one connection until it drops, then keeps reconnecting until the device is removed.
    async fn run(mut self, first: Session) {
        let mut session = Some(first);
        loop {
            if let Some(s) = session.take() {
                if self.pump(s).await {
                    break;
                }
            }
            self.devices.set_status(&self.id, DeviceStatus::Searching);
            // Sensors drop out when they sleep or the trainer power-cycles; retry until removed.
            // The 3 s pause is a judgement call: soon enough that a short dropout mid-ride is
            // barely noticed, long enough not to hammer a device that is switched off.
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(3)) => {}
                _ = self.stop_rx.changed() => break,
            }
            diag::event("ble", format!("dev={} reconnecting", self.id));
            match tokio::time::timeout(OPEN_TIMEOUT, self.open()).await {
                Ok(Ok(s)) => session = Some(s),
                Ok(Err(e)) => {
                    diag::event("dev", format!("dev={} reconnect failed: {e}", self.id));
                    let _ = self.peripheral.disconnect().await;
                }
                Err(_) => {
                    diag::event("dev", format!("dev={} reconnect failed: timed out after {} s", self.id, OPEN_TIMEOUT.as_secs()));
                    let _ = self.peripheral.disconnect().await;
                }
            }
        }
        let _ = self.peripheral.disconnect().await;
    }

    /// Returns true when the device was removed by the user, false when the link dropped.
    async fn pump(&mut self, mut s: Session) -> bool {
        // Judgement call: a dropout is noticed within 2 s, and the check is cheap.
        let mut liveness = tokio::time::interval(Duration::from_secs(2));
        loop {
            tokio::select! {
                _ = self.stop_rx.changed() => return true,
                n = s.notifications.next() => match n {
                    Some(n) => self.on_notification(&mut s, n),
                    None => {
                        diag::event("ble", format!("dev={} dropped: notification stream ended", self.id));
                        return false;
                    }
                },
                cmd = self.control_rx.recv() => {
                    let Some(cmd) = cmd else { return true };
                    // If commands arrive faster than the link carries them, only the
                    // newest of each kind is worth sending.
                    let mut batch = vec![cmd];
                    while let Ok(next) = self.control_rx.try_recv() {
                        batch.retain(|c| std::mem::discriminant(c) != std::mem::discriminant(&next));
                        batch.push(next);
                    }
                    for cmd in batch {
                        self.write(&s.control, cmd).await;
                    }
                }
                // Not every platform ends the notification stream on disconnect.
                _ = liveness.tick() => {
                    if !self.peripheral.is_connected().await.unwrap_or(false) {
                        diag::event("ble", format!("dev={} dropped: link reported disconnected", self.id));
                        return false;
                    }
                }
            }
        }
    }

    async fn write(&mut self, control: &Option<(Characteristic, Dialect)>, cmd: TrainerCommand) {
        let Some((ch, dialect)) = control else { return };
        let write_type = if ch.properties.contains(CharPropFlags::WRITE) { WriteType::WithResponse } else { WriteType::WithoutResponse };
        let packets: Vec<Vec<u8>> = match (dialect, cmd) {
            (Dialect::Ftms, TrainerCommand::Simulation { grade, crr, cw }) => vec![ftms_simulation(grade, crr, cw).to_vec()],
            (Dialect::Ftms, TrainerCommand::TargetPower(w)) => vec![ftms_target_power(w).to_vec()],
            (Dialect::Ftms, TrainerCommand::UserConfig { .. }) => vec![],
            // Each FE-C page travels as a whole ANT "acknowledged data" message on channel 5.
            // Channel 5 came with the first version and has worked with Tacx's tunnel since;
            // there's no record of it being checked against Tacx's documentation.
            (Dialect::TacxFec, cmd) => fec_pages(cmd).into_iter().map(|page| encode_message(msg::ACKNOWLEDGED_DATA, &[&[5u8][..], &page[..]].concat())).collect(),
            (Dialect::Wahoo, cmd) => self.wahoo.packets(cmd),
        };
        for (i, packet) in packets.iter().enumerate() {
            if *dialect == Dialect::Wahoo && i > 0 {
                tokio::time::sleep(WAHOO_PAUSE).await;
            }
            // An unanswered write would hold up the measurements too, so it gets a time limit.
            let sent = match dialect {
                Dialect::Wahoo => step(STEP_TIMEOUT, "sending a command", write_retrying(&self.peripheral, ch, packet, write_type)).await,
                _ => step(STEP_TIMEOUT, "sending a command", self.peripheral.write(ch, packet, write_type)).await,
            };
            let delivered = matches!(sent, Ok(Ok(())));
            match sent {
                Ok(Ok(())) => diag::raw("ble:tx", format!("dev={} chr={} cmd={cmd:?} hex={}", self.id, short_uuid(&ch.uuid), diag::hex(packet))),
                Ok(Err(e)) => diag::event("ble:tx", format!("dev={} chr={} cmd={cmd:?} hex={} failed: {e}", self.id, short_uuid(&ch.uuid), diag::hex(packet))),
                Err(_) => diag::event("ble:tx", format!("dev={} chr={} cmd={cmd:?} hex={} failed: no answer after {} s", self.id, short_uuid(&ch.uuid), diag::hex(packet), STEP_TIMEOUT.as_secs())),
            }
            if *dialect == Dialect::Wahoo && !delivered {
                // Neither this packet nor the ones after it got through: send them again next time.
                for unsent in &packets[i..] {
                    self.wahoo.forget(unsent[0]);
                }
                break;
            }
        }
    }

    fn on_notification(&mut self, s: &mut Session, n: ValueNotification) {
        let v = &n.value;
        let now = now_ms();
        let readings = if n.uuid == uuid_from_u16(CHR_INDOOR_BIKE_DATA) {
            parse_indoor_bike_data(v).map(|m| Readings { power: m.power, cadence: m.cadence, hr: m.hr, wheel_speed: m.speed })
        } else if n.uuid == uuid_from_u16(CHR_CYCLING_POWER) {
            parse_cycling_power(v).map(|m| Readings {
                power: Some(m.power),
                cadence: m.crank.map(|(revs, time)| s.crank.update(revs, time, now)),
                wheel_speed: m.wheel.map(|(revs, time)| s.power_wheel.update(revs, time, now) / 60.0 * WHEEL_CIRCUMFERENCE),
                hr: None,
            })
        } else if n.uuid == uuid_from_u16(CHR_HEART_RATE) {
            parse_heart_rate(v).map(|hr| Readings { hr: Some(hr), ..Default::default() })
        } else if n.uuid == uuid_from_u16(CHR_CSC) {
            parse_csc(v).map(|m| Readings {
                cadence: m.crank.map(|(revs, time)| s.crank.update(revs, time, now)),
                wheel_speed: m.wheel.map(|(revs, time)| s.wheel.update(revs, time, now) / 60.0 * WHEEL_CIRCUMFERENCE),
                ..Default::default()
            })
        } else if n.uuid == Uuid::from_u128(CHR_TACX_NOTIFY) {
            // Payload is a whole ANT message: SYNC, len, id, channel, 8-byte page, checksum.
            // Only the page is used; anything shorter or not starting with SYNC is ignored.
            (v.len() >= 12 && v[0] == 0xa4).then(|| <[u8; 8]>::try_from(&v[4..12]).ok()).flatten().and_then(|page| decode_fec(&page))
        } else if n.uuid == Uuid::from_u128(CHR_WAHOO_CONTROL) {
            if let Some((op, in_a_row)) = self.wahoo.reply(v) {
                diag::event("ble", format!("dev={} refused Wahoo command {op:02x}: {}", self.id, diag::hex(v)));
                if in_a_row == WAHOO_REFUSALS {
                    diag::event("ble", format!("dev={} has refused {in_a_row} Wahoo commands in a row, even after unlocking it again: resistance isn't being controlled", self.id));
                }
            }
            None
        } else if n.uuid == Uuid::from_u128(CHR_OBC_BUTTONS) {
            // Presses are tracked outside a ride too, so a button held when one starts doesn't count as a press.
            let ctx = self.devices.controller_context();
            if let Some(action) = s.buttons.update(v, ctx.unwrap_or_default()).filter(|_| ctx.is_some()) {
                self.devices.controller_action(&self.id, action);
            }
            None
        } else {
            None
        };
        if diag::detailed() {
            diag::raw("ble:rx", format!("dev={} chr={} hex={} {}", self.id, short_uuid(&n.uuid), diag::hex(v), readings.as_ref().map_or_else(|| "undecoded".to_string(), diag::readings)));
        }
        if let Some(r) = readings {
            self.devices.report(&self.id, r);
        }
    }
}

/// `0000180d-0000-1000-8000-00805f9b34fb` → `180d`; Tacx's `6e40fec2-…` → `fec2`; others in full.
fn short_uuid(u: &Uuid) -> String {
    let s = u.to_string();
    let standard = s.starts_with("0000") && s.ends_with("-0000-1000-8000-00805f9b34fb");
    let tacx = s.starts_with("6e40") && s.ends_with("-b5a3-f393-e0a9-e50e24dcca9e");
    if standard || tacx {
        s[4..8].to_string()
    } else {
        s
    }
}

/// Characteristic properties as letters: r(ead) w(rite) W(rite without response) n(otify) i(ndicate).
fn props(p: CharPropFlags) -> String {
    [(CharPropFlags::READ, 'r'), (CharPropFlags::WRITE, 'w'), (CharPropFlags::WRITE_WITHOUT_RESPONSE, 'W'), (CharPropFlags::NOTIFY, 'n'), (CharPropFlags::INDICATE, 'i')]
        .iter()
        .filter(|(f, _)| p.contains(*f))
        .map(|(_, c)| *c)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_the_device_never_answers_is_given_up_on() {
        tauri::async_runtime::block_on(async {
            let stuck = step(Duration::from_millis(50), "asking for control of the trainer", std::future::pending::<Result<(), btleplug::Error>>()).await;
            assert!(matches!(stuck, Err(Stalled("asking for control of the trainer"))));
            let answered = step(Duration::from_millis(50), "starting the trainer", async { Ok::<_, btleplug::Error>(7) }).await;
            assert!(matches!(answered, Ok(Ok(7))));
        });
    }

    fn svc(id: u16, chars: &[u16]) -> (Uuid, Vec<Uuid>) {
        (uuid_from_u16(id), chars.iter().map(|&c| uuid_from_u16(c)).collect())
    }

    #[test]
    fn a_trainer_whose_services_come_back_empty_is_tried_again() {
        // #127: Windows gave the KICKR's power and FTMS services no characteristics, leaving only heart rate.
        let short = [svc(SVC_CYCLING_POWER, &[]), svc(SVC_FTMS, &[]), svc(SVC_HEART_RATE, &[CHR_HEART_RATE])];
        assert!(incomplete(&short, None).is_some());
        let whole = [svc(SVC_CYCLING_POWER, &[CHR_CYCLING_POWER]), svc(SVC_FTMS, &[CHR_INDOOR_BIKE_DATA, CHR_FTMS_CONTROL_POINT]), svc(SVC_HEART_RATE, &[CHR_HEART_RATE])];
        assert_eq!(incomplete(&whole, None), None);
        assert_eq!(incomplete(&whole, Some(DeviceKind::Trainer)), None);
    }

    #[test]
    fn an_empty_extra_service_does_not_matter_when_the_trainer_is_there() {
        let services = [svc(SVC_CYCLING_POWER, &[]), svc(SVC_FTMS, &[CHR_INDOOR_BIKE_DATA, CHR_FTMS_CONTROL_POINT])];
        assert_eq!(incomplete(&services, Some(DeviceKind::Trainer)), None);
    }

    #[test]
    fn a_remembered_wahoo_trainer_is_whole_with_its_own_controls() {
        // A KICKR SNAP (#146) is a trainer only through Wahoo's characteristic in the power service.
        let wahoo = (uuid_from_u16(SVC_CYCLING_POWER), vec![uuid_from_u16(CHR_CYCLING_POWER), Uuid::from_u128(CHR_WAHOO_CONTROL)]);
        assert_eq!(incomplete(&[wahoo], Some(DeviceKind::Trainer)), None);
        let controls_missing = [svc(SVC_CYCLING_POWER, &[CHR_CYCLING_POWER])];
        assert!(incomplete(&controls_missing, Some(DeviceKind::Trainer)).is_some());
    }

    #[test]
    fn a_remembered_trainer_does_not_come_back_as_a_lesser_sensor() {
        let hr_only = [svc(SVC_HEART_RATE, &[CHR_HEART_RATE])];
        assert!(incomplete(&hr_only, Some(DeviceKind::Trainer)).is_some());
        assert!(incomplete(&hr_only, Some(DeviceKind::Power)).is_some());
        assert_eq!(incomplete(&hr_only, Some(DeviceKind::Hr)), None);
        assert_eq!(incomplete(&hr_only, None), None);
        assert!(rank(DeviceKind::Trainer) > rank(DeviceKind::Power) && rank(DeviceKind::Power) > rank(DeviceKind::Hr));
    }
}
