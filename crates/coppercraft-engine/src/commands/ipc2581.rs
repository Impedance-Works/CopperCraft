//! IPC-2581C export: the whole board (stackup, layers, drills, components, nets and BOM) in one
//! XML file that fabricators and assemblers read instead of Gerbers plus a BOM and pick and place.

use super::design::project_dir;
use super::objects::variant_or_active;
use super::pdf::document_project;
use crate::{Command, Error, params};
use serde::Deserialize;
use serde_json::json;
use std::path::PathBuf;

pub fn all() -> Vec<&'static Command> {
    vec![&EXPORT_IPC2581]
}

#[derive(Deserialize)]
struct A {
    #[serde(default)]
    board: usize,
    path: Option<PathBuf>,
    variant: Option<String>,
    #[serde(default)]
    export_anyway: bool,
    #[serde(default)]
    preview: bool,
}

cmd!(EXPORT_IPC2581, "export.ipc2581", "IPC-2581", "Write board `board` as one IPC-2581 revision C file (XML, millimetres): the layer stackup, the copper, mask, paste and legend of every layer, drills and slots, the board profile, every component with its package and pins, the netlist, and the bill of materials with manufacturer part numbers (`variant` decides which parts are fitted: default the active variant, \"\" for the base design). Many fabricators and assemblers take it instead of Gerbers plus a BOM and pick and place. `path` is an .xml file or a folder, relative to the project's folder; default `Project Outputs/<project>-IPC-2581C.xml`. Refused when the Altium import could not hold a pad, via or hole of the board (pcb.drc lists them as import_loss), as the copper or holes would be wrong: make the file in Altium from the original project, or give `export_anyway: true` to write it as it is, with those in `warnings`. `dir` is the file's folder and `list` gives the one file written with its size and whether it replaces the old one; `preview: true` writes nothing and makes no folder.", edits: false, effect: Files,
    example: json!({"board": 0, "path": "Project Outputs"}),
    run: |s, v| {
        let a: A = params("export.ipc2581", v)?;
        super::needs::ready(s)?;
        let doc = document_project(s);
        if let Some(why) = coppercraft_pour::out_of_date(&doc, a.board) {
            return Err(Error::Refused(why));
        }
        let p = coppercraft_model::panel::flatten_project(&doc, a.board).map_err(Error::Refused)?;
        if let Some(b) = p.boards.get(a.board) {
            super::bom_checks::stop_copper(&b.not_held, a.export_anyway)?;
        }
        let variant = variant_or_active(&p, a.variant);
        let mut warnings = vec![];
        let xml = coppercraft_outjob::ipc2581::write(&p, a.board, variant.as_deref(), &coppercraft_outjob::ipc2581::now(), &mut warnings).map_err(Error::Refused)?;
        warnings.extend(coppercraft_drc::open_nets(&p.boards[a.board]));
        super::bom_checks::warn(s, &p, a.board, variant.as_deref(), &mut warnings)?;
        let base = s.path.as_deref().map(project_dir).unwrap_or_default();
        let path = match a.path {
            Some(p) if p.is_relative() => base.join(p),
            Some(p) => p,
            None => base.join("Project Outputs"),
        };
        let path = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("xml")) { path } else { path.join(format!("{}-IPC-2581C.xml", p.name)) };
        let dir = path.parent().map(|d| d.to_path_buf()).unwrap_or_default();
        let name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
        let (_, list, _) = super::staged::export(&dir, &[], a.preview, |out| {
            std::fs::write(out.join(&name), &xml).map_err(|e| format!("could not write {}: {e}", path.display()))
        })?;
        let b = &p.boards[a.board];
        let mut out = json!({"path": path, "bytes": xml.len(), "components": b.components.len(), "nets": xml.matches("<LogicalNet ").count(), "variant": variant, "warnings": warnings, "dir": dir, "list": list});
        if a.preview {
            out["preview"] = json!(true);
        }
        Ok(out)
    });

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// The LED board's IPC-2581 file. Set `COPPERCRAFT_IPC2581_XSD` to the IPC-2581C schema to also
    /// validate it with xmllint.
    #[test]
    fn ipc2581_of_the_led_board() {
        let dir = std::env::temp_dir().join(format!("coppercraft-ipc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = crate::session();
        s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
        s.run("project.save", json!({"path": dir.join("led.ccprj")})).unwrap();
        let r = s.run("export.ipc2581", json!({})).unwrap();
        let path = std::path::PathBuf::from(r["path"].as_str().unwrap());
        assert!(path.ends_with(format!("Project Outputs/{}-IPC-2581C.xml", s.project.name)), "{path:?}");
        let x = std::fs::read_to_string(&path).unwrap();
        let b = &s.project.boards[0];
        assert_eq!(x.matches("<Component ").count(), b.components.len());
        assert!(x.contains("<IPC-2581 ") && x.contains("revision=\"C\"") && x.contains("<Profile>") && x.contains("layerFunction=\"DRILL\""));
        assert!(x.contains("<Stackup ") && x.contains("<BomItem ") && x.contains("padUsage=\"TERMINATION\""));
        assert!(r["nets"].as_u64().unwrap() > 0);
        if let Some(xsd) = std::env::var_os("COPPERCRAFT_IPC2581_XSD") {
            let out = std::process::Command::new("xmllint").arg("--noout").arg("--schema").arg(xsd).arg(&path).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        }
        // With no `variant` the active one is built, as the BOM and pick and place do; "" is the base design.
        s.run("project.variant.add", json!({"name": "No LED"})).unwrap();
        s.run("project.variant.fit", json!({"variant": "No LED", "designators": "D1", "fitted": false})).unwrap();
        s.run("project.variant.set_active", json!({"variant": "No LED"})).unwrap();
        for (more, fitted) in [(json!({}), false), (json!({"variant": ""}), true)] {
            let r = s.run("export.ipc2581", more.clone()).unwrap();
            let x = std::fs::read_to_string(&path).unwrap();
            let d1 = x.split("<RefDes ").find(|t| t.starts_with("name=\"D1\"")).unwrap();
            assert!(d1.contains(&format!("populate=\"{fitted}\"")) && r["variant"].is_null() == fitted, "{r} {d1:.200}");
            let r = s.run("export.step", more).unwrap();
            assert_eq!(std::fs::read_to_string(r["path"].as_str().unwrap()).unwrap().contains("'D1'"), fitted);
        }
        assert!(s.run("export.ipc2581", json!({"board": 3})).unwrap_err().to_string().contains("no board 3"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ipc2581_preview_lists_the_file_and_a_refusal_keeps_the_folder() {
        let root = std::env::temp_dir().join(format!("coppercraft-ipc-preview-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut s = crate::session();
        s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
        s.run("project.save", json!({"path": root.join("led.ccprj")})).unwrap();
        let dir = root.join("out");
        let file = dir.join("led.xml");
        let preview = s.run("export.ipc2581", json!({"path": file, "preview": true})).unwrap();
        assert_eq!(preview["preview"], json!(true));
        assert!(!dir.exists(), "the preview made the folder");
        let real = s.run("export.ipc2581", json!({"path": file})).unwrap();
        let names = |r: &serde_json::Value| r["list"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(names(&preview), names(&real));
        assert_eq!(names(&real), vec!["led.xml".to_string()]);
        assert_eq!(preview["dir"], real["dir"]);
        assert_eq!(std::path::Path::new(real["dir"].as_str().unwrap()), dir);
        assert_eq!(real["list"][0]["replaces"], json!(false));
        let again = s.run("export.ipc2581", json!({"path": file})).unwrap();
        assert_eq!(again["list"][0]["replaces"], json!(true));
        let snapshot = |d: &std::path::Path| std::fs::read_dir(d).unwrap().flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap())).collect::<std::collections::BTreeMap<_, _>>();
        let before = snapshot(&dir);
        let e = s.run("export.ipc2581", json!({"path": file, "board": 3})).unwrap_err().to_string();
        assert!(e.contains("no board 3"), "{e}");
        assert_eq!(snapshot(&dir), before);
        let _ = std::fs::remove_dir_all(&root);
    }
}
