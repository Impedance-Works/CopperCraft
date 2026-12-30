//! Altium's records of length tuning patterns whose settings or copper were changed here. Settings
//! that are only metadata are written into the pattern's record. A pattern whose copper or drawing
//! changed here keeps its record, union index and name when the record is one this writer can
//! rebuild exactly from the new copper: its union index is unique and owns exactly the imported
//! pattern's copper, every member is a rebuilt track or arc, and each changed setting has an exact
//! Altium form. The record is then read back the way import does before it is kept. Anything else
//! falls back to plain tracks with a warning, so no record is left behind that draws old copper.

use super::*;
use crate::tuning::{LANES, STREAM, lanes_of, union_of};
use coppercraft_model::Id;
use coppercraft_model::geom::Coord;
use coppercraft_model::tuning::{Straight, TargetFrom, Tuning, TuningCorners, TuningSettings, TuningSize, TuningStyle};
use coppercraft_altium::pcb::{Primitive, nm_to_units, units_to_nm};

type Items<'a> = BTreeMap<(String, u32), (&'a Item, Option<Placement>)>;
type Shape<'a> = Vec<(&'a [Straight], Vec<Option<(&'a str, u32)>>)>;
type Look<'a> = (&'a TuningSettings, Shape<'a>);
/// The fields of one straight line or copper record: a field name and its value.
type Fields = Vec<(&'static str, FieldValue)>;
/// The straight lines and copper records of one lane, each as field lists.
type LaneEntries = (Vec<Fields>, Vec<Fields>);

/// A pattern whose record is left in the file to be rebuilt once its new copper is written.
struct Pending {
    id: Id,
    union: u32,
}

/// Patterns whose records [`drop_changed`] left in the file to be rebuilt by [`finish`].
pub(super) struct Kept {
    pending: Vec<Pending>,
}

/// One value of a record's geometry list: a length in Altium units or an angle.
enum FieldValue {
    Len(i32),
    Ang(f64),
}

const LINE_FIELDS: [&str; 5] = ["X1", "Y1", "X2", "Y2", "WIDTH"];
const TRACK_FIELDS: [&str; 5] = ["X1", "Y1", "X2", "Y2", "WIDTH"];
const ARC_FIELDS: [&str; 6] = ["X", "Y", "R", "WIDTH", "A1", "A2"];

/// One entry of an indexed record list (`LINE0.X1`, `ACCLIST0X1`, ...), by its field names.
struct ListEntry {
    keys: BTreeMap<String, String>,
}

/// An indexed record list: its key style (`.` before fields or not) and its entries by number.
struct ListInfo {
    dot: Option<bool>,
    entries: BTreeMap<usize, ListEntry>,
}

/// Split `key` into its entry number, field name and dot style, as [`crate::tuning::listed`] does.
fn split_key<'a>(key: &'a str, list: &str) -> Option<(usize, &'a str, bool)> {
    let rest = key.strip_prefix(list)?;
    let n = rest.bytes().take_while(u8::is_ascii_digit).count();
    if n == 0 {
        return None;
    }
    let index = rest[..n].parse().ok()?;
    let tail = &rest[n..];
    let (dot, field) = match tail.strip_prefix('.') {
        Some(field) => (true, field),
        None => (false, tail),
    };
    (!field.is_empty()).then_some((index, field, dot))
}

/// The indexed entries of `list` in `rec`, preserving each field's exact key.
fn parse_list(rec: &PropRecord, list: &str) -> Result<ListInfo, String> {
    let mut out = ListInfo { dot: None, entries: BTreeMap::new() };
    for (key, _) in rec.pairs() {
        let Some((index, field, dot)) = split_key(&key, list) else { continue };
        if let Some(was) = out.dot {
            if was != dot {
                return Err(format!("{list} mixes dotted and plain fields"));
            }
        } else {
            out.dot = Some(dot);
        }
        let field = field.to_string();
        out.entries.entry(index).or_insert_with(|| ListEntry { keys: BTreeMap::new() }).keys.insert(field, key);
    }
    Ok(out)
}

fn parse_length_value(v: &str) -> Option<i32> {
    coppercraft_altium::pcb::units::parse_length(v)
}

fn parse_angle_value(v: &str) -> Option<f64> {
    v.trim().parse().ok()
}

fn same_value(old: &str, value: &FieldValue) -> bool {
    match value {
        FieldValue::Len(v) => parse_length_value(old) == Some(*v),
        FieldValue::Ang(v) => parse_angle_value(old).is_some_and(|a| a == *v),
    }
}

fn value_text(value: &FieldValue) -> String {
    match value {
        FieldValue::Len(v) => fmt_mil(*v),
        // Rust's shortest round-trip form: import reads the same f64 back.
        FieldValue::Ang(v) => v.to_string(),
    }
}

/// Whether a record's lists have the shape this writer can rebuild from `was`: whole, indexed
/// entries with the fields for their kind, and as many as the imported pattern had.
fn check_geometry_record(rec: &PropRecord, was: &Tuning, n: usize) -> Result<(), String> {
    for (lane, &(line_list, acc_list)) in was.lanes.iter().zip(&LANES).take(n) {
        let line = parse_list(rec, line_list)?;
        if line.dot.is_none() || line.entries.len() != lane.base.len() || !line.entries.keys().copied().eq(0..lane.base.len()) {
            return Err(format!("its {line_list} fields are not the straight run it replaced"));
        }
        for entry in line.entries.values() {
            for field in LINE_FIELDS {
                let key = entry.keys.get(field).ok_or_else(|| format!("its {line_list} entry has no {field}"))?;
                let value = rec.get(key).ok_or_else(|| format!("its {line_list} entry has no {field}"))?;
                parse_length_value(&value).ok_or_else(|| format!("its {line_list} {field} is not a length"))?;
            }
        }
        let acc = parse_list(rec, acc_list)?;
        if acc.dot.is_none() || acc.entries.len() != lane.members.len() || !acc.entries.keys().copied().eq(0..lane.members.len()) {
            return Err(format!("its {acc_list} fields are not the copper it made"));
        }
        for entry in acc.entries.values() {
            let track = TRACK_FIELDS.iter().all(|f| entry.keys.contains_key(*f));
            let arc = ARC_FIELDS.iter().all(|f| entry.keys.contains_key(*f));
            if track == arc {
                return Err(format!("an {acc_list} entry is not one track or arc this writer knows"));
            }
            let fields: &[&str] = if track { &TRACK_FIELDS[..] } else { &ARC_FIELDS[..] };
            for field in fields {
                let key = entry.keys.get(*field).ok_or_else(|| format!("its {acc_list} entry has no {field}"))?;
                let value = rec.get(key).ok_or_else(|| format!("its {acc_list} entry has no {field}"))?;
                let ok = if field.starts_with('A') { parse_angle_value(&value).is_some() } else { parse_length_value(&value).is_some() };
                if !ok {
                    return Err(format!("its {acc_list} {field} is not a number"));
                }
            }
        }
    }
    Ok(())
}

/// Write `entries` into `list` of `out`, keeping the record's key style and any unrelated fields.
/// Entries past the new ones go, old fields of a changed kind go, and unchanged values keep their
/// original text.
fn put_list(out: &mut PropRecord, list: &str, entries: &[Vec<(&'static str, FieldValue)>]) -> Result<(), String> {
    let before = parse_list(out, list)?;
    let dot = before.dot.ok_or_else(|| format!("its {list} fields have no key style"))?;
    let keep = entries.len();
    for (index, entry) in &before.entries {
        if *index >= keep {
            for key in entry.keys.values() {
                out.remove(key);
            }
        }
    }
    for (index, fields) in entries.iter().enumerate() {
        let wanted: BTreeSet<&str> = fields.iter().map(|(f, _)| *f).collect();
        let old = before.entries.get(&index);
        if let Some(old) = old {
            for (field, key) in &old.keys {
                let geometry = TRACK_FIELDS.contains(&field.as_str()) || ARC_FIELDS.contains(&field.as_str());
                if geometry && !wanted.contains(field.as_str()) {
                    out.remove(key);
                }
            }
        }
        for (field, value) in fields {
            if let Some(key) = old.and_then(|e| e.keys.get(*field).cloned()) {
                let old_value = out.get(&key).ok_or_else(|| format!("its {list} {field} went missing"))?;
                if !same_value(&old_value, value) {
                    out.set(&key, &value_text(value));
                }
            } else {
                let key = if dot { format!("{list}{index}.{field}") } else { format!("{list}{index}{field}") };
                out.set(&key, &value_text(value));
            }
        }
    }
    let after = parse_list(out, list)?;
    if after.dot != Some(dot) || after.entries.len() != keep || after.entries.keys().copied().ne(0..keep) {
        return Err(format!("its {list} fields could not be rebuilt"));
    }
    for (index, fields) in entries.iter().enumerate() {
        let entry = after.entries.get(&index).ok_or_else(|| format!("its {list} entry {index} went missing"))?;
        for (field, _) in fields {
            if !entry.keys.contains_key(*field) {
                return Err(format!("its {list} entry {index} has no {field}"));
            }
        }
    }
    Ok(())
}

/// The copper a pattern's lanes stand for, whatever ids its tracks have.
fn shape<'a>(t: &'a Tuning, origins: &BTreeMap<Id, (&'a str, u32)>) -> Shape<'a> {
    t.lanes.iter().map(|l| (&l.base[..], l.members.iter().map(|m| origins.get(m).copied()).collect())).collect()
}

/// What a pattern is, whatever ids its tracks have.
fn look<'a>(t: &'a Tuning, origins: &BTreeMap<Id, (&'a str, u32)>) -> Look<'a> {
    (&t.settings, shape(t, origins))
}

fn origins(b: &Board) -> BTreeMap<Id, (&str, u32)> {
    b.items.iter().filter_map(|i| Some((i.id, i.origin.as_ref().map(|o| (o.stream.as_str(), o.index))?))).collect()
}

fn looks(b: &Board) -> Vec<(&Tuning, Look<'_>)> {
    let origins = origins(b);
    b.tunings.iter().map(|t| (t, look(t, &origins))).collect()
}

/// Whether only the settings an Altium record holds as metadata differ: its copper and drawing
/// stay as the record has them.
fn metadata_only(was: &TuningSettings, now: &TuningSettings) -> bool {
    let drawn = |s: &TuningSettings| (s.style, s.corners, s.size, s.amplitude, s.space, s.miter, s.single_side, s.clip);
    drawn(was) == drawn(now) && (was.target, was.target_from, was.tolerance, was.amplitude_step, was.space_step) != (now.target, now.target_from, now.tolerance, now.amplitude_step, now.space_step)
}

/// Whether every member of `t` is the same copper the file's track or arc records hold.
fn members_same(t: &Tuning, origins: &BTreeMap<Id, (&str, u32)>, (cur, old): (&Items, &Items)) -> bool {
    t.lanes.iter().flat_map(|l| l.members.iter()).all(|id| {
        let Some((stream, index)) = origins.get(id) else { return false };
        match (cur.get(&(stream.to_string(), *index)), old.get(&(stream.to_string(), *index))) {
            (Some((a, pa)), Some((b, pb))) => as_written(&a.kind) == as_written(&b.kind) && a.net == b.net && pa == pb,
            _ => false,
        }
    })
}

/// The unions whose copper differs between the board and the original.
fn stale_unions(doc: &PcbDoc, (cur, old): (&Items, &Items), unions: &BTreeSet<u32>) -> BTreeSet<u32> {
    let mut stale = BTreeSet::new();
    let tracks = doc.tracks().iter().enumerate().map(|(i, t)| ("Tracks6", i, t.union_index()));
    let arcs = doc.arcs().iter().enumerate().map(|(i, t)| ("Arcs6", i, t.union_index()));
    for (stream, i, union) in tracks.chain(arcs).filter(|t| unions.contains(&t.2)) {
        let key = (stream.to_string(), i as u32);
        let same = match (cur.get(&key), old.get(&key)) {
            (Some((a, pa)), Some((b, pb))) => as_written(&a.kind) == as_written(&b.kind) && a.net == b.net && pa == pb,
            (a, b) => a.is_none() && b.is_none(),
        };
        if !same {
            stale.insert(union);
        }
    }
    stale
}

/// The record `t` takes when only settings an Altium record holds as metadata changed.
fn metadata_record<'a, 'b>(
    t: &'a Tuning,
    was: &'b Tuning,
    rec: &PropRecord,
    (cur_origins, old_origins): (&BTreeMap<Id, (&'a str, u32)>, &BTreeMap<Id, (&'b str, u32)>),
    (cur, old): (&Items, &Items),
) -> Option<PropRecord> {
    if shape(t, cur_origins) != shape(was, old_origins)
        || !metadata_only(&was.settings, &t.settings)
        || !members_same(t, cur_origins, (cur, old))
    {
        return None;
    }
    let mut out = rec.clone();
    if put_settings(&mut out, &t.settings).is_err() || crate::tuning::settings(&out).as_ref() != Ok(&t.settings) || out == *rec {
        return None;
    }
    Some(out)
}

/// Settings that an Altium record holds as metadata change the record in place when the copper,
/// lanes, bases and origin are all the import's. Returns the updated origins.
fn update_metadata(
    board: &Board,
    reference: &Board,
    doc: &mut PcbDoc,
    (cur, old): (&Items, &Items),
    file: &str,
    stale: &BTreeSet<u32>,
    report: &mut Report,
) -> BTreeSet<(String, String, u32)> {
    let (cur_origins, old_origins) = (origins(board), origins(reference));
    let mut changes: Vec<(usize, PropRecord)> = vec![];
    let mut updated = BTreeSet::new();
    for t in &board.tunings {
        let Some(o) = t.origin.as_ref().filter(|o| o.file == file && o.stream == STREAM) else { continue };
        let same_origin = |x: &Tuning| x.origin.as_ref().is_some_and(|x| x.file == o.file && x.stream == o.stream && x.index == o.index);
        if board.tunings.iter().filter(|x| same_origin(x)).count() != 1 {
            continue;
        }
        let Ok(index) = usize::try_from(o.index) else { continue };
        let Some(rec) = doc.smart_unions().get(index).filter(|r| lanes_of(r) > 0) else { continue };
        if union_of(rec).is_none_or(|u| stale.contains(&u)) {
            continue;
        }
        let mut refs = reference.tunings.iter().filter(|r| r.origin.as_ref().is_some_and(|x| x.file == o.file && x.stream == o.stream && x.index == o.index));
        let Some(was) = refs.next() else { continue };
        if refs.next().is_some() {
            continue;
        }
        let Some(out) = metadata_record(t, was, rec, (&cur_origins, &old_origins), (cur, old)) else { continue };
        changes.push((index, out));
        updated.insert((o.file.clone(), o.stream.clone(), o.index));
    }
    for (index, out) in changes {
        doc.smart_unions_mut()[index] = out;
        *report.changed.entry(STREAM.into()).or_default() += 1;
    }
    updated
}

/// The copper records the imported pattern owned, if the file's record has only those.
fn expected_members(reference: &Board, doc: &PcbDoc, was: &Tuning, union: u32, file: &str) -> Option<BTreeSet<(String, u32)>> {
    let mut expected = BTreeSet::new();
    for lane in &was.lanes {
        for id in &lane.members {
            let item = reference.items.iter().find(|i| i.id == *id)?;
            let origin = item.origin.as_ref()?;
            if origin.file != file || !matches!(origin.stream.as_str(), "Tracks6" | "Arcs6") {
                return None;
            }
            let union_ok = match origin.stream.as_str() {
                "Tracks6" => doc.tracks().get(origin.index as usize).is_some_and(|t| t.component().is_none() && t.union() == Some(union)),
                "Arcs6" => doc.arcs().get(origin.index as usize).is_some_and(|a| a.component().is_none() && a.union() == Some(union)),
                _ => false,
            };
            if !union_ok || !expected.insert((origin.stream.clone(), origin.index)) {
                return None;
            }
        }
    }
    (!expected.is_empty()).then_some(expected)
}

/// Whether the file's tracks and arcs in `union` are exactly `expected`.
fn doc_members(doc: &PcbDoc, union: u32, expected: &BTreeSet<(String, u32)>) -> bool {
    let mut doc_union = BTreeSet::new();
    let mut ok = true;
    for (i, t) in doc.tracks().iter().enumerate() {
        if t.union() == Some(union) && (t.component().is_some() || !doc_union.insert(("Tracks6".to_string(), i as u32))) {
            ok = false;
        }
    }
    for (i, a) in doc.arcs().iter().enumerate() {
        if a.union() == Some(union) && (a.component().is_some() || !doc_union.insert(("Arcs6".to_string(), i as u32))) {
            ok = false;
        }
    }
    ok && doc_union == *expected
}

/// Whether every lane of `t` has a straight run and new copper of its own.
fn new_members_ok(board: &Board, t: &Tuning) -> bool {
    let mut seen = BTreeSet::new();
    for lane in &t.lanes {
        if lane.base.is_empty() || lane.members.is_empty() {
            return false;
        }
        for id in &lane.members {
            let Some(item) = board.items.iter().find(|i| i.id == *id) else { return false };
            if !seen.insert(*id) || item.origin.is_some() || !matches!(item.kind, Kind::Track { .. } | Kind::Arc { .. }) {
                return false;
            }
        }
    }
    true
}

/// The record to rebuild for `t` when its copper was redrawn here and its old record is exact.
fn pending_for(board: &Board, reference: &Board, doc: &PcbDoc, (cur, old): (&Items, &Items), file: &str, t: &Tuning, stale: &BTreeSet<u32>) -> Option<Pending> {
    let o = t.origin.as_ref().filter(|o| o.file == file && o.stream == STREAM)?;
    let same_origin = |x: &Tuning| x.origin.as_ref().is_some_and(|x| x.file == o.file && x.stream == o.stream && x.index == o.index);
    if board.tunings.iter().filter(|x| same_origin(x)).count() != 1 {
        return None;
    }
    let index = usize::try_from(o.index).ok()?;
    let rec = doc.smart_unions().get(index).filter(|r| lanes_of(r) > 0)?;
    let union = union_of(rec)?;
    if !stale.contains(&union) || doc.smart_unions().iter().filter(|r| union_of(r) == Some(union)).count() != 1 {
        return None;
    }
    let mut refs = reference.tunings.iter().filter(|r| r.origin.as_ref().is_some_and(|x| x.file == o.file && x.stream == o.stream && x.index == o.index));
    let was = refs.next()?;
    if refs.next().is_some() {
        return None;
    }
    let n = lanes_of(rec);
    if n == 0 || n > LANES.len() || t.lanes.len() != n || was.lanes.len() != n || check_geometry_record(rec, was, n).is_err() {
        return None;
    }
    // The record's union owns exactly the imported pattern's copper records and no others.
    let expected_old = expected_members(reference, doc, was, union, file)?;
    if !doc_members(doc, union, &expected_old) {
        return None;
    }
    // Every old member is replaced by a newly drawn item, never kept or edited in place.
    if expected_old.iter().any(|k| cur.contains_key(k)) || !new_members_ok(board, t) {
        return None;
    }
    let mut probe = rec.clone();
    if put_settings(&mut probe, &t.settings).is_err() || crate::tuning::settings(&probe).as_ref() != Ok(&t.settings) {
        return None;
    }
    Some(Pending { id: t.id, union })
}

/// Patterns whose copper was redrawn here keep their record only when the record's copper, union
/// and shape are the exact ones this writer can rebuild from the new tracks and arcs. An older
/// import read no patterns.
fn rebuild_patterns(
    board: &Board,
    reference: &Board,
    doc: &mut PcbDoc,
    (cur, old): (&Items, &Items),
    file: &str,
    stale: &mut BTreeSet<u32>,
    report: &mut Report,
) -> Vec<Pending> {
    let updated = update_metadata(board, reference, doc, (cur, old), file, stale, report);
    let mut pending: Vec<Pending> = vec![];
    let mut pending_unions = BTreeSet::new();
    let mut pending_origins = BTreeSet::new();
    for t in &board.tunings {
        let Some(p) = pending_for(board, reference, doc, (cur, old), file, t, stale) else { continue };
        if pending_unions.contains(&p.union) {
            continue;
        }
        if let Some(o) = &t.origin {
            pending_origins.insert((o.file.clone(), o.stream.clone(), o.index));
        }
        pending_unions.insert(p.union);
        pending.push(p);
    }
    stale.retain(|u| !pending_unions.contains(u));
    let ours = looks(board);
    let gone = looks(reference).into_iter().filter(|(t, l)| {
        let kept = t.origin.as_ref().is_some_and(|o| updated.contains(&(o.file.clone(), o.stream.clone(), o.index)) || pending_origins.contains(&(o.file.clone(), o.stream.clone(), o.index)));
        !kept && !ours.iter().any(|(_, o)| o == l)
    });
    stale.extend(gone.filter_map(|(t, _)| union_of(doc.smart_unions().get(t.origin.as_ref()?.index as usize)?)));
    pending
}

fn drop_stale(doc: &mut PcbDoc, file: &str, stale: &BTreeSet<u32>, report: &mut Report) {
    let is_stale = |r: &PropRecord| lanes_of(r) > 0 && union_of(r).is_some_and(|u| stale.contains(&u));
    let nets: BTreeSet<String> = doc.smart_unions().iter().filter(|r| is_stale(r)).filter_map(|r| r.get("NETNAME").or_else(|| r.get("TUNEDOBJECT"))).collect();
    let before = doc.smart_unions().len();
    doc.smart_unions_mut().retain(|r| !is_stale(r));
    *report.deleted.entry(STREAM.into()).or_default() += before - doc.smart_unions().len();
    if !doc.union_names().is_empty() && let Some(names) = doc.union_names_mut() {
        names.retain(|n| !stale.contains(&n.0));
    }
    doc.tracks_mut().iter_mut().filter(|t| t.union().is_some_and(|u| stale.contains(&u))).for_each(|t| _ = t.set_union_index(0));
    doc.arcs_mut().iter_mut().filter(|t| t.union().is_some_and(|u| stale.contains(&u))).for_each(|t| _ = t.set_union_index(0));
    let names: Vec<&str> = nets.iter().map(String::as_str).take(8).collect();
    let more = if nets.len() > 8 { format!(" and {} more", nets.len() - 8) } else { String::new() };
    report.warnings.push(format!("{file}: the length tuning patterns changed here are plain tracks in the Altium file, on {}{more}: the copper is the same as here, but Altium cannot change its bumps as a pattern", names.join(", ")));
}

/// Take the changed patterns off `doc`, while its tracks and arcs are where the import found them.
/// `cur` and `old` are the board's and the original's items by record. Returns the records left to
/// rebuild once the new copper has been written.
pub(super) fn drop_changed(board: &Board, reference: &Board, doc: &mut PcbDoc, (cur, old): (&Items, &Items), file: &str, report: &mut Report) -> Kept {
    let unions: BTreeSet<u32> = doc.smart_unions().iter().filter(|r| lanes_of(r) > 0).filter_map(union_of).collect();
    if unions.is_empty() {
        return Kept { pending: vec![] };
    }
    let mut stale = stale_unions(doc, (cur, old), &unions);
    let pending = if board.imported >= crate::TUNING_REV {
        rebuild_patterns(board, reference, doc, (cur, old), file, &mut stale, report)
    } else {
        vec![]
    };
    if !stale.is_empty() {
        drop_stale(doc, file, &stale, report);
    }
    Kept { pending }
}

/// Rebuild the records [`drop_changed`] kept, now that `added_records` maps the new items to their
/// record numbers. A record that cannot be rebuilt or read back exactly goes with a warning.
pub(super) fn finish(board: &Board, doc: &mut PcbDoc, kept: &Kept, added_records: &BTreeMap<Id, (String, usize)>, file: &str, report: &mut Report) {
    for p in &kept.pending {
        match retain_one(board, doc, p, added_records, file) {
            Ok(changed) => {
                if changed {
                    *report.changed.entry(STREAM.into()).or_default() += 1;
                }
            }
            Err(why) => fallback(doc, p, file, report, &why),
        }
    }
}

/// Put the new copper, drawing and straight run of `p` into its record, replace `p`'s union index
/// on the new records, and require importing the board to give the same pattern, copper and
/// membership back. Returns whether the record's own bytes changed.
fn retain_one(board: &Board, doc: &mut PcbDoc, p: &Pending, added_records: &BTreeMap<Id, (String, usize)>, file: &str) -> Result<bool, String> {
    let t = board.tuning(p.id).ok_or_else(|| "its pattern is gone".to_string())?;
    let places: Vec<usize> = doc.smart_unions().iter().enumerate().filter(|(_, r)| lanes_of(r) > 0 && union_of(r) == Some(p.union)).map(|(i, _)| i).collect();
    let pos = match places.as_slice() {
        [one] => *one,
        _ => return Err("its record is not in the file".to_string()),
    };
    if doc.smart_unions().iter().filter(|r| union_of(r) == Some(p.union)).count() != 1 {
        return Err("more than one record has its union index".to_string());
    }
    let rec = doc.smart_unions()[pos].clone();
    if lanes_of(&rec) != t.lanes.len() {
        return Err("its record has another number of nets".to_string());
    }
    if doc.tracks().iter().any(|t| t.union() == Some(p.union)) || doc.arcs().iter().any(|t| t.union() == Some(p.union)) {
        return Err("its old copper is still in the file".to_string());
    }
    let mut mapping: Vec<Vec<(String, usize)>> = vec![];
    let mut entries: Vec<LaneEntries> = vec![];
    let mut seen = BTreeSet::new();
    for lane in &t.lanes {
        let mut lane_map = vec![];
        let mut lines = vec![];
        let mut copper = vec![];
        for s in &lane.base {
            lines.push(vec![
                ("X1", FieldValue::Len(nm_to_units(s.a.x))),
                ("Y1", FieldValue::Len(nm_to_units(s.a.y))),
                ("X2", FieldValue::Len(nm_to_units(s.b.x))),
                ("Y2", FieldValue::Len(nm_to_units(s.b.y))),
                ("WIDTH", FieldValue::Len(nm_to_units(s.width))),
            ]);
        }
        for id in &lane.members {
            let item = board.items.iter().find(|i| i.id == *id).ok_or_else(|| "a track of its copper is gone".to_string())?;
            if item.origin.is_some() {
                return Err("a track of its copper was not redrawn".to_string());
            }
            let (stream, index) = added_records.get(id).ok_or_else(|| "a track of its copper was not written".to_string())?;
            if !seen.insert((stream.clone(), *index)) {
                return Err("two tracks of its copper map to one record".to_string());
            }
            match (stream.as_str(), &item.kind) {
                ("Tracks6", Kind::Track { .. }) => {
                    let track = doc.tracks().get(*index).ok_or_else(|| "a track of its copper was not written".to_string())?;
                    if track.union().is_some() {
                        return Err("a new track is already in another union".to_string());
                    }
                    lane_map.push((stream.clone(), *index));
                    copper.push(vec![
                        ("X1", FieldValue::Len(track.x1())),
                        ("Y1", FieldValue::Len(track.y1())),
                        ("X2", FieldValue::Len(track.x2())),
                        ("Y2", FieldValue::Len(track.y2())),
                        ("WIDTH", FieldValue::Len(track.width())),
                    ]);
                }
                ("Arcs6", Kind::Arc { .. }) => {
                    let arc = doc.arcs().get(*index).ok_or_else(|| "an arc of its copper was not written".to_string())?;
                    if arc.union().is_some() {
                        return Err("a new arc is already in another union".to_string());
                    }
                    lane_map.push((stream.clone(), *index));
                    copper.push(vec![
                        ("X", FieldValue::Len(arc.cx())),
                        ("Y", FieldValue::Len(arc.cy())),
                        ("R", FieldValue::Len(arc.radius())),
                        ("WIDTH", FieldValue::Len(arc.width())),
                        ("A1", FieldValue::Ang(arc.start_angle())),
                        ("A2", FieldValue::Ang(arc.end_angle())),
                    ]);
                }
                _ => return Err("a track of its copper is not a track or arc".to_string()),
            }
        }
        mapping.push(lane_map);
        entries.push((lines, copper));
    }
    let mut out = rec.clone();
    put_settings(&mut out, &t.settings)?;
    for (k, (lines, copper)) in entries.iter().enumerate() {
        let (line_list, acc_list) = LANES[k];
        put_list(&mut out, line_list, lines)?;
        put_list(&mut out, acc_list, copper)?;
    }
    doc.smart_unions_mut()[pos] = out.clone();
    let mut restore: Vec<(String, usize, u32)> = vec![];
    let result = (|| -> Result<(), String> {
        for lane_map in &mapping {
            for (stream, index) in lane_map {
                let prev = match stream.as_str() {
                    "Tracks6" => doc.tracks().get(*index).map(|t| t.union_index()),
                    "Arcs6" => doc.arcs().get(*index).map(|a| a.union_index()),
                    _ => None,
                }.ok_or_else(|| "a track of its copper is not a track or arc".to_string())?;
                let ok = match stream.as_str() {
                    "Tracks6" => doc.tracks_mut().get_mut(*index).is_some_and(|t| t.set_union_index(p.union)),
                    "Arcs6" => doc.arcs_mut().get_mut(*index).is_some_and(|a| a.set_union_index(p.union)),
                    _ => false,
                };
                if !ok {
                    return Err("a track of its copper cannot carry its union".to_string());
                }
                restore.push((stream.clone(), *index, prev));
            }
        }
        validate(board, doc, t, &mapping, pos, file)
    })();
    if let Err(why) = result {
        doc.smart_unions_mut()[pos] = rec;
        for (stream, index, prev) in restore {
            let _ = match stream.as_str() {
                "Tracks6" => doc.tracks_mut().get_mut(index).is_some_and(|t| t.set_union_index(prev)),
                "Arcs6" => doc.arcs_mut().get_mut(index).is_some_and(|a| a.set_union_index(prev)),
                _ => false,
            };
        }
        return Err(why);
    }
    Ok(out != rec)
}

/// Whether two angles are the same direction, where Altium's full turns may differ.
fn angle_close(a: f64, b: f64) -> bool {
    let d = (a - b).rem_euclid(360.0);
    d.min(360.0 - d) < 1e-4
}

/// Within Altium's stored unit (2.54 nm) a coordinate or size may round by a nanometre.
const NEAR_NM: Coord = 3;

fn near(a: Coord, b: Coord) -> bool {
    (a - b).abs() <= NEAR_NM
}

fn near_point(a: Point, b: Point) -> bool {
    near(a.x, b.x) && near(a.y, b.y)
}

/// Whether two arcs cover the same copper: the same circle and the same swept part, in either
/// drawing direction (Altium records only a start and an end angle).
fn same_arc(a: &Arc, b: &Arc) -> bool {
    if !near_point(a.centre, b.centre) || !near(a.radius, b.radius) {
        return false;
    }
    if a.is_circle() || b.is_circle() {
        return a.is_circle() && b.is_circle();
    }
    let forward = angle_close(a.start, b.start) && angle_close(a.sweep, b.sweep);
    let backward = angle_close(a.start + a.sweep, b.start) && angle_close(-a.sweep, b.sweep);
    forward || backward
}

/// Whether two items are the same copper geometry and layer, as import reads them back.
fn same_copper(a: &Kind, b: &Kind) -> bool {
    match (a, b) {
        (Kind::Track { layer: la, a: aa, b: ab, width: wa }, Kind::Track { layer: lb, a: ba, b: bb, width: wb }) => {
            la == lb && near(*wa, *wb) && near_point(*aa, *ba) && near_point(*ab, *bb)
        }
        (Kind::Arc { layer: la, arc: aa, width: wa }, Kind::Arc { layer: lb, arc: ab, width: wb }) => la == lb && near(*wa, *wb) && same_arc(aa, ab),
        _ => false,
    }
}

fn same_straight(a: &Straight, b: &Straight) -> bool {
    near_point(a.a, b.a) && near_point(a.b, b.b) && near(a.width, b.width)
}

/// Require importing `doc` again to give back pattern `t` at record `pos`, with its settings, its
/// straight run, and exactly the new copper records in its lanes.
fn validate(board: &Board, doc: &PcbDoc, t: &Tuning, mapping: &[Vec<(String, usize)>], pos: usize, file: &str) -> Result<(), String> {
    let mut project = Project::new("reimport");
    let mut warnings = vec![];
    let (check, _) = crate::pcb::unpoured(&mut project, doc, file, &mut warnings, board.imported, board.layer_pairs.clone());
    let found: Vec<&Tuning> = check.tunings.iter().filter(|x| x.origin.as_ref().is_some_and(|o| o.file == file && o.stream == STREAM && o.index == pos as u32)).collect();
    let got = match found.as_slice() {
        [one] => *one,
        _ => return Err("importing the file again would not give back one pattern".to_string()),
    };
    if got.settings != t.settings {
        return Err("its settings would not import back the same".to_string());
    }
    if got.lanes.len() != t.lanes.len() {
        return Err("its lanes would not import back the same".to_string());
    }
    for (k, (want, have)) in got.lanes.iter().zip(&t.lanes).enumerate() {
        if want.base.len() != have.base.len() || !want.base.iter().zip(&have.base).all(|(a, b)| same_straight(a, b)) {
            return Err("its straight run would not import back the same".to_string());
        }
        if want.members.len() != have.members.len() {
            return Err("its copper would not import back as one pattern".to_string());
        }
        for (j, (member, (stream, index))) in want.members.iter().zip(&mapping[k]).enumerate() {
            let item = check.items.iter().find(|i| i.id == *member).ok_or_else(|| "its copper would not import back".to_string())?;
            let origin = item.origin.as_ref().ok_or_else(|| "its copper would not import back".to_string())?;
            if origin.file != file || origin.stream.as_str() != stream.as_str() || origin.index != (*index) as u32 {
                return Err("its copper would not import back as its own".to_string());
            }
            let wanted = board.items.iter().find(|i| i.id == have.members[j]).ok_or_else(|| "its new copper is gone".to_string())?;
            if !same_copper(&item.kind, &wanted.kind) || item.net != wanted.net {
                return Err("its copper would not import back the same".to_string());
            }
        }
    }
    Ok(())
}

/// Drop `p`'s record and leave its copper plain, saying which pattern it was.
fn fallback(doc: &mut PcbDoc, p: &Pending, file: &str, report: &mut Report, why: &str) {
    let pos = doc.smart_unions().iter().position(|r| lanes_of(r) > 0 && union_of(r) == Some(p.union));
    let mut nets = BTreeSet::new();
    if let Some(pos) = pos {
        if let Some(net) = doc.smart_unions()[pos].get("NETNAME").or_else(|| doc.smart_unions()[pos].get("TUNEDOBJECT")) {
            nets.insert(net);
        }
        doc.smart_unions_mut().remove(pos);
        *report.deleted.entry(STREAM.into()).or_default() += 1;
    }
    if !doc.union_names().is_empty() && let Some(names) = doc.union_names_mut() {
        names.retain(|n| n.0 != p.union);
    }
    doc.tracks_mut().iter_mut().filter(|t| t.union() == Some(p.union)).for_each(|t| _ = t.set_union_index(0));
    doc.arcs_mut().iter_mut().filter(|t| t.union() == Some(p.union)).for_each(|t| _ = t.set_union_index(0));
    let names: Vec<&str> = nets.iter().map(String::as_str).collect();
    report.warnings.push(format!("{file}: the length tuning patterns changed here are plain tracks in the Altium file, on {}: the copper is the same as here, but Altium cannot change its bumps as a pattern ({why})", names.join(", ")));
}

/// Altium's default tolerance (500 mil), which [`crate::tuning::settings`] reads as `0`.
const DEFAULT_TOLERANCE: Coord = 12_700_000;

/// Write `s`'s changed settings into an existing tuning record, leaving every other field alone:
/// unchanged settings keep their raw values, spellings and omissions, and unknown fields stay.
/// Returns what is wrong when Altium has no exact form for a changed value.
fn put_settings(r: &mut PropRecord, s: &TuningSettings) -> Result<(), String> {
    let was = crate::tuning::settings(r)?;
    if s.size != TuningSize::Manual {
        return Err("its size is automatic, which an Altium tuning record does not hold".into());
    }
    let length = |v: Coord, name: &str| -> Result<String, String> {
        let u = nm_to_units(v);
        (units_to_nm(u) == v).then(|| fmt_mil(u)).ok_or_else(|| format!("its {name} ({v} nm) is not a length an Altium tuning record can hold"))
    };
    let positive = |v: Coord, name: &str| -> Result<String, String> {
        if v <= 0 {
            return Err(format!("its {name} ({v} nm) is not above 0"));
        }
        length(v, name)
    };
    let mut out = r.clone();
    if s.style != was.style {
        let style = match s.style {
            TuningStyle::Accordion => "0",
            TuningStyle::Trombone => "1",
            TuningStyle::Sawtooth => "2",
        };
        out.set("MODE", style);
    }
    if s.corners != was.corners {
        let corners = match s.corners {
            TuningCorners::MiteredLines => "0",
            TuningCorners::MiteredArcs => "1",
            TuningCorners::Rounded => "2",
            TuningCorners::Square => return Err("its corners are square, which an Altium tuning record does not hold".into()),
        };
        out.set("STYLE", corners);
    }
    if s.amplitude != was.amplitude {
        out.set("AMPLITUDE", &positive(s.amplitude, "amplitude")?);
    }
    if s.space != was.space {
        out.set("GAP", &positive(s.space, "gap")?);
    }
    if s.miter != was.miter {
        if !s.miter.is_finite() {
            return Err(format!("its corner size ({}) is not a finite number", s.miter));
        }
        let ratio = s.miter / 100.0;
        let like = r.get("MITTERRADIUSRATIO").unwrap_or_default();
        let text = if like.contains(['E', 'e']) { fmt_float(ratio, &like) } else { ratio.to_string() };
        let read = text.trim().parse::<f64>().ok().map(|v| (v * 1e8).round() / 1e6);
        if !ratio.is_finite() || read != Some(s.miter) {
            return Err(format!("its corner size ({}%) cannot be written to an Altium tuning record", s.miter));
        }
        out.set("MITTERRADIUSRATIO", &text);
    }
    if s.single_side != was.single_side {
        set_bool(&mut out, "SINGLESIDE", s.single_side);
    }
    if s.clip != was.clip {
        set_bool(&mut out, "CLIPTOTARGETLENGTH", s.clip);
    }
    if s.target != was.target {
        let target = match s.target {
            Some(v) => {
                if v <= 0 {
                    return Err(format!("its target length ({v} nm) is not above 0"));
                }
                let u = nm_to_units(v);
                if units_to_nm(u) != v {
                    return Err(format!("its target length ({v} nm) is not a length an Altium tuning record can hold"));
                }
                u.to_string()
            }
            None => "0".into(),
        };
        out.set("TARGETLENGTH", &target);
    }
    if s.target_from != was.target_from {
        let target_from = match s.target_from {
            TargetFrom::Manual => "0",
            TargetFrom::Net => "1",
            TargetFrom::Rules => "2",
        };
        out.set("TARGETLENGTHMODE", target_from);
    }
    if s.tolerance != was.tolerance {
        let tolerance = if s.tolerance == 0 {
            fmt_mil(nm_to_units(DEFAULT_TOLERANCE))
        } else {
            if s.tolerance == DEFAULT_TOLERANCE {
                return Err(format!("its tolerance ({DEFAULT_TOLERANCE} nm) is Altium's default, which reads back as 0"));
            }
            length(s.tolerance, "tolerance")?
        };
        out.set("TOLERANCE", &tolerance);
    }
    if s.amplitude_step != was.amplitude_step {
        out.set("AMPLITUDEINCREMENT", &positive(s.amplitude_step, "amplitude step")?);
    }
    if s.space_step != was.space_step {
        out.set("GAPINCREMENT", &positive(s.space_step, "gap step")?);
    }
    if crate::tuning::settings(&out).as_ref() != Ok(s) {
        return Err("these settings cannot be written to an Altium tuning record without losing a value".into());
    }
    *r = out;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_altium::pcb::Record;

    const SETTING_KEYS: [&str; 12] = ["MODE", "STYLE", "AMPLITUDE", "GAP", "MITTERRADIUSRATIO", "SINGLESIDE", "CLIPTOTARGETLENGTH", "TARGETLENGTH", "TARGETLENGTHMODE", "TOLERANCE", "AMPLITUDEINCREMENT", "GAPINCREMENT"];

    fn record(pair: bool) -> PropRecord {
        let pairs: Vec<(&str, &str)> = if pair {
            vec![
                ("UNIONTYPE", "8"),
                ("UNIONINDEX", "7"),
                ("TUNEDOBJECT", "SIG_A"),
                ("TUNEDOBJECTDIFFPAIR", "SIG_B"),
                ("LINE0", "1"),
                ("LINEOTHER0", "2"),
                ("MODE", "0"),
                ("STYLE", "2"),
                ("AMPLITUDE", "2mil"),
                ("GAP", "1mil"),
                ("MITTERRADIUSRATIO", "0.5"),
                ("SINGLESIDE", "TRUE"),
                ("CLIPTOTARGETLENGTH", "FALSE"),
                ("TARGETLENGTH", "200"),
                ("TARGETLENGTHMODE", "1"),
                ("TOLERANCE", "500mil"),
                ("AMPLITUDEINCREMENT", "1mil"),
                ("GAPINCREMENT", "2mil"),
                ("LOCKED", "TRUE"),
            ]
        } else {
            vec![
                ("UNIONTYPE", "4"),
                ("UNIONINDEX", "9"),
                ("TUNEDOBJECT", "SIG"),
                ("LINE0", "1"),
                ("MODE", "1"),
                ("STYLE", "1"),
                ("AMPLITUDE", "3mil"),
                ("GAP", "1.5mil"),
                ("MITTERRADIUSRATIO", " 5.00000000000000E-0001"),
                ("SINGLESIDE", "False"),
                ("CLIPTOTARGETLENGTH", "TRUE"),
                ("TARGETLENGTH", "400"),
                ("TARGETLENGTHMODE", "2"),
                ("TOLERANCE", "7mil"),
                ("AMPLITUDEINCREMENT", "2mil"),
                ("GAPINCREMENT", "3mil"),
                ("KEEP", "me"),
            ]
        };
        PropRecord::from_pairs(&pairs)
    }

    fn round_trip(pair: bool, change: impl FnOnce(&mut TuningSettings)) {
        let mut r = record(pair);
        let before = r.pairs();
        let mut want = crate::tuning::settings(&r).unwrap();
        change(&mut want);
        put_settings(&mut r, &want).unwrap();
        assert_eq!(crate::tuning::settings(&r).unwrap(), want);
        let after = r.pairs();
        let unrelated = |pairs: &[(String, String)]| pairs.iter().filter(|(k, _)| !SETTING_KEYS.contains(&k.as_str())).cloned().collect::<Vec<_>>();
        assert_eq!(unrelated(&after), unrelated(&before));
    }

    #[test]
    fn settings_round_trip_changed_amplitude_spacing_and_style() {
        for pair in [false, true] {
            round_trip(pair, |s| {
                s.style = TuningStyle::Sawtooth;
                s.amplitude = 4_064_000;
                s.space = 1_524_000;
            });
            round_trip(pair, |s| {
                s.style = TuningStyle::Trombone;
                s.corners = TuningCorners::Rounded;
                s.amplitude_step = 762_000;
                s.space_step = 1_016_000;
            });
        }
    }

    #[test]
    fn changing_one_setting_preserves_omitted_defaults_and_odd_spellings() {
        let mut r = PropRecord::from_pairs(&[
            ("UNIONTYPE", "4"),
            ("UNIONINDEX", "9"),
            ("TUNEDOBJECT", "SIG"),
            ("LINE0", "1"),
            ("MODE", " 0"),
            ("STYLE", " 2 "),
            ("AMPLITUDE", "0.005in"),
            ("GAP", "5"),
            ("MITTERRADIUSRATIO", " 4.00000000000000E-0001"),
            ("SINGLESIDE", "False"),
            ("KEEP", "me"),
        ]);
        let before = r.pairs();
        let old = crate::tuning::settings(&r).unwrap();
        assert_eq!(
            (old.style, old.corners, old.amplitude, old.space, old.miter, old.single_side, old.clip),
            (TuningStyle::Accordion, TuningCorners::Rounded, 127_000, 127_000, 40.0, false, true)
        );
        assert_eq!((old.target, old.target_from, old.tolerance, old.amplitude_step, old.space_step), (None, TargetFrom::Manual, 0, 25_400, 25_400));
        let mut want = old.clone();
        want.tolerance = 127_000;
        put_settings(&mut r, &want).unwrap();
        assert_eq!(crate::tuning::settings(&r).unwrap(), want);
        let untouched = |pairs: &[(String, String)]| pairs.iter().filter(|(k, _)| k != "TOLERANCE").cloned().collect::<Vec<_>>();
        assert_eq!(untouched(&r.pairs()), untouched(&before));
        assert_eq!(r.get("TOLERANCE").as_deref(), Some("5mil"));
        for key in ["AMPLITUDEINCREMENT", "GAPINCREMENT", "TARGETLENGTH", "TARGETLENGTHMODE"] {
            assert!(!r.contains(key), "{key}");
        }
        want.amplitude_step = 50_800;
        put_settings(&mut r, &want).unwrap();
        assert_eq!(crate::tuning::settings(&r).unwrap(), want);
        let still = |pairs: &[(String, String)]| pairs.iter().filter(|(k, _)| !["TOLERANCE", "AMPLITUDEINCREMENT"].contains(&k.as_str())).cloned().collect::<Vec<_>>();
        assert_eq!(still(&r.pairs()), still(&before));
        assert_eq!((r.get("TOLERANCE").as_deref(), r.get("AMPLITUDEINCREMENT").as_deref()), (Some("5mil"), Some("2mil")));
        for key in ["GAPINCREMENT", "TARGETLENGTH", "TARGETLENGTHMODE"] {
            assert!(!r.contains(key), "{key}");
        }
    }

    #[test]
    fn settings_round_trip_pair_and_single_records_preserving_unrelated_fields() {
        for pair in [false, true] {
            round_trip(pair, |s| {
                s.corners = TuningCorners::MiteredArcs;
                s.single_side = !s.single_side;
                s.clip = !s.clip;
                s.target = Some(1_016_000);
                s.target_from = TargetFrom::Rules;
                s.tolerance = 254_000;
            });
            round_trip(pair, |s| {
                s.corners = TuningCorners::MiteredLines;
                s.target = None;
                s.target_from = TargetFrom::Manual;
                s.tolerance = 0;
                s.miter = 0.0;
            });
        }
    }

    #[test]
    fn settings_reject_unrepresentable_values_and_change_nothing() {
        let mut base = record(true);
        base.set("GAPINCREMENT", "3mil");
        let bad: Vec<Box<dyn Fn(&mut TuningSettings)>> = vec![
            Box::new(|s| s.size = TuningSize::Auto),
            Box::new(|s| s.corners = TuningCorners::Square),
            Box::new(|s| s.amplitude = 1),
            Box::new(|s| s.space = 0),
            Box::new(|s| s.amplitude_step = 0),
            Box::new(|s| s.space_step = -25_400),
            Box::new(|s| s.tolerance = DEFAULT_TOLERANCE),
            Box::new(|s| s.miter = 1.234_567_8),
            Box::new(|s| s.target = Some(1)),
            Box::new(|s| s.target = Some(0)),
            Box::new(|s| s.miter = f64::NAN),
        ];
        for change in bad {
            let mut r = base.clone();
            let before = r.raw().to_vec();
            let mut want = crate::tuning::settings(&r).unwrap();
            change(&mut want);
            assert!(put_settings(&mut r, &want).is_err(), "{want:?}");
            assert_eq!(r.raw(), before);
        }
        base.set("GAPINCREMENT", "2mil");
        let before = base.raw().to_vec();
        let mut want = crate::tuning::settings(&base).unwrap();
        want.amplitude_step = 1;
        assert!(put_settings(&mut base, &want).is_err());
        assert_eq!(base.raw(), before);
    }
}
