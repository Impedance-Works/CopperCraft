//! An Altium design imported, changed here and sent back: Update PCB lists what somebody changed
//! and nothing else, although its board names things in Altium's way.

use coppercraft_altium::sch::SchDoc;
use coppercraft_engine::Session;
use coppercraft_model::pcb;
use serde_json::{Value, json};
use std::path::PathBuf;

const UPDATE: &str = "pcb.update_from_schematic";

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.run(id, p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn mil(x: i64) -> String {
    format!("{x}mil")
}

/// A resistor at (x, y) mil, its pins 200 mil to the left (1) and right (2).
fn res(s: &mut Session, sheet: usize, des: &str, x: i64, y: i64) {
    run(s, "sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": [mil(x), mil(y)], "designator": des, "value": "10k"}));
}

fn wire(s: &mut Session, sheet: usize, a: (i64, i64), b: (i64, i64)) {
    run(s, "sch.place.wire", json!({"sheet": sheet, "points": [[mil(a.0), mil(a.1)], [mil(b.0), mil(b.1)]]}));
}

fn label(s: &mut Session, sheet: usize, x: i64, y: i64, text: &str) {
    run(s, "sch.place.net_label", json!({"sheet": sheet, "at": [mil(x), mil(y)], "text": text}));
}

/// The ids of the changes an update would make.
fn changes(s: &mut Session) -> Vec<String> {
    let r = run(s, UPDATE, json!({"preview": true}));
    r["changes"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap().to_string()).collect()
}

fn net_of(s: &Session, part: &str, pin: &str) -> String {
    coppercraft_connect::netlist(&s.project).net_of(part, pin).unwrap_or_else(|| panic!("{part}.{pin}")).to_string()
}

/// Call a net on the board something else, as Altium's own compiler would have.
fn on_board(s: &mut Session, from: &str, to: &str) {
    let mut b = (*s.project.boards[0]).clone();
    b.nets.iter_mut().find(|n| n.name == from).unwrap_or_else(|| panic!("no net {from}")).name = to.into();
    s.project.boards[0] = b.into();
}

/// The folders of a test, which are gone when its thread ends, also when it fails.
#[derive(Default)]
struct Made(Vec<PathBuf>);

impl Drop for Made {
    fn drop(&mut self) {
        self.0.iter().for_each(|d| drop(std::fs::remove_dir_all(d)));
    }
}

thread_local! {
    static MADE: std::cell::RefCell<Made> = Default::default();
}

/// R1 to R4 in a row on Main, and R5 and R6 on Channel, which Main opens twice. The Altium
/// project of it is in a folder of the test's own.
fn drawn(name: &str) -> (Session, PathBuf) {
    let dir = std::env::temp_dir().join(format!("coppercraft-sendback-{name}-{}", std::process::id()));
    _ = std::fs::remove_dir_all(&dir);
    MADE.with_borrow_mut(|m| m.0.push(dir.clone()));
    let mut s = coppercraft_engine::session();
    run(&mut s, "project.new", json!({"name": "S"}));
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "sch.sheet.add", json!({"name": "Channel"}));
    s.project.params.push(coppercraft_model::Param { name: "ChannelDesignatorFormatString".into(), value: "$Component$ChannelAlpha".into() });
    for (k, des) in ["R1", "R2", "R3", "R4"].iter().enumerate() {
        res(&mut s, 0, des, 1000 + 1000 * k as i64, 1000);
    }
    for x in [1200, 2200, 3200] {
        wire(&mut s, 0, (x, 1000), (x + 600, 1000));
    }
    for (x, text) in [(800, "WAKEn"), (1300, "SCK"), (1600, "CLK")] {
        label(&mut s, 0, x, 1000, text);
    }
    res(&mut s, 1, "R5", 2000, 2000);
    res(&mut s, 1, "R6", 3000, 2000);
    wire(&mut s, 1, (2200, 2000), (2800, 2000));
    label(&mut s, 1, 2500, 2000, "MID_P");
    for y in [3000, 5000] {
        run(&mut s, "sch.place.sheet_symbol", json!({"sheet": 0, "at": ["4000mil", mil(y)], "child_sheet": "Channel"}));
    }
    run(&mut s, "pcb.board.add", json!({"name": "Board"}));
    run(&mut s, "pcb.outline.rect", json!({"a": [0, 0], "b": ["60mm", "40mm"]}));
    run(&mut s, UPDATE, json!({}));
    (s, dir)
}

/// `s` written as Altium files, and those imported.
fn imported(s: &mut Session, dir: &std::path::Path) -> Session {
    run(s, "export.altium", json!({"dir": dir.join("altium"), "new_files": true}));
    let mut back = coppercraft_engine::session();
    run(&mut back, "project.import_altium", json!({"path": dir.join("altium/S.PrjPcb")}));
    back
}

#[test]
fn an_update_nobody_asked_for_lists_nothing() {
    let (mut s, dir) = drawn("nothing");
    let chosen = net_of(&s, "R1", "2");
    let other = if chosen == "SCK" { "CLK" } else { "SCK" };
    on_board(&mut s, &chosen, other);
    on_board(&mut s, "WAKEn", "WAKEN");
    let own = net_of(&s, "R2", "2");
    on_board(&mut s, &own, if own == "NetR2_2" { "NetR3_1" } else { "NetR2_2" });
    let second = net_of(&s, "R5B", "2");
    assert_ne!(second, "MIDB_P");
    on_board(&mut s, &second, "MIDB_P");
    let mut back = imported(&mut s, &dir);
    assert_eq!(back.project.net_names.len(), 4, "{:?}", back.project.net_names);
    assert_eq!(changes(&mut back), [""; 0]);
    assert_eq!((net_of(&back, "R1", "2").as_str(), net_of(&back, "R1", "1").as_str(), net_of(&back, "R5B", "2").as_str()), (other, "WAKEN", "MIDB_P"));

    // The names are kept in the project's file.
    let file = dir.join("cc/S.ccprj");
    run(&mut back, "project.save", json!({"path": file}));
    let mut again = coppercraft_engine::session();
    run(&mut again, "project.open", json!({"path": file}));
    assert_eq!(changes(&mut again), [""; 0]);

    // A net that somebody renames gets its new name, and the rest keep theirs.
    for i in &mut again.project.sheets[0].items {
        if let coppercraft_model::sch::Kind::NetLabel(l) = &i.kind && l.text == "WAKEn" {
            let mut l = l.clone();
            l.text = "SLEEP".into();
            i.kind = coppercraft_model::sch::Kind::NetLabel(l);
        }
    }
    assert_eq!(changes(&mut again), ["add_net:SLEEP", "change_pad_net:R1.1", "remove_net:WAKEN"]);
    _ = std::fs::remove_dir_all(dir);
}

/// A net that the board calls something its sheets never do is a difference to show.
#[test]
fn a_name_that_is_not_on_the_sheets_is_still_a_change() {
    let (mut s, dir) = drawn("other");
    on_board(&mut s, "WAKEn", "RESET");
    let mut back = imported(&mut s, &dir);
    assert!(back.project.net_names.is_empty(), "{:?}", back.project.net_names);
    assert_eq!(changes(&mut back), ["add_net:WAKEn", "change_pad_net:R1.1", "remove_net:RESET"]);
    _ = std::fs::remove_dir_all(dir);
}

/// A spare part drawn beside the circuit and never numbered is not on Altium's board. One that
/// loses its number here, or is new, still has to be numbered first.
#[test]
fn a_part_altium_never_numbered_stays_off_the_board() {
    let (mut s, dir) = drawn("spare");
    res(&mut s, 0, "R?", 1000, 4000);
    let mut back = imported(&mut s, &dir);
    let r = run(&mut back, UPDATE, json!({"preview": true}));
    assert_eq!(r["changes"], json!([]));
    assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("1 parts of the Altium sheets have no number")), "{r}");
    // KiCad has no such parts: a design from there has to have a number for each.
    let mut kicad = back.clone();
    let mut b = (*kicad.project.boards[0]).clone();
    b.components.iter_mut().filter_map(|c| c.origin.as_mut()).for_each(|o| o.file = "S.kicad_pcb".into());
    kicad.project.boards[0] = b.into();
    for sheet in kicad.project.sheets.iter_mut() {
        sheet.items.iter_mut().filter_map(|i| i.origin.as_mut()).for_each(|o| o.file = "S.kicad_sch".into());
    }
    assert!(kicad.run(UPDATE, json!({})).unwrap_err().to_string().contains("annotate first"));
    let mut lost = back.clone();
    run(&mut lost, "sch.set_param", json!({"designator": "R1", "name": "Designator", "value": "R?"}));
    assert!(lost.run(UPDATE, json!({})).unwrap_err().to_string().contains("annotate first"));
    res(&mut back, 0, "R?", 1000, 5000);
    assert!(back.run(UPDATE, json!({})).unwrap_err().to_string().contains("annotate first"));
    _ = std::fs::remove_dir_all(dir);
}

/// What Altium writes for no comment, a part with nothing for a board, and a pair that the board
/// has under a name with other capitals.
#[test]
fn what_the_board_cannot_show_is_not_a_change() {
    let (mut s, dir) = drawn("shown");
    label(&mut s, 0, 2300, 1000, "RXC0_P");
    label(&mut s, 0, 3300, 1000, "RXC0_N");
    for (x, polarity) in [(2400, "Positive"), (3400, "Negative")] {
        run(&mut s, "sch.place.directives.parameter_set", json!({"sheet": 0, "at": [mil(x), "1000mil"], "params": {"DifferentialPair": "RXC0", "Polarity": polarity}}));
    }
    run(&mut s, UPDATE, json!({}));
    let mut b = (*s.project.boards[0]).clone();
    b.pairs.iter_mut().find(|p| p.name == "RXC0").unwrap().name = "RxC0".into();
    b.schematic_constraints = pcb::SchematicConstraints::default();
    s.project.boards[0] = b.into();
    let mut back = imported(&mut s, &dir);
    assert_eq!(changes(&mut back), [""; 0]);
    run(&mut back, "sch.set_param", json!({"designator": "R1", "name": "Comment", "value": "*"}));
    assert_eq!(changes(&mut back), [""; 0]);
    _ = std::fs::remove_dir_all(dir);
}

/// `s` exported over a copy of the Altium files it came from, those imported again, and what the
/// export warned of.
fn sent_back(s: &mut Session, dir: &std::path::Path) -> (Session, String) {
    let out = dir.join("out");
    _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).unwrap();
    for f in std::fs::read_dir(dir.join("altium")).unwrap().map(|f| f.unwrap().path()).filter(|f| f.is_file()) {
        std::fs::copy(&f, out.join(f.file_name().unwrap())).unwrap();
    }
    let r = run(s, "export.altium", json!({"dir": out}));
    let mut back = coppercraft_engine::session();
    run(&mut back, "project.import_altium", json!({"path": out.join("S.PrjPcb")}));
    (back, r["warnings"].to_string())
}

/// Everything on the sheets, and each board part with its place and the nets of its pads.
fn things(s: &Session) -> Vec<String> {
    let mut out: Vec<String> = s.project.sheets.iter().enumerate().flat_map(|(n, sh)| sh.items.iter().map(move |i| format!("{n} {}", serde_json::to_string(&i.kind).unwrap()))).collect();
    let b = &s.project.boards[0];
    for c in &b.components {
        let pads: Vec<_> = c.footprint.items.iter().filter_map(|i| match &i.kind {
            pcb::Kind::Pad(p) => Some((p.name.clone(), i.net.map(|n| b.nets[n.0 as usize].name.clone()))),
            _ => None,
        }).collect();
        out.push(format!("board {} {} {:?} {pads:?}", c.designator, c.footprint.name, c.placement));
    }
    out
}

/// What is in `a` and not in `b`, each as often as it is missing.
fn minus(a: &[String], b: &[String]) -> Vec<String> {
    let mut b = b.to_vec();
    a.iter().filter(|x| b.iter().position(|y| y == *x).map(|k| b.swap_remove(k)).is_none()).cloned().collect()
}

/// One edit through the whole path: the board follows, the files say what the design says, and
/// nothing but what holds a word of `about` is different in them. Gives the files read again.
fn edit(name: &str, about: &[&str], change: impl Fn(&mut Session)) -> (Session, String) {
    let (mut s, dir) = drawn(name);
    let mut s = imported(&mut s, &dir);
    assert_eq!(changes(&mut s), [""; 0]);
    let before = things(&s);
    change(&mut s);
    assert_ne!(changes(&mut s), [""; 0]);
    run(&mut s, UPDATE, json!({}));
    let (mut back, warnings) = sent_back(&mut s, &dir);
    assert_eq!(coppercraft_connect::netlist(&back.project).nets, coppercraft_connect::netlist(&s.project).nets);
    assert_eq!(changes(&mut back), [""; 0]);
    let after = things(&back);
    for x in minus(&before, &after).iter().chain(&minus(&after, &before)) {
        assert!(about.iter().any(|a| x.contains(a)), "{name}: {x}");
    }
    assert_ne!(before, after);
    _ = std::fs::remove_dir_all(dir);
    (back, warnings)
}

fn part<'a>(s: &'a Session, d: &str) -> Option<&'a coppercraft_model::sch::Component> {
    s.project.sch_components().map(|c| c.1).find(|c| c.designator == d)
}

fn delete(s: &mut Session, d: &str) {
    let id = s.project.sheets[0].items.iter().find(|i| matches!(&i.kind, coppercraft_model::sch::Kind::Component(c) if c.designator == d)).unwrap().id;
    run(s, "edit.delete", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}]}));
}

#[test]
fn each_kind_of_edit_changes_only_its_own_things_in_the_altium_files() {
    let value = |s: &Session, d: &str| coppercraft_model::param(&part(s, d).unwrap().params, "Value").map(str::to_string);
    let (back, _) = edit("value", &["\"R2\""], |s| _ = run(s, "sch.set_param", json!({"designator": "R2", "name": "Value", "value": "4k7"})));
    assert_eq!((value(&back, "R2").as_deref(), value(&back, "R3").as_deref()), (Some("4k7"), Some("10k")));

    let (back, _) = edit("add", &["\"R9\"", "board R9", "WAKEn"], |s| {
        res(s, 0, "R9", 1000, 6000);
        label(s, 0, 800, 6000, "WAKEn");
    });
    assert_eq!((net_of(&back, "R9", "1").as_str(), back.project.boards[0].components.len()), ("WAKEn", 9));

    let (back, _) = edit("delete", &["\"R4\"", "board R4", "board R3"], |s| delete(s, "R4"));
    assert!(part(&back, "R4").is_none() && back.project.boards[0].components.iter().all(|c| c.designator != "R4"));

    let (back, _) = edit("rename", &["WAKEn", "SLEEP"], |s| {
        let id = s.project.sheets[0].items.iter().find(|i| matches!(&i.kind, coppercraft_model::sch::Kind::NetLabel(l) if l.text == "WAKEn")).unwrap().id;
        run(s, "sch.set_property", json!({"sheet": 0, "id": id, "name": "text", "value": "SLEEP"}));
    });
    assert_eq!(net_of(&back, "R1", "1"), "SLEEP");

    let (back, _) = edit("wire", &["\"wire\"", "board R1", "board R4"], |s| {
        wire(s, 0, (800, 1000), (800, 400));
        wire(s, 0, (800, 400), (4200, 400));
        wire(s, 0, (4200, 400), (4200, 1000));
    });
    assert_eq!(net_of(&back, "R4", "2"), "WAKEn");
}

/// The files get the new part, on the sheet and on the board, as the same part.
#[test]
fn a_replaced_part_goes_into_the_altium_files_with_its_new_footprint() {
    let (mut back, warnings) = edit("swap", &["\"R2\"", "board R2"], |s| {
        run(s, "sch.component.replace", json!({"designator": "R2", "part": "RES-1206", "value": "4k7"}));
    });
    let r2 = part(&back, "R2").unwrap().clone();
    let wide = back.library.get("RES-1206").unwrap().footprint.name.clone();
    assert_eq!((r2.lib_ref.as_str(), &r2.footprints), ("RES-1206", &vec![wide.clone()]));
    assert_eq!(coppercraft_model::param(&r2.params, "Value"), Some("4k7"));
    let on: Vec<_> = back.project.boards[0].components.iter().filter(|c| c.designator == "R2").collect();
    assert_eq!((on.len(), on[0].footprint.name.as_str()), (1, wide.as_str()));
    assert!(!warnings.contains("still the old") && !warnings.contains("RES-1206"), "{warnings}");
    // It is one part to Altium: a new number on the sheet finds it on the board.
    run(&mut back, "sch.set_param", json!({"designator": "R2", "name": "Designator", "value": "R20"}));
    let r = run(&mut back, UPDATE, json!({}));
    assert!(r["renamed"].to_string().contains("R20") && r["added"] == json!([]), "{r}");
}

/// A symbol with its pins further apart and the other way round: it is turned and wired, and the
/// files get just that. `edit` compares every net.
#[test]
fn a_part_with_another_symbol_keeps_its_nets_through_the_altium_files() {
    let (back, _) = edit("symbol", &["\"R2\"", "board R2", "\"wire\""], |s| {
        let mut p = s.library.get("RES-1206").unwrap().clone();
        p.id = "WIDE-SYMBOL".into();
        let other = |y: &mut coppercraft_model::sch::Symbol| {
            y.pins.iter_mut().for_each(|p| p.at.y += 2_540_000);
            let first = y.pins[0].number.clone();
            y.pins[0].number = std::mem::replace(&mut y.pins[1].number, first);
        };
        other(&mut p.symbol);
        p.units.iter_mut().for_each(other);
        s.library.add([p]);
        let nets = coppercraft_connect::netlist(&s.project).nets;
        let r = run(s, "sch.component.replace", json!({"designator": "R2", "part": "WIDE-SYMBOL", "value": "4k7"}));
        assert_eq!(coppercraft_connect::netlist(&s.project).nets, nets, "{r}");
        assert_eq!(r["replaced"][0]["moved"].as_array().unwrap().len(), 1, "{r}");
    });
    assert_eq!(part(&back, "R2").unwrap().lib_ref, "WIDE-SYMBOL");
}

/// Every record of the sheet Main in the Altium files in `dir`, as text.
fn records(dir: &std::path::Path) -> Vec<String> {
    let doc = SchDoc::read(&dir.join("Main.SchDoc")).unwrap();
    doc.header.records.iter().chain(doc.additional.iter().flat_map(|a| &a.records)).map(|r| r.fields().iter().map(|(k, v)| format!("{k}={}|", String::from_utf8_lossy(v))).collect()).collect()
}

/// The unique ids that more than one record of Main has.
fn doubled(dir: &std::path::Path) -> Vec<String> {
    let doc = SchDoc::read(&dir.join("Main.SchDoc")).unwrap();
    let mut seen = std::collections::BTreeSet::new();
    doc.header.records.iter().chain(doc.additional.iter().flat_map(|a| &a.records)).filter_map(|r| r.get_str("UNIQUEID")).filter(|id| !seen.insert(id.clone())).collect()
}

/// The parameters of a part but for the Comment that only shows its Value: one without a Comment is
/// written with that.
fn own_params(c: &coppercraft_model::sch::Component) -> impl Iterator<Item = &coppercraft_model::Param> {
    c.params.iter().filter(|p| !(p.name == "Comment" && p.value == "=Value"))
}

/// What `sent_back` wrote takes the place of the originals, as a person does with an export.
fn over_the_originals(dir: &std::path::Path) {
    for f in std::fs::read_dir(dir.join("out")).unwrap().map(|f| f.unwrap().path()).filter(|f| f.is_file()) {
        std::fs::copy(&f, dir.join("altium").join(f.file_name().unwrap())).unwrap();
    }
}

/// The Altium files opened as somebody does who works on them here for longer.
fn opened(dir: &std::path::Path) -> Session {
    let mut s = coppercraft_engine::session();
    s.altium_originals = Some(dir.join("kept"));
    run(&mut s, "project.import_altium", json!({"path": dir.join("altium/S.PrjPcb")}));
    s
}

fn replace(s: &mut Session, d: &str, part: &str) {
    run(s, "sch.component.replace", json!({"designator": d, "part": part, "value": "4k7", "connections": "leave"}));
}

/// Parts replaced and added in one save, and once more on what that gave: no two records have one
/// id, and each part on the board is one part of the sheet.
#[test]
fn every_id_in_the_file_is_one_records_own() {
    let (mut s, dir) = drawn("ids");
    let mut s = imported(&mut s, &dir);
    for (k, (new, part, with, y)) in [("R9", "R2", "RES-1206", 6000), ("R10", "R3", "RES-1206", 7000), ("R11", "R2", "RES-0805", 8000)].into_iter().enumerate() {
        replace(&mut s, part, with);
        res(&mut s, 0, new, 1000, y);
        // One like nothing on the sheet.
        run(&mut s, "sch.place.part", json!({"sheet": 0, "part": (["CAP-0805", "LED-0603", "CAP-0603"][k]), "at": ["3000mil", mil(y)], "designator": format!("X{k}")}));
        run(&mut s, UPDATE, json!({}));
        let (mut back, _) = sent_back(&mut s, &dir);
        assert_eq!(doubled(&dir.join("out")), [""; 0], "save {k}");
        assert_eq!(changes(&mut back), [""; 0], "save {k}");
        let mut other = back.clone();
        run(&mut other, "sch.set_param", json!({"designator": new, "name": "Designator", "value": "R99"}));
        let r = run(&mut other, UPDATE, json!({}));
        assert!(r["renamed"].to_string().contains("R99") && r["added"] == json!([]), "save {k}: {r}");
        over_the_originals(&dir);
        s = opened(&dir);
    }
    _ = std::fs::remove_dir_all(dir);
}

/// A replaced part is drawn once. When Altium's files have it, it is a part like the others: what
/// was changed on it there stays, whatever is changed here later.
#[test]
fn a_replaced_part_is_not_drawn_again_at_the_next_export() {
    let (mut s, dir) = drawn("once");
    imported(&mut s, &dir);
    let mut s = opened(&dir);
    replace(&mut s, "R2", "RES-1206");
    run(&mut s, UPDATE, json!({}));
    sent_back(&mut s, &dir);
    over_the_originals(&dir);
    // In Altium: a body colour, a library, and a colour of the designator.
    let file = dir.join("altium/Main.SchDoc");
    let mut doc = SchDoc::read(&file).unwrap();
    let at = doc.objects().iter().position(|r| r.get_str("LIBREFERENCE").as_deref() == Some("RES-1206")).unwrap();
    let name = doc.designator_record(at).unwrap();
    doc.objects_mut()[at].set("SOURCELIBRARYNAME", "Company.DbLib");
    doc.objects_mut()[at].set("DATABASETABLENAME", "Resistors");
    doc.objects_mut()[at].set("AREACOLOR", "123456");
    doc.objects_mut()[name].set("COLOR", "255");
    doc.write(&file).unwrap();
    let theirs = records(&dir.join("altium"));
    run(&mut s, "project.reload_altium", json!({"keep": true}));

    let (_, warnings) = sent_back(&mut s, &dir);
    assert_eq!(records(&dir.join("out")), theirs, "nothing was edited");
    assert!(!warnings.contains("not all of"), "{warnings}");
    run(&mut s, "sch.set_param", json!({"designator": "R1", "name": "Value", "value": "1M"}));
    sent_back(&mut s, &dir);
    let ours = records(&dir.join("out"));
    let (gone, new) = (minus(&theirs, &ours), minus(&ours, &theirs));
    assert!(gone.len() == 1 && new.len() == 1 && new.iter().all(|r| r.contains("1M")), "{gone:#?} {new:#?}");
    _ = std::fs::remove_dir_all(dir);
}

/// Another symbol under the same library name is drawn when the part was replaced. A symbol that is
/// only read otherwise, as on a sheet an older CopperCraft imported, leaves the file as it was.
#[test]
fn only_a_replaced_part_is_drawn_again_for_its_symbol() {
    let (mut s, dir) = drawn("same-name");
    imported(&mut s, &dir);
    let original = records(&dir.join("altium"));
    let mut s = opened(&dir);
    let with = |s: &Session| part(s, "R2").unwrap().symbol.pins[0].at;
    let mut old = s.clone();
    for i in &mut old.project.sheets[0].items {
        if let coppercraft_model::sch::Kind::Component(c) = &mut i.kind && c.designator == "R2" {
            c.symbol.pins[0].part = 1 - c.symbol.pins[0].part;
        }
    }
    sent_back(&mut old, &dir);
    assert_eq!(records(&dir.join("out")), original);

    let mut p = coppercraft_parts::builtin().into_iter().find(|p| p.id == "RES-0603").unwrap();
    let far = |y: &mut coppercraft_model::sch::Symbol| y.pins.iter_mut().for_each(|p| p.at.y += 2_540_000);
    far(&mut p.symbol);
    p.units.iter_mut().for_each(far);
    s.library.add([p]);
    let before = with(&s);
    replace(&mut s, "R2", "RES-0603");
    assert_eq!(part(&s, "R2").unwrap().lib_ref, "RES-0603");
    assert_ne!(with(&s), before);
    run(&mut s, UPDATE, json!({}));
    let (back, _) = sent_back(&mut s, &dir);
    assert_eq!(with(&back), with(&s));
    _ = std::fs::remove_dir_all(dir);
}

/// Both units of a replaced part are drawn once, each under the id it has on the board's side.
#[test]
fn the_units_of_a_replaced_part_are_sent_back_together() {
    let (mut s, dir) = drawn("units");
    for (d, y) in [("U1", 6000), ("U2", 9000)] {
        for unit in [1, 2] {
            run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "OPAMP-DUAL-SOIC8", "at": [mil(3000 * unit), mil(y)], "designator": d, "unit": unit}));
        }
    }
    run(&mut s, UPDATE, json!({}));
    let mut s = imported(&mut s, &dir);
    let units = |s: &Session, d: &str| s.project.sch_components().map(|c| c.1).filter(|c| c.designator == d).map(|c| (c.part, (c.lib_ref.clone(), c.unique_id.clone(), c.params.iter().filter(|p| !p.name.starts_with('_')).cloned().collect::<Vec<_>>()))).collect::<std::collections::BTreeMap<_, _>>();
    let u1 = units(&s, "U1");
    run(&mut s, "sch.component.replace", json!({"designator": "U2", "part": "LM358DR"}));
    run(&mut s, UPDATE, json!({}));
    let (mut back, _) = sent_back(&mut s, &dir);
    assert_eq!(doubled(&dir.join("out")), [""; 0]);
    assert_eq!(changes(&mut back), [""; 0]);
    assert_eq!((units(&back, "U1"), units(&back, "U2")), (u1, units(&s, "U2")));
    let u2 = units(&back, "U2");
    assert!(u2.len() == 2 && u2.values().all(|u| u.0 == "LM358DR"), "{u2:?}");
    _ = std::fs::remove_dir_all(dir);
}

/// Edits of every kind in one save, on records that move each other's numbers.
#[test]
fn many_edits_go_back_in_one_save() {
    let (mut s, dir) = drawn("many");
    let mut s = imported(&mut s, &dir);
    for (d, name, value) in [("R1", "Tolerance", "1%"), ("R1", "Note", "h\u{e9}llo \u{3a9}"), ("R3", "Rating", "2")] {
        run(&mut s, "sch.set_param", json!({"designator": d, "name": name, "value": value}));
    }
    replace(&mut s, "R2", "RES-1206");
    run(&mut s, "sch.tools.footprint_manager.set", json!({"designators": ["R3"], "footprint": "RES-0805"}));
    delete(&mut s, "R4");
    res(&mut s, 0, "R9", 1000, 6000);
    run(&mut s, "sch.set_param", json!({"designator": "R9", "name": "Extra", "value": "x"}));
    run(&mut s, UPDATE, json!({}));
    let (mut back, _) = sent_back(&mut s, &dir);
    assert_eq!((doubled(&dir.join("out")), changes(&mut back)), (vec![], vec![]));
    assert!(part(&back, "R4").is_none());
    let shown = |s: &Session, d: &str| {
        let c = part(s, d).unwrap();
        let mut params: Vec<_> = own_params(c).filter(|p| !p.name.starts_with('_')).map(|p| (p.name.clone(), p.value.clone())).collect();
        params.sort();
        (c.lib_ref.clone(), c.footprints[0].clone(), params)
    };
    for d in ["R1", "R2", "R3", "R9"] {
        assert_eq!(shown(&back, d), shown(&s, d));
    }
    _ = std::fs::remove_dir_all(dir);
}

/// Change the parts of the sheet Main called `d` as nothing but the project's file could say it.
fn params_of(s: &mut Session, d: &str, change: impl Fn(&mut Vec<coppercraft_model::Param>)) {
    for i in &mut s.project.sheets[0].items {
        if let coppercraft_model::sch::Kind::Component(c) = &mut i.kind && c.designator == d {
            change(&mut c.params);
        }
    }
}

/// A parameter that only gets other capitals is renamed on its own record, which keeps the rest.
#[test]
fn a_parameter_with_other_capitals_is_renamed_in_the_file() {
    for value in ["10k", "4k7"] {
        let (mut s, dir) = drawn("capitals");
        let mut s = imported(&mut s, &dir);
        let before = records(&dir.join("altium"));
        params_of(&mut s, "R1", |p| *p.iter_mut().find(|p| p.name == "Value").unwrap() = coppercraft_model::Param { name: "VALUE".into(), value: value.into() });
        sent_back(&mut s, &dir);
        let after = records(&dir.join("out"));
        let (gone, new) = (minus(&before, &after), minus(&after, &before));
        assert_eq!((gone.len(), new.len()), (1, 1), "{gone:#?} {new:#?}");
        assert_eq!(gone[0].replace("NAME=Value|TEXT=10k|", &format!("NAME=VALUE|TEXT={value}|")), new[0]);
        _ = std::fs::remove_dir_all(dir);
    }
}

/// Two parameters whose names differ only by their capitals are not taken for each other.
#[test]
fn parameters_of_one_name_keep_their_own_values() {
    let (mut s, dir) = drawn("twice");
    params_of(&mut s, "R1", |p| p.push(coppercraft_model::Param { name: "VALUE".into(), value: "second".into() }));
    let mut s = imported(&mut s, &dir);
    let before = records(&dir.join("altium"));
    assert!(before.iter().any(|r| r.contains("NAME=VALUE|TEXT=second")));
    let mut one = s.clone();
    params_of(&mut one, "R1", |p| p.iter_mut().find(|p| p.name == "VALUE").unwrap().value = "third".into());
    sent_back(&mut one, &dir);
    let gone = minus(&before, &records(&dir.join("out")));
    assert!(gone.len() == 1 && gone[0].contains("NAME=VALUE|TEXT=second"), "{gone:#?}");
    run(&mut s, "sch.set_param", json!({"designator": "R1", "name": "Note", "value": "x"}));
    let (_, warnings) = sent_back(&mut s, &dir);
    assert_eq!(records(&dir.join("out")), before);
    assert!(warnings.contains("R1") && warnings.contains("two of one name"), "{warnings}");
    _ = std::fs::remove_dir_all(dir);
}

/// The harness records of `doc` as some Altium files have them: their owners are not said to be in
/// the harness stream.
fn harness_by_number(doc: &mut SchDoc) {
    let owned: Vec<_> = doc.additional.as_mut().unwrap().records.iter_mut().filter(|r| r.get_str("OWNERINDEXADDITIONALLIST").is_some()).collect();
    assert!(!owned.is_empty());
    for r in owned {
        r.remove("OWNERINDEXADDITIONALLIST");
        r.set("OWNERINDEX", "1");
    }
}

/// Some harness records count on the numbers the others have, so no part can be drawn anew on their
/// sheet. The old one then stays whole, and is not given the value and number of the new one.
#[test]
fn a_part_that_cannot_be_replaced_in_the_file_stays_whole() {
    let (mut s, dir) = drawn("fixed");
    run(&mut s, "sch.place.harness_connector", json!({"sheet": 0, "at": ["1000mil", "7000mil"], "type": "SPI", "entries": ["MOSI", "SCK"]}));
    imported(&mut s, &dir);
    rounds::in_altium(&dir, harness_by_number);
    let before = records(&dir.join("altium"));
    let mut s = opened(&dir);
    replace(&mut s, "R2", "RES-1206");
    run(&mut s, "sch.set_param", json!({"designator": "R1", "name": "Value", "value": "1M"}));
    let (_, warnings) = sent_back(&mut s, &dir);
    let after = records(&dir.join("out"));
    let (gone, new) = (minus(&before, &after), minus(&after, &before));
    assert!(gone.len() == 1 && new.len() == 1 && new[0].contains("TEXT=1M|"), "{gone:#?} {new:#?}");
    assert!(warnings.contains("R2 was replaced here, and in the SchDoc is still the old part") && warnings.contains("replace it in Altium too"), "{warnings}");
    assert!(!warnings.contains("not all of part R2"), "{warnings}");
    _ = std::fs::remove_dir_all(dir);
}

mod chains;
mod elsewhere;
mod lost;
mod net;
mod review;
mod rounds;
mod named;
mod no_clash;
mod order;
mod wide;
