//! Getting work back after a crash, from the autosave (see `crate::autosave`).

use crate::{Command, Error, Session, params};
use serde::Deserialize;
use serde_json::json;
use std::path::PathBuf;

pub fn all() -> Vec<&'static Command> {
    vec![&PROJECT_RECOVER]
}

cmd!(PROJECT_RECOVER, "project.recover", "Recover Autosave", "Get back unsaved work after a crash: open the autosave of the project at `path` (default: the open project; with none open, what a project that was never saved left behind) with its changes marked unsaved, so the next save keeps them. That save asks first when somebody else changed the files meanwhile, and keeps the sheets and boards they added. After an autosave of an older version, which does not say what the files held, it asks once in any case. Symbols and footprints that were open with unsaved edits open again (`parts`), still unsaved: part.save keeps each. Parts open from another project are closed without saving; `parts_closed` lists them. With `\"discard\": true` the autosave is thrown away instead. `recovery` in the result is another autosave that still waits: run this again for it. One with `older_than_files` lacks what somebody else saved to the files meanwhile: recovering it puts it in place of that work, which stays in the files until a save with `\"overwrite\": true`. `newer` names the files saved since the autosave. After project.save_as the one that waited is still of the old project: give its `path`. An agent attached to the open window is refused while there is unsaved work, unless it adds `\"discard_unsaved\": true`.", edits: false, effect: Replaces,
    example: json!({}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { path: Option<PathBuf>, #[serde(default)] discard: bool }
        let a: A = params("project.recover", v)?;
        let asked = a.path.is_some();
        if let Some(left) = crate::autosave::left_at(s).filter(|_| !asked) {
            let (left, discard) = (left.display(), json!({"path": left, "discard": true}));
            let open = s.path.as_ref().map_or_else(|| "a project that was never saved".into(), |p| p.display().to_string());
            return Err(Error::Refused(format!("the autosave that waits is of {left}, and {open} is open now. {} opens {left} with that work in place of what is open; project.recover {discard} throws it away", crate::autosave::get_back(s))));
        }
        let path = a.path.or_else(|| s.path.clone());
        let found = crate::autosave::pending_dir(s, path.as_deref());
        if a.discard {
            let older = match (&path, &found) {
                (Some(p), Some(dir)) => crate::autosave::throw_away(s, p, dir),
                (Some(p), None) => {
                    crate::autosave::discard(s, p);
                    None
                }
                (None, Some(dir)) => {
                    crate::autosave::remove_abandoned(s, dir);
                    None
                }
                (None, None) => None,
            };
            let mut out = json!({"discarded": true});
            if let Some(older) = older {
                out["recovery"] = json!(older);
            }
            return Ok(out);
        }
        let what = path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "the unsaved project".into());
        let Some(dir) = found else { return Err(Error::Refused(format!("there is no autosave for {what}; nothing to recover"))) };
        let project = dir.join("autosave.ccprj");
        let real = |p: &PathBuf| p.canonicalize().unwrap_or_else(|_| p.clone());
        let other = path.is_none() || (asked && s.path.as_ref().map(real) != path.as_ref().map(real));
        // Parts outlive a save of the project: an autosaved project older than its files stays out of their way.
        let parts_only = path.as_ref().is_some_and(|p| crate::autosave::parts_only(s, p, &dir));
        let left = path.as_ref().filter(|_| parts_only).and_then(|p| crate::autosave::stale(p, &dir));
        let whole = project.exists() && !parts_only;
        // Before the autosave becomes this session's own.
        let newer = path.as_ref().filter(|_| whole).map_or_else(Vec::new, |p| crate::autosave::newer_files(p, &dir));
        let mut closed = vec![];
        if whole {
            closed = recover(s, &project, path.clone(), other)?;
        } else if let Some(p) = path.as_ref().filter(|_| other) {
            // Only parts were autosaved: they go on top of the project as it was saved.
            let opened = s.run_within("project.open", json!({"path": p}))?;
            closed = opened["parts_closed"].as_array().into_iter().flatten().filter_map(|id| Some(id.as_str()?.to_string())).collect();
        }
        let parts = crate::autosave::restore_parts(s, &dir);
        let mut older = None;
        if let Some(p) = &path {
            older = crate::autosave::recovered(s, p, &dir, left).map_err(Error::Refused)?;
        } else {
            s.waiting = None;
            // The work is this session's now: kept in its own autosave, and offered to no other.
            crate::autosave::write(s).map_err(Error::Refused)?;
            crate::autosave::remove_abandoned(s, &dir);
        }
        let mut out = json!({"recovered": if whole { project } else { dir }, "parts": parts});
        if !newer.is_empty() {
            out["newer"] = json!(newer);
        }
        if let Some(older) = older {
            out["recovery"] = json!(older);
        }
        if !closed.is_empty() {
            out["parts_closed"] = json!(closed);
        }
        Ok(out)
    });

/// Open the autosaved project over the session's. `other`: it is another project than the open
/// one, whose parts are closed; returns their ids.
fn recover(s: &mut Session, autosave: &std::path::Path, path: Option<PathBuf>, other: bool) -> crate::Result<Vec<String>> {
    let p = coppercraft_model::file::open(autosave).map_err(|e| Error::Refused(format!("the autosave {} cannot be read ({e}); discard it with {{\"discard\": true}}", autosave.display())))?;
    let (saved, unreadable) = if s.tracks_document_saves() {
        match path.as_deref() {
            Some(file) => match coppercraft_model::file::open(file) {
                Ok(mut p) => {
                    coppercraft_connect::variants::load(&mut p);
                    (Some(p), false)
                }
                Err(_) => (None, true),
            },
            None => (None, false),
        }
    } else {
        (None, false)
    };
    let closed = if other { super::close_parts(s) } else { vec![] };
    let known = path.as_deref().zip(autosave.parent()).and_then(|(file, dir)| crate::autosave::known(&p, file, dir));
    s.replace(p, path);
    if let Some((known, seen)) = known {
        s.knew(known, seen);
    }
    s.restore_document_baseline(saved.as_ref());
    s.set_document_baseline_unreadable(unreadable);
    s.dirty = true;
    s.edits += 1;
    Ok(closed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovered_changes_are_compared_to_the_saved_file() {
        let dir = std::env::temp_dir().join(format!("cc-recovery-markers-{}", std::process::id()));
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Other"})).unwrap();
        let saved = coppercraft_model::file::save(&s.project, &dir.join("saved/project.ccprj")).unwrap();
        s.run("sch.place.text", json!({"sheet": 1, "at": [0, 0], "text": "Unsaved"})).unwrap();
        let autosave = coppercraft_model::file::save(&s.project, &dir.join("scratch/autosave.ccprj")).unwrap();

        let mut reopened = crate::session();
        reopened.track_document_saves();
        recover(&mut reopened, &autosave, Some(saved), true).unwrap();
        assert!(reopened.dirty);
        assert_eq!(reopened.document_changes().sheets, [false, true]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
