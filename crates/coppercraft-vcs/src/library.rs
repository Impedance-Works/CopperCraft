//! Merging a `.cclib` library. Its parts name their symbols and footprints by ids the writer picks
//! from all the parts there are, so a new part can rename the symbol of another and lines cannot be
//! merged on their own. Each part is merged with its own symbols and footprint instead, and the file
//! is written anew from what comes out.

use crate::merge::{Merged, how, mark, unread};
use coppercraft_model::pcb::Footprint;
use coppercraft_parts::Part;
use coppercraft_parts::cclib::{Contents, FORMAT, parse_all, text_with};
use std::collections::{BTreeMap, BTreeSet};

/// Whether a text is a library.
pub(super) fn is_library(text: &str) -> bool {
    text.lines().find(|l| !l.trim().is_empty()).is_some_and(|l| l.contains("\"format\":\"cclib "))
}

/// Merge two libraries changed from `base`, which is empty where both sides added theirs. A side
/// with no text is a deleted library. One that cannot be read is a conflict, whatever is preferred.
pub(super) fn merge(base: &str, ours: &str, theirs: &str, prefer: Option<&str>) -> Merged {
    let empty = format!("{{\"format\":\"{FORMAT}\"}}\n");
    let read = |text: &str, whose: &str| {
        let text = if text.trim().is_empty() { empty.as_str() } else { text };
        parse_all(text).map_err(|e| format!("{whose} library cannot be read ({e}): take a version of the file that opens, or mend it, and merge again"))
    };
    let (o, a, b) = match (read(base, "the common"), read(ours, "our"), read(theirs, "their")) {
        (Ok(o), Ok(a), Ok(b)) => (o, a, b),
        (Err(e), ..) | (_, Err(e), _) | (.., Err(e)) => return unread(ours, theirs, e),
    };
    let deleted = |text: &str| text.trim().is_empty();
    if !deleted(base) && deleted(ours) != deleted(theirs) && let Some(side) = prefer {
        let survivor = if deleted(ours) { &b } else { &a };
        if *survivor != o {
            let picked = if side == "theirs" { &b } else { &a };
            return Merged { text: text_with(&picked.parts, &picked.footprints), conflicts: vec![], ids: vec![] };
        }
    }
    let mut conflicts = vec![];
    let (po, pa, pb) = (parts(&o), parts(&a), parts(&b));
    let (mut all, mut disputed) = (vec![], BTreeSet::new());
    for id in pa.keys().chain(pb.keys()).collect::<BTreeSet<_>>() {
        let (was, x, y) = (po.get(id), pa.get(id), pb.get(id));
        // Preferring a side settles only what cannot be put together.
        if let (Err(()), Some(o), Some(a), Some(b)) = (settle(was, x, y, None), was, x, y)
            && let Some(part) = both(o, a, b)
        {
            all.push(part);
            continue;
        }
        match settle(was, x, y, prefer) {
            Ok(part) => all.extend(part.copied().cloned()),
            Err(()) => {
                conflicts.push(format!("part {id} was {}", how(x.is_some(), y.is_some())));
                disputed.insert(id.to_string());
                all.extend(x.copied().cloned());
                all.extend(y.map(|p| Part { id: theirs_of(id), ..(*p).clone() }));
            }
        }
    }
    let (fo, fa, fb) = (alone(&o, &o), alone(&a, &o), alone(&b, &o));
    let mut footprints = vec![];
    for key in fa.keys().chain(fb.keys()).collect::<BTreeSet<_>>() {
        let (x, y) = (fa.get(key), fb.get(key));
        match settle(fo.get(key), x, y, prefer) {
            Ok(f) => footprints.extend(f.copied().cloned()),
            Err(()) => {
                conflicts.push(format!("footprint {} was {} (the merged file has every version that is left)", key.0, how(x.is_some(), y.is_some())));
                footprints.extend(x.into_iter().chain(y).map(|f| (*f).clone()));
            }
        }
    }
    let ids = conflicts.iter().map(|_| None).collect();
    let text = text_with(&all, &footprints);
    Merged { text: if disputed.is_empty() { text } else { marked(&text, &disputed) }, conflicts, ids }
}

/// The side that changed something, or the preferred one where both did; an error where none is.
fn settle<'a, T: PartialEq>(was: Option<&'a T>, ours: Option<&'a T>, theirs: Option<&'a T>, prefer: Option<&str>) -> Result<Option<&'a T>, ()> {
    match prefer {
        _ if ours == theirs || theirs == was => Ok(ours),
        _ if ours == was => Ok(theirs),
        Some("theirs") => Ok(theirs),
        Some(_) => Ok(ours),
        None => Err(()),
    }
}

/// A part whose drawings one side changed, perhaps with a footprint many parts share, and the other
/// side only its data. What was said of its check against the datasheet must be what it was: that
/// was not about the new drawings.
fn both(o: &Part, a: &Part, b: &Part) -> Option<Part> {
    let with = |data: &Part, drawn: &Part| Part { symbol: drawn.symbol.clone(), units: drawn.units.clone(), footprint: drawn.footprint.clone(), ..data.clone() };
    [(a, b), (b, a)].into_iter().find(|(data, drawn)| with(o, data) == *o && with(drawn, o) == *o && data.verified == o.verified && data.checked_against == o.checked_against).map(|(data, drawn)| with(data, drawn))
}

fn parts(c: &Contents) -> BTreeMap<&str, &Part> {
    c.parts.iter().map(|p| (p.id.as_str(), p)).collect()
}

/// The footprints no part names, by name and place among those of the name. One `base` has on its
/// own that a part names here is still there.
fn alone<'a>(c: &'a Contents, base: &'a Contents) -> BTreeMap<(&'a str, usize), &'a Footprint> {
    let by_name = |list: &'a [Footprint]| {
        let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
        list.iter().map(|f| {
            let n = seen.entry(&f.name).or_default();
            *n += 1;
            ((f.name.as_str(), *n), f)
        }).collect::<BTreeMap<_, _>>()
    };
    let mut out = by_name(&c.footprints);
    for (key, f) in by_name(&base.footprints) {
        if c.parts.iter().any(|p| p.footprint == *f) {
            out.entry(key).or_insert(f);
        }
    }
    out
}

/// The id their version of a disputed part has while the text is written.
fn theirs_of(id: &str) -> String {
    format!("{id} (theirs)")
}

/// The text with both versions of each part in `disputed` between markers, under its own id.
fn marked(text: &str, disputed: &BTreeSet<String>) -> String {
    let mut versions: BTreeMap<&String, [Option<String>; 2]> = disputed.iter().map(|id| (id, [None, None])).collect();
    let mut out = String::new();
    for line in text.lines() {
        let mut v: serde_json::Value = serde_json::from_str(line).unwrap_or_default();
        let id = v["part"]["id"].as_str().unwrap_or_default().to_string();
        if let Some(ours) = versions.get_mut(&id) {
            ours[0] = Some(line.to_string());
        } else if let Some((id, theirs)) = versions.iter_mut().find(|(d, _)| theirs_of(d) == id) {
            v["part"]["id"] = id.as_str().into();
            theirs[1] = Some(v.to_string());
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    for [ours, theirs] in versions.values() {
        mark(ours.as_ref(), theirs.as_ref(), &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_parts::builtin;
    use coppercraft_parts::cclib::to_text;

    fn part(id: &str) -> Part {
        builtin().into_iter().find(|p| p.id == id).unwrap()
    }

    #[test]
    fn a_library_deleted_on_one_side_merges_its_parts() {
        let have = [part("CAP-0603"), part("RES-0603")];
        let base = to_text(&have);
        let changed = to_text(&[have[0].clone(), Part { description: "ours".into(), ..have[1].clone() }]);
        assert_eq!(merge(&base, &changed, "", None).conflicts, ["part RES-0603 was changed on our side and deleted on theirs"]);
        assert_eq!(merge(&base, "", &changed, None).conflicts, ["part RES-0603 was deleted on our side and changed on theirs"]);
        let m = merge(&base, &base, "", None);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert!(parse_all(&m.text).unwrap().parts.is_empty());
        let m = merge(&base, &changed, "", Some("ours"));
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert_eq!(parse_all(&m.text).unwrap().parts[1].description, "ours");
        let m = merge(&base, &changed, "", Some("theirs"));
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert!(parse_all(&m.text).unwrap().parts.is_empty());
    }
}
