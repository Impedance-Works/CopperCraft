//! Open a KiCad project, and export the whole project as a KiCad 10 project.

use crate::{Command, Error, params};
use super::contribute::clean::stock_model;
use serde::Deserialize;
use serde_json::json;
use std::path::{Component, Path, PathBuf};

pub fn all() -> Vec<&'static Command> {
    vec![&PROJECT_IMPORT_KICAD, &EXPORT_KICAD, &PROJECT_COMPARE_KICAD]
}

/// Where to read the 3D model that a board in `dir` names. One relative to the project may lead out
/// of its folder, as models shared by several boards are often kept beside them.
fn model_file(dir: &Path, file: &str, env: &dyn Fn(&str) -> Option<PathBuf>) -> String {
    let own = file.strip_prefix("${KIPRJMOD}").map(|r| r.trim_start_matches(['/', '\\']));
    if own.is_none() && file.starts_with("${") {
        if let Some((name, rest)) = file.strip_prefix("${").and_then(|p| p.split_once('}')) && name != "KIPRJMOD" && !stock_model(file) {
            if let Some(folder) = env(name).filter(|f| f.is_dir()) {
                let rest = rest.trim_start_matches(['/', '\\']).replace('\\', "/");
                let inside = Path::new(&rest).components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
                if inside {
                    return folder.join(rest).to_string_lossy().into_owned();
                }
            }
        }
        return file.into();
    }
    // A full path from Windows is not one on the other systems.
    if own.is_none() && (Path::new(file).is_absolute() || file.as_bytes().get(1) == Some(&b':')) {
        if Path::new(file).exists() {
            return file.into();
        }
        let name = file.rsplit(['/', '\\', ':']).next().unwrap_or_default();
        let mut found = std::iter::once(dir.to_path_buf())
            .chain(["3d", "3dmodels", "models", "packages3D", "libs"].map(|d| dir.join(d)))
            .map(|d| d.join(name))
            .filter(|p| p.is_file());
        return match (found.next(), found.next()) {
            (Some(p), None) => p.to_string_lossy().into_owned(),
            _ => file.into(),
        };
    }
    let rest = own.unwrap_or(file).replace('\\', "/");
    let relative = Path::new(&rest).components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir | Component::ParentDir));
    if relative { dir.join(rest).to_string_lossy().into_owned() } else { format!("./{rest}") }
}

/// The model in KiCad's own library that stands in for `file`, which is not there: the one of the
/// same folder and name, as projects often hold copies of those. `there` tells whether KiCad has it.
fn stock_for(file: &str, there: &dyn Fn(&str) -> bool) -> Option<String> {
    let file = file.replace('\\', "/");
    let (rest, name) = file.rsplit_once('/')?;
    let stock = format!("${{KICAD10_3DMODEL_DIR}}/{}/{name}", rest.rsplit('/').next()?);
    // KiCad 5 and older called the same library by another name.
    (stock_model(&stock) && (file.starts_with("${KISYS3DMOD}/") || there(&stock))).then_some(stock)
}

/// Whether KiCad is installed here with the model `path` names, as a STEP file.
fn stock_there(path: &str) -> bool {
    coppercraft_models::expand(path).map(coppercraft_models::step_file).is_some_and(|p| p.is_file() && p.extension().is_some_and(|e| !e.eq_ignore_ascii_case("wrl")))
}

/// The folders set under Configure Paths in the newest KiCad here, by their variable.
fn kicad_paths() -> std::collections::BTreeMap<String, PathBuf> {
    let env = |k| std::env::var_os(k).map(PathBuf::from);
    let home = env("HOME").unwrap_or_default();
    let settings = if cfg!(target_os = "macos") {
        home.join("Library/Preferences/kicad")
    } else if cfg!(windows) {
        env("APPDATA").unwrap_or_default().join("kicad")
    } else {
        env("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config")).join("kicad")
    };
    ["10.0", "9.0", "8.0"].iter().find_map(|v| std::fs::read_to_string(settings.join(v).join("kicad_common.json")).ok()).map(|t| paths_in(&t)).unwrap_or_default()
}

/// The path variables of a `kicad_common.json`.
fn paths_in(text: &str) -> std::collections::BTreeMap<String, PathBuf> {
    let all: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
    let vars = all["environment"]["vars"].as_object();
    vars.into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), PathBuf::from(v.as_str()?)))).collect()
}

/// A relative path is taken from the folder of the project at `project`.
pub(super) fn from_project(project: Option<&Path>, path: &Path) -> PathBuf {
    match project {
        Some(p) if path.is_relative() => (if p.is_dir() { p } else { p.parent().unwrap_or(Path::new("")) }).join(path),
        _ => path.to_path_buf(),
    }
}

/// Put what the settings file beside `source` holds into the design, and say what it could not.
fn kept_settings(imp: &mut coppercraft_kicad::project::Imported, source: &Path, link: &mut coppercraft_model::KicadLink) {
    let path = coppercraft_kicad::save::settings_of(source);
    link.settings = super::save_kicad::settings_print(&path).unwrap_or_default();
    let board = source.with_extension("kicad_pcb").file_name().unwrap_or_default().to_string_lossy().into_owned();
    match coppercraft_kicad::save::Extra::read(&path) {
        Ok(extra) => {
            imp.warnings.extend(extra.warnings.clone());
            if let Some(b) = imp.project.boards.first_mut() {
                imp.warnings.extend(extra.put_into(b, &board));
            }
        }
        Err(e) => imp.warnings.push(e),
    }
}

/// The most differences one answer lists.
const MOST_CHANGES: usize = 500;

cmd!(PROJECT_COMPARE_KICAD, "project.compare_kicad", "Compare KiCad Projects", "Compare two KiCad projects object by object and field by field: give `a` and `b` as each project's folder or .kicad_pro (or two .kicad_pcb or .kicad_sch files). Use it to see what a save, an export or an edit in KiCad changed. Parts, pads, tracks, vias, zones, text, symbols, wires, labels, custom rules, net classes and project settings are matched by KiCad's ids, or else by kind and place. `same` is true when nothing differs; `changes` lists up to 500 of the `count` differences, each with its `file`, `object`, `change` (added, removed or changed, from `a` to `b`), `field`, `was` and `now`. Files over 1 GB are refused before they are read. Nothing is written, and the open project is not used except to resolve relative paths.", edits: false, effect: Reads,
    example: json!({"a": "/path/to/original/design.kicad_pro", "b": "/path/to/saved/design.kicad_pro"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { a: PathBuf, b: PathBuf }
        let a: A = params("project.compare_kicad", v)?;
        let at = |p: &Path| from_project(s.path.as_deref(), p);
        let found = coppercraft_kicad::compare::compare(&at(&a.a), &at(&a.b)).map_err(Error::Refused)?;
        let changes: Vec<_> = found.iter().take(MOST_CHANGES).map(|c| json!({"file": c.file, "object": c.object, "change": c.what.word(), "field": c.field, "was": c.was, "now": c.now})).collect();
        Ok(json!({"same": found.is_empty(), "count": found.len(), "changes": changes}))
    });

cmd!(PROJECT_IMPORT_KICAD, "project.import_kicad", "Import KiCad Project", "Replace the open project with a KiCad 8, 9 or 10 project: give its .kicad_pro, .kicad_pcb, top .kicad_sch or its folder. The sheets come across with their hierarchy, repeated sheets (each use keeps its own designators), symbols and fields, labels, buses, drawings, pictures and variants, and the nets are those KiCad finds, with its names: the project is set to the KiCad net scope (sch.set_net_scope). From the board the layer stack, nets, net classes, design rules (from the .kicad_pro and .kicad_dru), footprints with their 3D models, tracks, arcs, vias, zones (kept as pours with their stored fill), drawings, text, barcodes, dimensions and board outline come across; every object records the KiCad file and uuid it came from. Variants keep their three flags: a part not in the bill of materials or the position files, or not on the board. The project's own library is filled from the parts placed on the sheets and board (their symbols and footprints), and a part of the same id with other contents is replaced there by the design's copy. The KiCad files are not changed. Save it with project.save; sch.design.make_schematic_library then puts any parts added since then in the project's own library. Parts open in the editor are closed without saving; `parts_closed` lists them. A KiCad project, schematic, board or rules file over 1 GB is refused before it is read, naming the file, its size and the limit. `warnings` lists what differs from the KiCad project or was not imported: read it before ordering; `info` lists notes that need no action. An agent attached to the open window is refused while there is unsaved work, unless it adds `\"discard_unsaved\": true`.", edits: false, effect: Replaces,
    example: json!({"path": "/path/to/design.kicad_pro"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { path: std::path::PathBuf }
        let a: A = params("project.import_kicad", v)?;
        let mut imp = coppercraft_kicad::project::import_project(&a.path).map_err(Error::Refused)?;
        let source = ["kicad_pro", "kicad_pcb", "kicad_sch"].into_iter().map(|ext| imp.dir.join(format!("{}.{ext}", imp.project.name))).find(|p| p.is_file()).unwrap_or_else(|| imp.dir.join(format!("{}.kicad_pro", imp.project.name)));
        let read = std::mem::take(&mut imp.read);
        let mut link = coppercraft_model::KicadLink::now(&source, read);
        link.board = imp.project.boards.first().map(|b| b.id);
        kept_settings(&mut imp, &source, &mut link);
        imp.project.kicad = Some(link);
        // KiCad's own models are found by their variable; the others go with the design. One that is
        // not there keeps its file name alone, as its folder tells of the computer it was on.
        let dir = std::mem::take(&mut imp.dir);
        let embedded = std::mem::take(&mut imp.embedded_models);
        fn name(file: &str) -> &str {
            file.rsplit(['/', '\\', ':']).next().unwrap_or_default()
        }
        let paths = kicad_paths();
        let env = |var: &str| std::env::var_os(var).map(PathBuf::from).or_else(|| paths.get(var).cloned());
        let mut missing = super::part_3d::embed_named(&mut imp.project, |file| (!stock_model(file) && !file.starts_with("kicad-embed://")).then(|| model_file(&dir, file, &env)), |file| Some(coppercraft_model::Model::kicad_tag(file)));
        missing.extend(super::part_3d::embed_embedded(&mut imp.project, |n| embedded.get(n).cloned(), |file| Some(coppercraft_model::Model::kicad_tag(file))));
        for body in imp.project.boards.iter_mut().flat_map(|b| &mut b.components).flat_map(|c| &mut c.footprint.bodies) {
            if let Some(stock) = stock_for(&body.file, &stock_there) {
                body.file = stock;
            } else if !stock_model(&body.file) {
                body.file = name(&body.file).to_string();
            }
        }
        missing.retain(|f| stock_for(f, &stock_there).is_none());
        if !missing.is_empty() {
            let mut names: Vec<&str> = missing.iter().map(|f| name(f)).collect();
            names.sort_unstable();
            names.dedup();
            let more = if names.len() > 5 { ", ..." } else { "" };
            imp.warnings.push(format!("{} 3D models could not be read as STEP files, so 3D shows those parts without them: {}{more}", missing.len(), names[..names.len().min(5)].join(", ")));
        }
        let out = super::imported::show(s, imp.project, &imp.warnings, &imp.info);
        super::imported::fill_library(s);
        Ok(out)
    });

cmd!(EXPORT_KICAD, "export.kicad", "KiCad Project", "Write the project into `dir` as a KiCad 10 project: .kicad_pro, schematics (a repeated sheet is one file with references for each channel; parts not fitted in the active variant are marked Do Not Populate), boards (with pours, nets, and every 3D model at its own offset, rotation and scale: the STEP files go in `<name>.3dshapes`, and standard chip footprints with none use KiCad's own), a footprint and symbol library, and a .kicad_dru for design rules. Each board after the first gets a .kicad_pro of its own for its net classes and rules, and libraries listed by a KiCad project already in `dir` stay listed. Each named variant writes whether its parts are fitted, in the bill of materials or the position files, or on the board, and each board whether its silk is cut at mask openings. `unmapped_rules` lists design rules KiCad cannot express and `warnings` lists panels, which are written without the boards on them, and what it could not write (copper, mask, sheet pictures, a part not fitted in only some channels of a repeated sheet) and the nets KiCad will join or leave apart (signal harnesses, names used by more than one net, hidden pins), naming the parts and nets (nothing is dropped silently). Refused while a polygon pour is out of date (repour first). Refused when the Altium import could not hold a pad, via or hole of a board (pcb.drc lists them as import_loss), as the copper or holes would be wrong: start from the original Altium project, or give `export_anyway: true` to write them as they are, with those in `warnings`. A relative `dir` is taken from the project's folder (or the working folder when unsaved). `list` gives each file written with its size and whether it replaces one in `dir`, and with `preview: true` nothing is written and `dir` is not made. `removed` lists `.ccset` settings sidecars an earlier export wrote that this run no longer writes (with `preview: true`, they stay and `removed` lists what would go). A project imported from KiCad exports from its original files when they are unchanged or kept beside its `.ccprj`, keeping every file that was not edited byte for byte: then `kept_original` is true and `unwritten` lists what of the design they do not say.", edits: false, effect: Files,
    example: json!({"dir": "kicad", "name": "MyBoard"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { dir: std::path::PathBuf, #[serde(default)] name: String, #[serde(default)] export_anyway: bool, #[serde(default)] preview: bool }
        let a: A = params("export.kicad", v)?;
        let dir = from_project(s.path.as_deref(), &a.dir);
        let name = if a.name.is_empty() { s.project.name.clone() } else { a.name };
        // Every board is checked before the first file is written.
        for (i, b) in s.project.boards.iter().enumerate() {
            // KiCad plots the stored fill, so an old one would be copper on the fab files.
            if let Some(why) = coppercraft_pour::out_of_date(&s.project, i) {
                return Err(Error::Refused(why));
            }
            // KiCad would draw a via on a layer the stack lacks as going right through.
            coppercraft_gerber::check_vias(b).map_err(Error::Refused)?;
        }
        let not_held: Vec<String> = s.project.boards.iter().flat_map(|b| b.not_held.iter().cloned()).collect();
        super::bom_checks::stop_copper(&not_held, a.export_anyway)?;
        let project = coppercraft_model::panel::with_text(&s.project, true);
        let mut extra = vec![];
        let originals = match super::kicad_keep::originals(s, &dir) {
            Ok(o) => o,
            Err(e) => {
                extra.push(e);
                None
            }
        };
        enum Made {
            New(Box<coppercraft_kicad::Files>),
            Kept(coppercraft_kicad::save::Saved),
        }
        let sidecars = coppercraft_kicad::settings_names(&project, &name);
        if dir.is_dir() {
            for sidecar in &sidecars {
                coppercraft_kicad::save::Extra::read_checked(&dir.join(sidecar)).map_err(Error::Refused)?;
            }
        }
        let mut keep = vec!["sym-lib-table", "fp-lib-table", "design-block-lib-table"];
        keep.extend(sidecars.iter().map(String::as_str));
        let (made, list, removed) = super::staged::export(&dir, &keep, a.preview, |out| {
            if let Some(o) = &originals {
                match coppercraft_kicad::save::save_into(&project, &o.source, &o.read, out) {
                    Ok(saved) => return Ok(Made::Kept(saved)),
                    Err(e) => extra.push(e),
                }
            }
            coppercraft_kicad::write_project(&project, out, &name).map(|f| Made::New(Box::new(f))).map_err(|e| format!("could not write the KiCad project to {}: {e}", dir.display()))
        })?;
        let base = |p: &std::path::Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut out = match made {
            Made::New(mut f) => {
                // KiCad has no embedded boards: a panel is written with its outline and rails alone.
                for b in s.project.boards.iter().filter(|b| !b.arrays.is_empty()) {
                    let mut boards: Vec<String> = b.arrays.iter().map(|a| format!("`{}`", a.child)).collect();
                    boards.sort();
                    boards.dedup();
                    f.warnings.push(format!("panel `{}` is written without the boards on it ({}): order the panel from export.gerbers or outjob.run instead", b.name, boards.join(", ")));
                }
                f.warnings.extend(super::padvia::kicad_pads_warning(&s.project));
                f.warnings.extend(extra);
                json!({
                    "dir": dir,
                    "project": base(&f.project),
                    "boards": f.boards.iter().map(|p| base(p)).collect::<Vec<_>>(),
                    "schematics": f.schematics.iter().map(|p| base(p)).collect::<Vec<_>>(),
                    "rules": f.rules.as_deref().map(base),
                    "unmapped_rules": f.unmapped_rules,
                    "warnings": f.warnings,
                    "list": list,
                    "removed": removed,
                })
            }
            Made::Kept(saved) => {
                let names = |ext: &str| -> Vec<String> {
                    let mut v: Vec<String> = saved.files.iter().filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))).map(|p| base(p)).collect();
                    v.sort();
                    v
                };
                let unwritten: Vec<serde_json::Value> = saved.unwritten.iter().map(|u| json!({"file": u.file, "object": u.object, "what": u.what})).collect();
                let mut warnings = saved.warnings;
                warnings.extend(extra);
                json!({
                    "dir": dir,
                    "project": names("kicad_pro").into_iter().next().unwrap_or_default(),
                    "boards": names("kicad_pcb"),
                    "schematics": names("kicad_sch"),
                    "rules": names("kicad_dru").into_iter().next(),
                    "unmapped_rules": Vec::<String>::new(),
                    "warnings": warnings,
                    "list": list,
                    "removed": removed,
                    "kept_original": true,
                    "unwritten": unwritten,
                })
            }
        };
        if a.preview {
            out["preview"] = json!(true);
        }
        Ok(out)
    });

#[cfg(test)]
mod tests {
    use serde_json::json;
    use std::collections::BTreeSet;

    #[test]
    fn compares_an_export_with_one_of_a_changed_design() {
        let dir = std::env::temp_dir().join(format!("coppercraft-compare-kicad-{}", std::process::id()));
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("export.kicad", json!({"dir": dir.join("a"), "name": "Demo"})).unwrap();
        s.run("export.kicad", json!({"dir": dir.join("b"), "name": "Demo"})).unwrap();
        let both = json!({"a": dir.join("a"), "b": dir.join("b/Demo.kicad_pro")});
        assert_eq!(s.run("project.compare_kicad", both.clone()).unwrap(), json!({"same": true, "count": 0, "changes": []}));
        std::fs::remove_file(dir.join("b/sym-lib-table")).unwrap();
        let r = s.run("project.compare_kicad", both).unwrap();
        assert_eq!((r["count"].as_u64(), r["changes"][0]["change"].as_str()), (Some(1), Some("removed")));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn oversized_kicad_files_are_refused_by_import_and_compare_without_changing_the_project() {
        let dir = std::env::temp_dir().join(format!("coppercraft-kicad-large-command-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let big = dir.join("Big.kicad_pcb");
        let file = std::fs::File::create(&big).unwrap();
        file.set_len((1u64 << 30) + 1).unwrap();
        drop(file);
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "Mine"})).unwrap();
        let before = (s.project.clone(), s.dirty, s.edits);
        let e = s.run("project.import_kicad", json!({"path": &big})).unwrap_err().to_string();
        assert!(e.contains("Big.kicad_pcb") && e.contains("limit") && e.contains("import again"), "{e}");
        assert_eq!((&s.project, s.dirty, s.edits), (&before.0, before.1, before.2), "a refused import changes nothing");
        let small = dir.join("Small.kicad_pcb");
        std::fs::write(&small, "(kicad_pcb (version 20260206))\n").unwrap();
        let e = s.run("project.compare_kicad", json!({"a": &small, "b": &big})).unwrap_err().to_string();
        assert!(e.contains("Big.kicad_pcb") && e.contains("limit"), "{e}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn keeps_a_project_design_block_library_table_in_the_export_list() {
        let dir = std::env::temp_dir().join(format!("coppercraft-kicad-blocks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let table = "(design_block_lib_table\n  (version 7)\n  (lib (name \"blocks\")(type \"KiCad\")(uri \"${KIPRJMOD}/libs/blocks.kicad_blocks\")(options \"\")(descr \"\"))\n)\n";
        std::fs::write(dir.join("design-block-lib-table"), table).unwrap();
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let r = s.run("export.kicad", json!({"dir": &dir, "name": "Demo"})).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("design-block-lib-table")).unwrap(), table);
        assert!(r["list"].as_array().unwrap().iter().any(|f| f["name"] == "design-block-lib-table" && f["replaces"] == json!(true)), "{r}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn exports_a_board_and_reports_the_files() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let dir = std::env::temp_dir().join(format!("coppercraft-export-kicad-{}", std::process::id()));
        let r = s.run("export.kicad", json!({"dir": dir, "name": "Demo"})).unwrap();
        assert_eq!(r["project"], "Demo.kicad_pro");
        assert_eq!(r["boards"][0], "Demo.kicad_pcb");
        assert!(dir.join("Demo.kicad_pcb").exists());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_kicad_project_opens_as_a_new_design_and_a_wrong_file_changes_nothing() {
        let dir = std::env::temp_dir().join(format!("coppercraft-open-kicad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("mine.step"), "ISO-10303-21;\nEND-ISO-10303-21;\n").unwrap();
        let model = |file: &str| format!("(model \"{file}\" (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0)))");
        let board = format!(
            "(kicad_pcb (version 20260206) (generator \"pcbnew\") (general (thickness 1.6)) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))
              (footprint \"L:R\" (layer \"F.Cu\") (uuid \"a\") (at 10 10) (property \"Reference\" \"R1\" (at 0 0) (layer \"F.SilkS\") (uuid \"b\"))
                (pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\") (net \"VIN\") (uuid \"c\")) {} {} {})
              (segment (start 10 10) (end 12 10) (width 0.2) (layer \"F.Cu\") (net \"VIN\") (uuid \"d\"))
              (gr_rect (start 0 0) (end 20 20) (stroke (width 0.1) (type solid)) (fill no) (layer \"Edge.Cuts\") (uuid \"e\")))",
            model("${KIPRJMOD}/mine.step"), model("${KIPRJMOD}/gone.step"), model("${KICAD10_3DMODEL_DIR}/X.3dshapes/X.step")
        );
        std::fs::write(dir.join("Demo.kicad_pcb"), &board).unwrap();
        std::fs::write(dir.join("Demo.kicad_pro"), "{}").unwrap();
        let mut s = crate::session();
        let r = s.run("project.import_kicad", json!({"path": dir})).unwrap();
        assert_eq!((&r["name"], &r["boards"], &r["board_components"], &r["tracks"], &r["nets"]), (&json!("Demo"), &json!(1), &json!(1), &json!(1), &json!(1)), "{r}");
        assert!(s.dirty && s.path.is_none());
        let bodies = &s.project.boards[0].components[0].footprint.bodies;
        assert!(bodies[0].model.is_some() && bodies[0].file.is_empty() && s.project.models.len() == 1);
        assert!(bodies[1].model.is_none() && bodies[1].file == "gone.step" && bodies[2].file.starts_with("${KICAD10_3DMODEL_DIR}"));
        let said: Vec<&str> = r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).filter(|w| w.contains("STEP")).collect();
        assert!(said.len() == 1 && said[0].starts_with("1 3D models") && said[0].contains("gone.step"), "{said:?}");
        assert_eq!(std::fs::read_to_string(dir.join("Demo.kicad_pcb")).unwrap(), board);

        let mut bare = s.project.clone();
        bare.kicad = None;
        let text = serde_json::to_string(&bare).unwrap();
        assert!(!text.contains(dir.file_name().unwrap().to_str().unwrap()), "the design holds the folder it came from");
        s.run("project.save_as", json!({"path": dir.join("ours")})).unwrap();
        let mut again = crate::session();
        again.run("project.open", json!({"path": s.path})).unwrap();
        assert!(again.project.boards == s.project.boards, "a saved import opens as it was, with where each object came from");

        let before = s.project.clone();
        std::fs::write(dir.join("Demo.kicad_pcb"), &board[..board.len() / 2]).unwrap();
        for (file, says) in [("Demo.kicad_pro", "damaged"), ("none.kicad_pcb", "not there"), ("mine.step", ".kicad_pro")] {
            let e = s.run("project.import_kicad", json!({"path": dir.join(file)})).unwrap_err().to_string();
            assert!(e.contains(says), "{file}: {e}");
            assert!(s.project == before, "{file}");
        }
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_kicad_import_remembers_its_originals_and_their_fingerprints() {
        let dir = std::env::temp_dir().join(format!("coppercraft-kicad-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut made = crate::session();
        made.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let kicad = dir.join("kicad");
        made.run("export.kicad", json!({"dir": &kicad, "name": "Demo"})).unwrap();
        let pro = kicad.join("Demo.kicad_pro").canonicalize().unwrap();
        let mut s = crate::session();
        s.run("project.import_kicad", json!({"path": &pro})).unwrap();
        let link = s.project.kicad.clone().expect("the import remembers its KiCad project");
        // Windows spells a canonical path `\\?\C:\...`, which the link does not keep.
        assert_eq!(link.path.canonicalize().unwrap(), pro);
        assert!(link.files.contains_key("Demo.kicad_pro") && link.files.contains_key("Demo.kicad_pcb"), "{:?}", link.files.keys().collect::<Vec<_>>());
        assert!(link.differs(&pro).is_empty());
        // The link's files are those save_into compares with: saving back into the originals finds them as imported.
        let saved = coppercraft_kicad::save::save_into(&s.project, &link.path, &link.files, &dir.join("saved")).unwrap();
        assert!(saved.changed.is_empty(), "{:?}", saved.changed);
        let file = kicad.join("Copper.ccprj");
        s.run("project.save", json!({"path": &file})).unwrap();
        let mut again = crate::session();
        again.run("project.open", json!({"path": &file})).unwrap();
        assert_eq!(again.project.kicad.as_ref(), Some(&link), "a relative link opens as it was");
        // Save As keeps the link, by its path rules for the new folder.
        s.run("project.save_as", json!({"path": dir.join("copy/Copy.ccprj")})).unwrap();
        let copy = std::fs::read_to_string(dir.join("copy/Copy.ccprj")).unwrap();
        assert!(copy.contains(r#""kicad":{"path":"Demo.kicad_pro","elsewhere":true,"files":{"#), "{copy}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A model that is read goes with the design; of one that is not, only the file name does.
    #[test]
    fn the_folders_of_3d_models_stay_out_of_the_design() {
        let top = std::env::temp_dir().join(format!("coppercraft-kicad-models-{}", std::process::id()));
        let dir = top.join("board");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for f in ["board/sub/a.step", "board/sub/b.step", "board/sub/c.step", "outside.step"] {
            std::fs::write(top.join(f), format!("ISO-10303-21;\n/* {f} */\nEND-ISO-10303-21;\n")).unwrap();
        }
        let whole = dir.join("sub/c.step").to_string_lossy().replace('\\', "/");
        let read = [
            "sub/a.step", "${KIPRJMOD}/sub/b.step", &whole,
            "../outside.step", "${KIPRJMOD}/../outside.step", "sub/../../outside.step", "..\\outside.step", "${KIPRJMOD}/../outside.wrl",
        ];
        let not = [
            "/Users/ann/Private Client/m0.step", "C:\\Users\\ann\\Private Client\\m1.step", "\\\\server\\Private Client\\m2.step", "~/Private Client/m3.step",
            "${ANNS_MODELS}/Private Client/m4.step", "${KICAD10_3DMODEL_DIR}/../Private Client/m5.step", "${KIPRJMOD}/Private Client/m6.step", "Private Client/m7.step",
            "../Private Client/m8.step",
        ];
        let models: String = read.iter().chain(&not).map(|f| format!("(model \"{}\" (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0)))", f.replace('\\', "\\\\"))).collect();
        std::fs::write(dir.join("Demo.kicad_pcb"), format!(
            "(kicad_pcb (version 20260206) (generator \"pcbnew\") (general (thickness 1.6)) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))
              (footprint \"L:R\" (layer \"F.Cu\") (uuid \"a\") (at 10 10) (property \"Reference\" \"R1\" (at 0 0) (layer \"F.SilkS\") (uuid \"b\")) {models}))"
        )).unwrap();
        let mut s = crate::session();
        s.run("project.import_kicad", json!({"path": dir.join("Demo.kicad_pcb")})).unwrap();
        let bodies = &s.project.boards[0].components[0].footprint.bodies;
        assert!(bodies.len() == read.len() + not.len() && bodies[..read.len()].iter().all(|b| b.model.is_some() && b.file.is_empty()));
        let names: Vec<&str> = bodies[read.len()..].iter().map(|b| b.file.as_str()).collect();
        assert_eq!(names, ["m0.step", "m1.step", "m2.step", "m3.step", "m4.step", "m5.step", "m6.step", "m7.step", "m8.step"]);
        assert!(bodies[read.len()..].iter().all(|b| b.model.is_none()));
        s.run("project.save_as", json!({"path": top.join("ours")})).unwrap();
        let saved = s.path.clone().unwrap();
        let mut boards = 0;
        for f in std::fs::read_dir(saved.parent().unwrap()).unwrap().flatten().map(|f| f.path()).filter(|f| f.extension().is_some_and(|e| e == "ccpcb")) {
            let text = std::fs::read_to_string(&f).unwrap();
            boards += 1;
            for no in ["Private Client", "ann", "server", "ANNS_MODELS", "KIPRJMOD", "..", "coppercraft-kicad-models"] {
                assert!(!text.contains(no), "{no} is in the saved board");
            }
        }
        assert_eq!(boards, 1);
        std::fs::remove_dir_all(top).ok();
    }

    /// A sheet with two resistors in a row, the second in another footprint.
    fn two_resistors() -> String {
        let pin = |n: u8, x: i32, turn: i32| format!("(pin passive line (at {x} 0 {turn}) (length 1.27) (name \"~\") (number \"{n}\"))");
        let part = |r: &str, x: f64, footprint: &str| format!("(symbol (lib_id \"L:R\") (at {x} 50.8 0) (unit 1) (in_bom yes) (on_board yes) (dnp no) (uuid \"s{r}\") (property \"Reference\" \"{r}\" (at 0 0 0)) (property \"Value\" \"1k\" (at 0 0 0)) (property \"Footprint\" \"L:{footprint}\" (at 0 0 0)) (instances (project \"Demo\" (path \"/top\" (reference \"{r}\") (unit 1)))))");
        let label = |x: f64, name: &str| format!("(global_label \"{name}\" (shape input) (at {x} 50.8 0) (uuid \"g{x}\"))");
        format!(
            "(kicad_sch (version 20260306) (generator \"eeschema\") (uuid \"top\") (paper \"A4\")
              (lib_symbols (symbol \"L:R\" (in_bom yes) (on_board yes) (property \"Reference\" \"R\" (at 0 0 0)) (property \"Value\" \"R\" (at 0 0 0)) (symbol \"R_1_1\" {} {})))
              {} {} {} {} {} (sheet_instances (path \"/\" (page \"1\"))))",
            pin(1, 0, 0), pin(2, 10, 180), part("R1", 50.8, "R_0402"), part("R2", 60.8, "R_0603"), label(50.8, "VIN"), label(60.8, "MID"), label(70.8, "VIN")
        )
    }

    #[test]
    fn an_imported_board_already_matches_its_sheets() {
        let dir = std::env::temp_dir().join(format!("coppercraft-kicad-in-step-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let part = |r: &str, name: &str, x: i32, rest: &str| format!(
            "(footprint \"L:{name}\" (layer \"F.Cu\") (uuid \"f{r}{x}\") (at {x} 10) {rest} (property \"Reference\" \"{r}\" (at 0 0) (layer \"F.SilkS\") (uuid \"r{r}{x}\")) (property \"Value\" \"1k\" (at 0 0) (layer \"F.Fab\") (uuid \"v{r}{x}\"))"
        );
        let pad = |n: u8, x: f64, net: &str| format!("(pad \"{n}\" smd rect (at {x} 0) (size 0.5 0.5) (layers \"F.Cu\") (net \"{net}\") (uuid \"p{n}{x}{net}\"))");
        let board = format!(
            "(kicad_pcb (version 20260206) (generator \"pcbnew\") (general (thickness 1.6)) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))
              {} {} {}) {} {} {}) {} {}) {} (attr board_only exclude_from_pos_files exclude_from_bom)))",
            part("R1", "R_0402", 5, "(path \"/sR1\")"), pad(1, -0.5, "VIN"), pad(2, 0.5, "MID"),
            part("R2", "R_0603", 10, "(path \"/sR2\")"), pad(1, -0.8, "MID"), pad(2, 0.8, "VIN"),
            part("H1", "Hole", 15, ""), pad(1, 0.0, "VIN"),
            part("REF**", "Logo", 18, "")
        );
        std::fs::write(dir.join("Demo.kicad_pcb"), board).unwrap();
        std::fs::write(dir.join("Demo.kicad_sch"), two_resistors()).unwrap();
        std::fs::write(dir.join("Demo.kicad_pro"), "{}").unwrap();
        let mut s = crate::session();
        let r = s.run("project.import_kicad", json!({"path": dir})).unwrap();
        assert_eq!((&r["sheets"], &r["board_components"]), (&json!(1), &json!(4)), "{r}");
        let up = s.run("pcb.update_from_schematic", json!({"preview": true})).unwrap();
        assert_eq!((&up["changes"], &up["no_footprint"], &up["warnings"]), (&json!([]), &json!([]), &json!([])), "{up}");
        let was = s.project.boards[0].clone();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        assert!(s.project.boards[0].components == was.components, "the hole and the logo stay, with their nets");

        // KiCad's global labels are repeated, and their shape is not a direction.
        let erc = s.run("sch.erc", json!({})).unwrap();
        let kinds: Vec<&str> = erc["violations"].as_array().unwrap().iter().filter_map(|v| v["kind"].as_str()).collect();
        assert!(!kinds.iter().any(|k| ["duplicate_ports", "similar_objects", "connection_problem"].contains(k)), "{kinds:?}");

        // One symbol in two footprints is two parts of the project's library.
        s.run("project.save_as", json!({"path": dir.join("ours")})).unwrap();
        s.run("sch.design.make_schematic_library", json!({})).unwrap();
        let mut own: Vec<&str> = s.library.parts.iter().filter(|p| s.project_parts.contains(&p.id)).map(|p| p.footprint.name.as_str()).collect();
        own.sort_unstable();
        assert_eq!(own, ["R_0402", "R_0603"]);
        s.run("project.save", json!({})).unwrap();
        let mut again = crate::session();
        again.run("project.open", json!({"path": s.path})).unwrap();
        assert!(again.project.boards == s.project.boards && again.project.sheets == s.project.sheets);
        std::fs::remove_dir_all(dir).ok();
    }

    /// The project library is filled on import, so Update from Library has nothing to change.
    #[test]
    fn a_fresh_kicad_import_fills_the_library_and_updates_change_nothing() {
        let dir = std::env::temp_dir().join(format!("coppercraft-kicad-library-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let part = |r: &str, name: &str, x: i32, path: &str| format!(
            "(footprint \"L:{name}\" (layer \"F.Cu\") (uuid \"f{r}\") (at {x} 10) (path \"{path}\") (property \"Reference\" \"{r}\" (at 0 0) (layer \"F.SilkS\") (uuid \"r{r}\")) (property \"Value\" \"1k\" (at 0 0) (layer \"F.Fab\") (uuid \"v{r}\"))"
        );
        let pad = |n: u8, x: f64, net: &str| format!("(pad \"{n}\" smd rect (at {x} 0) (size 0.5 0.5) (layers \"F.Cu\") (net \"{net}\") (uuid \"p{n}{x}{net}\"))");
        let board = format!(
            "(kicad_pcb (version 20260206) (generator \"pcbnew\") (general (thickness 1.6)) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))
              {} {} {}) {} {} {}))",
            part("R1", "R_0402", 5, "/sR1"), pad(1, -0.5, "VIN"), pad(2, 0.5, "MID"),
            part("R2", "R_0603", 10, "/sR2"), pad(1, -0.8, "MID"), pad(2, 0.8, "VIN"),
        );
        std::fs::write(dir.join("Demo.kicad_pcb"), board).unwrap();
        std::fs::write(dir.join("Demo.kicad_sch"), two_resistors()).unwrap();
        std::fs::write(dir.join("Demo.kicad_pro"), "{}").unwrap();
        let mut s = crate::session();
        s.run("project.import_kicad", json!({"path": dir})).unwrap();
        let mut ids = s.project_parts.clone();
        ids.sort();
        assert_eq!(ids, ["R-R_0402", "R-R_0603"], "the placed parts are in the project library");
        let up = s.run("pcb.tools.update_from_library", json!({"designators": ["R1", "R2"]})).unwrap();
        assert_eq!((&up["changes"], &up["missing"], &up["count"]), (&json!([]), &json!([]), &json!(0)), "{up}");
        let sym = s.run("library.update_symbols", json!({})).unwrap();
        assert_eq!((&sym["changes"], &sym["missing_parts"], &sym["count"]), (&json!([]), &json!([]), &json!(0)), "{sym}");
        s.run("project.save", json!({"path": dir.join("ours/ours.ccprj")})).unwrap();
        let saved = coppercraft_parts::cclib::load(&dir.join("ours/ours.cclib")).unwrap();
        assert_eq!(saved.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["R-R_0402", "R-R_0603"]);
        let mut again = crate::session();
        again.run("project.open", json!({"path": dir.join("ours/ours.ccprj")})).unwrap();
        let up = again.run("pcb.tools.update_from_library", json!({"designators": ["R1", "R2"]})).unwrap();
        assert_eq!((&up["changes"], &up["missing"], &up["count"]), (&json!([]), &json!([]), &json!(0)), "{up}");
        let sym = again.run("library.update_symbols", json!({})).unwrap();
        assert_eq!((&sym["changes"], &sym["missing_parts"], &sym["count"]), (&json!([]), &json!([]), &json!(0)), "{sym}");
        std::fs::remove_dir_all(dir).ok();
    }

    /// A project's own copy of a KiCad model that is not there is the one KiCad has.
    #[test]
    fn a_missing_copy_of_a_kicad_model_is_kicads_own() {
        let has = |p: &str| p == "${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0402.wrl";
        let stock = |f: &str| super::stock_for(f, &has);
        let r = Some("${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0402.wrl".to_string());
        for f in ["${KIPRJMOD}/../libs/Resistor_SMD.3dshapes/R_0402.wrl", "C:\\libs\\Resistor_SMD.3dshapes\\R_0402.wrl", "${MINE}/Resistor_SMD.3dshapes/R_0402.wrl"] {
            assert_eq!(stock(f), r, "{f}");
        }
        for f in ["", "R_0402.wrl", "libs/R_0402.wrl", "libs/Resistor_SMD.3dshapes/mine.step"] {
            assert_eq!(stock(f), None, "{f}");
        }
        assert_eq!(stock("${KISYS3DMOD}/Old.3dshapes/Gone.wrl").as_deref(), Some("${KICAD10_3DMODEL_DIR}/Old.3dshapes/Gone.wrl"));
    }

    #[test]
    fn the_folders_set_in_kicad_are_read_from_its_settings() {
        let paths = super::paths_in(r#"{"environment": {"vars": {"MY_MODELS": "/m", "ODD": 1}}}"#);
        assert_eq!(paths.into_iter().collect::<Vec<_>>(), [("MY_MODELS".to_string(), std::path::PathBuf::from("/m"))]);
        for none in ["", "{}", r#"{"environment": {"vars": null}}"#] {
            assert!(super::paths_in(none).is_empty());
        }
    }

    fn model_tag(file: &str, extra: &str) -> String {
        format!("(model \"{file}\" {extra} (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0)))")
    }

    fn board_with_models(models: &[String]) -> String {
        let parts: String = models.iter().enumerate().map(|(i, m)| format!(
            "(footprint \"L:P{i}\" (layer \"F.Cu\") (uuid \"u{i}\") (at {} 10) (property \"Reference\" \"R{}\" (at 0 0) (layer \"F.SilkS\") (uuid \"v{i}\")) (pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\") (uuid \"p{i}\")) {m})",
            10 * (i + 1), i + 1
        )).collect();
        format!("(kicad_pcb (version 20260206) (generator \"pcbnew\") (general (thickness 1.6)) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user)) {parts})")
    }

    #[test]
    fn model_file_expands_variables_and_finds_files_in_the_project() {
        let dir = std::env::temp_dir().join(format!("coppercraft-kicad-model-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let elsewhere = dir.join("elsewhere");
        std::fs::create_dir_all(dir.join("3d")).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        let env = |name: &str| (name == "MY_MODELS").then(|| elsewhere.clone());
        assert_eq!(std::path::PathBuf::from(super::model_file(&dir, "${MY_MODELS}/a.step", &env)), elsewhere.join("a.step"));
        assert_eq!(super::model_file(&dir, "${MY_MODELS}/../a.step", &env), "${MY_MODELS}/../a.step");
        assert_eq!(super::model_file(&dir, "${OTHER}/a.step", &env), "${OTHER}/a.step");
        assert_eq!(super::model_file(&dir, "${KICAD8_3DMODEL_DIR}/R.3dshapes/R.step", &env), "${KICAD8_3DMODEL_DIR}/R.3dshapes/R.step");
        let inside = dir.join("elsewhere/a.step").to_string_lossy().into_owned();
        std::fs::write(dir.join("elsewhere/a.step"), "x").unwrap();
        assert_eq!(super::model_file(&dir, &inside, &env), inside);
        std::fs::write(dir.join("file.step"), "x").unwrap();
        let not_folder = |name: &str| (name == "A_FILE").then(|| dir.join("file.step"));
        assert_eq!(super::model_file(&dir, "${A_FILE}/a.step", &not_folder), "${A_FILE}/a.step");
        std::fs::write(dir.join("3d/found.step"), "x").unwrap();
        let gone = dir.join("missing/found.step").to_string_lossy().into_owned();
        assert_eq!(std::path::PathBuf::from(super::model_file(&dir, &gone, &env)), dir.join("3d/found.step"));
        assert_eq!(std::path::PathBuf::from(super::model_file(&dir, "C:\\Users\\me\\found.step", &env)), dir.join("3d/found.step"));
        std::fs::write(dir.join("found.step"), "x").unwrap();
        assert_eq!(super::model_file(&dir, &gone, &env), gone);
        std::fs::remove_dir_all(dir).ok();
    }

    const EMBEDDED_STEP: &str = "KLUv/QRghQEAZAJJU08tMTAzMDMtMjE7CkhFQURFUjsKRU5EU0VDOwpEQVRBRU5ELQIAU0migOcTvJ1J5A==";

    #[test]
    fn hidden_models_are_said_once_and_embedded_ones_are_found() {
        let dir = std::env::temp_dir().join(format!("coppercraft-kicad-hidden-models-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let board = board_with_models(&[
            model_tag("one.step", "(hide yes)"),
            model_tag("two.step", "(hide yes)"),
            model_tag("kicad-embed://in.step", ""),
        ]);
        let at = board.rfind(')').unwrap();
        let embed = format!("(embedded_files (file (name \"in.step\") (type model) (data |{EMBEDDED_STEP}|)))");
        let board = format!("{}{})", &board[..at], embed);
        std::fs::write(dir.join("Demo.kicad_pcb"), board).unwrap();
        std::fs::write(dir.join("Demo.kicad_pro"), "{}").unwrap();
        let mut s = crate::session();
        let r = s.run("project.import_kicad", json!({"path": dir})).unwrap();
        let said: Vec<&str> = r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).collect();
        let why: Vec<&str> = said.iter().copied().filter(|w| w.contains("3D models were left out")).collect();
        assert_eq!(why.len(), 1, "{why:?}");
        assert!(why[0].contains("they are hidden in KiCad") && why[0].contains("one.step") && why[0].contains("two.step"), "{why:?}");
        assert!(!said.iter().any(|w| w.contains("could not be read as STEP")), "{said:?}");
        let body = &s.project.boards[0].components.iter().find(|c| c.designator == "R3").unwrap().footprint.bodies[0];
        assert!(body.model.is_some() && body.file.is_empty());
        assert_eq!(s.project.models[0].step, b"ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn variable_and_embedded_models_are_found_and_missing_ones_are_listed_together() {
        let top = std::env::temp_dir().join(format!("coppercraft-kicad-var-embed-{}", std::process::id()));
        let dir = top.join("board");
        let _ = std::fs::remove_dir_all(&top);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("here.step"), "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n").unwrap();
        let board = board_with_models(&[
            model_tag("${KIPRJMOD}/here.step", ""),
            model_tag("${KIPRJMOD}/gone.step", ""),
            model_tag("kicad-embed://in.step", ""),
            model_tag("kicad-embed://missing.step", ""),
        ]);
        let at = board.rfind(')').unwrap();
        let embed = format!("(embedded_files (file (name \"in.step\") (type model) (data |{EMBEDDED_STEP}|)))");
        std::fs::write(dir.join("Demo.kicad_pcb"), format!("{}{})", &board[..at], embed)).unwrap();
        std::fs::write(dir.join("Demo.kicad_pro"), "{}").unwrap();
        let mut s = crate::session();
        let r = s.run("project.import_kicad", json!({"path": dir})).unwrap();
        for d in ["R1", "R3"] {
            let b = &s.project.boards[0].components.iter().find(|c| c.designator == d).unwrap().footprint.bodies[0];
            assert!(b.model.is_some() && b.file.is_empty(), "{d}");
        }
        for d in ["R2", "R4"] {
            let b = &s.project.boards[0].components.iter().find(|c| c.designator == d).unwrap().footprint.bodies[0];
            assert!(b.model.is_none(), "{d}");
        }
        assert_eq!(s.project.boards[0].components.iter().find(|c| c.designator == "R4").unwrap().footprint.bodies[0].file, "missing.step");
        let said: Vec<&str> = r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).collect();
        let missing: Vec<&str> = said.iter().copied().filter(|w| w.contains("could not be read as STEP")).collect();
        assert_eq!(missing.len(), 1, "{missing:?}");
        assert!(missing[0].starts_with("2 3D models") && missing[0].ends_with(": gone.step, missing.step"), "{}", missing[0]);
        std::fs::remove_dir_all(top).ok();
    }

    #[test]
    fn models_beside_the_project_and_absolute_ones_are_found() {
        let top = std::env::temp_dir().join(format!("coppercraft-kicad-model-search-{}", std::process::id()));
        let dir = top.join("board");
        let _ = std::fs::remove_dir_all(&top);
        std::fs::create_dir_all(dir.join("lib")).unwrap();
        std::fs::create_dir_all(dir.join("3d")).unwrap();
        let step = "ISO-10303-21;\nEND-ISO-10303-21;\n";
        for f in ["board/lib/inside.step", "board/3d/found.step", "outside.step"] {
            std::fs::write(top.join(f), step).unwrap();
        }
        let quoted = |p: &std::path::Path| p.to_string_lossy().replace('\\', "\\\\");
        let inside = quoted(&dir.join("lib/inside.step"));
        let gone = quoted(&top.join("nowhere/found.step"));
        let abs_outside = quoted(&top.join("nowhere/outside.step"));
        let board = board_with_models(&[
            model_tag(&inside, ""),
            model_tag(&gone, ""),
            model_tag("../outside.step", ""),
            model_tag(&abs_outside, ""),
            model_tag(&quoted(&top.join("nowhere/zeta.step")), ""),
            model_tag(&quoted(&top.join("nowhere/alpha.step")), ""),
        ]);
        std::fs::write(dir.join("Demo.kicad_pcb"), board).unwrap();
        std::fs::write(dir.join("Demo.kicad_pro"), "{}").unwrap();
        let mut s = crate::session();
        let r = s.run("project.import_kicad", json!({"path": dir})).unwrap();
        for r in ["R1", "R2", "R3"] {
            let b = s.project.boards[0].components.iter().find(|c| c.designator == r).unwrap().footprint.bodies.first().unwrap();
            assert!(b.model.is_some() && b.file.is_empty(), "{r}");
        }
        let b = s.project.boards[0].components.iter().find(|c| c.designator == "R4").unwrap().footprint.bodies.first().unwrap();
        assert!(b.model.is_none() && b.file == "outside.step");
        assert_eq!(s.project.models.len(), 3);
        let said: Vec<&str> = r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).collect();
        let missing: Vec<&str> = said.iter().copied().filter(|w| w.contains("could not be read as STEP")).collect();
        assert_eq!(missing.len(), 1, "{missing:?}");
        assert!(missing[0].starts_with("3 3D models") && missing[0].ends_with(": alpha.step, outside.step, zeta.step"), "{}", missing[0]);
        std::fs::remove_dir_all(top).ok();
    }

    /// An imported part's models keep their bytes when saved unedited, and only what changed is written.
    #[test]
    fn saving_an_imported_project_keeps_its_models() {
        let top = std::env::temp_dir().join(format!("coppercraft-kicad-model-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let dir = top.join("board");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("mine.step"), "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n").unwrap();
        let model = |file: &str| format!("(model \"{file}\" (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0)))");
        let board = format!(
            "(kicad_pcb (version 20260206) (generator \"pcbnew\") (general (thickness 1.6)) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))
              (footprint \"L:R\" (layer \"F.Cu\") (uuid \"a\") (at 10 10) (property \"Reference\" \"R1\" (at 0 0) (layer \"F.SilkS\") (uuid \"b\"))
                (pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\") (uuid \"c\")) {} {}))",
            model("${KIPRJMOD}/mine.step"), model("${KICAD10_3DMODEL_DIR}/X.3dshapes/X.step")
        );
        std::fs::write(dir.join("Demo.kicad_pcb"), &board).unwrap();
        std::fs::write(dir.join("Demo.kicad_pro"), "{}").unwrap();
        let pro = dir.join("Demo.kicad_pro");
        let read = coppercraft_kicad::project::import_project(&pro).unwrap().read;
        let open = || {
            let mut s = crate::session();
            s.run("project.import_kicad", json!({"path": pro})).unwrap();
            assert_eq!(s.project.boards[0].components[0].footprint.bodies.len(), 2);
            assert_eq!(s.project.models.len(), 1);
            s
        };
        let save = |s: &crate::Session, name: &str| {
            let out = top.join(name);
            let saved = coppercraft_kicad::save::save_into(&s.project, &pro, &read, &out).unwrap();
            assert!(saved.unwritten.is_empty(), "{:?}", saved.unwritten);
            std::fs::read_to_string(out.join("Demo.kicad_pcb")).unwrap()
        };
        assert_eq!(save(&open(), "same"), board);
        for i in 0..2 {
            let mut s = open();
            s.project.boards[0].components[0].footprint.bodies.remove(i);
            let text = save(&s, &format!("gone{i}"));
            let (keep, lost) = if i == 0 {
                ("${KICAD10_3DMODEL_DIR}/X.3dshapes/X.step", "${KIPRJMOD}/mine.step")
            } else {
                ("${KIPRJMOD}/mine.step", "${KICAD10_3DMODEL_DIR}/X.3dshapes/X.step")
            };
            assert_eq!(text.matches("(model \"").count(), 1);
            assert!(text.contains(keep) && !text.contains(lost), "{i}: {text}");
        }
        for i in 0..2 {
            let mut s = open();
            s.project.boards[0].components[0].footprint.bodies[i].placement = Some(coppercraft_model::pcb::ModelPlacement { rotation: [90.0, 0.0, 0.0], ..Default::default() });
            let text = save(&s, &format!("turn{i}"));
            assert_eq!(text.matches("(model \"").count(), 2);
            assert_eq!(text.matches("(rotate (xyz -90 0 0))").count(), 1, "{text}");
            let other = if i == 0 { model("${KICAD10_3DMODEL_DIR}/X.3dshapes/X.step") } else { model("${KIPRJMOD}/mine.step") };
            assert!(text.contains(&other), "{i}: {text}");
        }
        // A model taken away and an unrelated one added: the new one never gets the old path.
        let swap = |file: &str, embedded: bool, name: &str| {
            let mut s = open();
            let id = s.project.new_id();
            let bodies = &mut s.project.boards[0].components[0].footprint.bodies;
            let mut new = bodies.remove(0);
            (new.origin, new.file, new.model) = (None, file.into(), embedded.then_some(id));
            bodies.push(new);
            if embedded {
                s.project.models.push(coppercraft_model::Model::new(id, "other.step".into(), b"ISO-10303-21; other".to_vec()));
            }
            let out = top.join(name);
            let saved = coppercraft_kicad::save::save_into(&s.project, &pro, &read, &out).unwrap();
            (std::fs::read_to_string(out.join("Demo.kicad_pcb")).unwrap(), format!("{:?}", saved.unwritten))
        };
        let (text, unwritten) = swap("${KIPRJMOD}/other.step", false, "file");
        assert!(text.contains("${KIPRJMOD}/other.step") && !text.contains("mine.step") && unwritten == "[]", "{unwritten} {text}");
        let (text, unwritten) = swap("", true, "embedded");
        assert!(unwritten.contains("3D model") && unwritten.contains("R1") && !text.contains("other.step"), "{unwritten} {text}");
        std::fs::remove_dir_all(top).ok();
    }

    /// A part with a model inside the board file and one beside it keeps both through an edit, a
    /// save and another import, the embedded one byte for byte.
    #[test]
    fn an_edited_part_keeps_its_embedded_model_and_its_file_model() {
        let top = std::env::temp_dir().join(format!("coppercraft-kicad-embed-edit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let dir = top.join("board");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("mine.step"), "ISO-10303-21;\nEND-ISO-10303-21;\n").unwrap();
        let board = board_with_models(&[model_tag("kicad-embed://in.step", ""), model_tag("${KIPRJMOD}/mine.step", "")]);
        let at = board.rfind(')').unwrap();
        let embed = format!("(embedded_files (file (name \"in.step\") (type model) (data |{EMBEDDED_STEP}|)))");
        std::fs::write(dir.join("Demo.kicad_pcb"), format!("{}{})", &board[..at], embed)).unwrap();
        std::fs::write(dir.join("Demo.kicad_pro"), "{}").unwrap();
        let open = |at: &std::path::Path| {
            let mut s = crate::session();
            s.run("project.import_kicad", json!({"path": at})).unwrap();
            s
        };
        // Each part of the board here has one of the models.
        let held = |s: &crate::Session| {
            s.project.boards[0].components.iter().map(|c| {
                let b = &c.footprint.bodies;
                let bytes = |id| s.project.models.iter().find(|m| Some(m.id) == id).map(|m| m.step.clone());
                (c.designator.clone(), b.len(), b.iter().map(|b| (b.file.clone(), bytes(b.model))).collect::<Vec<_>>())
            }).collect::<Vec<_>>()
        };
        let pro = dir.join("Demo.kicad_pro");
        let read = coppercraft_kicad::project::import_project(&pro).unwrap().read;
        let mut s = open(&dir);
        let before = held(&s);
        for c in &mut s.project.boards[0].components {
            c.placement.at.x += 1_000_000;
            c.footprint.bodies.iter_mut().for_each(|b| b.placement = Some(coppercraft_model::pcb::ModelPlacement { rotation: [90.0, 0.0, 0.0], ..Default::default() }));
        }
        let out = top.join("saved");
        let saved = coppercraft_kicad::save::save_into(&s.project, &pro, &read, &out).unwrap();
        assert!(saved.unwritten.is_empty(), "{:?}", saved.unwritten);
        let text = std::fs::read_to_string(out.join("Demo.kicad_pcb")).unwrap();
        assert!(text.contains(&embed) && text.contains("kicad-embed://in.step") && text.contains("${KIPRJMOD}/mine.step"), "{text}");
        std::fs::copy(dir.join("mine.step"), out.join("mine.step")).unwrap();
        assert_eq!(held(&open(&out)), before);
        std::fs::remove_dir_all(top).ok();
    }

    /// A picture on the board or in a part, on copper or silk, is in no Gerber, and a save back to
    /// KiCad after an edit keeps its record as it was.
    #[test]
    fn a_reference_picture_makes_no_gerber_shape_and_stays_in_the_kicad_file() {
        let top = std::env::temp_dir().join(format!("coppercraft-kicad-pictures-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let data = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAEUlEQVR4nGNgYGD4z4AE/gMADwMB/5OV1yAAAAAASUVORK5CYII=";
        let images: Vec<String> = ["F.Cu", "F.SilkS", "F.Cu", "F.SilkS"].iter().enumerate().map(|(i, layer)| format!("(image (at {i} 1) (layer \"{layer}\") (scale 10) (data \"{data}\") (uuid \"00000000-0000-4000-8000-00000000000{i}\"))")).collect();
        let open = |name: &str, pictures: bool| {
            let dir = top.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            let image = |i: usize| if pictures { images[i].as_str() } else { "" };
            let part = format!("(footprint \"L:P\" (layer \"F.Cu\") (uuid \"f\") (at 10 10) (property \"Reference\" \"R1\" (at 0 -2) (layer \"F.SilkS\") (uuid \"r\")) (pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\") (uuid \"p\")) {} {})", image(0), image(1));
            let board = format!("(kicad_pcb (version 20260206) (generator \"pcbnew\") (general (thickness 1.6)) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (5 \"F.SilkS\" user) (25 \"Edge.Cuts\" user)) (gr_rect (start 0 0) (end 30 20) (stroke (width 0.1) (type solid)) (fill no) (layer \"Edge.Cuts\") (uuid \"o\")) {part} {} {})", image(2), image(3));
            std::fs::write(dir.join("Demo.kicad_pcb"), board).unwrap();
            std::fs::write(dir.join("Demo.kicad_pro"), "{}").unwrap();
            let mut s = crate::session();
            s.run("project.import_kicad", json!({"path": dir})).unwrap();
            s
        };
        let gerbers = |s: &mut crate::Session, name: &str| {
            let made = s.run("export.gerbers", json!({"dir": top.join(name)})).unwrap();
            made["files"].as_array().unwrap().iter().map(|f| {
                let f = top.join(name).join(f.as_str().unwrap());
                let text = std::fs::read_to_string(&f).unwrap();
                (f.file_name().unwrap().to_owned(), text.lines().filter(|l| !l.contains("CreationDate") && !l.contains("date ")).map(String::from).collect::<Vec<_>>())
            }).collect::<std::collections::BTreeMap<_, _>>()
        };
        let (mut with, mut without) = (open("with", true), open("without", false));
        assert_eq!(with.project.boards[0].items.len(), without.project.boards[0].items.len());
        assert_eq!(with.project.boards[0].components[0].footprint.items.len(), without.project.boards[0].components[0].footprint.items.len());
        let plots = gerbers(&mut with, "plots");
        assert!(plots.len() > 2, "{:?}", plots.keys());
        assert_eq!(plots, gerbers(&mut without, "plain"));

        let pro = top.join("with/Demo.kicad_pro");
        let read = coppercraft_kicad::project::import_project(&pro).unwrap().read;
        for c in &mut with.project.boards[0].components {
            c.placement.at.x += 1_000_000;
        }
        let out = top.join("saved");
        let saved = coppercraft_kicad::save::save_into(&with.project, &pro, &read, &out).unwrap();
        assert!(saved.unwritten.is_empty(), "{:?}", saved.unwritten);
        let text = std::fs::read_to_string(out.join("Demo.kicad_pcb")).unwrap();
        assert!(!saved.changed.is_empty(), "the part moved");
        for image in &images {
            assert!(text.contains(image.as_str()), "{image} is not in {text}");
        }
        std::fs::remove_dir_all(top).ok();
    }

    const FONT: &str = "(effects (font (size 1.27 1.27)))";

    fn yn(v: bool) -> &'static str {
        if v { "yes" } else { "no" }
    }

    fn pin(number: &str) -> String {
        format!("(pin passive line (at 0 0 0) (length 1.27) (name \"~\" {FONT}) (number \"{number}\" {FONT}))")
    }

    fn library() -> String {
        let fields = |name: &str| ["Reference", "Value", "Footprint", "Datasheet"].iter().map(|f| format!("(property \"{f}\" \"{name}\" (at 0 0 0) {FONT})")).collect::<String>();
        format!("(symbol \"L:R\" (in_bom yes) (on_board yes) {} (symbol \"R_1_1\" {} {})) (symbol \"L:U\" (in_bom yes) (on_board yes) {} (symbol \"U_1_1\" {}) (symbol \"U_2_1\" {}))",
            fields("R"), pin("1"), pin("2"), fields("U"), pin("1"), pin("2"))
    }

    fn part(id: &str, lib: &str, unit: u32, x: f64, y: f64, dnp: bool, in_bom: bool, value: &str, instances: &str) -> String {
        format!("(symbol (lib_id \"L:{lib}\") (at {x} {y} 0) (unit {unit}) (exclude_from_sim no) (in_bom {}) (on_board yes) (dnp {}) (uuid \"{id}\") (property \"Reference\" \"R?\" (at {x} {y} 0) {FONT}) (property \"Value\" \"{value}\" (at {x} {y} 0) {FONT}) (property \"Footprint\" \"L:R_0402\" (at {x} {y} 0) {FONT}) {instances})", yn(in_bom), yn(dnp))
    }

    fn var(name: &str, dnp: Option<bool>, fields: &[(&str, &str)]) -> String {
        let dnp = dnp.map_or_else(String::new, |yes| format!("(dnp {})", yn(yes)));
        let fields: String = fields.iter().map(|(n, v)| format!("(field (name \"{n}\") (value \"{v}\"))")).collect();
        format!("(variant (name \"{name}\") {dnp} {fields})")
    }

    fn inst(path: &str, reference: &str, unit: u32, variants: &str) -> String {
        format!("(path \"{path}\" (reference \"{reference}\") (unit {unit}) {variants})")
    }

    fn instances(paths: &str) -> String {
        format!("(instances (project \"Demo\" {paths}))")
    }

    fn sheet_inst(path: &str, page: &str, variants: &str) -> String {
        format!("(instances (project \"Demo\" (path \"{path}\" (page \"{page}\") {variants})))")
    }

    fn sheet(id: &str, name: &str, file: &str, x: f64, y: f64, dnp: bool, in_bom: bool, instances: &str) -> String {
        format!("(sheet (at {x} {y}) (size 4 6) (exclude_from_sim no) (in_bom {}) (on_board yes) (dnp {}) (stroke (width 0) (type solid)) (fill (color 0 0 0 0)) (uuid \"{id}\") (property \"Sheetname\" \"{name}\" (at {x} {y} 0) {FONT}) (property \"Sheetfile\" \"{file}\" (at {x} {y} 0) {FONT}) {instances})", yn(in_bom), yn(dnp))
    }

    fn page(id: &str, body: &str) -> String {
        format!("(kicad_sch (version 20260306) (generator \"test\") (generator_version \"10.0\") (uuid \"{id}\") (paper \"A4\")\n(lib_symbols {})\n{body}\n(sheet_instances (path \"/\" (page \"1\"))) (embedded_fonts no))\n", library())
    }

    fn scratch(name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("coppercraft-kicad-variants-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (file, text) in files {
            std::fs::write(dir.join(file), text).unwrap();
        }
        dir
    }

    fn footprint(d: &str, attrs: &str, variants: &str) -> String {
        format!("(footprint \"L:R\" (layer \"F.Cu\") (uuid \"f{d}\") (at 10 10) (property \"Reference\" \"{d}\" (at 0 0) (layer \"F.SilkS\") (uuid \"r{d}\")) (attr {attrs}) {variants} (pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\") (uuid \"p{d}\")))")
    }

    fn board_of(footprints: &str) -> String {
        format!("(kicad_pcb (version 20260206) (generator \"pcbnew\") (general (thickness 1.6)) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user)) (gr_rect (start 0 0) (end 30 20) (stroke (width 0.1) (type solid)) (fill no) (layer \"Edge.Cuts\") (uuid \"e\")) {footprints})")
    }

    #[test]
    fn kicad_variants_dnp_and_bom_follow_the_schematic() {
        let root = "00000000-0000-4000-8000-000000000001";
        let (sa, sb, sc) = ("00000000-0000-4000-8000-00000000000a", "00000000-0000-4000-8000-00000000000b", "00000000-0000-4000-8000-00000000000c");
        let (rp, a, b, c) = (format!("/{root}"), format!("/{root}/{sa}"), format!("/{root}/{sb}"), format!("/{root}/{sc}"));
        let top = page(root, &[
            part("p1", "R", 1, 10.0, 10.0, false, true, "1k", &instances(&inst(&rp, "R1", 1, &var("Lite", None, &[("Value", "2k")])))),
            part("p2", "R", 1, 20.0, 10.0, true, true, "10k", &instances(&inst(&rp, "R2", 1, &var("Lite", Some(false), &[])))),
            part("p3", "R", 1, 30.0, 10.0, false, true, "3k", &instances(&inst(&rp, "R3", 1, &var("Solo", Some(true), &[])))),
            part("p4", "R", 1, 40.0, 10.0, false, false, "4k", &instances(&inst(&rp, "R4", 1, ""))),
            part("p6", "R", 1, 10.0, 20.0, false, true, "6k", &instances(&inst(&rp, "R6", 1, &var("Lite", None, &[("Footprint", "X")])))),
            part("p7", "R", 1, 20.0, 20.0, false, true, "7k", &instances(&inst(&rp, "R7", 1, &var("Lite", None, &[("Footprint", "Y")])))),
            part("u1", "U", 1, 10.0, 30.0, true, true, "U", &instances(&inst(&rp, "U1", 1, &var("Fit", Some(false), &[])))),
            part("u2", "U", 2, 20.0, 30.0, false, true, "U", &instances(&inst(&rp, "U1", 2, &format!("{}{}", var("Fit", Some(false), &[]), var("Half", Some(false), &[]))))),
            sheet(sa, "A", "ch.kicad_sch", 30.0, 20.0, false, true, &sheet_inst(&rp, "2", &var("SheetOff", Some(true), &[]))),
            sheet(sb, "B", "ch.kicad_sch", 30.0, 30.0, true, true, &sheet_inst(&rp, "3", &var("Lite", Some(false), &[]))),
            sheet(sc, "C", "bom.kicad_sch", 30.0, 40.0, false, false, &sheet_inst(&rp, "4", "")),
        ].concat());
        let ch = page("00000000-0000-4000-8000-000000000002", &[
            part("c1", "R", 1, 10.0, 10.0, false, true, "10k", &instances(&format!("{} {}",
                inst(&a, "R10", 1, &var("Lite", None, &[("Value", "47k")])), inst(&b, "R20", 1, "")))),
            part("c2", "R", 1, 10.0, 20.0, false, true, "20k", &instances(&format!("{} {}",
                inst(&a, "R11", 1, ""), inst(&b, "R21", 1, "")))),
        ].concat());
        let bom = page("00000000-0000-4000-8000-000000000003", &part("c3", "R", 1, 10.0, 10.0, false, true, "30k", &instances(&inst(&c, "R30", 1, ""))));
        let pro = r#"{"schematic": {"variants": [{"name": "Lite"}, {"name": "Fit"}, {"name": "Half"}]}}"#;
        let dir = scratch("follow", &[("Demo.kicad_sch", &top), ("ch.kicad_sch", &ch), ("bom.kicad_sch", &bom), ("Demo.kicad_pro", pro)]);
        let mut s = crate::session();
        let r = s.run("project.import_kicad", json!({"path": dir.join("Demo.kicad_pro")})).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let p = &s.project;
        let names: Vec<&str> = p.variants.iter().map(|v| v.name.as_str()).collect();
        for name in ["KiCad", "Lite", "Fit", "Half", "Solo", "SheetOff"] {
            assert!(names.contains(&name), "{name} is missing: {names:?}");
        }
        assert!(p.variants.iter().find(|v| v.name == "KiCad").unwrap().active);
        let warnings: Vec<&str> = r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).collect();
        let footprint: Vec<&str> = warnings.iter().copied().filter(|w| w.contains("Footprint")).collect();
        assert!(footprint.len() == 1 && footprint[0].contains("R6") && footprint[0].contains("R7"), "{warnings:?}");
        let off = |name: &str| -> BTreeSet<String> { p.variants.iter().find(|v| v.name == name).unwrap().not_fitted.iter().map(|r| r.was().to_string()).collect() };
        let set = |items: &[&str]| -> BTreeSet<String> { items.iter().map(|s| s.to_string()).collect() };
        assert_eq!(off("KiCad"), set(&["R2", "R20", "R21", "U1"]));
        assert_eq!(off("Lite"), set(&["U1"]));
        assert_eq!(off("Fit"), set(&["R2", "R20", "R21"]));
        assert_eq!(off("Half"), set(&["R2", "R20", "R21", "U1"]));
        assert_eq!(off("Solo"), set(&["R2", "R3", "R20", "R21", "U1"]));
        assert_eq!(off("SheetOff"), set(&["R2", "R10", "R11", "R20", "R21", "U1"]));
        let overrides: BTreeSet<(String, String, String)> = p.variants.iter().find(|v| v.name == "Lite").unwrap().overrides.iter().map(|(r, q)| (r.was().to_string(), q.name.clone(), q.value.clone())).collect();
        assert!(overrides.contains(&("R1".into(), "Value".into(), "2k".into())) && overrides.contains(&("R10".into(), "Value".into(), "47k".into())), "{overrides:?}");
        let lines = |variant: &str| -> BTreeSet<(String, String)> {
            let rows = coppercraft_outjob::Rows::build(p, None, Some(variant)).unwrap();
            let mut warnings = vec![];
            let (_, rows) = rows.bom(&coppercraft_outjob::BomSettings { group: false, columns: vec!["Designator".into(), "Value".into()], ..Default::default() }, &mut warnings);
            rows.into_iter().map(|r| (r[0].clone(), r[1].clone())).collect()
        };
        let pairs = |items: &[(&str, &str)]| -> BTreeSet<(String, String)> { items.iter().map(|(d, v)| (d.to_string(), v.to_string())).collect() };
        assert_eq!(lines(""), pairs(&[("R1", "1k"), ("R2", "10k"), ("R3", "3k"), ("R6", "6k"), ("R7", "7k"), ("R10", "10k"), ("R11", "20k"), ("R20", "10k"), ("R21", "20k"), ("U1", "U")]));
        assert_eq!(lines("KiCad"), pairs(&[("R1", "1k"), ("R3", "3k"), ("R6", "6k"), ("R7", "7k"), ("R10", "10k"), ("R11", "20k")]));
        assert_eq!(lines("Lite"), pairs(&[("R1", "2k"), ("R2", "10k"), ("R3", "3k"), ("R6", "6k"), ("R7", "7k"), ("R10", "47k"), ("R11", "20k"), ("R20", "10k"), ("R21", "20k")]));
        assert_eq!(lines("Fit"), pairs(&[("R1", "1k"), ("R3", "3k"), ("R6", "6k"), ("R7", "7k"), ("R10", "10k"), ("R11", "20k"), ("U1", "U")]));
        assert_eq!(lines("Half"), pairs(&[("R1", "1k"), ("R3", "3k"), ("R6", "6k"), ("R7", "7k"), ("R10", "10k"), ("R11", "20k")]));
        assert_eq!(lines("Solo"), pairs(&[("R1", "1k"), ("R6", "6k"), ("R7", "7k"), ("R10", "10k"), ("R11", "20k")]));
        assert_eq!(lines("SheetOff"), pairs(&[("R1", "1k"), ("R3", "3k"), ("R6", "6k"), ("R7", "7k")]));
    }

    #[test]
    fn only_the_first_sheet_path_for_a_use_counts() {
        let root = "00000000-0000-4000-8000-000000000011";
        let child_id = "00000000-0000-4000-8000-000000000012";
        let (rp, cp) = (format!("/{root}"), format!("/{root}/{child_id}"));
        let paths = [
            format!("(path \"{rp}\" (page \"2\") {})", var("V", Some(true), &[])),
            format!("(path \"{rp}\" (page \"2\") {})", var("V", Some(false), &[])),
            format!("(path \"{cp}\" (page \"2\") {})", var("V", Some(false), &[])),
        ];
        let twice = instances(&paths.concat());
        let top = page(root, &sheet(child_id, "Sub", "ch.kicad_sch", 30.0, 20.0, false, true, &twice));
        let ch = page("00000000-0000-4000-8000-000000000013", &part("c1", "R", 1, 10.0, 10.0, false, true, "10k", &instances(&inst(&cp, "R1", 1, ""))));
        let dir = scratch("paths", &[("Demo.kicad_sch", &top), ("ch.kicad_sch", &ch), ("Demo.kicad_pro", "{}")]);
        let mut s = crate::session();
        s.run("project.import_kicad", json!({"path": dir.join("Demo.kicad_pro")})).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let v = s.project.variants.iter().find(|v| v.name == "V").unwrap();
        assert_eq!(v.not_fitted.iter().map(|r| r.was()).collect::<Vec<_>>(), ["R1"]);
    }

    #[test]
    fn a_variant_field_fills_in_text_variables() {
        let root = "00000000-0000-4000-8000-000000000014";
        let rp = format!("/{root}");
        let top = page(root, &part("p1", "R", 1, 10.0, 10.0, false, true, "1k", &instances(&inst(&rp, "R1", 1, &var("V", None, &[("Value", "${RV}")])))));
        let dir = scratch("vars", &[("Demo.kicad_sch", &top), ("Demo.kicad_pro", r#"{"text_variables": {"RV": "77k"}}"#)]);
        let mut s = crate::session();
        s.run("project.import_kicad", json!({"path": dir.join("Demo.kicad_pro")})).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let v = s.project.variants.iter().find(|v| v.name == "V").unwrap();
        assert!(v.overrides.iter().any(|(r, p)| r.was() == "R1" && p.name == "Value" && p.value == "77k"), "{:?}", v.overrides);
    }

    #[test]
    fn a_variant_field_is_filled_in_for_each_use_of_a_sheet() {
        let root = "00000000-0000-4000-8000-000000000017";
        let (sa, sb) = ("00000000-0000-4000-8000-000000000018", "00000000-0000-4000-8000-000000000019");
        let (rp, a, b) = (format!("/{root}"), format!("/{root}/{sa}"), format!("/{root}/{sb}"));
        let top = page(root, &[
            sheet(sa, "SA", "ch.kicad_sch", 30.0, 20.0, false, true, &sheet_inst(&rp, "2", "")),
            sheet(sb, "SB", "ch.kicad_sch", 30.0, 30.0, false, true, &sheet_inst(&rp, "3", "")),
        ].concat());
        let v = var("V", None, &[("Value", "${REFERENCE} ${SHEETNAME} ${MPN}"), ("MPN", "M2")]);
        let ch = page("00000000-0000-4000-8000-00000000001a", &part("c1", "R", 1, 10.0, 10.0, false, true, "10k", &instances(&format!("{} {}", inst(&a, "R10", 1, &v), inst(&b, "R20", 1, &v)))));
        let dir = scratch("each-use", &[("Demo.kicad_sch", &top), ("ch.kicad_sch", &ch), ("Demo.kicad_pro", "{}")]);
        let mut s = crate::session();
        s.run("project.import_kicad", json!({"path": dir.join("Demo.kicad_pro")})).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let v = s.project.variants.iter().find(|v| v.name == "V").unwrap();
        let values: Vec<(&str, &str)> = v.overrides.iter().filter(|(_, p)| p.name == "Value").map(|(r, p)| (r.was(), p.value.as_str())).collect();
        assert_eq!(values, [("R10", "R10 SA M2"), ("R20", "R20 SB M2")]);
    }

    #[test]
    fn a_do_not_populate_part_with_a_shared_designator_is_fitted_and_told() {
        let root = "00000000-0000-4000-8000-000000000015";
        let rp = format!("/{root}");
        let top = page(root, &[
            part("p1", "R", 1, 10.0, 10.0, false, true, "10k", &instances(&inst(&rp, "R50", 1, ""))),
            part("p2", "R", 1, 20.0, 10.0, true, true, "20k", &instances(&inst(&rp, "R50", 1, ""))),
        ].concat());
        let dir = scratch("shared-dnp", &[("Demo.kicad_sch", &top), ("Demo.kicad_pro", "{}")]);
        let mut s = crate::session();
        let r = s.run("project.import_kicad", json!({"path": dir.join("Demo.kicad_pro")})).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let warnings: Vec<&str> = r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).collect();
        assert!(warnings.iter().any(|w| w.contains("parts marked Do not populate share a designator with another part") && w.contains("R50")), "{warnings:?}");
    }

    #[test]
    fn footprint_variants_leave_out_parts() {
        let board = board_of(&[
            footprint("H1", "smd", &var("V", None, &[("Value", "9k"), ("Footprint", "X")])),
            footprint("H2", "smd", &var("V", Some(true), &[])),
            footprint("R6", "smd dnp", ""),
            footprint("R7", "smd dnp", "(variant (name \"V\") (dnp no) (in_bom no))"),
        ].concat());
        let dir = scratch("footprint-v", &[("Demo.kicad_pcb", &board), ("Demo.kicad_pro", "{}")]);
        let mut s = crate::session();
        let r = s.run("project.import_kicad", json!({"path": dir.join("Demo.kicad_pcb")})).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let v = s.project.variants.iter().find(|v| v.name == "V").unwrap();
        let off: Vec<&str> = v.not_fitted.iter().map(|r| r.was()).collect();
        assert_eq!(off, ["H2", "R6"]);
        assert_eq!(v.overrides.iter().map(|(r, p)| (r.was(), p.name.as_str(), p.value.as_str())).collect::<Vec<_>>(), [("H1", "Value", "9k")]);
        assert_eq!(v.not_in_bom.iter().map(|r| r.was()).collect::<Vec<_>>(), ["R7"]);
        let warnings: Vec<&str> = r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).collect();
        assert!(warnings.iter().all(|w| !(w.contains("R7") && w.contains("bill of materials"))), "{warnings:?}");
    }

    #[test]
    fn saving_a_board_keeps_a_variant_field_it_cannot_hold() {
        let board = board_of(&footprint("R1", "smd", &var("V", None, &[("Value", "9k"), ("Footprint", "X")])));
        let root = std::env::temp_dir().join(format!("coppercraft-kicad-variant-field-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("in");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Demo.kicad_pcb"), &board).unwrap();
        std::fs::write(dir.join("Demo.kicad_pro"), "{}").unwrap();
        let from = dir.join("Demo.kicad_pro");
        let i = coppercraft_kicad::project::import_project(&from).unwrap();
        let saved = coppercraft_kicad::save::save_into(&i.project, &from, &i.read, &root.join("out")).unwrap();
        let text = std::fs::read_to_string(root.join("out/Demo.kicad_pcb")).unwrap();
        assert!(text.contains("\"Footprint\"") && text.contains("\"X\""), "{text}");
        assert!(text.contains("\"Value\"") && text.contains("\"9k\""), "{text}");
        assert!(saved.unwritten.is_empty(), "{:?}", saved.unwritten);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_board_only_do_not_populate_part_is_left_out_of_an_unknown_variant() {
        let root = "00000000-0000-4000-8000-000000000016";
        let rp = format!("/{root}");
        let top = page(root, &part("p1", "R", 1, 10.0, 10.0, false, true, "1k", &instances(&inst(&rp, "R1", 1, ""))));
        // The symbol of R1 is fitted and its footprint is not, in every variant; the schematic has its fields.
        let board = board_of(&[footprint("H9", "smd dnp", ""), footprint("R1", "smd dnp", &var("W", None, &[("Value", "9k")]))].concat());
        let dir = scratch("board-only", &[("Demo.kicad_sch", &top), ("Demo.kicad_pcb", &board), ("Demo.kicad_pro", r#"{"schematic": {"variants": [{"name": "W"}]}}"#)]);
        let mut s = crate::session();
        s.run("project.import_kicad", json!({"path": dir.join("Demo.kicad_pro")})).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let w = s.project.variants.iter().find(|v| v.name == "W").unwrap();
        assert_eq!(w.not_fitted.iter().map(|r| r.was()).collect::<Vec<_>>(), ["H9", "R1"]);
        assert!(w.overrides.is_empty(), "{:?}", w.overrides);
    }

    #[test]
    fn a_designator_used_twice_is_one_part_and_one_note() {
        let root = "00000000-0000-4000-8000-000000000004";
        let (sa, sb) = ("00000000-0000-4000-8000-00000000000d", "00000000-0000-4000-8000-00000000000e");
        let (rp, a, b) = (format!("/{root}"), format!("/{root}/{sa}"), format!("/{root}/{sb}"));
        let top = page(root, &[
            sheet(sa, "A", "same.kicad_sch", 30.0, 20.0, false, true, &sheet_inst(&rp, "2", "")),
            sheet(sb, "B", "same.kicad_sch", 30.0, 30.0, false, true, &sheet_inst(&rp, "3", "")),
        ].concat());
        let same = page("00000000-0000-4000-8000-000000000005", &part("c1", "R", 1, 10.0, 10.0, false, true, "10k", &instances(&format!("{} {}",
            inst(&a, "R1", 1, &var("Lite", Some(true), &[])), inst(&b, "R1", 1, &var("Lite", Some(true), &[]))))));
        let dir = scratch("twice", &[("Demo.kicad_sch", &top), ("same.kicad_sch", &same), ("Demo.kicad_pro", "{}")]);
        let mut s = crate::session();
        let r = s.run("project.import_kicad", json!({"path": dir.join("Demo.kicad_pro")})).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!s.project.variants.iter().any(|v| v.name == "KiCad"), "an empty KiCad variant was made");
        let notes: Vec<&str> = r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).filter(|w| w.contains("same designator")).collect();
        assert!(notes.len() == 1 && notes[0].contains("R1"), "{notes:?}");
        let lite = s.project.variants.iter().find(|v| v.name == "Lite").unwrap();
        let off: Vec<&str> = lite.not_fitted.iter().map(|r| r.was()).collect();
        assert_eq!(off, ["R1"]);
    }
}
