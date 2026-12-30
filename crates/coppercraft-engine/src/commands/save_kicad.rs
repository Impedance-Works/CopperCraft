//! Saving an imported design back into its own KiCad files. Only `project.save_kicad` does it:
//! Save and the autosave write CopperCraft's files and nothing else.

use crate::{Command, Error, Result, Session, params};
use coppercraft_kicad::save::{Extra, Saved, grouped, native_rules, save_over_with_sidecar, settings_of};
use coppercraft_model::KicadLink;
use coppercraft_model::altium_link::{KICAD_BACKUPS, fingerprint};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub fn all() -> Vec<&'static Command> {
    vec![&PROJECT_SAVE_KICAD]
}

/// The fingerprint of the settings file at `path`, when there is one.
pub(super) fn settings_print(path: &Path) -> std::io::Result<Option<String>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(fingerprint(&bytes))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// The KiCad project file to write into: the one given, else the one the link names.
fn target(s: &Session, link: &KicadLink, given: Option<PathBuf>) -> Result<PathBuf> {
    let name = link.path.file_name().unwrap_or_default();
    let path = match given {
        Some(p) => {
            let p = super::kicad::from_project(s.path.as_deref(), &p);
            if p.is_dir() { p.join(name) } else { p }
        }
        // Only a name is known, and another project of that name may be beside this one.
        None if link.elsewhere => return Err(Error::Refused(format!("nothing was written: the project does not say where {} is on this computer; give its path as `source`", name.to_string_lossy()))),
        None => link.path.clone(),
    };
    if !path.is_file() {
        return Err(Error::Refused(format!("nothing was written: there is no {}; give the KiCad project this design was imported from as `source`", path.display())));
    }
    Ok(path)
}

/// What goes into the settings file beside `source`, the lines that say what was kept, and the
/// warnings for rules that failed, were invalid, or conflict.
fn settings(s: &Session, link: &KicadLink, source: &Path) -> Result<(String, Option<Vec<u8>>, Vec<String>, Vec<String>)> {
    let path = settings_of(source);
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let now = settings_print(&path).map_err(|e| Error::Refused(format!(
        "nothing was written: the KiCad settings file {name} could not be read ({e}); check that it is a readable file and not a folder, or import the project again (project.import_kicad) and save"
    )))?;
    if now != link.settings {
        let what = match (&link.settings, &now) {
            (Some(_), None) => "was deleted",
            (None, Some(_)) => "was added",
            _ => "was changed",
        };
        return Err(Error::Refused(format!("nothing was written: {name} {what} since it was read, so the save would lose what is new in it; import the project again (project.import_kicad) and make your changes in that, or keep this design as new KiCad files (export.kicad)")));
    }
    let mut extra = Extra::read(&path).map_err(Error::Refused)?;
    let mut warnings = extra.warnings.clone();
    let board = source.with_extension("kicad_pcb").file_name().unwrap_or_default().to_string_lossy().into_owned();
    let (held, more) = if let Some(b) = s.project.boards.first() {
        let taken = extra.take_for_save(b, &board, || {
            native_rules(source)
                .map(|rules| rules.into_iter().next().unwrap_or_default())
                .map_err(|e| format!("nothing was written: the KiCad files could not be read to keep unused settings in {name} ({e}); import the project again (project.import_kicad) and save"))
        }).map_err(Error::Refused)?;
        (taken.held, taken.warnings)
    } else {
        (Vec::new(), Vec::new())
    };
    warnings.extend(more);
    Ok((name, extra.bytes(), held, warnings))
}

fn answer(saved: Saved, backup: &Path, written: &[PathBuf], removed: &[PathBuf], held: Vec<String>) -> Value {
    let name = |p: &PathBuf| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let unwritten: Vec<Value> = saved.unwritten.iter().map(|u| json!({"file": u.file, "kind": u.kind, "object": u.object, "what": u.what})).collect();
    let by_kind: Vec<Value> = grouped(&saved.unwritten)
        .into_iter()
        .map(|g| json!({"kind": g.kind, "count": g.count, "files": g.files, "examples": g.examples}))
        .collect();
    json!({
        "written": written.iter().map(name).collect::<Vec<_>>(),
        "removed": removed.iter().map(name).collect::<Vec<_>>(),
        "backup": Some(backup).filter(|b| !b.as_os_str().is_empty()),
        "settings": held,
        "unwritten": unwritten,
        "unwritten_by_kind": by_kind,
        "taken_out": saved.taken_out,
        "warnings": saved.warnings,
    })
}

fn save(s: &mut Session, given: Option<PathBuf>) -> Result<Value> {
    let Some(link) = s.project.kicad.clone() else {
        return Err(Error::Refused("this design was not imported from KiCad, so it has no KiCad files to save into; export.kicad writes new ones".into()));
    };
    let moved = given.is_some();
    let source = target(s, &link, given)?;
    let store = s.altium_originals.as_ref().ok_or_else(|| Error::Refused("nothing was written: there is no folder here to keep a backup of the KiCad files in".into()))?.join(KICAD_BACKUPS);
    let (name, text, held, setting_warnings) = settings(s, &link, &source)?;
    let print = text.as_deref().map(fingerprint);
    let over = save_over_with_sidecar(&s.project, &source, &link.files, &store, &[(name.clone(), text)], Some((name.as_str(), link.settings.as_deref()))).map_err(Error::Refused)?;
    let ours = s.path.as_deref().is_some_and(|p| p.extension().is_some_and(|e| e == "ccprj"));
    let unwritten = !over.saved.unwritten.is_empty();
    let mut out = answer(over.saved, &over.backup, &over.files, &over.removed, held);
    let mut now = if moved { link.moved_to(&source) } else { link.clone() };
    let mut warnings = setting_warnings;
    let mut read_back = true;
    if !over.files.is_empty() || !over.removed.is_empty() {
        now.settings = print;
        match coppercraft_kicad::project::import_project(&source) {
            Ok(imp) => now.files = imp.read,
            Err(e) => {
                read_back = false;
                warnings.push(format!("the KiCad files were written but could not be read back ({e}): import the project again before the next save"));
            }
        }
    }
    if now != link {
        s.project.kicad = Some(now);
        s.dirty = true;
        // Without this a project opened again would take what was just written for work done in KiCad.
        if ours && let Err(e) = s.run("project.save", json!({})) {
            warnings.push(format!("the KiCad files were written, but this project was not saved ({e}): save it, or it will not know what they hold now"));
        }
    }
    // Without a .ccprj the KiCad files are all there is, so the project is saved when they hold it all.
    if !ours && read_back && !unwritten {
        s.dirty = false;
    }
    if let Some(all) = out["warnings"].as_array_mut() {
        all.extend(warnings.into_iter().map(Value::String));
    }
    Ok(out)
}

cmd!(PROJECT_SAVE_KICAD, "project.save_kicad", "Save to KiCad Files", "Write the design back into the KiCad 10 project it was imported from (project.import_kicad), over those files; Save (project.save) never does this. Only the files that change are written, all of them or none, and what was not edited keeps its text. The files as they were are copied first to a folder outside the project, named in `backup`. Refused, with nothing written, when the KiCad files or the `.ccset` file beside them changed since they were read, or when a net would change. `written` lists the files written, `removed` the files taken away (such as a `.ccset` file left with nothing to hold), `unwritten` what of the design KiCad's files do not say, `unwritten_by_kind` those grouped by kind with the most frequent first, `taken_out` what was deleted here and so from the board, and `settings` what was kept in the `.ccset` file because KiCad has no place for it. A project opened from its .ccprj is saved too, so that it knows what the KiCad files now hold. `source` is the .kicad_pro, needed when the design's project does not say where that is (it is not in the project's folder).", edits: false, effect: Files,
    example: json!({}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] source: Option<PathBuf> }
        let a: A = params("project.save_kicad", v)?;
        save(s, a.source)
    });

#[cfg(test)]
#[path = "save_kicad_tests.rs"]
mod tests;
