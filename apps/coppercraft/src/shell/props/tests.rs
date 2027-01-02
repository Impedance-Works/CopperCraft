//! Properties of what is selected.

use super::super::focus::tests::Rig;
use super::super::{DocKind, Shell, fp_choose};
use coppercraft_engine::Sel;
use coppercraft_model::geom::pt;
use coppercraft_model::{Id, pcb, sch};
use egui::Pos2;
use serde_json::json;
use std::cell::Cell;

const MM: i64 = 1_000_000;

thread_local! {
    /// How many times what the panel shows was worked out.
    pub static BUILT: Cell<usize> = const { Cell::new(0) };
}

fn built() -> usize {
    BUILT.with(Cell::get)
}

/// What Properties says at `width`, and where.
fn drawn(s: &mut Shell, width: f32) -> Vec<(String, egui::Rect)> {
    fn texts(s: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match s {
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect())),
            egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
            _ => {}
        }
    }
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(width, 2000.0))), ..Default::default() };
    let mut frame = egui::Context::default().run_ui(input, |ui| s.properties(ui));
    frame.textures_delta.clear();
    let mut out = vec![];
    frame.shapes.iter().for_each(|s| texts(&s.shape, &mut out));
    out
}

/// The app's real frames, with the text each one drew.
pub(in crate::shell) fn frame_texts(r: &mut Rig, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
    let screen_rect = Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1400.0, 1000.0)));
    let time = r.tick();
    let mut raw = egui::RawInput { screen_rect, events, time: Some(time), focused: true, ..Default::default() };
    let s = &mut r.s;
    s.pcb_tab_events(&r.ctx, &mut raw.events);
    let mut out = r.ctx.run_ui(raw, |ui| {
        s.auto_panels();
        s.handle_keys(ui.ctx());
        s.docks(ui, |s, ui, _, blocked| s.canvas(ui, blocked));
        s.search_window(ui.ctx());
    });
    out.textures_delta.clear();
    super::super::popout::fake::text(&out.shapes)
}

fn has(shown: &[(String, egui::Rect)], text: &str) -> bool {
    shown.iter().any(|t| t.0 == text)
}

fn words(s: &mut Shell) -> Vec<(String, egui::Rect)> {
    drawn(s, 360.0)
}

fn shell(kind: DocKind) -> Shell {
    let mut s = Shell::new(&egui::Context::default(), None);
    s.home.active = false;
    s.active = s.docs.iter().position(|d| d.kind == kind).unwrap();
    s
}

const TRACK: [u64; 2] = [1001, 1002];
const VIA: u64 = 1003;
const POUR: u64 = 1004;
const TEXT: u64 = 1005;

/// A board with two tracks of different widths, a via, a polygon and a text.
fn fill(s: &mut Shell) {
    let b = &mut s.session.project.boards[0];
    let top = pcb::Layer::Copper(0);
    let track = |y, width| pcb::Kind::Track { layer: top, a: pt(MM, y * MM), b: pt(9 * MM, y * MM), width };
    let text = pcb::Text { at: pt(5 * MM, 5 * MM), text: "HELLO".into(), layer: pcb::Layer::TopOverlay, height: MM, width: None, stroke: 150_000, angle: 0.0, mirror: false, font: Default::default(), text_box: None };
    let mut add = |id, kind| b.items.push(pcb::Item { id: Id(id), origin: None, net: None, kind }.into());
    add(TRACK[0], track(1, 200_000));
    add(TRACK[1], track(2, 300_000));
    add(VIA, pcb::Kind::Via(pcb::Via { at: pt(3 * MM, 3 * MM), diameter: 600_000, hole: 300_000, from: top, to: pcb::Layer::Copper(1), mask: Default::default() }));
    add(TEXT, pcb::Kind::Text(text));
    let square = [[20, 20], [30, 20], [30, 30], [20, 30]].map(|p| p.map(|v| v * MM));
    s.session.run("pcb.pour.add", json!({"board": 0, "layer": "top", "points": square})).unwrap();
    let b = &mut s.session.project.boards[0];
    let last = b.items.len() - 1;
    let mut pour = (*b.items[last]).clone();
    pour.id = Id(POUR);
    b.items[last] = pour.into();
    s.session.edits += 1;
    s.session.selection.clear();
}

fn board() -> Shell {
    let mut s = shell(DocKind::Pcb);
    s.units_mm = true;
    fill(&mut s);
    s
}

/// A board with two small nets, each a track between two pads.
fn net_board() -> (Shell, pcb::NetId, pcb::NetId) {
    let mut s = board();
    let top = pcb::Layer::Copper(0);
    let b = &mut s.session.project.boards[0];
    let first = b.nets.len() as u32;
    b.nets.extend([pcb::Net { name: "N1".into() }, pcb::Net { name: "N2".into() }]);
    let nets = [pcb::NetId(first), pcb::NetId(first + 1)];
    for (n, net) in nets.into_iter().enumerate() {
        let x = 1 + n as i64 * 3;
        let (a, e) = (pt(x * MM, MM), pt((x + 1) * MM, MM));
        let pad = |name: &str, at: coppercraft_model::geom::Point| pcb::Kind::Pad(pcb::Pad {
            name: name.into(),
            at,
            angle: 0.0,
            layer: top,
            shape: pcb::PadShape::Round,
            size: pt(MM, MM),
            bottom: None,
            mid: None,
            expansion: Default::default(),
            hole: None,
            net: Some(net),
        });
        let base = 2100 + n as u64 * 10;
        for (id, kind) in [(base, pcb::Kind::Track { layer: top, a, b: e, width: 200_000 }), (base + 1, pad("1", a)), (base + 2, pad("2", e))] {
            b.items.push(pcb::Item { id: Id(id), origin: None, net: Some(net), kind }.into());
        }
    }
    s.session.edits += 1;
    (s, nets[0], nets[1])
}

fn pick(s: &mut Shell, ids: &[u64]) {
    s.session.selection = ids.iter().map(|id| Sel::Board { board: 0, id: *id }).collect();
}

fn widths(s: &Shell) -> Vec<i64> {
    s.session.project.boards[0].items.iter().filter_map(|i| if let pcb::Kind::Track { width, .. } = i.kind { Some(width) } else { None }).collect()
}

#[test]
fn several_objects_share_rows_and_say_mixed() {
    let mut s = board();
    pick(&mut s, &[TRACK[0], TRACK[1], VIA]);
    let shown = words(&mut s);
    for text in ["3 selected", "All 3", "Tracks 2", "Vias 1", "Net", "2 tracks", "1 via", "Hole", "Diameter"] {
        assert!(has(&shown, text), "{text} is missing from {:?}", shown.iter().map(|t| &t.0).collect::<Vec<_>>());
    }
    assert_eq!(s.prop("width").as_deref(), Some(super::MIXED));
    assert_eq!(s.prop("layer").as_deref(), Some("Top Layer"));
    // A chip leaves one kind to change.
    s.pn.props.as_mut().unwrap().only = Some(1);
    let shown = words(&mut s);
    assert!(has(&shown, "Diameter") && !has(&shown, "Width"), "only the via");
}

#[test]
fn one_change_goes_to_all_that_have_the_field_and_is_one_undo_step() {
    let mut s = board();
    pick(&mut s, &[TRACK[0], TRACK[1], VIA]);
    s.set_prop("width", json!("0.5"));
    assert_eq!(widths(&s), [500_000; 2]);
    assert_eq!(s.prop("width").as_deref(), Some("0.5mm"));
    s.dispatch("edit.undo");
    assert_eq!(widths(&s), [200_000, 300_000]);
    s.set_prop("width", json!("wide"));
    assert_eq!(widths(&s), [200_000, 300_000], "what is not a length changes nothing");
}

#[test]
fn half_a_point_moves_only_that_half() {
    let mut s = board();
    pick(&mut s, &[TRACK[0]]);
    s.set_prop("end_x", json!("12"));
    let b = &s.session.project.boards[0];
    let pcb::Kind::Track { a, b, .. } = b.items.iter().find(|i| i.id.0 == TRACK[0]).unwrap().kind else { panic!() };
    assert_eq!((a, b), (pt(MM, MM), pt(12 * MM, MM)));
}

#[test]
fn a_via_can_be_covered_or_opened_in_properties() {
    let mut s = board();
    pick(&mut s, &[VIA]);
    let shown = words(&mut s);
    for text in ["Solder mask", "Openings", "Covered both sides", "Past pad"] {
        assert!(has(&shown, text), "{text} is missing from {:?}", shown.iter().map(|t| &t.0).collect::<Vec<_>>());
    }
    s.set_prop("mask", json!("open_top"));
    let b = &s.session.project.boards[0];
    let pcb::Kind::Via(v) = &b.items.iter().find(|i| i.id.0 == VIA).unwrap().kind else { panic!() };
    assert_eq!(v.mask.open, pcb::Sides { top: true, bottom: false });
}

#[test]
fn protection_list_offers_none_and_every_ipc_4761_type() {
    let list = super::board::PROTECTION;
    assert_eq!(list[0], ("None", "null"));
    assert_eq!(list.len(), pcb::ViaProtection::ALL.len() + 1);
    for (n, p) in pcb::ViaProtection::ALL.into_iter().enumerate() {
        let (name, text) = list[n + 1];
        let words = p.words().to_ascii_lowercase();
        assert!(name.contains(p.code()) && name.contains(words.as_str()), "{name}");
        assert_eq!(serde_json::from_str::<Option<pcb::ViaProtection>>(text).unwrap(), Some(p), "{text}");
    }
    assert_eq!(serde_json::from_str::<Option<pcb::ViaProtection>>(list[0].1).unwrap(), None);
}

#[test]
fn a_via_protection_is_picked_in_properties() {
    let mut s = board();
    pick(&mut s, &[VIA]);
    let shown = words(&mut s);
    assert!(has(&shown, "Protection") && has(&shown, "None"), "the protection row is missing");
    s.set_prop("protection", json!("VII"));
    let b = &s.session.project.boards[0];
    let pcb::Kind::Via(v) = &b.items.iter().find(|i| i.id.0 == VIA).unwrap().kind else { panic!() };
    assert_eq!(v.mask.protection, Some(pcb::ViaProtection::VII));
    let shown = words(&mut s);
    assert!(has(&shown, "Type VII, filled and capped"), "the picked type is missing");
    s.set_prop("protection", json!(null));
    let b = &s.session.project.boards[0];
    let pcb::Kind::Via(v) = &b.items.iter().find(|i| i.id.0 == VIA).unwrap().kind else { panic!() };
    assert_eq!(v.mask.protection, None);
}

#[test]
fn a_polygon_and_a_text_take_their_own_commands() {
    let mut s = board();
    pick(&mut s, &[POUR]);
    s.set_prop("name", json!("SHIELD"));
    s.set_prop("min_width", json!("0.4"));
    pick(&mut s, &[TEXT]);
    s.set_prop("text", json!("REV B"));
    s.set_prop("rotation", json!("90"));
    let b = &s.session.project.boards[0];
    let kind = |id| &b.items.iter().find(|i| i.id.0 == id).unwrap().kind;
    let (pcb::Kind::Pour(p), pcb::Kind::Text(t)) = (kind(POUR), kind(TEXT)) else { panic!() };
    assert_eq!((p.name.as_str(), p.settings.min_width), ("SHIELD", Some(400_000)));
    assert_eq!((t.text.as_str(), t.angle), ("REV B", 90.0));
}

#[test]
fn nothing_is_worked_out_again_while_idle() {
    let mut s = board();
    for ids in [&[][..], &[TRACK[0]], &[TRACK[0], VIA, TEXT]] {
        pick(&mut s, ids);
        words(&mut s);
        let before = built();
        for _ in 0..5 {
            words(&mut s);
        }
        assert_eq!(built(), before, "{} selected", ids.len());
        s.units_mm = !s.units_mm;
        words(&mut s);
        assert_eq!(built(), before + 1, "other units show other numbers");
    }
}

/// `count` resistors one under the other, each with a wire (3000 and up) between its two pins. The first wire's id.
fn wired_resistors(s: &mut Shell, count: u64) -> (usize, u64) {
    let sheet = s.sheet_index().unwrap();
    s.session.run("sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": [0, 0], "designator": "R0"})).unwrap();
    let items = &mut s.session.project.sheets[sheet].items;
    let part = items.iter().find(|i| matches!(i.kind, sch::Kind::Component(_))).unwrap().clone();
    for n in 0..count {
        let mut item = (*part).clone();
        item.id = Id(100_000 + n);
        let sch::Kind::Component(c) = &mut item.kind else { unreachable!() };
        c.designator = format!("R{}", n + 1);
        c.placement.at = pt(0, -(n as i64 + 1) * 20 * MM);
        let ends = [0, 1].map(|p| c.placement.apply(c.symbol.pins[p].hot()));
        let wire = sch::Kind::Wire { points: ends.to_vec(), style: Default::default() };
        items.push(item.into());
        items.push(sch::Item { id: Id(3000 + n), origin: None, style: Default::default(), kind: wire }.into());
    }
    s.session.edits += 1;
    (sheet, 3000)
}

/// The net of a wire is looked up once, not each time the panel is drawn (#632).
#[test]
fn the_net_of_a_wire_is_worked_out_once() {
    let mut s = shell(DocKind::Schematic);
    let (sheet, first) = wired_resistors(&mut s, 2);
    s.session.selection = vec![Sel::Sheet { sheet, id: first }];
    let shown = words(&mut s);
    assert!(has(&shown, "Net Name"), "the Net section is there: {shown:?}");
    let before = built();
    for _ in 0..5 {
        words(&mut s);
    }
    assert_eq!(built(), before, "nothing changed");
    s.session.selection = vec![Sel::Sheet { sheet, id: first + 1 }];
    words(&mut s);
    assert_eq!(built(), before + 1, "another wire");
}

#[test]
fn region_titles_name_what_they_are() {
    let mut s = board();
    let points = json!([[40 * MM, 40 * MM], [45 * MM, 40 * MM], [45 * MM, 45 * MM]]);
    for (kind, title) in [("keepout", "Keepout"), ("pour_cutout", "Polygon Pour Cutout"), ("board_cutout", "Board Cutout")] {
        let id = s.session.run("pcb.place.region", json!({"board": 0, "kind": kind, "points": points})).unwrap()["id"].as_u64().unwrap();
        pick(&mut s, &[id]);
        let shown = words(&mut s);
        assert!(has(&shown, title), "{kind} is titled {title}: {:?}", shown.iter().map(|t| &t.0).collect::<Vec<_>>());
    }
}

#[test]
fn what_is_not_built_is_under_coming_soon() {
    let mut s = board();
    for ids in [&[][..], &[TRACK[0]], &[VIA], &[POUR], &[TEXT]] {
        pick(&mut s, ids);
        let shown = words(&mut s);
        assert_eq!(shown.iter().filter(|t| t.0 == "Coming soon").count(), 1, "{ids:?}");
    }
}

#[test]
fn the_layer_stack_tab_shows_no_board_part_in_properties() {
    let mut s = board();
    pick(&mut s, &[VIA]);
    assert!(has(&words(&mut s), "Solder mask"), "the via is in Properties on its board");
    s.st_open(0);
    assert!(s.st_is(s.active));
    let shown = words(&mut s);
    assert!(has(&shown, "Nothing selected"), "{:?}", shown.iter().map(|t| &t.0).collect::<Vec<_>>());
    assert!(!has(&shown, "Solder mask"), "a board part is still shown on the Layer Stack tab");
    let board = s.docs.iter().position(|d| d.board() == Some(0)).expect("the board's tab");
    s.active = board;
    assert!(has(&words(&mut s), "Solder mask"), "the part comes back on the board's tab");
}

#[test]
fn the_board_says_what_is_on_it() {
    let mut s = board();
    let shown = words(&mut s);
    for text in ["Nothing selected", "Report", "Size", "Layers", "Parts", "Selection Filter", "All on", "Tracks", "Snap to grid", "Snap within", "Objects to snap to", "Grid Manager", "Default Font"] {
        assert!(has(&shown, text), "{text} is missing");
    }
}

/// Nothing runs out of the panel, at the width it opens with or its narrowest.
#[test]
fn it_fits_a_narrow_panel() {
    let mut s = board();
    for ids in [&[][..], &[TRACK[0]], &[VIA], &[POUR], &[TEXT], &[TRACK[0], VIA, POUR, TEXT]] {
        pick(&mut s, ids);
        for width in [260.0, 360.0] {
            for (text, at) in drawn(&mut s, width).into_iter().filter(|t| !t.0.is_empty()) {
                assert!(at.right() <= width + 0.5, "{ids:?} at {width}: \"{text}\" ends at {}", at.right());
            }
        }
    }
}

#[test]
fn no_tab_open_shows_no_fields_and_edit_delete_leaves_the_project() {
    let mut s = shell(DocKind::Schematic);
    let id = s.session.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["10mm", "10mm"], "designator": "R1"})).unwrap()["id"].as_u64().unwrap();
    s.session.selection = vec![Sel::Sheet { sheet: 0, id }];
    s.pn_close_all();
    assert!(s.pn_none_open());
    let shown = words(&mut s);
    assert_eq!(shown.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(), ["No document is open. Open a sheet or board from the Projects panel."]);
    let before = serde_json::to_string(&s.session.project).unwrap();
    s.dispatch("edit.delete");
    assert_eq!(serde_json::to_string(&s.session.project).unwrap(), before);
    assert_eq!(s.session.selection.len(), 1, "the hidden sheet keeps its selection");
    assert!(s.messages.last().is_some_and(|m| m.contains("No document is open")));
    for project in ["template.outjob.pcbway", "design.make_part", "sch.design.update_pcb", "sch.tools.erc", "pcb.drc.run"] {
        assert!(!crate::shell::document_command(project), "{project} needs no open tab");
    }
}

#[test]
fn a_part_on_the_board_chooses_its_own_footprint() {
    let mut s = shell(DocKind::Pcb);
    s.session.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "designator": "R7", "at": ["10mm", "10mm"]})).unwrap();
    let c = &s.session.project.boards[0].components[0];
    let (id, name) = (c.id.0, c.designator.clone());
    pick(&mut s, &[id]);
    let shown = words(&mut s);
    for text in [&name, "Pads", "Footprint", "Locked", "Not verified"] {
        assert!(has(&shown, text), "{text} is missing");
    }
    s.set_prop("footprint", serde_json::Value::Null);
    assert_eq!(s.fp_choose_target(), Some(&fp_choose::Target::Placed(0, name)));
    s.set_prop("locked", json!(true));
    assert!(s.session.project.boards[0].components[0].locked);
}

#[test]
fn kinds_on_a_sheet_share_what_they_have() {
    let mut s = shell(DocKind::Schematic);
    let sheet = s.sheet_index().unwrap();
    let label = |n: i64| sch::Label { at: pt(n * 10 * MM, 50 * MM), text: format!("N{n}"), angle: 0.0, size: 0, justify: Default::default(), font: Default::default() };
    for n in 1..3 {
        s.session.project.sheets[sheet].items.push(sch::Item { id: Id(2000 + n as u64), origin: None, style: Default::default(), kind: sch::Kind::NetLabel(label(n)) }.into());
    }
    s.session.edits += 1;
    s.session.selection = (2001..2003).map(|id| Sel::Sheet { sheet, id }).collect();
    let shown = words(&mut s);
    assert!(has(&shown, "2 selected"));
    let nets: Vec<_> = { let v = s.pn.props.as_ref().unwrap(); v.groups[0].rows.iter().filter(|r| r.now == super::MIXED).map(|r| r.prop.clone()).collect() };
    assert!(!nets.is_empty(), "their names differ");
}

#[test]
fn several_of_a_kind_are_named_in_plain_words() {
    let name = |one| (super::kind_words(one, 2), super::plural(2, one));
    for (one, chip, line) in [
        ("Bus", "Buses", "2 buses"),
        ("Bus Entry", "Bus Entries", "2 bus entries"),
        ("No ERC", "No ERCs", "2 No ERCs"),
        ("board array", "board arrays", "2 board arrays"),
        ("pad or shape of a part", "pads or shapes of a part", "2 pads or shapes of a part"),
    ] {
        assert_eq!(name(one), (chip.into(), line.into()));
    }
    assert_eq!(super::plural(1, "Net Label"), "1 net label");
}

/// What is typed on a board object goes to that object, once, when something else is picked.
#[test]
fn a_typed_value_stays_with_its_object_when_the_selection_changes() {
    let mut r = Rig::new(DocKind::Pcb);
    fill(&mut r.s);
    pick(&mut r.s, &[TEXT]);
    (0..3).for_each(|_| r.frame(vec![]));
    r.edit("QZX");
    r.click(r.empty_canvas());
    pick(&mut r.s, &[TRACK[0]]);
    (0..3).for_each(|_| r.frame(vec![]));
    let b = serde_json::to_string(&r.s.session.project.boards[0]).unwrap();
    assert_eq!(b.matches("QZX").count(), 1, "kept, once");
    assert_eq!(r.s.prop("text"), None, "a track has no text");
    assert!(!r.ctx.egui_wants_keyboard_input(), "the shortcuts work again");
}

/// Enter keeps the text and gives the keyboard back to the drawing.
#[test]
fn enter_keeps_a_typed_text_on_the_board() {
    let mut r = Rig::new(DocKind::Pcb);
    fill(&mut r.s);
    pick(&mut r.s, &[TEXT]);
    (0..3).for_each(|_| r.frame(vec![]));
    r.edit("QZX");
    r.press(egui::Key::Enter);
    let b = serde_json::to_string(&r.s.session.project.boards[0]).unwrap();
    assert_eq!(b.matches("QZX").count(), 1);
    assert!(!r.ctx.egui_wants_keyboard_input());
}

#[test]
fn a_small_net_shows_its_length_in_the_first_frame() {
    let (mut s, net, _) = net_board();
    pick(&mut s, &[2100]);
    let shown = words(&mut s);
    let line = format!("{}, {}", super::spaced(coppercraft_drc::net_length(&s.session.project.boards[0], net), true), super::plural(2, "pad"));
    assert!(has(&shown, &line), "{line} is missing from {:?}", shown.iter().map(|t| &t.0).collect::<Vec<_>>());
}

#[test]
fn a_length_for_an_older_choice_is_not_shown() {
    let (mut s, net, old_net) = net_board();
    let old_len = 9_876_000;
    let key = super::net_len::Key { board: 0, net: old_net, edits: s.session.edits, project: s.session.project_replacement() };
    let held = s.net_len.hold(&egui::Context::default(), key);
    let pads = super::plural(2, "pad");
    pick(&mut s, &[2110]);
    let shown = words(&mut s);
    assert!(has(&shown, &pads), "the pads are shown while the old length runs");
    held.finish(Some(old_len));
    pick(&mut s, &[2100]);
    let line = format!("{}, {}", super::spaced(coppercraft_drc::net_length(&s.session.project.boards[0], net), true), pads);
    let old = format!("{}, {}", super::spaced(old_len, true), pads);
    let start = std::time::Instant::now();
    let mut seen = false;
    while start.elapsed() < std::time::Duration::from_secs(5) {
        let shown = words(&mut s);
        assert!(!has(&shown, &old), "the old length is shown");
        if has(&shown, &line) {
            seen = true;
            break;
        }
    }
    assert!(seen, "{line} did not appear: {:?}", words(&mut s).iter().map(|t| &t.0).collect::<Vec<_>>());
}

#[test]
fn polygon_pours_have_their_actions_in_properties_and_shelve_shelves_them() {
    let mut r = Rig::new(DocKind::Pcb);
    fill(&mut r.s);
    let labels = ["Repour", "Shelve", "Polygon Manager..."];
    pick(&mut r.s, &[POUR]);
    (0..3).for_each(|_| r.frame(vec![]));
    let shown = frame_texts(&mut r, vec![]);
    for label in labels {
        assert!(has(&shown, label), "{label} is missing from {:?}", shown.iter().map(|t| &t.0).collect::<Vec<_>>());
    }
    pick(&mut r.s, &[TRACK[0]]);
    (0..3).for_each(|_| r.frame(vec![]));
    let shown = frame_texts(&mut r, vec![]);
    for label in labels {
        assert!(!has(&shown, label), "{label} is shown for a track");
    }
    pick(&mut r.s, &[POUR]);
    (0..3).for_each(|_| r.frame(vec![]));
    let shown = frame_texts(&mut r, vec![]);
    let at = shown.iter().rfind(|t| t.0 == "Shelve").expect("the Shelve button").1.center();
    r.click(at);
    let board = &r.s.session.project.boards[0];
    assert!(board.items.iter().all(|i| i.id.0 != POUR), "the pour left the board");
    assert!(board.shelved.iter().any(|i| i.id.0 == POUR), "the pour is on the shelf");
}

#[test]
fn a_dimension_shows_each_unit_by_its_name() {
    use coppercraft_model::dimension::DimUnit;
    for unit in [DimUnit::Mm, DimUnit::Cm, DimUnit::Mil, DimUnit::In] {
        let mut s = board();
        let id = s.session.run("pcb.place.dimension", json!({"board": 0, "a": [0, 0], "b": ["25mm", 0], "unit": unit.name()})).unwrap()["id"].as_u64().unwrap();
        pick(&mut s, &[id]);
        let shown = words(&mut s);
        assert!(has(&shown, unit.name()), "{:?} shows as its name: {:?}", unit, shown.iter().map(|t| &t.0).collect::<Vec<_>>());
    }
}

#[test]
fn a_layer_is_named_once_the_boards_layers_are_read() {
    let mut s = shell(DocKind::Pcb);
    s.session.run("pcb.stackup", json!({"board": 0, "layers": ["Top Layer", "Signal 2", "GND", "Bottom Layer"]})).unwrap();
    let kind = pcb::Kind::Track { layer: pcb::Layer::Copper(3), a: pt(MM, MM), b: pt(9 * MM, MM), width: 200_000 };
    s.session.project.boards[0].items.push(pcb::Item { id: Id(TRACK[0]), origin: None, net: None, kind }.into());
    // Selected while the board is still being opened, so the layer bar has not read its stack yet.
    pick(&mut s, &TRACK[..1]);
    words(&mut s);
    let tabs = crate::view::board_layers(&s.session.project.boards[0], &[]);
    crate::shell::sync_layers(&mut s.layers, &mut s.active_layer, tabs, 4);
    let shown = words(&mut s);
    assert!(has(&shown, "Bottom Layer") && !has(&shown, "Copper(3)"), "{shown:?}");
}

/// The value is drawn by the Comment text while the part has no comment of its own, so the eye
/// beside Value follows and changes that text, which comes back where it was.
#[test]
fn the_eye_beside_value_says_what_the_sheet_shows() {
    use super::Ed;
    use coppercraft_model::{param, params::component_params};
    let part = |s: &Shell, id: u64| {
        let item = s.session.project.sheets[0].items.iter().find(|i| i.id.0 == id).unwrap();
        let sch::Kind::Component(c) = &item.kind else { unreachable!() };
        c.clone()
    };
    for (comment, moved) in [(None, false), (None, true), (Some("=Value"), false), (Some("Pull-up"), false)] {
        let mut s = shell(DocKind::Schematic);
        s.session.run("project.new", json!({"name": "Eye"})).unwrap();
        s.session.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.session.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1", "value": "10k"})).unwrap();
        if let Some(c) = comment {
            s.session.run("sch.component.set_param", json!({"designator": "R1", "name": "Comment", "value": c})).unwrap();
        }
        let id = s.session.project.sheets[0].items.iter().find(|i| matches!(&i.kind, sch::Kind::Component(c) if c.designator == "R1")).unwrap().id.0;
        if moved {
            let sch::Kind::Component(c) = &mut s.session.project.sheets[0].items.iter_mut().find(|i| i.id.0 == id).unwrap().kind else { unreachable!() };
            let by_hand = coppercraft_model::part_text::PartText { at: Some(pt(5 * MM, 6 * MM)), angle: 90.0, size: 3 * MM, ..Default::default() };
            coppercraft_model::part_text::set(c, coppercraft_model::part_text::COMMENT_TEXT, &by_hand);
        }
        s.session.selection = vec![Sel::Sheet { sheet: 0, id }];
        // Whether the eye is open, and every text that draws the value, with its place.
        let now = |s: &mut Shell| {
            let v = s.view().unwrap();
            let eye = v.common.iter().chain(v.groups.iter().flat_map(|g| &g.rows)).find(|r| r.prop == "value").unwrap().ed == Ed::Eyed(true);
            s.pn.props = Some(v);
            let c = part(s, id);
            let room = sch::LabelRoom::new(&s.session.project.sheets[0]);
            let item = s.session.project.sheets[0].items.iter().find(|i| i.id.0 == id).unwrap();
            let sch::Kind::Component(placed) = &item.kind else { unreachable!() };
            let drawn: Vec<sch::LabelPlace> = room.labels(placed).1.into_iter().chain(component_params(&c).into_iter().map(|(_, l)| l)).filter(|l| l.text == "10k").collect();
            (eye, drawn)
        };
        let (open, before) = now(&mut s);
        assert_eq!((open, before.len()), if comment == Some("Pull-up") { (false, 0) } else { (true, 1) }, "{comment:?}");
        let mut place = before.first().cloned();
        let mut on = open;
        for _ in 0..4 {
            s.set_prop("value", serde_json::Value::Null);
            on = !on;
            let (eye, drawn) = now(&mut s);
            assert_eq!((eye, drawn.len()), (on, usize::from(on)), "{comment:?} {moved}");
            if let Some(l) = drawn.into_iter().next() {
                let first = place.get_or_insert_with(|| l.clone());
                assert_eq!((l.at, l.anchor, l.size, l.angle), (first.at, first.anchor, first.size, first.angle), "{comment:?} {moved}: the value came back somewhere else");
            }
        }
        let c = part(&s, id);
        assert_eq!((param(&c.params, "Comment"), param(&c.params, "Value")), (comment, Some("10k")));
    }
}
