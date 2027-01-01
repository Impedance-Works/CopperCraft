//! Every built-in part id stays put, with the same symbol and footprint, listed in `builtin_ids.txt`.
//!
//! Saved projects name parts by id, so a changed or missing built-in part must be put back. A new
//! built-in part is added to the list by running this test with `COPPERCRAFT_WRITE_BUILTIN_IDS=1`.

use coppercraft_model::pcb;
use coppercraft_parts::{Library, Part};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const LIST: &str = "tests/builtin_ids.txt";

fn short_hash(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect()
}

fn json<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).expect("built-in part data serializes")
}

fn symbols_hash(p: &Part) -> String {
    short_hash(&json(&serde_json::json!({"symbol": &p.symbol, "units": &p.units})))
}

fn footprint_hash(p: &Part) -> String {
    short_hash(&json(&p.footprint))
}

fn pad_count(p: &Part) -> usize {
    p.footprint.items.iter().filter(|i| matches!(&i.kind, pcb::Kind::Pad(_))).count()
}

/// The line of `builtin_ids.txt` for `p`: id, pins, pads, symbol hash, footprint hash.
fn line(p: &Part) -> String {
    assert!(!p.id.contains('\t'), "built-in id {:?} holds a tab", p.id);
    format!("{}\t{}\t{}\t{}\t{}", p.id, p.pins().count(), pad_count(p), symbols_hash(p), footprint_hash(p))
}

struct Saved {
    pins: usize,
    pads: usize,
    symbol: String,
    footprint: String,
}

fn parse(saved: &str) -> BTreeMap<String, Saved> {
    let mut out = BTreeMap::new();
    for text in saved.lines().map(|l| l.trim_end_matches('\r')).filter(|l| !l.is_empty()) {
        let cols: Vec<&str> = text.split('\t').collect();
        assert_eq!(cols.len(), 5, "bad line in {LIST}: {text:?}");
        let number = |v: &str| v.parse::<usize>().unwrap_or_else(|_| panic!("bad count in {LIST}: {text:?}"));
        out.insert(cols[0].to_string(), Saved { pins: number(cols[1]), pads: number(cols[2]), symbol: cols[3].to_string(), footprint: cols[4].to_string() });
    }
    out
}

fn ids(list: &[String]) -> String {
    if list.len() <= 20 { list.join(", ") } else { format!("{} and {} more", list[..20].join(", "), list.len() - 20) }
}

/// What is wrong with the saved list beside `parts`: missing ids, changed symbols or footprints,
/// and new ids. An empty result means the list matches.
fn problems(saved: &str, parts: &[Part]) -> Vec<String> {
    let listed = parse(saved);
    let now: BTreeMap<String, &Part> = parts.iter().map(|p| (p.id.clone(), p)).collect();
    let (mut missing, mut symbol, mut footprint, mut both) = (vec![], vec![], vec![], vec![]);
    for (id, old) in &listed {
        let Some(&p) = now.get(id) else {
            missing.push(id.clone());
            continue;
        };
        let symbol_changed = old.symbol != symbols_hash(p) || old.pins != p.pins().count();
        let footprint_changed = old.footprint != footprint_hash(p) || old.pads != pad_count(p);
        match (symbol_changed, footprint_changed) {
            (true, true) => both.push(id.clone()),
            (true, false) => symbol.push(id.clone()),
            (false, true) => footprint.push(id.clone()),
            (false, false) => {}
        }
    }
    let new: Vec<String> = now.keys().filter(|id| !listed.contains_key(id.as_str())).cloned().collect();
    let mut out = vec![];
    if !missing.is_empty() {
        out.push(format!("Missing built-in ids: {}. Put these ids back, because saved projects use them.", ids(&missing)));
    }
    if !symbol.is_empty() {
        out.push(format!("Built-in ids whose symbol changed: {}. Put them back as they were, because saved projects use the symbol.", ids(&symbol)));
    }
    if !footprint.is_empty() {
        out.push(format!("Built-in ids whose footprint changed: {}. Put them back as they were, because saved projects use the footprint.", ids(&footprint)));
    }
    if !both.is_empty() {
        out.push(format!("Built-in ids whose symbol and footprint changed: {}. Put them back as they were, because saved projects use them.", ids(&both)));
    }
    if !new.is_empty() {
        out.push(format!("New built-in ids: {}. Add them to crates/coppercraft-parts/tests/builtin_ids.txt by running this test with COPPERCRAFT_WRITE_BUILTIN_IDS=1 (write mode adds new lines only).", ids(&new)));
    }
    out
}

/// The saved text with lines for new ids added, sorted by id. Every line already there is kept as it is.
fn add_new_lines(saved: &str, parts: &[Part]) -> String {
    let mut lines: Vec<(String, String)> =
        saved.lines().map(|l| l.trim_end_matches('\r')).filter(|l| !l.is_empty()).map(|l| (l.split('\t').next().unwrap_or_default().to_string(), l.to_string())).collect();
    let listed: BTreeSet<String> = lines.iter().map(|(id, _)| id.clone()).collect();
    for p in parts {
        if !listed.contains(&p.id) {
            lines.push((p.id.clone(), line(p)));
        }
    }
    lines.sort_by(|a, b| a.0.cmp(&b.0));
    lines.into_iter().map(|(_, l)| format!("{l}\n")).collect()
}

/// The saved ids that are no longer listed but still find a part, each with that part: a project
/// that names the old id must get the same symbol and footprint from it.
fn renamed(saved: &str) -> Vec<Part> {
    let lib = Library::default();
    parse(saved).into_keys().filter(|id| coppercraft_parts::renamed(id).is_some()).filter_map(|id| Some(Part { id: id.clone(), ..lib.get(&id)?.clone() })).collect()
}

#[test]
fn built_in_ids_stay_put() {
    let mut parts = Library::default().parts;
    parts.extend_from_slice(coppercraft_parts::generics::later());
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(LIST);
    let saved = std::fs::read_to_string(&path).unwrap();
    parts.extend(renamed(&saved));
    if std::env::var("COPPERCRAFT_WRITE_BUILTIN_IDS").is_ok_and(|v| v == "1") {
        let updated = add_new_lines(&saved, &parts);
        let left = problems(&updated, &parts);
        if updated != saved {
            std::fs::write(&path, &updated).unwrap();
        }
        assert!(left.is_empty(), "{}", left.join("\n\n"));
        if updated != saved {
            panic!("written, look at the change");
        }
    }
    let left = problems(&saved, &parts);
    assert!(left.is_empty(), "{}", left.join("\n\n"));
}

fn sample() -> Vec<Part> {
    let lib = Library::default();
    ["RES-0603", "CAP-0402"].iter().map(|id| lib.get(id).unwrap().clone()).collect()
}

fn listed(parts: &[Part]) -> String {
    parts.iter().map(|p| format!("{}\n", line(p))).collect()
}

#[test]
fn an_unchanged_list_has_no_problems_and_reads_crlf() {
    let parts = sample();
    assert!(problems(&listed(&parts), &parts).is_empty());
    assert!(problems(&listed(&parts).replace('\n', "\r\n"), &parts).is_empty());
}

#[test]
fn a_moved_pad_is_a_footprint_change() {
    let parts = sample();
    let mut changed = parts.clone();
    let item = changed[0].footprint.items.iter_mut().find(|i| matches!(&i.kind, pcb::Kind::Pad(_))).unwrap();
    if let pcb::Kind::Pad(pad) = &mut item.kind {
        pad.at.x += 100_000;
    }
    let found = problems(&listed(&parts), &changed);
    assert_eq!(found.len(), 1, "{found:?}");
    let msg = &found[0];
    assert!(msg.contains(&parts[0].id) && msg.contains("footprint changed") && !msg.contains("symbol"), "{msg}");
    assert!(msg.contains("Put them back"), "{msg}");
}

#[test]
fn a_renamed_pin_is_a_symbol_change() {
    let parts = sample();
    let mut changed = parts.clone();
    changed[0].symbol.pins[0].name = "RENAMED".into();
    let found = problems(&listed(&parts), &changed);
    assert_eq!(found.len(), 1, "{found:?}");
    let msg = &found[0];
    assert!(msg.contains(&parts[0].id) && msg.contains("symbol changed") && !msg.contains("footprint"), "{msg}");
    assert!(msg.contains("Put them back"), "{msg}");
}

#[test]
fn a_removed_part_is_missing() {
    let parts = sample();
    let kept = parts[1..].to_vec();
    let found = problems(&listed(&parts), &kept);
    assert_eq!(found.len(), 1, "{found:?}");
    let msg = &found[0];
    assert!(msg.contains("Missing built-in ids") && msg.contains(&parts[0].id) && msg.contains("Put these ids back"), "{msg}");
    assert!(!msg.contains(&parts[1].id), "{msg}");
}

#[test]
fn an_added_part_needs_the_write_mode() {
    let parts = sample();
    let added = Library::default().get("CAP-0805").unwrap().clone();
    let mut now = parts.clone();
    now.push(added.clone());
    let found = problems(&listed(&parts), &now);
    assert_eq!(found.len(), 1, "{found:?}");
    let msg = &found[0];
    assert!(msg.contains("New built-in ids") && msg.contains(&added.id) && msg.contains("COPPERCRAFT_WRITE_BUILTIN_IDS=1"), "{msg}");
    assert!(!msg.contains(&parts[0].id), "{msg}");
}

#[test]
fn write_mode_adds_only_new_ids_and_keeps_existing_lines() {
    let parts = sample();
    let old = format!("{}\t0\t0\told-symbol\told-footprint\n", parts[0].id);
    let updated = add_new_lines(&old, &parts);
    assert!(updated.contains(&old), "{updated}");
    assert!(updated.starts_with(&format!("{}\n", line(&parts[1]))), "{updated}");
    assert_eq!(updated.matches('\n').count(), 2, "{updated}");
    let found = problems(&updated, &parts);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains(&parts[0].id) && found[0].contains("symbol and footprint changed"), "{found:?}");
}
