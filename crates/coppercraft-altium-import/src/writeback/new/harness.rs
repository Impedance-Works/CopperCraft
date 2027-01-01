//! Signal harnesses in a new sheet. Altium keeps them apart from the other objects, in the
//! sheet's `/Additional` stream, and lists the harness types of a sheet in a `.Harness` text file
//! of the same name.

use super::{Point, R, Side, T, W};
use coppercraft_altium::sch::{Record, RecordStream};
use coppercraft_model::sch::{HarnessConnector, Kind, Sheet};
use coppercraft_model::{Project, sch::Label};
use std::collections::BTreeMap;

/// The colours Altium gives new harness objects.
const EDGE: i64 = 13_213_327;
const FILL: i64 = 16_511_725;
const ENTRY: i64 = 7_354_880;
const ENTRY_FILL: i64 = 8_454_143;
const TYPE: i64 = 8_388_608;

/// `r` with the harness type it carries, if that is known.
pub(super) fn typed(r: R, name: Option<&String>) -> R {
    match name {
        Some(n) => r.text("HARNESSTYPE", n),
        None => r,
    }
}

/// `/Additional`: a header record, then each connector with its entries and its type below it, and
/// the signal harnesses. `None` for a sheet without harnesses.
pub(super) fn stream(w: &mut W, sheet: &Sheet, file: &str) -> Option<RecordStream> {
    let mut out: Vec<Record> = vec![];
    for (n, it) in sheet.items.iter().enumerate() {
        let seed = format!("{file}/{n}");
        match &it.kind {
            Kind::HarnessConnector(c) => connector(w, c, &seed, &mut out),
            Kind::SignalHarness { points, width, .. } => {
                let unique = w.unique("", &seed);
                out.push(R::new(T::SignalHarness).s("OWNERPARTID", -1).int("LINEWIDTH", crate::sch::line_fields(&coppercraft_model::sch::LineStyle { width: *width, color: None }, crate::sch::HARNESS_WIDTH).0).int("COLOR", super::ink(it.style.color, super::super::HARNESS_LINE)).points(points).s("UNIQUEID", unique).done());
            }
            _ => {}
        }
    }
    if out.is_empty() {
        return None;
    }
    let head = R(vec![("HEADER".into(), super::HEADER.to_vec())]).s("WEIGHT", out.len()).done();
    out.insert(0, head);
    Some(RecordStream { records: out, trailing: vec![] })
}

fn connector(w: &mut W, c: &HarnessConnector, seed: &str, out: &mut Vec<Record>) {
    const SIDES: [Side; 4] = [Side::Left, Side::Right, Side::Top, Side::Bottom];
    let side = |s: Side| SIDES.iter().position(|&x| x == s).unwrap_or(0) as i64;
    let me = out.len() as i64;
    let half = if matches!(c.side, Side::Left | Side::Right) { c.size.y / 2 } else { c.size.x / 2 };
    // The connection of the harness itself, then those of its signals.
    let of = coppercraft_connect::harness::entry_side(c);
    let places: Vec<(Side, i64)> = std::iter::once((c.side, c.exit.unwrap_or(half))).chain(c.entries.iter().map(|e| (of, e.offset))).collect();
    let (size, down) = w.ends.edges(c.at, c.size, &places);
    let r = R::new(T::HarnessConnector).s("OWNERPARTID", -1).at(c.at).steps("XSIZE", size.0).steps("YSIZE", size.1).s("LINEWIDTH", 1).s("COLOR", EDGE).s("AREACOLOR", FILL);
    let r = r.steps("PRIMARYCONNECTIONPOSITION", down[0]).int("HARNESSCONNECTORSIDE", side(c.side));
    out.push(r.s("UNIQUEID", w.unique("", seed)).done());
    // Altium leaves out an owner or an index of 0.
    let below = |t: T, index: i64| R::new(t).s("OWNERINDEXADDITIONALLIST", "T").int("OWNERINDEX", me).int("INDEXINSHEET", index).s("OWNERPARTID", -1);
    for (k, (e, &down)) in c.entries.iter().zip(&down[1..]).enumerate() {
        let r = below(T::HarnessEntry, k as i64).int("SIDE", side(of));
        let r = super::from_top(r, down).s("COLOR", ENTRY).s("AREACOLOR", ENTRY_FILL).s("TEXTCOLOR", ENTRY).s("TEXTFONTID", 1).s("TEXTSTYLE", "Full").text("NAME", &e.name);
        out.push(r.s("UNIQUEID", w.unique("", &format!("{seed}/{k}"))).done());
    }
    out.push(below(T::HarnessType, -1).at(c.at).s("COLOR", TYPE).s("FONTID", 1).text("TEXT", &c.type_name).done());
}

/// The net label that names a signal harness: Altium has no name on the harness itself.
pub(super) fn label(points: &[Point], name: &str) -> Option<Label> {
    let at = *points.first().filter(|_| !name.is_empty())?;
    Some(Label { at, text: name.into(), angle: 0.0, size: 0, font: Default::default(), justify: Default::default() })
}

/// The `.Harness` file of `sheet`: a line for each harness type on it with its signals. `None`
/// for a sheet without harness connectors.
pub(super) fn definitions(project: &Project, sheet: &Sheet) -> Option<String> {
    let mut types: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for it in &sheet.items {
        let Kind::HarnessConnector(c) = &it.kind else { continue };
        let signals = types.entry(&c.type_name).or_insert_with(|| {
            // A connector may show only some signals of its type.
            let all = project.harness_types.iter().find(|t| t.name == c.type_name).filter(|t| c.entries.iter().all(|e| t.signals.contains(&e.name)));
            all.map_or(vec![], |t| t.signals.iter().map(String::as_str).collect())
        });
        for e in &c.entries {
            if !signals.contains(&e.name.as_str()) {
                signals.push(&e.name);
            }
        }
    }
    types.retain(|name, _| !name.is_empty());
    (!types.is_empty()).then(|| types.iter().map(|(name, signals)| format!("{name}={}\n", signals.join(","))).collect())
}
