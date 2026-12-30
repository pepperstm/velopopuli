//! How each country paints its roads, and so which texture the route's tarmac gets at each
//! sample (`World::road`). The country is looked up along the route (`country.rs`), so a ride
//! over a border changes paint where it crosses.
//!
//! Source for every rule: Wikipedia's "Road surface marking" (read 30 December 2026), quoted at
//! each family below. Countries it doesn't cover keep white lines, which it gives as the European
//! norm ("In most European countries, white is used to separate traffic directions") and which is
//! what the app drew everywhere before. Only colours and where they go come from the source;
//! line widths, dash lengths and the texture's look are the app's own.

use super::country::{country_at, Country};
use super::surface::{DOUBLE_YELLOW, ONEWAY_AMERICAS, ONEWAY_AMERICAS_RIGHT, ONEWAY_SHOULDER, ONEWAY_SHOULDER_RIGHT, SOLID_YELLOW, YELLOW, YELLOW_SHOULDERS};
use crate::gpx::Route;

/// A country's way of painting a main road.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    /// White lines throughout.
    White,
    /// Yellow down the middle of a two-way road; with `median`, also along a divided road's
    /// carriageway on the side next to the median.
    YellowCentre { median: bool },
    /// White down the middle where overtaking is allowed, solid yellow where it isn't.
    YellowNoPassing,
    /// White down the middle, yellow along the shoulders (the outer edges).
    YellowShoulders,
}

/// The paint for a country, or `White` for none (out at sea).
pub fn paint_of(country: Option<&Country>) -> Paint {
    let Some(c) = country else { return Paint::White };
    match c.code() {
        // "Chile usually uses white lines only, except when snowy conditions are possible";
        // "Venezuela uses white lines" (marked citation needed). The snowy exception isn't drawn.
        "CL" | "VE" => Paint::White,
        // "Argentina and Uruguay have intermittent white lines separating traffic when
        // overtaking is permitted from both directions", solid yellow where it is prohibited.
        // "Finland uses yellow lines for no passing and white when passing is allowed."
        // Japan: "Yellow indicates no passing is allowed." New Zealand "follows the convention
        // of a solid yellow line to indicate no passing on roads with two-way traffic".
        // Philippines: "yellow lines used on no-overtaking lines".
        "AR" | "UY" | "FI" | "JP" | "NZ" | "PH" => Paint::YellowNoPassing,
        // Ireland: "the centre-line is usually white while the shoulder line is usually yellow".
        // Israel: "yellow lines are used to mark the shoulder of the road".
        "IE" | "IL" => Paint::YellowShoulders,
        // Norway: "yellow lines are used to separate traffic moving in opposite directions" and
        // "On motorways, the left shoulder is a yellow line, like in the US." The US: yellow
        // centre lines since 1971, and "yellow for left edge lines on divided highways".
        // Canada: "a yellow line appears on the left shoulder" of one-way roads.
        "US" | "CA" | "NO" => Paint::YellowCentre { median: true },
        // South Korea: "The yellow line is the centre line". Nothing is said of divided roads.
        "KR" => Paint::YellowCentre { median: false },
        // "Almost all countries in North and South America have solid and intermittent yellow
        // lines separating traffic directions." The median edge isn't mentioned for them, but
        // the app drew it yellow there from the start (#99), as in the US.
        _ if c.in_americas() => Paint::YellowCentre { median: true },
        _ => Paint::White,
    }
}

/// The country is looked up every this many metres along the route. Judgement call: a border
/// crossing moves by at most this much, and a 200 km ride costs 800 lookups.
const PAINT_EVERY_M: f64 = 250.0;

/// The paint at each route sample, from the country there.
pub fn paint_along(route: &Route) -> Vec<Paint> {
    let every = ((PAINT_EVERY_M / route.step) as usize).max(1);
    let mut out = Vec::with_capacity(route.n);
    let mut paint = Paint::White;
    for i in 0..route.n {
        if i % every == 0 {
            paint = paint_of(country_at(route.lat[i], route.lon[i]));
        }
        out.push(paint);
    }
    out
}

/// Overtaking counts as unsafe where the road turns more than `NO_PASSING_TURN` radians within
/// `NO_PASSING_REACH_M` either way. Judgement calls: real no-passing zones are set by sight
/// distance (bends and crests), which the app can't see; a bend sharp enough to hide what's
/// coming is the part it can. Crests aren't counted.
const NO_PASSING_REACH_M: f64 = 100.0;
const NO_PASSING_TURN: f64 = 0.35;

/// Whether overtaking would be marked as banned at each sample (`NO_PASSING_TURN`).
pub fn no_passing(route: &Route) -> Vec<bool> {
    let k = ((NO_PASSING_REACH_M / route.step) as usize).max(1);
    let n = route.n;
    let heading = |i: usize| {
        let (a, b) = (i.saturating_sub(1), (i + 1).min(n - 1));
        (route.z[b] - route.z[a]).atan2(route.x[b] - route.x[a])
    };
    (0..n)
        .map(|i| {
            let (a, b) = (i.saturating_sub(k), (i + k).min(n - 1));
            // The most the road turns between any sample in the window and the ones either end.
            let turn = |from: usize, to: usize| {
                let d = heading(to) - heading(from);
                d.sin().atan2(d.cos()).abs()
            };
            turn(a, i) > NO_PASSING_TURN || turn(i, b) > NO_PASSING_TURN || turn(a, b) > NO_PASSING_TURN
        })
        .collect()
}

/// The texture for a main road (`Surface::Asphalt`) with this paint, or `None` to keep the
/// plain white one. `median` is the side of the other carriageway when the route is one side of
/// a divided road (`1.0` the rider's right, `-1.0` the left); `rural` for a two-way road out of
/// town; `no_passing` from `no_passing`.
pub fn look(paint: Paint, median: Option<f64>, rural: bool, no_passing: bool) -> Option<u8> {
    match (paint, median) {
        (Paint::White, _) => None,
        // The texture's right edge is the rider's left.
        (Paint::YellowCentre { median: true }, Some(side)) => Some(if side > 0.0 { ONEWAY_AMERICAS_RIGHT } else { ONEWAY_AMERICAS }),
        (Paint::YellowCentre { .. }, Some(_)) => None,
        // A double line in the country, a broken one in town (#99).
        (Paint::YellowCentre { .. }, None) => Some(if rural { DOUBLE_YELLOW } else { YELLOW }),
        (Paint::YellowNoPassing, None) if no_passing => Some(SOLID_YELLOW),
        (Paint::YellowNoPassing, _) => None,
        // The shoulder is the outer edge, away from the median.
        (Paint::YellowShoulders, Some(side)) => Some(if side > 0.0 { ONEWAY_SHOULDER_RIGHT } else { ONEWAY_SHOULDER }),
        (Paint::YellowShoulders, None) => Some(YELLOW_SHOULDERS),
    }
}
