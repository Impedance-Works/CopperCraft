//! What a part is, read from its footprint's name and its designator, for the body it gets when
//! it has no 3D model. A part that says too little gets a plain grey block, never the shape of
//! some other part. Lengths are millimetres, each from the drawing named beside it.

use coppercraft_model::pcb::{Component, Pad};

use crate::bodies::pads;
use crate::cases;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Resistor,
    Ceramic,
    Tantalum,
    /// An aluminium electrolytic capacitor in its can.
    Can,
    Led,
    Inductor,
    Diode,
    Fuse,
    Button,
    /// A flat cable connector.
    Ffc,
    /// An HDMI type A socket lying on the board.
    Hdmi,
    /// A wire to board plug, `side` when the cable goes in along the board.
    Plug { side: bool },
    /// An IC, transistor or other moulded part with leads.
    Chip,
    Unknown,
}

/// The package bodies of two-lead diodes: length, width and height, nominal.
const DIODES: [(&str, (f64, f64, f64)); 5] = [
    ("SMA", (4.32, 2.60, 2.10)),      // onsemi 98AON04079D issue J
    ("SMB", (4.32, 3.56, 2.30)),      // onsemi 98ASB42669B
    ("SMC", (6.88, 5.90, 2.28)),      // onsemi 98AON97675F, the middle of its limits
    ("SOD-123", (2.69, 1.60, 1.17)),  // onsemi 98ASB42927B issue H
    ("SOD-323", (1.70, 1.25, 0.90)),  // onsemi 98ASB17533C issue L
];

/// Lead diodes: length and diameter, the middle of the limits.
const AXIAL: [(&str, (f64, f64)); 2] = [
    ("DO-41", (4.65, 2.35)), // onsemi 98ASB42045B issue U
    ("DO-35", (3.81, 1.72)), // onsemi 98AON13443G issue O
];

/// JST plugs by series, top entry then side entry: how tall each stands.
/// From pages 3 and 4 of JST's PH catalogue sheet and page 3 of its SH sheet.
const JST: [(&str, f64, f64); 3] = [("-PH-SM", 6.6, 5.5), ("-PH-", 6.0, 4.8), ("-SRSS-", 4.3, 2.95)];

/// The letters a designator starts with.
fn prefix(c: &Component) -> String {
    c.designator.chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_ascii_uppercase()
}

pub(crate) fn words(name: &str) -> impl Iterator<Item = &str> {
    name.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty())
}

pub(crate) fn kind(c: &Component) -> Kind {
    let name = c.footprint.name.to_ascii_uppercase();
    named(&name, &prefix(c))
}

/// SMA and SMB are diode packages and coaxial connectors: a connector's designator settles it.
fn named(name: &str, prefix: &str) -> Kind {
    let plug = matches!(prefix, "J" | "P" | "CN" | "X");
    by_name(name).filter(|k| !(plug && *k == Kind::Diode)).unwrap_or_else(|| by_designator(prefix))
}

fn by_name(name: &str) -> Option<Kind> {
    let has = |list: &[&str]| list.iter().any(|s| name.contains(s));
    let word = |list: &[&str]| words(name).any(|w| list.contains(&w));
    let first = words(name).next().unwrap_or_default();
    let starts = |list: &[&str]| list.iter().any(|s| first.starts_with(s));
    Some(if has(&["FFC", "FPC"]) {
        Kind::Ffc
    } else if name.contains("HDMI_A_") && !name.contains("VERTICAL") {
        Kind::Hdmi
    } else if let Some(side) = plug_side(name) {
        Kind::Plug { side }
    } else if word(&["LED"]) || starts(&["LED"]) {
        Kind::Led
    } else if has(&["CP_ELEC", "CP_RADIAL", "CAPAE"]) {
        Kind::Can
    } else if has(&["TANT", "CP_EIA"]) || starts(&["CAPMP"]) {
        Kind::Tantalum
    } else if first == "D" || has(&["SOD-", "SOD1", "SOD3", "SOD5", "DO-214", "DO-35", "DO-41", "MELF"]) && !starts(&["R"]) || word(&["SMA", "SMB", "SMC"]) && first.len() == 3 || starts(&["DIOM", "DIOC"]) {
        Kind::Diode
    } else if has(&["SW_PUSH", "TACT", "BUTTON"]) {
        Kind::Button
    } else if first == "R" || starts(&["RESC", "RESM"]) {
        Kind::Resistor
    } else if first == "C" || starts(&["CAPC"]) {
        Kind::Ceramic
    } else if first == "L" || starts(&["INDC", "INDM", "INDUCTOR"]) {
        Kind::Inductor
    } else if matches!(first, "F" | "FUSE") || starts(&["FUSC", "FUSM"]) {
        Kind::Fuse
    } else if has(&["SOT", "SOIC", "SOP", "QFP", "QFN", "DFN", "SON", "LGA", "BGA", "SC-70", "SC70", "DIP-", "PDIP", "PLCC"]) || first.starts_with("DIP") || cased(name, "TO") || cased(name, "SO") {
        Kind::Chip
    } else {
        return None;
    })
}

/// Whether the name starts with a case code: `TO-220` and `TO220`, not `TOUCH`.
pub(crate) fn cased(name: &str, code: &str) -> bool {
    words(name).next().and_then(|w| w.strip_prefix(code)).is_some_and(|r| r.chars().all(|c| c.is_ascii_digit()))
}

fn by_designator(prefix: &str) -> Kind {
    match prefix {
        "R" => Kind::Resistor,
        "C" => Kind::Ceramic,
        "L" | "FB" => Kind::Inductor,
        "D" => Kind::Diode,
        "LED" => Kind::Led,
        "F" => Kind::Fuse,
        "U" | "IC" | "Q" | "VR" => Kind::Chip,
        _ => Kind::Unknown,
    }
}

/// Whether a wire to board plug takes its cable from the side, by the way its name says
/// it lies or by JST's model number (`S4B-PH`, `SM04B-SRSS` from the side, `B4B-PH`, `BM04B-SRSS`
/// from above). `None` when it is no such plug, or does not say.
fn plug_side(name: &str) -> Option<bool> {
    let model = words(name).find_map(|w| {
        let digits = w.strip_suffix('B')?.trim_start_matches(|c: char| c.is_ascii_alphabetic());
        let head = &w[..w.len() - 1 - digits.len()];
        let number = !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit());
        match head {
            "S" | "SM" if number => Some(true),
            "B" | "BM" if number => Some(false),
            _ => None,
        }
    });
    let jst = name.contains("JST") || (model.is_some() && JST.iter().any(|j| name.contains(j.0)));
    if !jst {
        return None;
    }
    if name.contains("HORIZONTAL") { Some(true) } else if name.contains("VERTICAL") { Some(false) } else { model }
}

/// The body of a diode package: length, width and height.
pub(crate) fn diode_size(name: &str) -> Option<(f64, f64, f64)> {
    DIODES.iter().find(|d| if d.0.len() == 3 { words(name).any(|w| w == d.0) } else { name.contains(d.0) }).map(|d| d.1)
}

/// The length and diameter of a part that lies on its two leads: from the name
/// (`..._L6.3mm_D2.5mm_...`) or the diode case's drawing.
pub(crate) fn axial_size(name: &str) -> Option<(f64, f64)> {
    let named = || Some((lettered(name, 'L')?, lettered(name, 'D')?));
    named().or_else(|| AXIAL.iter().find(|a| name.contains(a.0)).map(|a| a.1))
}

/// A tantalum capacitor's length, width and height from its EIA code (`7343-31` is 7.3 x 4.3 x 3.1).
pub(crate) fn tantalum_size(name: &str) -> Option<(f64, f64, f64)> {
    let w: Vec<&str> = words(name).collect();
    let number = |s: &str, n: usize| (s.len() == n).then(|| s.parse::<f64>().ok()).flatten();
    w.windows(2).find_map(|p| {
        let (size, tall) = (number(p[0], 4)?, number(p[1], 2)?);
        Some(((size / 100.0).floor() / 10.0, (size % 100.0) / 10.0, tall / 10.0))
    })
}

/// An electrolytic can's diameter, and its height where the name has it (`CP_Elec_6.3x7.7`,
/// `CP_Radial_D8mm_P5.00mm`).
pub(crate) fn can_size(name: &str) -> Option<(f64, Option<f64>)> {
    name.split('_').find_map(|t| {
        let (d, h) = t.split_once('X')?;
        Some((positive(d)?, Some(positive(h.trim_end_matches("MM"))?)))
    }).or_else(|| Some((lettered(name, 'D')?, None)))
}

/// The millimetres behind a letter in an underscored name: 2.54 for `P` in `..._P2.54MM_...`.
pub(crate) fn lettered(name: &str, letter: char) -> Option<f64> {
    name.split('_').find_map(|t| positive(t.strip_prefix(letter)?.strip_suffix("MM")?))
}

fn positive(s: &str) -> Option<f64> {
    s.parse().ok().filter(|v: &f64| *v > 0.0 && *v < 100.0)
}

/// How tall a part of this kind stands, when its name or the drawing of its package says.
pub(crate) fn height(c: &Component) -> Option<f64> {
    let name = c.footprint.name.to_ascii_uppercase();
    match kind(c) {
        Kind::Chip => cases::height(c, &pads(c)),
        Kind::Tantalum => tantalum_size(&name).map(|s| s.2),
        Kind::Can => can_size(&name)?.1,
        Kind::Diode | Kind::Resistor => diode_size(&name).map(|s| s.2).or_else(|| axial_size(&name).map(|s| s.1)),
        Kind::Plug { side } => JST.iter().find(|j| name.contains(j.0)).map(|j| if side { j.2 } else { j.1 }),
        Kind::Hdmi => Some(6.18), // Switchcraft RAHHD19TR rev A
        Kind::Unknown if lying_header(&name) => Some(lettered(&name, 'P')? * if name.contains("_2X") { 2.0 } else { 1.0 }),
        _ => None,
    }
}

/// Whether the name is a pin header whose posts lie along the board.
pub(crate) fn lying_header(name: &str) -> bool {
    name.contains("HEADER") && (name.contains("HORIZONTAL") || name.contains("RIGHTANGLE"))
}

/// Whether the part is only a pattern on the board, with nothing standing on it.
pub(crate) fn only_copper(c: &Component) -> bool {
    let name = c.footprint.name.to_ascii_uppercase();
    ["FIDUCIAL", "TESTPOINT_PAD", "TESTPOINT_THTPAD", "MOUNTINGHOLE", "SOLDERJUMPER", "NETTIE"].iter().any(|s| name.starts_with(s))
}

/// Which of a diode's or capacitor's two pads has the band: the cathode, or a polarised
/// capacitor's positive end. Pad 1 unless the pads have letters; none on a two-way part.
pub(crate) fn banded<'a>(name: &str, ps: &[&'a Pad]) -> Option<&'a Pad> {
    if name.contains("TWOWAY") {
        return None;
    }
    ps.iter().find(|p| matches!(p.name.as_str(), "K" | "C")).or_else(|| ps.iter().find(|p| p.name == "1")).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is(name: &str, designator: &str) -> Kind {
        named(&name.to_ascii_uppercase(), designator)
    }

    #[test]
    fn a_part_is_what_its_name_or_designator_says() {
        for (name, d, want) in [
            ("R_0603_1608Metric", "R", Kind::Resistor),
            ("Chip_0603_1608Metric", "R", Kind::Resistor),
            ("Chip_0603_1608Metric", "C", Kind::Ceramic),
            ("Chip_LED_0603_1608Metric", "D", Kind::Led),
            ("RESC1608X55N", "X", Kind::Resistor),
            ("CP_EIA-7343-31_Kemet-D", "C", Kind::Tantalum),
            ("CP_Elec_6.3x7.7", "C", Kind::Can),
            ("L_SMD_4x4mm", "L", Kind::Inductor),
            ("D_SMA", "D", Kind::Diode),
            ("SMA_Connector_Edge", "J", Kind::Unknown),
            ("SW_Push_6mm", "SW", Kind::Button),
            ("SW_DIP_x4", "SW", Kind::Unknown),
            ("JST_PH_S2B-PH-K_1x02_P2.00mm_Horizontal", "J", Kind::Plug { side: true }),
            ("S2B-PH-SM4-TB", "J", Kind::Plug { side: true }),
            ("BM04B-SRSS-TB", "J", Kind::Plug { side: false }),
            ("JST_mystery", "J", Kind::Unknown),
            ("FPC_24P_0.5mm", "J", Kind::Ffc),
            ("HDMI_A_Receptacle_Switchcraft_RAHHD19TR_Horizontal", "J", Kind::Hdmi),
            ("HDMI_Micro-D_Receptacle", "J", Kind::Unknown),
            ("SOT-23-5", "U", Kind::Chip),
            ("TO-220-3_Vertical", "J", Kind::Chip),
            ("Touch_Pad", "TP", Kind::Unknown),
            ("Something", "Z", Kind::Unknown),
        ] {
            assert_eq!(is(name, d), want, "{name}");
        }
    }

    #[test]
    fn sizes_come_from_the_name_or_the_drawing() {
        assert_eq!(tantalum_size("CP_EIA-7343-31_KEMET-D"), Some((7.3, 4.3, 3.1)));
        assert_eq!(can_size("CP_ELEC_6.3X7.7"), Some((6.3, Some(7.7))));
        assert_eq!(can_size("CP_RADIAL_D10MM_P5.00MM"), Some((10.0, None)));
        assert_eq!(axial_size("R_AXIAL_DIN0207_L6.3MM_D2.5MM_P7.62MM_HORIZONTAL"), Some((6.3, 2.5)));
        assert_eq!(diode_size("D_SOD-323_TWOWAY"), Some((1.70, 1.25, 0.90)));
    }
}
