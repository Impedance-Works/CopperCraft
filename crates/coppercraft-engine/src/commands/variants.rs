//! Project variants (which parts are fitted in each build of the design) and reports that are
//! not tied to one board: component cross reference, project hierarchy and Measure Distance.

use super::P;
use super::sch_audit::{ORDER_FIELDS, order_value};
use crate::{Command, Error, Result, Session, no_params, params, params_part};
use coppercraft_connect::channels;
use coppercraft_connect::variants::{Index, of_alternate};
use coppercraft_model::variant::covers;
use coppercraft_model::{Param, PartRef, Project, StoredVariant, sch};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub fn all() -> Vec<&'static Command> {
    vec![&LIST, &ADD, &RENAME, &REMOVE, &FIT, &SET_FLAGS, &EXCLUDE, &SET_ACTIVE, &SET_PARAM, &ALTERNATE, &OUTJOB_VARIANT, &CROSS_REFERENCE, &HIERARCHY, &MEASURE, &EXPORT_CSV]
}

/// A variant by name (any case) or index.
fn find(p: &Project, v: &Value) -> Result<usize> {
    let names = || p.variants.iter().map(|v| v.name.as_str()).collect::<Vec<_>>().join(", ");
    let none = || if p.variants.is_empty() { "the project has no variants (add one with project.variant.add)".to_string() } else { format!("the variants are: {}", names()) };
    match v {
        Value::Number(n) => n.as_u64().map(|i| i as usize).filter(|i| *i < p.variants.len()).ok_or_else(|| Error::Refused(format!("there is no variant {n}; {}", none()))),
        Value::String(s) => p.variants.iter().position(|x| x.name.eq_ignore_ascii_case(s.trim())).ok_or_else(|| Error::Refused(format!("there is no variant `{s}`; {}", none()))),
        _ => Err(Error::Refused(format!("`variant` is a name or an index; {}", none()))),
    }
}

/// The project with variant `name` as its active one; empty is the base design.
pub(super) fn with_active(p: &Project, name: &str) -> Result<Project> {
    let on = if name.trim().is_empty() { None } else { Some(find(p, &json!(name))?) };
    let mut p = p.clone();
    p.variants.iter_mut().enumerate().for_each(|(i, v)| v.active = Some(i) == on);
    Ok(p)
}

use coppercraft_model::designator_key;

/// Every designator in the schematic or on a board, sorted.
fn designators(p: &Project) -> Vec<String> {
    let mut all: Vec<String> = coppercraft_connect::channels::parts(p).project.sch_components().map(|(_, c)| c.designator.clone()).chain(p.boards.iter().flat_map(|b| b.components.iter().map(|c| c.designator.clone()))).collect();
    all.sort_by_key(|d| designator_key(d));
    all.dedup();
    all
}

/// A variant as project.variant.list shows it: by the names the sheets use now, with each entry's
/// key and what the boards call it where that differs.
fn variant_json(p: &Project, v: &StoredVariant) -> Value {
    let index = Index::new(&channels::parts(p));
    let view = index.view(p, v, None);
    let overrides: Vec<Value> = view.overrides.iter().map(|(d, q)| json!({"designator": d, "name": q.name, "value": q.value})).collect();
    let dormant = index.dormant(p, v);
    let mut refs: Vec<&PartRef> = v.not_fitted.iter().chain(&v.not_in_bom).chain(&v.not_in_pos_files).chain(&v.not_on_board).chain(v.overrides.iter().map(|(r, _)| r)).collect();
    refs.sort();
    refs.dedup();
    let entries: Vec<Value> = refs.into_iter().map(|r| {
        let mut e = serde_json::to_value(r).unwrap_or_default();
        let name = match r {
            PartRef::Part { part, .. } => index.name_of(part).map(str::to_string),
            _ => None,
        };
        let mut boards = serde_json::Map::new();
        for (board, d) in index.on_boards(p, r) {
            if name.as_deref() != Some(d.as_str()) {
                boards.insert(board, json!(d));
            }
        }
        e["designator"] = json!(name);
        if !boards.is_empty() {
            e["boards"] = Value::Object(boards);
        }
        e["dormant"] = json!(dormant.contains(&r));
        e
    }).collect();
    json!({"name": v.name, "active": v.active, "not_fitted": view.not_fitted, "not_in_bom": view.not_in_bom, "not_in_pos_files": view.not_in_pos_files, "not_on_board": view.not_on_board, "overrides": overrides, "entries": entries})
}

/// A part a command names: by designator, or by the key project.variant.list shows.
#[derive(Deserialize, Clone)]
#[serde(untagged)]
enum Which {
    Name(String),
    Key { part: String },
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Whichs {
    One(Which),
    Many(Vec<Which>),
}

impl Whichs {
    fn list(self) -> Vec<Which> {
        match self {
            Whichs::One(d) => vec![d],
            Whichs::Many(d) => d,
        }
    }
}

/// The part a command named: what to call it, the entries that mean it, and whether it is only
/// left in a variant (no such part any more).
struct Named {
    name: String,
    refs: Vec<PartRef>,
    gone: bool,
}

/// Which part `x` is. A name means the sheets' part and whatever the boards call that; when those
/// are different parts it is refused.
fn lookup(p: &Project, index: &Index, x: &Which) -> Result<Named> {
    let entries = || p.variants.iter().flat_map(|v| v.not_fitted.iter().chain(&v.not_in_bom).chain(&v.not_in_pos_files).chain(&v.not_on_board).chain(v.overrides.iter().map(|(r, _)| r)));
    let n = match x {
        Which::Key { part } => {
            let on_sheets = index.parts().find(|(d, k)| index.about(part, k) || index.name_of(part) == Some(*d)).map(|(d, _)| d.to_string());
            let on_board = || p.boards.iter().flat_map(|b| &b.components).find(|c| covers(part, &c.part)).map(|c| c.designator.clone());
            let written = entries().find(|r| matches!(r, PartRef::Part { part: k, .. } if k == part)).map(|r| r.was().to_string());
            let gone = on_sheets.is_none() && on_board().is_none();
            let name = on_sheets.or_else(on_board).or(written).ok_or_else(|| Error::Refused(format!("no part has the key `{part}` (project.variant.list shows the keys of the variants' parts)")))?;
            return Ok(Named { refs: vec![PartRef::Part { part: part.clone(), was: name.clone() }], name, gone });
        }
        Which::Name(n) => n.as_str(),
    };
    // Key to the places that call that part `n`.
    let mut hits: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if let Some(k) = index.key(n) {
        hits.entry(k.to_string()).or_default().push("on the sheets".into());
    }
    let mut only = vec![];
    for b in &p.boards {
        for c in b.components.iter().filter(|c| c.designator == n) {
            if !c.part.is_empty() {
                let k = index.name_of(&c.part).and_then(|d| index.key(d)).map_or_else(|| c.part.clone(), str::to_string);
                hits.entry(k).or_default().push(format!("on board {}", b.name));
            } else if index.key(n).is_none() {
                only.push(PartRef::BoardPart { board_part: c.id, was: n.to_string() });
            }
        }
    }
    if hits.len() > 1 {
        let each: Vec<String> = hits.iter().map(|(k, at)| format!("{{\"part\": \"{k}\"}} {}{}", at.join(" and "), index.name_of(k).filter(|d| *d != n).map(|d| format!(" (called {d} on the sheets)")).unwrap_or_default())).collect();
        return Err(Error::Refused(format!("{n} is more than one part: {}. Update the PCB (pcb.update_from_schematic) first, or name the one you mean by its key", each.join(", "))));
    }
    if let Some((k, _)) = hits.into_iter().next() {
        let name = index.name_of(&k).unwrap_or(n).to_string();
        only.insert(0, PartRef::Part { part: index.entry_key(&k), was: name.clone() });
        return Ok(Named { name, refs: only, gone: false });
    }
    if !only.is_empty() {
        return Ok(Named { name: n.to_string(), refs: only, gone: false });
    }
    let left: BTreeSet<PartRef> = entries().filter(|r| r.was() == n).cloned().collect();
    Ok(Named { name: n.to_string(), refs: left.into_iter().collect(), gone: true })
}

/// Look up every part named, refusing names no part has; with `clear`, a name or key that only a
/// variant still has is taken too, so its entry can be removed.
fn named(p: &Project, index: &Index, which: &[Which], clear: bool) -> Result<Vec<Named>> {
    let all: Vec<Named> = which.iter().map(|x| lookup(p, index, x)).collect::<Result<_>>()?;
    let unknown: Vec<&str> = all.iter().filter(|n| n.refs.is_empty() || (n.gone && !clear)).map(|n| n.name.as_str()).collect();
    if !unknown.is_empty() {
        return Err(super::channels::no_component(p, unknown[0], &format!("no component {} in the design (designators are case sensitive; annotate first if parts are still R?)", unknown.join(", "))));
    }
    Ok(all)
}

/// Whether entry `e` says something about the part `r` names.
fn same(index: &Index, e: &PartRef, r: &PartRef) -> bool {
    match (e, r) {
        (PartRef::Part { part: e, .. }, PartRef::Part { part: k, .. }) => e == k || index.about(e, k) || covers(k, e),
        (PartRef::BoardPart { board_part: a, .. }, PartRef::BoardPart { board_part: b, .. }) => a == b,
        (PartRef::Legacy(n) | PartRef::Name { name: n }, _) => n == r.was(),
        _ => e == r,
    }
}

/// What is left of entry `e` without the part `r`: an entry for that part in every channel
/// becomes one for each other channel.
fn without(index: &Index, e: PartRef, r: &PartRef) -> Vec<PartRef> {
    if !same(index, &e, r) {
        return vec![e];
    }
    match (&e, r) {
        (PartRef::Part { part: e, .. }, PartRef::Part { part: k, .. }) => index.parts().filter(|(_, other)| index.about(e, other) && !index.about(k, other) && !covers(k, other)).map(|(d, other)| PartRef::Part { part: other.to_string(), was: d.to_string() }).collect(),
        _ => vec![],
    }
}

fn sort(v: &mut StoredVariant) {
    for list in [&mut v.not_fitted, &mut v.not_in_bom, &mut v.not_in_pos_files, &mut v.not_on_board] {
        list.sort_by_cached_key(|r| (designator_key(r.was()), r.clone()));
        list.dedup();
    }
    v.overrides.sort_by_cached_key(|(r, _)| designator_key(r.was()));
}

/// Which of the three flags an entry sets: not in the BOM, not in the position files, or not on the
/// board.
#[derive(Clone, Copy)]
enum Flag {
    Bom,
    Pos,
    Board,
}

impl Flag {
    fn list<'a>(self, v: &'a mut StoredVariant) -> &'a mut Vec<PartRef> {
        match self {
            Flag::Bom => &mut v.not_in_bom,
            Flag::Pos => &mut v.not_in_pos_files,
            Flag::Board => &mut v.not_on_board,
        }
    }
}

/// Set or clear one flag of the part `r`.
fn set_flag(v: &mut StoredVariant, index: &Index, r: &PartRef, flag: Flag, excluded: bool) {
    let list = flag.list(v);
    let off = match r {
        PartRef::Part { part, .. } => list.iter().any(|e| matches!(e, PartRef::Part { part: e, .. } if index.about(e, part))),
        _ => list.contains(r),
    };
    if excluded {
        if !off {
            list.push(r.clone());
        }
    } else {
        *list = std::mem::take(list).into_iter().flat_map(|e| without(index, e, r)).collect();
    }
    sort(v);
}

/// Fit or leave off the part `r`.
fn set_fitted(v: &mut StoredVariant, index: &Index, r: &PartRef, fitted: bool) {
    let off = match r {
        PartRef::Part { part, .. } => v.not_fitted.iter().any(|e| matches!(e, PartRef::Part { part: e, .. } if index.about(e, part))),
        _ => v.not_fitted.contains(r),
    };
    if fitted {
        v.not_fitted = std::mem::take(&mut v.not_fitted).into_iter().flat_map(|e| without(index, e, r)).collect();
    } else if !off {
        v.not_fitted.push(r.clone());
    }
    sort(v);
}

fn new_name(p: &Project, name: &str, except: Option<usize>) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Error::Refused("a variant needs a `name`, such as \"Lite\" or \"No USB\"".into()));
    }
    if p.variants.iter().enumerate().any(|(i, v)| Some(i) != except && v.name.eq_ignore_ascii_case(name)) {
        return Err(Error::Refused(format!("there is already a variant `{name}`; pick another name")));
    }
    Ok(name.to_string())
}

cmd!(LIST, "project.variant.list", "Variants", "List the project's variants: each one's name, whether it is the active one, the designators it does not fit, and the designators it leaves out of the bill of materials (`not_in_bom`) or the position files (`not_in_pos_files`) or marks not on the board (`not_on_board`). A variant is one build of the design with some parts left off (DNP, do not populate), such as a cheaper version without a USB port. `components` lists every designator. `entries` are what the variant holds: each names a part itself (`part`, a key that stays the same when the part is renamed), with its `designator` now, the names boards that are behind call it (`boards`) and `dormant` when the part is gone.", edits: false, effect: Reads,
    example: json!({}),
    run: |s, v| {
        no_params("project.variant.list", v)?;
        let p = &s.project;
        Ok(json!({"variants": p.variants.iter().map(|v| variant_json(p, v)).collect::<Vec<_>>(), "active": p.active_variant().map(|v| v.name.clone()), "components": designators(p)}))
    });

cmd!(ADD, "project.variant.add", "Add Variant", "Add a variant called `name`. Everything is fitted until you mark parts with project.variant.fit, unless `from` names a variant to copy. `active: true` also makes it the active variant.", edits: true,
    example: json!({"name": "Lite"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { name: String, from: Option<Value>, #[serde(default)] active: bool }
        let a: A = params("project.variant.add", v)?;
        let name = new_name(&s.project, &a.name, None)?;
        let mut var = match &a.from {
            Some(f) => StoredVariant { active: false, ..s.project.variants[find(&s.project, f)?].clone() },
            None => StoredVariant::default(),
        };
        var.name = name.clone();
        if a.active {
            s.project.variants.iter_mut().for_each(|v| v.active = false);
            var.active = true;
        }
        s.project.variants.push(var);
        Ok(json!({"variant": s.project.variants.len() - 1, "name": name}))
    });

/// The Export Set files beside the project that build variant `name`, or an output of it.
fn jobs_of(project: Option<&std::path::Path>, name: &str) -> Vec<String> {
    let Some(dir) = project.map(super::design::project_dir) else { return vec![] };
    let builds = |f: &std::path::Path| std::fs::read_to_string(f).ok().and_then(|t| coppercraft_outjob::OutJob::parse(&t).ok())
        .is_some_and(|j| j.variant.iter().chain(j.containers.iter().flat_map(|c| &c.outputs).filter_map(|o| o.variant.as_ref())).any(|v| v == name));
    coppercraft_outjob::OutJob::files_in(&dir).iter().filter(|f| builds(f)).filter_map(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned()).collect()
}

cmd!(RENAME, "project.variant.rename", "Rename Variant", "Rename variant `variant` (its name or index) to `name`. Export sets that build it by name stop until they have the new one: `warning` names those beside the project and how to set it.", edits: true,
    example: json!({"variant": "Lite", "name": "Basic"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { variant: Value, name: String }
        let a: A = params("project.variant.rename", v)?;
        let i = find(&s.project, &a.variant)?;
        let name = new_name(&s.project, &a.name, Some(i))?;
        let old = std::mem::replace(&mut s.project.variants[i].name, name.clone());
        let mut r = json!({"variant": i, "name": name});
        let jobs = jobs_of(s.path.as_deref(), &old);
        if !jobs.is_empty() && old != name {
            r["warning"] = json!(format!("{} still builds variant {old} and will not run until it has the new name: {}", jobs.join(", "), "outjob.set_variant {\"job\": ..., \"output\": ..., \"variant\": ...}"));
        }
        Ok(r)
    });

cmd!(REMOVE, "project.variant.remove", "Remove Variant", "Remove variant `variant` (its name or index). When it was the active one the editors go back to the base design, with every part fitted.", edits: true,
    example: json!({"variant": "Lite"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { variant: Value }
        let a: A = params("project.variant.remove", v)?;
        let i = find(&s.project, &a.variant)?;
        let gone = s.project.variants.remove(i);
        Ok(json!({"removed": gone.name, "variants": s.project.variants.len()}))
    });

cmd!(FIT, "project.variant.fit", "Fit or Not Fit", "Mark parts `designators` (a list, or one as \"R5\") as fitted (`fitted: true`) or not fitted (`fitted: false`, DNP) in `variant`, which defaults to the active one. Not-fitted parts stay in the design but leave the BOM and pick and place of that variant; the editors cross them out while it is active. The variant keeps the part itself, so renaming or renumbering it changes nothing. A name that means different parts on the sheets and on a board that is behind is refused: run Update PCB, or pass {\"part\": \"<key>\"} from project.variant.list in place of the name.", edits: true,
    example: json!({"variant": "Lite", "designators": ["R1"], "fitted": false}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { variant: Option<Value>, designators: Whichs, fitted: bool }
        let a: A = params("project.variant.fit", v)?;
        let i = variant_or_active(&s.project, a.variant.as_ref())?;
        let ds = a.designators.list();
        if ds.is_empty() {
            return Err(Error::Refused("`designators` is empty: list the parts to change, such as [\"R1\", \"C3\"]".into()));
        }
        let index = Index::new(&channels::parts(&s.project));
        let parts = named(&s.project, &index, &ds, a.fitted)?;
        let var = &mut s.project.variants[i];
        for r in parts.iter().flat_map(|p| &p.refs) {
            set_fitted(var, &index, r, a.fitted);
        }
        Ok(json!({"variant": var.name, "not_fitted": index.view(&s.project, &s.project.variants[i], None).not_fitted}))
    });

cmd!(SET_FLAGS, "project.variant.set_flags", "Variant Part Flags", "Mark parts `designators` (a list, or one as \"R5\") in `variant`, which defaults to the active one: `in_bom: false` leaves them out of the bill of materials, `in_pos_files: false` leaves them out of the position files, and `on_board: false` marks them not on the board. True puts a part back. A part not in the BOM stays in the position files, and one not on the board stays in the BOM and positions, as KiCad has it. Parts left off with project.variant.fit are not fitted. The variant keeps the part itself, so renaming or renumbering it changes nothing.", edits: true,
    example: json!({"variant": "Lite", "designators": ["R6"], "in_bom": false, "in_pos_files": false, "on_board": true}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { variant: Option<Value>, designators: Whichs, in_bom: Option<bool>, in_pos_files: Option<bool>, on_board: Option<bool> }
        let a: A = params("project.variant.set_flags", v)?;
        if a.in_bom.is_none() && a.in_pos_files.is_none() && a.on_board.is_none() {
            return Err(Error::Refused("name a flag to set: in_bom, in_pos_files or on_board, true to include the part and false to leave it out".into()));
        }
        let i = variant_or_active(&s.project, a.variant.as_ref())?;
        let ds = a.designators.list();
        if ds.is_empty() {
            return Err(Error::Refused("`designators` is empty: list the parts to change, such as [\"R1\", \"C3\"]".into()));
        }
        let index = Index::new(&channels::parts(&s.project));
        let parts = named(&s.project, &index, &ds, true)?;
        let var = &mut s.project.variants[i];
        for r in parts.iter().flat_map(|p| &p.refs) {
            if let Some(in_bom) = a.in_bom {
                set_flag(var, &index, r, Flag::Bom, !in_bom);
            }
            if let Some(in_pos_files) = a.in_pos_files {
                set_flag(var, &index, r, Flag::Pos, !in_pos_files);
            }
            if let Some(on_board) = a.on_board {
                set_flag(var, &index, r, Flag::Board, !on_board);
            }
        }
        Ok(variant_json(&s.project, &s.project.variants[i]))
    });

cmd!(EXCLUDE, "project.variant.exclude", "Make Excluded From Variants", "Take parts `designators` (a list, or one as \"R5\") out of every variant: they are fitted, with their own parameters, in every build. Use it for parts every version needs, such as the connector or the regulator.", edits: true,
    example: json!({"designators": ["R1"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { designators: Whichs }
        let a: A = params("project.variant.exclude", v)?;
        let ds = a.designators.list();
        if ds.is_empty() {
            return Err(Error::Refused("`designators` is empty: list the parts every variant fits, such as [\"J1\", \"U1\"]".into()));
        }
        let index = Index::new(&channels::parts(&s.project));
        let parts = named(&s.project, &index, &ds, true)?;
        if s.project.variants.is_empty() {
            return Err(Error::Refused("the project has no variants, so every part is already fitted in every build (add one with project.variant.add)".into()));
        }
        let mut changed = vec![];
        for var in &mut s.project.variants {
            let before = var.clone();
            for r in parts.iter().flat_map(|p| &p.refs) {
                for list in [&mut var.not_fitted, &mut var.not_in_bom, &mut var.not_in_pos_files, &mut var.not_on_board] {
                    *list = std::mem::take(list).into_iter().flat_map(|e| without(&index, e, r)).collect();
                }
                var.overrides = std::mem::take(&mut var.overrides).into_iter().flat_map(|(e, q)| without(&index, e, r).into_iter().map(move |e| (e, q.clone()))).collect();
            }
            sort(var);
            if *var != before {
                changed.push(var.name.clone());
            }
        }
        Ok(json!({"designators": parts.iter().map(|p| p.name.clone()).collect::<Vec<_>>(), "changed": changed}))
    });

cmd!(SET_ACTIVE, "project.variant.set_active", "Active Variant", "Choose the variant the editors show and that the BOM and pick and place build when none is named: `variant` is its name or index, or null (or \"\") for the base design with every part fitted. It is saved with the project.", edits: true,
    example: json!({"variant": null}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] variant: Value }
        let a: A = params("project.variant.set_active", v)?;
        let i = match &a.variant {
            Value::Null => None,
            Value::String(t) if t.trim().is_empty() => None,
            x => Some(find(&s.project, x)?),
        };
        for (j, var) in s.project.variants.iter_mut().enumerate() {
            var.active = Some(j) == i;
        }
        Ok(json!({"active": i.map(|i| s.project.variants[i].name.clone())}))
    });

/// The variant `v` names, or the active one when it names none.
fn variant_or_active(p: &Project, v: Option<&Value>) -> Result<usize> {
    match v {
        Some(x) => find(p, x),
        None => p.variants.iter().position(|v| v.active).ok_or_else(|| Error::Refused("no variant is active: name one with `variant`, or choose one with project.variant.set_active".into())),
    }
}

/// Set (or with an empty value remove) one parameter override; a part with overrides is fitted.
/// Another alternate (a new LibReference) starts without what was said of the one before it.
fn set_override(var: &mut StoredVariant, index: &Index, r: &PartRef, name: &str, value: &str) {
    let alternate = name.eq_ignore_ascii_case("LibReference");
    let same = alternate && var.overrides.iter().any(|(e, q)| e == r && q.name.eq_ignore_ascii_case(name) && q.value == value);
    var.overrides = std::mem::take(&mut var.overrides).into_iter().flat_map(|(e, q)| {
        let about = q.name.eq_ignore_ascii_case(name) || alternate && of_alternate(&q.name) && !(same && e == *r);
        let left = if about { without(index, e, r) } else { vec![e] };
        left.into_iter().map(move |e| (e, q.clone()))
    }).collect();
    if !value.is_empty() {
        var.overrides.push((r.clone(), Param { name: name.to_string(), value: value.to_string() }));
        set_fitted(var, index, r, true);
    }
    sort(var);
}

/// Write each alternate part's present status (`Verified`) into its variant. One that is not in
/// the library is left as it is, and one with no status is unverified.
pub(super) fn refresh_trust(s: &mut Session) {
    let mut set = vec![];
    {
        let d = channels::parts(&s.project);
        let index = Index::new(&d);
        for (i, v) in s.project.variants.iter().enumerate() {
            for (r, q) in v.overrides.iter().filter(|(_, q)| q.name.eq_ignore_ascii_case("LibReference")) {
                let PartRef::Part { part, .. } = r else { continue };
                let name = index.parts().find(|(_, k)| index.about(part, k)).map(|(d, _)| d);
                let c = name.and_then(|n| d.project.sch_components().map(|(_, c)| c).find(|c| c.designator == n));
                let (Some(c), Some(alt)) = (c, s.library.get(&q.value)) else { continue };
                let label = super::choosefp::alternate_trust(s, c, alt).label();
                if !v.overrides.iter().any(|(x, q)| x == r && q.name.eq_ignore_ascii_case("Verified") && q.value == label) {
                    set.push((i, r.clone(), label));
                }
            }
        }
    }
    for (i, r, label) in set {
        // Not a change to the part, so one that is not fitted stays so.
        let var = &mut s.project.variants[i];
        var.overrides.retain(|(x, q)| !(*x == r && q.name.eq_ignore_ascii_case("Verified")));
        var.overrides.push((r, Param { name: "Verified".into(), value: label.to_string() }));
        sort(var);
    }
}

cmd!(SET_PARAM, "project.variant.set_param", "Variant Parameter", "Give part `designator` a different parameter value in `variant` (default the active one), as Variant Management does: `name` such as Comment, Value or MPN, and `value`. An empty `value` removes the override, so the part's own value comes back (for a part with an alternate, an order field such as MPN or LCSC and the Description are empty instead, and the Value is the alternate's Comment or library reference: the part's own are not the alternate's). The part is fitted in that variant; the BOM of the variant shows the new value, and a Comment changed without a Value is shown as the value (`=Name` follows that parameter).", edits: true,
    example: json!({"variant": "Lite", "designator": "R1", "name": "Value", "value": "4k7"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { variant: Option<Value>, designator: Which, name: String, #[serde(default)] value: String }
        let a: A = params("project.variant.set_param", v)?;
        let i = variant_or_active(&s.project, a.variant.as_ref())?;
        let name = a.name.trim();
        if name.is_empty() || name.eq_ignore_ascii_case("designator") {
            return Err(Error::Refused("`name` is the parameter to change, such as Comment, Value or MPN (a variant cannot change a designator)".into()));
        }
        let index = Index::new(&channels::parts(&s.project));
        let part = named(&s.project, &index, std::slice::from_ref(&a.designator), a.value.trim().is_empty())?.remove(0);
        let var = &mut s.project.variants[i];
        for r in &part.refs {
            set_override(var, &index, r, name, a.value.trim());
        }
        Ok(variant_json(&s.project, &s.project.variants[i]))
    });

cmd!(ALTERNATE, "project.variant.alternate", "Alternate Part", "Fit library part `part` in place of `designator` in `variant` (default the active one): the variant's BOM takes that part's library reference, value (its library reference when it has none), description, order fields (MPN, Manufacturer, LCSC, Supplier and their part numbers) and Verified status, which is `no` when it was checked with another footprint than the board has. A description or order field the alternate lacks is empty in the variant, never the original's, and `warning` says when there is no number to order by, or when the part's own DNP parameter keeps it out of the BOM all the same. The board keeps its footprint, so pick a part with the same one (a different value, tolerance or maker). One with another footprint is an error in the BOM and stops its export until you check that it fits and give `confirm_footprint: true`. `part: \"\"` goes back to the part itself, with all its own fields.", edits: true,
    example: json!({"variant": "Lite", "designator": "R1", "part": "RES-0603"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { variant: Option<Value>, designator: Which, part: String, #[serde(default)] confirm_footprint: bool }
        let a: A = params("project.variant.alternate", v)?;
        let i = variant_or_active(&s.project, a.variant.as_ref())?;
        const NAMES: [&str; 5] = ["LibReference", "Value", "Comment", "Description", "Verified"];
        let index = Index::new(&channels::parts(&s.project));
        let part = a.part.trim();
        let Named { name: designator, refs, .. } = named(&s.project, &index, std::slice::from_ref(&a.designator), part.is_empty())?.remove(0);
        if part.is_empty() {
            let var = &mut s.project.variants[i];
            for r in &refs {
                for n in NAMES.into_iter().chain(ORDER_FIELDS).chain([super::bom_checks::CONFIRMED]) {
                    set_override(var, &index, r, n, "");
                }
            }
            return Ok(variant_json(&s.project, &s.project.variants[i]));
        }
        let lib = s.library.get(part).cloned().ok_or_else(|| Error::Refused(format!("no part `{part}` in the library (try library.search)")))?;
        let own = channels::parts(&s.project).project.sch_components().map(|(_, c)| c).find(|c| c.designator == designator).cloned();
        // A part only on the board has no library part to compare footprints with.
        let trust = own.as_ref().map_or(coppercraft_parts::Trust::Unverified, |c| super::choosefp::alternate_trust(s, c, &lib));
        let mut warnings = vec![];
        if let Some(fp) = own.as_ref().and_then(|c| super::choosefp::another_land(s, c, &lib)).filter(|_| !a.confirm_footprint) {
            warnings.push(format!("{part} has footprint {} but {designator} has {fp}: the board keeps {designator}'s, so check the alternate fits, then run this again with `confirm_footprint: true`", lib.footprint.name));
        }
        // With no value the BOM shows a Comment typed for it, or its library reference.
        let value = lib.param("Value").unwrap_or_default().trim().to_string();
        let var = &mut s.project.variants[i];
        for r in &refs {
            for (n, val) in NAMES.iter().zip([lib.id.clone(), value.clone(), String::new(), lib.description.clone(), trust.label().to_string()]) {
                set_override(var, &index, r, n, &val);
            }
            for n in ORDER_FIELDS {
                set_override(var, &index, r, n, order_value(&lib, n));
            }
            // It is this alternate that was checked, not the next one.
            set_override(var, &index, r, super::bom_checks::CONFIRMED, if a.confirm_footprint { &lib.id } else { "" });
        }
        let var = &s.project.variants[i];
        let view = index.view(&s.project, var, None);
        if view.unorderable(&designator).is_some() {
            warnings.push(format!("{part} has no order number, so {designator} has none in variant {}'s BOM: give it one with project.variant.set_param {{\"variant\": \"{}\", \"designator\": \"{designator}\", \"name\": \"MPN\", \"value\": ...}}", var.name, var.name));
        }
        // Fitting an alternate does not fit a part that says itself it is not to be.
        let on_board = || s.project.boards.iter().flat_map(|b| &b.components).find(|c| c.designator == designator).map(|c| c.params.clone());
        let mut params = own.map(|c| c.params).or_else(on_board).unwrap_or_default();
        view.apply(&designator, &mut params);
        if coppercraft_outjob::is_dnp(&params) {
            warnings.push(format!("{designator} is marked DNP, so it stays out of variant {}'s BOM: to fit it there, use project.variant.set_param {{\"variant\": \"{}\", \"designator\": \"{designator}\", \"name\": \"DNP\", \"value\": \"no\"}}", var.name, var.name));
        }
        let mut r = variant_json(&s.project, var);
        if !warnings.is_empty() {
            r["warning"] = json!(warnings.join("; "));
        }
        Ok(r)
    });

cmd!(CROSS_REFERENCE, "reports.component_cross_reference", "Component Cross Reference", "A table of every component in the schematic: designator, value, footprint, the sheet it is on, its library part, whether it is on a board yet and whether the active variant fits it, as `columns` and `rows` sorted by sheet then designator.", edits: false, effect: Reads,
    example: json!({}),
    run: |s, v| {
        no_params("reports.component_cross_reference", v)?;
        let p = &s.project;
        let on_board = |d: &str| p.boards.iter().any(|b| b.components.iter().any(|c| c.designator == d));
        // One row per designator: a multi-part component lists every sheet its parts are on.
        type Key = (usize, (String, u64, String));
        let mut rows: BTreeMap<Key, Vec<String>> = BTreeMap::new();
        let mut seen: BTreeMap<String, (usize, (String, u64, String))> = BTreeMap::new();
        let design = coppercraft_connect::channels::parts(p);
        let off = coppercraft_connect::variants::view(p, None, None).map(|v| v.not_fitted).unwrap_or_default();
        for (si, sheet) in design.instances.iter().map(|i| i.sheet).zip(&design.project.sheets) {
            for item in &sheet.items {
                let sch::Kind::Component(c) = &item.kind else { continue };
                if let Some(key) = seen.get(&c.designator) {
                    let row = rows.get_mut(key).expect("seen rows exist");
                    if !row[3].split(", ").any(|n| n == sheet.name) {
                        row[3] = format!("{}, {}", row[3], sheet.name);
                    }
                    continue;
                }
                let value = coppercraft_model::param(&c.params, "Value").or_else(|| coppercraft_model::param(&c.params, "Comment")).unwrap_or_default().to_string();
                let key = (si, designator_key(&c.designator));
                seen.insert(c.designator.clone(), key.clone());
                let yes = |b: bool| if b { "yes" } else { "no" }.to_string();
                rows.insert(key, vec![c.designator.clone(), value, c.footprints.first().cloned().unwrap_or_default(), sheet.name.clone(), c.lib_ref.clone(), yes(on_board(&c.designator)), yes(!off.contains(&c.designator))]);
            }
        }
        let rows: Vec<Vec<String>> = rows.into_values().collect();
        Ok(json!({"columns": ["Designator", "Value", "Footprint", "Sheet", "Library Part", "On Board", "Fitted"], "rows": rows, "variant": p.active_variant().map(|v| v.name.clone())}))
    });

cmd!(HIERARCHY, "reports.report_project_hierarchy", "Report Project Hierarchy", "The sheet tree: top sheets (no sheet symbol stands for them) with the sheets their sheet symbols stand for under them, as `tree` (each node has `sheet`, `name`, `symbol` and `children`) and as indented `text`. A sheet nothing reaches is listed at the top level.", edits: false, effect: Reads,
    example: json!({}),
    run: |s, v| {
        no_params("reports.report_project_hierarchy", v)?;
        let p = &s.project;
        // Children of each sheet, through its sheet symbols, in drawing order.
        let kids: Vec<Vec<(usize, String)>> = p.sheets.iter().map(|sh| sh.items.iter().filter_map(|i| match &i.kind {
            sch::Kind::SheetSymbol(ss) => coppercraft_connect::child_sheet(p, ss).map(|c| (c, ss.name.clone())),
            _ => None,
        }).collect()).collect();
        let is_child: Vec<bool> = (0..p.sheets.len()).map(|i| kids.iter().enumerate().any(|(j, k)| j != i && k.iter().any(|c| c.0 == i))).collect();
        fn node(p: &Project, kids: &[Vec<(usize, String)>], i: usize, symbol: &str, path: &mut Vec<usize>, text: &mut String) -> Value {
            let name = &p.sheets[i].name;
            text.push_str(&format!("{}{}{}\n", "  ".repeat(path.len()), name, if symbol.is_empty() || symbol == name { String::new() } else { format!(" (sheet symbol {symbol})") }));
            if path.contains(&i) {
                return json!({"sheet": i, "name": name, "symbol": symbol, "children": [], "loop": true});
            }
            path.push(i);
            let children: Vec<Value> = kids[i].iter().map(|(c, sym)| node(p, kids, *c, sym, path, text)).collect();
            path.pop();
            json!({"sheet": i, "name": name, "symbol": symbol, "children": children})
        }
        let mut text = String::new();
        let tree: Vec<Value> = (0..p.sheets.len()).filter(|i| !is_child[*i]).map(|i| node(p, &kids, i, "", &mut vec![], &mut text)).collect();
        Ok(json!({"tree": tree, "text": text, "sheets": p.sheets.len()}))
    });

cmd!(MEASURE, "reports.measure_distance", "Measure Distance", "The distance from point `a` to point `b` (on a board or a sheet): straight line, X and Y, each in mm and mil. It changes nothing.", edits: false, effect: Reads,
    example: json!({"a": [0, 0], "b": ["3mm", "4mm"]}),
    run: |_s, v| {
        #[derive(Deserialize)]
        struct A { a: P, b: P }
        let a: A = params("reports.measure_distance", v)?;
        let (a, b) = (a.a.pt(), a.b.pt());
        let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
        let d = dx.hypot(dy);
        let mm = |n: f64| (n / 1e3).round() / 1e3;
        let mil = |n: f64| (n / 25.4).round() / 1e3;
        Ok(json!({"distance_mm": mm(d), "dx_mm": mm(dx), "dy_mm": mm(dy), "distance_mil": mil(d), "dx_mil": mil(dx), "dy_mil": mil(dy), "distance": d.round() as i64}))
    });


cmd!(EXPORT_CSV, "reports.export_csv", "Export Report to CSV", "Write a report table to a CSV file that a spreadsheet opens: `report` is \"bill_of_materials\" (the default), \"pick_place\" or \"component_cross_reference\". The other params go to that report, so the BOM follows the active variant unless `variant` names another (\"\" for the base design). A relative `path` is taken from the project's folder (or the working folder when unsaved). Returns the path, the row count and the report's `warnings` and `problems`. A BOM or pick and place with errors in `problems` is refused; `export_anyway: true` writes it as it is.", edits: false, effect: Files,
    example: json!({"report": "bill_of_materials", "path": "bom.csv", "board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] report: Option<String>, path: std::path::PathBuf }
        let a: A = params_part("reports.export_csv", &v)?;
        let id = match a.report.as_deref().unwrap_or("bill_of_materials") {
            "bill_of_materials" | "bom" => "reports.bill_of_materials",
            "pick_place" | "pnp" => {
                super::needs::ready(s)?;
                "reports.pick_place"
            }
            "component_cross_reference" | "cross_reference" => "reports.component_cross_reference",
            r => return Err(Error::Refused(format!("there is no report `{r}`; use bill_of_materials, pick_place or component_cross_reference"))),
        };
        let mut sub = v;
        if let Some(o) = sub.as_object_mut() {
            o.remove("report");
            o.remove("path");
            if id != "reports.component_cross_reference" {
                o.entry("export_anyway").or_insert(json!(false));
            }
        }
        let t = s.run(id, sub)?;
        let field = |x: &Value| {
            let s = x.as_str().map(str::to_string).unwrap_or_else(|| if x.is_null() { String::new() } else { x.to_string() });
            if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s }
        };
        let line = |r: &Value| r.as_array().map(|r| r.iter().map(field).collect::<Vec<_>>().join(",")).unwrap_or_default() + "\n";
        let rows = t["rows"].as_array().cloned().unwrap_or_default();
        let csv: String = std::iter::once(&t["columns"]).chain(rows.iter()).map(line).collect();
        let path = match (&s.path, a.path.is_relative()) {
            (Some(p), true) => (if p.is_dir() { p.clone() } else { p.parent().map(|d| d.to_path_buf()).unwrap_or_default() }).join(&a.path),
            _ => a.path.clone(),
        };
        path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, csv)).map_err(|e| Error::Refused(format!("could not write {}: {e} (pick a folder you can write to)", path.display())))?;
        let list = |n: &str| if t[n].is_null() { json!([]) } else { t[n].clone() };
        Ok(json!({"path": path, "rows": rows.len(), "variant": t["variant"], "warnings": list("warnings"), "problems": list("problems")}))
    });

cmd!(OUTJOB_VARIANT, "outjob.set_variant", "Output Variant", "Choose the variant an Export Set builds, as the Variant choice in the Export Set editor. With `output` (\"Container/Output\" or a unique output name) only that output builds it, for example a BOM per variant; without, the whole job does. `variant` \"[No Variations]\" is the base design with every part, whichever variant is active. \"[Current Variant]\" (or empty, for the job) follows the project's active variant, and \"[Job Variant]\" (or empty, for an output) the job's. `builds` says what it builds now. Every output that is not the same in all variants follows it: BOM, pick and place, schematic and assembly PDF, IPC-2581, STEP and the design check.", edits: false, effect: Files,
    example: json!({"job": "JLCPCB.ccoutjob", "output": "Assembly/BOM", "variant": "Lite"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { job: std::path::PathBuf, #[serde(default)] output: Option<String>, variant: String }
        let a: A = params("outjob.set_variant", v)?;
        let said = a.variant.trim();
        let is = |label: &str| said.eq_ignore_ascii_case(label);
        let variant = match said {
            "" => None,
            _ if is("[Current Variant]") || is("[Job Variant]") => None,
            _ if is("[No Variations]") => Some(String::new()),
            n => Some(s.project.variants[find(&s.project, &json!(n))?].name.clone()),
        };
        let path = match s.path.as_deref() { Some(p) if a.job.is_relative() => super::design::project_dir(p).join(&a.job), _ => a.job.clone() };
        let text = std::fs::read_to_string(&path).map_err(|e| Error::Refused(format!("could not read {}: {e} (add one with project.add_template)", path.display())))?;
        let mut job = coppercraft_outjob::OutJob::parse(&text).map_err(|e| Error::Refused(format!("{}: {e}", path.display())))?;
        let set = match a.output.as_deref().map(str::trim).filter(|o| !o.is_empty()) {
            None => {
                job.variant = variant.clone();
                "the whole job".to_string()
            }
            Some(want) => {
                let (cw, ow) = want.split_once('/').map_or((None, want), |(c, o)| (Some(c.trim()), o.trim()));
                let names = job.containers.iter().flat_map(|c| c.outputs.iter().map(move |o| format!("{}/{}", c.name, o.name))).collect::<Vec<_>>().join(", ");
                let mut hits = job.containers.iter_mut().filter(|c| cw.is_none_or(|w| c.name.eq_ignore_ascii_case(w)))
                    .flat_map(|c| { let cn = c.name.clone(); c.outputs.iter_mut().map(move |o| (cn.clone(), o)) })
                    .filter(|(_, o)| o.name.eq_ignore_ascii_case(ow)).collect::<Vec<_>>();
                match hits.len() {
                    1 => {
                        let (c, o) = hits.remove(0);
                        if !o.kind.follows_variant() && variant.is_some() {
                            return Err(Error::Refused(format!("{c}/{} is the same in every variant, so it has none to choose: the outputs that follow one are BOM, pick and place, schematic and assembly PDF, IPC-2581, STEP and the design check", o.name)));
                        }
                        if let Some(whole) = job.variant.as_deref().filter(|_| is("[Current Variant]")) {
                            return Err(Error::Refused(format!("the job builds {}, and an output that names no variant follows the job: set the job to [Current Variant] first (outjob.set_variant without `output`), or name a variant here", if whole.is_empty() { "[No Variations]" } else { whole })));
                        }
                        o.variant = variant.clone();
                        format!("{c}/{}", o.name)
                    }
                    0 => return Err(Error::Refused(format!("{} has no output {want}: use one of {names}", path.display()))),
                    _ => return Err(Error::Refused(format!("more than one container has {want}: name it as Container/Output, one of {names}"))),
                }
            }
        };
        std::fs::write(&path, job.to_text()).map_err(|e| Error::Refused(format!("could not write {}: {e}", path.display())))?;
        let builds = match (&variant, set.as_str(), &job.variant) {
            (Some(v), ..) | (None, _, Some(v)) => if v.is_empty() { "[No Variations]" } else { v },
            _ => "[Current Variant]",
        };
        Ok(json!({"job": path, "output": set, "variant": variant, "builds": builds}))
    });

/// Whether the sheets draw the same parts, units and channels in both.
fn same_parts(a: &Project, b: &Project) -> bool {
    fn drawn(s: &sch::Sheet) -> impl Iterator<Item = (coppercraft_model::Id, Option<(&str, u32)>, Option<&sch::SheetSymbol>)> {
        s.items.iter().filter_map(|i| match &i.kind {
            sch::Kind::Component(c) => Some((i.id, Some((c.designator.as_str(), c.part)), None)),
            sch::Kind::SheetSymbol(x) => Some((i.id, None, Some(x))),
            _ => None,
        })
    }
    a.sheets.len() == b.sheets.len()
        && a.sheets.iter().zip(&b.sheets).all(|(x, y)| coppercraft_model::Shared::same(x, y) || (x.id == y.id && x.name == y.name && x.file == y.file && drawn(x).eq(drawn(y))))
}

/// After an edit: move entries and board keys off a deleted unit of a part onto one that is
/// left, and say which entries the edit left without a part.
pub(crate) fn after_edit(before: &Project, after: &mut Project, result: &mut Value) {
    let empty = |p: &Project| p.variants.iter().all(|v| v.not_fitted.is_empty() && v.not_in_bom.is_empty() && v.not_in_pos_files.is_empty() && v.not_on_board.is_empty() && v.overrides.is_empty());
    let keyed = |p: &Project| p.boards.iter().any(|b| b.components.iter().any(|c| !c.part.is_empty()));
    if (before.sheets == after.sheets && before.boards == after.boards) || (empty(after) && !keyed(after)) {
        return;
    }
    // Entries and keys name drawn parts by their ids and sheet symbols: moving a part changes none.
    let boards_only = |p: &Project| p.variants.iter().flat_map(|v| v.not_fitted.iter().chain(&v.not_in_bom).chain(&v.not_in_pos_files).chain(&v.not_on_board).chain(v.overrides.iter().map(|(r, _)| r))).any(|r| matches!(r, PartRef::BoardPart { .. }));
    if same_parts(before, after) && (before.boards == after.boards || !boards_only(after)) {
        return;
    }
    let was = Index::new(&channels::parts(before));
    let mut now = Index::new(&channels::parts(after));
    if before.sheets != after.sheets {
        // Old key to the key of the same part now.
        let mut moved: BTreeMap<String, String> = BTreeMap::new();
        for (_, units) in was.units() {
            let left = units.iter().find_map(|k| now.name_of(k)).and_then(|d| now.key(d));
            if let Some(left) = left {
                moved.extend(units.iter().filter(|k| now.name_of(k).is_none()).map(|k| (k.clone(), left.to_string())));
            }
        }
        if !moved.is_empty() {
            let item = |k: &str| k.rsplit('/').next().unwrap_or(k).to_string();
            let bare: BTreeMap<String, String> = moved.iter().map(|(a, b)| (item(a), item(b))).collect();
            let change = |r: &mut PartRef| {
                if let PartRef::Part { part, .. } = r
                    && let Some(k) = moved.get(part).or_else(|| bare.get(part))
                {
                    *part = k.clone();
                }
            };
            for v in &mut after.variants {
                v.not_fitted.iter_mut().for_each(&change);
                v.not_in_bom.iter_mut().for_each(&change);
                v.not_in_pos_files.iter_mut().for_each(&change);
                v.not_on_board.iter_mut().for_each(&change);
                v.overrides.iter_mut().for_each(|(r, _)| change(r));
            }
            for b in &mut after.boards {
                if b.components.iter().any(|c| moved.contains_key(&c.part)) {
                    for c in &mut b.components {
                        if let Some(k) = moved.get(&c.part) {
                            c.part = k.clone();
                        }
                    }
                }
            }
            now = Index::new(&channels::parts(after));
        }
    }
    let mut said = vec![];
    for v in &after.variants {
        let already: Vec<&PartRef> = before.variants.iter().find(|b| b.name == v.name).map(|b| was.dormant(before, b)).unwrap_or_default();
        for r in now.dormant(after, v).into_iter().filter(|r| !already.contains(r)) {
            // An entry this same command wrote is not one it took a part from.
            if !before.variants.iter().any(|b| b.not_fitted.contains(r) || b.not_in_bom.contains(r) || b.not_in_pos_files.contains(r) || b.not_on_board.contains(r) || b.overrides.iter().any(|(x, _)| x == r)) {
                continue;
            }
            let key = serde_json::to_string(r).unwrap_or_default();
            let still: Vec<String> = now.on_boards(after, r).into_iter().map(|(b, d)| format!("{d} on board {b}")).collect();
            let still = if still.is_empty() { String::new() } else { format!(" It still applies to {} until the PCB is updated.", still.join(", ")) };
            said.push(format!("variant {} has an entry for {}, which this removed: it now applies to no part of the schematic, so another part called {} is fitted.{still} Undo, or drop the entry with project.variant.exclude {{\"designators\": [{key}]}}", v.name, r.was(), r.was()));
        }
    }
    if !said.is_empty()
        && let Value::Object(o) = result
    {
        match o.entry("warnings").or_insert_with(|| json!([])) {
            Value::Array(a) => a.extend(said.into_iter().map(Value::String)),
            other => *other = json!(said),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn one_output_of_a_job_builds_its_own_variant() {
        let dir = std::env::temp_dir().join(format!("coppercraft-outjob-variant-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "b"})).unwrap();
        s.run("project.variant.add", json!({"name": "Lite"})).unwrap();
        s.run("project.save", json!({"path": dir.join("t.ccprj")})).unwrap();
        s.run("project.add_template", json!({"kind": "outjob", "name": "JLCPCB"})).unwrap();
        let r = s.run("outjob.set_variant", json!({"job": "JLCPCB.ccoutjob", "output": "Assembly/BOM", "variant": "lite"})).unwrap();
        assert_eq!((r["output"].as_str(), r["variant"].as_str()), (Some("Assembly/BOM"), Some("Lite")));
        let job = coppercraft_outjob::OutJob::parse(&std::fs::read_to_string(dir.join("JLCPCB.ccoutjob")).unwrap()).unwrap();
        let set: Vec<_> = job.containers.iter().flat_map(|c| &c.outputs).filter(|o| o.variant.is_some()).map(|o| o.name.as_str()).collect();
        assert_eq!((set, job.variant.as_deref()), (vec!["BOM"], None));
        s.run("outjob.set_variant", json!({"job": "JLCPCB.ccoutjob", "variant": "Lite"})).unwrap();
        s.run("outjob.set_variant", json!({"job": "JLCPCB.ccoutjob", "output": "BOM", "variant": ""})).unwrap();
        let job = coppercraft_outjob::OutJob::parse(&std::fs::read_to_string(dir.join("JLCPCB.ccoutjob")).unwrap()).unwrap();
        assert!(job.variant.as_deref() == Some("Lite") && job.containers.iter().flat_map(|c| &c.outputs).all(|o| o.variant.is_none()));
        let err = s.run("outjob.set_variant", json!({"job": "JLCPCB.ccoutjob", "variant": "Full"})).unwrap_err().to_string();
        assert!(err.contains("Lite"), "{err}");
        let err = s.run("outjob.set_variant", json!({"job": "JLCPCB.ccoutjob", "output": "Nope", "variant": "Lite"})).unwrap_err().to_string();
        assert!(err.contains("Assembly/BOM"), "{err}");
        // The names the editor shows are choices too: the base design is not the current variant.
        let mut set = |output: serde_json::Value, variant: &str| s.run("outjob.set_variant", json!({"job": "JLCPCB.ccoutjob", "output": output, "variant": variant}));
        let read = || coppercraft_outjob::OutJob::parse(&std::fs::read_to_string(dir.join("JLCPCB.ccoutjob")).unwrap()).unwrap();
        let bom = || read().containers.into_iter().flat_map(|c| c.outputs).find(|o| o.name == "BOM").unwrap().variant;
        set(json!("BOM"), "[No Variations]").unwrap();
        assert_eq!(bom().as_deref(), Some(""));
        let err = set(json!("BOM"), "[Current Variant]").unwrap_err().to_string();
        assert!(err.contains("Lite") && err.contains("without `output`"), "the job names another: {err}");
        set(json!("BOM"), "[Job Variant]").unwrap();
        assert_eq!(bom(), None);
        assert_eq!(set(json!(null), "[No Variations]").unwrap()["builds"], json!("[No Variations]"));
        assert_eq!(read().variant.as_deref(), Some(""));
        set(json!(null), "[Current Variant]").unwrap();
        assert_eq!(read().variant, None);
        assert_eq!(set(json!("BOM"), "[Current Variant]").unwrap()["builds"], json!("[Current Variant]"));
        let err = set(json!("Gerber"), "Lite").unwrap_err().to_string();
        assert!(err.contains("same in every variant"), "{err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn variant_parameters_and_alternates_reach_the_bom_values() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1", "value": "10k"})).unwrap();
        s.run("project.variant.add", json!({"name": "Lite", "active": true})).unwrap();
        s.run("project.variant.fit", json!({"designators": "R1", "fitted": false})).unwrap();
        let r = s.run("project.variant.set_param", json!({"designator": "R1", "name": "Value", "value": "4k7"})).unwrap();
        assert_eq!(r["overrides"][0]["value"], "4k7", "{r}");
        assert_eq!(r["not_fitted"].as_array().map(Vec::len), Some(0), "an override fits the part");
        s.run("project.variant.set_param", json!({"designator": "R1", "name": "Value", "value": ""})).unwrap();
        assert!(s.project.variants[0].overrides.is_empty(), "an empty value removes the override");
        let r = s.run("project.variant.alternate", json!({"designator": "R1", "part": "RES-0603"})).unwrap();
        assert!(r["overrides"].as_array().is_some_and(|o| o.iter().any(|x| x["name"] == "LibReference" && x["value"] == "RES-0603")), "{r}");
        s.run("project.variant.alternate", json!({"designator": "R1", "part": ""})).unwrap();
        assert!(s.project.variants[0].overrides.is_empty());
        let e = s.run("project.variant.set_param", json!({"designator": "R9", "name": "Value", "value": "1"})).unwrap_err().to_string();
        assert!(e.contains("no component R9"), "{e}");
        let e = s.run("project.variant.alternate", json!({"designator": "R1", "part": "NOPE"})).unwrap_err().to_string();
        assert!(e.contains("library.search"), "{e}");
    }

    #[test]
    fn designators_sort_by_number() {
        let mut d = vec!["R10", "C1", "R9", "R1A"];
        d.sort_by_key(|d| super::designator_key(d));
        assert_eq!(d, ["C1", "R1A", "R9", "R10"]);
    }

    #[test]
    fn measure_gives_mm_and_mil() {
        let mut s = crate::session();
        let r = s.run("reports.measure_distance", json!({"a": [0, 0], "b": ["3mm", "4mm"]})).unwrap();
        assert_eq!((r["distance_mm"].as_f64(), r["dx_mil"].as_f64()), (Some(5.0), Some(118.11)));
    }
}
