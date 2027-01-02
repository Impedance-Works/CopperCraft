//! Tools > Update Footprint From Library, Update From PCB Libraries, and Re-Annotate: bring
//! board parts back in line with the library, and renumber designators by position.

use super::Len;
use super::footprint::Named;
use crate::{Command, Error, Result, Sel, Session, params};
use coppercraft_model::{pcb, sch};
use coppercraft_parts::Part;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub fn all() -> Vec<&'static Command> {
    vec![&UPDATE_FOOTPRINT, &UPDATE_ALL, &UPDATE_PREVIEW, &UPDATE_PLACED, &REANNOTATE]
}

#[derive(Deserialize)]
struct A {
    #[serde(default)]
    board: usize,
}

fn board(s: &Session, i: usize) -> Result<&pcb::Board> {
    s.project.boards.get(i).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {i} (the project has {})", s.project.boards.len())))
}

/// The sheet component behind each board designator.
pub(super) fn sheet_parts(s: &Session) -> HashMap<String, sch::Component> {
    let design = coppercraft_connect::channels::expand(&s.project);
    super::channels::wanted(&design).into_iter().map(|w| (w.part.designator.clone(), w.part)).collect()
}

/// Why there is no telling which library footprint a board part has.
pub(super) enum Unsure {
    /// It was chosen from this part, which is in no library.
    Gone(String),
    /// Footprints with different pads have its name: a part for each.
    Several(Vec<String>),
    /// It came from Altium, and this built-in part's footprint only has its name.
    SameName(String),
}

impl Unsure {
    /// The entry in `missing`, and the warning.
    fn report(&self, designator: &str, footprint: &str) -> (Value, Value) {
        match self {
            Unsure::Gone(id) => (json!({"designator": designator, "footprint": footprint, "chosen_part": id}), chosen_gone(designator, id)),
            Unsure::Several(ids) => (json!({"designator": designator, "footprint": footprint, "parts": ids}),
                json!(format!("{designator} does not say which part its footprint {footprint} came from, and footprints with different pads have that name ({}), so it is left as it is: give it one with pcb.tools.update_footprint_from_library {{\"designators\": [\"{designator}\"], \"part\": ...}}", super::footprint::few(ids)))),
            Unsure::SameName(id) => (json!({"designator": designator, "footprint": footprint, "same_name": id}),
                json!(format!("{designator} came from Altium with its footprint {footprint}, and the built-in one of that name may have other pads, so it is left as it is: to give it the built-in one, use pcb.tools.update_footprint_from_library {{\"designators\": [\"{designator}\"], \"part\": \"{id}\"}}"))),
        }
    }
}

/// The library part a board part's footprint `name` is reloaded from: the one it was chosen from,
/// else the component's own, else any with a footprint of that name. `Err` is a chosen part that
/// is in no library, or several footprints of that name: each could have other pads.
pub(super) fn source<'a>(s: &'a Session, sheet: Option<&sch::Component>, name: &str) -> std::result::Result<Option<&'a Part>, Unsure> {
    if let Some(c) = sheet {
        // A board not yet updated to the sheet's choice still holds another footprint.
        if let Some(id) = super::choosefp::chosen_id(c)
            && let Some(f) = c.footprints.first()
            && (f.eq_ignore_ascii_case(name) || s.footprint_source(id).is_some_and(|p| p.has_footprint(name) && p.has_footprint(f)))
        {
            return s.footprint_source(id).filter(|p| !p.symbol_only()).map(Some).ok_or_else(|| Unsure::Gone(id.to_string()));
        }
        if let Some(own) = s.library.get(&c.lib_ref).filter(|p| p.has_footprint(name)) {
            return Ok(Some(own));
        }
    }
    let imported = s.came_from_altium() || s.came_from_kicad();
    if imported {
        let key = name.to_lowercase();
        let named = super::footprint::by_name(s, |n| n == key).remove(&key).unwrap_or_default();
        let (_, found) = super::needs::for_import(s, &named);
        if let (1, Some(p)) = (super::footprint::by_pads(&found).len(), found.last()) { return Ok(Some(p)) }
    }
    match super::footprint::named(s, name) {
        Named::None => Ok(None),
        Named::One(p) if imported && super::needs::built_in(p) => Err(Unsure::SameName(p.id.clone())),
        Named::One(p) => Ok(Some(p)),
        Named::Several(ids) => Err(Unsure::Several(ids)),
    }
}

/// The id of the library part to open for a board part's footprint: as `source`, but refused when
/// only the footprint's name is known and several parts use it, as each can have its own pads.
pub fn part_to_edit(s: &Session, board_i: usize, designator: &str) -> Result<String> {
    let c = board(s, board_i)?.components.iter().find(|c| c.designator == designator).ok_or_else(|| Error::Refused(format!("no component {designator} on the board")))?;
    let name = &c.footprint.name;
    let sheet = sheet_parts(s);
    let sheet = sheet.get(designator);
    let imported = || Error::Refused(format!("{designator}'s footprint {name} is in no library part (it came from an import); make a part for it with File > New > Library > PCB Library"));
    let part = match source(s, sheet, name) {
        Ok(p) => p,
        Err(Unsure::SameName(_)) => return Err(imported()),
        Err(Unsure::Several(_)) => None,
        Err(Unsure::Gone(id)) => return Err(Error::Refused(format!("{designator}'s footprint was chosen from part {id}, which is in no library: add that part to the project library, or choose another footprint in Tools > Footprint Manager"))),
    };
    if let (Some(c), Some(p)) = (sheet, part)
        && named(c, p)
    {
        return Ok(p.id.clone());
    }
    let mut same: Vec<&str> = vec![];
    for p in s.library.parts.iter().filter(|p| p.footprint.name.eq_ignore_ascii_case(name)) {
        if !same.iter().any(|id| id.eq_ignore_ascii_case(&p.id)) {
            same.push(&p.id);
        }
    }
    match same[..] {
        [] => return Err(imported()),
        [one] => return Ok(one.to_string()),
        _ => {}
    }
    let more = if same.len() > 8 { format!(" and {} more", same.len() - 8) } else { String::new() };
    Err(Error::Refused(format!("{designator} does not say which part its footprint {name} came from, and {} parts use that name: {}{more}. Open the right one from the Components panel", same.len(), same[..same.len().min(8)].join(", "))))
}

/// Is `p` the part the sheet names for this component: the one its footprint was chosen from, or its own?
fn named(c: &sch::Component, p: &Part) -> bool {
    [super::choosefp::chosen_id(c), Some(&c.lib_ref)].into_iter().flatten().any(|id| id.eq_ignore_ascii_case(&p.id) || coppercraft_parts::renamed(id) == Some(p.id.as_str()))
}

/// The schematic components placed from library part `id`: their designators, sorted.
pub fn placed_symbols(s: &Session, id: &str) -> Vec<String> {
    let mut v: Vec<String> = s.project.sch_components().filter(|(_, c)| s.library.refers_to(&c.lib_ref, id) || super::choosefp::chosen_id(c).is_some_and(|f| s.library.refers_to(f, id))).map(|(_, c)| c.designator.clone()).collect();
    v.sort();
    v.dedup();
    v
}

/// The components with the footprint `name` by the id of the part they were placed from, where
/// the sheet says which: (board, designator).
pub(super) fn placed_from(s: &Session, name: &str) -> HashMap<String, Vec<(usize, String)>> {
    let sheet = sheet_parts(s);
    let mut out: HashMap<String, Vec<(usize, String)>> = HashMap::new();
    for (board, d) in super::part_fp::placed(s, name) {
        if let Some(c) = sheet.get(&d)
            && let Ok(Some(p)) = source(s, Some(c), name)
            && named(c, p)
        {
            out.entry(p.id.clone()).or_default().push((board, d));
        }
    }
    out
}

/// The built-in part that `id` is an editable copy of (see part.open).
fn copied_from<'a>(s: &'a Session, id: &str) -> Option<&'a Part> {
    let builtin = |b: &str| s.library.get(b).filter(|p| coppercraft_parts::starter().contains(p));
    s.copied_from.get(id).and_then(|b| builtin(b)).or_else(|| builtin(id.strip_suffix("-EDIT")?))
}

/// Board parts to offer the footprint of the just saved part `id`, by board then designator: those
/// whose part is that one, shares its footprint, or is the built-in it is a copy of, and those
/// with its footprint name that name no part. Parts known to come from another part are left out.
pub fn saved_users(s: &Session, id: &str) -> Vec<(usize, String)> {
    let Some(saved) = s.library.get(id) else { return vec![] };
    let base = copied_from(s, id);
    let sheet = sheet_parts(s);
    let mut v = vec![];
    for (bi, b) in s.project.boards.iter().enumerate() {
        for c in &b.components {
            let name = &c.footprint.name;
            let same = name.eq_ignore_ascii_case(&saved.footprint.name);
            let on_sheet = sheet.get(&c.designator);
            let wanted = match (on_sheet, source(s, on_sheet, name)) {
                (Some(k), Ok(Some(p))) if named(k, p) => p.id == saved.id || base.is_some_and(|b| b.id == p.id) || (same && p.footprint == saved.footprint),
                (_, Ok(_) | Err(Unsure::Several(_) | Unsure::SameName(_))) => same,
                (_, Err(Unsure::Gone(_))) => false,
            };
            if wanted {
                v.push((bi, c.designator.clone()));
            }
        }
    }
    v.sort();
    v
}

/// The parts on a board (of `only`, if given) whose built-in has an edited copy with another
/// footprint that they were not given, one line for each copy: they keep the built-in's pads.
pub(super) fn copies_not_given(s: &Session, board_i: usize, only: Option<&[(usize, String)]>) -> Vec<String> {
    let Some(b) = s.project.boards.get(board_i) else { return vec![] };
    let copies: Vec<(&Part, &Part)> = s.library.parts.iter().filter_map(|p| Some((copied_from(s, &p.id)?, p))).filter(|(base, p)| base.footprint != p.footprint).collect();
    if copies.is_empty() {
        return vec![];
    }
    let sheet = sheet_parts(s);
    copies.into_iter().filter_map(|(base, copy)| {
        let on: Vec<&str> = b.components.iter().filter(|c| only.is_none_or(|o| o.iter().any(|(bi, d)| *bi == board_i && *d == c.designator))).filter(|c| {
            sheet.get(&c.designator).is_some_and(|k| matches!(source(s, Some(k), &c.footprint.name), Ok(Some(p)) if p.id == base.id && named(k, p)))
        }).map(|c| c.designator.as_str()).collect();
        (!on.is_empty()).then(|| format!("{} still use the built-in {}, not your edited copy {}: to give them the copy, choose it in Tools > Footprint Manager, or run pcb.tools.update_footprint_from_library {{\"board\": {board_i}, \"designators\": {}, \"part\": \"{}\"}}", on.join(", "), base.id, copy.id, json!(on), copy.id))
    }).collect()
}

/// Update PCB leaves placed footprints alone: the parts whose chosen library part has changed since.
pub(super) fn chosen_changed(s: &Session, board_i: usize) -> Option<String> {
    let b = s.project.boards.get(board_i)?;
    let sheet = sheet_parts(s);
    let on: Vec<&str> = b.components.iter().filter(|c| {
        sheet.get(&c.designator).filter(|k| k.footprints.first().is_some_and(|f| f.eq_ignore_ascii_case(&c.footprint.name))).and_then(super::choosefp::chosen_id).and_then(|id| s.library.get(id))
            .is_some_and(|p| super::libsync::footprint_changes(b, c, p).is_some())
    }).map(|c| c.designator.as_str()).collect();
    (!on.is_empty()).then(|| format!("the footprint chosen for {} has changed in the library, and this update leaves placed footprints alone: use Tools > Update From PCB Libraries (pcb.tools.update_from_pcb_libraries {{\"board\": {board_i}}})", on.join(", ")))
}

fn chosen_gone(designator: &str, id: &str) -> Value {
    json!(format!("{designator}: its footprint was chosen from part {id}, which is in no library, so it is left as it is (add that part to the project library, or choose a footprint with sch.tools.footprint_manager.set)"))
}

/// Reload the footprint of each board part (board, designator) from the library (see `source`), or
/// give it `part`'s, which is then recorded as chosen on the sheet, so every channel of a repeated
/// sheet takes it. Parts whose footprint is in no library are listed in `missing`. `changes` says
/// what differs on each part it reaches.
fn update(s: &mut Session, targets: &[(usize, String)], part: Option<&Part>) -> Result<Value> {
    let sheet = sheet_parts(s);
    let (mut todo, mut choose) = (vec![], vec![]);
    let (mut missing, mut warnings) = (vec![], vec![]);
    let drawn = coppercraft_connect::channels::expand(&s.project).drawn_names();
    for (bi, d) in targets {
        let c = board(s, *bi)?.components.iter().find(|c| c.designator == *d).ok_or_else(|| Error::Refused(format!("no component {d} on the board")))?;
        let name = &c.footprint.name;
        let on_sheet = sheet.get(d);
        match (source(s, on_sheet, name), part) {
            (Ok(Some(p)), Some(new)) if on_sheet.is_some_and(|c| named(c, p)) && p.footprint == new.footprint => todo.push((*bi, d.clone(), p.id.clone())),
            (_, Some(new)) if on_sheet.is_none() => todo.push((*bi, d.clone(), new.id.clone())),
            (_, Some(_)) => {
                let d = drawn.get(d).unwrap_or(d);
                if !choose.contains(d) {
                    choose.push(d.clone());
                }
            }
            (Ok(Some(p)), None) => todo.push((*bi, d.clone(), p.id.clone())),
            (Ok(None), None) => missing.push(json!({"designator": d, "footprint": name})),
            (Err(why), None) => {
                let (m, w) = why.report(d, name);
                missing.push(m);
                warnings.push(w);
            }
        }
    }
    // The commands' own code, not `Session::run`: the whole update is one undo step.
    let before = s.project.boards.clone();
    if let Some(new) = part.filter(|_| !choose.is_empty()) {
        let set = s.command("sch.tools.footprint_manager.set").expect("registered Set Footprint command").run;
        set(s, json!({"designators": &choose, "footprint": new.id}))?;
    }
    let set = s.command("pcb.component.set").expect("registered PCB component command").run;
    for (bi, d, part) in todo {
        let r = set(s, json!({"board": bi, "designator": d, "footprint": part}))?;
        for w in r["component"]["warnings"].as_array().into_iter().flatten() {
            if !warnings.contains(w) {
                warnings.push(w.clone());
            }
        }
    }
    let pads = |f: &pcb::Footprint| f.items.iter().filter(|i| !matches!(i.kind, pcb::Kind::Text(_))).map(|i| (i.kind.clone(), i.net)).collect::<Vec<_>>();
    let mut updated: Vec<(usize, String)> = vec![];
    for (bi, (old, new)) in before.iter().zip(&s.project.boards).enumerate() {
        for (o, n) in old.components.iter().zip(&new.components) {
            let same = o.footprint.name == n.footprint.name && pads(&o.footprint) == pads(&n.footprint) && o.footprint.bodies == n.footprint.bodies
                && super::libsync::same_graphics(&o.footprint, &n.footprint, o);
            if !same {
                updated.push((bi, n.designator.clone()));
            }
        }
    }
    let mut changes = vec![];
    for (bi, (old, new)) in before.iter().zip(&s.project.boards).enumerate() {
        for (o, n) in old.components.iter().zip(&new.components) {
            let on_sheet = sheet.get(&o.designator);
            // Updated through the sheet, so with every other channel and board that draws it.
            let sheet_name = Some(drawn.get(&o.designator).unwrap_or(&o.designator)).filter(|d| on_sheet.is_some() && choose.contains(d));
            let asked = sheet_name.is_some() && targets.iter().any(|(b, d)| *b == bi && *d == o.designator);
            if o.footprint == n.footprint && !asked { continue }
            let Some(p) = part.or_else(|| source(s, on_sheet, &o.footprint.name).ok().flatten()) else { continue };
            let renamed = o.footprint.name != n.footprint.name;
            let mut e = match super::libsync::footprint_changes(old, o, p) {
                Some(e) => e,
                None if asked || renamed || updated.contains(&(bi, o.designator.clone())) => json!({}),
                None => continue,
            };
            (e["board"], e["designator"], e["footprint"]) = (json!(bi), json!(o.designator), json!(o.footprint.name));
            (e["part"], e["library"]) = (json!(p.id), json!(s.part_source(&p.id)));
            if renamed {
                e["new_footprint"] = json!(n.footprint.name);
            }
            if let Some(d) = sheet_name {
                e["schematic_part"] = json!(d);
            }
            changes.push(e);
        }
    }
    // In the order asked for, then the other channels and boards a choice on the sheet reached.
    updated.sort_by_key(|u| targets.iter().position(|t| t == u).unwrap_or(usize::MAX));
    if part.is_none() {
        let mut boards: Vec<usize> = targets.iter().map(|t| t.0).collect();
        boards.dedup();
        warnings.extend(boards.into_iter().flat_map(|b| copies_not_given(s, b, Some(targets))).map(Value::from));
    }
    let unchanged = targets.iter().filter(|t| !updated.contains(t)).count() - missing.len();
    Ok(json!({"updated": updated.into_iter().map(|u| u.1).collect::<Vec<_>>(), "unchanged": unchanged, "missing": missing, "warnings": warnings, "changes": changes}))
}

cmd!(UPDATE_FOOTPRINT, "pcb.tools.update_footprint_from_library", "Update Footprint From Library", "Reload the footprint of the selected board parts (or `designators`) from the library, after the library part was edited: from the part it was chosen from, else the component's own part, else by footprint name (left as it is, with a warning, when footprints with different pads have that name). With `part` (a library part id, such as the RES-0603-EDIT that editing a built-in saves) they take that part's footprint instead, and it is recorded on the schematic as chosen for them, so later updates keep it; a part on a repeated sheet changes in every channel. `placed` ([{board, designator}], as part.footprint.users returns) names parts on several boards in place of `board` and `designators`. Pad nets carry over by pad number; placement, designator and parameters stay. With `preview: true` nothing changes and the answer says what would. Returns the `updated` designators, how many were `unchanged`, any whose footprint is in no library (`missing`), the `changes` to each part (pads added, removed or changed, graphics, bodies, the `part` and `library` they come from, and `schematic_part` when the choice is recorded on that part of the schematic; each changed pad lists `changes` and `details`, naming every difference such as paste or solder mask expansion, corner radius, hole, slot, plating, shape or size with its old and new value).", edits: true,
    example: json!({"board": 0, "designators": ["R1"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct At { #[serde(default)] board: usize, designator: String }
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, designators: Option<Vec<String>>, part: Option<String>, placed: Option<Vec<At>>, #[serde(default)] preview: bool }
        let a: A = params("pcb.tools.update_footprint_from_library", v)?;
        let part = match &a.part {
            Some(id) => Some(s.library.get(id).filter(|p| !p.symbol_only()).cloned().ok_or_else(|| Error::Refused(format!("no part `{id}` with a footprint in the library (save it with part.save, or try library.search)")))?),
            None => None,
        };
        let targets: Vec<(usize, String)> = match (a.placed, a.designators) {
            (Some(_), Some(_)) => return Err(Error::Refused("give `placed` or `designators`, not both".into())),
            (Some(p), None) => p.into_iter().map(|p| (p.board, p.designator)).collect(),
            (None, Some(d)) => d.into_iter().map(|d| (a.board, d)).collect(),
            (None, None) => {
                let b = board(s, a.board)?;
                s.selection.iter().filter_map(|x| match x {
                    Sel::Board { board, id } if *board == a.board => b.components.iter().find(|c| c.id.0 == *id).map(|c| (a.board, c.designator.clone())),
                    _ => None,
                }).collect()
            }
        };
        if targets.is_empty() {
            return Err(Error::Refused("select the parts to update first, or give `designators`".into()));
        }
        let before = a.preview.then(|| s.project.clone());
        let mut out = update(s, &targets, part.as_ref())?;
        out["applied"] = json!(!a.preview);
        if let Some(p) = before {
            s.project = p;
        }
        Ok(out)
    });

cmd!(UPDATE_ALL, "pcb.tools.update_from_pcb_libraries", "Update From PCB Libraries", "Reload every board part's footprint from the library, as Update Footprint From Library does for the selection. Returns the `updated` designators, how many were `unchanged`, and any whose footprint is in no library (`missing`).", edits: true,
    example: json!({"board": 0}),
    run: |s, v| {
        let a: A = params("pcb.tools.update_from_pcb_libraries", v)?;
        let all: Vec<_> = board(s, a.board)?.components.iter().map(|c| (a.board, c.designator.clone())).collect();
        update(s, &all, None)
    });

cmd!(UPDATE_PREVIEW, "pcb.tools.update_from_library", "Update From Library (Preview)", "Show what reloading board parts from the library would change, then apply it. Without `apply` it only lists, per part, the pads added, removed or changed (each changed pad names every difference with its old and new value), a silkscreen or other graphics change, the body or 3D model change, and counts the unchanged; with `apply: true` the listed parts are reloaded as pcb.tools.update_footprint_from_library does (pad nets carry over by pad number). `designators` limits it; the default is every part on the board. Parts whose footprint is in no library are listed in `missing`.", edits: true,
    example: json!({"board": 0, "apply": false}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct P { #[serde(default)] board: usize, designators: Option<Vec<String>>, #[serde(default)] apply: bool }
        let a: P = params("pcb.tools.update_from_library", v)?;
        let b = board(s, a.board)?;
        if let Some(d) = a.designators.as_ref().and_then(|d| d.iter().find(|d| !b.components.iter().any(|c| c.designator == **d))) {
            return Err(Error::Refused(format!("no component {d} on the board")));
        }
        let sheet = sheet_parts(s);
        let (mut changes, mut missing, mut same, mut warnings) = (vec![], vec![], 0, vec![]);
        for c in b.components.iter().filter(|c| a.designators.as_ref().is_none_or(|d| d.contains(&c.designator))) {
            let p = match source(s, sheet.get(&c.designator), &c.footprint.name) {
                Ok(Some(p)) => p,
                Ok(None) => {
                    missing.push(json!({"designator": c.designator, "footprint": c.footprint.name}));
                    continue;
                }
                Err(why) => {
                    let (m, w) = why.report(&c.designator, &c.footprint.name);
                    missing.push(m);
                    warnings.push(w);
                    continue;
                }
            };
            match super::libsync::footprint_changes(b, c, p) {
                Some(mut e) => {
                    e["designator"] = json!(c.designator);
                    e["footprint"] = json!(c.footprint.name);
                    changes.push(e);
                }
                None => same += 1,
            }
        }
        let shown: Vec<_> = b.components.iter().filter(|c| a.designators.as_ref().is_none_or(|d| d.contains(&c.designator))).map(|c| (a.board, c.designator.clone())).collect();
        let not_given = copies_not_given(s, a.board, Some(&shown));
        let names: Vec<String> = changes.iter().filter_map(|e| e["designator"].as_str().map(String::from)).collect();
        let applied = a.apply && !names.is_empty();
        if applied {
            warnings.extend(update(s, &names.into_iter().map(|d| (a.board, d)).collect::<Vec<_>>(), None)?["warnings"].as_array().into_iter().flatten().cloned());
        }
        warnings.retain(|w| !not_given.iter().any(|n| w == n));
        warnings.extend(not_given.into_iter().map(Value::from));
        Ok(json!({"applied": applied, "warnings": warnings, "changes": changes, "count": changes.len(), "up_to_date": same, "missing": missing,
            "next": if applied { "run pcb.drc: pads that moved or grew can break clearances" } else if changes.is_empty() { "nothing to update" } else { "pcb.tools.update_from_library {\"apply\": true} applies these" }}))
    });

cmd!(UPDATE_PLACED, "library.update_placed", "Update Placed Parts", "Bring the placed copies of one library part up to date in one step: `designators` limits it to those schematic components' symbols, `placed` ([{board, designator}]) to those board parts' footprints, `part` names the library part to take footprints from as pcb.tools.update_footprint_from_library does. Without `apply` it only lists the symbol and footprint changes; with `apply: true` it updates them together as one undo step (pins that move, go or swap are refused unless `allow_pin_changes: true`). Returns the `symbols` and `footprints` answers of the two updates, under those names, with `applied` saying whether they were made.", edits: true,
    example: json!({"designators": ["R1"], "placed": [{"board": 0, "designator": "R1"}], "apply": false}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct At { #[serde(default)] board: usize, designator: String }
        #[derive(Deserialize)]
        struct A { #[serde(default)] designators: Vec<String>, placed: Option<Vec<At>>, part: Option<String>, #[serde(default)] apply: bool, #[serde(default)] allow_pin_changes: bool }
        let a: A = params("library.update_placed", v)?;
        let mut out = json!({"applied": a.apply});
        if !a.designators.is_empty() {
            let r = s.run_within("library.update_symbols", json!({"designators": a.designators, "apply": a.apply, "allow_pin_changes": a.allow_pin_changes}))?;
            out["symbols"] = r;
        }
        let placed: Vec<Value> = a.placed.iter().flatten().map(|p| json!({"board": p.board, "designator": p.designator})).collect();
        if !placed.is_empty() {
            let r = s.run_within("pcb.tools.update_footprint_from_library", json!({"part": a.part, "placed": placed, "preview": !a.apply}))?;
            out["footprints"] = r;
        }
        Ok(out)
    });

/// The letters a designator starts with (R for R12, LED for LED3).
fn prefix(d: &str) -> &str {
    d.trim_end_matches(|c: char| c.is_ascii_digit() || c == '?')
}

cmd!(REANNOTATE, "pcb.tools.reannotate.re_annotate", "Re-Annotate", "Number the board's parts again by where they sit, so designators read in order across the board: `order` \"rows\" (the default: top row first, left to right, rows `band` apart, default 2.54 mm) or \"columns\" (left column first, top to bottom). Each prefix counts from 1, top side and bottom side together. Parts of a sheet used more than once (R1.1, R1.2) keep the names the schematic gives them, and their numbers are skipped. The schematic parts are renamed too, so the two stay linked. Returns the `renamed` pairs.", edits: true,
    example: json!({"board": 0, "order": "rows"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct R { #[serde(default)] board: usize, order: Option<String>, band: Option<Len> }
        let a: R = params("pcb.tools.reannotate.re_annotate", v)?;
        let band = a.band.map_or(2_540_000, |l| l.0).max(1);
        let columns = match a.order.as_deref() {
            None | Some("rows") => false,
            Some("columns") => true,
            Some(o) => return Err(Error::Refused(format!("`order` is \"rows\" or \"columns\", not \"{o}\""))),
        };
        let b = board(s, a.board)?;
        // Channel parts (R1.2) take their number from the sheet. Their names, and those of parts
        // that are not on this board yet, are not free.
        let channel = coppercraft_connect::channels::expand(&s.project).drawn_names();
        let on_board: HashSet<&str> = b.components.iter().map(|c| c.designator.as_str()).collect();
        let used: HashSet<String> = channel.iter().flat_map(|(n, d)| [n, d]).chain(s.project.sch_components().map(|(_, c)| &c.designator).filter(|d| !on_board.contains(d.as_str()))).cloned().collect();
        let own = |c: &coppercraft_model::pcb::Component| channel.contains_key(&c.designator) || coppercraft_connect::channels::linked_item(&c.unique_id).is_some();
        let used: HashSet<String> = used.into_iter().chain(b.components.iter().filter(|c| own(c)).map(|c| c.designator.clone())).collect();
        let mut parts: Vec<(String, i64, i64)> = b.components.iter().filter(|c| !own(c) && !prefix(&c.designator).is_empty()).map(|c| {
            let p = c.placement.at;
            if columns { (c.designator.clone(), p.x.div_euclid(band), -p.y) } else { (c.designator.clone(), -p.y.div_euclid(band), p.x) }
        }).collect();
        parts.sort_by(|x, y| (prefix(&x.0), x.1, x.2).cmp(&(prefix(&y.0), y.1, y.2)));
        let mut plan: Vec<(String, String)> = vec![];
        let mut count: Vec<(String, usize)> = vec![];
        for (d, _, _) in &parts {
            let pre = prefix(d).to_string();
            let k = count.iter().position(|(p, _)| *p == pre).unwrap_or_else(|| { count.push((pre.clone(), 0)); count.len() - 1 });
            let new = loop {
                count[k].1 += 1;
                let new = format!("{pre}{}", count[k].1);
                if !used.contains(&new) { break new }
            };
            if new != *d {
                plan.push((d.clone(), new));
            }
        }
        // Two steps so a new name never clashes with a part not yet renamed.
        for (i, (d, _)) in plan.iter().enumerate() {
            s.run_within("pcb.component.set", json!({"board": a.board, "designator": d, "new_designator": format!("{}?{}", prefix(d), i)}))?;
        }
        for (i, (d, new)) in plan.iter().enumerate() {
            s.run_within("pcb.component.set", json!({"board": a.board, "designator": format!("{}?{}", prefix(d), i), "new_designator": new}))?;
        }
        Ok(json!({"renamed": plan.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>()}))
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::json;

    fn board() -> Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "50mm"]})).unwrap();
        for (d, x, y) in [("R5", 30, 40), ("R2", 10, 40), ("R9", 20, 10), ("C3", 40, 10)] {
            s.run("pcb.place.footprint", json!({"part": "RES-0603", "at": [format!("{x}mm"), format!("{y}mm")], "designator": d})).unwrap();
        }
        s
    }

    fn designators(s: &Session) -> Vec<(String, i64)> {
        let mut v: Vec<(String, i64)> = s.project.boards[0].components.iter().map(|c| (c.designator.clone(), c.placement.at.x / 1_000_000)).collect();
        v.sort();
        v
    }

    #[test]
    fn re_annotate_numbers_by_rows_then_columns() {
        let mut s = board();
        s.run("pcb.tools.reannotate.re_annotate", json!({})).unwrap();
        assert_eq!(designators(&s), vec![("C1".into(), 40), ("R1".into(), 10), ("R2".into(), 30), ("R3".into(), 20)]);
        s.run("pcb.tools.reannotate.re_annotate", json!({"order": "columns"})).unwrap();
        assert_eq!(designators(&s), vec![("C1".into(), 40), ("R1".into(), 10), ("R2".into(), 20), ("R3".into(), 30)]);
        let r = s.run("pcb.tools.reannotate.re_annotate", json!({"order": "columns"})).unwrap();
        assert_eq!(r["renamed"].as_array().unwrap().len(), 0);
        assert!(s.run("pcb.tools.reannotate.re_annotate", json!({"order": "diagonal"})).is_err());
    }

    /// The library had the USB-C receptacle twice: a project that used the other one still updates.
    #[test]
    fn a_part_placed_under_a_retired_id_still_finds_its_library_part() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "S"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "TYPE-C-31-M-12", "at": ["2000mil", "2000mil"], "designator": "J1"})).unwrap();
        for i in &mut s.project.sheets[0].items {
            if let coppercraft_model::sch::Kind::Component(c) = &mut i.kind {
                assert!(c.params.iter().any(|p| p.name == "LCSC" && p.value == "C165948"), "{:?}", c.params);
                c.lib_ref = "TYPE-C-31-M-12".into();
            }
        }
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "50mm"]})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        assert_eq!(super::part_to_edit(&s, 0, "J1").unwrap(), "USB-C-16P");
        assert_eq!(super::saved_users(&s, "USB-C-16P"), [(0, "J1".to_string())]);
        assert_eq!(super::placed_symbols(&s, "USB-C-16P"), ["J1"]);
        assert_eq!(s.run("library.update_symbols", json!({"designators": ["J1"]})).unwrap()["count"], 0);
        for part in ["USB-C-16P", "TYPE-C-31-M-12"] {
            let r = s.run("library.where_used", json!({"part": part})).unwrap();
            assert!(["schematic", "board"].iter().all(|k| r[k][0]["designator"] == "J1"), "{part}: {r}");
        }
    }

    /// RES-0603 with wider pads under the same footprint name.
    fn variant(s: &mut Session, id: &str, grow: i64) {
        let mut p = s.library.get("RES-0603").unwrap().clone();
        p.id = id.into();
        for i in &mut p.footprint.items {
            if let coppercraft_model::pcb::Kind::Pad(pad) = &mut i.kind {
                pad.size.x += grow;
            }
        }
        s.library.parts.push(p);
    }

    fn width(s: &Session, d: &str) -> i64 {
        let c = s.project.boards[0].components.iter().find(|c| c.designator == d).unwrap();
        c.footprint.items.iter().find_map(|i| if let coppercraft_model::pcb::Kind::Pad(p) = &i.kind { Some(p.size.x) } else { None }).unwrap()
    }

    #[test]
    fn update_reloads_from_the_chosen_part_then_the_own_one() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        for (d, x) in [("R1", "0mil"), ("R2", "1000mil")] {
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [x, 0], "designator": d})).unwrap();
        }
        variant(&mut s, "CHOSEN", 100_000);
        // Later in the library, so a lookup by footprint name finds this one.
        variant(&mut s, "OTHER", 200_000);
        s.run("sch.tools.footprint_manager.set", json!({"designators": ["R1"], "footprint": "CHOSEN"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        let (chosen, own) = (width(&s, "R1"), width(&s, "R2"));
        assert_eq!(chosen, own + 100_000);
        let r = s.run("pcb.tools.update_from_library", json!({})).unwrap();
        assert_eq!(r["count"], 0, "{r}");
        let r = s.run("pcb.tools.update_from_pcb_libraries", json!({})).unwrap();
        assert_eq!(r["updated"], json!([]), "{r}");
        assert_eq!((width(&s, "R1"), width(&s, "R2")), (chosen, own));

        s.library.parts.retain(|p| p.id != "CHOSEN");
        for (id, p) in [("pcb.tools.update_from_library", json!({"apply": true})), ("pcb.tools.update_footprint_from_library", json!({"designators": ["R1"]}))] {
            let r = s.run(id, p).unwrap();
            let w = r["warnings"][0].as_str().unwrap_or_default();
            assert!(w.contains("R1") && w.contains("CHOSEN"), "{id}: {r}");
            assert_eq!(r["missing"][0]["chosen_part"], "CHOSEN", "{id}: {r}");
            assert_eq!(width(&s, "R1"), chosen);
        }
    }

    #[test]
    fn a_footprint_preview_changes_nothing_and_the_update_does_what_it_lists_in_one_undo_step() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        for (d, x) in [("R1", "0mil"), ("R2", "1000mil")] {
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [x, 0], "designator": d})).unwrap();
        }
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        variant(&mut s, "WIDE", 100_000);
        let (before, undo, old) = (s.project.clone(), s.undo.len(), width(&s, "R1"));
        let ask = |preview: bool| json!({"designators": ["R1"], "part": "WIDE", "preview": preview});
        let p = s.run("pcb.tools.update_footprint_from_library", ask(true)).unwrap();
        assert_eq!((&s.project, s.undo.len()), (&before, undo));
        assert_eq!((&p["applied"], p["changes"].as_array().unwrap().len()), (&json!(false), 1), "{p}");
        let e = &p["changes"][0];
        assert_eq!((&e["designator"], &e["part"], &e["schematic_part"], &e["pads_changed"][0]["pad"], &e["pads_changed"][0]["changes"]), (&json!("R1"), &json!("WIDE"), &json!("R1"), &json!("1"), &json!(["shape or size"])), "{p}");
        assert_eq!(e["pads_changed"][0]["details"].as_array().unwrap().len(), 1, "{p}");
        let a = s.run("pcb.tools.update_footprint_from_library", ask(false)).unwrap();
        assert_eq!((&a["applied"], &a["changes"], &a["updated"]), (&json!(true), &p["changes"], &json!(["R1"])));
        assert_eq!((width(&s, "R1"), width(&s, "R2"), s.undo.len()), (old + 100_000, old, undo + 1));
        s.run("edit.undo", json!({})).unwrap();
        assert_eq!(s.project, before);
    }

    #[test]
    fn update_placed_previews_then_updates_symbols_and_footprints_in_one_step() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["0mil", 0], "designator": "R1"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        let before = s.project.clone();
        {
            let lib = s.library.parts.iter_mut().rev().find(|p| p.id == "RES-0603").unwrap();
            lib.symbol.pins[0].name = "A".into();
            let gone = lib.footprint.items.iter().position(|i| matches!(&i.kind, coppercraft_model::pcb::Kind::Pad(p) if p.name == "2")).unwrap();
            lib.footprint.items.remove(gone);
        }
        let ask = |apply: bool| json!({"designators": ["R1"], "placed": [{"board": 0, "designator": "R1"}], "part": "RES-0603", "apply": apply});
        let undo = s.undo.len();
        let p = s.run("library.update_placed", ask(false)).unwrap();
        assert_eq!((&s.project, s.undo.len()), (&before, undo));
        assert_eq!((p["symbols"]["changes"].as_array().unwrap().len(), p["footprints"]["changes"].as_array().unwrap().len()), (1, 1), "{p}");
        let a = s.run("library.update_placed", ask(true)).unwrap();
        assert_eq!(a["applied"], true);
        let comp = &s.project.boards[0].components[0];
        assert!(comp.footprint.items.iter().all(|i| !matches!(&i.kind, coppercraft_model::pcb::Kind::Pad(p) if p.name == "2")));
        let sch = s.project.sch_components().find(|(_, c)| c.designator == "R1").unwrap().1;
        assert_eq!(sch.symbol.pins[0].name.as_str(), "A");
        assert_eq!(s.undo.len(), undo + 1, "both changes are one undo step");
        s.run("edit.undo", json!({})).unwrap();
        assert_eq!(s.project, before);
    }

    #[test]
    fn update_footprint_reloads_an_edited_footprint() {
        let mut s = board();
        // Change R2's footprint on the board as if the library had moved on since.
        let c = s.project.boards[0].components.iter_mut().find(|c| c.designator == "R2").unwrap();
        c.footprint.items.retain(|i| !matches!(i.kind, coppercraft_model::pcb::Kind::Pad(_)));
        let r = s.run("pcb.tools.update_footprint_from_library", json!({"designators": ["R2", "R5"]})).unwrap();
        assert_eq!(r["updated"], json!(["R2"]), "{r}");
        assert_eq!(r["unchanged"], 1);
        let pads = s.project.boards[0].components.iter().find(|c| c.designator == "R2").unwrap().footprint.items.iter().filter(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Pad(_))).count();
        assert_eq!(pads, 2);
        let r = s.run("pcb.tools.update_from_pcb_libraries", json!({})).unwrap();
        assert_eq!(r["updated"].as_array().unwrap().len(), 0, "{r}");
        assert!(s.run("pcb.tools.update_footprint_from_library", json!({})).unwrap_err().to_string().contains("select the parts"));
    }

    #[test]
    fn a_graphics_only_update_is_counted_as_updated() {
        let mut s = board();
        let lib = s.library.parts.iter_mut().rev().find(|p| p.id == "RES-0603").unwrap();
        let kind = coppercraft_model::pcb::Kind::Text(coppercraft_model::pcb::Text {
            layer: coppercraft_model::pcb::Layer::TopOverlay,
            at: coppercraft_model::geom::pt(0, 0),
            text: "FID".into(),
            height: 800_000,
            width: None,
            stroke: 120_000,
            angle: 0.0,
            mirror: false,
            font: Default::default(),
            text_box: None,
        });
        lib.footprint.items.push(coppercraft_model::pcb::Item { id: coppercraft_model::Id(9999), origin: None, net: None, kind });
        let r = s.run("pcb.tools.update_footprint_from_library", json!({"designators": ["R5"]})).unwrap();
        assert_eq!((&r["updated"], &r["unchanged"], &r["changes"][0]["graphics_changed"]), (&json!(["R5"]), &json!(0), &json!(true)), "{r}");
        let c = s.project.boards[0].components.iter().find(|c| c.designator == "R5").unwrap();
        assert!(c.footprint.items.iter().any(|i| matches!(&i.kind, coppercraft_model::pcb::Kind::Text(t) if t.text == "FID")), "the new text is on the board");
    }
}
