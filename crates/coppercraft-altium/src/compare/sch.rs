//! A SchDoc as comparable records.

use super::files::{Side, contents};
use super::record::{COUNTED, Name, PLAIN, Rec, Value};
use crate::ole::Compound;
use crate::pcb::record::rd_u32;
use crate::pcb::zlib_decompress;
use crate::sch::{FLAG_TEXT, Record, RecordStream, decode_cp1252};
use std::collections::HashMap;

/// Font number to what the font is.
type Fonts = HashMap<i64, String>;

/// Every stream of a sheet: records of `/FileHeader` and `/Additional`, the pictures of
/// `/Storage`, and the bytes of anything else.
pub(super) fn read(c: &Compound) -> Side {
    let mut side = Side::default();
    let mut fonts = Fonts::new();
    for s in &c.streams {
        let (table, r) = match s.path.as_str() {
            "/FileHeader" => ("sheet", RecordStream::decode(&s.data)),
            "/Additional" => ("additional", RecordStream::decode(&s.data)),
            "/Storage" => match pictures(&s.data) {
                Some(p) => {
                    side.tables.push(("pictures", p));
                    continue;
                }
                None => {
                    side.raw.push((s.path.clone(), s.data.clone()));
                    continue;
                }
            },
            _ => {
                side.raw.push((s.path.clone(), s.data.clone()));
                continue;
            }
        };
        if table == "sheet" {
            let (f, recs) = font_table(&r);
            fonts = f;
            side.tables.push(("fonts", recs));
        }
        side.tables.push((table, records(table, &r, &fonts)));
        if !r.trailing.is_empty() {
            side.raw.push((format!("{} (after the last record)", s.path), r.trailing));
        }
    }
    // Additional names owners in the sheet, so the sheet pairs first.
    side.tables.sort_by_key(|t| ["fonts", "sheet", "additional"].iter().position(|n| *n == t.0).unwrap_or(9));
    side
}

const FONT_KEYS: [&str; 7] = ["FONTNAME", "SIZE", "BOLD", "ITALIC", "UNDERLINE", "STRIKEOUT", "ROTATION"];

/// The fonts the sheet record lists, by number.
fn font_table(r: &RecordStream) -> (Fonts, Vec<Rec>) {
    let Some(sheet) = r.records.iter().find(|r| r.get_i64("RECORD") == Some(31)) else { return Default::default() };
    let mut fonts = Fonts::new();
    let mut recs = vec![];
    for n in 1..=sheet.count("FONTIDCOUNT") {
        let mut rec = Rec { kind: "Font".into(), ..Rec::default() };
        for k in FONT_KEYS {
            if let Some(v) = sheet.get_str(&format!("{k}{n}")) {
                rec.name = format!("{} {k}={v}", rec.name);
                rec.put(k, Value::Text(v));
            }
        }
        fonts.insert(n, rec.name.trim().to_string());
        recs.push(rec);
    }
    (fonts, recs)
}

fn is_font_key(k: &str) -> bool {
    FONT_KEYS.iter().any(|f| k.strip_prefix(f).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
}

fn records(table: &'static str, r: &RecordStream, fonts: &Fonts) -> Vec<Rec> {
    // Owner numbers do not count the header record.
    let head = usize::from(r.records.first().is_some_and(|r| r.get("HEADER").is_some()));
    let body = r.records.get(head..).unwrap_or(&[]);
    let mut out: Vec<Rec> = body.iter().map(|r| record(table, r, body, fonts)).collect();
    if let Some(h) = r.records.first().filter(|_| head == 1) {
        let mut rec = record(table, h, body, fonts);
        rec.kind = "File header".into();
        rec.class = -1;
        for (k, v) in &mut rec.attrs {
            if k == "WEIGHT" && *v == Value::Text(body.len().to_string()) {
                *v = Value::Named(body.len() as i64, COUNTED.into());
            }
        }
        out.push(rec);
    }
    out
}

/// The record's attributes in capitals, each with its text.
fn attributes(r: &Record) -> Vec<(Name, Value)> {
    let mut out: Vec<(Name, Value)> = vec![];
    for (k, v) in r.fields() {
        let key = k.to_ascii_uppercase();
        let (key, text) = match key.strip_prefix("%UTF8%") {
            Some(k) => (k.to_string(), String::from_utf8_lossy(v).into_owned()),
            None if r.get(&format!("%UTF8%{k}")).is_some() => (format!("{key}{PLAIN}"), decode_cp1252(v)),
            None => (key, decode_cp1252(v)),
        };
        out.push((key.into(), Value::Text(text)));
    }
    out
}

fn record(table: &'static str, r: &Record, all: &[Record], fonts: &Fonts) -> Rec {
    let mut rec = Rec { class: r.get_i64("RECORD").unwrap_or(0), ..Rec::default() };
    if r.flags != FLAG_TEXT {
        rec.kind = format!("Binary record {}", r.binary_record_id().unwrap_or(0));
        rec.class = -2;
        rec.put("@0", Value::Bytes(0, r.payload().to_vec()));
        return rec;
    }
    let is = |k: &str| r.get_bool(k) == Some(true);
    let owner_table = if is("OWNERINDEXADDITIONALLIST") || table == "sheet" { table } else { "sheet" };
    rec.attrs = attributes(r);
    // A record without an owner number belongs to record 0, the sheet itself.
    rec.owner = (rec.class != 31 && r.get("HEADER").is_none()).then(|| (owner_table, r.owner_index().unwrap_or(0)));
    for (k, v) in &mut rec.attrs {
        let Value::Text(t) = v else { continue };
        if k == "OWNERINDEX" {
            if let Ok(i) = t.trim().parse() {
                *v = Value::Ref(owner_table, Some(i));
            }
        } else if (k.ends_with("FONTID") || k == "SYSTEMFONT")
            && let Ok(i) = t.trim().parse()
            && let Some(f) = fonts.get(&i)
        {
            *v = Value::Named(i, f.clone());
        }
    }
    if rec.class == 31 {
        rec.attrs.retain(|(k, _)| !is_font_key(k));
    }
    let owner_kind = rec.owner.filter(|o| o.0 == table).and_then(|(_, i)| all.get(i)).and_then(|o| o.get_i64("RECORD"));
    rec.kind = match owner_kind {
        Some(o) if o != 31 => format!("{}/{}", kind(o), kind(rec.class)),
        _ => kind(rec.class),
    };
    rec.uid = r.get_str("UNIQUEID");
    let part = ["OWNERPARTID", "OWNERPARTDISPLAYMODE"].map(|k| r.get_i64(k).unwrap_or(0).max(0).to_string()).join(".");
    let name = ["LIBREFERENCE", "DESIGNATOR", "NAME", "TEXT", "MODELNAME", "DESINTF", "FILENAME"].iter().filter_map(|k| r.get_str(k)).take(2).collect::<Vec<_>>().join(" ");
    rec.name = if name.is_empty() && part == "0.0" { name } else { format!("{name}\u{1}{part}") };
    // Fractions are left out: ten thousandths of a unit would never pair by accident.
    let at = |k: &str| r.coord(k).map(|v| v / 10);
    rec.at = [at("LOCATION.X"), at("LOCATION.Y"), at("CORNER.X"), at("CORNER.Y")].into_iter().flatten().collect();
    rec.at.extend(r.vertices().into_iter().flat_map(|(x, y)| [x / 10, y / 10]));
    rec
}

/// A record number in words. An unknown one keeps its number, so it shows in the report.
fn kind(n: i64) -> String {
    const NAMES: &[(i64, &str)] = &[
        (0, "Record without a number"),
        (1, "Component"),
        (2, "Pin"),
        (3, "IEEE symbol"),
        (4, "Label"),
        (5, "Bezier"),
        (6, "Polyline"),
        (7, "Polygon"),
        (8, "Ellipse"),
        (9, "Pie chart"),
        (10, "Round rectangle"),
        (11, "Elliptical arc"),
        (12, "Arc"),
        (13, "Line"),
        (14, "Rectangle"),
        (15, "Sheet symbol"),
        (16, "Sheet entry"),
        (17, "Power port"),
        (18, "Port"),
        (22, "No ERC"),
        (25, "Net label"),
        (26, "Bus"),
        (27, "Wire"),
        (28, "Text frame"),
        (29, "Junction"),
        (30, "Image"),
        (31, "Sheet"),
        (32, "Sheet name"),
        (33, "Sheet file name"),
        (34, "Designator"),
        (37, "Bus entry"),
        (39, "Template"),
        (41, "Parameter"),
        (43, "Parameter set"),
        (44, "Implementation list"),
        (45, "Implementation"),
        (46, "Pin map"),
        (47, "Pin map entry"),
        (48, "Implementation parameters"),
        (209, "Note"),
        (211, "Compile mask"),
        (215, "Harness connector"),
        (216, "Harness entry"),
        (217, "Harness type"),
        (218, "Signal harness"),
        (225, "Blanket"),
        (226, "Hyperlink"),
    ];
    NAMES.iter().find(|(k, _)| *k == n).map_or_else(|| format!("Record {n} (unknown)"), |(_, s)| (*s).into())
}

/// The pictures of `/Storage`: a header record, then one binary record each of `0xD0`, the file
/// name and the compressed file. `None` if it is anything else.
fn pictures(data: &[u8]) -> Option<Vec<Rec>> {
    let r = RecordStream::decode(data);
    let (head, body) = r.records.split_first()?;
    if !r.trailing.is_empty() || !head.is_text() {
        return None;
    }
    let mut out = vec![Rec { kind: "Picture list".into(), class: -1, ..Rec::default() }];
    for (k, v) in attributes(head) {
        let v = if k == "WEIGHT" && v == Value::Text(body.len().to_string()) { Value::Named(body.len() as i64, COUNTED.into()) } else { v };
        out[0].put(k, v);
    }
    for p in body {
        let b = p.payload();
        let n = usize::from(*b.get(1).filter(|_| b[0] == 0xD0)?);
        let packed = b.get(2 + n + 4..).filter(|z| z.len() == rd_u32(b, 2 + n) as usize)?;
        let mut rec = Rec { kind: "Picture".into(), name: decode_cp1252(b.get(2..2 + n)?), ..Rec::default() };
        rec.put("file name", Value::Text(rec.name.clone()));
        contents(&mut rec, packed, zlib_decompress(packed).as_deref());
        out.push(rec);
    }
    Some(out)
}
