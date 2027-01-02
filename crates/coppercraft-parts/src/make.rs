//! Making a part that is not in the library: a pin table becomes a symbol, a generator name
//! becomes a footprint, and the two are checked against each other.

use crate::generate::{Side, ic_symbol};
use crate::pintable::is_ground;
use crate::Part;
use coppercraft_model::pcb::{Footprint, Kind};
use coppercraft_model::sch::{PinType, Symbol};
use coppercraft_model::{Param, geom::mil};
use serde::{Deserialize, Serialize};

/// One row of a datasheet pin table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinSpec {
    pub number: String,
    pub name: String,
    #[serde(default, rename = "type")]
    pub kind: Kind2,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<SideName>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind2 {
    In,
    Out,
    #[default]
    Bidir,
    PowerIn,
    PowerOut,
    Passive,
    Nc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SideName {
    Left,
    Right,
    Top,
    Bottom,
}

impl Kind2 {
    pub fn parse(s: &str) -> Option<Kind2> {
        Some(match s.trim().to_ascii_lowercase().replace(['-', ' '], "_").as_str() {
            "in" | "input" | "i" => Kind2::In,
            "out" | "output" | "o" => Kind2::Out,
            "bidir" | "io" | "i/o" | "bidirectional" | "inout" | "in/out" => Kind2::Bidir,
            "power_in" | "pwr" | "power" | "pwr_in" | "supply" | "ground" | "gnd" => Kind2::PowerIn,
            "power_out" | "pwr_out" | "regulated" => Kind2::PowerOut,
            "passive" | "pass" | "p" => Kind2::Passive,
            "nc" | "n/c" | "dnc" | "no_connect" => Kind2::Nc,
            _ => return None,
        })
    }
    pub fn electrical(self) -> PinType {
        match self {
            Kind2::In => PinType::Input,
            Kind2::Out => PinType::Output,
            Kind2::Bidir => PinType::Io,
            Kind2::PowerIn => PinType::Power,
            Kind2::PowerOut => PinType::PowerOutput,
            Kind2::Passive | Kind2::Nc => PinType::Passive,
        }
    }
}

fn is_supply(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    ["VCC", "VDD", "VIN", "VBUS", "VBAT", "AVCC", "AVDD", "VDDA", "V+", "VREF", "3V3", "5V", "VCCA", "VIO"].iter().any(|g| n.starts_with(g))
}

/// Guess a type from the pin name, for tables that only list number and name.
pub fn guess_kind(name: &str) -> Kind2 {
    let n = name.trim().to_ascii_uppercase();
    if is_ground(&n) || is_supply(&n) {
        Kind2::PowerIn
    } else if n == "NC" || n == "DNC" || n == "N/C" || n.starts_with("NC(") {
        Kind2::Nc
    } else if n.starts_with("VOUT") || n == "OUT" {
        Kind2::PowerOut
    } else {
        Kind2::Bidir
    }
}

/// Split a pin table row at commas, tabs or semicolons (or spaces when it has none), keeping a
/// separator inside quotes in its field and dropping the quotes. A doubled quote is one quote.
/// None when a quote is never closed.
fn split_row(line: &str, spaced: bool) -> Option<Vec<String>> {
    let mut cols = vec![];
    let mut cur = String::new();
    let mut quoted = false;
    let mut quoted_cell = false;
    let mut it = line.chars().peekable();
    while let Some(c) = it.next() {
        // A quote counts only where it starts a cell, so an inch mark in a name stays.
        if c == '"' && (quoted || cur.trim().is_empty()) {
            quoted_cell = true;
            if quoted && it.peek() == Some(&'"') {
                cur.push('"');
                it.next();
            } else {
                quoted = !quoted;
            }
        } else if !quoted && (if spaced { c.is_whitespace() } else { matches!(c, ',' | '\t' | ';') }) {
            let t = cur.trim();
            if !spaced || !t.is_empty() || quoted_cell {
                cols.push(t.to_string());
            }
            cur.clear();
            quoted_cell = false;
        } else {
            cur.push(c);
        }
    }
    let t = cur.trim();
    if !spaced || !t.is_empty() || cols.is_empty() || quoted_cell {
        cols.push(t.to_string());
    }
    (!quoted).then_some(cols)
}

/// Parse a pasted pin table: `number, name, type, side` per line, separated by commas, tabs or
/// semicolons. A header line is skipped. The type may be left out (it is then guessed from the
/// name, and the second return value lists the pin numbers that were guessed).
pub fn parse_pin_table(text: &str) -> Result<(Vec<PinSpec>, Vec<String>), String> {
    let mut out: Vec<PinSpec> = vec![];
    let mut guessed = vec![];
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let open = || format!("line {}: `{line}` has a quote that is not closed", i + 1);
        let mut cols = split_row(line, false).ok_or_else(open)?;
        if cols.len() < 2 {
            let spaced = split_row(line, true).ok_or_else(open)?;
            if spaced.len() > cols.len() {
                cols = spaced;
            }
        }
        if cols.len() < 2 || cols[0].is_empty() {
            return Err(format!("line {}: `{line}` needs at least a pin number and a name (number, name, type)", i + 1));
        }
        if out.is_empty() && matches!(cols[0].to_ascii_lowercase().as_str(), "pin" | "number" | "no" | "no." | "#" | "pin number" | "pin#" | "pad") {
            continue;
        }
        let kind = match cols.get(2).filter(|c| !c.is_empty()) {
            Some(t) => Kind2::parse(t).ok_or_else(|| format!("line {}: type `{t}` is not one of in, out, bidir, power_in, power_out, passive, nc", i + 1))?,
            None => {
                guessed.push(cols[0].to_string());
                guess_kind(&cols[1])
            }
        };
        let side = match cols.get(3).filter(|c| !c.is_empty()) {
            Some(s) => Some(match s.to_ascii_lowercase().as_str() {
                "left" | "l" => SideName::Left,
                "right" | "r" => SideName::Right,
                "top" | "t" => SideName::Top,
                "bottom" | "b" => SideName::Bottom,
                _ => return Err(format!("line {}: side `{s}` is not left, right, top or bottom", i + 1)),
            }),
            None => None,
        };
        out.push(PinSpec { number: cols[0].to_string(), name: cols[1].to_string(), kind, side });
    }
    if out.is_empty() {
        return Err("the pin table is empty; paste lines like `1, VCC, power_in`".into());
    }
    if let Some(n) = out.iter().enumerate().find_map(|(i, p)| out[..i].iter().any(|q| q.number == p.number).then_some(&p.number)) {
        return Err(format!("pin number {n} appears twice in the pin table; each row needs its own number"));
    }
    Ok((out, guessed))
}

/// The side a pin goes on when the table does not say: supplies on top, grounds on the bottom,
/// inputs left, outputs and regulated supplies right, the rest balancing left and right.
fn auto_side(p: &PinSpec, left: usize, right: usize) -> Side {
    match p.kind {
        Kind2::PowerIn if is_ground(&p.name) => Side::Bottom,
        Kind2::PowerIn => Side::Top,
        Kind2::In => Side::Left,
        Kind2::Out | Kind2::PowerOut => Side::Right,
        _ => {
            if left <= right {
                Side::Left
            } else {
                Side::Right
            }
        }
    }
}

/// An IC symbol from a pin table; sides follow [`auto_side`] unless a row names one.
pub fn symbol_from_pins(pins: &[PinSpec]) -> Symbol {
    let mut sides = vec![];
    let (mut l, mut r) = (0, 0);
    for p in pins {
        let s = match p.side {
            Some(SideName::Left) => Side::Left,
            Some(SideName::Right) => Side::Right,
            Some(SideName::Top) => Side::Top,
            Some(SideName::Bottom) => Side::Bottom,
            None => auto_side(p, l, r),
        };
        match s {
            Side::Left => l += 1,
            Side::Right => r += 1,
            _ => {}
        }
        sides.push(s);
    }
    // Wide enough that the names on facing sides do not collide.
    let longest = |s: Side| pins.iter().zip(&sides).filter(|(_, x)| **x == s).map(|(p, _)| p.name.chars().count()).max().unwrap_or(0);
    let want_mil = (longest(Side::Left) + longest(Side::Right)) as f64 * 55.0 + 150.0;
    let min_w = (want_mil / 200.0).ceil() as i64 * 100;
    let list: Vec<(&str, &str, Side)> = pins.iter().zip(&sides).map(|(p, s)| (p.name.as_str(), p.number.as_str(), *s)).collect();
    let mut sym = ic_symbol_min(&list, min_w);
    for p in &mut sym.pins {
        if let Some(spec) = pins.iter().find(|s| s.number == p.number) {
            p.electrical = spec.kind.electrical();
            p.hidden = false;
        }
    }
    sym
}

/// `ic_symbol`, widened to at least `min_w` mil either side of the centre.
fn ic_symbol_min(list: &[(&str, &str, Side)], min_w: i64) -> Symbol {
    let mut s = ic_symbol(list);
    let w = s.pins.iter().filter(|p| p.angle == 0.0 || p.angle == 180.0).map(|p| p.at.x.abs()).max().unwrap_or(0);
    let want = mil(min_w as f64);
    if w == 0 || w >= want {
        return s;
    }
    // Move the left and right pins out and stretch the body rectangle to match.
    for p in &mut s.pins {
        if p.angle == 0.0 {
            p.at.x = want;
        } else if p.angle == 180.0 {
            p.at.x = -want;
        }
    }
    for sh in &mut s.shapes {
        if let coppercraft_model::sch::Shape::Rect { a, b, .. } = sh {
            a.x = -want;
            b.x = want;
        }
    }
    s
}

/// What a part is made from.
#[derive(Debug, Clone)]
pub struct Recipe {
    pub id: Option<String>,
    pub mpn: String,
    pub manufacturer: String,
    pub description: String,
    pub value: String,
    pub prefix: String,
    pub datasheet: String,
    pub params: Vec<Param>,
    pub pins: Vec<PinSpec>,
    pub footprint: Footprint,
}

/// Check the symbol's pin numbers against the footprint's pad names and say how to fix a mismatch.
pub fn check_pins(pins: &[PinSpec], footprint: &Footprint) -> Result<(), String> {
    let pads: Vec<&str> = footprint.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some(p.name.as_str()) } else { None }).collect();
    let mut uniq_pads = pads.clone();
    uniq_pads.sort();
    uniq_pads.dedup();
    uniq_pads.retain(|n| !n.is_empty());
    let missing_pad: Vec<&str> = pins.iter().map(|p| p.number.as_str()).filter(|n| !pads.contains(n)).collect();
    let unused: Vec<&str> = uniq_pads.iter().copied().filter(|n| !pins.iter().any(|p| p.number == *n)).collect();
    if let Some(d) = pins.iter().enumerate().find_map(|(i, p)| pins[..i].iter().any(|q| q.number == p.number).then_some(&p.number)) {
        return Err(format!("pin number {d} appears twice in the pin table; each row needs its own number"));
    }
    if missing_pad.is_empty() && unused.is_empty() {
        return Ok(());
    }
    let mut msg = format!("the symbol has {} pins but footprint {} has {} pads", pins.len(), footprint.name, uniq_pads.len());
    if !missing_pad.is_empty() {
        msg += &format!("; pins with no pad: {}", missing_pad.join(", "));
    }
    if !unused.is_empty() {
        msg += &format!("; pads with no pin: {}", unused.join(", "));
    }
    msg += ". Fix the pin table (one row per pad number, an exposed pad as `EP`) or pick a footprint with the right pad count";
    Err(msg)
}

/// A part id from the MPN: letters, digits, `-`, `_` and `.` only.
pub fn id_from(mpn: &str) -> String {
    let id: String = mpn.trim().chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '-' }).collect();
    id.trim_matches('-').to_string()
}

/// Build the part. An exposed pad on the footprint (`EP`) that the table leaves out gets a
/// passive `EP` pin at the bottom of the symbol.
pub fn make_part(mut r: Recipe) -> Result<Part, String> {
    if r.mpn.trim().is_empty() && r.id.as_deref().is_none_or(str::is_empty) {
        return Err("a part needs an `mpn` (the manufacturer part number, it names the part)".into());
    }
    if r.pins.is_empty() {
        return Err("a part needs at least one pin".into());
    }
    let has_ep = r.footprint.items.iter().any(|i| matches!(&i.kind, Kind::Pad(p) if p.name == "EP"));
    if has_ep && !r.pins.iter().any(|p| p.number == "EP") {
        let gnd = r.pins.iter().any(|p| is_ground(&p.name) && p.kind == Kind2::PowerIn);
        r.pins.push(PinSpec { number: "EP".into(), name: if gnd { "GND".into() } else { "EP".into() }, kind: if gnd { Kind2::PowerIn } else { Kind2::Passive }, side: Some(SideName::Bottom) });
    }
    check_pins(&r.pins, &r.footprint)?;
    let id = r.id.filter(|s| !s.is_empty()).unwrap_or_else(|| id_from(&r.mpn));
    let mut params = r.params;
    if !r.value.is_empty() && !params.iter().any(|p| p.name.eq_ignore_ascii_case("Value")) {
        params.insert(0, Param { name: "Value".into(), value: r.value });
    } else if r.value.is_empty() && !params.iter().any(|p| p.name.eq_ignore_ascii_case("Value")) {
        params.insert(0, Param { name: "Value".into(), value: if r.mpn.is_empty() { id.clone() } else { r.mpn.clone() } });
    }
    let ds = r.datasheet.clone();
    if !r.datasheet.is_empty() && !params.iter().any(|p| p.name.eq_ignore_ascii_case("Datasheet")) {
        params.push(Param { name: "Datasheet".into(), value: r.datasheet });
    }
    let symbol = symbol_from_pins(&r.pins);
    let prefix = if r.prefix.is_empty() { "U".into() } else { r.prefix };
    Ok(Part { id, mpn: r.mpn, manufacturer: r.manufacturer, description: r.description, prefix, params, symbol, footprint: r.footprint, datasheet: ds, ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_parses_with_header_tabs_and_guesses() {
        let (p, g) = parse_pin_table("Pin\tName\tType\n1\tVCC\n2\tOUT\tout\n3\tGND").unwrap();
        assert_eq!(p.len(), 3);
        assert_eq!(p[0].kind, Kind2::PowerIn);
        assert_eq!(g, vec!["1", "3"]);
        assert!(parse_pin_table("1, A, wobble").unwrap_err().contains("line 1"));
    }

    #[test]
    fn quoted_pin_names_lose_quotes_and_keep_commas() {
        let (p, _) = parse_pin_table("1,\"VCC\",power_in\n2,\"IN+, filtered\",in").unwrap();
        assert_eq!(p[0].name, "VCC");
        assert_eq!(p[1].name, "IN+, filtered");
        let (w, _) = parse_pin_table("1 \"VCC\" power_in\n2 \"A B\" in").unwrap();
        assert_eq!((w[0].name.as_str(), w[1].name.as_str()), ("VCC", "A B"));
        let (inch, _) = parse_pin_table("1,3\" sense,in\n2,A,in").unwrap();
        assert_eq!((inch[0].name.as_str(), inch[0].kind), ("3\" sense", Kind2::In));
        assert!(parse_pin_table("1,\"VCC,power_in").unwrap_err().contains("quote that is not closed"));
    }

    #[test]
    fn a_quoted_empty_cell_keeps_its_place_in_a_spaced_table() {
        let (p, _) = parse_pin_table("1 \"\" in\n2, \"\", out").unwrap();
        assert_eq!((p[0].number.as_str(), p[0].name.as_str(), p[0].kind), ("1", "", Kind2::In));
        assert_eq!((p[1].number.as_str(), p[1].name.as_str(), p[1].kind), ("2", "", Kind2::Out));
    }

    #[test]
    fn negative_supplies_and_ground_names_are_guessed_as_power() {
        for name in ["VEE", "V-", "0V", "AGND", "THERMAL", "GND", "VSS", "EP", "PAD", "GROUND"] {
            assert_eq!(guess_kind(name), Kind2::PowerIn, "{name}");
        }
        let (p, _) = parse_pin_table("1, VEE\n2, V-\n3, 0V").unwrap();
        assert!(p.iter().all(|r| r.kind == Kind2::PowerIn));
    }

    #[test]
    fn sides_follow_the_pin_type() {
        let (p, _) = parse_pin_table("1, VCC, power_in\n2, GND, power_in\n3, IN, in\n4, OUT, out").unwrap();
        let s = symbol_from_pins(&p);
        let angle = |n: &str| s.pins.iter().find(|x| x.number == n).unwrap().angle;
        assert_eq!((angle("1"), angle("2"), angle("3"), angle("4")), (90.0, 270.0, 180.0, 0.0));
    }

    #[test]
    fn unnamed_pads_are_not_missing_pins() {
        let p = crate::generate::usb_c_16p();
        let pins: Vec<PinSpec> = p.symbol.pins.iter().map(|q| PinSpec { number: q.number.clone(), name: q.name.clone(), kind: Kind2::Passive, side: None }).collect();
        assert!(check_pins(&pins, &p.footprint).is_ok(), "{:?}", check_pins(&pins, &p.footprint).err());
    }

    #[test]
    fn pin_pad_mismatch_names_both_sides() {
        let (p, _) = parse_pin_table("1, A, in\n2, B, in\n9, C, in").unwrap();
        let fp = crate::generate::footprint_for("soic", &serde_json::json!({"pins": 8})).unwrap();
        let e = check_pins(&p, &fp).unwrap_err();
        assert!(e.contains("pins with no pad: 9") && e.contains("pads with no pin: 3"), "{e}");
    }
}
