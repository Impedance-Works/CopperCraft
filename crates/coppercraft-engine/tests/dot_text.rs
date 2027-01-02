//! Board text that names a project parameter as Altium does (`.rev`) shows its value in every view
//! and output, while the design and Altium files keep the name.

use coppercraft_engine::Session;
use coppercraft_model::pcb::{Kind, TextBox};
use coppercraft_model::{Param, Project, panel};
use serde_json::{Value, json};
use std::path::Path;

const BOXED: &str = ".project_title  .rev";

/// A 60 x 30 mm board with `texts` on the top silkscreen; the ones marked have a box, as Altium's
/// text frames do.
fn board(texts: &[(&str, bool)]) -> Session {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["60mm", "30mm"]})).unwrap();
    for (n, v) in [("project_title", "DD2090 4CAM FFC"), ("rev", "R7M1E7"), ("empty", ""), ("Print_Date", "today")] {
        s.project.params.push(Param { name: n.into(), value: v.into() });
    }
    for (i, (text, boxed)) in texts.iter().enumerate() {
        s.run("pcb.place.text", json!({"board": 0, "at": ["2mm", format!("{}mm", 2 + 3 * i)], "text": text})).unwrap();
        if let Kind::Text(t) = &mut s.project.boards[0].items[i].kind {
            t.text_box = boxed.then_some(TextBox { width: 50_000_000, height: 2_000_000, justify: 3 });
        }
    }
    s
}

fn words(b: &coppercraft_model::pcb::Board) -> Vec<&str> {
    b.items.iter().filter_map(|i| if let Kind::Text(t) = &i.kind { Some(t.text.as_str()) } else { None }).collect()
}

fn typed(p: &Project) -> Vec<&str> {
    words(&p.boards[0])
}

/// The top silkscreen Gerber without its dates, and what the export warned about.
fn silk(s: &mut Session, dir: &Path) -> (String, Vec<String>) {
    let r = s.run("export.gerbers", json!({"board": 0, "dir": dir})).unwrap();
    let file = r["files"].as_array().unwrap().iter().filter_map(Value::as_str).find(|f| f.contains("F_Silk")).unwrap();
    let text = std::fs::read_to_string(dir.join(file)).unwrap();
    let body = text.lines().filter(|l| !l.contains("CreationDate") && !l.contains("ProjectId")).collect::<Vec<_>>().join("\n");
    (body, r["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).filter(|w| w.contains("as it is typed")).map(str::to_string).collect())
}

#[test]
fn the_values_are_made_and_the_names_are_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let names = [(BOXED, true), (".PROJECT_TITLE", false), (".rev", false)];
    let mut s = board(&names);
    let values = ["DD2090 4CAM FFC  R7M1E7", "DD2090 4CAM FFC", "R7M1E7"];
    assert_eq!(words(&panel::shown(&s.project, 0).unwrap()), values);
    let (got, warned) = silk(&mut s, &dir.join("g"));
    assert_eq!((got, warned), silk(&mut board(&values.map(|v| (v, false))), &dir.join("v")), "the Gerber is that of the words themselves");

    // The value changes, and undo brings back the names, not the words.
    s.run("pcb.set_text", json!({"board": 0, "id": s.project.boards[0].items[2].id.0, "text": "REV A"})).unwrap();
    s.undo();
    let kept = names.map(|n| n.0);
    assert_eq!(typed(&s.project), kept);
    s.run("project.save", json!({"path": dir.join("P.ccprj")})).unwrap();
    let mut o = coppercraft_engine::session();
    o.run("project.open", json!({"path": dir.join("P.ccprj")})).unwrap();
    assert_eq!(typed(&o.project), kept);

    // Altium fills them in itself: new files, and those written over them, hold the names.
    s.run("export.altium", json!({"dir": dir.join("a")})).unwrap();
    let file = |d: &str, ext: &str| std::fs::read_dir(dir.join(d)).unwrap().map(|f| f.unwrap().path()).find(|p| p.extension().is_some_and(|e| e == ext)).unwrap();
    let prj = file("a", "PrjPcb");
    let mut a = coppercraft_engine::session();
    a.run("project.import_altium", json!({"path": prj})).unwrap();
    assert_eq!((typed(&a.project), words(&panel::shown(&a.project, 0).unwrap())), (kept.to_vec(), values.to_vec()));
    a.run("export.altium", json!({"dir": dir.join("over"), "source": prj})).unwrap();
    assert!(std::fs::read(file("a", "PcbDoc")).unwrap() == std::fs::read(file("over", "PcbDoc")).unwrap(), "an untouched board is written back as it was");

    // KiCad has no such names: its file holds the words.
    s.run("export.kicad", json!({"dir": dir.join("k"), "name": "p"})).unwrap();
    let k = std::fs::read_to_string(file("k", "kicad_pcb")).unwrap();
    assert!(k.contains(values[0]) && !k.contains(".rev"));
}

#[test]
fn the_title_blocks_revision_parameter_fills_the_dot_name() {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["60mm", "30mm"]})).unwrap();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s.run("sch.sheet.template.apply", json!({"rev": "R7"})).unwrap();
    s.run("pcb.place.text", json!({"board": 0, "at": ["2mm", "2mm"], "text": ".rev"})).unwrap();
    assert_eq!(words(&panel::shown(&s.project, 0).unwrap()), ["R7"]);
}

#[test]
fn a_name_with_no_value_is_made_as_typed_and_said_once() {
    let tmp = tempfile::tempdir().unwrap();
    let cases = [
        (".lot", false, Some("add a project parameter `lot`")),
        (".empty", false, Some("add a project parameter `empty`")),
        (".Print_Date", false, Some("depends on the day or the layer")),
        ("REV .rev", false, Some("only in a text with a box")),
        (".5mm", false, None),
        ("...", false, None),
        ("(.GTL)", false, None),
    ];
    for (i, (text, boxed, says)) in cases.into_iter().enumerate() {
        let mut s = board(&[(text, boxed), (text, boxed)]);
        assert_eq!(words(&panel::shown(&s.project, 0).unwrap()), [text; 2]);
        let (_, warned) = silk(&mut s, &tmp.path().join(i.to_string()));
        assert_eq!(warned.len(), usize::from(says.is_some()), "{text}: {warned:?}");
        if let Some(says) = says {
            assert!(warned[0].contains(says) && warned[0].contains(text) && warned[0].contains("top silkscreen"), "{warned:?}");
        }
    }
}
