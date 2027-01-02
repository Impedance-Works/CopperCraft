//! Import an Altium project or document into a new native project, and write it back.

use super::altium_reload::OVER_ORIGINALS;
use crate::altium_kept::{self, Start};
use crate::{Command, Error, Session, params};
use coppercraft_model::AltiumLink;
use coppercraft_model::altium_link::ALTIUM_BACKUPS;
use serde::Deserialize;
use serde_json::json;

pub fn all() -> Vec<&'static Command> {
    vec![&PROJECT_IMPORT_ALTIUM, &EXPORT_ALTIUM, &LIB_EXPORT_ALTIUM]
}

cmd!(PROJECT_IMPORT_ALTIUM, "project.import_altium", "Import Altium Project", "Replace the open project with an Altium design: a .PrjPcb (all its schematics and boards, parameters and variants) or a single .SchDoc or .PcbDoc. Components, footprints with their parameters, pads, copper, polygons (kept as pours with their stored fill), text, nets, classes and rules come across; every object records the Altium file, stream and record it came from. The project's own library is filled from the parts placed on the sheets and board (their symbols and footprints); a part the library already has is left as it is. Internal planes have no stored fill, so they are filled here from the plane rules, keeping every copper neck as Altium does. Save it with project.save. Parts open in the editor are closed without saving; `parts_closed` lists them. `warnings` lists anything not imported (a board outline corner whose value cannot be read is left out, named with its value), parts it could not pair with a footprint and add to the library, and each imported Altium net with a power port and a port (or the sheet entry made from it) on one sheet that the board puts on more than one net, where Altium kept it apart: rename the power port on that sheet, or remove the port (one line over five); `info` lists notes that need no action, including such nets no board pad can tell, or no board. An agent attached to the open window is refused while there is unsaved work, unless it adds `\"discard_unsaved\": true`.", edits: false, effect: Replaces,
    example: json!({"path": "/path/to/design.PrjPcb"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { path: std::path::PathBuf }
        let a: A = params("project.import_altium", v)?;
        let imp = coppercraft_altium_import::import(&a.path).map_err(|e| Error::Refused(e.to_string()))?;
        // The project library is filled from the placed parts before anything else uses it.
        let parts = coppercraft_altium_import::library::from_project(&imp.project);
        let mut out = super::imported::show(s, imp.project, &imp.warnings, &imp.info);
        for p in parts {
            if s.library.get(&p.id).is_none() {
                s.add_project_part(p);
            }
        }
        if let (Some(w), Some(warnings)) = (super::altium_reload::keep_imported(s), out["warnings"].as_array_mut()) {
            warnings.push(json!(w));
        }
        // Parts whose symbols and footprints could not be paired still need a library of their own.
        let missing: std::collections::BTreeSet<&str> = s.project.sch_components().map(|(_, c)| c.lib_ref.as_str()).filter(|r| !r.is_empty() && s.library.get(r).is_none()).collect();
        if !missing.is_empty()
            && let Some(warnings) = out["warnings"].as_array_mut()
        {
            let named = missing.iter().take(10).copied().collect::<Vec<_>>().join(", ");
            let more = if missing.len() > 10 { ", ..." } else { "" };
            warnings.push(json!(format!("{} parts on the sheets are still not in the library ({named}{more}), so Design > Update PCB Document (pcb.update_from_schematic) cannot use them: add the library that has their footprints, or save the project (project.save) and run library.import.altium {}", missing.len(), json!({"files": a.path}))));
        }
        Ok(out)
    });

/// Remember what the export that wrote `files` into `dir` gave to Altium, for project.reload_altium.
/// When that is not possible, what to say.
fn remember_export(s: &crate::Session, dir: &std::path::Path, files: &[String]) -> Option<String> {
    let (link, store) = (s.project.altium.as_ref()?, s.altium_originals.as_deref()?);
    let own = link.path.file_name()?.to_string_lossy();
    let main = files.iter().find(|f| **f == *own).or_else(|| files.iter().find(|f| f.to_lowercase().ends_with(".prjpcb")))?;
    // Closed without a save, the design is what its file has now.
    let saved = s.path.as_ref().filter(|_| s.dirty).map(|p| coppercraft_model::file::open(p).unwrap_or_default());
    let e = crate::altium_exports::remember(&s.project, &crate::altium_exports::holder(s), saved.as_ref(), link, store, &dir.join(main)).err()?;
    Some(format!("what is new in these files could not be remembered ({e}): an object made here and then moved in Altium will be there twice when the files are loaded again"))
}

cmd!(EXPORT_ALTIUM, "export.altium", "Altium Project", "Write the design back as Altium files into the folder `dir`, starting from the Altium originals it was imported from (`source`, default the file given to project.import_altium, which the saved project remembers with a hash of each file and keeps a compressed copy of in altium-originals, with the Output Jobs, libraries and other files the project lists, so it works without them and on another computer too; generated outputs are not copied: `started_from` in the result says which was used: \"originals\", \"copy\" or \"new files\". A copy that is damaged is refused, never replaced by new files. With neither the originals nor a copy, the export is refused too: say where they are with project.find_altium, or pass `new_files`. Refused when those files have changed since: project.altium_changes lists what changed, and project.reload_altium takes it in, or `from_copy`: true writes into another folder from the copy, without what was changed in Altium; a `source` that was moved is remembered in its new place; `new_files`: true writes new files without them, with the Output Jobs, libraries and other files the project lists from its copies). Also refused, naming the files, when `dir` holds Altium files of this design, or other files its project lists such as Output Jobs and libraries, that are neither as they were imported nor as an export wrote them, as work done on them in Altium would be lost: `overwrite`: true writes over them all the same, after copying what it replaces, but for files still as an export wrote them, into a new backup folder, named by `backup` in the result. Nothing is ever written into the folders the originals and their documents are in, with a copy of them as `source` neither. Only what was edited changes: an untouched board comes back byte for byte, a moved track changes only that track's record. Written back on boards: tracks, arcs, vias and fills (position, size, layer, net), vias' removed inner pad shapes (in new vias from top to bottom, new files included, and where an imported via's record is the long form that can hold them; otherwise `warnings` says where), pads (position, size, shape, net, name, mask and paste expansion), texts (position, height, stroke, layer, net, mirror, string), component designators (their designator texts follow), comments, descriptions and locks, parts' parameters (changed, added or deleted, in PrimitiveParameters), component moves, rotations and flips to the other side with everything they own, pours (net, name, order, island removal, smallest island, a moved vertex or a moved pour; the fill stays as Altium poured it, so repour in Altium as `warnings` says), deleted primitives, deleted components with everything they own, components with another footprint, the board outline and cutouts (`warnings` names an outline that is not closed or is of a rigid-flex board; an unreadable outline corner value stays as it was unless the outline is edited), and new objects: tracks, arcs, vias, pads, fills, texts, pours, nets and components with their footprints. On sheets: parts moved, rotated or mirrored with their designators, descriptions, parameters (changed, added or deleted), hidden pins and the footprint chosen for them, parts replaced with sch.component.replace (drawn again as the new part, and still the same part to the board), wires, buses, junctions, net labels, power ports, ports, texts and sheet symbols with their entries, deleted objects (with what they own), the sheet's parameters, paper size, template, zones, margin, paper colour and system font, the fonts of labels, texts, ports, power ports and sheet symbols, and new wires, labels, ports, power ports, texts, parts, sheet symbols and other objects. Texts can hold any character but a | or a line break. A part with an edit that cannot be written gets its other edits, and `warnings` names the one left out. Before anything is written the new files are read again: when a part or object of the design is in none of them and no warning says so, the export is refused with their names. Sheets and boards added since the import become new files, listed in the project file. On boards also the design rules (changed, added and deleted) and the layer stack's names, thicknesses, materials, Dk and core or prepreg types. In the project file the levels of the electrical checks, the connection matrix and the variants are written, where they were changed. An alternate part from the library goes with its symbol in the .PrjPcbVariants file beside the project file: keep the two together. All files are written together: if one cannot be, those in `dir` stay as they were. A board whose copper layer count no longer matches its original is refused, as copper layers are not added to or removed from the file. A design that did not come from Altium (no `source`) is written from scratch instead: a .PrjPcb, a .SchDoc per sheet (parts with their symbols, pins, parameters and footprint links, wires, buses, junctions, net labels, power ports, ports, sheet symbols, texts and graphics) and a .PcbDoc per board (layer stack, outline, board cutouts, nets, net classes, design rules, components with their footprint parameters, pads and 3D bodies with embedded STEP models, tracks, arcs, vias, fills, texts (special strings as typed) and pours, which Altium fills on the next repour; differential pairs and signal integrity rules are left out). New parts with a Value and no Comment get a Comment that shows the Value. `unwritten` lists each design rule and layer stack edit the file cannot hold (file, object, what), such as a dielectric added to the stack or a signal layer made a plane. With one document as `source` it also names each sheet and board that was not written. `warnings` lists what was not written back: edits that cannot be written yet (a sheet's border colour and hidden zones), a sheet template that Altium does not have (the sheet shows its nearest there), new harness objects on a sheet that Altium made, sheets and boards removed since the import (still copied), off-sheet connectors (written as Unspecified ports), the ports and sheet entries of a project made here whose bus Altium joins to other nets (it pairs `D[8..15]` with `D[0..15]` from the first net on, not by number) and, from scratch, the embedded copies of a panel and the pads and vias the import could not hold (such as another size on each inner layer), which are wrong in new files too: export again starting from an unchanged copy of the original project (`source`), or correct them in Altium before making outputs. A new file also lacks the settings a pour has of its own (clearance, clearance to the board edge, pad and via connections), so `warnings` names those pours: set the values in Altium before you repour there. A relative `dir` is taken from the project's folder (or the working folder when unsaved).", edits: false, effect: Files,
    example: json!({"dir": "altium-out"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { dir: std::path::PathBuf, #[serde(default)] source: Option<std::path::PathBuf>, #[serde(default)] new_files: bool, #[serde(default)] from_copy: bool, #[serde(default)] overwrite: bool }
        let a: A = params("export.altium", v)?;
        let dir = match (&s.path, a.dir.is_relative()) {
            (Some(p), true) => (if p.is_dir() { p.clone() } else { p.parent().map(|d| d.to_path_buf()).unwrap_or_default() }).join(&a.dir),
            _ => a.dir.clone(),
        };
        if a.new_files && a.from_copy {
            return Err(Error::Refused("nothing was written: give `new_files` or `from_copy`, not both".into()));
        }
        // Known before a `source` elsewhere is taken for them.
        let mut kept = s.project.altium.as_ref().map(AltiumLink::folders).unwrap_or_default();
        let mut mains = s.project.altium.as_ref().map(AltiumLink::mains).unwrap_or_default();
        let real = |p: &std::path::Path| std::path::absolute(p).ok()?.canonicalize().ok();
        // Looked at before a `source` elsewhere is taken for them.
        let unfound = s.project.altium.clone().filter(|l| l.lost.is_some() || !l.there());
        let Start { source, copied, said, hold } = if a.new_files { Start::default() } else { altium_kept::start(s, a.source, a.from_copy)? };
        mains.extend(source.clone());
        kept.extend(source.iter().flat_map(|p| coppercraft_model::altium_link::folders(p)));
        if OVER_ORIGINALS && !copied && let Some(own) = source.as_deref().and_then(real) {
            mains.retain(|m| real(m).as_ref() != Some(&own));
            kept.retain(|k| own.parent() != Some(k));
        }
        let why = if source.is_none() { "new files would replace them" } else if copied { "what was changed in Altium would be lost" } else { "saving over them is not available yet" };
        let refuse = |at: &std::path::Path| Error::Refused(format!("nothing was written: {} is the folder the Altium originals are in, and {why}. Give another `dir`", at.display()));
        let to = real(&dir);
        if to.is_some() && mains.iter().any(|p| p.parent().and_then(real) == to) {
            return Err(refuse(&dir));
        }
        let from = if source.is_none() { "new files" } else if copied { "copy" } else { "originals" };
        let alternates: Vec<_> = s.project.variants.iter().flat_map(|v| &v.overrides).filter(|(_, q)| q.name == "LibReference").filter_map(|(_, q)| s.library.get(&q.value).cloned()).collect();
        // Looks at every file before one is written.
        let mut written = vec![];
        let mut backup = None;
        let keep_work = |files: &[(String, Vec<u8>)]| {
            coppercraft_altium_import::writeback::keep_out(files, &dir, &kept)?;
            // A file that holds what it will hold is not written.
            let replaced = |(rel, bytes): &&(String, Vec<u8>)| !std::fs::read(dir.join(rel)).is_ok_and(|b| b == *bytes);
            // A file that is itself a link to an original, after the folders: those name themselves.
            if (source.is_none() || copied || !OVER_ORIGINALS) && altium_kept::holds_originals(s.project.altium.as_ref(), source.as_deref(), &dir) {
                return Err(coppercraft_altium_import::Error::Kept(dir.clone()).into());
            }
            let newer = altium_kept::newer(s, source.as_deref(), &dir, files);
            if !newer.is_empty() && !a.overwrite {
                return Err(Refusal::Newer(Error::Refused(format!("nothing was written: {} holds Altium files that were changed since CopperCraft last read or wrote them ({}), so work done on them in Altium would be lost. Give another `dir`; or pass \"overwrite\": true to replace them and the other files of this design there (the old ones are copied to a backup folder first)", dir.display(), newer.join(", ")))));
            }
            if !newer.is_empty() {
                backup = Some(keep_replaced(s, &dir, files.iter().filter(replaced).map(|f| f.0.as_str())).map_err(Refusal::Newer)?);
            }
            // Of originals that were not found, a file that holds what was imported is taken for one
            // of them, unless it is still the very file an export wrote. Where some were changed
            // since, `overwrite` has said to write over what is there.
            if let Some(link) = unfound.as_ref().filter(|_| newer.is_empty()) {
                let mut made = s.altium_originals.as_deref().map(crate::altium_exports::made).unwrap_or_default();
                made.extend_from_slice(&s.altium_made);
                let original = |(rel, _): &(String, Vec<u8>)| {
                    let file = dir.join(rel);
                    link.files.get(rel).is_some_and(|h| crate::altium_exports::hash_of(&file).as_ref() == Some(h)) && crate::altium_exports::mark(&file).is_none_or(|m| !made.contains(&m))
                };
                if files.iter().filter(replaced).any(original) {
                    return Err(coppercraft_altium_import::Error::Kept(dir.clone()).into());
                }
            }
            written.extend(files.iter().filter(replaced).map(|f| f.0.clone()));
            Ok(())
        };
        let mut without = vec![];
        let r = match &source {
            Some(source) => coppercraft_altium_import::writeback::export_unless(&coppercraft_model::panel::with_text(&s.project, false), &alternates, source, &dir, keep_work),
            None if s.project.sheets.is_empty() && s.project.boards.is_empty() => return Err(Error::Refused("the project has no sheets and no boards to write; add a sheet (sch.sheet.add) or a board (pcb.board.add), or give `source`, an Altium .PrjPcb or .PcbDoc this design came from".into())),
            None => {
                let (copied, missing) = altium_kept::other_files(s);
                without = missing;
                coppercraft_altium_import::writeback::export_new_unless(&with_models(&coppercraft_model::panel::with_text(&s.project, false)), &alternates, &copied, &dir, keep_work)
            }
        }
        .map_err(|e| match e {
            Refusal::Altium(coppercraft_altium_import::Error::Kept(at)) => refuse(&at),
            Refusal::Altium(e) => {
                let copy = backup.as_ref().map(|at| format!(". Files it was replacing that were not still as an export wrote them are copied in {}", at.display())).unwrap_or_default();
                Error::Refused(format!("could not write the Altium files: {e}{copy}"))
            }
            Refusal::Newer(e) => e,
        })?;
        drop(hold);
        let mut r = r;
        let marks: Vec<String> = written.iter().filter_map(|f| crate::altium_exports::mark(&dir.join(f))).collect();
        if let Some(store) = &s.altium_originals {
            crate::altium_exports::remember_made(store, &marks);
        }
        s.altium_made.extend(marks);
        r.warnings.splice(0..0, said.into_iter().chain(altium_kept::no_copy(&without)));
        if let Some(m) = super::eco::missing_sheets(s) {
            r.warnings.retain(|w| !(w.contains("no longer on any sheet") && w.contains("Update PCB")));
            r.warnings.insert(0, m);
        }
        r.warnings.extend(r.planes.iter().flat_map(super::altium_planes::cut_off));
        r.warnings.extend(coppercraft_connect::netlist(&s.project).altium_differs);
        if let Some(store) = &s.altium_originals {
            crate::altium_exports::remember_written(store, &dir, &r.files);
        }
        r.warnings.extend(remember_export(s, &dir, &r.files));
        altium_kept::exported(s);
        Ok(json!({ "dir": dir, "started_from": from, "files": r.files, "changed": r.changed, "added": r.added, "deleted": r.deleted, "warnings": r.warnings, "backup": backup,
            "unwritten": r.unwritten.iter().map(|u| json!({"file": u.file, "object": u.object, "what": u.what})).collect::<Vec<_>>() }))
    });

/// Copy what an export is about to replace in `dir` into a new folder of backups, but for the files
/// that are still as an export wrote them.
fn keep_replaced<'a>(s: &Session, dir: &std::path::Path, files: impl Iterator<Item = &'a str>) -> Result<std::path::PathBuf, Error> {
    let store = s.altium_originals.as_ref().ok_or_else(|| Error::Refused("nothing was written: there is no folder here to keep a backup of the files that would be replaced; give another `dir`".into()))?;
    let mut made = crate::altium_exports::made(store);
    made.extend_from_slice(&s.altium_made);
    let mut old = vec![];
    for rel in files {
        let file = dir.join(rel);
        if crate::altium_exports::mark(&file).is_some_and(|m| made.contains(&m)) {
            continue;
        }
        match std::fs::read(&file) {
            Ok(bytes) => old.push((rel.into(), bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(Error::Refused(format!("nothing was written: {} could not be read for a backup ({e})", file.display()))),
        }
    }
    coppercraft_kicad::save::over::backup(&store.join(ALTIUM_BACKUPS), &old, "the files that would be replaced").map_err(Error::Refused)
}

/// Why an export from Altium files wrote nothing.
enum Refusal {
    Altium(coppercraft_altium_import::Error),
    Newer(Error),
}

impl From<coppercraft_altium_import::Error> for Refusal {
    fn from(e: coppercraft_altium_import::Error) -> Self {
        Self::Altium(e)
    }
}

/// The project with every 3D model it can read in it, as Altium holds them.
fn with_models(p: &coppercraft_model::Project) -> std::borrow::Cow<'_, coppercraft_model::Project> {
    if p.boards.iter().flat_map(|b| &b.components).all(|c| c.footprint.bodies.iter().all(|b| b.file.is_empty())) {
        return std::borrow::Cow::Borrowed(p);
    }
    let mut p = p.clone();
    super::part_3d::embed_named(&mut p, |file| Some(file.to_string()), |_| None);
    std::borrow::Cow::Owned(p)
}

/// The parts library.export.altium writes: every part of the .cclib `file`, the library parts named in `ids`, or the project's own.
fn parts_to_export(s: &crate::Session, file: Option<&std::path::Path>, ids: &[String]) -> crate::Result<Vec<coppercraft_parts::Part>> {
    let Some(f) = file else {
        let missing: Vec<&str> = ids.iter().filter(|id| s.library.get(id).is_none()).map(String::as_str).collect();
        if !missing.is_empty() {
            return Err(Error::Refused(format!("no part {} in the library (library.search finds ids)", missing.join(", "))));
        }
        let ids = if ids.is_empty() { &s.project_parts } else { ids };
        return Ok(ids.iter().filter_map(|id| s.library.get(id).cloned()).collect());
    };
    let all = coppercraft_parts::cclib::load(f).map_err(|e| Error::Refused(format!("cannot read the library {}: {e} (give the path of a .cclib)", f.display())))?;
    let missing: Vec<&str> = ids.iter().filter(|id| !all.iter().any(|p| &p.id == *id)).map(String::as_str).collect();
    if !missing.is_empty() {
        return Err(Error::Refused(format!("no part {} in the library {} (list its part ids, or leave `parts` out to write them all)", missing.join(", "), f.display())));
    }
    Ok(all.into_iter().filter(|p| ids.is_empty() || ids.contains(&p.id)).collect())
}

cmd!(LIB_EXPORT_ALTIUM, "library.export.altium", "Export Altium Library", "Write parts as an Altium library pair into the folder `dir`: `<name>.SchLib` with one symbol per part (every unit of a multi-part symbol, its pins with their Connect To nets, graphics, parameters, Manufacturer, Manufacturer Part Number and Datasheet, and a link to its footprint) and `<name>.PcbLib` with one footprint per footprint name (pads, copper, silk and other layers, texts, regions, 3D body outlines with their heights, and each part's STEP model embedded in the file; `models` counts the footprints that carry one, and a model whose file cannot be read is left out with a warning). The parts are the project's own library by default, or `parts` (ids that library.search finds), or every part of the .cclib file `library`. `name` defaults to the project's name. Existing files of that name are replaced, both or neither. An Altium library has no place for a part's verification, so an unverified part is still unverified after the export: `unverified` lists them, and library.import.altium reads every part back as Unverified. `warnings` says what the files could not hold. A relative `dir` is taken from the project's folder.", edits: false, effect: Files,
    example: json!({"dir": "altium-lib", "parts": ["ATTINY85-20SU"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A {
            dir: std::path::PathBuf,
            #[serde(default)]
            parts: Vec<String>,
            #[serde(default)]
            library: Option<std::path::PathBuf>,
            #[serde(default)]
            name: Option<String>,
        }
        let a: A = params("library.export.altium", v)?;
        let parts = parts_to_export(s, a.library.as_deref(), &a.parts)?;
        if parts.is_empty() {
            return Err(Error::Refused("no parts to write: the project's library is empty and no `parts` or `library` was given (make one with library.create_part, or list ids that library.search finds in `parts`)".into()));
        }
        let dir = if a.dir.is_relative() { s.path.as_deref().map(super::design::project_dir).unwrap_or_default().join(&a.dir) } else { a.dir.clone() };
        let name = a.name.or_else(|| a.library.as_ref().and_then(|f| f.file_stem()).map(|n| n.to_string_lossy().into_owned())).unwrap_or_else(|| if s.project.name.is_empty() { "Parts".into() } else { s.project.name.clone() });
        let (models, mut unread) = super::part_3d::models_by_footprint(s, a.library.as_deref(), &parts);
        let r = coppercraft_altium_import::writeback::export_library(&parts, &models, &name, &dir).map_err(|e| Error::Refused(format!("could not write the Altium library: {e}")))?;
        let ids: Vec<&str> = parts.iter().map(|p| p.id.as_str()).collect();
        let unverified: Vec<&str> = parts.iter().filter(|p| p.trust() != coppercraft_parts::Trust::Verified).map(|p| p.id.as_str()).collect();
        unread.extend(r.warnings);
        Ok(json!({"dir": dir, "files": r.files, "parts": ids, "unverified": unverified, "models": models.keys().map(|(f, _)| f).collect::<std::collections::BTreeSet<_>>().len(), "warnings": unread,
            "next": "library.import.altium {\"files\": [the SchLib, the PcbLib]} reads them back, to check the same pins and pads return; open them in Altium as a library pair"}))
    });

#[cfg(test)]
mod tests {
    use super::OVER_ORIGINALS;
    use crate::Session;
    use serde_json::json;

    /// A part made from a pin table goes out as a SchLib and PcbLib and comes back the same.
    #[test]
    fn a_made_part_exports_to_altium_and_imports_back() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().to_path_buf();
        let mut s = crate::session();
        s.run("project.new", json!({"name": "Ex"})).unwrap();
        let e = s.run("library.export.altium", json!({"dir": d.join("out")})).unwrap_err().to_string();
        assert!(e.contains("library.create_part"), "{e}");
        s.run("project.save", json!({"path": d.join("ex.ccprj")})).unwrap();
        let attiny = crate::commands::all().into_iter().find(|c| c.id == "library.create_part").map(|c| (c.example)()).unwrap();
        s.run("library.create_part", attiny).unwrap();
        let r = s.run("library.export.altium", json!({"dir": "out"})).unwrap();
        assert_eq!(r["files"], json!(["Ex.SchLib", "Ex.PcbLib"]), "{r}");
        // A part made from a pin table is unverified, and the export says so.
        assert_eq!(r["unverified"], json!(["ATTINY85-20SU"]), "{r}");
        let files = [d.join("out/Ex.SchLib"), d.join("out/Ex.PcbLib")];
        let back = s.run("library.import.altium", json!({"files": files, "out": d.join("back.cclib")})).unwrap();
        assert_eq!(back["ids"], json!(["ATTINY85-20SU"]), "{back}");
        let a = s.library.get("ATTINY85-20SU").cloned().unwrap();
        let b = coppercraft_parts::cclib::load(&d.join("back.cclib")).unwrap().remove(0);
        assert_eq!(b.trust().label(), "no");
        let pins = |p: &coppercraft_parts::Part| p.symbol.pins.iter().map(|q| (q.number.clone(), q.name.clone(), q.at)).collect::<Vec<_>>();
        assert_eq!(pins(&b), pins(&a));
        assert_eq!((b.mpn.as_str(), b.footprint.name.as_str()), (a.mpn.as_str(), a.footprint.name.as_str()));
        let pads = |p: &coppercraft_parts::Part| {
            let mut v: Vec<_> = p.footprint.items.iter().filter_map(|i| if let coppercraft_model::pcb::Kind::Pad(d) = &i.kind { Some((d.name.clone(), d.at, d.size)) } else { None }).collect();
            v.sort_by(|x, y| x.0.cmp(&y.0));
            v
        };
        let (pa, pb) = (pads(&a), pads(&b));
        assert_eq!(pa.len(), pb.len());
        let near = |m: coppercraft_model::geom::Point, n: coppercraft_model::geom::Point| (m.x - n.x).abs() <= 1000 && (m.y - n.y).abs() <= 1000;
        assert!(pa.iter().zip(&pb).all(|(x, y)| x.0 == y.0 && near(x.1, y.1) && near(x.2, y.2)), "{pa:?} {pb:?}");
        let e = s.run("library.export.altium", json!({"dir": "out", "parts": ["NO-SUCH"]})).unwrap_err().to_string();
        assert!(e.contains("NO-SUCH"), "{e}");
        // With a .cclib `library` and `parts`, one real id and one missing id: refused, nothing written.
        let e = s.run("library.export.altium", json!({"dir": "out2", "library": d.join("back.cclib"), "parts": ["ATTINY85-20SU", "NO-SUCH"]})).unwrap_err().to_string();
        assert!(e.contains("NO-SUCH") && !e.contains("ATTINY85-20SU,"), "{e}");
        assert!(!d.join("out2").exists());
    }

    #[test]
    fn a_missing_file_is_refused_with_the_path() {
        let mut s = crate::session();
        let e = s.run("project.import_altium", json!({"path": "/nonexistent/x.PrjPcb"})).unwrap_err().to_string();
        assert!(e.contains("x.PrjPcb"), "{e}");
    }

    #[test]
    fn export_without_an_altium_source_says_how_to_fix_it() {
        let mut s = crate::session();
        let e = s.run("export.altium", json!({"dir": std::env::temp_dir()})).unwrap_err().to_string();
        assert!(e.contains("sch.sheet.add") && e.contains("source"), "{e}");
        let e = s.run("export.altium", json!({"dir": std::env::temp_dir(), "source": "/nonexistent/x.PcbDoc"})).unwrap_err().to_string();
        assert!(e.contains("x.PcbDoc"), "{e}");
    }

    fn session_keeping(store: std::path::PathBuf) -> Session {
        let mut s = crate::session();
        s.altium_originals = Some(store);
        s
    }

    /// #619: the link to the originals lasts through a save, a move of both folders and a reopen, and
    /// files that are not what was imported are never patched.
    #[test]
    fn the_altium_originals_are_remembered_and_checked() {
        let root = std::env::temp_dir().join(format!("coppercraft-altium-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let session = || session_keeping(root.join("store"));
        let mut s = session();
        s.run("project.new", json!({"name": "L"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("export.altium", json!({"dir": root.join("a/altium")})).unwrap();
        s.run("project.import_altium", json!({"path": root.join("a/altium/L.PrjPcb")})).unwrap();
        s.run("project.save", json!({"path": root.join("a/cc/L.ccprj")})).unwrap();
        let header = std::fs::read_to_string(root.join("a/cc/L.ccprj")).unwrap().lines().next().unwrap().to_string();
        assert!(header.contains(r#""path":"L.PrjPcb""#) && header.contains(r#""Main.SchDoc":""#), "{header}");

        std::fs::rename(root.join("a"), root.join("b")).unwrap();
        let (sheet, prj) = (root.join("b/altium/Main.SchDoc"), root.join("b/altium/L.PrjPcb"));
        let was = std::fs::read(&sheet).unwrap();
        let mut s = session();
        s.run("project.open", json!({"path": root.join("b/cc/L.ccprj")})).unwrap();
        let r = s.run("export.altium", json!({"dir": root.join("same")})).unwrap();
        assert_eq!(r["warnings"], json!([]), "{r}");
        assert_eq!(std::fs::read(root.join("same/Main.SchDoc")).unwrap(), was);
        let over = s.run("export.altium", json!({"dir": root.join("b/altium")}));
        assert_eq!(over.is_ok(), OVER_ORIGINALS, "{over:?}");
        assert!(over.is_ok() || over.unwrap_err().to_string().contains("saving over them is not available yet"));
        assert_eq!(std::fs::read(&sheet).unwrap(), was);

        // Changed outside: refused by name, nothing written, unless new files are asked for.
        std::fs::write(&sheet, [&was[..], b" "].concat()).unwrap();
        for a in [json!({"dir": root.join("no")}), json!({"dir": root.join("no"), "source": prj}), json!({"dir": root.join("no"), "source": sheet})] {
            let e = s.run("export.altium", a).unwrap_err().to_string();
            assert!(e.contains("changed: Main.SchDoc)") && e.contains("new_files") && e.contains("project.import_altium"), "{e}");
        }
        assert!(!root.join("no").exists());
        let e = s.run("export.altium", json!({"dir": root.join("b/altium"), "new_files": true})).unwrap_err().to_string();
        assert!(e.contains("the folder the Altium originals are in"), "{e}");
        assert_eq!(std::fs::read(&sheet).unwrap().len(), was.len() + 1);
        s.run("export.altium", json!({"dir": root.join("new"), "new_files": true})).unwrap();
        std::fs::remove_file(&sheet).unwrap();
        // One that is gone comes from the project's copies, and without those it is named.
        let r = s.run("export.altium", json!({"dir": root.join("copied")})).unwrap();
        assert_eq!((&r["started_from"], &r["warnings"]), (&json!("copy"), &json!([])), "{r}");
        assert_eq!(std::fs::read(root.join("copied/Main.SchDoc")).unwrap(), was);
        std::fs::remove_dir_all(root.join("b/cc/altium-originals")).unwrap();
        std::fs::remove_dir_all(root.join("store")).unwrap();
        let e = s.run("export.altium", json!({"dir": root.join("no")})).unwrap_err().to_string();
        assert!(e.contains("missing: Main.SchDoc)"), "{e}");
        std::fs::write(&sheet, &was).unwrap();

        // Moved, with no copy: the export says how to find them; told where they are, it remembers.
        std::fs::rename(root.join("b/altium"), root.join("moved")).unwrap();
        let e = s.run("export.altium", json!({"dir": root.join("scratch")})).unwrap_err().to_string();
        assert!(e.contains("L.PrjPcb is not there any more") && e.contains("project.find_altium") && e.contains("new_files"), "{e}");
        assert!(!root.join("scratch").exists());
        s.run("export.altium", json!({"dir": root.join("scratch"), "new_files": true})).unwrap();
        s.run("export.altium", json!({"dir": root.join("found"), "source": root.join("moved/L.PrjPcb")})).unwrap();
        assert!(s.dirty);
        s.run("project.save", json!({})).unwrap();
        s.run("project.open", json!({"path": root.join("b/cc/L.ccprj")})).unwrap();
        let r = s.run("export.altium", json!({"dir": root.join("again")})).unwrap();
        assert_eq!(r["warnings"], json!([]), "{r}");
        assert_eq!(std::fs::read(root.join("again/Main.SchDoc")).unwrap(), was);
        std::fs::remove_dir_all(&root).ok();
    }

    /// #1153: nothing saved says where on this computer the originals are, and they are found all
    /// the same; a project saved before with their place in it is cleaned by its next save.
    #[test]
    fn a_saved_project_does_not_name_the_folders_of_its_originals() {
        let root = std::env::temp_dir().join(format!("coppercraft-altium-private-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let session = |store: &str| session_keeping(root.join(store));
        fn all(dir: &std::path::Path, out: &mut Vec<(std::path::PathBuf, Vec<u8>)>) {
            for e in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
                if e.is_dir() { all(&e, out) } else { out.push((e.clone(), std::fs::read(&e).unwrap())) }
            }
        }
        let files = |dir: &std::path::Path| { let mut out = vec![]; all(dir, &mut out); out.sort(); out };
        let named = |dir: &std::path::Path| {
            let holds = |b: &[u8], t: &str| b.windows(t.len()).any(|w| w == t.as_bytes());
            files(dir).into_iter().filter(|(_, b)| holds(b, "ann-home") || holds(b, "coppercraft-altium-private")).map(|(f, _)| f).collect::<Vec<_>>()
        };
        let mut s = session("store");
        s.run("project.new", json!({"name": "L"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        let from = root.join("ann-home/altium");
        s.run("export.altium", json!({"dir": from})).unwrap();
        let (prj, cc, inside) = (from.join("L.PrjPcb"), root.join("cc"), root.join("in"));
        s.run("project.import_altium", json!({"path": prj})).unwrap();
        s.run("project.save", json!({"path": cc.join("L.ccprj")})).unwrap();
        assert_eq!(named(&cc), Vec::<std::path::PathBuf>::new());
        let first = files(&cc);
        let same = |s: &mut Session| s.run("project.altium_changes", json!({})).unwrap()["state"].clone();
        for _ in 0..2 {
            s = session("store");
            s.run("project.open", json!({"path": cc.join("L.ccprj")})).unwrap();
            assert_eq!(same(&mut s), "same");
            s.run("project.save", json!({})).unwrap();
            assert!(files(&cc) == first, "a second save writes the same");
        }
        let out = s.run("export.altium", json!({"dir": root.join("out")})).unwrap();
        assert_eq!((&out["warnings"], &out["changed"]), (&json!([]), &json!({})), "{out}");

        // Somebody else's computer: it opens without a word, and what needs the originals says so.
        let mut other = session("their-store");
        let opened = other.run("project.open", json!({"path": cc.join("L.ccprj")})).unwrap();
        assert_eq!(opened["warnings"], json!([]), "{opened}");
        assert_eq!(same(&mut other), "missing");
        // The project's copies stand in for them; without those there is only the design.
        let r = other.run("export.altium", json!({"dir": root.join("theirs0")})).unwrap();
        assert_eq!((&r["started_from"], &r["warnings"], &r["changed"]), (&json!("copy"), &json!([]), &json!({})), "{r}");
        std::fs::remove_dir_all(cc.join("altium-originals")).unwrap();
        std::fs::remove_dir_all(root.join("their-store")).unwrap();
        let e = other.run("export.altium", json!({"dir": root.join("theirs")})).unwrap_err().to_string();
        assert!(e.contains("give `source`") && e.contains("new_files"), "{e}");
        other.run("export.altium", json!({"dir": root.join("theirs2"), "source": prj})).unwrap();
        other.run("project.save", json!({})).unwrap();
        assert!(files(&cc) == first);
        assert_eq!(same(&mut other), "same");

        // As the versions before wrote it: by the way there, or in full.
        let header = std::fs::read_to_string(cc.join("L.ccprj")).unwrap();
        for old in ["../ann-home/altium/L.PrjPcb".to_string(), prj.to_string_lossy().replace('\\', "/")] {
            std::fs::write(cc.join("L.ccprj"), header.replace(r#""path":"L.PrjPcb","elsewhere":true"#, &format!(r#""path":"{old}""#))).unwrap();
            assert_eq!(named(&cc).len(), 1);
            let mut s = session("new-store");
            s.run("project.open", json!({"path": cc.join("L.ccprj")})).unwrap();
            s.run("project.save", json!({})).unwrap();
            assert!(files(&cc) == first);
            let mut s = session("new-store");
            s.run("project.open", json!({"path": cc.join("L.ccprj")})).unwrap();
            assert_eq!(same(&mut s), "same");
            std::fs::remove_dir_all(root.join("new-store")).unwrap();
        }

        // Originals in the project's folder need nothing on this computer, wherever it goes.
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::rename(&from, inside.join("altium")).unwrap();
        s.run("project.import_altium", json!({"path": inside.join("altium/L.PrjPcb")})).unwrap();
        s.run("project.save", json!({"path": inside.join("L.ccprj")})).unwrap();
        assert!(std::fs::read_to_string(inside.join("L.ccprj")).unwrap().contains(r#""path":"altium/L.PrjPcb""#));
        std::fs::rename(&inside, root.join("moved")).unwrap();
        let mut s = session("no-store");
        s.run("project.open", json!({"path": root.join("moved/L.ccprj")})).unwrap();
        assert_eq!(same(&mut s), "same");
        std::fs::remove_dir_all(&root).ok();
    }

    /// Other copper layers than the original has are refused, and doing what the message says works.
    #[test]
    fn the_way_out_of_a_changed_layer_count_works() {
        let root = std::env::temp_dir().join(format!("coppercraft-altium-layers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut s = crate::session();
        s.run("project.new", json!({"name": "L"})).unwrap();
        s.run("pcb.board.add", json!({"name": "Board"})).unwrap();
        s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["20mm", "20mm"]})).unwrap();
        s.run("export.altium", json!({"dir": root.join("a")})).unwrap();
        s.run("project.import_altium", json!({"path": root.join("a/L.PrjPcb")})).unwrap();
        s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
        let e = s.run("export.altium", json!({"dir": root.join("new")})).unwrap_err().to_string();
        assert!(e.contains(r#"run export.altium with "new_files": true"#), "{e}");
        s.run("export.altium", json!({"dir": root.join("new"), "new_files": true})).unwrap();
        s.run("project.import_altium", json!({"path": root.join("new/L.PrjPcb")})).unwrap();
        assert_eq!(s.project.boards[0].stack.copper_count(), 4);
        std::fs::remove_dir_all(&root).ok();
    }

    /// A folder of Altium files made here, with its one sheet in the subfolder `Sheets`.
    fn altium_files(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("coppercraft-altium-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut s = crate::session();
        s.run("project.new", json!({"name": "L"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("export.altium", json!({"dir": root.join("a")})).unwrap();
        std::fs::create_dir_all(root.join("a/Sheets")).unwrap();
        std::fs::rename(root.join("a/Main.SchDoc"), root.join("a/Sheets/Main.SchDoc")).unwrap();
        let prj = root.join("a/L.PrjPcb");
        let text = std::fs::read_to_string(&prj).unwrap();
        assert!(text.contains("DocumentPath=Main.SchDoc") && text.contains("\r\n"));
        std::fs::write(&prj, text.replace("DocumentPath=Main.SchDoc", "DocumentPath=Sheets\\Main.SchDoc")).unwrap();
        root
    }

    /// Where the originals are is no edit: undoing one does not bring the old place back.
    #[test]
    fn undo_leaves_the_place_of_the_originals() {
        let root = altium_files("undo");
        let mut s = crate::session();
        s.run("project.import_altium", json!({"path": root.join("a/L.PrjPcb")})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Extra"})).unwrap();
        std::fs::rename(root.join("a"), root.join("b")).unwrap();
        s.run("export.altium", json!({"dir": root.join("out"), "source": root.join("b/L.PrjPcb")})).unwrap();
        let link = s.project.altium.clone();
        s.run("edit.undo", json!({})).unwrap();
        assert_eq!((s.project.sheets.len(), &s.project.altium), (1, &link));
        s.run("edit.redo", json!({})).unwrap();
        assert_eq!((s.project.sheets.len(), &s.project.altium), (2, &link));
        std::fs::remove_dir_all(root).ok();
    }

    /// One sheet of the import given as `source` is checked against that sheet, in whatever folder.
    #[test]
    fn a_sheet_in_a_subfolder_is_a_source() {
        let root = altium_files("subfolder");
        let mut s = crate::session();
        s.run("project.import_altium", json!({"path": root.join("a/L.PrjPcb")})).unwrap();
        let sheet = root.join("a/Sheets/Main.SchDoc");
        s.run("export.altium", json!({"dir": root.join("out"), "source": sheet})).unwrap();
        let was = std::fs::read(&sheet).unwrap();
        std::fs::write(&sheet, [&was[..], b" "].concat()).unwrap();
        let e = s.run("export.altium", json!({"dir": root.join("no"), "source": sheet})).unwrap_err().to_string();
        assert!(e.contains("changed: Sheets/Main.SchDoc)"), "{e}");
        std::fs::remove_dir_all(root).ok();
    }

    /// Git can turn the line endings of a .PrjPcb round; the design in it is the same.
    #[test]
    fn other_line_endings_are_no_change() {
        let root = altium_files("eol");
        let prj = root.join("a/L.PrjPcb");
        let mut s = crate::session();
        s.run("project.import_altium", json!({"path": prj})).unwrap();
        let text = std::fs::read_to_string(&prj).unwrap();
        std::fs::write(&prj, text.replace("\r\n", "\n")).unwrap();
        s.run("export.altium", json!({"dir": root.join("out")})).unwrap();
        std::fs::write(&prj, text.replace("\r\n", "\n").replace("Main.SchDoc", "Moin.SchDoc")).unwrap();
        let e = s.run("export.altium", json!({"dir": root.join("no")})).unwrap_err().to_string();
        assert!(e.contains("changed: L.PrjPcb"), "{e}");
        std::fs::remove_dir_all(root).ok();
    }

    /// One imported document can be saved as one document, and the save says what stays behind.
    #[test]
    fn an_imported_sheet_saves_as_a_lone_sheet() {
        let root = altium_files("lone");
        let mut s = crate::session();
        s.run("project.import_altium", json!({"path": root.join("a/Sheets/Main.SchDoc")})).unwrap();
        let r = s.run("project.save", json!({"path": root.join("Main.ccsch")})).unwrap();
        assert!(r["warnings"][0].as_str().unwrap().contains("Altium"), "{r}");
        s.run("project.open", json!({"path": root.join("Main.ccsch")})).unwrap();
        assert!(s.project.altium.is_none() && s.project.sheets.len() == 1);
        assert_eq!(s.run("project.save", json!({})).unwrap()["warnings"], json!([]));
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn imports_the_corpus_when_present() {
        let Ok(dir) = std::env::var("COPPERCRAFT_CORPUS") else {
            coppercraft_skips::skip("imports_the_corpus_when_present", "COPPERCRAFT_CORPUS");
            return;
        };
        let Some(prj) = std::fs::read_dir(dir).ok().into_iter().flatten().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("prjpcb"))) else {
            coppercraft_skips::skip("imports_the_corpus_when_present", "COPPERCRAFT_CORPUS");
            return;
        };
        let mut s = crate::session();
        let r = s.run("project.import_altium", json!({"path": prj})).unwrap();
        assert!(r["boards"].as_u64().unwrap() >= 1);
        s.run("pcb.drc", json!({})).unwrap();
    }

    /// Every board item of `board`, by id.
    fn snapshot(s: &Session, board: usize) -> std::collections::BTreeMap<u64, coppercraft_model::pcb::Item> {
        s.project.boards[board].items.iter().map(|i| (i.id.0, (**i).clone())).collect()
    }

    /// Export the session and check every file is the original byte for byte, except the board,
    /// where only the Tracks6 records of `moved` tracks differ. Prints counts only.
    fn only_tracks_changed(s: &mut Session, src: &std::path::Path, board: usize, moved: &std::collections::BTreeSet<usize>) {
        use coppercraft_altium::pcb::PcbDoc;
        let out = std::env::temp_dir().join(format!("coppercraft-ultimate-{}-{}", std::process::id(), moved.len()));
        std::fs::remove_dir_all(&out).ok();
        let r = s.run("export.altium", json!({"dir": out})).unwrap();
        assert!(r["warnings"].as_array().unwrap().is_empty(), "{} warnings", r["warnings"].as_array().unwrap().len());
        assert_eq!(r["changed"], json!({"Tracks6": moved.len()}));
        assert_eq!((r["added"].clone(), r["deleted"].clone()), (json!({}), json!({})));
        let file = s.project.boards[board].file.clone();
        let mut boards = 0;
        for f in r["files"].as_array().unwrap().iter().map(|f| f.as_str().unwrap()) {
            let (a, b) = (std::fs::read(src.join(f)).unwrap(), std::fs::read(out.join(f)).unwrap());
            if f.rsplit('/').next() != Some(file.as_str()) {
                assert!(a == b, "a file that was not edited changed");
                continue;
            }
            boards += 1;
            assert_eq!(a.len(), b.len(), "the board file keeps its length");
            let (x, y) = (PcbDoc::from_bytes(&a).unwrap(), PcbDoc::from_bytes(&b).unwrap());
            assert_eq!(x.compound.streams.len(), y.compound.streams.len());
            for (p, q) in x.compound.streams.iter().zip(&y.compound.streams) {
                assert!(p.path == q.path && (p.path == "/Tracks6/Data" || p.data == q.data), "a stream other than Tracks6 changed");
            }
            let differ: std::collections::BTreeSet<usize> = (0..x.tracks().len()).filter(|&i| x.tracks()[i] != y.tracks()[i]).collect();
            assert_eq!(&differ, moved, "exactly the moved tracks' records differ");
        }
        assert_eq!(boards, 1);
        std::fs::remove_dir_all(&out).ok();
        println!("export.altium: {} Tracks6 records changed, {} files otherwise byte-identical", moved.len(), r["files"].as_array().unwrap().len());
    }

    /// The whole trip as the app does it: import the Altium project, move a track with the command
    /// the PCB editor runs (Move and Drag), export.altium, and only that track's bytes change.
    #[test]
    fn a_track_moved_in_the_app_changes_only_its_altium_record() {
        use coppercraft_model::pcb::Kind;
        let Some(prj) = coppercraft_altium::corpus_files(&["PrjPcb"]).into_iter().next() else {
            coppercraft_skips::skip("a_track_moved_in_the_app_changes_only_its_altium_record", "COPPERCRAFT_CORPUS");
            return;
        };
        let src = prj.parent().unwrap().to_path_buf();
        for cmd in ["edit.move", "pcb.drag"] {
            let mut s = crate::session();
            s.run("project.import_altium", json!({"path": prj})).unwrap();
            let board = s.project.boards.iter().position(|b| b.items.iter().any(|i| matches!(i.kind, Kind::Track { .. }))).expect("a board with tracks");
            let free = |i: &coppercraft_model::pcb::Item| matches!(i.kind, Kind::Track { .. }) && i.origin.as_ref().is_some_and(|o| o.stream == "Tracks6");
            let id = s.project.boards[board].items.iter().find(|i| free(i)).unwrap().id.0;
            let before = snapshot(&s, board);
            s.run(cmd, json!({"items": [{"in": "board", "board": board, "id": id}], "dx": "10mil", "dy": "10mil"})).unwrap();
            let after = snapshot(&s, board);
            assert_eq!(before.len(), after.len(), "{cmd} adds or removes nothing");
            let moved: std::collections::BTreeSet<usize> = after
                .iter()
                .filter(|(k, i)| before[*k] != **i)
                .map(|(_, i)| {
                    let variant = format!("{:?}", i.kind).split([' ', '{', '(']).next().unwrap_or("").to_string();
                    assert!(free(i), "{cmd} changes only tracks, not a {variant} from {:?}", i.origin.as_ref().map(|o| o.stream.as_str()));
                    i.origin.as_ref().unwrap().index as usize
                })
                .collect();
            assert!(!moved.is_empty() && (cmd != "edit.move" || moved.len() == 1));
            only_tracks_changed(&mut s, &src, board, &moved);
        }
    }

    /// Rename and move a component in the app (pcb.component.set), export.altium, and the Altium
    /// board has it under the new designator at the new place, with no write-back warnings.
    #[test]
    fn a_component_renamed_and_moved_in_the_app_round_trips() {
        use coppercraft_model::pcb::Kind;
        let Some(prj) = coppercraft_altium::corpus_files(&["PrjPcb"]).into_iter().next() else {
            coppercraft_skips::skip("a_component_renamed_and_moved_in_the_app_round_trips", "COPPERCRAFT_CORPUS");
            return;
        };
        let mut s = crate::session();
        s.run("project.import_altium", json!({"path": prj})).unwrap();
        let board = s.project.boards.iter().position(|b| b.components.iter().any(|c| c.footprint.items.iter().any(|i| matches!(i.kind, Kind::Pad(_))))).expect("a board with components");
        let c = s.project.boards[board].components.iter().find(|c| c.origin.is_some() && c.footprint.items.iter().any(|i| matches!(i.kind, Kind::Pad(_)))).unwrap();
        let (old, at) = (c.designator.clone(), c.placement.at);
        let new = format!("{old}WB");
        s.run("pcb.component.set", json!({"board": board, "designator": old, "new_designator": new, "x": at.x + 254_000, "y": at.y - 254_000, "locked": false})).unwrap();
        assert!(s.project.boards[board].components.iter().any(|c| c.designator == new && c.origin.is_some()), "an edit in place keeps the Altium origin");
        let out = std::env::temp_dir().join(format!("coppercraft-rename-{}", std::process::id()));
        std::fs::remove_dir_all(&out).ok();
        let r = s.run("export.altium", json!({"dir": out})).unwrap();
        let warnings = r["warnings"].as_array().unwrap();
        // The part may move over a pour, whose copper in the file is then the one before the move.
        assert!(matches!(&warnings[..], []) || matches!(&warnings[..], [w] if w.as_str().unwrap().contains("still what Altium poured") && w.as_str().unwrap().contains("repour in Altium")), "{} warnings", warnings.len());
        assert_eq!(r["changed"]["Components6"], json!(1));
        assert_eq!((r["added"].clone(), r["deleted"].clone()), (json!({}), json!({})));
        let file = s.project.boards[board].file.clone();
        let mut back = crate::session();
        back.run("project.import_altium", json!({"path": out.join(prj.file_name().unwrap())})).unwrap();
        let b = back.project.boards.iter().find(|b| b.file == file).expect("the board comes back");
        let c = b.components.iter().find(|c| c.designator == new).expect("the renamed component is in the exported board");
        assert_eq!(c.placement.at, at + coppercraft_model::geom::pt(254_000, -254_000), "at its new place");
        assert!(!b.components.iter().any(|c| c.designator == old), "the old designator is gone");
        std::fs::remove_dir_all(&out).ok();
        println!("pcb.component.set rename and move: {} records changed", r["changed"].as_object().unwrap().values().filter_map(|v| v.as_u64()).sum::<u64>());
    }

    /// R110: tidying after a drag stores the label's place in a `_` parameter, which Altium has
    /// no record for; the part must still move, or its wires leave it behind.
    #[test]
    fn a_dragged_part_with_a_tidied_label_moves_with_its_wires() {
        use coppercraft_model::{geom::pt, sch};
        let dir = std::env::temp_dir().join(format!("cc-r110-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let part = |s: &Session| {
            let sheet = &s.project.sheets[0];
            sheet.items.iter().find_map(|i| match &i.kind {
                sch::Kind::Component(c) => Some((i.id.0, c.clone())),
                _ => None,
            }).expect("a part")
        };
        let pins = |c: &sch::Component| c.symbol.pins.iter().map(|p| c.placement.apply(p.hot())).collect::<Vec<_>>();
        let ends = |s: &Session| {
            s.project.sheets[0].items.iter().filter_map(|i| match &i.kind {
                sch::Kind::Wire { points, .. } => Some([points[0], *points.last()?]),
                _ => None,
            }).flatten().collect::<Vec<_>>()
        };

        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).ok();
        let at = pt(50_800_000, 50_800_000);
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [at.x, at.y], "designator": "R1"})).unwrap();
        for p in pins(&part(&s).1) {
            let out = if p.x < at.x { -5_080_000 } else { 5_080_000 };
            s.run("sch.place.wire", json!({"sheet": 0, "points": [[p.x, p.y], [p.x + out, p.y]]})).unwrap();
        }
        // A wire where the designator will sit after the drag, so tidying has to move it.
        let down = 7_620_000;
        let y = at.y - down + 3_000_000;
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[at.x - 3_810_000, y], [at.x + 3_810_000, y]]})).unwrap();
        // An Altium sheet may have its own parameter starting with `_`; a new export writes none,
        // so it goes out under another name and is renamed in the file.
        let id = part(&s).0;
        s.run("sch.set_property", json!({"sheet": 0, "id": id, "name": "ZFoo", "value": "1"})).unwrap();
        s.run("export.altium", json!({"dir": dir.join("in")})).unwrap();

        for f in std::fs::read_dir(dir.join("in")).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "SchDoc")) {
            let mut doc = coppercraft_altium::sch::SchDoc::read(&f).unwrap();
            for r in doc.objects_mut().iter_mut().filter(|r| r.get_str("NAME").is_some_and(|n| n == "ZFoo")) {
                r.set("NAME", "_Foo");
            }
            doc.write(&f).unwrap();
        }
        let mut s = crate::session();
        let prj = std::fs::read_dir(dir.join("in")).unwrap().map(|e| e.unwrap().path()).find(|p| p.extension().is_some_and(|e| e == "PrjPcb")).unwrap();
        s.run("project.import_altium", json!({"path": prj})).unwrap();
        let (id, was) = part(&s);
        s.run("sch.set_property", json!({"sheet": 0, "id": id, "name": "_Foo", "value": "2"})).unwrap();
        s.run("sch.drag", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}], "dx": 0, "dy": -down})).unwrap();
        let (_, moved) = part(&s);
        assert!(moved.params.iter().any(|p| p.name.starts_with('_')), "the drag stored a label offset");
        // A footprint chosen with it is written.
        let other = s.library.get("RES-0402").expect("a starter part").footprint.name.clone();
        s.run("sch.tools.footprint_manager.set", json!({"designators": ["R1"], "footprint": other})).unwrap();
        let r = s.run("export.altium", json!({"dir": dir.join("out")})).unwrap();

        let mut s = crate::session();
        s.run("project.import_altium", json!({"path": dir.join("out").join(prj.file_name().unwrap())})).unwrap();
        let (_, back) = part(&s);
        assert_eq!(back.placement.at, was.placement.at - pt(0, down), "{}", r["warnings"]);
        assert_eq!(coppercraft_model::param(&back.params, "_Foo"), Some("2"), "{}", r["warnings"]);
        let ends = ends(&s);
        assert!(pins(&back).iter().all(|p| ends.contains(p)), "pins meet wire ends");
        assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().is_some_and(|w| w.contains("R1") && w.contains("designator or comment text") && !w.contains("footprint"))), "{}", r["warnings"]);
        assert_eq!(back.footprints, [other], "{}", r["warnings"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A bottom part's surface-mount pads have one shape, so they come in with no second one, and
    /// writing the untouched board back changes nothing.
    #[test]
    fn a_bottom_surface_mount_pad_is_imported_with_one_shape() {
        use coppercraft_model::pcb::Kind;
        let out = std::env::temp_dir().join(format!("coppercraft-bottom-smd-{}", std::process::id()));
        std::fs::remove_dir_all(&out).ok();
        let mut s = crate::session();
        s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
        let k = s.project.boards[0].components.iter().position(|c| c.designator == "R1").unwrap();
        s.project.boards[0].components[k].placement.mirror = true;
        let r = s.run("export.altium", json!({"dir": out})).unwrap();
        let prj = out.join(r["files"].as_array().unwrap().iter().map(|f| f.as_str().unwrap()).find(|f| f.ends_with(".PrjPcb")).unwrap());

        let mut back = crate::session();
        back.run("project.import_altium", json!({"path": prj})).unwrap();
        let r1 = back.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap();
        assert!(r1.placement.mirror);
        let bottoms: Vec<_> = r1.footprint.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some(p.bottom) } else { None }).collect();
        assert_eq!(bottoms, [None, None]);
        let r = back.run("export.altium", json!({"dir": out.join("again")})).unwrap();
        assert_eq!((&r["changed"], &r["added"], &r["deleted"]), (&json!({}), &json!({}), &json!({})), "{}", r["warnings"]);
        for f in r["files"].as_array().unwrap().iter().map(|f| f.as_str().unwrap()) {
            assert!(std::fs::read(out.join(f)).unwrap() == std::fs::read(out.join("again").join(f)).unwrap(), "{f} changed");
        }
        std::fs::remove_dir_all(&out).ok();
    }

    /// Two sheets with ports and no sheet symbols: Altium's Automatic is Flat there and ours Global.
    #[test]
    fn ports_without_sheet_symbols_join_the_same_nets_in_altium() {
        let out = std::env::temp_dir().join(format!("coppercraft-portscope-{}", std::process::id()));
        std::fs::remove_dir_all(&out).ok();
        let mut s = crate::session();
        for (k, (name, part)) in [("One", "R1"), ("Two", "R2")].into_iter().enumerate() {
            s.run("sch.sheet.add", json!({"name": name})).unwrap();
            s.run("sch.place.part", json!({"sheet": k, "part": "RES-0603", "designator": part, "at": ["1000mil", "1000mil"]})).unwrap();
            s.run("sch.place.wire", json!({"sheet": k, "points": [["1200mil", "1000mil"], ["2000mil", "1000mil"]]})).unwrap();
            s.run("sch.place.net_label", json!({"sheet": k, "text": "LOC", "at": ["1500mil", "1000mil"]})).unwrap();
            s.run("sch.place.port", json!({"sheet": k, "at": ["3000mil", "3000mil"], "name": "P", "io": "input"})).unwrap();
        }
        let joined = |s: &Session| coppercraft_connect::netlist(&s.project).nets.iter().any(|n| n.pins.len() == 2);
        let line = |dir: &str, s: &mut Session| {
            let r = s.run("export.altium", json!({"dir": out.join(dir)})).unwrap();
            assert!(!r["warnings"].to_string().contains("project parameters"), "{}", r["warnings"]);
            let file = out.join(dir).join(r["files"].as_array().unwrap().iter().filter_map(|f| f.as_str()).find(|f| f.ends_with(".PrjPcb")).unwrap());
            let text = std::fs::read_to_string(&file).unwrap();
            (file, text.lines().find(|l| l.starts_with("HierarchyMode")).unwrap().to_string(), text)
        };
        assert!(joined(&s), "a project made here keeps its nets");
        let (file, mode, text) = line("made", &mut s);
        assert_eq!(mode, "HierarchyMode=3");
        std::fs::write(&file, text.replace("HierarchyMode=3", "HierarchyMode=0")).unwrap();
        let mut back = crate::session();
        back.run("project.import_altium", json!({"path": file})).unwrap();
        assert_eq!(coppercraft_connect::net_scope(&back.project), coppercraft_connect::NetScope::Flat);
        assert!(!joined(&back), "Altium keeps the labels on their sheets");
        assert_eq!(line("same", &mut back).1, "HierarchyMode=0", "Altium reads that as Flat already");
        back.run("sch.set_net_scope", json!({"scope": "Automatic"})).unwrap();
        assert!(joined(&back));
        assert_eq!(line("wide", &mut back).1, "HierarchyMode=3");
        std::fs::remove_dir_all(&out).ok();
    }

    /// Altium pairs the nets of a bus by place, so D0 of one sheet would be on D1 of the other.
    #[test]
    fn a_bus_that_altium_joins_otherwise_is_said() {
        let out = std::env::temp_dir().join(format!("coppercraft-busorder-{}", std::process::id()));
        std::fs::remove_dir_all(&out).ok();
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.bus", json!({"sheet": 0, "points": [["1000mil", "1000mil"], ["3000mil", "1000mil"]]})).unwrap();
        let label = s.run("sch.place.net_label", json!({"sheet": 0, "text": "D[0..15]", "at": ["1500mil", "1000mil"]})).unwrap();
        s.run("sch.place.port", json!({"sheet": 0, "at": ["3000mil", "1000mil"], "name": "D[8..15]"})).unwrap();
        let said = |s: &mut Session, dir: &str| s.run("export.altium", json!({"dir": out.join(dir)})).unwrap()["warnings"].to_string();
        let w = said(&mut s, "wide");
        assert!(w.contains("port D[8..15] at") && w.contains("labelled D[0..15]") && w.contains("with a net label D[8..15]"), "{w}");
        s.run("sch.set_property", json!({"sheet": 0, "id": label["id"], "name": "text", "value": "D[8..15]"})).unwrap();
        assert!(!said(&mut s, "own").contains("D[8..15]"));
        std::fs::remove_dir_all(&out).ok();
    }

    /// Our own export writes one [ParameterN] section per project parameter.
    #[test]
    fn project_parameters_survive_an_export_and_reopen() {
        let out = std::env::temp_dir().join(format!("coppercraft-prjparams-{}", std::process::id()));
        std::fs::remove_dir_all(&out).ok();
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.set_net_scope", json!({"scope": "Global"})).unwrap();
        s.run("sch.set_net_naming", json!({"power_ports_first": true})).unwrap();
        s.run("sch.erc.set_matrix", json!({"a": "Output", "b": "Power", "level": "Fatal Error"})).unwrap();
        s.project.params.push(coppercraft_model::Param { name: "Title".into(), value: "Demo = one".into() });
        let r = s.run("export.altium", json!({"dir": out})).unwrap();
        assert!(!r["warnings"].to_string().contains("Net Identifier Scope"), "{}", r["warnings"]);
        let prj = out.join(r["files"][0].as_str().unwrap());

        let mut back = crate::session();
        let r = back.run("project.import_altium", json!({"path": prj})).unwrap();
        let sorted = |s: &Session| {
            let mut p: Vec<_> = s.project.params.iter().map(|p| (p.name.clone(), p.value.clone())).collect();
            p.sort();
            p
        };
        assert_eq!(sorted(&back), sorted(&s));
        assert!(!r["warnings"].to_string().contains("HierarchyMode"), "{}", r["warnings"]);

        // A scope set in Altium is read, and one changed here is written back to its own line.
        let was = std::fs::read_to_string(&prj).unwrap();
        assert!(was.contains("HierarchyMode=3") && !was.contains("NetIdentifierScope"), "{was}");
        let text = was.replace("HierarchyMode=3", "HierarchyMode=4");
        std::fs::write(&prj, &text).unwrap();
        back.run("project.import_altium", json!({"path": prj})).unwrap();
        assert_eq!(coppercraft_connect::net_scope(&back.project), coppercraft_connect::NetScope::StrictHierarchical);
        for (dir, scope, line) in [("again", None, "HierarchyMode=4"), ("third", Some("Flat"), "HierarchyMode=1")] {
            if let Some(scope) = scope {
                back.run("sch.set_net_scope", json!({"scope": scope})).unwrap();
            }
            let r = back.run("export.altium", json!({"dir": out.join(dir)})).unwrap();
            assert!(!r["warnings"].to_string().contains("project parameters"), "{}", r["warnings"]);
            assert_eq!(std::fs::read_to_string(out.join(dir).join(prj.file_name().unwrap())).unwrap(), was.replace("HierarchyMode=3", line));
        }
        // A naming option turned off here is turned off in the file, on its own line.
        assert!(was.contains("PowerPortNamesTakePriority=1") && !was.contains("Name=PowerPort"), "{was}");
        back.run("sch.set_net_naming", json!({"power_ports_first": false})).unwrap();
        let r = back.run("export.altium", json!({"dir": out.join("fourth")})).unwrap();
        assert!(!r["warnings"].to_string().contains("project parameters"), "{}", r["warnings"]);
        assert_eq!(std::fs::read_to_string(out.join("fourth").join(prj.file_name().unwrap())).unwrap(), was.replace("HierarchyMode=3", "HierarchyMode=1").replace("PowerPortNamesTakePriority=1", "PowerPortNamesTakePriority=0"));
        std::fs::remove_dir_all(&out).ok();
    }
}
