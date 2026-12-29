//! Project documents and component properties: renaming and removing boards and sheets, as
//! Altium's Projects panel does, and setting a placed footprint's properties, as its Properties
//! panel does.

use super::{Len, board_mut};
use crate::{Command, Error, Result, params};
use coppercraft_model::{Id, Param, file, pcb, sch};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_BOARD_SET, &SCH_SHEET_REMOVE, &PCB_BOARD_REMOVE, &PROJECT_DISCARD_CHANGES, &PCB_COMPONENT_SET]
}

cmd!(PCB_BOARD_SET, "pcb.board.set", "Board Properties", "Rename board `board`. A saved board keeps its file name; a new one is saved under its new name.", edits: true,
    example: json!({"board": 0, "name": "Main Board"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, name: String }
        let a: A = params("pcb.board.set", v)?;
        let name = a.name.trim().to_string();
        if name.is_empty() {
            return Err(Error::Refused("a board needs a name".into()));
        }
        board_mut(s, a.board)?.name = name.clone();
        Ok(json!({"board": a.board, "name": name}))
    });

cmd!(SCH_SHEET_REMOVE, "sch.sheet.remove", "Remove Sheet", "Remove sheet `sheet` (index or name) and everything on it from the project. Its file stays on disk, unlisted after the next save, and project.add_existing_to_project adds it back. With `delete_file` true the next save moves the file to the system's Trash instead, or keeps it and says why in its `warnings`. A file outside the project folder is only deleted when `delete_file` is its full path. The result gives the `file` and what the next save does with it. Undo brings the sheet back, before and after a save. Later sheets move up one index.", edits: true,
    example: json!({"sheet": "Power"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: Value, #[serde(default)] delete_file: DeleteFile }
        let a: A = params("sch.sheet.remove", v)?;
        let i = index(&a.sheet, s.project.sheets.iter().map(|d| d.name.as_str()), "sheet")?;
        let (id, name) = (s.project.sheets[i].id, s.project.sheets[i].name.clone());
        let file = file_of_removed(s, id, &name, &a.delete_file)?;
        s.project.sheets.remove(i);
        s.selection.clear();
        Ok(json!({"removed": name, "sheets": s.project.sheets.len(), "file": file.0, "at_next_save": file.1}))
    });

cmd!(PCB_BOARD_REMOVE, "pcb.board.remove", "Remove Board", "Remove board `board` (index or name) and everything on it from the project. Its file stays on disk, unlisted after the next save, and project.add_existing_to_project adds it back. With `delete_file` true the next save moves the file to the system's Trash instead, or keeps it and says why in its `warnings`. A file outside the project folder is only deleted when `delete_file` is its full path. The result gives the `file` and what the next save does with it. Undo brings the board back, before and after a save. Later boards move up one index.", edits: true,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { board: Value, #[serde(default)] delete_file: DeleteFile }
        let a: A = params("pcb.board.remove", v)?;
        let i = index(&a.board, s.project.boards.iter().map(|d| d.name.as_str()), "board")?;
        let (id, name) = (s.project.boards[i].id, s.project.boards[i].name.clone());
        let file = file_of_removed(s, id, &name, &a.delete_file)?;
        s.project.boards.remove(i);
        s.selection.clear();
        Ok(json!({"removed": name, "boards": s.project.boards.len(), "file": file.0, "at_next_save": file.1}))
    });

cmd!(PROJECT_DISCARD_CHANGES, "project.discard_changes", "Discard Changes", "Put the sheets and boards in `documents` (names, or object ids as numbers) back to how they were last saved. The changes of other documents stay. Documents changed together, by Update PCB, annotation or a rename, are out of step when only one goes back: that is refused, naming the others, to add to `documents`. One that was never saved leaves the project; when it is not empty that takes `remove_unsaved` true. `symbols` and `footprints` name parts open in the editor, to put back only that side of each. Refused when the file of a document is gone or something else changed it. One undo brings all of it back.", edits: true,
    example: json!({"documents": ["Power"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] documents: Vec<Value>, #[serde(default)] remove_unsaved: bool, #[serde(default)] symbols: Vec<String>, #[serde(default)] footprints: Vec<String> }
        let a: A = params(crate::DISCARD, v)?;
        let mut ids: Vec<Id> = vec![];
        for d in &a.documents {
            let docs = s.project.sheets.iter().map(|x| (x.id, &x.name)).chain(s.project.boards.iter().map(|x| (x.id, &x.name)));
            let found: Vec<Id> = docs.filter(|(id, name)| d.as_u64() == Some(id.0) || d.as_str().is_some_and(|n| n.eq_ignore_ascii_case(name))).map(|x| x.0).collect();
            match found[..] {
                [id] if ids.contains(&id) => {}
                [id] => ids.push(id),
                [] => return Err(Error::Refused(format!("no sheet or board {d} in the project (project.summary lists them)"))),
                _ => return Err(Error::Refused(format!("{} documents are called {d}: give the object id of the one you mean ({})", found.len(), found.iter().map(|i| i.0.to_string()).collect::<Vec<_>>().join(", ")))),
            }
        }
        if ids.is_empty() && a.symbols.is_empty() && a.footprints.is_empty() {
            return Err(Error::Refused("name the sheets and boards to put back in `documents`".into()));
        }
        let plan = s.discard_plan(&ids)?;
        let names = s.doc_names(&ids);
        if !plan.with.is_empty() {
            return Err(Error::Refused(format!("nothing was discarded: {names} changed together with {}. Add those to `documents` too, or save", s.doc_names(&plan.with))));
        }
        if !plan.removes.is_empty() && !a.remove_unsaved {
            return Err(Error::Refused(format!("nothing was discarded: {} was never saved, so discarding takes it out of the project with everything on it. Set `remove_unsaved` to true to do that", s.doc_names(&plan.removes))));
        }
        for (part, symbol) in a.symbols.iter().map(|p| (p, true)).chain(a.footprints.iter().map(|p| (p, false))) {
            let saved = s.saved_part(part).cloned().ok_or_else(|| Error::Refused(format!("nothing was discarded: no saved copy of part {part} is known. Close it with part.close to drop its changes")))?;
            let open = s.editing.iter_mut().find(|p| p.id == *part).ok_or_else(|| Error::Refused(format!("part {part} is not open")))?;
            if symbol {
                (open.symbol, open.units) = (saved.symbol, saved.units);
            } else {
                open.footprint = saved.footprint;
            }
        }
        if !ids.is_empty() {
            s.discard_documents(&ids)?;
        }
        let what = if names.is_empty() { [a.symbols, a.footprints].concat().join(", ") } else { names };
        let kept = if plan.project { ". The project's parameters, variants or harness types changed in the same steps and stay as they are" } else { "" };
        Ok(json!({"discarded": what, "message": format!("Discarded the changes in {what}{kept}")}))
    });

/// `delete_file`: whether to delete the file too. A path agrees to delete that one file.
#[derive(Deserialize)]
#[serde(untagged)]
enum DeleteFile {
    Flag(bool),
    Path(PathBuf),
}

impl Default for DeleteFile {
    fn default() -> Self {
        DeleteFile::Flag(false)
    }
}

/// The file of the document being removed, and what the next save does with it.
fn file_of_removed(s: &mut crate::Session, id: Id, name: &str, delete: &DeleteFile) -> Result<(Option<PathBuf>, &'static str)> {
    let found = s.path.as_deref().and_then(|p| file::doc_file(&s.project, p, id));
    if matches!(delete, DeleteFile::Flag(false)) {
        return Ok(found.map_or((None, "nothing: it has no file"), |f| (Some(f.path), "stays on disk")));
    }
    let refuse = |why: String| Err(Error::Refused(format!("{name} was not removed: {why}")));
    let Some(found) = found else {
        return refuse("it has no file of its own in a saved project, so there is nothing to delete. Leave out `delete_file` to remove it".into());
    };
    let file = found.path.display();
    if let Some(other) = found.shared {
        return refuse(format!("{other} has the same file, {file}. Leave out `delete_file` to remove {name} and keep the file"));
    }
    match delete {
        DeleteFile::Path(p) if file::place(p) != found.path => return refuse(format!("its file is {file}, not {}. Give that path as `delete_file`, or leave it out to keep the file", p.display())),
        DeleteFile::Flag(_) if found.outside => return refuse(format!("its file is outside the project folder, at {file}. Pass that full path as `delete_file` if that file is to be deleted, or leave it out to keep the file")),
        _ => {}
    }
    s.project.doomed.push(file::Doomed { id, file: found.path.clone() });
    Ok((Some(found.path), "goes to the Trash"))
}

/// A document given by index or by name.
pub(super) fn index<'a>(v: &Value, names: impl Iterator<Item = &'a str>, what: &str) -> Result<usize> {
    let names: Vec<&str> = names.collect();
    let found = match v {
        Value::Number(n) => n.as_u64().map(|n| n as usize).filter(|&n| n < names.len()),
        Value::String(name) => names.iter().position(|n| n.eq_ignore_ascii_case(name)),
        _ => None,
    };
    found.ok_or_else(|| Error::Refused(format!("no {what} {v} (the project has {}: {})", names.len(), names.join(", "))))
}

#[derive(Deserialize)]
struct ComponentSet {
    #[serde(default)] board: usize,
    #[serde(default)] designator: String,
    #[serde(default)] designators: Vec<String>,
    new_designator: Option<String>,
    comment: Option<String>,
    footprint: Option<String>,
    locked: Option<bool>,
    layer: Option<String>,
    rotation: Option<f64>,
    x: Option<Len>,
    y: Option<Len>,
}

cmd!(PCB_COMPONENT_SET, "pcb.component.set", "Component Properties", "Set a board component's properties by `designator`, or give several parts the same one with `designators` (for everything but `new_designator`, `x` and `y`): `new_designator` (also renames the schematic part, so the two stay linked), `comment`, `footprint` (a library part id, or a footprint name, refused when footprints with different pads have it; pad nets carry over by pad number), `locked`, `layer` (\"top\" or \"bottom\"), `rotation` in degrees, and `x`, `y`.", edits: true,
    example: json!({"board": 0, "designator": "R1", "new_designator": "R10", "comment": "10k", "rotation": 90, "x": "20mm", "y": "15mm", "locked": true}),
    run: |s, v| {
        let mut a: ComponentSet = params("pcb.component.set", v)?;
        let several = std::mem::take(&mut a.designators);
        if a.designator.is_empty() == several.is_empty() {
            return Err(Error::Refused("name the part with `designator`, or several with `designators`".into()));
        }
        if !several.is_empty() && (a.new_designator.is_some() || a.x.is_some() || a.y.is_some()) {
            return Err(Error::Refused("`new_designator`, `x` and `y` are for one part: give `designator`, not `designators`".into()));
        }
        let (mut warning, mut has_model) = (None, false);
        let fp = match &a.footprint {
            Some(f) => {
                let part = super::footprint::one(s, f)?.cloned().ok_or_else(|| Error::Refused(format!("no footprint or part `{f}` in the library (try library.search)")))?;
                let (fp, w) = super::part_3d::footprint_with_model(s, &part);
                (warning, has_model) = (w, !part.model3d.is_empty());
                Some(fp)
            }
            None => None,
        };
        let bottom = match a.layer.as_deref().map(|l| l.trim().to_ascii_lowercase()) {
            None => None,
            Some(l) if l == "top" || l == "top layer" => Some(false),
            Some(l) if l == "bottom" || l == "bottom layer" => Some(true),
            Some(l) => return Err(Error::Refused(format!("layer `{l}` is not a side: use \"top\" or \"bottom\""))),
        };
        if several.is_empty() {
            let (out, renamed) = set_component(s, &a, fp, warning, has_model, bottom)?;
            return Ok(json!({"component": out, "schematic_renamed": renamed}));
        }
        let mut out = vec![];
        for d in several {
            a.designator = d;
            out.push(set_component(s, &a, fp.clone(), warning.clone(), has_model, bottom)?.0);
        }
        Ok(json!({"components": out}))
    });

/// One part's share of `pcb.component.set`: what it is now, and how many schematic parts were
/// renamed with it. `fp`, `warning` and `has_model` are the new footprint, `bottom` the new side.
fn set_component(s: &mut crate::Session, a: &ComponentSet, fp: Option<pcb::Footprint>, mut warning: Option<String>, has_model: bool, bottom: Option<bool>) -> Result<(Value, usize)> {
    let (mut drawn, mut taken) = (None, None);
    if let Some(d) = a.new_designator.as_deref().map(str::trim).filter(|d| *d != a.designator) {
        let mut names = coppercraft_connect::channels::expand(&s.project).drawn_names();
        drawn = names.remove(&a.designator);
        let on_sheet = |d: &str| s.project.sch_components().any(|(_, c)| c.designator == d);
        // The sheet's part is renamed too, so it must not end up sharing a name there.
        let channels: Vec<&str> = names.iter().filter(|(n, of)| *n == d || *of == d).map(|(n, _)| n.as_str()).collect();
        taken = if !channels.is_empty() {
            Some(format!("{d} is taken by a part on a sheet used more than once ({} on the board): pick another designator for {}", channels.join(", "), a.designator))
        } else if on_sheet(&a.designator) && on_sheet(d) {
            Some(format!("{d} is already on the schematic: pick another designator for {}", a.designator))
        } else {
            None
        };
    }
    let b = board_mut(s, a.board)?;
    if let Some(d) = drawn.filter(|_| b.components.iter().any(|c| c.designator == a.designator)) {
        return Err(Error::Refused(format!("{} is one channel of {d}, so it cannot have a name of its own: rename {d} on the sheet (sch.set_param), then run Update PCB", a.designator)));
    }
    let Some(ci) = b.components.iter().position(|c| c.designator == a.designator) else {
        return Err(Error::Refused(format!("no component {} on board {} (inspect.list shows the designators)", a.designator, a.board)));
    };
    let new = a.new_designator.as_deref().map(str::trim).filter(|d| *d != a.designator);
    if let Some(d) = new {
        if d.is_empty() {
            return Err(Error::Refused(format!("{} needs a designator", a.designator)));
        }
        if b.components.iter().any(|c| c.designator == d) {
            return Err(Error::Refused(format!("{d} is already on the board: pick another designator for {}", a.designator)));
        }
        if let Some(why) = taken {
            return Err(Error::Refused(why));
        }
    }
    let mut fp = fp;
    if let Some(fp) = &mut fp {
        super::stackup::onto_board(fp, b)?;
    }
    let c = &mut *b.components[ci];
    if c.locked && a.locked != Some(false) && (a.x.is_some() || a.y.is_some() || a.rotation.is_some() || bottom.is_some()) {
        return Err(Error::Refused(format!("{0} is locked; unlock it first (pcb.unlock or locked: false) before moving it", c.designator)));
    }
    if let Some(mut fp) = fp {
        // The same footprint reloaded keeps the model the board has when the library's cannot
        // be embedded this time.
        if has_model && fp.name == c.footprint.name && !fp.bodies.iter().any(|b| b.model.is_some()) && c.footprint.bodies.iter().any(|b| b.model.is_some()) {
            super::part_3d::keep_models(&mut fp, &c.footprint);
            warning = warning.map(|w: String| w.replace("the board shows a generated body", "the model already on the board is kept").replace("the board goes without it", "the model already on the board is kept"));
        }
        replace_footprint(c, fp);
    }
    if let Some(d) = new {
        for item in &mut c.footprint.items {
            if let pcb::Kind::Text(t) = &mut item.kind
                && t.text == c.designator
            {
                t.text = d.to_string();
            }
        }
        c.designator = d.to_string();
    }
    if let Some(text) = &a.comment {
        set_param(&mut c.params, "Comment", text);
    }
    if let Some(l) = a.locked {
        c.locked = l;
    }
    if let Some(m) = bottom {
        c.placement.mirror = m;
    }
    if let Some(r) = a.rotation {
        c.placement.rotation = r.rem_euclid(360.0);
    }
    if let Some(x) = a.x {
        c.placement.at.x = x.0;
    }
    if let Some(y) = a.y {
        c.placement.at.y = y.0;
    }
    let mut out = json!({"id": c.id.0, "designator": c.designator, "footprint": c.footprint.name});
    if let Some(w) = warning {
        out["warnings"] = json!([w]);
    }
    let mut renamed = 0;
    if let Some(d) = new {
        for sheet in &mut s.project.sheets {
            for item in &mut sheet.items {
                if let sch::Kind::Component(sc) = &mut item.kind
                    && sc.designator == a.designator
                {
                    sc.designator = d.to_string();
                    renamed += 1;
                }
            }
        }
    }
    Ok((out, renamed))
}

/// Swap the footprint, keeping each pad's net by pad number (or an unambiguous rename) and the
/// designator text. Reloading the same footprint keeps the board's designator and comment texts
/// as they are: however many there are (silk and an assembly drawing), where they were put, and
/// hidden ones stay hidden.
fn replace_footprint(c: &mut pcb::Component, mut fp: pcb::Footprint) {
    if fp.name.eq_ignore_ascii_case(&c.footprint.name) {
        let is_comment = |o: &str| o.eq_ignore_ascii_case(".Comment") || c.params.iter().any(|p| (p.name.eq_ignore_ascii_case("Comment") || p.name.eq_ignore_ascii_case("Value")) && p.value == o);
        let is_designator = |o: &str| o.eq_ignore_ascii_case(".Designator") || o == c.designator;
        fp.items.retain(|i| !matches!(&i.kind, pcb::Kind::Text(t) if t.text.eq_ignore_ascii_case(".Designator") || t.text.eq_ignore_ascii_case(".Comment")));
        fp.items.extend(super::silk::callout::lines(c).cloned());
        for item in &c.footprint.items {
            let pcb::Kind::Text(old) = &item.kind else { continue };
            if !(is_designator(&old.text) || is_comment(&old.text)) {
                continue;
            }
            let mut item = item.clone();
            // Named here, so it stays where it is; a comment keeps the board's own string.
            if let pcb::Kind::Text(t) = &mut item.kind
                && is_designator(&old.text)
            {
                t.text = c.designator.clone();
            }
            fp.items.push(item);
        }
    } else {
        // Another footprint brings its texts at its own places, so none is placed by hand now.
        for comment in [false, true] {
            coppercraft_model::part_text::set_by_hand(c, comment, false);
        }
        super::silk::callout::set(c, &[]);
    }
    carry_pad_nets(&c.footprint, &mut fp);
    coppercraft_parts::label::name_texts(&mut fp, &c.designator, &c.placement.xf());
    c.footprint = fp;
}

/// Have two pads the same shape and place, with their names and nets left out?
fn same_pad_geometry(a: &pcb::Pad, b: &pcb::Pad) -> bool {
    let (mut a, mut b) = (a.clone(), b.clone());
    a.name.clear();
    a.net = None;
    b.name.clear();
    b.net = None;
    a == b
}

/// Give each pad of `fp` the net of its old pad in `old`: exact names first, then pads that
/// match one-to-one by item id or by their exact shape and place. Nothing is guessed by order;
/// ambiguous matches, swaps, deletions and pads already on another net carry nothing over.
fn carry_pad_nets(old: &pcb::Footprint, fp: &mut pcb::Footprint) {
    let old_pads: Vec<(pcb::Id, Option<pcb::NetId>, pcb::Pad)> = old.items.iter().filter_map(|i| match &i.kind {
        pcb::Kind::Pad(p) => Some((i.id, p.net.or(i.net), p.clone())),
        _ => None,
    }).collect();
    let mut carry: Vec<Option<Option<pcb::NetId>>> = vec![None; fp.items.len()];
    let mut used_old = vec![false; old_pads.len()];
    for (k, item) in fp.items.iter().enumerate() {
        let pcb::Kind::Pad(p) = &item.kind else { continue };
        if let Some(oi) = old_pads.iter().position(|(_, _, o)| o.name == p.name) {
            carry[k] = Some(old_pads[oi].1);
            used_old[oi] = true;
        }
    }
    let old_pool: Vec<usize> = (0..old_pads.len()).filter(|oi| !used_old[*oi]).collect();
    let new_pool: Vec<usize> = fp.items.iter().enumerate().filter_map(|(k, item)| match &item.kind {
        pcb::Kind::Pad(p) if !old_pads.iter().any(|(_, _, o)| o.name == p.name) => Some(k),
        _ => None,
    }).collect();
    if !old_pool.is_empty() && !new_pool.is_empty() {
        let acceptable = |oi: usize, k: usize| {
            let existing = match &fp.items[k].kind {
                pcb::Kind::Pad(p) => p.net.or(fp.items[k].net),
                _ => None,
            };
            existing.is_none() || existing == old_pads[oi].1
        };
        let mut pairs: Vec<(usize, usize)> = vec![];
        // Stable identity: item ids that pair one old pad with one new pad.
        let mut old_left = old_pool;
        let mut new_left = new_pool;
        let mut taken_old = vec![false; old_left.len()];
        let mut taken_new = vec![false; new_left.len()];
        for (a, &oi) in old_left.iter().enumerate() {
            let new_at: Vec<usize> = new_left.iter().enumerate().filter(|(_, &k)| old_pads[oi].0 == fp.items[k].id).map(|(b, _)| b).collect();
            if new_at.len() != 1 {
                continue;
            }
            let b = new_at[0];
            let old_at = old_left.iter().filter(|&&oj| old_pads[oj].0 == old_pads[oi].0).count();
            if old_at == 1 && acceptable(oi, new_left[b]) {
                taken_old[a] = true;
                taken_new[b] = true;
                pairs.push((oi, new_left[b]));
            }
        }
        old_left = old_left.into_iter().enumerate().filter(|(a, _)| !taken_old[*a]).map(|(_, oi)| oi).collect();
        new_left = new_left.into_iter().enumerate().filter(|(b, _)| !taken_new[*b]).map(|(_, k)| k).collect();
        // Otherwise exact shape and place, only where both sides have one such pad.
        let mut old_links: Vec<Vec<usize>> = vec![vec![]; old_left.len()];
        let mut new_links: Vec<Vec<usize>> = vec![vec![]; new_left.len()];
        for (a, &oi) in old_left.iter().enumerate() {
            for (b, &k) in new_left.iter().enumerate() {
                let pcb::Kind::Pad(np) = &fp.items[k].kind else { continue };
                if same_pad_geometry(&old_pads[oi].2, np) {
                    old_links[a].push(b);
                    new_links[b].push(a);
                }
            }
        }
        for (b, links) in new_links.iter().enumerate() {
            if links.len() == 1 && old_links[links[0]].len() == 1 {
                let (oi, k) = (old_left[links[0]], new_left[b]);
                if acceptable(oi, k) {
                    pairs.push((oi, k));
                }
            }
        }
        let name = |k: usize| match &fp.items[k].kind { pcb::Kind::Pad(p) => p.name.clone(), _ => String::new() };
        let mut bad: Vec<String> = vec![];
        for i in 0..pairs.len() {
            for j in i + 1..pairs.len() {
                let (oi, k) = pairs[i];
                let (oj, l) = pairs[j];
                let n = name(k);
                if n == name(l) && old_pads[oi].1 != old_pads[oj].1 && !bad.contains(&n) {
                    bad.push(n);
                }
            }
        }
        for (oi, k) in pairs {
            if !bad.contains(&name(k)) {
                carry[k] = Some(old_pads[oi].1);
            }
        }
    }
    for (k, item) in fp.items.iter_mut().enumerate() {
        if let Some(n) = carry[k] {
            item.net = n;
            if let pcb::Kind::Pad(p) = &mut item.kind {
                p.net = n;
            }
        }
    }
}

fn set_param(ps: &mut Vec<Param>, name: &str, value: &str) {
    match ps.iter_mut().find(|p| p.name.eq_ignore_ascii_case(name)) {
        Some(p) => p.value = value.to_string(),
        None => ps.push(Param { name: name.into(), value: value.into() }),
    }
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::json;

    /// Text turned by hand goes with the footprint it was on: automatic placement takes over the
    /// next one's, and a reload of the same one leaves it alone.
    #[test]
    fn another_footprint_forgets_text_placed_by_hand() {
        let mut s = linked();
        let by_hand = |s: &Session| coppercraft_model::part_text::by_hand(&s.project.boards[0].components[0], false);
        s.run("pcb.text.move", json!({"board": 0, "designator": "R1", "rotation": 270, "dx": "3mm"})).unwrap();
        for (footprint, kept) in [("RES-0603", true), ("RES-0805", false)] {
            s.run("pcb.component.set", json!({"board": 0, "designator": "R1", "footprint": footprint})).unwrap();
            assert_eq!(by_hand(&s), kept, "{footprint}");
        }
    }

    fn linked() -> Session {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [0, 0], "designator": "R1"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        s
    }

    fn sch_designators(s: &Session) -> Vec<String> {
        s.project.sheets[0].items.iter().filter_map(|i| if let coppercraft_model::sch::Kind::Component(c) = &i.kind { Some(c.designator.clone()) } else { None }).collect()
    }

    #[test]
    fn a_designator_change_reaches_the_schematic() {
        let mut s = linked();
        let r = s.run("pcb.component.set", json!({"designator": "R1", "new_designator": "R7", "comment": "4k7", "layer": "bottom", "rotation": 450, "x": "1mm", "locked": true})).unwrap();
        assert_eq!(r["schematic_renamed"], 1);
        let c = &s.project.boards[0].components[0];
        assert_eq!(c.designator, "R7");
        assert_eq!(coppercraft_model::param(&c.params, "Comment"), Some("4k7"));
        assert!(c.placement.mirror && c.locked);
        assert_eq!((c.placement.rotation, c.placement.at.x), (90.0, 1_000_000));
        assert_eq!(sch_designators(&s), ["R7"]);
        assert!(s.run("pcb.component.set", json!({"designator": "R1"})).is_err());
        assert!(s.run("pcb.component.set", json!({"designator": "R7", "layer": "inner"})).is_err());
    }

    #[test]
    fn several_parts_take_one_change_and_one_undo() {
        let mut s = linked();
        s.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "designator": "R2", "at": ["5mm", 0]})).unwrap();
        let both = json!(["R1", "R2"]);
        let r = s.run("pcb.component.set", json!({"designators": both, "comment": "4k7", "locked": true})).unwrap();
        assert_eq!(r["components"].as_array().unwrap().len(), 2);
        assert!(s.project.boards[0].components.iter().all(|c| c.locked && coppercraft_model::param(&c.params, "Comment") == Some("4k7")));
        s.run("edit.undo", json!({})).unwrap();
        assert!(s.project.boards[0].components.iter().all(|c| !c.locked), "one undo takes both back");
        for bad in [json!({"designators": both, "x": 0}), json!({"designators": both, "new_designator": "R9"}), json!({"designators": both, "designator": "R1", "locked": true}), json!({"locked": true}), json!({"designators": ["R1", "R77"], "locked": true})] {
            assert!(s.run("pcb.component.set", bad.clone()).is_err(), "{bad}");
        }
        assert!(s.project.boards[0].components.iter().all(|c| !c.locked), "a refused change leaves every part");
    }

    #[test]
    fn a_new_footprint_keeps_the_pad_nets() {
        let mut s = linked();
        let nets = |s: &Session| -> Vec<Option<coppercraft_model::pcb::NetId>> { s.project.boards[0].components[0].footprint.items.iter().filter_map(|i| if let coppercraft_model::pcb::Kind::Pad(p) = &i.kind { Some(p.net.or(i.net)) } else { None }).collect() };
        let before = nets(&s);
        s.run("pcb.component.set", json!({"designator": "R1", "footprint": "RES-0805"})).unwrap();
        assert_eq!(nets(&s), before);
        assert!(s.run("pcb.component.set", json!({"designator": "R1", "footprint": "NOPE"})).is_err());
    }

    #[test]
    fn documents_are_renamed_and_removed() {
        let mut s = linked();
        s.run("pcb.board.set", json!({"board": 0, "name": "Main Board"})).unwrap();
        assert_eq!(s.project.boards[0].name, "Main Board");
        s.run("sch.sheet.remove", json!({"sheet": "main"})).unwrap();
        assert!(s.project.sheets.is_empty());
        assert!(s.run("pcb.board.remove", json!({"board": 3})).is_err());
        s.run("pcb.board.remove", json!({"board": 0})).unwrap();
        assert!(s.project.boards.is_empty());
        s.run("edit.undo", json!({})).unwrap();
        assert_eq!(s.project.boards.len(), 1);
    }
}

#[cfg(test)]
mod reload_tests {
    use super::replace_footprint;
    use coppercraft_model::geom::{mm, pt};
    use coppercraft_model::pcb::{self, Layer};
    use serde_json::json;

    /// The board texts of a resistor reading R1, as layer and position, after `edit` has set them
    /// up and the same footprint has been loaded again.
    fn reloaded(edit: &[(Layer, i64)]) -> Vec<(Layer, i64, String)> {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": [0, 0], "designator": "R1"})).unwrap();
        let mut c = (*s.project.boards[0].components[0]).clone();
        let library = s.library.get("RES-0603").unwrap().footprint.clone();
        let template = c.footprint.items.iter().find(|i| matches!(&i.kind, pcb::Kind::Text(t) if t.text == "R1")).unwrap().clone();
        c.footprint.items.retain(|i| !matches!(i.kind, pcb::Kind::Text(_)));
        for &(layer, x) in edit {
            let mut item = template.clone();
            let pcb::Kind::Text(t) = &mut item.kind else { unreachable!() };
            (t.layer, t.at) = (layer, pt(x, 0));
            c.footprint.items.push(item);
        }
        replace_footprint(&mut c, library);
        let mut out: Vec<_> = c.footprint.items.iter().filter_map(|i| if let pcb::Kind::Text(t) = &i.kind { Some((t.layer, t.at.x, t.text.clone())) } else { None }).collect();
        out.sort_by_key(|t| t.1);
        out
    }

    #[test]
    fn reloading_keeps_every_designator_text_where_it_was() {
        let silk = (Layer::TopOverlay, mm(1.0));
        let drawing = (Layer::Mechanical(13), mm(2.0));
        let want: Vec<_> = [silk, drawing].map(|(l, x)| (l, x, "R1".to_string())).into();
        assert_eq!(reloaded(&[silk, drawing]), want);
        assert_eq!(reloaded(&[drawing, silk]), want);
    }

    #[test]
    fn reloading_leaves_a_hidden_designator_hidden() {
        assert_eq!(reloaded(&[]), vec![]);
        let drawing = (Layer::Mechanical(13), mm(2.0));
        assert_eq!(reloaded(&[drawing]), vec![(drawing.0, drawing.1, "R1".to_string())]);
    }
}
