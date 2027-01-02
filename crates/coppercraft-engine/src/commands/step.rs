//! STEP export of the assembled board: the laminate with its holes and every fitted part's body
//! as solid B-reps, for a mechanical CAD tool to check fit in an enclosure.

use super::objects::variant_or_active;
use super::pdf::document_project;
use coppercraft_outjob::step::Failed;
use super::target;
use crate::{Command, Error, params};
use serde::Deserialize;
use serde_json::json;
use std::path::PathBuf;

pub fn all() -> Vec<&'static Command> {
    vec![&EXPORT_STEP]
}

/// Write one file through `write` into a temporary file beside `path`, then rename it into place.
/// A failed write leaves no file at `path` and nothing beside it. A preview writes no folder and
/// removes the temporary file. Returns the writer's result and whether a file was there before.
fn write_beside<T>(path: &std::path::Path, preview: bool, write: impl FnOnce(&mut dyn std::io::Write) -> Result<T, String>) -> Result<(T, bool), Error> {
    use std::io::Write as _;
    let path = path.components().as_path();
    // A preview keeps nothing, so it writes in the system's temporary folder and needs no right to the target's.
    let system = std::env::temp_dir();
    let parent = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
    if parent.exists() && !parent.is_dir() {
        return Err(Error::Refused(format!("{} is a file, not a folder", parent.display())));
    }
    let folder = if preview { system.as_path() } else { parent.ancestors().find(|d| !d.as_os_str().is_empty() && d.is_dir()).unwrap_or(std::path::Path::new(".")) };
    let prefix = format!(".{}.", path.file_name().unwrap_or_default().to_string_lossy());
    // A temporary file is private to its owner unless told otherwise; the system's umask still applies.
    #[cfg(unix)]
    let mut temp = tempfile::Builder::new().prefix(&prefix).permissions(std::os::unix::fs::PermissionsExt::from_mode(0o666)).tempfile_in(folder).map_err(|e| Error::Refused(format!("could not make a temporary file for {}: {e}", path.display())))?;
    #[cfg(not(unix))]
    let mut temp = tempfile::Builder::new().prefix(&prefix).tempfile_in(folder).map_err(|e| Error::Refused(format!("could not make a temporary file for {}: {e}", path.display())))?;
    if let Ok(metadata) = path.metadata() {
        temp.as_file().set_permissions(metadata.permissions()).map_err(|e| Error::Refused(format!("could not write {}: {e}", path.display())))?;
    }
    let made = {
        let mut file = std::io::BufWriter::new(temp.as_file_mut());
        let made = write(&mut file);
        made.and_then(|v| file.flush().map(|_| v).map_err(|e| format!("could not write {}: {e}", path.display())))
    }
    .map_err(Error::Refused)?;
    if preview {
        return Ok((made, path.is_file()));
    }
    // A link is replaced by the new file, as the other exports do; the file it points to is left alone.
    if std::fs::symlink_metadata(path).is_ok_and(|m| !m.is_file() && !m.is_symlink()) {
        return Err(Error::Refused(format!("nothing was written: {} is not a file; move it away or export to another folder", path.display())));
    }
    if let Some(parent) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| Error::Refused(format!("could not make {}: {e}", parent.display())))?;
    }
    let replaces = path.is_file();
    temp.persist(path).map_err(|e| Error::Refused(format!("could not write {}: {}", path.display(), e.error)))?;
    Ok((made, replaces))
}

#[derive(Deserialize)]
struct A {
    #[serde(default)]
    board: usize,
    path: Option<PathBuf>,
    variant: Option<String>,
    #[serde(default)]
    preview: bool,
}

cmd!(EXPORT_STEP, "export.step", "STEP 3D Model", "Write the assembled board `board` as one STEP file (AP214, millimetres, Z up with the board's bottom face at z = 0): the laminate with its holes and slots, and a coloured solid for every fitted component's body (`variant` decides which parts are fitted: default the active variant, \"\" for the base design), named by designator. Bodies match the 3D view. A part with a STEP 3D model keeps that file's own geometry and colours, each model written once (`models.original` counts these parts); where a model can't be copied it is written as triangles, which makes a bigger file, and a warning says why (`models.triangles`). A part with no model gets a body built from its footprint's body outline, courtyard or pads. Mechanical CAD tools read it to check fit in an enclosure. `path` is a .step or .stp file or a folder, relative to the project's folder; default `Project Outputs/<project>-3D.step`. `dir` is the file's folder and `list` gives the one file written with its size and whether it replaces the old one; `preview: true` writes nothing and makes no folder.", edits: false, effect: Files,
    example: json!({"board": 0, "path": "Project Outputs"}),
    run: |s, v| {
        let a: A = params("export.step", v)?;
        let p = coppercraft_model::panel::flatten_project(&document_project(s), a.board).map_err(Error::Refused)?;
        let variant = variant_or_active(&p, a.variant);
        let mut warnings = vec![];
        let path = target(s, a.path, &format!("{}-3D.step", p.name), &["step", "stp"]);
        let dir = path.parent().map(|d| d.to_path_buf()).unwrap_or_default();
        let name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
        // A board that cannot be exported says why in its own words, not as a failed write.
        let mut refused = None;
        let made = write_beside(&path, a.preview, |out| {
            let models = coppercraft_models::StepModels::new(&p);
            coppercraft_outjob::step::write_to(&p, a.board, variant.as_deref(), &coppercraft_outjob::ipc2581::now(), &mut warnings, &models, out).map_err(|e| match e {
                Failed::Write(e) => format!("could not write {}: {e}", path.display()),
                Failed::Refused(why) => {
                    refused = Some(why);
                    String::new()
                }
            })
        });
        if let Some(why) = refused {
            return Err(Error::Refused(why));
        }
        let (step, replaces) = made?;
        let list = vec![json!({"name": name.to_string_lossy().into_owned(), "bytes": step.bytes, "replaces": replaces})];
        let mut out = json!({"path": path, "bytes": step.bytes, "solids": step.solids, "models": {"original": step.original, "triangles": step.triangles}, "variant": variant, "warnings": warnings, "dir": dir, "list": list});
        if a.preview {
            out["preview"] = json!(true);
        }
        Ok(out)
    });

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn a_failed_step_write_leaves_no_partial_file_and_writes_beside_the_target() {
        let dir = std::env::temp_dir().join(format!("coppercraft-step-beside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("board.step");
        std::fs::write(&file, "old").unwrap();
        let result = super::write_beside::<()>(&file, false, |out| {
            let names: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            assert!(names.iter().any(|n| n.starts_with(".board.step.")), "the temporary file is not beside the target: {names:?}");
            out.write_all(b"partial").unwrap();
            Err("disk full".into())
        });
        assert!(result.is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"old", "the old file changed");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "a temporary or partial file was left beside the target");
        let (_, replaces) = super::write_beside(&file, false, |out| out.write_all(b"whole").map_err(|e| e.to_string())).unwrap();
        assert!(replaces);
        assert_eq!(std::fs::read(&file).unwrap(), b"whole");
        let new_dir = dir.join("new");
        let new_file = new_dir.join("board.step");
        let (_, replaces) = super::write_beside(&new_file, true, |out| out.write_all(b"preview").map_err(|e| e.to_string())).unwrap();
        assert!(!replaces && !new_dir.exists(), "a preview wrote a folder");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        // A folder in the way is refused; a link is replaced and what it points to is left alone.
        std::fs::create_dir(&new_dir).unwrap();
        assert!(super::write_beside(&new_dir, false, |out| out.write_all(b"x").map_err(|e| e.to_string())).is_err());
        #[cfg(unix)]
        {
            let link = dir.join("link.step");
            std::os::unix::fs::symlink(&file, &link).unwrap();
            super::write_beside(&link, false, |out| out.write_all(b"new").map_err(|e| e.to_string())).unwrap();
            assert!(!link.is_symlink() && std::fs::read(&link).unwrap() == b"new");
            assert_eq!(std::fs::read(&file).unwrap(), b"whole", "the linked file changed");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn step_export_to_a_file_path_ending_in_a_separator_writes_it() {
        let root = std::env::temp_dir().join(format!("coppercraft-step-separator-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut s = crate::session();
        s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
        s.run("project.save", json!({"path": root.join("led.ccprj")})).unwrap();
        let dir = root.join("out");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("led.step");
        let trailing = format!("{}{}", file.display(), std::path::MAIN_SEPARATOR);
        let r = s.run("export.step", json!({"path": trailing})).unwrap();
        assert_eq!(r["list"][0]["name"], json!("led.step"));
        assert!(std::fs::read_to_string(&file).unwrap().starts_with("ISO-10303-21;"));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn step_preview_refuses_a_path_whose_folder_is_a_file() {
        let root = std::env::temp_dir().join(format!("coppercraft-step-folder-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut s = crate::session();
        s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
        s.run("project.save", json!({"path": root.join("led.ccprj")})).unwrap();
        let not_a_folder = root.join("out");
        std::fs::write(&not_a_folder, "not a folder").unwrap();
        let e = s.run("export.step", json!({"path": not_a_folder, "preview": true})).unwrap_err().to_string();
        assert!(e.contains("is a file, not a folder"), "{e}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn step_of_the_led_board() {
        let dir = std::env::temp_dir().join(format!("coppercraft-step-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = crate::session();
        s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
        s.run("project.save", json!({"path": dir.join("led.ccprj")})).unwrap();
        let r = s.run("export.step", json!({})).unwrap();
        let path = std::path::PathBuf::from(r["path"].as_str().unwrap());
        assert!(path.ends_with(format!("Project Outputs/{}-3D.step", s.project.name)), "{path:?}");
        let x = std::fs::read_to_string(&path).unwrap();
        assert!(x.starts_with("ISO-10303-21;") && x.contains("MANIFOLD_SOLID_BREP('Board'"));
        for c in &s.project.boards[0].components {
            // A printed logo has no pads and no body.
            let solid = c.footprint.items.iter().any(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Pad(_)));
            assert_eq!(x.contains(&format!("MANIFOLD_SOLID_BREP('{}'", c.designator)) || x.contains(&format!("MAPPED_ITEM('{}'", c.designator)), solid, "{}", c.designator);
        }
        assert!(r["solids"].as_u64().unwrap() > 1);
        assert!(s.run("export.step", json!({"board": 3})).unwrap_err().to_string().contains("no board 3"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn step_preview_lists_the_file_and_a_refusal_keeps_the_folder() {
        let root = std::env::temp_dir().join(format!("coppercraft-step-preview-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut s = crate::session();
        s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
        s.run("project.save", json!({"path": root.join("led.ccprj")})).unwrap();
        let dir = root.join("out");
        let file = dir.join("led.step");
        let preview = s.run("export.step", json!({"path": file, "preview": true})).unwrap();
        assert_eq!(preview["preview"], json!(true));
        assert!(!dir.exists(), "the preview made the folder");
        let real = s.run("export.step", json!({"path": file})).unwrap();
        let names = |r: &serde_json::Value| r["list"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(names(&preview), names(&real));
        assert_eq!(names(&real), vec!["led.step".to_string()]);
        assert_eq!(preview["dir"], real["dir"]);
        assert_eq!(std::path::Path::new(real["dir"].as_str().unwrap()), dir);
        assert_eq!(real["list"][0]["replaces"], json!(false));
        let again = s.run("export.step", json!({"path": file})).unwrap();
        assert_eq!(again["list"][0]["replaces"], json!(true));
        let snapshot = |d: &std::path::Path| std::fs::read_dir(d).unwrap().flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap())).collect::<std::collections::BTreeMap<_, _>>();
        let before = snapshot(&dir);
        let e = s.run("export.step", json!({"path": file, "board": 3})).unwrap_err().to_string();
        assert!(e.contains("no board 3"), "{e}");
        assert_eq!(snapshot(&dir), before);
        let _ = std::fs::remove_dir_all(&root);
    }
}
