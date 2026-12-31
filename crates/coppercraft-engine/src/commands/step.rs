//! STEP export of the assembled board: the laminate with its holes and every fitted part's body
//! as solid B-reps, for a mechanical CAD tool to check fit in an enclosure.

use super::design::project_dir;
use super::objects::variant_or_active;
use super::pdf::document_project;
use coppercraft_outjob::step::Failed;
use crate::{Command, Error, params};
use serde::Deserialize;
use serde_json::json;
use std::path::PathBuf;

pub fn all() -> Vec<&'static Command> {
    vec![&EXPORT_STEP]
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

cmd!(EXPORT_STEP, "export.step", "STEP 3D Model", "Write the assembled board `board` as one STEP file (AP214, millimetres, Z up with the board's bottom face at z = 0): the laminate with its holes and slots, and a coloured solid for every fitted component's body (`variant` decides which parts are fitted: default the active variant, \"\" for the base design), named by designator. Bodies match the 3D view: they are built from each footprint's body outline, courtyard or pads, and a part's own 3D model is not exported yet (the warnings count them). Mechanical CAD tools read it to check fit in an enclosure. `path` is a .step or .stp file or a folder, relative to the project's folder; default `Project Outputs/<project>-3D.step`. `dir` is the file's folder and `list` gives the one file written with its size and whether it replaces the old one; `preview: true` writes nothing and makes no folder.", edits: false, effect: Files,
    example: json!({"board": 0, "path": "Project Outputs"}),
    run: |s, v| {
        let a: A = params("export.step", v)?;
        let p = coppercraft_model::panel::flatten_project(&document_project(s), a.board).map_err(Error::Refused)?;
        let variant = variant_or_active(&p, a.variant);
        let mut warnings = vec![];
        let base = s.path.as_deref().map(project_dir).unwrap_or_default();
        let path = match a.path {
            Some(p) if p.is_relative() => base.join(p),
            Some(p) => p,
            None => base.join("Project Outputs"),
        };
        let is_file = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("step") || e.eq_ignore_ascii_case("stp"));
        let path = if is_file { path } else { path.join(format!("{}-3D.step", p.name)) };
        let dir = path.parent().map(|d| d.to_path_buf()).unwrap_or_default();
        let name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
        // A board that cannot be exported says why in its own words, not as a failed write.
        let mut refused = None;
        let made = super::staged::export(&dir, &[], a.preview, |out| {
            let not_written = |e: std::io::Error| format!("could not write {}: {e}", path.display());
            let mut file = std::io::BufWriter::new(std::fs::File::create(out.join(&name)).map_err(not_written)?);
            let models = coppercraft_models::StepModels::new(&p);
            coppercraft_outjob::step::write_to(&p, a.board, variant.as_deref(), &coppercraft_outjob::ipc2581::now(), &mut warnings, &models, &mut file).map_err(|e| match e {
                Failed::Write(e) => not_written(e),
                Failed::Refused(why) => {
                    refused = Some(why);
                    String::new()
                }
            })
        });
        if let Some(why) = refused {
            return Err(Error::Refused(why));
        }
        let (step, list, _) = made?;
        let mut out = json!({"path": path, "bytes": step.bytes, "solids": step.solids, "variant": variant, "warnings": warnings, "dir": dir, "list": list});
        if a.preview {
            out["preview"] = json!(true);
        }
        Ok(out)
    });

#[cfg(test)]
mod tests {
    use serde_json::json;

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
