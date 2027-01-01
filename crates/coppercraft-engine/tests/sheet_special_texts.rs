//! Schematic texts that name a project parameter show its value when drawn, also after they came
//! from Altium, and new Altium files keep them as typed when the originals are gone.

use coppercraft_model::geom::pt;
use coppercraft_model::{Param, sch};
use serde_json::json;
use std::path::{Path, PathBuf};

/// A new project whose sheet has `=Company` as free text and `=Plant` in a part's symbol.
fn source(root: &Path) -> (coppercraft_engine::Session, PathBuf) {
    let mut s = coppercraft_engine::session();
    for (id, v) in [
        ("project.new", json!({"name": "P"})),
        ("sch.sheet.add", json!({"name": "Main"})),
        ("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "3000mil"], "designator": "R1"})),
        ("sch.place.text", json!({"sheet": 0, "at": ["1000mil", "2000mil"], "text": "=Company"})),
    ] {
        s.run(id, v).unwrap();
    }
    for (name, value) in [("Company", "Acme Ltd"), ("Plant", "North")] {
        s.project.params.push(Param { name: name.into(), value: value.into() });
    }
    for it in &mut s.project.sheets[0].items {
        if let sch::Kind::Component(c) = &mut it.kind {
            c.symbol.shapes.push(sch::Shape::Text(sch::Text { at: pt(0, 10_000_000), text: "=Plant".into(), size: 2_540_000, angle: 0.0, justify: Default::default(), font: Default::default() }));
        }
    }
    let r = s.run("export.altium", json!({"dir": root.join("alt")})).unwrap();
    let files: Vec<String> = r["files"].as_array().unwrap().iter().filter_map(|f| f.as_str().map(str::to_string)).collect();
    (s, root.join("alt").join(files.iter().find(|f| f.ends_with(".PrjPcb")).unwrap()))
}

#[test]
fn imported_special_strings_show_the_projects_values() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (_, prj) = source(root);
    let mut back = coppercraft_engine::session();
    back.run("project.import_altium", json!({"path": prj})).unwrap();
    let pdf = root.join("out.pdf");
    back.run("export.pdf.schematic", json!({"path": pdf})).unwrap();
    let text = coppercraft_render::pdf::text(&std::fs::read(&pdf).unwrap());
    assert!(text.contains("Acme Ltd") && text.contains("North"), "{text}");
}

#[test]
fn imported_special_strings_keep_their_names_without_originals() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (_, prj) = source(root);
    let mut back = coppercraft_engine::session();
    back.run("project.import_altium", json!({"path": prj})).unwrap();
    std::fs::remove_dir_all(root.join("alt")).unwrap();
    let r = back.run("export.altium", json!({"dir": root.join("new"), "new_files": true})).unwrap();
    let files: Vec<String> = r["files"].as_array().unwrap().iter().filter_map(|f| f.as_str().map(str::to_string)).collect();
    let prj = root.join("new").join(files.iter().find(|f| f.ends_with(".PrjPcb")).unwrap());
    let mut again = coppercraft_engine::session();
    again.run("project.import_altium", json!({"path": prj})).unwrap();
    let sheet = &again.project.sheets[0];
    assert!(sheet.items.iter().any(|i| matches!(&i.kind, sch::Kind::Text(t) if t.text == "=Company")));
    assert!(sheet.items.iter().any(|i| matches!(&i.kind, sch::Kind::Component(c) if c.symbol.shapes.iter().any(|s| matches!(s, sch::Shape::Text(t) if t.text == "=Plant")))));
}

#[test]
fn a_star_placeholder_does_not_hide_the_standard_names() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut s = coppercraft_engine::session();
    for (id, v) in [
        ("project.new", json!({"name": "P"})),
        ("sch.sheet.add", json!({"name": "Main"})),
        ("sch.place.text", json!({"sheet": 0, "at": ["1000mil", "2000mil"], "text": "=ProjectName"})),
        ("sch.place.text", json!({"sheet": 0, "at": ["1000mil", "1000mil"], "text": "=DocumentName"})),
    ] {
        s.run(id, v).unwrap();
    }
    s.project.params.push(Param { name: "ProjectName".into(), value: "*".into() });
    s.project.sheets[0].params.push(Param { name: "DocumentName".into(), value: "*".into() });
    let r = s.run("export.altium", json!({"dir": root.join("alt")})).unwrap();
    let files: Vec<String> = r["files"].as_array().unwrap().iter().filter_map(|f| f.as_str().map(str::to_string)).collect();
    let prj = root.join("alt").join(files.iter().find(|f| f.ends_with(".PrjPcb")).unwrap());
    let mut back = coppercraft_engine::session();
    back.run("project.import_altium", json!({"path": prj})).unwrap();
    let pdf = root.join("out.pdf");
    back.run("export.pdf.schematic", json!({"path": pdf})).unwrap();
    let text = coppercraft_render::pdf::text(&std::fs::read(&pdf).unwrap());
    assert!(text.contains("P.PrjPcb") && text.contains("Main.SchDoc"), "{text}");
}
