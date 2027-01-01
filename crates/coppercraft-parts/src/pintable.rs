//! A box symbol from a pin table, as datasheets list pins: number, name, type and an optional
//! side. Power pins go on top, ground pins at the bottom, inputs on the left, outputs on the
//! right, and the rest fill whichever of left and right is shorter, in table order. Each side
//! is grouped by type, and the pins are 200 mil long on the 100 mil grid.

use crate::generate::{Side, typed_symbol};
use coppercraft_model::sch::{PinType, Symbol};

/// One row of a pin table.
#[derive(Clone, Debug, PartialEq)]
pub struct PinRow {
    pub number: String,
    pub name: String,
    pub kind: PinType,
    pub side: Option<Side>,
}

/// A pin type from the words datasheets use (in, out, io, power, passive, oc, hiz, nc...).
pub fn pin_type(t: &str) -> Result<PinType, String> {
    use PinType::*;
    Ok(match t.trim().to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
        "in" | "i" | "input" | "di" | "ai" | "analog_in" => Input,
        "out" | "o" | "output" | "do" | "ao" | "analog_out" => Output,
        "bidir" | "io" | "i/o" | "inout" | "bidirectional" => Io,
        "power" | "power_in" | "pwr" | "p" | "supply" | "ground" | "gnd" | "g" => Power,
        "power_out" | "power_output" | "pwr_out" => PowerOutput,
        "passive" | "nc" | "" | "analog" | "a" | "-" => Passive,
        "open_collector" | "oc" | "od" | "open_drain" => OpenCollector,
        "open_emitter" | "oe" => OpenEmitter,
        "hiz" | "hi_z" | "tristate" | "z" => HiZ,
        t => return Err(format!("`{t}` is not a pin type (use in, out, bidir, power, power_out, passive, open_collector, open_emitter or hiz)")),
    })
}

/// A side from left, right, top or bottom (or l, r, t, b).
pub fn side(s: &str) -> Result<Option<Side>, String> {
    Ok(match s.trim().to_ascii_lowercase().as_str() {
        "" => None,
        "l" | "left" => Some(Side::Left),
        "r" | "right" => Some(Side::Right),
        "t" | "top" | "up" => Some(Side::Top),
        "b" | "bottom" | "down" => Some(Side::Bottom),
        s => return Err(format!("`{s}` is not a side (use left, right, top or bottom)")),
    })
}

/// Whether a power pin is a ground or negative supply, which goes at the bottom.
pub fn is_ground(name: &str) -> bool {
    let n = name.trim().to_ascii_uppercase();
    let word = |g: &str| n == g || n.strip_prefix(g).is_some_and(|r| !r.chars().any(|c| c.is_alphabetic()));
    n.contains("GND") || n.contains("GROUND") || n.starts_with("VSS") || n.starts_with("VEE") || n == "V-" || n == "0V"
        || ["EP", "PAD", "THERMAL"].iter().any(|g| word(g))
}

/// Rows from pasted text: one pin a line, cells split by tabs (or commas or semicolons), as
/// `number, name[, type[, side]]`. Blank lines, `#` comments and a header row are skipped.
pub fn parse_table(text: &str) -> Result<Vec<PinRow>, String> {
    let mut rows: Vec<PinRow> = vec![];
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let sep = if line.contains('\t') { '\t' } else if line.contains(',') { ',' } else { ';' };
        // Spreadsheets quote cells that hold the separator or a sign: "IN+".
        let cells: Vec<&str> = line.split(sep).map(|c| c.trim().trim_matches('"').trim()).collect();
        let lower = cells[0].to_ascii_lowercase();
        if rows.is_empty() && ["pin", "number", "no", "no.", "#", "pin no", "pin number"].contains(&lower.as_str()) {
            continue;
        }
        if cells.len() < 2 || cells[0].is_empty() {
            return Err(format!("line {}: `{line}` needs at least a pin number and a name, split by tabs or commas", i + 1));
        }
        let kind = pin_type(cells.get(2).copied().unwrap_or("")).map_err(|e| format!("line {}: {e}", i + 1))?;
        let side = side(cells.get(3).copied().unwrap_or("")).map_err(|e| format!("line {}: {e}", i + 1))?;
        rows.push(PinRow { number: cells[0].into(), name: cells[1].into(), kind, side });
    }
    check(&rows)?;
    Ok(rows)
}

fn check(rows: &[PinRow]) -> Result<(), String> {
    if rows.is_empty() {
        return Err("the pin table is empty; give one pin a line as number, name, type".into());
    }
    let mut seen = std::collections::HashSet::new();
    for r in rows {
        if !seen.insert(r.number.as_str()) {
            return Err(format!("pin number {} is in the table twice", r.number));
        }
    }
    Ok(())
}

/// The side a pin goes on when the table does not say.
fn place(rows: &[PinRow]) -> Vec<Side> {
    let mut sides: Vec<Option<Side>> = rows.iter().map(|r| r.side.or(match r.kind {
        PinType::Power if is_ground(&r.name) => Some(Side::Bottom),
        PinType::Power => Some(Side::Top),
        PinType::Input => Some(Side::Left),
        PinType::Output | PinType::PowerOutput | PinType::OpenCollector | PinType::OpenEmitter | PinType::HiZ => Some(Side::Right),
        _ => None,
    })).collect();
    for i in 0..sides.len() {
        if sides[i].is_none() {
            let count = |s: Side| sides.iter().filter(|x| **x == Some(s)).count();
            sides[i] = Some(if count(Side::Left) <= count(Side::Right) { Side::Left } else { Side::Right });
        }
    }
    sides.into_iter().map(|s| s.unwrap_or(Side::Left)).collect()
}

/// The word [`pin_type`] reads back for a type.
pub fn type_word(t: PinType) -> &'static str {
    match t {
        PinType::Input => "in",
        PinType::Output => "out",
        PinType::Io => "bidir",
        PinType::Power => "power",
        PinType::PowerOutput => "power_out",
        PinType::OpenCollector => "open_collector",
        PinType::OpenEmitter => "open_emitter",
        PinType::HiZ => "hiz",
        _ => "passive",
    }
}

/// The side a symbol pin sits on, from the way it points.
pub fn side_of(angle: f64) -> Side {
    match angle.rem_euclid(360.0).round() as i64 {
        0 => Side::Right,
        90 => Side::Top,
        270 => Side::Bottom,
        _ => Side::Left,
    }
}

/// A side as the table writes it.
pub fn side_word(s: Side) -> &'static str {
    match s {
        Side::Left => "left",
        Side::Right => "right",
        Side::Top => "top",
        Side::Bottom => "bottom",
    }
}

/// A symbol's pins as a CSV pin table (`number, name, type, side`) that [`parse_table`] reads
/// back, so the wizard can start from the part's own pins.
pub fn table_of(sym: &Symbol) -> String {
    // The parser splits on commas before it strips quotes, so a comma in a name becomes a space.
    let cell = |c: &str| c.replace([',', '"'], " ").trim().to_string();
    let mut out = String::from("number, name, type, side\n");
    for p in &sym.pins {
        out += &format!("{},{},{},{}\n", cell(&p.number), cell(&p.name), type_word(p.electrical), side_word(side_of(p.angle)));
    }
    out
}

/// The group a pin joins on its side: inputs, then outputs, then open collector and tristate
/// outputs, then bidirectional, then passive, then power, with a pitch between groups.
fn group(t: PinType) -> u8 {
    match t {
        PinType::Input => 0,
        PinType::Output | PinType::PowerOutput => 1,
        PinType::OpenCollector | PinType::OpenEmitter | PinType::HiZ => 2,
        PinType::Io => 3,
        PinType::Power => 5,
        _ => 4,
    }
}

/// The length of a new pin when none is given, 200 mil.
pub const PIN_LENGTH: coppercraft_model::geom::Coord = 5_080_000;

/// A box symbol for the rows: 200 mil pins on the 100 mil grid.
/// Left and right pins are grouped by type (in table order within a group) with an empty
/// pitch between groups; power pins sit on top and grounds at the bottom, in table order.
pub fn symbol(rows: &[PinRow]) -> Result<Symbol, String> {
    check(rows)?;
    let sides = place(rows);
    let mut pins: Vec<(&str, &str, Side, PinType)> = vec![];
    for side in [Side::Left, Side::Right, Side::Top, Side::Bottom] {
        let mut on: Vec<&PinRow> = rows.iter().zip(&sides).filter(|(_, s)| **s == side).map(|(r, _)| r).collect();
        if matches!(side, Side::Left | Side::Right) {
            on.sort_by_key(|r| group(r.kind));
        }
        for (i, r) in on.iter().enumerate() {
            if i > 0 && matches!(side, Side::Left | Side::Right) && group(on[i - 1].kind) != group(r.kind) {
                pins.push(("", "", side, PinType::Passive));
            }
            pins.push((r.name.as_str(), r.number.as_str(), side, r.kind));
        }
    }
    let mut s = typed_symbol(&pins);
    s.pins.iter_mut().for_each(|p| p.length = PIN_LENGTH);
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::sch::Shape;

    #[test]
    fn power_out_is_its_own_type_and_reads_back() {
        for word in ["power_out", "power_output", "Power Output"] {
            assert_eq!(pin_type(word).unwrap(), PinType::PowerOutput, "{word}");
        }
        assert_eq!(pin_type(type_word(PinType::PowerOutput)).unwrap(), PinType::PowerOutput);
        assert_eq!(pin_type("power").unwrap(), PinType::Power);
    }

    #[test]
    fn a_pasted_table_lays_out_power_inputs_and_outputs() {
        let t = "Pin\tName\tType\n1\tOUT\tout\n2\tV-\tpower\n3\tIN+\tin\n4\tIN-\tin\n5\tVCC\tpower\n6\tEN\tio\n";
        let rows = parse_table(t).unwrap();
        assert_eq!(rows.len(), 6);
        let s = symbol(&rows).unwrap();
        let angle = |n: &str| s.pins.iter().find(|p| p.number == n).unwrap().angle;
        assert_eq!(angle("1"), 0.0, "output on the right");
        assert_eq!(angle("3"), 180.0, "input on the left");
        assert_eq!(angle("5"), 90.0, "supply on top");
        assert_eq!(angle("2"), 270.0, "negative supply at the bottom");
        assert_eq!(s.pins.iter().find(|p| p.number == "3").unwrap().electrical, PinType::Input);
        // Commas work too, and a given side wins.
        let rows = parse_table("1,A,in,right\n2,B").unwrap();
        assert_eq!(symbol(&rows).unwrap().pins.iter().find(|p| p.number == "1").unwrap().angle, 0.0);
        assert!(parse_table("1,A\n1,B").unwrap_err().contains("twice"));
        assert!(parse_table("1,A,sideways").unwrap_err().contains("line 1"));
    }

    /// The CSV the Footprint Wizard and part editor show (`number, name, type, side`), as a
    /// spreadsheet exports it, for TI's TLV9001 in DBV (SOT-23-5): 1 OUT, 2 V-, 3 IN+, 4 IN-,
    /// 5 V+. The side column puts both inputs on the left in table order.
    #[test]
    fn a_csv_pin_table_with_sides() {
        let t = "number, name, type, side\n1,OUT,out,right\n2,V-,power,bottom\n3,\"IN+\",in,left\n4,\"IN-\",in,left\n5,V+,power,top\n";
        let rows = parse_table(t).unwrap();
        assert_eq!(rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["OUT", "V-", "IN+", "IN-", "V+"]);
        let s = symbol(&rows).unwrap();
        let pin = |n: &str| s.pins.iter().find(|p| p.number == n).unwrap();
        assert_eq!((pin("1").angle, pin("2").angle, pin("3").angle, pin("5").angle), (0.0, 270.0, 180.0, 90.0));
        assert!(pin("3").at.y > pin("4").at.y, "IN+ above IN- as the table lists them");
        assert_eq!(pin("2").electrical, PinType::Power);
    }

    /// Pins are grouped by type down each side with an empty pitch between groups, at
    /// the default length, and everything lands on the 100 mil grid.
    #[test]
    fn sides_are_grouped_by_type_with_200_mil_pins() {
        let t = "1\tVDD\tpower\n2\tPA0\tio\n3\tRESET\tin\n4\tTX\tout\n5\tGND\tpower\n6\tCLK\tin\n7\tPA1\tio\n8\tINT\toc\n9\tRX\tin\n10\tAGND\tground\n11\tVREF\tpassive\n";
        let s = symbol(&parse_table(t).unwrap()).unwrap();
        let pin = |n: &str| s.pins.iter().find(|p| p.number == n).unwrap();
        let mil = |c: i64| c / 25_400;
        assert_eq!(s.pins.len(), 11, "gap slots draw no pins");
        assert!(s.pins.iter().all(|p| p.length == PIN_LENGTH && mil(p.length) == 200));
        assert!(s.pins.iter().all(|p| mil(p.at.x) % 100 == 0 && mil(p.at.y) % 100 == 0 && mil(p.hot().x) % 100 == 0 && mil(p.hot().y) % 100 == 0), "on the 100 mil grid");
        // Left: inputs RESET, CLK, RX in table order, a gap, then PA1. Right: output TX, a gap,
        // open collector INT, a gap, PA0, a gap, passive VREF. The bidirectional and passive
        // pins fill the shorter side in table order.
        let y = |n: &str| mil(pin(n).at.y);
        assert!(["3", "6", "9", "7"].iter().all(|n| pin(n).angle == 180.0), "left");
        assert!(["4", "8", "2", "11"].iter().all(|n| pin(n).angle == 0.0), "right");
        let steps = |ns: &[&str]| ns.windows(2).map(|w| y(w[0]) - y(w[1])).collect::<Vec<_>>();
        assert_eq!(steps(&["3", "6", "9", "7"]), [100, 100, 200], "inputs packed, then a gap");
        assert_eq!(steps(&["4", "8", "2", "11"]), [200, 200, 200], "a gap between each type");
        assert_eq!(y("3"), y("4"), "both sides start on the same row");
        // Supplies on top, grounds at the bottom.
        assert_eq!(pin("1").angle, 90.0);
        assert_eq!((pin("5").angle, pin("10").angle), (270.0, 270.0));
        let Shape::Rect { a, b, .. } = s.shapes[0] else { panic!("the body comes first") };
        assert!([a.x, a.y, b.x, b.y].iter().all(|c| mil(*c) % 100 == 0), "body edges on the grid");
        let label = s.shapes.iter().find_map(|sh| match sh { Shape::Text(t) => Some(t.at.y), _ => None }).unwrap();
        assert!(label > pin("1").hot().y, "the designator clears the top pin");
    }

    #[test]
    fn a_symbol_writes_back_the_table_it_came_from() {
        let t = "1,OUT,out,right\n2,V-,power,bottom\n3,\"IN+\",in,left\n4,EN,open_collector,right\n5,V+,power,top\n";
        let s = symbol(&parse_table(t).unwrap()).unwrap();
        let back = parse_table(&table_of(&s)).unwrap();
        let again = symbol(&back).unwrap();
        assert_eq!(again, s, "the written table rebuilds the same symbol");
        assert!(table_of(&s).starts_with("number, name, type, side\n"));
    }
}
