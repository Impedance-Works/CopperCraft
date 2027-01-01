//! What an export or a reload would lose without a word is refused instead.

use super::*;
use coppercraft_model::Origin;
use coppercraft_model::sch::Kind;

fn origin(file: &str, stream: &str, index: u32) -> Option<Origin> {
    Some(Origin { file: file.into(), stream: stream.into(), index })
}

/// The project as imported, with the record each part comes from put wrong by `spoil`: the export
/// names the part, and leaves the folder as it was.
fn refuses(name: &str, names: &[&str], spoil: impl FnOnce(&mut Session)) {
    let (mut s, dir) = drawn(&format!("net-{name}"));
    imported(&mut s, &dir);
    let mut s = opened(&dir);
    spoil(&mut s);
    let out = dir.join("out");
    let e = s.run("export.altium", json!({"dir": out})).expect_err(name).to_string();
    assert!(names.iter().all(|n| e.contains(n)) && e.contains("nothing was written") && e.contains("new_files"), "{name}: {e}");
    assert!(!out.exists(), "{name}: something was written");
    _ = std::fs::remove_dir_all(dir);
}

fn on_sheet(s: &mut Session, d: &str, o: Option<Origin>) {
    s.project.sheets[0].items.iter_mut().find(|i| matches!(&i.kind, Kind::Component(c) if c.designator == d)).unwrap().origin = o;
}

#[test]
fn an_export_that_would_lose_something_is_refused() {
    refuses("board record", &["R2 (Main.SchDoc)"], |s| on_sheet(s, "R2", origin("Main.SchDoc", "Tracks6", 48)));
    refuses("no such record", &["R2 (Main.SchDoc)"], |s| on_sheet(s, "R2", origin("Main.SchDoc", "FileHeader", 9999)));
    refuses("another file", &["R3 (Main.SchDoc)"], |s| on_sheet(s, "R3", origin("Channel.SchDoc", "FileHeader", 3)));
    refuses("one record for two", &["a wire at"], |s| {
        let wires: Vec<usize> = s.project.sheets[0].items.iter().enumerate().filter(|(_, i)| matches!(i.kind, Kind::Wire { .. })).map(|(k, _)| k).collect();
        let o = s.project.sheets[0].items[wires[0]].origin.clone();
        s.project.sheets[0].items[wires[1]].origin = o;
    });
    refuses("board part", &["R2 (Board.PcbDoc)"], |s| {
        let b = &mut s.project.boards[0];
        b.components.iter_mut().find(|c| c.designator == "R2").unwrap().origin = origin("Board.PcbDoc", "Components6", 999);
    });
    refuses("board track", &["a track at 1.00, 2.00 mm (Board.PcbDoc)"], |s| {
        run(s, "pcb.place.line", json!({"board": 0, "layer": 0, "points": [["1mm", "2mm"], ["5mm", "2mm"]], "width": "0.2mm"}));
        s.project.boards[0].items.last_mut().unwrap().origin = origin("Board.PcbDoc", "Tracks6", 9999);
    });
}
