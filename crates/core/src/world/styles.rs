//! What buildings look like where they are: wall and roof colours, and roof shapes.
//!
//! What the map says comes first: `building:colour`, `roof:colour`, `building:material`,
//! `roof:material` and `roof:shape`, where a mapper has added them. For everything else the
//! building takes the style of its region (`Style::at`, from the country, `country.rs`).
//!
//! The regional palettes are judgement calls: colours picked by eye as typical of ordinary
//! streets in each region, not from a survey. Only the Nordic red has a written source (below).
//! They are meant to make a place read as itself at riding speed, and are safe to tune; the
//! default (`TEMPERATE`) is what every building was drawn with before, and Europe outside the
//! regions named here keeps it unchanged.

use serde::{Deserialize, Serialize};

use super::country::{country_at, Continent};

/// The tags a building's look is decided by, as mapped. Kept as text so the cache holds what the
/// map says and the meaning can change without fetching again.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Tags {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub building: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roof_shape: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roof_colour: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall_colour: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall_material: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roof_material: Option<String>,
}

impl Tags {
    pub fn is_empty(&self) -> bool {
        *self == Tags::default()
    }

    pub fn from_osm(tags: &std::collections::HashMap<String, String>) -> Tags {
        let get = |k: &str| tags.get(k).map(|v| v.trim().to_ascii_lowercase()).filter(|v| !v.is_empty());
        Tags {
            // "yes" says nothing about the kind.
            building: get("building").filter(|v| v != "yes"),
            roof_shape: get("roof:shape"),
            roof_colour: get("roof:colour").or_else(|| get("roof:color")),
            wall_colour: get("building:colour").or_else(|| get("building:color")),
            wall_material: get("building:material"),
            roof_material: get("roof:material"),
        }
    }
}

/// A roof's shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Roof {
    Flat,
    /// Two slopes meeting at a ridge, with a triangular gable wall at each end.
    Gabled,
    /// Four slopes: two up to a ridge along the long sides, one up from each short side.
    Hipped,
    /// Slopes from every wall up to one point.
    Pyramidal,
}

/// A region's way with buildings, for what the map doesn't say.
#[derive(Debug, PartialEq)]
pub struct Style {
    pub name: &'static str,
    /// Wall colours (sRGB), one picked per building.
    pub walls: &'static [[f64; 3]],
    /// Pitched-roof colours (sRGB).
    pub roofs: &'static [[f64; 3]],
    /// A flat roof's colour; `None` keeps the old rule (grey on big buildings, else from `roofs`).
    pub flat_roof: Option<[f64; 3]>,
    /// The share of small simple houses (which would get a pitched roof) with a flat one…
    pub flat: f64,
    /// …and of the pitched ones, the share that are hipped rather than gabled.
    pub hipped: f64,
}

// The palettes: all judgement calls (see the module comment).

/// What every building was drawn with before regions: Europe north of the Mediterranean, and
/// anywhere not named below.
pub const TEMPERATE: Style = Style {
    name: "temperate",
    walls: &[[0.86, 0.82, 0.74], [0.80, 0.74, 0.66], [0.90, 0.88, 0.84], [0.74, 0.70, 0.66], [0.84, 0.76, 0.62], [0.70, 0.62, 0.56]],
    roofs: &[[0.55, 0.27, 0.20], [0.36, 0.36, 0.40], [0.45, 0.33, 0.28]],
    flat_roof: None,
    flat: 0.0,
    hipped: 0.0,
};

/// Britain and Ireland: red and buff brick, white render, grey stone; slate and red tile.
const BRITISH: Style = Style {
    name: "british",
    walls: &[[0.62, 0.34, 0.26], [0.70, 0.42, 0.32], [0.82, 0.72, 0.56], [0.90, 0.89, 0.85], [0.66, 0.64, 0.60], [0.56, 0.30, 0.24]],
    roofs: &[[0.30, 0.31, 0.35], [0.50, 0.26, 0.20], [0.36, 0.34, 0.34]],
    flat_roof: None,
    flat: 0.0,
    hipped: 0.2,
};

/// The Nordic countries: painted timber in Falu red (Wikipedia, "Falu red": "well known for its
/// use on wooden cottages and barns" in Sweden, Finland and Norway), ochre yellow and white;
/// dark roofs.
const NORDIC: Style = Style {
    name: "nordic",
    walls: &[[0.52, 0.17, 0.13], [0.55, 0.19, 0.14], [0.86, 0.70, 0.38], [0.92, 0.91, 0.88], [0.80, 0.80, 0.78], [0.42, 0.33, 0.26]],
    roofs: &[[0.18, 0.18, 0.20], [0.26, 0.26, 0.28], [0.52, 0.24, 0.18]],
    flat_roof: None,
    flat: 0.0,
    hipped: 0.1,
};

/// The Mediterranean: whitewash, cream, ochre and pale rose; terracotta tile.
const MEDITERRANEAN: Style = Style {
    name: "mediterranean",
    walls: &[[0.94, 0.93, 0.89], [0.92, 0.86, 0.72], [0.86, 0.70, 0.46], [0.88, 0.74, 0.66], [0.84, 0.78, 0.64]],
    roofs: &[[0.70, 0.36, 0.22], [0.64, 0.32, 0.20], [0.74, 0.44, 0.28]],
    flat_roof: Some([0.80, 0.76, 0.70]),
    flat: 0.15,
    hipped: 0.3,
};

/// North Africa and the Middle East: sand, stone and white; flat roofs.
const ARID: Style = Style {
    name: "arid",
    walls: &[[0.86, 0.78, 0.62], [0.82, 0.72, 0.56], [0.92, 0.90, 0.84], [0.78, 0.66, 0.50], [0.88, 0.82, 0.70]],
    roofs: &[[0.66, 0.40, 0.28], [0.60, 0.58, 0.54]],
    flat_roof: Some([0.80, 0.75, 0.66]),
    flat: 0.9,
    hipped: 0.3,
};

/// The US and Canada: pale siding and red brick; asphalt shingle.
const NORTH_AMERICAN: Style = Style {
    name: "north american",
    walls: &[[0.92, 0.91, 0.88], [0.78, 0.78, 0.76], [0.84, 0.78, 0.66], [0.70, 0.76, 0.82], [0.88, 0.84, 0.66], [0.60, 0.32, 0.26]],
    roofs: &[[0.26, 0.26, 0.27], [0.36, 0.32, 0.30], [0.20, 0.20, 0.21]],
    flat_roof: None,
    flat: 0.0,
    hipped: 0.25,
};

/// Latin America and the Caribbean: brightly painted render and bare concrete; flat concrete
/// roofs, terracotta tile and corrugated metal.
const LATIN: Style = Style {
    name: "latin",
    walls: &[[0.94, 0.80, 0.42], [0.92, 0.62, 0.52], [0.62, 0.78, 0.86], [0.94, 0.93, 0.89], [0.66, 0.84, 0.70], [0.68, 0.67, 0.64]],
    roofs: &[[0.68, 0.36, 0.22], [0.60, 0.60, 0.60], [0.62, 0.38, 0.26]],
    flat_roof: Some([0.66, 0.65, 0.62]),
    flat: 0.5,
    hipped: 0.3,
};

/// Africa south of the Sahara: ochre, earth red and white; corrugated metal, some tile.
const AFRICAN: Style = Style {
    name: "african",
    walls: &[[0.82, 0.62, 0.40], [0.72, 0.44, 0.30], [0.92, 0.90, 0.84], [0.88, 0.80, 0.56], [0.68, 0.66, 0.62]],
    roofs: &[[0.58, 0.59, 0.60], [0.48, 0.30, 0.22], [0.62, 0.34, 0.22]],
    flat_roof: Some([0.64, 0.62, 0.58]),
    flat: 0.1,
    hipped: 0.4,
};

/// South Asia: brightly painted concrete; flat roofs.
const SOUTH_ASIAN: Style = Style {
    name: "south asian",
    walls: &[[0.92, 0.80, 0.50], [0.90, 0.66, 0.66], [0.66, 0.78, 0.86], [0.92, 0.91, 0.86], [0.74, 0.72, 0.68]],
    roofs: &[[0.64, 0.34, 0.22], [0.58, 0.58, 0.58]],
    flat_roof: Some([0.68, 0.66, 0.62]),
    flat: 0.85,
    hipped: 0.3,
};

/// Japan and Korea: white, grey and beige walls; dark grey and blue-grey roofs.
const JAPANESE_KOREAN: Style = Style {
    name: "japanese/korean",
    walls: &[[0.92, 0.91, 0.88], [0.78, 0.77, 0.74], [0.84, 0.80, 0.70], [0.66, 0.64, 0.60], [0.56, 0.44, 0.34]],
    roofs: &[[0.24, 0.26, 0.30], [0.30, 0.34, 0.42], [0.36, 0.30, 0.26]],
    flat_roof: Some([0.70, 0.70, 0.68]),
    flat: 0.2,
    hipped: 0.4,
};

/// China and its neighbours: white tile and grey concrete; mostly flat roofs.
const CHINESE: Style = Style {
    name: "chinese",
    walls: &[[0.90, 0.89, 0.86], [0.76, 0.76, 0.74], [0.84, 0.80, 0.72], [0.70, 0.58, 0.50]],
    roofs: &[[0.34, 0.36, 0.40], [0.56, 0.30, 0.22]],
    flat_roof: Some([0.66, 0.66, 0.64]),
    flat: 0.6,
    hipped: 0.3,
};

/// Southeast Asia: white, cream and pastel walls; orange tile and coloured metal roofs.
const SOUTHEAST_ASIAN: Style = Style {
    name: "southeast asian",
    walls: &[[0.94, 0.93, 0.89], [0.92, 0.86, 0.70], [0.80, 0.88, 0.80], [0.90, 0.78, 0.70], [0.72, 0.71, 0.68]],
    roofs: &[[0.72, 0.38, 0.22], [0.58, 0.59, 0.60], [0.36, 0.42, 0.56], [0.60, 0.24, 0.20]],
    flat_roof: Some([0.68, 0.67, 0.64]),
    flat: 0.2,
    hipped: 0.5,
};

/// Australia and New Zealand: red and cream brick, white weatherboard; terracotta tile and
/// grey metal, often hipped.
const AUSTRALASIAN: Style = Style {
    name: "australasian",
    walls: &[[0.62, 0.34, 0.26], [0.86, 0.78, 0.62], [0.92, 0.91, 0.88], [0.74, 0.72, 0.68], [0.58, 0.40, 0.30]],
    roofs: &[[0.66, 0.32, 0.20], [0.30, 0.32, 0.34], [0.56, 0.58, 0.60]],
    flat_roof: None,
    flat: 0.0,
    hipped: 0.6,
};

impl Style {
    /// The style of the place, from its country. The Mediterranean is the shore countries within
    /// the box the field boundaries use (`fields.rs`, south of 44.5°), so the Alps and the Po
    /// valley stay temperate, and France's overseas parts aren't counted.
    pub fn at(lat: f64, lon: f64) -> &'static Style {
        let Some(c) = country_at(lat, lon) else { return &TEMPERATE };
        match c.code() {
            "GB" | "IE" | "IM" | "JE" | "GG" => &BRITISH,
            "NO" | "SE" | "FI" | "DK" | "IS" | "FO" | "GL" | "AX" => &NORDIC,
            "ES" | "PT" | "IT" | "GR" | "HR" | "MT" | "CY" | "MC" | "SM" | "VA" | "AD" | "ME" | "AL" | "GI" | "FR" | "TR" if (34.0..44.5).contains(&lat) && (-10.0..36.0).contains(&lon) => {
                &MEDITERRANEAN
            }
            "MA" | "DZ" | "TN" | "LY" | "EG" | "EH" | "MR" | "SD" | "SA" | "AE" | "OM" | "YE" | "QA" | "BH" | "KW" | "IQ" | "IR" | "JO" | "SY" | "LB" | "IL" | "PS" | "AF" => &ARID,
            "US" | "CA" => &NORTH_AMERICAN,
            "IN" | "PK" | "BD" | "LK" | "NP" | "BT" | "MV" => &SOUTH_ASIAN,
            "JP" | "KR" => &JAPANESE_KOREAN,
            "CN" | "TW" | "HK" | "MO" | "KP" | "MN" => &CHINESE,
            "TH" | "VN" | "LA" | "KH" | "MM" | "MY" | "SG" | "ID" | "PH" | "BN" | "TL" => &SOUTHEAST_ASIAN,
            "AU" | "NZ" => &AUSTRALASIAN,
            _ => match c.continent {
                Continent::NorthAmerica | Continent::SouthAmerica => &LATIN,
                Continent::Africa => &AFRICAN,
                _ => &TEMPERATE,
            },
        }
    }
}

/// A colour from a `*:colour` tag: a `#rrggbb` or `#rgb` value, or one of the names mappers use
/// most. Names are the CSS colours of the same name, except where noted.
pub fn parse_colour(v: &str) -> Option<[f64; 3]> {
    let v = v.trim();
    if let Some(hex) = v.strip_prefix('#') {
        let n = |s: &str| u8::from_str_radix(s, 16).ok().map(|b| b as f64 / 255.0);
        return match hex.len() {
            6 => Some([n(&hex[0..2])?, n(&hex[2..4])?, n(&hex[4..6])?]),
            3 => Some([n(&hex[0..1].repeat(2))?, n(&hex[1..2].repeat(2))?, n(&hex[2..3].repeat(2))?]),
            _ => None,
        };
    }
    let rgb = |r: u8, g: u8, b: u8| Some([r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0]);
    match v.to_ascii_lowercase().replace([' ', '_', '-'], "").as_str() {
        "white" => rgb(255, 255, 255),
        "black" => rgb(0, 0, 0),
        "grey" | "gray" => rgb(128, 128, 128),
        "lightgrey" | "lightgray" => rgb(211, 211, 211),
        "darkgrey" | "darkgray" => rgb(169, 169, 169),
        "silver" => rgb(192, 192, 192),
        "red" => rgb(255, 0, 0),
        "darkred" => rgb(139, 0, 0),
        "maroon" => rgb(128, 0, 0),
        "brown" => rgb(165, 42, 42),
        "orange" => rgb(255, 165, 0),
        "yellow" => rgb(255, 255, 0),
        "beige" => rgb(245, 245, 220),
        "tan" => rgb(210, 180, 140),
        "ivory" => rgb(255, 255, 240),
        // Not a CSS name; a pale warm white.
        "cream" => rgb(255, 253, 208),
        "pink" => rgb(255, 192, 203),
        "green" => rgb(0, 128, 0),
        "darkgreen" => rgb(0, 100, 0),
        "blue" => rgb(0, 0, 255),
        "lightblue" => rgb(173, 216, 230),
        "navy" => rgb(0, 0, 128),
        "purple" => rgb(128, 0, 128),
        "terracotta" => rgb(204, 78, 52),
        _ => None,
    }
}

/// Mapped colours are named, so pure ("red", "yellow"); paint and brick are muted. A quarter of
/// the way to mid grey. Judgement call.
pub fn muted(c: [f64; 3]) -> [f64; 3] {
    c.map(|v| v * 0.75 + 0.55 * 0.25)
}

/// A wall colour (sRGB) from `building:material`, where it says one. Plaster and render say
/// nothing about colour. Judgement calls.
pub fn wall_material(m: &str) -> Option<[f64; 3]> {
    Some(match m {
        "brick" => [0.62, 0.34, 0.26],
        "stone" => [0.70, 0.66, 0.58],
        "sandstone" => [0.80, 0.68, 0.50],
        "limestone" => [0.86, 0.83, 0.74],
        "concrete" | "cement_block" => [0.66, 0.66, 0.64],
        "wood" | "timber" => [0.56, 0.42, 0.30],
        "glass" => [0.46, 0.56, 0.62],
        "metal" | "steel" => [0.64, 0.66, 0.68],
        "adobe" | "mud" | "rammed_earth" | "clay" => [0.72, 0.54, 0.38],
        _ => return None,
    })
}

/// A roof colour (sRGB) from `roof:material`. Judgement calls.
pub fn roof_material(m: &str) -> Option<[f64; 3]> {
    Some(match m {
        "roof_tiles" | "tile" | "tiles" | "clay" => [0.64, 0.31, 0.20],
        "slate" => [0.30, 0.31, 0.35],
        "metal" | "metal_sheet" | "tin" => [0.56, 0.58, 0.59],
        "copper" => [0.42, 0.62, 0.54],
        "concrete" => [0.62, 0.62, 0.60],
        "thatch" => [0.62, 0.52, 0.32],
        "asphalt" | "tar_paper" | "asphalt_shingle" | "bitumen" => [0.28, 0.28, 0.29],
        "eternit" | "fibre_cement" => [0.52, 0.52, 0.52],
        "glass" => [0.50, 0.60, 0.66],
        "grass" | "plants" => [0.36, 0.46, 0.26],
        "gravel" => [0.56, 0.54, 0.50],
        "wood" | "shingle" => [0.46, 0.36, 0.26],
        _ => return None,
    })
}

/// Sheds of industry and trade, which keep to grey and pale metal whatever the region, with
/// flat roofs. Judgement call.
pub const SHED_WALLS: [[f64; 3]; 3] = [[0.78, 0.79, 0.80], [0.70, 0.72, 0.74], [0.80, 0.76, 0.68]];
pub fn is_shed(kind: Option<&str>) -> bool {
    matches!(kind, Some("industrial" | "warehouse" | "retail" | "supermarket" | "factory" | "manufacture" | "hangar"))
}

/// A roof shape from `roof:shape`, if the app can draw something like it: the shapes it can't
/// draw are drawn as the nearest one it can.
pub fn tagged_roof(shape: &str) -> Option<Roof> {
    Some(match shape {
        "flat" | "skillion" => Roof::Flat,
        "gabled" | "gambrel" | "saltbox" | "round" => Roof::Gabled,
        "hipped" | "half-hipped" | "side_hipped" | "mansard" => Roof::Hipped,
        "pyramidal" | "dome" | "onion" | "cone" => Roof::Pyramidal,
        _ => return None,
    })
}
