//! The library editor's Tools menu on whole parts: rename, copy and remove a library part. Like
//! footprint.rename and footprint.delete, the library file is written at once; undo brings back
//! the project, not the file.

use super::footprint::{few, is_footprint, read, reload, write};
use super::{choosefp, part};
use crate::{Command, Error, Result, Session, params};
use coppercraft_model::sch;
use coppercraft_parts::Part;
use serde::Deserialize;
use serde_json::json;
use std::path::PathBuf;

pub fn all() -> Vec<&'static Command> {
    vec![&PART_RENAME, &PART_COPY, &PART_DELETE]
}

/// The library file part `id` is kept in and its id as written there; None when it is only open.
fn home(s: &Session, id: &str) -> Result<Option<(String, PathBuf)>> {
    if is_footprint(id) {
        return Err(Error::Refused(format!("`{id}` is a footprint open on its own, not a part; use footprint.rename or footprint.delete")));
    }
    let open = s.editing.iter().find(|p| p.id.eq_ignore_ascii_case(id)).map(|p| p.id.clone());
    let kept = s.library.get(id).map(|p| p.id.clone());
    let id = open.clone().or(kept.clone()).ok_or_else(|| Error::Refused(format!("no part `{id}` in the library (try library.search)")))?;
    let file = s.part_files.get(&id).cloned().or_else(|| s.pinned.get(&id).map(|(_, f)| f.clone())).or_else(|| s.project_parts.contains(&id).then(|| s.project_lib_path()).flatten());
    match file {
        // The project's own record of a built-in part it uses is that built-in part.
        Some(f) if read(&f)?.parts.iter().any(|p| p.id == id && (s.pinned.contains_key(&id) || !coppercraft_parts::starter().contains(p))) => Ok(Some((id, f))),
        _ if open.is_some() => Ok(None),
        _ if s.project_parts.contains(&id) => Err(Error::Refused("save the project first (project.save {\"path\": \"design.ccprj\"}); its parts are kept in <project>.cclib beside it".into())),
        _ => Err(Error::Refused(format!("{id} is built in and cannot change; part.copy makes a copy that can"))),
    }
}

/// Take a project part out of the loaded library, not a built-in one of the same name.
fn forget(s: &mut Session, id: &str) {
    let (base, mut i) = (s.library.base, 0);
    s.library.parts.retain(|p| {
        i += 1;
        i <= base || p.id != id
    });
}

fn check_free(s: &Session, id: &str) -> Result<()> {
    if id.is_empty() || id.contains(['/', '\\', '"']) || is_footprint(id) {
        return Err(Error::Refused("give the part a name without slashes or quotes (or a `footprint:` in front), such as \"MY-SENSOR\"".into()));
    }
    if s.library.get(id).is_some() || s.editing.iter().any(|p| p.id.eq_ignore_ascii_case(id)) {
        return Err(Error::Refused(format!("a part `{id}` already exists; choose another name")));
    }
    Ok(())
}

/// The designators placed from part `id`, or given its footprint, each once.
fn placed(s: &Session, id: &str) -> Vec<String> {
    let mut v: Vec<String> = s.project.sch_components().filter(|(_, c)| c.lib_ref.eq_ignore_ascii_case(id) || choosefp::chosen_id(c).is_some_and(|f| f.eq_ignore_ascii_case(id))).map(|(_, c)| c.designator.clone()).collect();
    v.sort();
    v.dedup();
    v
}

cmd!(PART_RENAME, "part.rename", "Rename Component", "Rename a part to `to`, in its library and in the editor if it is open. The components placed from it on the schematic follow (`placed`), so they stay linked. Edits not saved yet stay unsaved. The library file is written at once, so undo does not rename it back: rename it again. Built-in parts cannot be renamed; copy one with part.copy.", edits: true,
    example: json!({"part": "RES-0603-WIDE", "to": "RES-0603-HAND"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, to: String }
        let a: A = params("part.rename", v)?;
        let kept = home(s, a.part.trim())?;
        let to = a.to.trim().to_string();
        let old = match &kept {
            Some((id, _)) => id.clone(),
            None => part::open_part(s, a.part.trim())?.id.clone(),
        };
        // Only the case may change on the same name.
        if to == old || !to.eq_ignore_ascii_case(&old) { check_free(s, &to)? }
        if let Some((_, path)) = &kept {
            super::libs::pinned_write_destination(s, path)?;
            let mut c = read(path)?;
            if c.parts.iter().any(|p| p.id != old && p.id.eq_ignore_ascii_case(&to)) {
                return Err(Error::Refused(format!("{} already has a part `{to}`; choose another name", path.display())));
            }
            let mut changed: Vec<Part> = vec![];
            for p in c.parts.iter_mut().filter(|p| p.id == old) {
                p.id = to.clone();
                changed.push(p.clone());
            }
            let moved = write(s, path, &mut c)?;
            if let Some(i) = s.project_parts.iter().position(|p| *p == old) {
                s.project_parts[i] = to.clone();
                forget(s, &old);
            }
            reload(s, path, &changed);
            s.follow_models(moved);
        }
        if let Some(p) = s.editing.iter_mut().find(|p| p.id == old) {
            p.id = to.clone();
            s.update_saved_part(&old, |p| p.id = to.clone());
        }
        if let Some(f) = s.part_files.remove(&old) { s.part_files.insert(to.clone(), f); }
        if let Some(from) = s.copied_from.remove(&old) { s.copied_from.insert(to.clone(), from); }
        let follows = placed(s, &old);
        for sheet in &mut s.project.sheets {
            // Look first: a sheet with none of them is left as it is.
            if !sheet.items.iter().any(|i| matches!(&i.kind, sch::Kind::Component(c) if follows.contains(&c.designator))) { continue }
            for item in &mut sheet.items {
                if let sch::Kind::Component(c) = &mut item.kind { choosefp::rename_part(c, &old, &to); }
            }
        }
        Ok(json!({"part": to, "was": old, "placed": follows, "path": kept.map(|k| k.1)}))
    });

cmd!(PART_COPY, "part.copy", "Copy Component", "Open a copy of a part under a new name (`to`, or the part's name with _1 after it), with any edits not saved yet. Nothing is written until part.save, which puts the copy in the same library (a built-in part's copy goes to the project's own). The copy has no manufacturer part number and is unverified, as two parts with one number would be the same component: set its own with part.set.", edits: true,
    example: json!({"part": "RES-0603", "to": "RES-0603-WIDE"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, to: Option<String> }
        let a: A = params("part.copy", v)?;
        let id = a.part.trim();
        if is_footprint(id) {
            return Err(Error::Refused(format!("`{id}` is a footprint open on its own, not a part; footprint.open with `as` copies a footprint")));
        }
        let from = s.editing.iter().find(|p| p.id.eq_ignore_ascii_case(id)).or_else(|| s.library.get(id)).cloned()
            .ok_or_else(|| Error::Refused(format!("no part `{id}` in the library (try library.search)")))?;
        let to = match a.to.as_deref().map(str::trim) {
            Some(to) => { check_free(s, to)?; to.to_string() }
            None => {
                let base = from.id.replace(['/', '\\', '"'], "-");
                (1..).map(|n| format!("{base}_{n}")).find(|n| check_free(s, n).is_ok()).unwrap_or_default()
            }
        };
        if let Some(file) = s.part_files.get(&from.id).cloned().or_else(|| s.pinned.get(&from.id).map(|(_, f)| f.clone())) {
            s.record_part_file(&to, &file);
        }
        let mpn = from.mpn.clone();
        let copy = Part { id: to, mpn: String::new(), verified: None, checked_against: String::new(), ..from.clone() };
        let mut out = part::summary(&copy);
        out["copy_of"] = json!(from.id);
        if !mpn.is_empty() {
            out["note"] = json!(format!("{} is not saved yet and has no manufacturer part number ({} has {mpn})", copy.id, from.id));
        }
        s.editing.push(copy);
        Ok(out)
    });

cmd!(PART_DELETE, "part.delete", "Remove Component", "Remove a part from its library and close it in the editor, dropping edits not saved. Refused, naming them, while components on the schematic are placed from it: delete those or change them to another part first. Its footprint stays in the library (footprint.delete removes that). The library file is written at once and undo does not bring the part back. Built-in parts cannot be removed.", edits: true,
    example: json!({"part": "RES-0603-WIDE"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String }
        let a: A = params("part.delete", v)?;
        let kept = home(s, a.part.trim())?;
        let id = match &kept {
            Some((id, _)) => id.clone(),
            None => part::open_part(s, a.part.trim())?.id.clone(),
        };
        let users = placed(s, &id);
        if !users.is_empty() {
            return Err(Error::Refused(format!("{id} is used by {} on the schematic: delete {} or change {} to another part first (sch.component.replace)", few(&users), if users.len() == 1 { "it" } else { "them" }, if users.len() == 1 { "it" } else { "them" })));
        }
        if let Some((_, path)) = &kept {
            super::libs::pinned_write_destination(s, path)?;
            let mut c = read(path)?;
            let gone: Vec<Part> = c.parts.iter().filter(|p| p.id == id).cloned().collect();
            c.parts.retain(|p| p.id != id);
            // The footprint stays, as one no part links to; a built-in one is always there anyway.
            for f in gone.into_iter().map(|p| p.footprint).filter(|f| !f.name.is_empty()) {
                if !c.all_footprints().any(|g| g.name.eq_ignore_ascii_case(&f.name)) && !coppercraft_parts::starter().iter().any(|p| p.footprint == f) { c.footprints.push(f) }
            }
            let moved = write(s, path, &mut c)?;
            if s.project_parts.contains(&id) {
                s.project_parts.retain(|p| *p != id);
                forget(s, &id);
            }
            reload(s, path, &[]);
            s.follow_models(moved);
        }
        s.editing.retain(|p| p.id != id);
        s.part_files.remove(&id);
        s.copied_from.remove(&id);
        Ok(json!({"removed": id, "path": kept.map(|k| k.1)}))
    });

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_of_a_part_with_a_slashed_id_gets_a_free_name() {
        let mut s = crate::session();
        s.library.parts.push(Part { id: "CAP/ELEC".into(), ..Default::default() });
        s.run("part.new", json!({"id": "CAP-ELEC_1"})).unwrap();
        let out = s.run("part.copy", json!({"part": "CAP/ELEC"})).unwrap();
        assert_eq!(out["part"], "CAP-ELEC_2");
        assert_eq!(s.editing.iter().filter(|p| p.id == "CAP-ELEC_1").count(), 1);
        assert_eq!(s.editing.iter().filter(|p| p.id == "CAP-ELEC_2").count(), 1);
    }
}
