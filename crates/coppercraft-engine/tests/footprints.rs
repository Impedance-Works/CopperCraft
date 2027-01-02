//! Footprints that belong to a library and parts that link to them (#649).

use coppercraft_engine::Session;
use coppercraft_model::pcb;
use coppercraft_parts::cclib;
use serde_json::{Value, json};
use std::path::PathBuf;

fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, v.clone()).unwrap_or_else(|e| panic!("{id} {v}: {e}"))
}

fn refused(s: &mut Session, id: &str, v: Value) -> String {
    s.run(id, v).unwrap_err().to_string()
}

fn has(text: &str, words: &[&str]) {
    for w in words { assert!(text.contains(w), "`{w}` is not in: {text}") }
}

fn pads(f: &pcb::Footprint) -> usize {
    f.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Pad(_))).count()
}

struct Bench { s: Session, dir: PathBuf }

impl Drop for Bench {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); }
}

impl Bench {
    /// A saved project with a sheet and a board.
    fn new(name: &str) -> Bench {
        let dir = std::env::temp_dir().join(format!("coppercraft-footprints-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = coppercraft_engine::session();
        run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
        run(&mut s, "pcb.board.add", json!({"name": "PCB1"}));
        run(&mut s, "project.save", json!({"path": dir.join("t.ccprj")}));
        Bench { s, dir }
    }
    fn lib(&self) -> cclib::Contents {
        cclib::read(&self.dir.join("t.cclib")).unwrap()
    }
    /// The project saved and opened again.
    fn reopened(&mut self) -> Session {
        run(&mut self.s, "project.save", json!({}));
        let mut s = coppercraft_engine::session();
        run(&mut s, "project.open", json!({"path": self.dir.join("t.ccprj")}));
        s
    }
    /// A saved two-pad footprint that no part uses.
    fn footprint(&mut self, name: &str) {
        run(&mut self.s, "footprint.new", json!({"name": name}));
        let id = format!("footprint:{name}");
        for x in ["-1mm", "1mm"] {
            run(&mut self.s, "part.pad.add", json!({"part": id, "at": [x, 0], "size": ["1mm", "1mm"]}));
        }
        run(&mut self.s, "footprint.save", json!({"footprint": name}));
        run(&mut self.s, "part.close", json!({"part": id}));
    }
    /// A saved and closed two-pin part linked to `footprint`.
    fn part(&mut self, id: &str, footprint: &str) {
        run(&mut self.s, "part.new", json!({"id": id, "prefix": "U"}));
        for (x, side) in [("-300mil", "left"), ("300mil", "right")] {
            run(&mut self.s, "part.pin.add", json!({"part": id, "at": [x, 0], "side": side}));
        }
        run(&mut self.s, "part.footprint.use", json!({"part": id, "from": footprint}));
        run(&mut self.s, "part.save", json!({"part": id}));
        run(&mut self.s, "part.close", json!({"part": id}));
    }
    fn place(&mut self, part: &str, designator: &str, x: &str) {
        run(&mut self.s, "sch.place.part", json!({"sheet": 0, "part": part, "at": [x, "2000mil"], "designator": designator}));
    }
}

#[test]
fn a_footprint_needs_no_part_and_stays_in_the_library() {
    let mut b = Bench::new("alone");
    b.footprint("LAND");
    let lib = b.lib();
    assert!(lib.parts.is_empty());
    assert_eq!((lib.footprints[0].name.as_str(), pads(&lib.footprints[0])), ("LAND", 2));
    let listed = run(&mut b.s, "footprint.list", json!({"query": "land", "library": "Project"}));
    assert_eq!((&listed["count"], &listed["footprints"][0]["parts"]), (&json!(1), &json!([])), "{listed}");
    // A part that has nothing to do with it is saved into the same file.
    b.part("OTHER", "RES-0603");
    b.place("OTHER", "U1", "2000mil");
    let mut s = b.reopened();
    assert_eq!(b.lib().footprints.len(), 1);
    assert_eq!(run(&mut s, "footprint.list", json!({"query": "land"}))["count"], 1);
    // And goes along with Save As.
    let copy = b.dir.join("copy");
    run(&mut b.s, "project.save_as", json!({"path": copy.join("c.ccprj")}));
    assert_eq!(cclib::read(&copy.join("c.cclib")).unwrap().footprints.len(), 1);
}

#[test]
fn saving_a_footprint_changes_every_part_that_links_to_it() {
    let mut b = Bench::new("link");
    b.footprint("LAND");
    b.part("A", "LAND");
    b.part("B", "LAND");
    b.part("C", "RES-0603");
    let other = b.s.library.get("C").unwrap().footprint.clone();
    assert!(b.lib().footprints.is_empty(), "linked, so not on its own");
    b.place("A", "U1", "2000mil");
    run(&mut b.s, "pcb.update_from_schematic", json!({}));
    // B is open, unchanged: it follows too.
    run(&mut b.s, "part.open", json!({"part": "B"}));
    let open = run(&mut b.s, "footprint.open", json!({"footprint": "LAND"}));
    assert_eq!(open["parts"], json!(["A", "B"]), "{open}");
    run(&mut b.s, "part.pad.add", json!({"part": "footprint:LAND", "at": [0, "2mm"], "size": ["1mm", "1mm"]}));
    let saved = run(&mut b.s, "footprint.save", json!({"footprint": "LAND"}));
    assert_eq!(saved["parts_updated"], json!(["A", "B"]), "{saved}");
    assert_eq!(saved["placed"], json!([{"board": 0, "designator": "U1"}]), "{saved}");
    for id in ["A", "B"] { assert_eq!(pads(&b.s.library.get(id).unwrap().footprint), 3, "{id}") }
    assert_eq!(b.s.library.get("C").unwrap().footprint, other);
    let b_open = b.s.editing.iter().find(|p| p.id == "B").unwrap();
    assert_eq!(pads(&b_open.footprint), 3);
    assert!(b.lib().parts.iter().filter(|p| p.id != "C").all(|p| pads(&p.footprint) == 3));
}

#[test]
fn a_copy_for_one_part_leaves_the_others() {
    let mut b = Bench::new("copy");
    b.footprint("LAND");
    b.part("A", "LAND");
    b.part("B", "LAND");
    run(&mut b.s, "part.open", json!({"part": "A"}));
    let copy = run(&mut b.s, "part.footprint.copy", json!({"part": "A"}));
    assert_eq!((&copy["footprint"], &copy["copy_of"]), (&json!("LAND-A"), &json!("LAND")), "{copy}");
    run(&mut b.s, "part.pad.add", json!({"part": "A", "at": [0, "2mm"], "size": ["1mm", "1mm"]}));
    let saved = run(&mut b.s, "part.save", json!({"part": "A"}));
    assert!(saved.get("shared_updated").is_none(), "{saved}");
    assert_eq!((pads(&b.s.library.get("A").unwrap().footprint), pads(&b.s.library.get("B").unwrap().footprint)), (3, 2));
    // The last part to leave a footprint leaves it in the library.
    run(&mut b.s, "part.open", json!({"part": "B"}));
    run(&mut b.s, "part.footprint.use", json!({"part": "B", "from": "A"}));
    let saved = run(&mut b.s, "part.save", json!({"part": "B"}));
    assert_eq!(saved["left_in_library"], "LAND", "{saved}");
    assert_eq!(b.lib().footprints.len(), 1);
}

#[test]
fn renaming_keeps_the_links_and_what_is_placed() {
    let mut b = Bench::new("rename");
    b.footprint("LAND");
    b.part("A", "LAND");
    b.place("A", "U1", "2000mil");
    run(&mut b.s, "pcb.update_from_schematic", json!({}));
    let out = run(&mut b.s, "footprint.rename", json!({"footprint": "LAND", "to": "PAD2"}));
    assert_eq!((&out["parts"], &out["placed"]), (&json!(["A"]), &json!(["U1"])), "{out}");
    assert_eq!(b.s.library.get("A").unwrap().footprint.name, "PAD2");
    assert_eq!(b.s.project.boards[0].components[0].footprint.name, "PAD2");
    let used = run(&mut b.s, "library.where_used", json!({"footprint": "PAD2"}));
    assert_eq!((used["schematic"].as_array().unwrap().len(), &used["out_of_date"]), (1, &json!(0)), "{used}");
    // An open footprint is renamed with its edits, and saves under the new name.
    run(&mut b.s, "footprint.open", json!({"footprint": "PAD2"}));
    run(&mut b.s, "part.pad.add", json!({"part": "footprint:PAD2", "at": [0, "2mm"], "size": ["1mm", "1mm"]}));
    run(&mut b.s, "footprint.rename", json!({"footprint": "PAD2", "to": "PAD3"}));
    let saved = run(&mut b.s, "part.save", json!({"part": "footprint:PAD3"}));
    assert_eq!(saved["parts_updated"], json!(["A"]), "{saved}");
    assert_eq!(b.lib().all_footprints().count(), 1);
    has(&refused(&mut b.s, "footprint.rename", json!({"footprint": "PAD3", "to": "R_0603_1608Metric"})), &["already", "Built-in"]);
}

#[test]
fn a_footprint_in_use_is_not_deleted() {
    let mut b = Bench::new("delete");
    b.footprint("LAND");
    b.footprint("SPARE");
    b.part("A", "LAND");
    has(&refused(&mut b.s, "footprint.delete", json!({"footprint": "LAND"})), &["LAND", "used by A", "part.footprint.use"]);
    // One given to a placed component only is in use too, reaches the board and is kept on save.
    b.place("A", "U1", "2000mil");
    run(&mut b.s, "sch.tools.footprint_manager.set", json!({"designators": ["U1"], "footprint": "SPARE"}));
    run(&mut b.s, "pcb.update_from_schematic", json!({}));
    assert_eq!(b.s.project.boards[0].components[0].footprint.name, "SPARE");
    has(&refused(&mut b.s, "footprint.delete", json!({"footprint": "SPARE"})), &["SPARE", "U1"]);
    let mut s = b.reopened();
    has(&refused(&mut s, "footprint.delete", json!({"footprint": "SPARE"})), &["U1"]);
    assert!(!run(&mut s, "design.check", json!({})).to_string().contains("which is not in the library"));
    run(&mut b.s, "sch.tools.footprint_manager.set", json!({"designators": ["U1"], "footprint": "LAND"}));
    run(&mut b.s, "footprint.delete", json!({"footprint": "SPARE"}));
    assert!(b.lib().footprints.is_empty());
    has(&refused(&mut b.s, "footprint.delete", json!({"footprint": "SPARE"})), &["no library has"]);
    has(&refused(&mut b.s, "footprint.delete", json!({"footprint": "R_0603_1608Metric"})), &["built in"]);
}

#[test]
fn a_name_with_two_meanings_is_never_guessed() {
    let mut b = Bench::new("twins");
    b.footprint("LAND");
    b.part("A", "LAND");
    // Another library with other pads under that name.
    let mut twin = b.s.library.get("A").unwrap().clone();
    twin.id = "TWIN".into();
    twin.footprint.items.pop();
    let team = b.dir.join("team.cclib");
    cclib::save(&team, &[twin]).unwrap();
    run(&mut b.s, "library.add", json!({"path": team}));
    let e = refused(&mut b.s, "footprint.open", json!({"footprint": "LAND"}));
    has(&e, &["2 footprints", "Project", "team", "TWIN"]);
    assert_eq!(run(&mut b.s, "footprint.open", json!({"footprint": "LAND", "part": "TWIN"}))["pads"], 1);
    // Linking to it from a project part would replace the project's own.
    run(&mut b.s, "part.new", json!({"id": "NEW"}));
    has(&refused(&mut b.s, "part.footprint.use", json!({"part": "NEW", "from": "TWIN"})), &["LAND", "used by A", "footprint.rename"]);
    assert!(b.s.editing.iter().find(|p| p.id == "NEW").unwrap().symbol_only());
}

#[test]
fn a_built_in_opens_as_a_copy_and_part_commands_refuse_a_footprint() {
    let mut b = Bench::new("builtin");
    let name = b.s.library.get("RES-0603").unwrap().footprint.name.clone();
    let open = run(&mut b.s, "footprint.open", json!({"footprint": name}));
    let id = open["part"].as_str().unwrap().to_string();
    assert_eq!(id, format!("footprint:{name}-EDIT"), "{open}");
    for (cmd, v) in [("part.pin.add", json!({"part": id, "at": [0, 0], "side": "left"})), ("part.set", json!({"part": id, "value": "1"})), ("part.footprint.use", json!({"part": id, "from": "RES-0805"}))] {
        has(&refused(&mut b.s, cmd, v), &["footprint open on its own"]);
    }
    run(&mut b.s, "part.save", json!({"part": id}));
    run(&mut b.s, "part.close", json!({"part": id}));
    let again = run(&mut b.s, "footprint.open", json!({"footprint": name}));
    assert!(again["part"] == json!(id) && again["note"].as_str().unwrap().contains("built in"), "{again}");
}

#[test]
fn saving_one_of_two_open_footprints_with_the_same_name_saves_the_right_one() {
    let mut b = Bench::new("twin-save");
    b.footprint("LAND");
    b.part("A", "LAND");
    let mut twin = b.s.library.get("A").unwrap().clone();
    twin.id = "TWIN".into();
    twin.footprint.items.pop();
    let team = b.dir.join("team.cclib");
    cclib::save(&team, &[twin]).unwrap();
    run(&mut b.s, "library.add", json!({"path": team}));
    assert_eq!(run(&mut b.s, "footprint.open", json!({"footprint": "LAND", "part": "A"}))["part"], json!("footprint:LAND"));
    assert_eq!(run(&mut b.s, "footprint.open", json!({"footprint": "LAND", "part": "TWIN"}))["part"], json!("footprint:LAND#2"));
    run(&mut b.s, "part.pad.add", json!({"part": "footprint:LAND#2", "at": [0, "2mm"], "size": ["1mm", "1mm"]}));
    let saved = run(&mut b.s, "footprint.save", json!({"footprint": "LAND", "part": "TWIN"}));
    assert_eq!(saved["part"], json!("footprint:LAND#2"), "{saved}");
    let team_pads = |b: &Bench| pads(&cclib::read(&b.dir.join("team.cclib")).unwrap().parts.iter().find(|p| p.id == "TWIN").unwrap().footprint);
    assert_eq!((team_pads(&b), pads(&b.lib().parts.iter().find(|p| p.id == "A").unwrap().footprint)), (2, 2));
    // With the project's tab closed, the one open footprint of that name is saved by it alone.
    run(&mut b.s, "part.close", json!({"part": "footprint:LAND"}));
    run(&mut b.s, "part.pad.add", json!({"part": "footprint:LAND#2", "at": ["2mm", "2mm"], "size": ["1mm", "1mm"]}));
    let saved = run(&mut b.s, "footprint.save", json!({"footprint": "LAND"}));
    assert_eq!(saved["part"], json!("footprint:LAND#2"), "{saved}");
    assert_eq!(team_pads(&b), 3);
}

#[test]
fn a_library_copy_that_changed_since_is_not_saved_over() {
    let mut b = Bench::new("stale");
    b.footprint("LAND");
    b.part("A", "LAND");
    run(&mut b.s, "footprint.open", json!({"footprint": "LAND"}));
    run(&mut b.s, "part.open", json!({"part": "A"}));
    run(&mut b.s, "part.pad.add", json!({"part": "A", "at": [0, "2mm"], "size": ["1mm", "1mm"]}));
    run(&mut b.s, "part.save", json!({"part": "A"}));
    // Opening it again must not put a second copy of the same saved footprint beside the first.
    has(&refused(&mut b.s, "footprint.open", json!({"footprint": "LAND", "part": "A"})), &["LAND", "changed", "part.close"]);
    assert_eq!(b.s.editing.iter().filter(|p| p.id.starts_with("footprint:")).count(), 1);
    has(&refused(&mut b.s, "footprint.save", json!({"footprint": "LAND"})), &["changed", "replace"]);
    assert_eq!(pads(&b.lib().parts[0].footprint), 3);
    run(&mut b.s, "footprint.save", json!({"footprint": "LAND", "replace": true}));
    assert_eq!(pads(&b.lib().parts[0].footprint), 2);
}

/// Every pad, drawing and body of each library part and board component, without footprint names.
fn copper(s: &Session, parts: &[&str]) -> Vec<(String, pcb::Footprint)> {
    let bare = |f: &pcb::Footprint| pcb::Footprint { name: String::new(), ..f.clone() };
    let mut out: Vec<(String, pcb::Footprint)> = parts.iter().map(|id| (id.to_string(), bare(&s.library.get(id).unwrap().footprint))).collect();
    out.extend(s.project.boards.iter().flat_map(|b| &b.components).map(|c| (c.designator.clone(), bare(&c.footprint))));
    out
}

#[test]
fn renaming_saving_closing_and_reopening_change_no_pad() {
    let mut b = Bench::new("same-pads");
    b.footprint("LAND");
    b.part("A", "LAND");
    b.part("B", "LAND");
    b.part("C", "RES-0603");
    let parts = ["A", "B", "C"];
    for (part, d, x) in [("A", "U1", "2000mil"), ("B", "U2", "4000mil"), ("C", "U3", "6000mil")] { b.place(part, d, x) }
    run(&mut b.s, "sch.connect", json!({"from": "U1.2", "to": "U2.1"}));
    run(&mut b.s, "pcb.update_from_schematic", json!({}));
    let before = copper(&b.s, &parts);
    assert_eq!(before.len(), 6);
    let nets = |s: &Session| s.project.boards[0].components.iter().flat_map(|c| &c.footprint.items).filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(p.net.is_some()) } else { None }).collect::<Vec<_>>();
    assert!(nets(&b.s).contains(&true));
    // Open, saved unchanged, renamed while open, saved again and closed; a part that links to it too.
    run(&mut b.s, "footprint.open", json!({"footprint": "LAND"}));
    run(&mut b.s, "part.open", json!({"part": "A"}));
    run(&mut b.s, "footprint.save", json!({"footprint": "LAND"}));
    run(&mut b.s, "footprint.rename", json!({"footprint": "LAND", "to": "PAD2"}));
    run(&mut b.s, "footprint.save", json!({"footprint": "PAD2"}));
    run(&mut b.s, "part.save", json!({"part": "A"}));
    for id in ["A", "footprint:PAD2"] { run(&mut b.s, "part.close", json!({"part": id})); }
    assert_eq!(copper(&b.s, &parts), before);
    let mut s = b.reopened();
    assert_eq!(copper(&s, &parts), before);
    assert_eq!(nets(&s), nets(&b.s));
    // Renamed and saved in the opened project, then opened once more.
    run(&mut s, "footprint.rename", json!({"footprint": "PAD2", "to": "PAD3"}));
    run(&mut s, "project.save", json!({}));
    let mut again = coppercraft_engine::session();
    run(&mut again, "project.open", json!({"path": b.dir.join("t.ccprj")}));
    assert_eq!(copper(&again, &parts), before);
    assert!(again.project.boards[0].components.iter().filter(|c| c.designator != "U3").all(|c| c.footprint.name == "PAD3"));
    let listed = run(&mut again, "footprint.list", json!({"query": "PAD3"}));
    assert_eq!(listed["footprints"][0]["parts"], json!(["A", "B"]), "{listed}");
}

#[test]
fn linking_to_a_built_in_footprint_copies_it_into_the_project_library() {
    let mut b = Bench::new("builtin-link");
    let built_in = b.s.library.get("RES-0603").unwrap().footprint.clone();
    b.part("A", &built_in.name);
    let listed = run(&mut b.s, "footprint.list", json!({"query": built_in.name, "library": "Project"}));
    assert_eq!(listed["footprints"][0]["parts"], json!(["A"]), "{listed}");
    assert!(b.lib().all_footprints().any(|f| *f == built_in));
    // The copy is the project's to edit: the built-in and its parts stay as they are.
    let open = run(&mut b.s, "footprint.open", json!({"footprint": built_in.name}));
    assert_eq!((&open["library"], &open["parts"]), (&json!("Project"), &json!(["A"])), "{open}");
    let id = open["part"].as_str().unwrap().to_string();
    run(&mut b.s, "part.pad.add", json!({"part": id, "at": [0, "2mm"], "size": ["1mm", "1mm"]}));
    run(&mut b.s, "footprint.save", json!({"footprint": built_in.name}));
    assert_eq!(pads(&b.s.library.get("A").unwrap().footprint), pads(&built_in) + 1);
    assert_eq!(b.s.library.get("RES-0603").unwrap().footprint, built_in);
    // A component given a built-in footprint takes it along too.
    b.place("RES-0603", "R1", "2000mil");
    run(&mut b.s, "sch.tools.footprint_manager.set", json!({"designators": ["R1"], "footprint": "RES-0805"}));
    let other = b.s.library.get("RES-0805").unwrap().footprint.clone();
    b.reopened();
    assert!(b.lib().all_footprints().any(|f| *f == other));
}

#[test]
fn a_new_footprint_is_renamed_before_it_is_saved() {
    let mut b = Bench::new("rename-new");
    run(&mut b.s, "footprint.new", json!({"name": "DRAFT"}));
    run(&mut b.s, "part.pad.add", json!({"part": "footprint:DRAFT", "at": [0, 0], "size": ["1mm", "1mm"]}));
    has(&refused(&mut b.s, "footprint.rename", json!({"footprint": "DRAFT", "to": "RES/1"})), &["without slashes"]);
    let out = run(&mut b.s, "footprint.rename", json!({"footprint": "DRAFT", "to": "LAND"}));
    assert_eq!((&out["footprint"], &out["parts"]), (&json!("LAND"), &json!([])), "{out}");
    assert!(!b.dir.join("t.cclib").exists() || b.lib().footprints.is_empty(), "nothing is written before Save");
    has(&refused(&mut b.s, "footprint.delete", json!({"footprint": "LAND"})), &["not saved", "part.close"]);
    run(&mut b.s, "footprint.save", json!({"footprint": "LAND"}));
    assert_eq!(b.lib().footprints[0].name, "LAND");
}

#[test]
fn a_copy_for_one_part_can_take_the_edits_of_the_open_footprint() {
    let mut b = Bench::new("copy-edits");
    b.footprint("LAND");
    b.part("A", "LAND");
    b.part("B", "LAND");
    run(&mut b.s, "part.open", json!({"part": "A"}));
    has(&refused(&mut b.s, "part.footprint.copy", json!({"part": "A", "edits": true})), &["LAND", "not open"]);
    run(&mut b.s, "footprint.open", json!({"footprint": "LAND"}));
    run(&mut b.s, "part.pad.add", json!({"part": "footprint:LAND", "at": [0, "2mm"], "size": ["1mm", "1mm"]}));
    let copy = run(&mut b.s, "part.footprint.copy", json!({"part": "A", "edits": true}));
    assert_eq!((&copy["footprint"], &copy["pads"]), (&json!("LAND-A"), &json!(3)), "{copy}");
    assert_eq!(b.s.editing.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["A"], "the shared one is closed: its edits are in the copy");
    run(&mut b.s, "part.save", json!({"part": "A"}));
    assert_eq!((pads(&b.s.library.get("A").unwrap().footprint), pads(&b.s.library.get("B").unwrap().footprint)), (3, 2));
}

#[test]
fn a_part_that_is_not_open_is_linked_in_its_library() {
    let mut b = Bench::new("closed");
    b.footprint("LAND");
    b.part("A", "RES-0603");
    let out = run(&mut b.s, "part.footprint.use", json!({"part": "a", "from": "LAND", "library": "Project"}));
    assert!(out["path"].as_str().unwrap().ends_with("t.cclib"), "{out}");
    assert!(b.s.editing.is_empty());
    assert_eq!((b.lib().parts[0].footprint.name.as_str(), b.lib().footprints.len()), ("LAND", 0), "linked, not copied");
    assert_eq!(b.s.library.get("A").unwrap().footprint.name, "LAND");
    // No footprint: LAND stays in the library, on its own again.
    let out = run(&mut b.s, "part.footprint.use", json!({"part": "A", "from": ""}));
    assert_eq!((&out["left_in_library"], out.get("warnings")), (&json!("LAND"), None), "{out}");
    assert!(b.s.library.get("A").unwrap().symbol_only());
    has(&refused(&mut b.s, "part.footprint.use", json!({"part": "RES-0603", "from": "LAND"})), &["RES-0603", "built in", "part.open"]);
    has(&refused(&mut b.s, "part.footprint.use", json!({"part": "NOPE", "from": "LAND"})), &["NOPE"]);
    assert!(b.s.editing.is_empty());
}

#[test]
fn the_library_says_which_of_two_with_one_name_is_meant() {
    let mut b = Bench::new("which");
    b.footprint("LAND");
    let mut other = b.lib();
    other.footprints[0].items.truncate(1);
    let team = b.dir.join("team.cclib");
    cclib::write(&team, &[], &other.footprints).unwrap();
    run(&mut b.s, "library.add", json!({"path": team}));
    b.part("A", "RES-0603");
    b.place("A", "U1", "2000mil");
    let listed = run(&mut b.s, "footprint.list", json!({"query": "LAND"}));
    let libraries: Vec<&str> = listed["footprints"].as_array().unwrap().iter().map(|f| f["library"].as_str().unwrap()).collect();
    assert_eq!(libraries.len(), 2, "{listed}");
    let team = *libraries.iter().find(|l| **l != "Project").unwrap();
    // The part's own library has another LAND, which linking must not replace.
    has(&refused(&mut b.s, "part.footprint.use", json!({"part": "A", "from": "LAND", "library": team})), &["LAND", "footprint.rename"]);
    // The sheet keeps the name, which means the project's own.
    has(&refused(&mut b.s, "sch.tools.footprint_manager.set", json!({"designators": ["U1"], "footprint": "LAND", "library": team})), &["LAND", "footprint.rename"]);
    run(&mut b.s, "sch.tools.footprint_manager.set", json!({"designators": ["U1"], "footprint": "LAND", "library": "Project"}));
    run(&mut b.s, "part.footprint.use", json!({"part": "A", "from": "LAND", "library": "Project"}));
    assert_eq!(pads(&b.s.library.get("A").unwrap().footprint), 2);
}

#[test]
fn a_copy_with_the_edits_opens_the_part_and_is_one_undo_step() {
    let mut b = Bench::new("copy-one-step");
    b.footprint("LAND");
    b.part("A", "LAND");
    b.part("B", "LAND");
    run(&mut b.s, "footprint.open", json!({"footprint": "LAND"}));
    run(&mut b.s, "part.pad.add", json!({"part": "footprint:LAND", "at": [0, "2mm"], "size": ["1mm", "1mm"]}));
    let open = |s: &Session| s.editing.iter().map(|p| (p.id.clone(), pads(&p.footprint))).collect::<Vec<_>>();
    run(&mut b.s, "part.footprint.copy", json!({"part": "a", "edits": true}));
    assert_eq!(open(&b.s), [("A".to_string(), 3)]);
    assert_eq!(b.s.undo().as_deref(), Some("Make a Copy for This Part Only"));
    assert_eq!(open(&b.s), [("footprint:LAND".to_string(), 3)], "the shared one is back with its edits");
    b.s.redo();
    assert_eq!(open(&b.s), [("A".to_string(), 3)]);
    // A built-in part has nothing to change.
    has(&refused(&mut b.s, "part.footprint.copy", json!({"part": "RES-0603"})), &["RES-0603", "not open"]);
}

#[test]
fn users_says_which_parts_a_save_would_change_and_what_is_different() {
    let mut b = Bench::new("saving");
    run(&mut b.s, "footprint.new", json!({"name": "LAND"}));
    for x in ["-1mm", "0mm", "1mm"] {
        run(&mut b.s, "part.pad.add", json!({"part": "footprint:LAND", "at": [x, 0], "size": ["0.6mm", "1.95mm"]}));
    }
    run(&mut b.s, "part.courtyard.fit", json!({"part": "footprint:LAND"}));
    run(&mut b.s, "footprint.save", json!({"footprint": "LAND"}));
    run(&mut b.s, "part.close", json!({"part": "footprint:LAND"}));
    b.part("A", "LAND");
    b.part("B", "LAND");
    b.part("OTHER", "RES-0603");
    run(&mut b.s, "library.verify", json!({"part": "A", "by": "Sam", "datasheet": "https://example.com/a.pdf"}));
    b.place("A", "U1", "1000mil");
    b.place("A", "U2", "2000mil");
    run(&mut b.s, "pcb.update_from_schematic", json!({}));
    let users = |s: &mut Session, part: &str| run(s, "part.footprint.users", json!({"part": part}));
    // Opened alone, unchanged: a save would change nothing.
    run(&mut b.s, "footprint.open", json!({"footprint": "LAND"}));
    let v = users(&mut b.s, "footprint:LAND");
    assert_eq!((&v["shared_with"], &v["saving_changes"], &v["changes"]), (&json!(["A", "B"]), &json!([]), &json!([])));
    run(&mut b.s, "part.pads.set", json!({"part": "footprint:LAND", "pads": ["1", "2", "3"], "size": ["0.6mm", "1.75mm"]}));
    run(&mut b.s, "part.pad.set", json!({"part": "footprint:LAND", "pad": "3", "at": ["1.1mm", 0]}));
    run(&mut b.s, "part.pad.add", json!({"part": "footprint:LAND", "at": ["3mm", 0], "size": ["0.6mm", "1.75mm"]}));
    let v = users(&mut b.s, "footprint:LAND");
    assert_eq!(v["saving_changes"], json!([
        {"part": "A", "verified": "yes", "placed": [{"board": 0, "designator": "U1"}, {"board": 0, "designator": "U2"}]},
        {"part": "B", "verified": "no", "placed": []},
    ]));
    assert_eq!(v["changes"], json!([
        {"what": "Pads 1 to 3, length", "was": "1.95 mm", "now": "1.75 mm"},
        {"what": "Pad 3, position", "was": null, "now": "moved 0.10 mm right"},
        {"what": "Pad 4", "was": null, "now": "added"},
    ]));
    // From a part's own tab, the part is named first.
    run(&mut b.s, "part.close", json!({"part": "footprint:LAND"}));
    run(&mut b.s, "part.open", json!({"part": "B"}));
    assert_eq!(users(&mut b.s, "B")["saving_changes"], json!([]));
    run(&mut b.s, "part.pad.remove", json!({"part": "B", "pad": "2"}));
    run(&mut b.s, "part.courtyard.fit", json!({"part": "B", "margin": "0.5mm"}));
    let v = users(&mut b.s, "B");
    assert_eq!(v["saving_changes"].as_array().unwrap().iter().map(|u| u["part"].as_str().unwrap()).collect::<Vec<_>>(), ["B", "A"]);
    assert_eq!(v["changes"], json!([
        {"what": "Pad 2", "was": null, "now": "removed"},
        {"what": "Courtyard", "was": "3.10 × 2.46 mm", "now": "3.60 × 2.96 mm"},
    ]));
}
