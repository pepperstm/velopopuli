//! Road-speed model: what a given power does on a given gradient.
//!
//! The usual model of cycling power (gravity, rolling resistance, air drag, drivetrain loss)
//! integrated one step at a time. It decides the rider's speed on screen and in the recording;
//! the trainer only feels the road through the gradient it is sent (`crate::ride`,
//! `crate::gearing`), so this model and the trainer's own never have to agree exactly.

#[derive(Debug, Clone, Copy)]
pub struct PhysicsParams {
    /// Rider + bike, kg.
    pub mass: f64,
    pub crr: f64,
    /// Drag area, m².
    pub cda: f64,
    /// Top speed cap in m/s — stands in for braking on descents, since corners aren't modelled.
    pub max_speed: f64,
}

/// Standard gravity, m/s².
const G: f64 = 9.80665;
/// Share of the rider's power that reaches the wheel. Judgement call: a figure often used for a
/// clean chain drive; power meters and trainers measure at different points, so it's approximate.
const DRIVETRAIN_EFFICIENCY: f64 = 0.975;
/// Wheels add rotational inertia roughly equal to their rim mass again.
/// Judgement call (kg): it only affects how quickly speed changes, never the speed reached.
const ROTATING_MASS: f64 = 1.4;

/// Air density falls with altitude; riding at 2000 m is noticeably faster for the same power.
/// 1.225 kg/m³ is the standard atmosphere at sea level; 8500 m is the usual scale height for the
/// exponential approximation, close enough below the highest passes.
pub fn air_density(elevation: f64) -> f64 {
    1.225 * (-elevation.max(0.0) / 8500.0).exp()
}

/// Advances road speed (m/s) by `dt` seconds for a given pedalling power and gradient.
///
/// The pedalling force is power over speed, which has no limit at a standstill. Each step takes it at the
/// new speed rather than the old one: `m (v' - v) / h = P η / v' - resist`, a quadratic with one positive
/// root. That stays finite from a standstill, adds the energy the power puts in, and settles exactly where
/// the power meets the resistance, however slow that is, so a rider can always crawl up a steep climb (#92).
pub fn step_speed(mut v: f64, power: f64, grade: f64, elevation: f64, p: &PhysicsParams, dt: f64) -> f64 {
    let rho = air_density(elevation);
    // `grade` is rise over run, so the slope's sine and cosine come from it like this.
    let cos = 1.0 / (1.0 + grade * grade).sqrt();
    let sin = grade * cos;
    let m = p.mass + ROTATING_MASS;
    let drive = power.max(0.0) * DRIVETRAIN_EFFICIENCY;
    let mut remaining = dt;
    while remaining > 1e-9 {
        // Steps of at most 0.1 s (a judgement call), so a long `dt` stays accurate.
        let h = remaining.min(0.1);
        remaining -= h;
        // Gravity and rolling act on the real mass; `m` (with the wheels' inertia) only sets how
        // fast the speed changes.
        let resist = p.mass * G * (sin + p.crr * cos) + 0.5 * rho * p.cda * v * v;
        let b = m * v - resist * h;
        v = ((b + (b * b + 4.0 * m * drive * h).sqrt()) / (2.0 * m)).clamp(0.0, p.max_speed);
    }
    v
}

/// Aerodynamic coefficient in kg/m, the form trainers expect for simulation mode.
pub fn wind_coefficient(cda: f64, elevation: f64) -> f64 {
    0.5 * air_density(elevation) * cda
}
