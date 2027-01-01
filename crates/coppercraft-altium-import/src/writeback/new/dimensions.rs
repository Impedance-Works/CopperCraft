//! The dimensions of a new board. Altium keeps one as a single record and draws it from that, so
//! the kinds that Altium files show how to write become Altium's own; the rest become the lines
//! and text that draw them.

use super::super::{Conv, Report, fields::{fmt_float, fmt_mil}, footprint_layer};
use crate::pcb::Ctx;
use coppercraft_altium::pcb::{Data, PcbDoc, Record as _, RuleRecord, nm_to_units};
use coppercraft_model::Id;
use coppercraft_model::dimension::{DimFormat, DimKind, DimUnit, Dimension};
use coppercraft_model::geom::{Point, pt};
use coppercraft_model::pcb::{Board, Item, Kind};

/// Altium writes a space of a prefix or suffix as this letter.
const SPACE: &str = "\u{ff}";
/// Around the text, within the box Altium gives it.
const MARGIN: i64 = 6 * 25_400;

/// Take the dimensions out of `b`: the records of those written as Altium's own are returned, for
/// [`add`], and the rest are left in `b` as plain shapes.
pub(super) fn take(b: &mut Board, doc: &PcbDoc, file: &str, report: &mut Report) -> Vec<RuleRecord> {
    let is = |k: &Kind| matches!(k, Kind::Dimension(_));
    if !b.items.iter().any(|i| is(&i.kind)) && !b.components.iter().any(|c| c.footprint.items.iter().any(|i| is(&i.kind))) {
        return vec![];
    }
    let (mut records, mut drawn, mut shapes) = (vec![], 0, vec![]);
    let cv = Conv { cx: Ctx::new(file, doc, &[]), nets: 0 };
    b.items.retain(|it| {
        let Kind::Dimension(d) = &it.kind else { return true };
        if let Some(r) = record(d, &cv, records.len()) {
            records.push(r);
        } else {
            shapes.extend(plain(d));
            drawn += 1;
        }
        false
    });
    b.items.extend(shapes.into_iter().map(Into::into));
    // Altium has none in a part.
    for c in b.components.iter_mut().filter(|c| c.footprint.items.iter().any(|i| is(&i.kind))) {
        let (dims, mut rest): (Vec<_>, Vec<_>) = std::mem::take(&mut c.footprint.items).into_iter().partition(|i| is(&i.kind));
        drawn += dims.len();
        rest.extend(dims.iter().filter_map(|i| if let Kind::Dimension(d) = &i.kind { Some(plain(d)) } else { None }).flatten());
        c.footprint.items = rest;
    }
    if drawn > 0 {
        let what = if drawn == 1 { "1 dimension is" } else { &format!("{drawn} dimensions are") };
        report.warnings.push(format!("{file}: {what} written as plain lines and text, which do not follow the board when it changes: check them after an edit in Altium, or place them again there with Place > Dimension"));
    }
    records
}

/// Put `records` in `doc`. Only after the rest of the board is written: it is compared with what
/// `doc` holds, where they would count as dimensions deleted here.
pub(super) fn add(records: Vec<RuleRecord>, doc: &mut PcbDoc, report: &mut Report) {
    if records.is_empty() {
        return;
    }
    *report.added.entry("Dimensions6".into()).or_default() += records.len();
    if let Some(Data::Rules(all)) = doc.streams.get_mut("Dimensions6") {
        all.items.extend(records);
    }
}

/// The lines, arcs and text that draw `d`, as objects of their own.
fn plain(d: &Dimension) -> impl Iterator<Item = Item> {
    d.shapes().into_iter().map(|kind| Item { id: Id(0), origin: None, net: None, kind })
}

/// The Dimensions6 record of `d`, number `n` of the file. None for one that no Altium file seen
/// shows how to write.
fn record(d: &Dimension, cv: &Conv, n: usize) -> Option<RuleRecord> {
    if d.problem().is_some() {
        return None;
    }
    let layer = footprint_layer(cv, None, d.layer)?.1;
    let own = if d.kind == DimKind::Leader { leader(d)? } else { straight(d)? };
    let refs: &[Point] = if d.kind == DimKind::Leader { &d.points } else { d.points.get(..2)? };
    let mil = |v: i64| fmt_mil(nm_to_units(v));
    let bounds = d.bbox();
    let stroke = (d.text_height / 8).max(100_000.min(d.line_width));
    let mut kv: Vec<(String, String)> = vec![];
    let mut put = |pairs: &[(&str, String)]| kv.extend(pairs.iter().map(|(k, v)| (k.to_string(), v.clone())));
    let same = |v: &str| v.to_string();
    put(&[("SELECTION", same("FALSE")), ("LAYER", layer.clone()), ("LOCKED", same("FALSE")), ("POLYGONOUTLINE", same("FALSE")), ("USERROUTED", same("TRUE")), ("KEEPOUT", same("FALSE")), ("UNIONINDEX", same("0")), ("PRIMITIVELOCK", same("TRUE"))]);
    put(&[("DIMENSIONLAYER", layer), ("DIMENSIONLOCKED", same("FALSE")), ("OBJECTID", same("13")), ("DIMENSIONKIND", own.code.to_string()), ("DRCERROR", same("FALSE")), ("VINDEXFORSAVE", n.to_string())]);
    put(&[("LX", mil(bounds.min.x)), ("LY", mil(bounds.min.y)), ("HX", mil(bounds.max.x)), ("HY", mil(bounds.max.y))]);
    put(&[("X1", mil(own.line.0.x)), ("Y1", mil(own.line.0.y)), ("X2", mil(own.line.1.x)), ("Y2", mil(own.line.1.y)), ("TEXTX", mil(own.line.1.x)), ("TEXTY", mil(own.line.1.y)), ("HEIGHT", same(own.height)), ("LINEWIDTH", mil(d.line_width))]);
    put(&[("TEXTHEIGHT", mil(d.text_height)), ("TEXTWIDTH", mil(stroke)), ("FONT", same("DEFAULT")), ("STYLE", same("None")), ("TEXTLINEWIDTH", mil(stroke)), ("TEXTPOSITION", same(own.position)), ("TEXTGAP", same("10mil"))]);
    put(&[("TEXTFORMAT", own.format), ("TEXTDIMENSIONUNIT", same(own.unit)), ("TEXTPRECISION", d.precision.to_string()), ("TEXTPREFIX", own.prefix), ("TEXTSUFFIX", own.suffix)]);
    put(&[("ARROWSIZE", mil(d.text_height.min(1_000_000))), ("ARROWLINEWIDTH", mil(d.line_width)), ("ARROWLENGTH", same("100mil")), ("ARROWPOSITION", same("Inside"))]);
    put(&[("EXTENSIONOFFSET", same("10mil")), ("EXTENSIONLINEWIDTH", mil(d.line_width)), ("EXTENSIONPICKGAP", same("10mil")), ("REFERENCES_COUNT", refs.len().to_string())]);
    for (k, p) in refs.iter().enumerate() {
        // On no object: the point is all that is known.
        for (key, v) in [("PRIM", same("-1")), ("OBJECTID", same("-1")), ("OBJECTSTRING", same("NoObject")), ("POINTX", mil(p.x)), ("POINTY", mil(p.y)), ("ANCHOR", same("-1"))] {
            put(&[(&format!("REFERENCE{k}{key}"), v)]);
        }
    }
    put(&[("TEXT1X", mil(own.text.0.x)), ("TEXT1Y", mil(own.text.0.y)), ("TEXT1ANGLE", fmt_float(own.text.1, "E")), ("TEXT1MIRROR", same("FALSE"))]);
    put(&[("USETTFONTS", same("FALSE")), ("BOLD", same("FALSE")), ("ITALIC", same("FALSE")), ("FONTNAME", same("Arial"))]);
    match d.kind {
        DimKind::Leader => put(&[("SHAPE", same("NONE")), ("DOT", same("FALSE")), ("DOTSIZE", same("40mil"))]),
        _ => put(&[("ANGLE", fmt_float(own.text.1, "E"))]),
    }
    let mut raw = RuleRecord::from_pairs(&kv).raw().to_vec();
    raw[..2].copy_from_slice(&own.code.to_le_bytes());
    Some(RuleRecord::from_raw(raw))
}

/// What differs between the kinds.
struct Own {
    /// DIMENSIONKIND, also in front of the record.
    code: u16,
    /// The dimension line, or a leader's.
    line: (Point, Point),
    height: &'static str,
    position: &'static str,
    /// `10` is the number alone, with what goes around it in the prefix and suffix.
    format: String,
    unit: &'static str,
    prefix: String,
    suffix: String,
    /// The text's lower left corner and angle.
    text: (Point, f64),
}

fn straight(d: &Dimension) -> Option<Own> {
    let [a, b] = d.points[..] else { return None };
    let along = b - a;
    let quarters = match d.kind {
        DimKind::Aligned if along.y == 0 => if along.x > 0 { 0 } else { 2 },
        DimKind::Aligned if along.x == 0 => if along.y > 0 { 1 } else { 3 },
        DimKind::Linear if d.angle.rem_euclid(90.0) == 0.0 => (d.angle.rem_euclid(360.0) / 90.0) as u8,
        _ => return None,
    };
    let unit = match d.unit {
        DimUnit::Mm => "Millimeters",
        DimUnit::Mil => "Mils",
        DimUnit::Cm => "Centimeters",
        DimUnit::In => return None,
    };
    let around = format!("{}{}", d.prefix, d.suffix);
    if !d.text.is_empty() || !around.is_ascii() || around.contains('|') {
        return None;
    }
    let shown = match d.format {
        DimFormat::Plain => String::new(),
        DimFormat::Unit => format!(" {}", d.unit.name()),
        DimFormat::Brackets => format!(" ({})", d.unit.name()),
    };
    let upright = quarters % 2 == 1;
    // The line is to the left of the way it measures.
    let out = match quarters {
        0 => pt(0, d.offset),
        1 => pt(-d.offset, 0),
        2 => pt(0, -d.offset),
        _ => pt(d.offset, 0),
    };
    let start = a + out;
    let end = if upright { pt(start.x, b.y) } else { pt(b.x, start.y) };
    let wide = d.label().chars().count() as i64 * d.text_height + 2 * MARGIN;
    let down = d.text_height * 2 / 3 + MARGIN;
    let middle = pt((start.x + end.x) / 2, (start.y + end.y) / 2);
    let text = if upright { (middle + pt(down, -wide / 2), 90.0) } else { (middle + pt(-wide / 2, -down), 0.0) };
    let spaced = |s: &str| s.replace(' ', SPACE);
    Some(Own { code: 1, line: (start, end), height: "10mil", position: "Auto", format: "10".into(), unit, prefix: spaced(&d.prefix), suffix: spaced(&format!("{shown}{}", d.suffix)), text })
}

/// With at least two points and a note of one word: how Altium keeps a space there is not known.
fn leader(d: &Dimension) -> Option<Own> {
    let (tip, end) = (*d.points.first()?, *d.points.last()?);
    if d.points.len() < 2 || !d.text.chars().all(|c| c.is_ascii_graphic() && c != '|') {
        return None;
    }
    let wide = d.text.chars().count() as i64 * d.text_height + 2 * MARGIN;
    // Past the end, away from the last bend: the same side the drawing puts the shelf on.
    let prev = d.points[d.points.len() - 2];
    let x = if end.x < prev.x { end.x - wide } else { end.x + MARGIN };
    let text = (pt(x, end.y - d.text_height * 2 / 3 + MARGIN), 0.0);
    Some(Own { code: 4, line: (tip, end), height: "500mil", position: "UniDirectional", format: d.text.clone(), unit: "Mils", prefix: String::new(), suffix: String::new(), text })
}
