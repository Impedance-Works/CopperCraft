//! Saving an imported design back into its own KiCad files. Only `project.save_kicad` does it:
//! Save and the autosave write CopperCraft's files and nothing else.

use crate::{Command, Error, Result, Session, params};
use coppercraft_kicad::save::{Extra, Options, Saved, Taken, grouped, native_rules, save_over_with_options, settings_of};
use coppercraft_model::KicadLink;
use coppercraft_model::altium_link::{KICAD_BACKUPS, fingerprint};
use coppercraft_model::pcb::Board;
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

/// The name of the board file the KiCad project at `source` has.
fn board_file(source: &Path) -> String {
    source.with_extension("kicad_pcb").file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// A refusal naming the board that the project has instead of the one imported from `source`.
fn replacement_refusal(s: &Session, source: &Path, board_file: &str) -> Error {
    let here: Vec<String> = s.project.boards.iter().map(|b| if b.name.trim().is_empty() { b.file.clone() } else { format!("{} ({})", b.name, b.file) }).collect();
    let here = if here.is_empty() { "no board".to_string() } else { here.join(", ") };
    Error::Refused(format!(
        "nothing was written: the board imported from {} ({board_file}) is no longer in this project (it was removed or replaced; the project has {here}); saving would write another board over the original KiCad files, which still hold the imported board; import the project again (project.import_kicad) and make your changes in that, or keep this design as new KiCad files (export.kicad)",
        source.display()
    ))
}

/// Whether `board` has objects that came from the KiCad board file `board_file`.
fn from_kicad_board(board: &Board, board_file: &str) -> bool {
    let from = |o: Option<&coppercraft_model::Origin>| {
        o.is_some_and(|o| {
            let name = o.file.rsplit(['/', '\\']).next().unwrap_or(&o.file);
            o.is_kicad() && name.eq_ignore_ascii_case(board_file)
        })
    };
    board.items.iter().any(|i| from(i.origin.as_ref())) || board.components.iter().any(|c| from(c.origin.as_ref()))
}

/// The index of the board that came from the KiCad project at `source`, if it is still here.
fn imported_board(s: &Session, link: &KicadLink, source: &Path) -> Result<Option<usize>> {
    let board_file = board_file(source);
    let had_board = link.board.is_some() || link.files.keys().any(|f| f.to_ascii_lowercase().ends_with(".kicad_pcb")) || source.with_extension("kicad_pcb").is_file();
    if let Some(id) = link.board {
        if let Some(at) = s.project.boards.iter().position(|b| b.id == id) {
            return Ok(Some(at));
        }
        return if s.project.boards.is_empty() { Ok(None) } else { Err(replacement_refusal(s, source, &board_file)) };
    }
    if !had_board {
        return Ok(None);
    }
    let from_origins: Vec<usize> = s.project.boards.iter().enumerate().filter(|(_, b)| from_kicad_board(b, &board_file)).map(|(at, _)| at).collect();
    match from_origins[..] {
        [at] => return Ok(Some(at)),
        [] => {}
        _ => return Err(Error::Refused(format!("nothing was written: more than one board here has objects from {} ({board_file}); import the project again (project.import_kicad) and make your changes in that, or keep this design as new KiCad files (export.kicad)", source.display()))),
    }
    let stem = source.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ccpcb = format!("{stem}.ccpcb");
    let named: Vec<usize> = s.project.boards.iter().enumerate().filter(|(_, b)| {
        let name = b.file.rsplit(['/', '\\']).next().unwrap_or(&b.file);
        name.eq_ignore_ascii_case(&ccpcb)
    }).map(|(at, _)| at).collect();
    match named[..] {
        [] if s.project.boards.is_empty() => Ok(None),
        [] => Err(replacement_refusal(s, source, &board_file)),
        _ => Err(Error::Refused(format!("nothing was written: this project was saved before it recorded which board came from {} ({board_file}), and the board with file {ccpcb} has no KiCad origin to show it is the one imported (it may have been removed or replaced); saving would write another board over the original KiCad files, which still hold the imported board; import the project again (project.import_kicad) and make your changes in that, or keep this design as new KiCad files (export.kicad)", source.display()))),
    }
}

/// What goes into the settings file beside `source`, the lines that say what was kept, and the
/// warnings for rules that failed, were invalid, or conflict. `imported` is the board from the
/// KiCad files, when it is still here; settings of other boards are not merged into the original.
fn settings(link: &KicadLink, source: &Path, imported: Option<&Board>) -> Result<(String, Option<Vec<u8>>, Taken)> {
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
    let board = board_file(source);
    let mut taken = if let Some(b) = imported {
        extra.take_for_save(b, &board, || {
            native_rules(source)
                .map(|rules| rules.into_iter().next().unwrap_or_default())
                .map_err(|e| format!("nothing was written: the KiCad files could not be read to keep unused settings in {name} ({e}); import the project again (project.import_kicad) and save"))
        }).map_err(Error::Refused)?
    } else {
        Taken::default()
    };
    warnings.append(&mut taken.warnings);
    taken.warnings = warnings;
    Ok((name, extra.bytes(), taken))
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

fn save(s: &mut Session, given: Option<PathBuf>, even_if_open: bool) -> Result<Value> {
    let Some(link) = s.project.kicad.clone() else {
        return Err(Error::Refused("this design was not imported from KiCad, so it has no KiCad files to save into; export.kicad writes new ones".into()));
    };
    s.told = None;
    let moved = given.is_some();
    let source = target(s, &link, given)?;
    let store = s.altium_originals.as_ref().ok_or_else(|| Error::Refused("nothing was written: there is no folder here to keep a backup of the KiCad files in".into()))?.join(KICAD_BACKUPS);
    let imported = imported_board(s, &link, &source)?;
    if let Some(at) = imported && at != 0 {
        let first = s.project.boards.first().map(|b| b.name.clone()).unwrap_or_default();
        return Err(Error::Refused(format!("nothing was written: the board imported from {} is board {at} here, not board 0 ({first}), so the save would pair the wrong board with the KiCad original; import the project again (project.import_kicad) and make your changes in that, or keep this design as new KiCad files (export.kicad)", source.display())));
    }
    let board = imported.and_then(|at| s.project.boards.get(at).map(|b| &**b));
    let (name, text, taken) = settings(&link, &source, board)?;
    let print = text.as_deref().map(fingerprint);
    let options = Options { sidecar: Some((name.as_str(), link.settings.as_deref())), even_if_open, kept: &s.kicad_removed };
    let mut over = save_over_with_options(&s.project, &source, &link.files, &store, &[(name.clone(), text)], &options).map_err(Error::Refused)?;
    for (file, nodes) in std::mem::take(&mut over.saved.removed_nodes) {
        s.kicad_removed.entry(file).or_default().extend(nodes);
    }
    let ours = s.path.as_deref().is_some_and(|p| p.extension().is_some_and(|e| e == "ccprj"));
    // What the settings file beside the KiCad files holds is saved.
    over.saved.unwritten.retain(|u| !taken.objects.contains(&u.object));
    let unwritten = !over.saved.unwritten.is_empty();
    let new = std::mem::take(&mut over.saved.written);
    let mut out = answer(over.saved, &over.backup, &over.files, &over.removed, taken.held);
    let mut now = if moved { link.moved_to(&source) } else { link.clone() };
    let mut warnings = taken.warnings;
    let mut read_back = true;
    if !over.files.is_empty() || !over.removed.is_empty() {
        now.settings = print;
        match coppercraft_kicad::project::import_project(&source) {
            Ok(imp) => {
                (now.files, now.written) = (imp.read, true);
                let steps = s.undo.iter_mut().chain(&mut s.redo).map(|step| &mut step.1);
                steps.chain([&mut s.project]).for_each(|p| new.tell(p));
                s.told = Some(std::sync::Arc::new(move |p| new.tell(p)));
            }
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

cmd!(PROJECT_SAVE_KICAD, "project.save_kicad", "Save to KiCad Files", "Write the design back into the KiCad 10 project it was imported from (project.import_kicad), over those files; Save (project.save) never does this. Only the files that change are written, all of them or none, and what was not edited keeps its text. The files as they were are copied first to a folder outside the project, named in `backup`. Refused, with nothing written, when the KiCad files or the `.ccset` file beside them changed since they were read, when the board imported from them is no longer in the project (so a replacement board cannot overwrite the original), or when a net would change. It is also refused, naming them, when KiCad has a file it would write open (a `~<file>.lck` file is beside it); give `even_if_open: true` to write it anyway. Boards added beside the imported one, with their settings, are listed in `unwritten` and leave the project with unsaved changes. `written` lists the files written, `removed` the files taken away (such as a `.ccset` file left with nothing to hold), `unwritten` what of the design is in none of these files, `unwritten_by_kind` those grouped by kind with the most frequent first, `taken_out` what was deleted here and so from the board, and `settings` what was kept in the `.ccset` file because KiCad has no place for it. A project opened from its .ccprj is saved too, so that it knows what the KiCad files now hold. `source` is the .kicad_pro, needed when the design's project does not say where that is (it is not in the project's folder).", edits: false, effect: Files,
    example: json!({}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] source: Option<PathBuf>, #[serde(default)] even_if_open: bool }
        let a: A = params("project.save_kicad", v)?;
        save(s, a.source, a.even_if_open)
    });

#[cfg(test)]
#[path = "save_kicad_tests.rs"]
mod tests;
