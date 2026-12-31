//! Land patterns from datasheet numbers, by the IPC-7351B equations at density level A (most),
//! B (nominal, the default) or C (least).
//!
//! Every dimension comes from the package drawing, in mm, as `[min, max]` (or one number when
//! the drawing gives a basic size). [`generate`] returns the footprint and the numbers it used,
//! which the part keeps (`Part::footprint_source`) so a reviewer can check the inputs against
//! the datasheet. Defaults (JEDEC outlines, typical chip resistor sizes) fill in what is left
//! out and are recorded the same way. The result is never verified: someone still checks it
//! against the datasheet.
//!
//! The pad maths (IPC-7351B section 3): `Z = Lmin + 2 Jt + rss(CL)`, `G = Smax - 2 Jh - rss(CS)`,
//! `X = Wmin + 2 Js + rss(CW)`, where `rss(c) = sqrt(c² + F² + P²)` with fabrication tolerance
//! F = 0.1 mm and placement tolerance P = 0.05 mm, and S (heel to heel) is the span less two
//! lead lengths with its tolerance taken root-sum-square. Z, G and X round to 0.01 mm. The
//! fillet goals and the courtyard excess come from the density level's column of the
//! IPC-7351B tables; the courtyard is the larger of the body and the lands, plus that excess,
//! rounded outward to 0.05 mm.

use crate::generate::{Items, pin1_marker};
use crate::{mms, smd, tht};
use coppercraft_model::geom::mm as nm;
use coppercraft_model::pcb::{self, Expansion, Footprint, Hole, Layer, Pad, PadShape};
use serde_json::{Map, Value, json};

mod drawn;
mod mixed;
use drawn::{Drawn, drawn_land, usbc};

/// Fabrication and placement tolerances, mm.
pub const FAB: f64 = 0.1;
pub const PLACE: f64 = 0.05;
pub const STANDARD: &str = "IPC-7351B nominal density, fabrication tolerance 0.1 mm, placement tolerance 0.05 mm";
/// The courtyard round-off grid, mm.
pub const COURTYARD_GRID: f64 = 0.05;

/// IPC-7351B density level: A (most land, for hand soldering and wave), B (nominal, reflow on
/// most boards) or C (least, for dense boards).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Density {
    Most,
    #[default]
    Nominal,
    Least,
}

impl Density {
    /// From "A", "B", "C" or most, nominal, least (any case).
    pub fn parse(s: &str) -> Result<Density, String> {
        Ok(match s.trim().to_ascii_lowercase().as_str() {
            "a" | "most" | "m" => Density::Most,
            "b" | "nominal" | "n" | "" => Density::Nominal,
            "c" | "least" | "l" => Density::Least,
            o => return Err(format!("density `{o}` is not A (most), B (nominal) or C (least)")),
        })
    }
    pub fn letter(self) -> &'static str {
        match self {
            Density::Most => "A",
            Density::Nominal => "B",
            Density::Least => "C",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Density::Most => "most",
            Density::Nominal => "nominal",
            Density::Least => "least",
        }
    }
    fn pick(self, a: f64, b: f64, c: f64) -> f64 {
        match self {
            Density::Most => a,
            Density::Nominal => b,
            Density::Least => c,
        }
    }
    /// The standard line recorded in the part.
    pub fn standard(self) -> String {
        format!("IPC-7351B density {} ({}), fabrication tolerance {FAB} mm, placement tolerance {PLACE} mm", self.letter(), self.name())
    }
}
/// The least copper gap between neighbouring pads; wider pads are trimmed to keep it.
pub const PAD_GAP: f64 = 0.2;

/// A dimension range from a package drawing, mm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dim {
    pub min: f64,
    pub max: f64,
}

impl Dim {
    pub fn new(min: f64, max: f64) -> Dim {
        Dim { min: min.min(max), max: min.max(max) }
    }
    pub fn nom(self) -> f64 {
        (self.min + self.max) / 2.0
    }
    pub fn tol(self) -> f64 {
        self.max - self.min
    }
}

/// Solder fillet goals (toe, heel, side) and courtyard excess, mm.
#[derive(Clone, Copy, Debug)]
pub struct Fillet {
    pub toe: f64,
    pub heel: f64,
    pub side: f64,
    pub courtyard: f64,
}

/// Gull-wing leads at more than 0.625 mm pitch (SOIC, SOT-23, SOT-223, 0.8 mm QFP), nominal.
pub const GULL_WING: Fillet = Fillet { toe: 0.35, heel: 0.35, side: 0.03, courtyard: 0.25 };
/// Gull-wing leads at 0.625 mm pitch or less (TSSOP, MSOP, 0.5 mm QFP), nominal.
pub const GULL_WING_FINE: Fillet = Fillet { toe: 0.35, heel: 0.35, side: -0.02, courtyard: 0.25 };
/// Chip resistors and capacitors 1608 (0603) and larger, nominal.
pub const CHIP: Fillet = Fillet { toe: 0.35, heel: 0.0, side: 0.0, courtyard: 0.25 };
/// Chip parts smaller than 1608, nominal.
pub const CHIP_SMALL: Fillet = Fillet { toe: 0.2, heel: 0.0, side: 0.0, courtyard: 0.15 };
/// Flat no-lead packages (QFN, DFN, SON), nominal.
pub const NO_LEAD: Fillet = Fillet { toe: 0.3, heel: 0.0, side: -0.04, courtyard: 0.25 };

/// The lead families of the IPC-7351B fillet tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leads {
    /// Gull wing, pitch over 0.625 mm (table 3-2).
    GullWing,
    /// Gull wing, pitch 0.625 mm or less (table 3-2).
    GullWingFine,
    /// Rectangular end-cap chips, 1608 (0603) and larger (table 3-5).
    Chip,
    /// Chips smaller than 1608 (table 3-6).
    ChipSmall,
    /// Flat no-lead, QFN, DFN, SON (table 3-15).
    NoLead,
}

/// The fillet goals and courtyard excess for a lead family at a density level.
pub fn fillet(leads: Leads, d: Density) -> Fillet {
    let f = |toe: (f64, f64, f64), heel: (f64, f64, f64), side: (f64, f64, f64), cy: (f64, f64, f64)| Fillet {
        toe: d.pick(toe.0, toe.1, toe.2),
        heel: d.pick(heel.0, heel.1, heel.2),
        side: d.pick(side.0, side.1, side.2),
        courtyard: d.pick(cy.0, cy.1, cy.2),
    };
    match leads {
        Leads::GullWing => f((0.55, 0.35, 0.15), (0.45, 0.35, 0.25), (0.05, 0.03, 0.01), (0.5, 0.25, 0.1)),
        Leads::GullWingFine => f((0.55, 0.35, 0.15), (0.45, 0.35, 0.25), (0.01, -0.02, -0.04), (0.5, 0.25, 0.1)),
        Leads::Chip => f((0.55, 0.35, 0.15), (0.0, 0.0, 0.0), (0.05, 0.0, -0.05), (0.5, 0.25, 0.1)),
        Leads::ChipSmall => f((0.3, 0.2, 0.1), (0.0, 0.0, 0.0), (0.05, 0.0, -0.05), (0.2, 0.15, 0.1)),
        Leads::NoLead => f((0.4, 0.3, 0.2), (0.0, 0.0, 0.0), (-0.04, -0.04, -0.04), (0.5, 0.25, 0.1)),
    }
}

fn gull(pitch: f64, d: Density) -> Fillet {
    fillet(if pitch > 0.625 { Leads::GullWing } else { Leads::GullWingFine }, d)
}

fn round(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// Land for a pair of opposite leads: `span` is toe to toe, `lead` the lead (terminal) length
/// and `width` the lead width. Returns the pad centre's distance from the middle, the pad's
/// length along the lead and its width.
pub fn lands(span: Dim, lead: Dim, width: Dim, f: Fillet) -> (f64, f64, f64) {
    let rss = |c: f64| (c * c + FAB * FAB + PLACE * PLACE).sqrt();
    let z = span.min + 2.0 * f.toe + rss(span.tol());
    let (s_min, s_max) = (span.min - 2.0 * lead.max, span.max - 2.0 * lead.min);
    let s_rms = (span.tol().powi(2) + 2.0 * lead.tol().powi(2)).sqrt();
    let s_max = s_max - ((s_max - s_min) - s_rms) / 2.0;
    let g = (s_max - 2.0 * f.heel - rss(s_rms)).max(0.0);
    let x = width.min + 2.0 * f.side + rss(width.tol());
    let (z, g, x) = (round(z), round(g), round(x));
    ((z + g) / 4.0, (z - g) / 2.0, x)
}

/// The dims keys a kind reads, after lowercasing and dropping `-` and `_`.
pub fn dims_of(kind: &str) -> &'static [&'static str] {
    match kind.to_ascii_lowercase().replace(['-', '_'], "").as_str() {
        "chip" => &["size", "body_l", "body_w", "terminal"],
        "soic" | "tssop" | "msop" | "ssop" | "sop" | "sot23" => &["pins", "pitch", "span", "lead_len", "lead_w", "body_w", "body_l"],
        "sot223" => &["pitch", "span", "lead_len", "lead_w", "tab_w", "body_w", "body_l"],
        "qfn" => &["pins", "pitch", "body", "lead_len", "lead_w", "ep", "paste", "ep_name", "lead_overrides"],
        "dfn" | "son" => &["pins", "pitch", "body_w", "body_l", "lead_len", "lead_w", "ep", "paste", "ep_name", "lead_overrides"],
        "qfp" | "lqfp" | "tqfp" => &["pins", "pitch", "span", "lead_len", "lead_w", "body"],
        "header" | "pinheader" => &["pitch", "rows", "cols", "drill", "pad"],
        "bga" => &["rows", "cols", "pitch", "ball", "body"],
        "usbc" | "usbtypec" => &USBC_FIELDS,
        "osccc" | "crystal" | "oscillator" => &["pins", "pad_w", "pad_h", "pitch_x", "gap_x", "outer_x", "pitch_y", "gap_y", "outer_y", "body_l", "body_w", "name"],
        "sodfl" | "sod" => &["pad_w", "pad_h", "pitch_x", "gap_x", "outer_x", "body_l", "body_w", "name"],
        _ => &[],
    }
}

/// Reads the dims object and records every number used, defaults included.
struct Dims<'a> {
    kind: &'a str,
    given: &'a Value,
    used: Map<String, Value>,
    density: Density,
    /// The body outline `(x0, y0, x1, y1)` in mm and the courtyard excess, for the courtyard.
    body: Option<((f64, f64, f64, f64), f64)>,
}

impl<'a> Dims<'a> {
    fn get(&self, key: &str) -> Option<&'a Value> {
        debug_assert!(dims_of(self.kind).contains(&key), "`{key}` is not in dims_of({})", self.kind);
        self.given.get(key)
    }
    fn parse(v: &Value) -> Option<Dim> {
        match v {
            Value::Number(n) => n.as_f64().map(|x| Dim::new(x, x)),
            Value::Array(a) if a.len() == 2 || a.len() == 3 => Some(Dim::new(a[0].as_f64()?, a[a.len() - 1].as_f64()?)),
            Value::Object(o) => match (o.get("min").and_then(Value::as_f64), o.get("max").and_then(Value::as_f64), o.get("nom").and_then(Value::as_f64), o.get("tol").and_then(Value::as_f64)) {
                (Some(a), Some(b), _, _) => Some(Dim::new(a, b)),
                (_, _, Some(n), t) => Some(Dim::new(n - t.unwrap_or(0.0), n + t.unwrap_or(0.0))),
                _ => None,
            },
            _ => None,
        }
    }
    fn dim_or(&mut self, key: &str, default: Option<Dim>) -> Result<Dim, String> {
        let d = match self.get(key) {
            Some(v) => Self::parse(v).filter(|d| d.min >= 0.0).ok_or_else(|| format!("`{key}` must be mm as [min, max], a number, or {{\"nom\", \"tol\"}}; got {v}"))?,
            None => default.ok_or_else(|| format!("`{}` needs `{key}` ({}) from the package drawing, in mm as [min, max]", self.kind, describe(key)))?,
        };
        self.used.insert(key.into(), if d.min == d.max { json!(d.min) } else { json!([d.min, d.max]) });
        Ok(d)
    }
    fn dim(&mut self, key: &str) -> Result<Dim, String> {
        self.dim_or(key, None)
    }
    fn num_or(&mut self, key: &str, default: Option<f64>) -> Result<f64, String> {
        Ok(self.dim_or(key, default.map(|v| Dim::new(v, v)))?.nom())
    }
    fn count(&mut self, key: &str, default: Option<usize>) -> Result<usize, String> {
        let n = match self.get(key) {
            Some(v) => v.as_u64().map(|n| n as usize).ok_or_else(|| format!("`{key}` must be a whole number; got {v}"))?,
            None => default.ok_or_else(|| format!("`{}` needs `{key}` ({})", self.kind, describe(key)))?,
        };
        self.used.insert(key.into(), json!(n));
        Ok(n)
    }
    fn text(&self, key: &str) -> Option<String> {
        self.get(key).and_then(|v| v.as_str().map(String::from).or_else(|| v.as_u64().map(|n| format!("{n:04}"))))
    }
    fn note(&mut self, key: &str, v: Value) {
        self.used.insert(key.into(), v);
    }
}

/// What a dims key means, for error messages and the wizard.
pub fn describe(key: &str) -> &'static str {
    match key {
        "pins" => "the number of pins",
        "pitch" => "lead pitch, e",
        "span" => "lead span tip to tip, E",
        "lead_len" => "lead or terminal length, L",
        "lead_w" => "lead width, b",
        "body_l" => "body length along the pin rows, D",
        "body_w" => "body width, E1",
        "body" => "body size, D = E",
        "terminal" => "terminal length on each end",
        "tab_w" => "tab lead width, b2",
        "ep" => "exposed pad [width, height]",
        "paste" => "paste coverage of the exposed pad, 0.5 to 0.8",
        "lead_overrides" => "leads that differ from the rest: [{pins: [3, 8], lead_w: [min, max], lead_len: [min, max]}]",
        "ep_name" => "exposed pad name: blank numbers it after the last pin (pins + 1), or give EP",
        "rows" => "rows of pins",
        "cols" => "pins per row",
        "drill" => "drill diameter",
        "pad" => "pad diameter",
        "ball" => "ball diameter",
        "size" => "imperial size code, such as 0603",
        "density" => "IPC-7351B density level: A most, B nominal, C least",
        "power_w" => "GND and VBUS pad width",
        "pad_len" => "contact pad length",
        "gnd_span" => "GND pad centre to centre (A1/B12 to B1/A12)",
        "vbus_span" => "VBUS pad centre to centre (A4/B9 to B4/A9)",
        "peg_span" => "locating peg centre to centre",
        "peg_drill" => "locating peg hole diameter (not plated)",
        "peg_y" => "pad front edge to peg centre, toward the opening",
        "slot_span" => "shell slot centre to centre",
        "rear_pad_w" | "front_pad_w" => "shell slot pad width (across the slot)",
        "rear_pad_l" | "front_pad_l" => "shell slot pad length (along the slot)",
        "rear_drill_w" | "front_drill_w" => "shell slot drill width",
        "rear_drill_l" | "front_drill_l" => "shell slot drill length",
        "rear_slot_y" => "pad front edge to the rear shell slots' centre, toward the opening",
        "front_slot_y" => "pad front edge to the front shell slots' centre, toward the opening",
        "edge_y" => "pad front edge to the board edge, toward the opening",
        "body_front_y" => "pad front edge to the shell's front face, toward the opening",
        "pad_w" => "pad width across the part (X) from the recommended land; for usbc the signal contacts' width (the eight 0.5 mm pitch ones)",
        "pad_h" => "pad height (Y), from the recommended land",
        "pitch_x" => "pad centre to centre across the part (X)",
        "gap_x" => "gap between the pads' inner edges across the part (X)",
        "pitch_y" => "pad centre to centre between the rows (Y)",
        "gap_y" => "gap between the rows' inner edges (Y)",
        "outer_x" => "the pads' outer edge to outer edge across the part (X)",
        "outer_y" => "the rows' outer edge to outer edge (Y)",
        "name" => "footprint name, such as the manufacturer's part number",
        _ => "see part.footprint.generate",
    }
}

/// The generator kinds, what dims each needs, and dims that run (for help text and the wizard).
pub const KINDS: &[(&str, &str, &str)] = &[
    ("chip", "size (0201..2512) or body_l, body_w, terminal", r#"{"size": "0603"}"#),
    ("soic", "pins, pitch, span, lead_len, lead_w, body_l, body_w (JEDEC MS-012 defaults)", r#"{"pins": 8}"#),
    ("tssop", "pins, pitch, span, lead_len, lead_w, body_l, body_w (JEDEC MO-153 defaults)", r#"{"pins": 14}"#),
    ("msop", "pins, pitch, span, lead_len, lead_w, body_l, body_w (JEDEC MO-187 defaults)", r#"{"pins": 8}"#),
    ("sot23", "pins (3, 5, 6), pitch, span, lead_len, lead_w, body_l, body_w", r#"{"pins": 3}"#),
    ("sot223", "pitch, span, lead_len, lead_w, tab_w, body_l, body_w", r#"{}"#),
    ("qfn", "pins, pitch, body, lead_len, lead_w, lead_overrides, ep, paste, ep_name", r#"{"pins": 16, "pitch": 0.5, "body": [2.9, 3.1], "lead_len": [0.3, 0.5], "lead_w": [0.18, 0.3], "ep": [1.7, 1.7]}"#),
    ("dfn", "pins, pitch, body_w, body_l, lead_len, lead_w, lead_overrides, ep, paste, ep_name", r#"{"pins": 8, "pitch": 0.5, "body_w": [1.9, 2.1], "body_l": [1.9, 2.1], "lead_len": [0.3, 0.5], "lead_w": [0.2, 0.3], "ep": [0.9, 1.6]}"#),
    ("qfp", "pins, pitch, span, lead_len, lead_w, body", r#"{"pins": 32, "pitch": 0.8, "span": [8.8, 9.2], "lead_len": [0.45, 0.75], "lead_w": [0.3, 0.45], "body": [6.9, 7.1]}"#),
    ("header", "pitch (2.54, 2.0, 1.27), rows, cols, drill, pad", r#"{"pitch": 2.54, "rows": 1, "cols": 4}"#),
    ("bga", "rows, cols, pitch, ball, body", r#"{"rows": 8, "cols": 8, "pitch": 0.8, "ball": [0.35, 0.45], "body": [6.9, 7.1]}"#),
    ("usbc", "the recommended land drawing of a 16 pin USB-C receptacle: pad, peg, shell slot and board edge numbers", USBC_EXAMPLE),
    ("osccc", "the recommended land drawing of a ceramic crystal or oscillator: pins (4 or 2), pad_w, pad_h, pitch_x, gap_x or outer_x, pitch_y, gap_y or outer_y, body_l, body_w", OSCCC_EXAMPLE),
    ("sodfl", "the recommended land drawing of a flat-lead two-terminal part (SOD-923, SOD-523, SOD-123F): pad_w, pad_h, pitch_x, gap_x or outer_x, body_l, body_w; pad 1 is the cathode", SODFL_EXAMPLE),
];

/// GCT USB4105-GF-A, from its recommended PCB layout.
const USBC_EXAMPLE: &str = r#"{"pins": 16, "pitch": 0.5, "pad_w": 0.3, "power_w": 0.6, "pad_len": 1.15, "gnd_span": 6.4, "vbus_span": 4.8, "peg_span": 5.78, "peg_drill": 0.65, "peg_y": 0.5, "slot_span": 8.64, "rear_pad_w": 1.0, "rear_pad_l": 2.1, "rear_drill_w": 0.6, "rear_drill_l": 1.7, "rear_slot_y": 0, "front_pad_w": 1.0, "front_pad_l": 1.8, "front_drill_w": 0.6, "front_drill_l": 1.4, "front_slot_y": 4.18, "edge_y": 6.78, "body_w": 8.94, "body_l": 7.35, "body_front_y": 6.78, "name": "USB_C_Receptacle_GCT_USB4105"}"#;

/// YXC YSX321SL (3.2 x 2.5 mm) Top View Suggested Layout: 1.4 x 1.2 pads, 0.8 and 0.5 apart.
/// onsemi ESD9B (SOD-923) Soldering Footprint: two 0.36 x 0.25 pads, 1.20 outer edge to outer edge.
const SODFL_EXAMPLE: &str = r#"{"pad_w": 0.36, "pad_h": 0.25, "outer_x": 1.2, "body_l": 0.8, "body_w": 0.6}"#;
const OSCCC_EXAMPLE: &str = r#"{"pins": 4, "pad_w": 1.4, "pad_h": 1.2, "gap_x": 0.8, "gap_y": 0.5, "body_l": 3.2, "body_w": 2.5}"#;
/// YXC YST310S (3.2 x 1.5 mm, 32.768 kHz) Recommended soldering Pattern: 1.0 x 1.80 pads, 1.50 apart.
#[cfg(test)]
const YST310S: &str = r#"{"pins": 2, "pad_w": 1.0, "pad_h": 1.8, "gap_x": 1.5, "body_l": 3.2, "body_w": 1.5}"#;

/// The dims keys a kind reads, in the order a form shows them.
pub fn fields(kind: &str) -> &'static [&'static str] {
    match kind {
        "chip" => &["size", "body_l", "body_w", "terminal"],
        "soic" | "tssop" | "msop" | "sot23" => &["pins", "pitch", "span", "lead_len", "lead_w", "body_l", "body_w"],
        "sot223" => &["pitch", "span", "lead_len", "lead_w", "tab_w", "body_l", "body_w"],
        "qfn" => &["pins", "pitch", "body", "lead_len", "lead_w", "ep", "paste", "ep_name"],
        "dfn" => &["pins", "pitch", "body_w", "body_l", "lead_len", "lead_w", "ep", "paste", "ep_name"],
        "qfp" => &["pins", "pitch", "span", "lead_len", "lead_w", "body"],
        "header" => &["pitch", "rows", "cols", "drill", "pad"],
        "bga" => &["rows", "cols", "pitch", "ball", "body"],
        "usbc" => &USBC_FIELDS,
        "osccc" => &["pins", "pad_w", "pad_h", "pitch_x", "gap_x", "outer_x", "pitch_y", "gap_y", "outer_y", "body_l", "body_w", "name"],
        "sodfl" => &["pad_w", "pad_h", "pitch_x", "gap_x", "outer_x", "body_l", "body_w", "name"],
        _ => &[],
    }
}

const USBC_FIELDS: [&str; 26] = [
    "pins", "pitch", "pad_w", "power_w", "pad_len", "gnd_span", "vbus_span", "peg_span", "peg_drill", "peg_y", "slot_span", "rear_pad_w", "rear_pad_l", "rear_drill_w", "rear_drill_l", "rear_slot_y", "front_pad_w", "front_pad_l",
    "front_drill_w", "front_drill_l", "front_slot_y", "edge_y", "body_w", "body_l", "body_front_y", "name",
];

/// A footprint of `kind` from datasheet `dims` (mm) at nominal density, and the numbers it used.
pub fn generate(kind: &str, dims: &Value) -> Result<(Footprint, Value), String> {
    generate_at(kind, dims, Density::Nominal)
}

/// A footprint of `kind` from datasheet `dims` (mm) at a density level, and the numbers it used.
pub fn generate_at(kind: &str, dims: &Value, density: Density) -> Result<(Footprint, Value), String> {
    let kind = kind.to_ascii_lowercase().replace(['-', '_'], "");
    let empty = json!({});
    let given = if dims.is_null() { &empty } else { dims };
    if !given.is_object() {
        return Err("`dims` is an object of datasheet numbers in mm, such as {\"pins\": 8, \"span\": [5.8, 6.2]}".into());
    }
    let mut d = Dims { kind: &kind, given, used: Map::new(), density, body: None };
    let mut fp = match kind.as_str() {
        "chip" => chip(&mut d)?,
        "soic" | "tssop" | "msop" | "ssop" | "sop" => dual_gull(&mut d)?,
        "sot23" => sot23(&mut d)?,
        "sot223" => sot223(&mut d)?,
        "qfn" | "dfn" | "son" => no_lead(&mut d)?,
        "qfp" | "lqfp" | "tqfp" => qfp(&mut d)?,
        "header" | "pinheader" => header(&mut d)?,
        "bga" => bga(&mut d)?,
        "usbc" | "usbtypec" => usbc(&mut d)?,
        "osccc" | "crystal" | "oscillator" => drawn_land(&mut d, Drawn::Crystal)?,
        "sodfl" | "sod" => drawn_land(&mut d, Drawn::FlatLead)?,
        other => return Err(format!("no footprint kind `{other}`; use one of: {}", KINDS.iter().map(|k| k.0).collect::<Vec<_>>().join(", "))),
    };
    if let Some((body, excess)) = d.body {
        courtyard(&mut fp, body, excess);
    }
    // Kinds built from the datasheet's own land drawing follow no IPC density level.
    let standard = if kind.starts_with("usb") || matches!(kind.as_str(), "osccc" | "crystal" | "oscillator" | "sodfl" | "sod") { "the manufacturer's recommended land pattern, as drawn".to_string() } else { density.standard() };
    let record = json!({"kind": kind, "density": density.letter(), "dims": Value::Object(d.used), "standard": standard});
    Ok((fp, record))
}

/// Replace the courtyard with the IPC one: the larger of the body and the lands, plus `excess`,
/// rounded outward to [`COURTYARD_GRID`], and centre the designator above it.
fn courtyard(fp: &mut Footprint, body: (f64, f64, f64, f64), excess: f64) {
    use coppercraft_model::geom::pt;
    fp.items.retain(|i| !matches!(&i.kind, pcb::Kind::Track { layer, .. } if *layer == Layer::COURTYARD));
    let (mut x0, mut y0, mut x1, mut y1) = (body.0.min(body.2), body.1.min(body.3), body.0.max(body.2), body.1.max(body.3));
    for i in &fp.items {
        if let pcb::Kind::Pad(p) = &i.kind {
            let r = crate::tidy::pad_rect(p);
            let f = |c: i64| c as f64 / 1e6;
            (x0, y0, x1, y1) = (x0.min(f(r.min.x)), y0.min(f(r.min.y)), x1.max(f(r.max.x)), y1.max(f(r.max.y)));
        }
    }
    // The pin 1 mark may sit further out than the lands: the courtyard grows to hold it.
    let mark = crate::tidy::silk_regions(fp).inflate(crate::tidy::MARK_MARGIN);
    let g = COURTYARD_GRID;
    let (lo, hi) = (|v: f64| ((v - excess) / g + 1e-6).floor() * g, |v: f64| ((v + excess) / g - 1e-6).ceil() * g);
    let (mut lo_x, mut lo_y, mut hi_x, mut hi_y) = (lo(x0), lo(y0), hi(x1), hi(y1));
    if !mark.is_empty() {
        let f = |c: i64| c as f64 / 1e6;
        lo_x = lo_x.min((f(mark.min.x) / g + 1e-6).floor() * g);
        lo_y = lo_y.min((f(mark.min.y) / g + 1e-6).floor() * g);
        hi_x = hi_x.max((f(mark.max.x) / g - 1e-6).ceil() * g);
        hi_y = hi_y.max((f(mark.max.y) / g - 1e-6).ceil() * g);
    }
    let c = [pt(nm(lo_x), nm(lo_y)), pt(nm(hi_x), nm(lo_y)), pt(nm(hi_x), nm(hi_y)), pt(nm(lo_x), nm(hi_y))];
    let first = fp.items.iter().map(|i| i.id.0).max().unwrap_or(0) + 1;
    for k in 0..4 {
        fp.items.push(pcb::Item { id: coppercraft_model::Id(first + k as u64), origin: None, net: None, kind: pcb::Kind::Track { layer: Layer::COURTYARD, a: c[k], b: c[(k + 1) % 4], width: crate::tidy::COURTYARD_LINE } });
    }
    crate::label::centre_designator(fp);
}

/// Typical thick-film chip resistor sizes `(L, W, terminal)` as (nominal, tolerance), from
/// common manufacturer tables. A part's own datasheet numbers should replace these.
fn chip_size(code: &str) -> Option<((f64, f64), (f64, f64), (f64, f64), &'static str)> {
    Some(match code {
        "0201" => ((0.6, 0.03), (0.3, 0.03), (0.15, 0.05), "0603Metric"),
        "0402" => ((1.0, 0.05), (0.5, 0.05), (0.25, 0.1), "1005Metric"),
        "0603" => ((1.6, 0.1), (0.8, 0.1), (0.3, 0.2), "1608Metric"),
        "0805" => ((2.0, 0.1), (1.25, 0.1), (0.4, 0.2), "2012Metric"),
        "1206" => ((3.1, 0.1), (1.6, 0.1), (0.45, 0.2), "3216Metric"),
        "1210" => ((3.1, 0.1), (2.6, 0.15), (0.5, 0.25), "3225Metric"),
        "1812" => ((4.5, 0.2), (3.2, 0.2), (0.5, 0.25), "4532Metric"),
        "2010" => ((5.0, 0.1), (2.5, 0.15), (0.6, 0.25), "5025Metric"),
        "2512" => ((6.35, 0.1), (3.2, 0.15), (0.6, 0.25), "6332Metric"),
        _ => return None,
    })
}

fn chip(d: &mut Dims) -> Result<Footprint, String> {
    let size = d.text("size");
    let defaults = match &size {
        Some(s) => Some(chip_size(s).ok_or_else(|| format!("chip `size` {s} is not one of 0201, 0402, 0603, 0805, 1206, 1210, 1812, 2010, 2512; or give body_l, body_w and terminal"))?),
        None => None,
    };
    let t = |v: (f64, f64)| Some(Dim::new(v.0 - v.1, v.0 + v.1));
    let l = d.dim_or("body_l", defaults.and_then(|x| t(x.0)))?;
    let w = d.dim_or("body_w", defaults.and_then(|x| t(x.1)))?;
    let term = d.dim_or("terminal", defaults.and_then(|x| t(x.2)))?;
    if let Some(s) = &size {
        d.note("size", json!(s));
        if d.get("body_l").is_none() {
            d.note("defaults", json!("typical chip resistor sizes; replace with the part's datasheet numbers"));
        }
    }
    let f = fillet(if l.nom() < 1.5 { Leads::ChipSmall } else { Leads::Chip }, d.density);
    let (c, len, x) = lands(l, term, w, f);
    d.body = Some(((-l.max / 2.0, -w.max / 2.0, l.max / 2.0, w.max / 2.0), f.courtyard));
    let mut it = Items::default();
    it.add(smd("1", mms(-c, 0.0), mms(len, x)));
    it.add(smd("2", mms(c, 0.0), mms(len, x)));
    // Body edges as silk where they clear the pads (clipping removes the rest).
    let (bx, by) = (l.nom() / 2.0, (w.max / 2.0).max(x / 2.0) + 0.15);
    it.line((-bx, by), (bx, by));
    it.line((-bx, -by), (bx, -by));
    let name = match (&size, defaults) {
        (Some(s), Some(x)) => format!("Chip_{s}_{}", x.3),
        _ => format!("Chip_{}x{}mm", l.nom(), w.nom()),
    };
    Ok(it.finish(&name, &format!("Chip, {} x {} mm body, {}", l.nom(), w.nom(), d.density.standard())))
}

/// Pad width for a lead pitch, trimmed so neighbours keep [`PAD_GAP`].
fn fit_width(x: f64, pitch: f64) -> f64 {
    round(x.min(pitch - PAD_GAP))
}

fn dual_gull(d: &mut Dims) -> Result<Footprint, String> {
    let kind = d.kind.to_string();
    let pins = d.count("pins", None)?;
    if pins < 4 || !pins.is_multiple_of(2) {
        return Err(format!("`{kind}` takes an even pin count of 4 or more, not {pins}"));
    }
    // JEDEC outline defaults: (pitch, span, lead_len, lead_w, body_w, body_l by pins).
    let jedec = match kind.as_str() {
        "soic" => Some((1.27, (5.8, 6.2), (0.4, 1.27), (0.31, 0.51), (3.8, 4.0), match pins {
            8 => Some((4.8, 5.0)),
            14 => Some((8.55, 8.75)),
            16 => Some((9.8, 10.0)),
            _ => None,
        }, "JEDEC MS-012")),
        "tssop" => Some((0.65, (6.2, 6.6), (0.45, 0.75), (0.19, 0.3), (4.3, 4.5), match pins {
            8 => Some((2.9, 3.1)),
            14 | 16 => Some((4.9, 5.1)),
            20 => Some((6.4, 6.6)),
            24 => Some((7.7, 7.9)),
            28 => Some((9.6, 9.8)),
            _ => None,
        }, "JEDEC MO-153")),
        "msop" => Some((if pins >= 10 { 0.5 } else { 0.65 }, (4.75, 5.05), (0.4, 0.8), if pins >= 10 { (0.17, 0.27) } else { (0.22, 0.38) }, (2.9, 3.1), Some((2.9, 3.1)), "JEDEC MO-187")),
        _ => None,
    };
    let r = |p: (f64, f64)| Some(Dim::new(p.0, p.1));
    let pitch = d.num_or("pitch", jedec.map(|j| j.0))?;
    let span = d.dim_or("span", jedec.and_then(|j| r(j.1)))?;
    let lead = d.dim_or("lead_len", jedec.and_then(|j| r(j.2)))?;
    let lead_w = d.dim_or("lead_w", jedec.and_then(|j| r(j.3)))?;
    let body_w = d.dim_or("body_w", jedec.and_then(|j| r(j.4)))?;
    let body_l = d.dim_or("body_l", jedec.and_then(|j| j.5.and_then(r)).or(Some(Dim::new(pins as f64 / 2.0 * pitch, pins as f64 / 2.0 * pitch))))?;
    if let Some(j) = jedec {
        d.note("defaults", json!(format!("{} where not given", j.6)));
    }
    let f = gull(pitch, d.density);
    let (c, len, x) = lands(span, lead, lead_w, f);
    let x = fit_width(x, pitch);
    d.body = Some(((-body_w.max / 2.0, -body_l.max / 2.0, body_w.max / 2.0, body_l.max / 2.0), f.courtyard));
    let per = pins / 2;
    let y0 = (per as f64 - 1.0) * pitch / 2.0;
    let mut it = Items::default();
    for i in 0..per {
        it.add(smd(&(i + 1).to_string(), mms(-c, y0 - i as f64 * pitch), mms(len, x)));
    }
    for i in 0..per {
        it.add(smd(&(per + i + 1).to_string(), mms(c, -y0 + i as f64 * pitch), mms(len, x)));
    }
    let ty = body_l.max / 2.0 + 0.1;
    it.line((-body_w.nom() / 2.0, ty), (body_w.nom() / 2.0, ty));
    it.line((-body_w.nom() / 2.0, -ty), (body_w.nom() / 2.0, -ty));
    pin1_marker(&mut it, d.body.map_or_else(Default::default, |b| b.0));
    let up = kind.to_uppercase();
    Ok(it.finish(&format!("{up}-{pins}_{}x{}mm_P{pitch}mm", body_w.nom(), body_l.nom()), &format!("{up}, {pins} pins, {pitch} mm pitch, {}", d.density.standard())))
}

fn sot23(d: &mut Dims) -> Result<Footprint, String> {
    let pins = d.count("pins", Some(3))?;
    if ![3, 5, 6].contains(&pins) {
        return Err(format!("`sot23` takes 3, 5 or 6 pins, not {pins}"));
    }
    // JEDEC TO-236 (3 pins) and MO-178 (5 and 6 pins).
    let three = pins == 3;
    let pitch = d.num_or("pitch", Some(0.95))?;
    let span = d.dim_or("span", Some(if three { Dim::new(2.1, 2.64) } else { Dim::new(2.6, 3.0) }))?;
    let lead = d.dim_or("lead_len", Some(if three { Dim::new(0.4, 0.6) } else { Dim::new(0.3, 0.6) }))?;
    let lead_w = d.dim_or("lead_w", Some(Dim::new(0.3, 0.5)))?;
    let body_w = d.dim_or("body_w", Some(if three { Dim::new(1.2, 1.4) } else { Dim::new(1.5, 1.75) }))?;
    let body_l = d.dim_or("body_l", Some(Dim::new(2.8, 3.04)))?;
    d.note("defaults", json!(if three { "JEDEC TO-236 where not given" } else { "JEDEC MO-178 where not given" }));
    let f = gull(pitch, d.density);
    let (c, len, x) = lands(span, lead, lead_w, f);
    let x = fit_width(x, pitch);
    d.body = Some(((-body_w.max / 2.0, -body_l.max / 2.0, body_w.max / 2.0, body_l.max / 2.0), f.courtyard));
    let p = pitch;
    let pads: Vec<(&str, f64, f64)> = match pins {
        3 => vec![("1", -c, p), ("2", -c, -p), ("3", c, 0.0)],
        5 => vec![("1", -c, p), ("2", -c, 0.0), ("3", -c, -p), ("4", c, -p), ("5", c, p)],
        _ => vec![("1", -c, p), ("2", -c, 0.0), ("3", -c, -p), ("4", c, -p), ("5", c, 0.0), ("6", c, p)],
    };
    let mut it = Items::default();
    for (n, px, py) in pads {
        it.add(smd(n, mms(px, py), mms(len, x)));
    }
    let ty = body_l.max / 2.0 + 0.1;
    let bx = body_w.nom() / 2.0;
    it.line((-bx, ty), (bx, ty));
    it.line((-bx, -ty), (bx, -ty));
    pin1_marker(&mut it, d.body.map_or_else(Default::default, |b| b.0));
    Ok(it.finish(&format!("SOT-23-{pins}_P{pitch}mm"), &format!("SOT-23, {pins} pins, {}", d.density.standard())))
}

fn sot223(d: &mut Dims) -> Result<Footprint, String> {
    // JEDEC TO-261 AA.
    let pitch = d.num_or("pitch", Some(2.3))?;
    let span = d.dim_or("span", Some(Dim::new(6.7, 7.3)))?;
    let lead = d.dim_or("lead_len", Some(Dim::new(0.75, 1.1)))?;
    let lead_w = d.dim_or("lead_w", Some(Dim::new(0.6, 0.84)))?;
    let tab_w = d.dim_or("tab_w", Some(Dim::new(2.9, 3.18)))?;
    let body_w = d.dim_or("body_w", Some(Dim::new(3.3, 3.7)))?;
    let body_l = d.dim_or("body_l", Some(Dim::new(6.3, 6.7)))?;
    d.note("defaults", json!("JEDEC TO-261 where not given"));
    let f = gull(pitch, d.density);
    let (c, len, x) = lands(span, lead, lead_w, f);
    let x = fit_width(x, pitch);
    let (_, _, tx) = lands(span, lead, tab_w, f);
    d.body = Some(((-body_w.max / 2.0, -body_l.max / 2.0, body_w.max / 2.0, body_l.max / 2.0), f.courtyard));
    let mut it = Items::default();
    for (i, y) in [pitch, 0.0, -pitch].into_iter().enumerate() {
        it.add(smd(&(i + 1).to_string(), mms(-c, y), mms(len, x)));
    }
    it.add(smd("4", mms(c, 0.0), mms(len, tx)));
    let ty = body_l.max / 2.0 + 0.1;
    let bx = body_w.nom() / 2.0;
    it.line((-bx, ty), (bx, ty));
    it.line((-bx, -ty), (bx, -ty));
    pin1_marker(&mut it, d.body.map_or_else(Default::default, |b| b.0));
    Ok(it.finish("SOT-223-3_TabPin4", &format!("SOT-223, 3 leads and tab (pad 4), {}", d.density.standard())))
}

/// Pads on four sides, pin 1 at the top of the left side, counter-clockwise.
/// `land(pin)` gives each pad's (centre from the middle, length, width).
fn quad_pads(it: &mut Items, n: usize, pitch: f64, land: &dyn Fn(usize) -> (f64, f64, f64)) {
    let y0 = (n as f64 - 1.0) * pitch / 2.0;
    for i in 0..n {
        let (c, len, x) = land(i + 1);
        it.add(smd(&(i + 1).to_string(), mms(-c, y0 - i as f64 * pitch), mms(len, x)));
    }
    for i in 0..n {
        let (c, len, x) = land(n + i + 1);
        it.add(smd(&(n + i + 1).to_string(), mms(-y0 + i as f64 * pitch, -c), mms(x, len)));
    }
    for i in 0..n {
        let (c, len, x) = land(2 * n + i + 1);
        it.add(smd(&(2 * n + i + 1).to_string(), mms(c, -y0 + i as f64 * pitch), mms(len, x)));
    }
    for i in 0..n {
        let (c, len, x) = land(3 * n + i + 1);
        it.add(smd(&(3 * n + i + 1).to_string(), mms(y0 - i as f64 * pitch, c), mms(x, len)));
    }
}

/// Body corners as silk, stopping short of the pads.
fn corners(it: &mut Items, half_w: f64, half_h: f64) {
    for (sx, sy) in [(-1.0, 1.0), (1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
        let (x, y) = (sx * half_w, sy * half_h);
        it.line((x, y), (x - sx * 0.6, y));
        it.line((x, y), (x, y - sy * 0.6));
    }
}

/// An exposed pad with no paste of its own and `coverage` of its area opened as a grid of
/// paste windows, so the part does not float on a thick layer of solder.
fn exposed_pad(it: &mut Items, ep: (f64, f64), coverage: f64, name: &str) {
    it.add(pcb::Kind::Pad(Pad {
        name: name.into(),
        at: mms(0.0, 0.0),
        angle: 0.0,
        layer: Layer::Copper(0),
        shape: PadShape::Rect,
        size: mms(ep.0, ep.1),
        bottom: None,
        mid: None,
        mid_layers: None,
        expansion: Expansion { mask: None, paste: Some(-nm(ep.0.max(ep.1))), tented: Default::default() },
        hole: None,
        net: None,
    }));
    let (nx, ny) = ((ep.0 / 1.6).ceil().max(1.0), (ep.1 / 1.6).ceil().max(1.0));
    let k = coverage.sqrt();
    let (cw, ch) = (ep.0 / nx, ep.1 / ny);
    let (ww, wh) = (cw * k, ch * k);
    for i in 0..nx as usize {
        for j in 0..ny as usize {
            let cx = -ep.0 / 2.0 + cw * (i as f64 + 0.5);
            let cy = -ep.1 / 2.0 + ch * (j as f64 + 0.5);
            it.add(pcb::Kind::Fill { layer: Layer::TopPaste, a: mms(round(cx - ww / 2.0), round(cy - wh / 2.0)), b: mms(round(cx + ww / 2.0), round(cy + wh / 2.0)), angle: 0.0 });
        }
    }
}

fn no_lead(d: &mut Dims) -> Result<Footprint, String> {
    let dual = d.kind != "qfn";
    let pins = d.count("pins", None)?;
    if dual && (pins < 2 || !pins.is_multiple_of(2)) || !dual && (pins < 8 || !pins.is_multiple_of(4)) {
        return Err(format!("`{}` takes {} pins, not {pins}", d.kind, if dual { "an even number of" } else { "a multiple of 4 (8 or more)" }));
    }
    let pitch = d.num_or("pitch", None)?;
    let (body_w, body_l) = if dual { (d.dim("body_w")?, d.dim("body_l")?) } else {
        let b = d.dim("body")?;
        (b, b)
    };
    let lead = d.dim("lead_len")?;
    let lead_w = d.dim("lead_w")?;
    let ep = match d.get("ep") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let a: Vec<f64> = v.as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
            if a.len() != 2 || a.iter().any(|x| !x.is_finite() || *x <= 0.0) {
                return Err("`ep` is the exposed pad's nominal [width, height] in mm, such as [1.7, 1.7]".into());
            }
            d.note("ep", json!(a));
            Some((a[0], a[1]))
        }
    };
    // Datasheets number the exposed pad after the last pin (pin 37 of a 36-pin QFN); `ep_name`
    // keeps another name, such as "EP".
    let ep_name = match d.get("ep_name") {
        None | Some(Value::Null) => (pins + 1).to_string(),
        Some(Value::String(t)) if t.trim().is_empty() => (pins + 1).to_string(),
        Some(Value::String(t)) => t.trim().to_string(),
        Some(Value::Number(n)) if n.as_u64().is_some() => n.to_string(),
        Some(v) => return Err(format!("`ep_name` is the exposed pad's name, a number such as {} or text such as \"EP\"; got {v}", pins + 1)),
    };
    if ep.is_some() {
        if ep_name.parse::<usize>().is_ok_and(|n| (1..=pins).contains(&n)) {
            return Err(format!("`ep_name` {ep_name} is already one of the {pins} leads; the exposed pad is usually {} (or give \"EP\")", pins + 1));
        }
        d.note("ep_name", json!(ep_name));
    }
    let coverage = d.num_or("paste", Some(0.6))?;
    if !(0.3..=1.0).contains(&coverage) {
        return Err(format!("`paste` is the share of the exposed pad that gets paste, 0.3 to 1.0 (0.5 to 0.8 is usual), not {coverage}"));
    }
    let f = fillet(Leads::NoLead, d.density);
    d.body = Some(((-body_w.max / 2.0, -body_l.max / 2.0, body_w.max / 2.0, body_l.max / 2.0), f.courtyard));
    // A lead's land: (centre from the middle, length, width), its inner end kept clear of the exposed pad.
    let land = |lead: Dim, lead_w: Dim| -> Result<(f64, f64, f64), String> {
        // The width is trimmed to the pitch by the caller: a wide lead beside narrow ones may use their room.
        let (c, len, x) = lands(body_w, lead, lead_w, f);
        let Some(e) = ep else { return Ok((c, len, x)) };
        let outer = c + len / 2.0;
        let span = if dual { e.0 } else { e.0.max(e.1) };
        let inner = (c - len / 2.0).max(span / 2.0 + PAD_GAP);
        if e.0 > body_w.max || e.1 > body_l.max || outer - inner < 0.2 {
            return Err(format!("the exposed pad ({} × {} mm) does not fit between the leads; check `ep` and the package dimensions", e.0, e.1));
        }
        // Cap the preview work when all supplied package dimensions are implausibly large.
        if (e.0 / 1.6).ceil() * (e.1 / 1.6).ceil() > 10_000.0 {
            return Err("the exposed pad requires too many paste windows; check the dimensions in mm".into());
        }
        Ok(((outer + inner) / 2.0, outer - inner, x))
    };
    let (c, len, x) = land(lead, lead_w)?;
    let x = fit_width(x, pitch);
    // Leads that differ from the rest (wider ground leads, say): each group's numbers go through
    // the same equations.
    let overrides = d.get("lead_overrides").filter(|v| !v.is_null());
    let differ = match overrides {
        Some(v) => mixed::lead_overrides(v, pins, if dual { pins / 2 } else { pins / 4 }, pitch, x, (lead, lead_w), &land)?,
        None => Default::default(),
    };
    if let Some(v) = overrides {
        d.note("lead_overrides", v.clone());
    }
    let pad = |n: usize| differ.get(&n).copied().unwrap_or((c, len, x));
    let mut it = Items::default();
    if dual {
        let per = pins / 2;
        let y0 = (per as f64 - 1.0) * pitch / 2.0;
        for i in 0..per {
            let (c, len, x) = pad(i + 1);
            it.add(smd(&(i + 1).to_string(), mms(-c, y0 - i as f64 * pitch), mms(len, x)));
        }
        for i in 0..per {
            let (c, len, x) = pad(per + i + 1);
            it.add(smd(&(per + i + 1).to_string(), mms(c, -y0 + i as f64 * pitch), mms(len, x)));
        }
        let ty = (body_l.max / 2.0 + 0.1).max(y0 + x / 2.0 + 0.3);
        it.line((-body_w.nom() / 2.0, ty), (body_w.nom() / 2.0, ty));
        it.line((-body_w.nom() / 2.0, -ty), (body_w.nom() / 2.0, -ty));
        pin1_marker(&mut it, d.body.map_or_else(Default::default, |b| b.0));
    } else {
        quad_pads(&mut it, pins / 4, pitch, &pad);
        let h = body_w.max / 2.0 + 0.1;
        corners(&mut it, h, h);
        pin1_marker(&mut it, d.body.map_or_else(Default::default, |b| b.0));
    }
    if let Some(e) = ep {
        exposed_pad(&mut it, e, coverage, &ep_name);
    }
    let up = d.kind.to_uppercase();
    let ep_name = ep.map(|e| format!("-1EP_EP{}x{}mm", e.0, e.1)).unwrap_or_default();
    let name = format!("{up}-{pins}{ep_name}_{}x{}mm_P{pitch}mm", body_w.nom(), body_l.nom());
    Ok(it.finish(&name, &format!("{up}, {pins} pins, {pitch} mm pitch, {}", d.density.standard())))
}

fn qfp(d: &mut Dims) -> Result<Footprint, String> {
    let pins = d.count("pins", None)?;
    if pins < 16 || !pins.is_multiple_of(4) {
        return Err(format!("`qfp` takes a multiple of 4 pins, 16 or more, not {pins}"));
    }
    let pitch = d.num_or("pitch", None)?;
    let span = d.dim("span")?;
    let lead = d.dim("lead_len")?;
    let lead_w = d.dim("lead_w")?;
    let body = d.dim("body")?;
    let f = gull(pitch, d.density);
    let (c, len, x) = lands(span, lead, lead_w, f);
    let x = fit_width(x, pitch);
    d.body = Some(((-body.max / 2.0, -body.max / 2.0, body.max / 2.0, body.max / 2.0), f.courtyard));
    let n = pins / 4;
    let mut it = Items::default();
    quad_pads(&mut it, n, pitch, &|_| (c, len, x));
    let h = body.max / 2.0 + 0.1;
    corners(&mut it, h, h);
    pin1_marker(&mut it, d.body.map_or_else(Default::default, |b| b.0));
    Ok(it.finish(&format!("QFP-{pins}_{0}x{0}mm_P{pitch}mm", body.nom()), &format!("QFP, {pins} pins, {pitch} mm pitch, {}", d.density.standard())))
}

fn header(d: &mut Dims) -> Result<Footprint, String> {
    let pitch = d.num_or("pitch", Some(2.54))?;
    let (drill, pad) = match pitch {
        p if (p - 2.54).abs() < 0.01 => (1.0, 1.7),
        p if (p - 2.0).abs() < 0.01 => (0.8, 1.35),
        p if (p - 1.27).abs() < 0.01 => (0.65, 1.0),
        p => return Err(format!("`header` pitch is 2.54, 2.0 or 1.27 mm, not {p}")),
    };
    let rows = d.count("rows", Some(1))?;
    let cols = d.count("cols", None)?;
    if !(1..=2).contains(&rows) || cols == 0 || cols > 50 {
        return Err("`header` takes rows 1 or 2 and cols 1 to 50".into());
    }
    let drill = d.num_or("drill", Some(drill))?;
    let pad = d.num_or("pad", Some(pad))?;
    if pad < drill + 0.3 {
        return Err(format!("a {pad} mm pad round a {drill} mm drill leaves too thin a ring; make `pad` at least {} mm", drill + 0.3));
    }
    if pad > pitch - PAD_GAP {
        return Err(format!("{pad} mm pads at {pitch} mm pitch are too close; make `pad` at most {} mm", round(pitch - PAD_GAP)));
    }
    let mut it = Items::default();
    for r in 0..cols {
        for c in 0..rows {
            let n = r * rows + c + 1;
            it.add(tht(&n.to_string(), mms(c as f64 * pitch, -(r as f64) * pitch), nm(pad), nm(drill), n == 1));
        }
    }
    let e = pitch / 2.0 + 0.06;
    let (x0, x1, top, bottom) = (-e, (rows as f64 - 1.0) * pitch + e, e, -((cols - 1) as f64) * pitch - e);
    it.rect(x0, top, x1, bottom);
    d.body = Some(((x0, bottom, x1, top), d.density.pick(0.5, 0.25, 0.1)));
    Ok(it.finish(&format!("PinHeader_{rows}x{cols:02}_P{pitch}mm"), &format!("Pin header, {rows} x {cols}, {pitch} mm pitch")))
}

/// BGA row letters, skipping I, O, Q, S, X and Z as JEDEC does.
pub fn bga_row(i: usize) -> String {
    const L: &[u8] = b"ABCDEFGHJKLMNPRTUVWY";
    if i < L.len() { (L[i] as char).to_string() } else { format!("{}{}", L[i / L.len() - 1] as char, L[i % L.len()] as char) }
}

fn bga(d: &mut Dims) -> Result<Footprint, String> {
    let rows = d.count("rows", None)?;
    let cols = d.count("cols", None)?;
    let pitch = d.num_or("pitch", None)?;
    let ball = d.dim("ball")?;
    let body = d.dim("body")?;
    // Non-solder-mask-defined lands smaller than the nominal ball (IPC-7351B table 3-17):
    // 25 % for balls of 0.55 mm and more, 20 % for 0.4 to 0.55 mm, 15 % below.
    let b = ball.nom();
    let land = round(b * if b >= 0.55 { 0.75 } else if b >= 0.4 { 0.8 } else { 0.85 });
    if land > pitch - PAD_GAP {
        return Err(format!("{land} mm lands at {pitch} mm pitch are too close; check `ball` and `pitch`"));
    }
    d.note("land", json!(land));
    let mut it = Items::default();
    for r in 0..rows {
        for c in 0..cols {
            let at = ((c as f64 - (cols as f64 - 1.0) / 2.0) * pitch, ((rows as f64 - 1.0) / 2.0 - r as f64) * pitch);
            it.add(pcb::Kind::Pad(Pad { shape: PadShape::Round, ..pad_of(smd(&format!("{}{}", bga_row(r), c + 1), mms(at.0, at.1), mms(land, land))) }));
        }
    }
    let h = body.max / 2.0 + 0.1;
    it.rect(-h, h, h, -h);
    d.body = Some(((-body.max / 2.0, -body.max / 2.0, body.max / 2.0, body.max / 2.0), d.density.pick(2.0, 1.0, 0.5)));
    pin1_marker(&mut it, (-body.max / 2.0, -body.max / 2.0, body.max / 2.0, body.max / 2.0));
    Ok(it.finish(&format!("BGA-{}_{rows}x{cols}_{1}x{1}mm_P{pitch}mm", rows * cols, body.nom()), &format!("BGA, {rows} x {cols} balls, {pitch} mm pitch, {}", d.density.standard())))
}

fn pad_of(k: pcb::Kind) -> Pad {
    match k {
        pcb::Kind::Pad(p) => p,
        _ => unreachable!("smd makes a pad"),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// One dims example per kind, as the wizard and the command help show them.
    pub(crate) fn examples() -> Vec<(String, Footprint)> {
        let mut v = vec![];
        for (kind, _, ex) in KINDS {
            let dims: Value = serde_json::from_str(ex).unwrap();
            v.push((kind.to_string(), generate(kind, &dims).unwrap_or_else(|e| panic!("{kind}: {e}")).0));
        }
        for size in ["0201", "0402", "0805", "1206", "1210", "1812", "2010", "2512"] {
            v.push((format!("chip {size}"), generate("chip", &json!({"size": size})).unwrap().0));
        }
        for (kind, dims) in [("soic", json!({"pins": 16})), ("tssop", json!({"pins": 20})), ("msop", json!({"pins": 10})), ("sot23", json!({"pins": 5})), ("sot23", json!({"pins": 6})), ("header", json!({"pitch": 2.0, "rows": 2, "cols": 5})), ("header", json!({"pitch": 1.27, "rows": 2, "cols": 6})), ("osccc", serde_json::from_str::<Value>(YST310S).unwrap())] {
            v.push((format!("{kind} {dims}"), generate(kind, &dims).unwrap().0));
        }
        v
    }

    #[test]
    fn kinds_examples_only_use_names_dims_of_knows() {
        for (kind, _, ex) in KINDS {
            let dims: Value = serde_json::from_str(ex).unwrap();
            for key in dims.as_object().unwrap().keys() {
                assert!(dims_of(kind).contains(&key.as_str()), "{kind}: `{key}` is not in dims_of");
            }
        }
    }

    #[test]
    fn soic8_matches_the_ipc_sums() {
        // JEDEC MS-012: Z = 5.8 + 0.7 + rss(0.4) = 6.92, G = 2.98, X = 0.6.
        let (c, len, x) = lands(Dim::new(5.8, 6.2), Dim::new(0.4, 1.27), Dim::new(0.31, 0.51), GULL_WING);
        assert!((c - 2.475).abs() < 1e-9 && (len - 1.97).abs() < 1e-9 && (x - 0.6).abs() < 1e-9, "{c} {len} {x}");
    }

    #[test]
    fn dims_used_are_recorded_and_errors_say_what_to_give() {
        let (_, rec) = generate("soic", &json!({"pins": 8, "span": [5.8, 6.2]})).unwrap();
        assert_eq!(rec["dims"]["span"], json!([5.8, 6.2]));
        assert_eq!(rec["dims"]["lead_w"], json!([0.31, 0.51]));
        assert!(rec["dims"]["defaults"].as_str().unwrap().contains("MS-012"));
        let e = generate("qfp", &json!({"pins": 32})).unwrap_err();
        assert!(e.contains("pitch"), "{e}");
        assert!(generate("dip", &json!({})).unwrap_err().contains("soic"));
    }

    #[test]
    fn oversized_exposed_pad_height_is_rejected_before_building_paste_windows() {
        let dims = json!({"pins": 16, "pitch": 0.5, "body": 3.0,
            "lead_len": [0.3, 0.5], "lead_w": [0.18, 0.3], "ep": [1.7, 1e15]});
        assert!(generate("qfn", &dims).unwrap_err().contains("does not fit"));
    }

    #[test]
    fn exposed_pads_get_windowed_paste() {
        let (fp, _) = generate("qfn", &json!({"pins": 32, "pitch": 0.5, "body": [4.9, 5.1], "lead_len": [0.3, 0.5], "lead_w": [0.18, 0.3], "ep": [3.4, 3.4], "paste": 0.6})).unwrap();
        let windows: Vec<f64> = fp.items.iter().filter_map(|i| match &i.kind {
            pcb::Kind::Fill { layer: Layer::TopPaste, a, b, .. } => Some(((b.x - a.x) as f64 * (b.y - a.y) as f64) / 1e12),
            _ => None,
        }).collect();
        assert_eq!(windows.len(), 9);
        let share = windows.iter().sum::<f64>() / (3.4 * 3.4);
        assert!((share - 0.6).abs() < 0.03, "paste covers {share}");
        let ep = fp.items.iter().find_map(|i| match &i.kind { pcb::Kind::Pad(p) if p.name == "33" => Some(p), _ => None }).unwrap();
        assert!(ep.expansion.paste.unwrap() <= -ep.size.x, "the exposed pad itself gets no paste");
    }

    /// The exposed pad is numbered after the last lead, as datasheets do (pin 37 of the
    /// USB2514B's QFN-36); `ep_name` keeps "EP", and a lead's number is refused.
    #[test]
    fn the_exposed_pad_is_numbered_after_the_last_lead() {
        let name = |extra: Value| {
            let mut dims = json!({"pins": 36, "pitch": 0.5, "body": [5.9, 6.1], "lead_len": [0.5, 0.75], "lead_w": [0.18, 0.3], "ep": [3.7, 3.7]});
            dims.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            generate("qfn", &dims).map(|(fp, rec)| {
                let at_centre = fp.items.iter().find_map(|i| match &i.kind { pcb::Kind::Pad(p) if p.at.x == 0 && p.at.y == 0 => Some(p.name.clone()), _ => None });
                (at_centre.unwrap(), rec["dims"]["ep_name"].clone())
            })
        };
        assert_eq!(name(json!({})).unwrap(), ("37".to_string(), json!("37")));
        assert_eq!(name(json!({"ep_name": ""})).unwrap().0, "37");
        assert_eq!(name(json!({"ep_name": "EP"})).unwrap().0, "EP");
        assert_eq!(name(json!({"ep_name": 49})).unwrap().0, "49");
        let e = name(json!({"ep_name": 12})).unwrap_err();
        assert!(e.contains("37") && e.contains("EP"), "{e}");
        let (dfn, _) = generate("dfn", &json!({"pins": 8, "pitch": 0.5, "body_w": [1.9, 2.1], "body_l": [1.9, 2.1], "lead_len": [0.3, 0.5], "lead_w": [0.2, 0.3], "ep": [0.9, 1.6]})).unwrap();
        assert!(dfn.items.iter().any(|i| matches!(&i.kind, pcb::Kind::Pad(p) if p.name == "9")));
    }

    #[test]
    fn generated_footprints_have_courtyards_and_pass_drc_alone() {
        use coppercraft_model::geom::{BoardPlacement, pt};
        let mut failures = vec![];
        for (what, fp) in examples() {
            if !fp.items.iter().any(|i| matches!(&i.kind, pcb::Kind::Track { layer, .. } if *layer == Layer::COURTYARD)) {
                failures.push(format!("{what}: no courtyard"));
            }
            let mut b = pcb::Board::default();
            let (lo, hi) = (pt(nm(0.0), nm(0.0)), pt(nm(100.0), nm(100.0)));
            let c = [lo, pt(hi.x, lo.y), hi, pt(lo.x, hi.y)];
            b.outline = (0..4).map(|i| pcb::Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
            b.components.push(pcb::Component { part: Default::default(), id: coppercraft_model::Id(1), origin: None, designator: "U1".into(), placement: BoardPlacement { at: pt(nm(50.0), nm(50.0)), rotation: 0.0, mirror: false }, footprint: fp, params: vec![], unique_id: String::new(), locked: false }.into());
            for v in coppercraft_drc::check(&b).into_iter().filter(|v| v.kind != coppercraft_drc::Kind::MaskSliver) {
                failures.push(format!("{what}: {}", v.message));
            }
        }
        assert!(failures.is_empty(), "{} problems:\n{}", failures.len(), failures.iter().take(30).cloned().collect::<Vec<_>>().join("\n"));
    }

    /// IPC-7351B zero orientation (level A), the one KiCad's library uses and the JLCPCB CPL
    /// offsets in coppercraft-outjob's jlc.rs are measured against: pin 1 at the top of the left side for
    /// dual and quad packages, numbered counter-clockwise; pad 1 on the left for chips; pin 1 or A1
    /// top left for headers and BGAs. Y is up.
    #[test]
    fn pin_1_sits_where_ipc_7351b_zero_orientation_puts_it() {
        let pads = |fp: &Footprint| fp.items.iter().filter_map(|i| match &i.kind { pcb::Kind::Pad(p) => Some((p.name.clone(), p.at.x, p.at.y)), _ => None }).collect::<Vec<_>>();
        let usb2514b = json!({"pins": 36, "pitch": 0.5, "body": [5.9, 6.1], "lead_len": [0.5, 0.75], "lead_w": [0.18, 0.3], "ep": [3.7, 3.7]});
        let son = json!({"pins": 8, "pitch": 0.65, "body_w": [2.9, 3.1], "body_l": [2.9, 3.1], "lead_len": [0.3, 0.5], "lead_w": [0.25, 0.35]});
        let extra = [("qfn 36", generate("qfn", &usb2514b).unwrap().0), ("son 8", generate("son", &son).unwrap().0)];
        let mut checked = std::collections::BTreeSet::new();
        for (what, fp) in examples().into_iter().chain(extra.map(|(w, f)| (w.to_string(), f))) {
            let kind = what.split(' ').next().unwrap().to_string();
            let all = pads(&fp);
            let at = |n: &str| all.iter().find(|p| p.0 == n).map(|p| (p.1, p.2)).unwrap_or_else(|| panic!("{what}: no pad {n}"));
            let (left, top) = (all.iter().map(|p| p.1).min().unwrap(), all.iter().map(|p| p.2).max().unwrap());
            match kind.as_str() {
                "chip" => {
                    let (p1, p2) = (at("1"), at("2"));
                    assert!(p1.0 < 0 && p1.1 == 0 && p2.0 > 0, "{what}: pad 1 at {p1:?} is not on the left");
                }
                "osccc" | "sodfl" => {
                    // The drawings' top views: pad 1 bottom left, counter-clockwise (2 pads: 1 on the left).
                    let (p1, p2) = (at("1"), at("2"));
                    assert!(p1.0 < 0 && p1.0 == left && p2.0 > 0 && p2.1 == p1.1, "{what}: pad 1 at {p1:?}, pad 2 at {p2:?}");
                    if all.len() == 4 {
                        assert!(p1.1 < 0 && at("3") == (-p1.0, -p1.1) && at("4") == (p1.0, -p1.1), "{what}: pads are not counter-clockwise from bottom left");
                    }
                }
                "header" | "bga" => {
                    let p1 = at(if kind == "bga" { "A1" } else { "1" });
                    assert_eq!(p1, (left, top), "{what}: pin 1 is not top left");
                }
                "usbc" => {
                    // Seen from the component side with the opening at the bottom: A1/B12 is the
                    // leftmost contact, and the contacts sit above the middle.
                    let xs: Vec<i64> = ["A1B12", "A4B9", "B8", "A5", "B7", "A6", "A7", "B6", "A8", "B5", "B4A9", "B1A12"].iter().map(|n| at(n).0).collect();
                    assert!(xs.windows(2).all(|w| w[0] < w[1]) && at("A1B12").1 > 0, "{what}: contacts out of order {xs:?}");
                }
                _ => {
                    // Leads only: an exposed pad sits at the origin.
                    let leads: Vec<_> = all.iter().filter(|p| p.1 != 0 || p.2 != 0).collect();
                    let (p1, p2) = (at("1"), at("2"));
                    assert!(p1.0 < 0 && p1.1 > 0 && p1.0 == left, "{what}: pin 1 at {p1:?} is not on the left side, above the middle");
                    assert!(leads.iter().filter(|p| p.1 == p1.0).all(|p| p.2 <= p1.1), "{what}: pin 1 is not the top of the left side");
                    assert!(p2.0 == p1.0 && p2.1 < p1.1, "{what}: pin 2 at {p2:?} is not below pin 1 (counter-clockwise)");
                    if kind == "qfn" || kind == "qfp" {
                        let last = leads.iter().filter_map(|p| p.0.parse::<usize>().ok()).max().unwrap();
                        assert_eq!(at(&last.to_string()).1, top, "{what}: pin {last} is not on the top side (counter-clockwise)");
                    }
                }
            }
            checked.insert(kind);
        }
        for (kind, _, _) in KINDS {
            assert!(checked.contains(*kind), "no orientation check for `{kind}`");
        }
    }
}

#[cfg(test)]
mod against_kicad {
    use super::*;

    fn pads(kind: &str, dims: Value) -> Vec<(String, f64, f64, f64, f64)> {
        let (fp, _) = generate(kind, &dims).unwrap();
        fp.items.iter().filter_map(|i| match &i.kind {
            pcb::Kind::Pad(p) => Some((p.name.clone(), p.at.x as f64 / 1e6, p.at.y as f64 / 1e6, p.size.x as f64 / 1e6, p.size.y as f64 / 1e6)),
            _ => None,
        }).collect()
    }

    /// KiCad 10's own footprints (IPC-7351B nominal by its generator), pad centre x and size,
    /// against ours from the JEDEC defaults. Differences of up to 0.1 mm come from KiCad's
    /// generator using slightly different lead ranges.
    #[test]
    fn close_to_kicads_footprints() {
        let cases = [
            ("soic", json!({"pins": 8}), "1", 2.475, 1.95, 0.6),
            ("tssop", json!({"pins": 14}), "1", 2.8625, 1.475, 0.4),
            ("msop", json!({"pins": 8}), "1", 2.1125, 1.625, 0.4),
            ("chip", json!({"size": "0603"}), "1", 0.825, 0.8, 0.95),
            ("chip", json!({"size": "0805"}), "1", 0.9125, 1.025, 1.4),
            ("chip", json!({"size": "2512"}), "1", 2.9625, 1.225, 3.35),
        ];
        let mut out = vec![];
        for (kind, dims, pin, cx, len, w) in cases {
            let p = pads(kind, dims.clone()).into_iter().find(|p| p.0 == pin).unwrap();
            let d = ((p.1.abs() - cx).abs(), (p.3 - len).abs(), (p.4 - w).abs());
            println!("{kind} {dims}: ours x {:.4} {:.3}x{:.3}, KiCad x {cx} {len}x{w}, diff {:.3} {:.3} {:.3}", p.1.abs(), p.3, p.4, d.0, d.1, d.2);
            if d.0 > 0.1 || d.1 > 0.15 || d.2 > 0.1 {
                out.push(format!("{kind} {dims}"));
            }
        }
        assert!(out.is_empty(), "far from KiCad: {out:?}");
    }
}

/// Pad positions from real package drawings, worked by hand from the IPC-7351B equations at
/// each density level, and the pinout the drawing shows (pin 1 top left, counter-clockwise).
#[cfg(test)]
mod against_datasheets {
    use super::*;

    fn pads(fp: &Footprint) -> Vec<(String, f64, f64, f64, f64)> {
        fp.items.iter().filter_map(|i| match &i.kind {
            pcb::Kind::Pad(p) => Some((p.name.clone(), p.at.x as f64 / 1e6, p.at.y as f64 / 1e6, p.size.x as f64 / 1e6, p.size.y as f64 / 1e6)),
            _ => None,
        }).collect()
    }

    fn courtyard(fp: &Footprint) -> (f64, f64, f64, f64) {
        let mut r = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for i in &fp.items {
            if let pcb::Kind::Track { layer, a, b, .. } = &i.kind
                && *layer == Layer::COURTYARD
            {
                for p in [a, b] {
                    let (x, y) = (p.x as f64 / 1e6, p.y as f64 / 1e6);
                    r = (r.0.min(x), r.1.min(y), r.2.max(x), r.3.max(y));
                }
            }
        }
        r
    }

    /// Every `(pad, x, y, w, h)` expected is found within 1 um.
    fn check(what: &str, fp: &Footprint, want: &[(&str, f64, f64, f64, f64)]) {
        let got = pads(fp);
        for w in want {
            let p = got.iter().find(|p| p.0 == w.0).unwrap_or_else(|| panic!("{what}: no pad {}", w.0));
            let d = [(p.1 - w.1).abs(), (p.2 - w.2).abs(), (p.3 - w.3).abs(), (p.4 - w.4).abs()];
            assert!(d.iter().all(|d| *d < 1e-3), "{what} pad {}: got ({:.4}, {:.4}) {:.3} x {:.3}, want ({}, {}) {} x {}", w.0, p.1, p.2, p.3, p.4, w.1, w.2, w.3, w.4);
        }
    }

    /// TI D0008A (SOIC-8): E 5.80 to 6.20, L 0.40 to 1.27, b 0.31 to 0.51, e 1.27,
    /// E1 3.80 to 4.00, D 4.80 to 5.00.
    #[test]
    fn soic8_ti_d0008a_at_each_density() {
        let dims = json!({"pins": 8, "pitch": 1.27, "span": [5.8, 6.2], "lead_len": [0.4, 1.27], "lead_w": [0.31, 0.51], "body_w": [3.8, 4.0], "body_l": [4.8, 5.0]});
        // (density, pad centre x, pad length, pad width, courtyard half width, half height)
        for (dn, c, len, w, cx, cy) in [(Density::Most, 2.525, 2.27, 0.64, 4.2, 3.0), (Density::Nominal, 2.475, 1.97, 0.6, 3.75, 2.75), (Density::Least, 2.425, 1.67, 0.56, 3.4, 2.6)] {
            let (fp, rec) = generate_at("soic", &dims, dn).unwrap();
            let y = 1.905;
            check(&format!("SOIC-8 {}", dn.letter()), &fp, &[("1", -c, y, len, w), ("4", -c, -y, len, w), ("5", c, -y, len, w), ("8", c, y, len, w)]);
            let r = courtyard(&fp);
            // At densities B and C the pin 1 dot reaches past the IPC courtyard, which grows to hold it.
            let top = cy + match dn { Density::Most => 0.0, Density::Nominal => 0.15, Density::Least => 0.25 };
            assert!((r.0 + cx).abs() < 1e-4 && (r.2 - cx).abs() < 1e-4 && (r.1 + cy).abs() < 1e-4 && (r.3 - top).abs() < 1e-4, "{}: courtyard {r:?}, want {cx} x {cy}", dn.letter());
            assert_eq!(rec["density"], dn.letter());
        }
    }

    /// TI DBV0005A (SOT-23-5): E 2.60 to 3.00, L 0.30 to 0.60, b 0.30 to 0.50, e 0.95.
    /// Pin 1 top left, 2 and 3 below it, 4 bottom right, 5 top right.
    #[test]
    fn sot23_5_ti_dbv0005a() {
        let dims = json!({"pins": 5, "pitch": 0.95, "span": [2.6, 3.0], "lead_len": [0.3, 0.6], "lead_w": [0.3, 0.5], "body_w": [1.45, 1.75], "body_l": [2.75, 3.05]});
        let (fp, _) = generate("sot23", &dims).unwrap();
        let (c, len, w) = (1.155, 1.41, 0.59);
        check("SOT-23-5", &fp, &[("1", -c, 0.95, len, w), ("2", -c, 0.0, len, w), ("3", -c, -0.95, len, w), ("4", c, -0.95, len, w), ("5", c, 0.95, len, w)]);
    }

    /// TI DBZ0003A (SOT-23-3), drawing 4214838/F in https://www.ti.com/lit/ds/symlink/tlv431.pdf:
    /// E 2.10 to 2.64, L 0.20 to 0.60, b 0.30 to 0.50, pins 1 and 2 1.9 apart (e 0.95).
    /// Pin 1 top left, 2 bottom left, 3 right middle.
    #[test]
    fn sot23_3_ti_dbz0003a() {
        let dims = json!({"pins": 3, "pitch": 0.95, "span": [2.1, 2.64], "lead_len": [0.2, 0.6], "lead_w": [0.3, 0.5], "body_w": [1.2, 1.4], "body_l": [2.8, 3.04]});
        let (fp, _) = generate("sot23", &dims).unwrap();
        let (c, len, w) = (0.955, 1.44, 0.59);
        check("SOT-23-3", &fp, &[("1", -c, 0.95, len, w), ("2", -c, -0.95, len, w), ("3", c, 0.0, len, w)]);
    }

    /// TI DBV0006A (SOT-23-6), drawing 4214840/G in https://www.ti.com/lit/ds/symlink/tlv9061.pdf:
    /// E 2.60 to 3.00, L 0.30 to 0.60, b 0.25 to 0.50, e 0.95.
    /// Pin 1 top left, 2 and 3 below it, 4 bottom right, 5 and 6 above it.
    #[test]
    fn sot23_6_ti_dbv0006a() {
        let dims = json!({"pins": 6, "pitch": 0.95, "span": [2.6, 3.0], "lead_len": [0.3, 0.6], "lead_w": [0.25, 0.5], "body_w": [1.45, 1.75], "body_l": [2.75, 3.05]});
        let (fp, _) = generate("sot23", &dims).unwrap();
        let (c, len, w) = (1.155, 1.41, 0.58);
        check("SOT-23-6", &fp, &[("1", -c, 0.95, len, w), ("2", -c, 0.0, len, w), ("3", -c, -0.95, len, w), ("4", c, -0.95, len, w), ("5", c, 0.0, len, w), ("6", c, 0.95, len, w)]);
    }

    /// TI RGT0016C (VQFN-16, 3 x 3 mm): D = E 2.90 to 3.10, e 0.5, L 0.30 to 0.50,
    /// b 0.18 to 0.30, thermal pad 1.68 x 1.68. The inner pad ends keep 0.2 mm from the
    /// thermal pad, so the lands are 0.825 long, centred 1.4525 out.
    #[test]
    fn qfn16_ti_rgt0016c_with_its_thermal_pad() {
        let dims = json!({"pins": 16, "pitch": 0.5, "body": [2.9, 3.1], "lead_len": [0.3, 0.5], "lead_w": [0.18, 0.3], "ep": [1.68, 1.68]});
        let (fp, _) = generate("qfn", &dims).unwrap();
        let (c, len, w) = (1.4525, 0.825, 0.26);
        check("QFN-16", &fp, &[("1", -c, 0.75, len, w), ("4", -c, -0.75, len, w), ("5", -0.75, -c, w, len), ("9", c, -0.75, len, w), ("13", 0.75, c, w, len), ("16", -0.75, c, w, len), ("17", 0.0, 0.0, 1.68, 1.68)]);
    }

    /// TI DQA0010A (USON-10, TPD4E05U06): D 0.9 to 1.1 across the leads, E 2.4 to 2.6,
    /// e 0.5, L 0.30 to 0.43, b 0.15 to 0.25 except the ground leads 3 and 8 at 0.35 to
    /// 0.45. TI's land is 0.2 wide with 0.4 for leads 3 and 8; the IPC wide land (0.42) is
    /// trimmed to 0.38 so it keeps 0.2 mm from its 0.22 neighbours.
    #[test]
    fn uson10_ti_dqa0010a_with_wide_ground_leads() {
        let dims = json!({"pins": 10, "pitch": 0.5, "body_w": [0.9, 1.1], "body_l": [2.4, 2.6], "lead_len": [0.3, 0.43], "lead_w": [0.15, 0.25],
            "lead_overrides": [{"pins": [3, 8], "lead_w": [0.35, 0.45]}]});
        let (fp, rec) = generate("dfn", &dims).unwrap();
        let (c, len) = (0.46, 0.81);
        check("USON-10", &fp, &[("1", -c, 1.0, len, 0.22), ("2", -c, 0.5, len, 0.22), ("3", -c, 0.0, len, 0.38), ("4", -c, -0.5, len, 0.22),
            ("6", c, -1.0, len, 0.22), ("8", c, 0.0, len, 0.38), ("10", c, 1.0, len, 0.22)]);
        assert_eq!(rec["dims"]["lead_overrides"], dims["lead_overrides"]);
        // Two wide leads side by side keep their own widths (each already fits the pitch).
        let (fp, _) = generate("dfn", &json!({"pins": 10, "pitch": 0.5, "body_w": [0.9, 1.1], "body_l": [2.4, 2.6], "lead_len": [0.3, 0.43], "lead_w": [0.15, 0.25],
            "lead_overrides": [{"pins": [2, 3], "lead_w": [0.25, 0.3]}]})).unwrap();
        check("USON-10 pair", &fp, &[("2", -c, 0.5, len, 0.29), ("3", -c, 0.0, len, 0.29), ("1", -c, 1.0, len, 0.22)]);
        // A fractional pitch: the wide override is capped without rounding up, so both gaps stay at 0.2 mm or more.
        let (fp, _) = generate("dfn", &json!({"pins": 10, "pitch": 0.503, "body_w": [0.9, 1.1], "body_l": [2.4, 2.6], "lead_len": [0.3, 0.43], "lead_w": [0.15, 0.25],
            "lead_overrides": [{"pins": [3], "lead_w": [0.35, 0.45]}]})).unwrap();
        let got = pads(&fp);
        let w = |n: &str| got.iter().find(|p| p.0 == n).unwrap().4;
        let gap = |a: &str, b: &str| 0.503 - (w(a) + w(b)) / 2.0;
        assert!(gap("2", "3") >= 0.2 - 1e-9 && gap("3", "4") >= 0.2 - 1e-9, "{} {}", gap("2", "3"), gap("3", "4"));
        let bad = |o: Value| generate("dfn", &json!({"pins": 10, "pitch": 0.5, "body_w": [0.9, 1.1], "body_l": [2.4, 2.6], "lead_len": [0.3, 0.43], "lead_w": [0.15, 0.25], "lead_overrides": o})).unwrap_err();
        assert!(bad(json!([{"pins": [11], "lead_w": 0.4}])).contains("from 1 to 10"));
        assert!(bad(json!([{"pins": [3], "lead_w": 0.4}, {"pins": [3], "lead_w": 0.3}])).contains("more than one"));
        assert!(bad(json!({"pins": [3]})).contains("is a list"));
    }

    /// A 0603 thick-film chip resistor drawing: L 1.60 +/- 0.10, W 0.80 +/- 0.10,
    /// terminal 0.30 +/- 0.20.
    #[test]
    fn chip_0603_at_each_density() {
        let dims = json!({"body_l": [1.5, 1.7], "body_w": [0.7, 0.9], "terminal": [0.1, 0.5]});
        for (dn, c, len, w) in [(Density::Most, 0.88, 1.07, 1.03), (Density::Nominal, 0.78, 0.87, 0.93), (Density::Least, 0.68, 0.67, 0.83)] {
            let (fp, _) = generate_at("chip", &dims, dn).unwrap();
            check(&format!("0603 {}", dn.letter()), &fp, &[("1", -c, 0.0, len, w), ("2", c, 0.0, len, w)]);
        }
    }

    #[test]
    fn density_names_and_courtyards_shrink_from_a_to_c() {
        assert_eq!(Density::parse("a").unwrap(), Density::Most);
        assert_eq!(Density::parse("Nominal").unwrap(), Density::Nominal);
        assert_eq!(Density::parse("C").unwrap(), Density::Least);
        assert!(Density::parse("D").unwrap_err().contains("A (most)"));
        for (kind, ex) in KINDS.iter().map(|k| (k.0, serde_json::from_str::<Value>(k.2).unwrap())) {
            let w: Vec<f64> = [Density::Most, Density::Nominal, Density::Least].iter().map(|d| {
                let r = courtyard(&generate_at(kind, &ex, *d).unwrap().0);
                r.2 - r.0
            }).collect();
            assert!(w[0] > w[1] && w[1] > w[2], "{kind}: courtyard widths {w:?}");
        }
    }
}
