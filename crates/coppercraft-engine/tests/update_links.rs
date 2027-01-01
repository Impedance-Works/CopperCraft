//! Update PCB knows a board part by the schematic part it is, not by its name: two parts with one
//! name are refused (#678), a renamed part keeps its footprint where it is (#712), and a device
//! sheet reloaded from its file keeps the parts it had (#681).

use coppercraft_engine::Session;
use coppercraft_model::{pcb, sch};
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.run(id, p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn place(s: &mut Session, sheet: usize, des: &str, x: i64) -> u64 {
    run(s, "sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": [format!("{x}mil"), "2000mil"], "designator": des, "value": "10k"}))["id"].as_u64().unwrap()
}

fn rename(s: &mut Session, sheet: usize, id: u64, to: &str) {
    run(s, "sch.set_param", json!({"sheet": sheet, "id": id, "name": "Designator", "value": to}));
}

fn update(s: &mut Session) -> Value {
    if s.project.boards.is_empty() {
        run(s, "pcb.board.add", json!({"name": "B"}));
    }
    run(s, "pcb.update_from_schematic", json!({}))
}

fn part<'a>(s: &'a Session, des: &str) -> &'a pcb::Component {
    s.project.boards[0].components.iter().find(|c| c.designator == des).unwrap_or_else(|| panic!("no {des} on the board"))
}

/// Where a board part is and how: its id, place, side and lock.
fn stands(s: &Session, des: &str) -> (u64, i64, i64, bool, bool) {
    let c = part(s, des);
    (c.id.0, c.placement.at.x, c.placement.at.y, c.placement.mirror, c.locked)
}

fn names(s: &Session) -> Vec<String> {
    let mut v: Vec<String> = s.project.boards[0].components.iter().map(|c| c.designator.clone()).collect();
    v.sort();
    v
}

/// R1 and R2 on one sheet and on the board, R1 on the bottom and locked; the sheet ids of both.
fn placed() -> (Session, u64, u64) {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    let (a, b) = (place(&mut s, 0, "R1", 1000), place(&mut s, 0, "R2", 2000));
    run(&mut s, "sch.place.wire", json!({"sheet": 0, "points": [["1200mil", "2000mil"], ["1800mil", "2000mil"]]}));
    update(&mut s);
    run(&mut s, "pcb.component.set", json!({"designator": "R1", "x": "12mm", "y": "7mm", "layer": "bottom", "rotation": 90, "locked": true}));
    run(&mut s, "pcb.component.set", json!({"designator": "R2", "x": "20mm", "y": "9mm"}));
    (s, a, b)
}

#[test]
fn two_parts_with_one_designator_are_refused_by_update_pcb() {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "sch.sheet.add", json!({"name": "Power"}));
    place(&mut s, 0, "R1", 1000);
    // Placing refuses a name in use; a paste or a rename gives two parts one name.
    let second = place(&mut s, 1, "R5", 1000);
    rename(&mut s, 1, second, "R1");
    run(&mut s, "pcb.board.add", json!({"name": "B"}));
    let e = s.run("pcb.update_from_schematic", json!({})).unwrap_err().to_string();
    assert!(e.contains("R1") && e.contains("Main") && e.contains("Power") && e.contains("sch.tools.annotate"), "{e}");
    assert!(s.project.boards[0].components.is_empty(), "a refused update changes nothing");
    // Doing what the message says puts the second part on the board too.
    run(&mut s, "sch.tools.annotation.reset_duplicate_schematic_designators", json!({}));
    run(&mut s, "sch.tools.annotate", json!({}));
    assert_eq!(update(&mut s)["added"], json!(["R1", "R2"]));
}

#[test]
fn the_units_of_one_part_share_a_designator_but_one_unit_twice_is_refused() {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    for x in ["1000mil", "3000mil"] {
        run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "OPAMP-DUAL-SOIC8", "at": [x, "2000mil"], "designator": "U1"}));
    }
    let units: Vec<u32> = s.project.sheets[0].items.iter().filter_map(|i| match &i.kind { sch::Kind::Component(c) => Some(c.part), _ => None }).collect();
    assert_eq!(units, [1, 2]);
    assert_eq!(update(&mut s)["added"], json!(["U1"]));
    for i in &mut s.project.sheets[0].items {
        if let sch::Kind::Component(c) = &mut i.kind {
            c.part = 1;
        }
    }
    let e = s.run("pcb.update_from_schematic", json!({})).unwrap_err().to_string();
    assert!(e.contains("U1") && e.contains("Main"), "{e}");
}

#[test]
fn a_renamed_part_keeps_its_footprint_where_it_is() {
    let (mut s, a, _) = placed();
    let (was, other) = (stands(&s, "R1"), stands(&s, "R2"));
    let net = |s: &Session, des: &str, pad: &str| part(s, des).footprint.items.iter().find_map(|i| match &i.kind { pcb::Kind::Pad(p) if p.name == pad => p.net, _ => None });
    assert!(net(&s, "R1", "2").is_some() && net(&s, "R1", "2") == net(&s, "R2", "1"));
    rename(&mut s, 0, a, "R7");
    let r = update(&mut s);
    assert_eq!((r["added"].clone(), r["removed"].clone()), (json!([]), json!([])), "{r}");
    assert_eq!(r["renamed"], json!([{"from": "R1", "to": "R7"}]), "{r}");
    assert_eq!(names(&s), ["R2", "R7"]);
    assert_eq!(stands(&s, "R7"), was, "id, place, side and lock stay");
    assert_eq!(part(&s, "R7").placement.rotation, 90.0);
    assert_eq!(stands(&s, "R2"), other);
    assert!(net(&s, "R7", "2").is_some() && net(&s, "R7", "2") == net(&s, "R2", "1") && net(&s, "R7", "1").is_none(), "its pads are on their nets");
    assert!(part(&s, "R7").footprint.items.iter().any(|i| matches!(&i.kind, pcb::Kind::Text(t) if t.text == "R7")), "the silkscreen shows the new name");
    // Running it again changes nothing more.
    let r = update(&mut s);
    assert!(r.get("renamed").is_none() && r["added"] == json!([]) && r["removed"] == json!([]), "{r}");
}

#[test]
fn two_swapped_designators_swap_on_the_board() {
    let (mut s, a, b) = placed();
    let (one, two) = (stands(&s, "R1"), stands(&s, "R2"));
    run(&mut s, "sch.set_param", json!({"sheet": 0, "id": a, "name": "Value", "value": "1k"}));
    rename(&mut s, 0, a, "R9");
    rename(&mut s, 0, b, "R1");
    rename(&mut s, 0, a, "R2");
    let r = update(&mut s);
    assert_eq!((r["added"].clone(), r["removed"].clone()), (json!([]), json!([])), "{r}");
    let mut renamed: Vec<(String, String)> = r["renamed"].as_array().unwrap().iter().map(|x| (x["from"].as_str().unwrap().into(), x["to"].as_str().unwrap().into())).collect();
    renamed.sort();
    assert_eq!(renamed, [("R1".to_string(), "R2".to_string()), ("R2".to_string(), "R1".to_string())]);
    // Each footprint stays where it was under its part's new name, with that part's value.
    assert_eq!((stands(&s, "R2"), stands(&s, "R1")), (one, two));
    let value = |des: &str| coppercraft_model::param(&part(&s, des).params, "Value").map(String::from);
    assert_eq!((value("R2"), value("R1")), (Some("1k".into()), Some("10k".into())));
}

#[test]
fn a_part_renamed_to_a_deleted_parts_name_takes_it_over() {
    let (mut s, a, b) = placed();
    let was = stands(&s, "R1");
    run(&mut s, "edit.delete", json!({"items": [{"in": "sheet", "sheet": 0, "id": b}]}));
    rename(&mut s, 0, a, "R2");
    let r = update(&mut s);
    assert_eq!(names(&s), ["R2"], "{r}");
    assert_eq!(stands(&s, "R2"), was);
    assert_eq!((r["renamed"].clone(), r["removed"].clone()), (json!([{"from": "R1", "to": "R2"}]), json!(["R2"])), "{r}");
}

#[test]
fn a_renamed_part_keeps_its_routing() {
    let (mut s, a, _) = placed();
    // The joined net is named after R1's pin, so it has another name after the update.
    let net = |s: &Session| part(s, "R2").footprint.items.iter().find_map(|i| match &i.kind { pcb::Kind::Pad(p) if p.name == "1" => p.net, _ => None }).map(|n| s.project.boards[0].net_name(n).unwrap().to_string()).unwrap();
    let was = net(&s);
    run(&mut s, "pcb.place.line", json!({"board": 0, "net": was, "layer": 0, "points": [["12mm", "7mm"], ["20mm", "9mm"]], "width": "0.25mm"}));
    let track = |s: &Session| s.project.boards[0].items.iter().filter(|i| matches!(i.kind, pcb::Kind::Track { .. })).map(|i| (i.id, i.kind.clone(), i.net)).collect::<Vec<_>>();
    let before = track(&s);
    assert_eq!(before.len(), 1);
    rename(&mut s, 0, a, "R7");
    let r = update(&mut s);
    let (now, after) = (net(&s), track(&s));
    assert_ne!(now, was, "the net's name follows the pin: {r}");
    assert_eq!((after.len(), after[0].0), (1, before[0].0), "the track is still there");
    assert_eq!(after[0].2.and_then(|n| s.project.boards[0].net_name(n)), Some(now.as_str()), "and on the renamed net: {r}");
}

/// A part replaced and renamed before one update takes its new footprint where it stands; the
/// part that has its old name now keeps its own.
#[test]
fn a_part_replaced_and_renamed_takes_its_new_footprint() {
    let (mut s, a, b) = placed();
    let (one, two) = (stands(&s, "R1"), stands(&s, "R2"));
    let footprint = |s: &Session, des: &str| part(s, des).footprint.name.clone();
    let was = footprint(&s, "R1");
    run(&mut s, "sch.component.replace", json!({"designators": ["R1"], "part": "RES-0805"}));
    rename(&mut s, 0, a, "R9");
    rename(&mut s, 0, b, "R1");
    rename(&mut s, 0, a, "R2");
    let r = update(&mut s);
    assert_eq!(r["swapped_footprints"], json!(["R2"]), "{r}");
    assert_eq!((stands(&s, "R2"), stands(&s, "R1")), (one, two), "{r}");
    assert_eq!(footprint(&s, "R1"), was, "the other part's footprint is left alone: {r}");
    assert_ne!(footprint(&s, "R2"), was, "{r}");
}

/// A part put on the board before parts were keyed, or renamed on the board alone, is still
/// found by its name.
#[test]
fn a_part_without_a_key_is_found_by_name() {
    let (mut s, a, _) = placed();
    let was = stands(&s, "R1");
    s.project.boards[0].components.iter_mut().for_each(|c| c.part.clear());
    let r = update(&mut s);
    assert!(r.get("renamed").is_none(), "{r}");
    assert_eq!(stands(&s, "R1"), was);
    // Without the key a rename is a new part, as before.
    s.project.boards[0].components.iter_mut().for_each(|c| c.part.clear());
    rename(&mut s, 0, a, "R7");
    let r = update(&mut s);
    assert_eq!((r["added"].clone(), r["removed"].clone()), (json!(["R7"]), json!(["R1"])), "{r}");
}

// ---- device sheets

struct Device {
    dir: std::path::PathBuf,
    file: std::path::PathBuf,
    /// The device sheet's own project, to change the file with.
    d: Session,
    /// The sheet ids, in the file, of its two resistors.
    parts: [u64; 2],
}

impl Drop for Device {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A device sheet file with two unnumbered resistors joined by a wire, and a project with R1 on
/// its top sheet that uses it: annotated, on the board, each part moved to a place of its own.
fn device(name: &str) -> (Device, Session) {
    let dir = std::env::temp_dir().join(format!("coppercraft-update-links-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Device Sheets")).unwrap();
    let mut d = coppercraft_engine::session();
    run(&mut d, "project.new", json!({"name": "Dev"}));
    run(&mut d, "sch.sheet.add", json!({"name": "Filter"}));
    let parts = [place(&mut d, 0, "R?", 1000), place(&mut d, 0, "R?", 2000)];
    run(&mut d, "sch.place.wire", json!({"sheet": 0, "points": [["1200mil", "2000mil"], ["1800mil", "2000mil"]]}));
    let file = dir.join("Device Sheets").join("Filter.ccsch");
    run(&mut d, "project.save", json!({"path": file}));

    let mut s = coppercraft_engine::session();
    run(&mut s, "project.new", json!({"name": "Top"}));
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    place(&mut s, 0, "R1", 1000);
    run(&mut s, "project.save", json!({"path": dir.join("Top.ccprj")}));
    run(&mut s, "sch.place.device_sheet_symbol", json!({"sheet": 0, "at": ["4000mil", "5000mil"], "name": "Filter"}));
    run(&mut s, "sch.tools.annotate", json!({}));
    update(&mut s);
    for (k, des) in ["R1", "R2", "R3"].iter().enumerate() {
        run(&mut s, "pcb.component.set", json!({"designator": des, "x": format!("{}mm", 10 + 5 * k), "y": "8mm"}));
    }
    (Device { dir, file, d, parts }, s)
}

/// The parts of sheet 1 as (item id, designator, unique id, Value), in designator order.
fn sheet_parts(s: &Session) -> Vec<(u64, String, String, String)> {
    let mut v: Vec<_> = s.project.sheets[1].items.iter().filter_map(|i| match &i.kind {
        sch::Kind::Component(c) => Some((i.id.0, c.designator.clone(), c.unique_id.clone(), coppercraft_model::param(&c.params, "Value").unwrap_or_default().to_string())),
        _ => None,
    }).collect();
    v.sort_by(|a, b| a.1.cmp(&b.1));
    v
}

fn board(s: &Session) -> Vec<(String, u64, i64, i64)> {
    let mut v: Vec<_> = s.project.boards[0].components.iter().map(|c| (c.designator.clone(), c.id.0, c.placement.at.x, c.placement.at.y)).collect();
    v.sort();
    v
}

#[test]
fn reloading_an_unchanged_device_sheet_changes_nothing() {
    let (_dev, mut s) = device("same");
    let (sheet, items, on_board) = (sheet_parts(&s), s.project.sheets[1].items.clone(), board(&s));
    assert_eq!(sheet.iter().map(|p| p.1.as_str()).collect::<Vec<_>>(), ["R2", "R3"]);
    let r = run(&mut s, "sch.design.update_schematics_in_sheet", json!({}));
    assert_eq!((r["updated"][0]["added"].clone(), r["updated"][0]["removed"].clone()), (json!([]), json!([])), "{r}");
    assert_eq!(sheet_parts(&s), sheet, "ids, designators and unique ids stay");
    assert_eq!(s.project.sheets[1].items, items, "every object is as it was");
    let r = update(&mut s);
    assert_eq!((r["added"].clone(), r["removed"].clone(), r["pads_changed"].clone(), r["params_changed"].clone()), (json!([]), json!([]), json!(0), json!(0)), "{r}");
    assert!(r.get("renamed").is_none(), "{r}");
    assert_eq!(board(&s), on_board);
}

#[test]
fn a_changed_device_sheet_keeps_designators_and_values_set_here() {
    let (mut dev, mut s) = device("changed");
    let (sheet, on_board) = (sheet_parts(&s), board(&s));
    // Here R2 is 4k7. In the file the other part becomes 22k, both gain a tolerance, and a third
    // part and a label arrive.
    run(&mut s, "sch.set_param", json!({"designator": "R2", "name": "Value", "value": "4k7"}));
    run(&mut dev.d, "sch.set_param", json!({"sheet": 0, "id": dev.parts[1], "name": "Value", "value": "22k"}));
    for id in dev.parts {
        run(&mut dev.d, "sch.set_param", json!({"sheet": 0, "id": id, "name": "Tolerance", "value": "1%"}));
    }
    place(&mut dev.d, 0, "R?", 3000);
    run(&mut dev.d, "sch.place.net_label", json!({"sheet": 0, "at": ["1500mil", "2000mil"], "text": "MID"}));
    run(&mut dev.d, "project.save", json!({"path": dev.file}));

    let r = run(&mut s, "sch.design.update_schematics_in_sheet", json!({"sheet": 0}));
    let up = &r["updated"][0];
    let added: Vec<&str> = up["added"].as_array().unwrap().iter().map(|x| x["kind"].as_str().unwrap()).collect();
    assert_eq!((added, up["removed"].clone()), (vec!["Component", "Net Label"], json!([])), "{r}");
    assert_eq!(up["added"][0]["designator"], "R?", "{r}");
    let now = sheet_parts(&s);
    assert_eq!(now.len(), 3);
    let kept: Vec<_> = now.iter().filter(|p| p.1 != "R?").cloned().collect();
    assert_eq!(kept.iter().map(|p| (p.0, p.1.as_str(), p.2.as_str())).collect::<Vec<_>>(), sheet.iter().map(|p| (p.0, p.1.as_str(), p.2.as_str())).collect::<Vec<_>>(), "ids, designators and unique ids stay");
    assert_eq!(kept.iter().map(|p| p.3.as_str()).collect::<Vec<_>>(), ["4k7", "22k"], "the value set here stays, the file's new one arrives");
    for i in &s.project.sheets[1].items {
        if let sch::Kind::Component(c) = &i.kind && c.designator != "R?" {
            assert_eq!(coppercraft_model::param(&c.params, "Tolerance"), Some("1%"), "{}", c.designator);
        }
    }
    // The board gets the new part and nothing else moves or is replaced.
    run(&mut s, "sch.tools.annotate", json!({}));
    let r = update(&mut s);
    assert_eq!((r["added"].clone(), r["removed"].clone()), (json!(["R4"]), json!([])), "{r}");
    assert!(r.get("renamed").is_none(), "{r}");
    let after = board(&s);
    assert_eq!(after.iter().filter(|c| c.0 != "R4").cloned().collect::<Vec<_>>(), on_board);

    // A second reload keeps the 4k7 again and now changes nothing.
    let items = s.project.sheets[1].items.clone();
    let r = run(&mut s, "sch.design.update_schematics_in_sheet", json!({}));
    assert_eq!((r["updated"][0]["added"].clone(), r["updated"][0]["removed"].clone()), (json!([]), json!([])), "{r}");
    assert_eq!(s.project.sheets[1].items, items);
}

#[test]
fn a_part_removed_from_the_device_sheet_is_listed_and_what_was_drawn_here_stays() {
    let (mut dev, mut s) = device("removed");
    // A part and a wire drawn on the sheet in this project only.
    let own = place(&mut s, 1, "R9", 5000);
    let wire = run(&mut s, "sch.place.wire", json!({"sheet": 1, "points": [["5200mil", "2000mil"], ["5600mil", "2000mil"]]}))["id"].as_u64().unwrap();
    run(&mut dev.d, "edit.delete", json!({"items": [{"in": "sheet", "sheet": 0, "id": dev.parts[1]}]}));
    run(&mut dev.d, "project.save", json!({"path": dev.file}));
    let gone = sheet_parts(&s).into_iter().find(|p| p.1 == "R3").unwrap();
    let r = run(&mut s, "sch.design.update_schematics_in_sheet", json!({}));
    assert_eq!(r["updated"][0]["removed"], json!([{"id": gone.0, "kind": "Component", "designator": "R3"}]), "{r}");
    assert_eq!(sheet_parts(&s).iter().map(|p| p.1.as_str()).collect::<Vec<_>>(), ["R2", "R9"]);
    let ids: Vec<u64> = s.project.sheets[1].items.iter().map(|i| i.id.0).collect();
    assert!(ids.contains(&own) && ids.contains(&wire), "objects drawn here are not the file's to remove");
    assert_eq!(update(&mut s)["removed"], json!(["R3"]));
}

/// A device sheet placed before the file's ids were remembered: parts are matched by unique id,
/// by an id the file still has, then by library part and place.
#[test]
fn a_device_sheet_placed_before_ids_were_remembered_still_keeps_its_parts() {
    let (_dev, mut s) = device("legacy");
    s.project.sheets[1].device_items.clear();
    let (sheet, on_board) = (sheet_parts(&s), board(&s));
    run(&mut s, "sch.set_param", json!({"designator": "R2", "name": "Value", "value": "4k7"}));
    let r = run(&mut s, "sch.design.update_schematics_in_sheet", json!({}));
    assert_eq!((r["updated"][0]["added"].clone(), r["updated"][0]["removed"].clone()), (json!([]), json!([])), "{r}");
    let now = sheet_parts(&s);
    assert_eq!(now.iter().map(|p| (p.0, p.1.as_str())).collect::<Vec<_>>(), sheet.iter().map(|p| (p.0, p.1.as_str())).collect::<Vec<_>>());
    assert_eq!(now[0].3, "4k7", "with nothing to compare against, the value here stays");
    let r = update(&mut s);
    assert_eq!((r["added"].clone(), r["removed"].clone()), (json!([]), json!([])), "{r}");
    assert_eq!(board(&s), on_board);
}

/// The component called `des` on the device sheet.
fn on_sheet<'a>(s: &'a mut Session, des: &str) -> &'a mut sch::Component {
    s.project.sheets[1].items.iter_mut().find_map(|i| match &i.kind { sch::Kind::Component(c) if c.designator == des => match &mut i.kind { sch::Kind::Component(c) => Some(c), _ => None }, _ => None }).unwrap()
}

/// What else can be set on a part here: its footprint, description, type, and pins swapped on
/// the board and brought back to the sheet.
#[test]
fn a_reload_keeps_the_footprint_type_and_swapped_pins_set_here() {
    let (mut dev, mut s) = device("fields");
    let c = on_sheet(&mut s, "R2");
    c.footprints = vec!["MY-0603".into()];
    c.description = "chosen here".into();
    c.attrs.kind = sch::PartType::StandardNoBom;
    let c = on_sheet(&mut s, "R3");
    let (one, two) = (c.symbol.pins[0].number.clone(), c.symbol.pins[1].number.clone());
    (c.symbol.pins[0].number, c.symbol.pins[1].number) = (two.clone(), one.clone());
    // The file changes the description of the part that was not described here.
    for i in &mut dev.d.project.sheets[0].items {
        if i.id.0 == dev.parts[1] && let sch::Kind::Component(c) = &mut i.kind {
            c.description = "from the file".into();
        }
    }
    run(&mut dev.d, "project.save", json!({"path": dev.file}));
    // The second reload has the file as it was at the first to compare with.
    for _ in 0..2 {
        run(&mut s, "sch.design.update_schematics_in_sheet", json!({}));
        let c = on_sheet(&mut s, "R2");
        assert_eq!((c.footprints.clone(), c.description.as_str(), c.attrs.kind), (vec!["MY-0603".to_string()], "chosen here", sch::PartType::StandardNoBom));
        let c = on_sheet(&mut s, "R3");
        assert_eq!((&c.symbol.pins[0].number, &c.symbol.pins[1].number), (&two, &one), "the swapped pins stay swapped");
        assert_eq!(c.description, "from the file");
    }
}

/// A part replaced in this project stays as it is; one the file's author replaced is the file's.
#[test]
fn a_part_replaced_here_stays_and_one_replaced_in_the_file_follows_it() {
    let (mut dev, mut s) = device("replaced");
    run(&mut dev.d, "sch.tools.annotate", json!({}));
    let theirs = dev.d.project.sheets[0].items.iter().find_map(|i| match &i.kind { sch::Kind::Component(c) if i.id.0 == dev.parts[1] => Some(c.designator.clone()), _ => None }).unwrap();
    run(&mut dev.d, "sch.component.replace", json!({"designators": [theirs], "part": "RES-0805"}));
    run(&mut dev.d, "project.save", json!({"path": dev.file}));
    run(&mut s, "sch.component.replace", json!({"designators": ["R2"], "part": "RES-0402"}));
    let r = run(&mut s, "sch.design.update_schematics_in_sheet", json!({}));
    assert_eq!(r["updated"][0]["kept"], json!(["R2"]), "{r}");
    assert_eq!((on_sheet(&mut s, "R2").lib_ref.clone(), on_sheet(&mut s, "R3").lib_ref.clone()), ("RES-0402".into(), "RES-0805".into()));
    // Once the board has the new footprint the part is still one that was replaced here.
    update(&mut s);
    assert!(coppercraft_model::param(&on_sheet(&mut s, "R2").params, "_Replaced").unwrap().starts_with('!'));
    // The mark that came with the file's part does not hold it back from later changes.
    run(&mut dev.d, "sch.set_param", json!({"sheet": 0, "id": dev.parts[1], "name": "Value", "value": "33k"}));
    run(&mut dev.d, "project.save", json!({"path": dev.file}));
    let r = run(&mut s, "sch.design.update_schematics_in_sheet", json!({}));
    assert_eq!(r["updated"][0]["kept"], json!(["R2"]), "{r}");
    assert_eq!(coppercraft_model::param(&on_sheet(&mut s, "R3").params, "Value"), Some("33k"));
}

/// A new part of the file with a name in use here gets none, on all its units: a second unit
/// must not join another part's first one.
#[test]
fn a_new_part_with_a_name_in_use_is_unnumbered() {
    let (mut dev, mut s) = device("clash");
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "OPAMP-DUAL-SOIC8", "at": ["6000mil", "2000mil"], "designator": "U1"}));
    for x in ["5000mil", "7000mil"] {
        run(&mut dev.d, "sch.place.part", json!({"sheet": 0, "part": "OPAMP-DUAL-SOIC8", "at": [x, "2000mil"], "designator": "U1"}));
    }
    run(&mut dev.d, "project.save", json!({"path": dev.file}));
    let r = run(&mut s, "sch.design.update_schematics_in_sheet", json!({}));
    let added: Vec<&str> = r["updated"][0]["added"].as_array().unwrap().iter().map(|x| x["designator"].as_str().unwrap()).collect();
    assert_eq!(added, ["U?", "U?"], "{r}");
}

/// The project with a device sheet added to another one: its ids are renumbered, and the sheet
/// still knows which of the file's parts it has.
#[test]
fn a_device_sheet_added_with_its_project_still_follows_its_file() {
    let (dev, mut s) = device("merge");
    run(&mut s, "project.save", json!({}));
    let mut t = coppercraft_engine::session();
    run(&mut t, "project.new", json!({"name": "Bigger"}));
    run(&mut t, "sch.sheet.add", json!({"name": "First"}));
    for k in 1..12 {
        place(&mut t, 0, &format!("R{}", 100 + k), 1000 * k);
    }
    run(&mut t, "project.add_existing_to_project", json!({"path": dev.dir.join("Top.ccprj")}));
    let sheet = t.project.sheets.iter().position(|x| x.name == "Filter").unwrap();
    let items = t.project.sheets[sheet].items.clone();
    assert!(items.iter().all(|i| t.project.sheets[sheet].device_items.contains_key(&i.id)));
    let r = run(&mut t, "sch.design.update_schematics_in_sheet", json!({}));
    assert_eq!((r["updated"][0]["added"].clone(), r["updated"][0]["removed"].clone()), (json!([]), json!([])), "{r}");
    assert_eq!(t.project.sheets[sheet].items, items);
}

/// A component class names its parts, so it follows them when Update PCB renames them.
#[test]
fn a_component_class_follows_a_renamed_part() {
    let (mut s, a, b) = placed();
    run(&mut s, "pcb.component_class.set", json!({"name": "Power", "components": ["R1"]}));
    rename(&mut s, 0, a, "R7");
    rename(&mut s, 0, b, "R1");
    update(&mut s);
    assert_eq!(s.project.boards[0].component_classes[0].components, ["R7"]);
}
