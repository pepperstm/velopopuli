//! Decoders/encoders for the standard Bluetooth cycling GATT profiles.
//! All multi-byte fields are little-endian.
//!
//! Every layout here comes from the Bluetooth SIG specs (Heart Rate, Cycling Power,
//! Cycling Speed and Cadence, Fitness Machine), or for the vendor services from the
//! formats other open-source apps use for them. The parsers skip fields they don't
//! use rather than stopping, because the flags decide which fields are present and
//! every later field's offset depends on the ones before it.

pub const SVC_FTMS: u16 = 0x1826;
pub const SVC_CYCLING_POWER: u16 = 0x1818;
pub const SVC_HEART_RATE: u16 = 0x180d;
pub const SVC_CSC: u16 = 0x1816;
pub const CHR_HEART_RATE: u16 = 0x2a37;
pub const CHR_CYCLING_POWER: u16 = 0x2a63;
pub const CHR_CSC: u16 = 0x2a5b;
pub const CHR_INDOOR_BIKE_DATA: u16 = 0x2ad2;
pub const CHR_FTMS_CONTROL_POINT: u16 = 0x2ad9;
/// Tacx trainers that predate FTMS tunnel ANT+ FE-C pages over a Nordic-UART-style service.
pub const SVC_TACX_FEC: u128 = 0x6e40fec1_b5a3_f393_e0a9_e50e24dcca9e;
pub const CHR_TACX_NOTIFY: u128 = 0x6e40fec2_b5a3_f393_e0a9_e50e24dcca9e;
pub const CHR_TACX_WRITE: u128 = 0x6e40fec3_b5a3_f393_e0a9_e50e24dcca9e;

fn u16_at(v: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*v.get(i)?, *v.get(i + 1)?]))
}

fn u32_at(v: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes([*v.get(i)?, *v.get(i + 1)?, *v.get(i + 2)?, *v.get(i + 3)?]))
}

/// Heart Rate Measurement (0x2A37). Spec: flag bit 0 says whether the value is 8 or 16 bits.
pub fn parse_heart_rate(v: &[u8]) -> Option<f64> {
    if v.first()? & 0x01 != 0 {
        u16_at(v, 1).map(f64::from)
    } else {
        v.get(1).map(|b| *b as f64)
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct CyclingPower {
    pub power: f64,
    /// (cumulative revolutions, event time in 1/1024 s)
    pub crank: Option<(u64, u64)>,
    /// (cumulative revolutions, event time in 1/2048 s)
    pub wheel: Option<(u64, u64)>,
}

/// Cycling Power Measurement (0x2A63).
pub fn parse_cycling_power(v: &[u8]) -> Option<CyclingPower> {
    let flags = u16_at(v, 0)?;
    // Spec: instantaneous power is signed (sint16), so it is read as i16. The hub clamps
    // negative values to 0.
    let mut out = CyclingPower { power: u16_at(v, 2)? as i16 as f64, ..Default::default() };
    let mut o = 4;
    if flags & 0x01 != 0 {
        o += 1; // pedal power balance
    }
    // Bits 1 and 3 only describe other fields (balance reference, torque source) and add no bytes.
    if flags & 0x04 != 0 {
        o += 2; // accumulated torque
    }
    if flags & 0x10 != 0 {
        out.wheel = Some((u32_at(v, o)? as u64, u16_at(v, o + 4)? as u64));
        o += 6;
    }
    if flags & 0x20 != 0 {
        // Unlike the other fields, a truncated crank field is dropped rather than failing the
        // whole packet, because the power before it is still good.
        if let (Some(revs), Some(time)) = (u16_at(v, o), u16_at(v, o + 2)) {
            out.crank = Some((revs as u64, time as u64));
        }
    }
    Some(out)
}

#[derive(Debug, Default, PartialEq)]
pub struct Csc {
    /// (cumulative revolutions, event time in 1/1024 s)
    pub wheel: Option<(u64, u64)>,
    pub crank: Option<(u64, u64)>,
}

/// Cycling Speed and Cadence Measurement (0x2A5B).
pub fn parse_csc(v: &[u8]) -> Option<Csc> {
    let flags = *v.first()?;
    let mut out = Csc::default();
    let mut o = 1;
    if flags & 0x01 != 0 {
        out.wheel = Some((u32_at(v, o)? as u64, u16_at(v, o + 4)? as u64));
        o += 6;
    }
    if flags & 0x02 != 0 {
        out.crank = Some((u16_at(v, o)? as u64, u16_at(v, o + 2)? as u64));
    }
    Some(out)
}

#[derive(Debug, Default, PartialEq)]
pub struct IndoorBikeData {
    /// m/s
    pub speed: Option<f64>,
    pub cadence: Option<f64>,
    pub power: Option<f64>,
    pub hr: Option<f64>,
}

/// FTMS Indoor Bike Data (0x2AD2). Fields are present or absent according to the flag bits.
pub fn parse_indoor_bike_data(v: &[u8]) -> Option<IndoorBikeData> {
    let flags = u16_at(v, 0)?;
    let mut out = IndoorBikeData::default();
    let mut o = 2;
    // Bit 0 is inverted: "more data" clear means instantaneous speed IS present.
    if flags & 0x0001 == 0 {
        out.speed = Some(u16_at(v, o)? as f64 * 0.01 / 3.6);
        o += 2;
    }
    if flags & 0x0002 != 0 {
        o += 2; // average speed
    }
    if flags & 0x0004 != 0 {
        out.cadence = Some(u16_at(v, o)? as f64 * 0.5);
        o += 2;
    }
    if flags & 0x0008 != 0 {
        o += 2; // average cadence
    }
    if flags & 0x0010 != 0 {
        o += 3; // total distance
    }
    if flags & 0x0020 != 0 {
        o += 2; // resistance level
    }
    if flags & 0x0040 != 0 {
        out.power = Some(u16_at(v, o)? as i16 as f64);
        o += 2;
    }
    if flags & 0x0080 != 0 {
        o += 2; // average power
    }
    if flags & 0x0100 != 0 {
        o += 5; // expended energy
    }
    if flags & 0x0200 != 0 {
        // 0 is read as "no heart rate", not 0 bpm.
        out.hr = v.get(o).filter(|hr| **hr > 0).map(|hr| *hr as f64);
    }
    Some(out)
}

/// FTMS control point op codes: Request Control (0x00) and Start or Resume (0x07). Spec: a client
/// must be granted control before the trainer accepts any other command. The app sends Start right
/// after and ignores its answer, because some trainers refuse it when already started.
pub const FTMS_REQUEST_CONTROL: [u8; 1] = [0x00];
pub const FTMS_START: [u8; 1] = [0x07];

/// FTMS control point: Set Target Power (ERG mode). Spec: sint16 watts. The 4000 W cap is a
/// judgement call well above any rider, so a bad target can't ask for something absurd.
pub fn ftms_target_power(watts: f64) -> [u8; 3] {
    let w = (watts.round().clamp(0.0, 4000.0) as i16).to_le_bytes();
    [0x05, w[0], w[1]]
}

/// FTMS control point: Set Indoor Bike Simulation Parameters (no wind).
/// Spec fields: wind speed sint16 in 0.001 m/s, grade sint16 in 0.01 %, Crr uint8 in 0.0001,
/// Cw uint8 in 0.01 kg/m. Wind speed is always 0: rides have no wind yet (live weather with wind
/// is on the `testing` branch), and air resistance goes in Cw. The uint8 fields clamp at 255.
/// Grade is capped at ±40 %, a judgement call: steeper than any rideable road and than trainers
/// can simulate, so it only stops nonsense values.
pub fn ftms_simulation(grade: f64, crr: f64, cw: f64) -> [u8; 7] {
    let g = ((grade * 10_000.0).round().clamp(-4000.0, 4000.0) as i16).to_le_bytes();
    [0x11, 0, 0, g[0], g[1], (crr * 10_000.0).round().clamp(0.0, 255.0) as u8, (cw * 100.0).round().clamp(0.0, 255.0) as u8]
}

/// Wahoo's own trainer control, inside the Cycling Power service. The KICKR SNAP and KICKRs
/// from before FTMS have only this. It answers by indication.
pub const CHR_WAHOO_CONTROL: u128 = 0xa026e005_0a7d_4ab3_97fa_f1500f9feb8b;
/// Lets the trainer be controlled; sent on connecting, and again if it keeps refusing commands.
pub const WAHOO_UNLOCK: [u8; 3] = [0x20, 0xee, 0xfc];

/// Wahoo: hold a target power (ERG mode).
pub fn wahoo_target_power(watts: f64) -> [u8; 3] {
    let w = (watts.round().clamp(0.0, 4000.0) as u16).to_le_bytes();
    [0x42, w[0], w[1]]
}

/// Wahoo: switch to simulation, with the total mass (kg), Crr and wind coefficient (kg/m).
pub fn wahoo_sim_mode(mass_kg: f64, crr: f64, cw: f64) -> [u8; 7] {
    let field = |v: f64, scale: f64| ((v * scale).round().clamp(0.0, 65535.0) as u16).to_le_bytes();
    let (m, r, w) = (field(mass_kg, 100.0), field(crr, 10_000.0), field(cw, 1000.0));
    [0x43, m[0], m[1], r[0], r[1], w[0], w[1]]
}

/// Wahoo: the simulated gradient (a fraction), where 0 to 65535 spans -100% to +100%.
pub fn wahoo_sim_grade(grade: f64) -> [u8; 3] {
    let g = (((grade.clamp(-1.0, 1.0) + 1.0) * 32768.0).round().min(65535.0) as u16).to_le_bytes();
    [0x46, g[0], g[1]]
}

/// The command a Wahoo trainer refused, if this reply is a refusal. Replies are
/// `[0x01, command, result, ...]`, with result 1 for done. The unlock doesn't count: a KICKR SNAP
/// (firmware 2.3.63) answers it with 2 and then obeys everything else.
pub fn wahoo_refused(v: &[u8]) -> Option<u8> {
    match *v {
        [0x01, op, result, ..] if result != 1 && op != WAHOO_UNLOCK[0] => Some(op),
        _ => None,
    }
}

/// Refusals in a row before the trainer is unlocked again. A single one usually means it was busy.
const WAHOO_UNLOCK_AFTER: u32 = 2;

/// Turns trainer commands into Wahoo packets. Simulation takes two (the set-up, then the
/// gradient) and these trainers are slow to accept writes, so only what changed is sent.
#[derive(Debug)]
pub struct WahooControl {
    mass_kg: f64,
    target: Option<[u8; 3]>,
    sim: Option<[u8; 7]>,
    grade: Option<[u8; 3]>,
    /// Commands refused since the trainer last accepted one.
    refusals: u32,
    unlock: bool,
}

impl Default for WahooControl {
    fn default() -> Self {
        // A typical rider and bike, until a ride says otherwise.
        Self { mass_kg: 85.0, target: None, sim: None, grade: None, refusals: 0, unlock: false }
    }
}

impl WahooControl {
    /// Forgets what the trainer was told, for a new connection. The rider's mass is kept.
    pub fn reset(&mut self) {
        *self = Self { mass_kg: self.mass_kg, ..Self::default() };
    }

    /// Forgets one command that didn't get through, so only that is sent again: repeating the
    /// simulation set-up along with a refused gradient could get the gradient refused every time.
    pub fn forget(&mut self, op: u8) {
        match op {
            0x20 => self.unlock = true,
            0x42 => self.target = None,
            0x43 => self.sim = None,
            0x46 => self.grade = None,
            _ => {}
        }
    }

    /// Takes in a reply from the trainer. For a refusal, returns the command and how many have
    /// been refused in a row.
    pub fn reply(&mut self, v: &[u8]) -> Option<(u8, u32)> {
        if let Some(op) = wahoo_refused(v) {
            self.forget(op);
            self.refusals += 1;
            // It may have lost its unlocked state without disconnecting.
            self.unlock |= self.refusals >= WAHOO_UNLOCK_AFTER;
            return Some((op, self.refusals));
        }
        if matches!(*v, [0x01, op, 1, ..] if op != WAHOO_UNLOCK[0]) {
            self.refusals = 0;
            self.unlock = false;
        }
        None
    }

    pub fn packets(&mut self, cmd: super::TrainerCommand) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        match cmd {
            // Goes out with the next simulation set-up: sending it now would end ERG mode.
            super::TrainerCommand::UserConfig { rider_kg, bike_kg } => self.mass_kg = rider_kg + bike_kg,
            super::TrainerCommand::TargetPower(w) => {
                let target = wahoo_target_power(w);
                (self.sim, self.grade) = (None, None);
                if self.target.replace(target) != Some(target) {
                    out.push(target.to_vec());
                }
            }
            super::TrainerCommand::Simulation { grade, crr, cw } => {
                let (sim, grade) = (wahoo_sim_mode(self.mass_kg, crr, cw), wahoo_sim_grade(grade));
                self.target = None;
                let new_sim = self.sim.replace(sim) != Some(sim);
                if new_sim {
                    out.push(sim.to_vec());
                }
                if self.grade.replace(grade) != Some(grade) || new_sim {
                    out.push(grade.to_vec());
                }
            }
        }
        if !out.is_empty() && std::mem::take(&mut self.unlock) {
            out.insert(0, WAHOO_UNLOCK.to_vec());
        }
        out
    }
}
