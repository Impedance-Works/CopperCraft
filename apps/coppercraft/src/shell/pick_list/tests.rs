use super::*;
use crate::shell::focus::tests::Rig;
use crate::shell::part_item::tests::{board_with_covered_designator, designator};
use crate::shell::{DocKind, Shell};
use coppercraft_model::geom::pt;
use egui::{Event, Key, Modifiers, PointerButton};

/// The board in real frames: U1 (SOIC-8) at 10, 10 mm with its designator printed over its middle,
/// a track on the top layer under both, and a via on a track at 30, 10 mm.
struct Bench {
    r: Rig,
    board: usize,
    track: Sel,
    text: Sel,
    part: Sel,
    via: Sel,
}

const U1: Point = Point { x: 10_000_000, y: 10_000_000 };
const VIA: Point = Point { x: 30_000_000, y: 10_000_000 };

fn furnish(s: &mut Shell) -> (usize, Sel, Sel, Sel, Sel) {
    let board = s.board_index().unwrap();
    s.session.run("pcb.place.footprint", json!({"board": board, "part": "SOIC-8", "at": ["10mm", "10mm"], "designator": "U1"})).unwrap();
    s.session.run("pcb.text.move", json!({"board": board, "designator": "U1", "at": ["9.5mm", "9.5mm"]})).unwrap();
    let n = s.session.project.boards[board].components.iter().position(|c| c.designator == "U1").unwrap();
    let (_, id, item) = designator(s, n);
    s.session.run("pcb.net.add", json!({"board": board, "name": "VIN"})).ok();
    let mut line = |x: [&str; 2]| {
        let made = s.session.run("pcb.place.line", json!({"board": board, "layer": 0, "points": [[x[0], "10mm"], [x[1], "10mm"]], "width": "0.25mm", "net": "VIN"})).unwrap();
        Sel::Board { board, id: made["ids"][0].as_u64().unwrap() }
    };
    let track = line(["8mm", "12mm"]);
    line(["25mm", "35mm"]);
    s.session.run("pcb.place.via", json!({"board": board, "at": ["30mm", "10mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "VIN"})).unwrap();
    let via = s.session.project.boards[board].items.iter().find(|i| matches!(i.kind, Kind::Via(_))).unwrap().id.0;
    s.session.run("edit.select", json!({"items": []})).unwrap();
    (board, track, Sel::Part { board, id, item }, Sel::Board { board, id }, Sel::Board { board, id: via })
}

impl Bench {
    fn new() -> Self {
        let mut r = Rig::new(DocKind::Pcb);
        r.s.units_mm = true;
        let (board, track, text, part, via) = furnish(&mut r.s);
        let d = &mut r.s.docs[r.s.active];
        (d.fit, d.centre, d.zoom) = (None, pos2(800.0, 400.0), 0.5);
        let mut b = Self { r, board, track, text, part, via };
        b.settle();
        b
    }

    /// Frames until the board is ready to draw.
    fn settle(&mut self) {
        for _ in 0..200 {
            self.r.frame(vec![]);
            if !self.r.s.board_open.busy(&self.r.ctx) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        self.r.frame(vec![]);
    }

    /// Where a board point is on the screen.
    fn at(&mut self, q: Point) -> Pos2 {
        let probe = crate::shell::docking::uncovered().unwrap().center() + vec2(0.0, 250.0);
        self.r.frame(vec![Event::PointerMoved(probe)]);
        let m = self.r.s.cursor_mils.expect("the pointer is over the board");
        let zoom = self.r.s.docs[self.r.s.active].zoom;
        probe + vec2(q.x as f32 / view::NM_PER_MIL - m.x, m.y - q.y as f32 / view::NM_PER_MIL) * zoom
    }

    fn click(&mut self, q: Point) -> Pos2 {
        let p = self.at(q);
        self.r.click(p);
        p
    }

    /// Press and hold still long enough to open the list.
    fn hold(&mut self, q: Point) -> Pos2 {
        let p = self.at(q);
        self.r.button(p, true);
        for _ in 0..12 {
            self.r.frame(vec![]);
        }
        p
    }

    fn list(&self) -> Option<Vec<Sel>> {
        self.r.s.opts.pick_list.as_ref().map(|l| l.rows.iter().map(|r| r.sel).collect())
    }

    fn selected(&self) -> &[Sel] {
        &self.r.s.session.selection
    }

    /// The middle of row `i` of the open list.
    fn row(&self, i: usize) -> Pos2 {
        let area = self.r.ctx.memory(|m| m.area_rect(egui::Id::unique("pick_list"))).expect("the list is drawn");
        area.min + vec2(WIDTH / 2.0, PAD + ROW * (i as f32 + 0.5))
    }
}

#[test]
fn a_click_selects_the_best_object_at_once_and_offers_the_rest() {
    let mut b = Bench::new();
    b.click(U1);
    assert_eq!(b.selected(), [b.track], "nothing waits for the list");
    assert_eq!(b.list().unwrap(), [b.track, b.text, b.part], "the order of clicking again");
    // One object: no list.
    b.click(pt(26_000_000, 10_000_000));
    assert_eq!(b.selected().len(), 1);
    assert_eq!(b.list(), None);
}

#[test]
fn pressing_and_holding_opens_the_list_and_releasing_keeps_it() {
    let mut b = Bench::new();
    let p = b.at(U1);
    b.r.button(p, true);
    assert_eq!(b.list(), None, "not at once");
    for _ in 0..12 {
        b.r.frame(vec![]);
    }
    assert_eq!(b.list().unwrap(), [b.track, b.text, b.part], "every object under the pointer");
    assert_eq!(b.selected(), [b.track]);
    b.r.button(p, false);
    assert_eq!(b.list().unwrap(), [b.track, b.text, b.part], "releasing keeps the list");
    assert_eq!(b.selected(), [b.track], "and chooses nothing else");
    assert!(b.r.s.drag.is_none(), "and starts no move");
    for _ in 0..20 {
        b.r.frame(vec![]);
    }
    assert!(b.list().is_some());
    assert_eq!(b.selected(), [b.track]);
}

#[test]
fn a_drag_does_not_open_the_list() {
    let mut b = Bench::new();
    let p = b.at(U1);
    b.r.button(p, true);
    b.r.frame(vec![Event::PointerMoved(p + vec2(20.0, 0.0))]);
    for _ in 0..12 {
        b.r.frame(vec![]);
    }
    assert!(b.r.s.drag.is_some(), "it is a drag");
    assert_eq!(b.list(), None, "a drag does not open the list");
    b.r.button(p + vec2(20.0, 0.0), false);
    assert_eq!(b.list(), None);
}

#[test]
fn a_hold_opens_a_pad_and_its_part_where_a_click_does_not() {
    let (mut b, pad, _, at) = pad_over_a_pour();
    let p = b.hold(at);
    assert_eq!((b.selected(), b.list()), (&[pad][..], Some(vec![pad, b.part])));
    b.r.button(p, false);
    assert_eq!((b.selected(), b.list()), (&[pad][..], Some(vec![pad, b.part])), "releasing keeps it");
}

#[test]
fn a_hold_needs_two_objects_and_the_select_tool() {
    for command in ["pcb.route.interactive", "pcb.place.via", "edit.move.move"] {
        let mut b = Bench::new();
        b.r.s.dispatch(command);
        b.hold(U1);
        assert_eq!(b.list(), None, "{command:?}");
    }
    let mut b = Bench::new();
    b.hold(pt(26_000_000, 10_000_000));
    assert_eq!(b.list(), None, "one object");
    let mut b = Bench::new();
    b.hold(pt(5_000_000, 30_000_000));
    assert_eq!(b.list(), None, "no object");
}

#[test]
fn silkscreen_under_a_part_is_one_click_away() {
    let mut b = Bench::new();
    b.click(U1);
    let row = b.list().unwrap().iter().position(|s| *s == b.text).unwrap();
    let at = b.row(row);
    b.r.click(at);
    assert_eq!(b.selected(), [b.text]);
    assert_eq!(b.list(), None, "choosing closes the list");
    // The next click in the same spot carries on from what was chosen.
    b.click(U1);
    assert_eq!(b.selected(), [b.part]);
}

#[test]
fn a_via_on_a_track_offers_both() {
    let mut b = Bench::new();
    b.click(VIA);
    assert_eq!(b.selected(), [b.via]);
    let l = b.r.s.opts.pick_list.as_ref().unwrap();
    let words: Vec<_> = l.rows.iter().map(|r| (r.title.as_str(), r.detail.as_str())).collect();
    assert_eq!(words, [("Via", "VIN, Top Layer to Bottom Layer"), ("Track", "VIN, Top Layer, 0.25 mm")]);
    assert!(l.rows.iter().all(|r| !r.picture.is_empty()));
    let track = l.rows[1].sel;
    let at = b.row(1);
    b.r.click(at);
    assert_eq!(b.selected(), [track]);
}

#[test]
fn a_region_is_not_offered_where_covered_and_a_box_can_start_inside_it() {
    let mut b = Bench::new();
    for (id, kind, layer, half) in [(9001, pcb::RegionKind::Copper, Layer::Copper(0), 6_000_000), (9002, pcb::RegionKind::KeepOut, Layer::KeepOut, 5_000_000)] {
        let outline = [(-1, -1), (1, -1), (1, 1), (-1, 1)].map(|(x, y)| VIA + pt(x * half, y * half)).to_vec();
        let kind = Kind::Region { layer, kind, polygon: coppercraft_model::geom::Polygon { outline, holes: vec![] } };
        b.r.s.session.project.boards[b.board].items.push(pcb::Item { id: coppercraft_model::Id(id), origin: None, net: None, kind }.into());
    }
    b.r.s.session.edits += 1;
    b.settle();
    let region = |id| Sel::Board { board: b.board, id };
    let (copper, keepout) = (region(9001), region(9002));
    b.click(VIA);
    assert_eq!(b.selected(), [b.via], "what lies on a region is taken first");
    let l = b.r.s.opts.pick_list.as_ref().unwrap();
    assert!(l.rows.iter().all(|r| r.sel != keepout && r.sel != copper), "both are painted over here, so neither is offered");
    assert_eq!(l.rows.len(), 2);
    // On its own it is picked by a click, moved by its edge, and gives a box from inside.
    b.r.press(Key::Escape);
    let inside = VIA + pt(0, 5_500_000);
    let p = b.click(inside);
    assert_eq!((b.selected(), b.list()), (&[copper][..], None));
    b.r.button(p, true);
    for i in 1..4 {
        b.r.frame(vec![Event::PointerMoved(p + vec2(10.0 * i as f32, 0.0))]);
    }
    assert!(b.r.s.opts.boxsel.is_some() && b.r.s.drag.is_none());
    b.r.button(p + vec2(30.0, 0.0), false);
    b.r.s.drag_begin(VIA + pt(6_000_000, 3_000_000), 100_000);
    assert_eq!(b.selected(), [copper]);
    b.r.s.drag_end(VIA + pt(8_000_000, 3_000_000));
    let moved = b.r.s.session.project.boards[b.board].items.iter().find(|i| i.id.0 == 9001).map(|i| view::kind_outline(&i.kind, 0));
    assert_eq!(moved.flatten().unwrap()[0][0], VIA + pt(-4_000_000, -6_000_000));
}

/// The bench with a pour under U1, and the middle of U1's first pad.
fn pad_over_a_pour() -> (Bench, Sel, Sel, Point) {
    let mut b = Bench::new();
    let outline = [(-1, -1), (1, -1), (1, 1), (-1, 1)].map(|(x, y)| U1 + pt(x * 8_000_000, y * 8_000_000)).to_vec();
    let kind = Kind::Pour(pcb::Pour { name: "GND".into(), layer: Layer::Copper(0), outline, net: None, order: 0, remove_islands: false, settings: Default::default(), fill: Default::default(), poured: 0 });
    let c = b.r.s.session.project.boards[b.board].components.iter().find(|c| c.designator == "U1").unwrap();
    let (id, item) = (c.id.0, c.footprint.items.iter().find(|i| matches!(i.kind, Kind::Pad(_))).unwrap().id.0);
    let Some((_, Kind::Pad(p))) = view::part_item(&b.r.s.session.project.boards[b.board], id, item) else { panic!("U1 has a pad") };
    b.r.s.session.project.boards[b.board].items.push(pcb::Item { id: coppercraft_model::Id(9001), origin: None, net: None, kind }.into());
    b.r.s.session.edits += 1;
    b.settle();
    let (board, pour) = (b.board, Sel::Board { board: b.board, id: 9001 });
    (b, Sel::Part { board, id, item }, pour, p.at)
}

#[test]
fn an_ordinary_click_on_a_pad_or_a_part_opens_nothing() {
    let (mut b, pad, _, at) = pad_over_a_pour();
    b.click(at);
    assert_eq!((b.selected(), b.list()), (&[pad][..], None), "its own part and the pour behind are no choice");
    // The next click there takes the next one, and offers all but the pour, which the pad hides.
    b.click(at);
    assert_eq!((b.selected(), b.list()), (&[b.part][..], Some(vec![pad, b.part])));
    b.click(at);
    assert_eq!((b.selected(), b.list()), (&[pad][..], Some(vec![pad, b.part])));
    // Shift+click is a first click too.
    b.r.press(Key::Escape);
    b.click(pt(26_000_000, 10_000_000));
    b.r.frame(vec![Event::ModifiersChanged(Modifiers::SHIFT)]);
    b.click(at);
    assert_eq!((b.selected().len(), b.list()), (2, None));
    b.r.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
    // The body of the part, over the pour alone.
    b.click(U1 + pt(0, -1_500_000));
    assert_eq!((b.selected(), b.list()), (&[b.part][..], None));
}

#[test]
fn a_pad_with_a_text_or_a_track_on_it_opens_at_once_with_everything() {
    let (mut b, pad, _, at) = pad_over_a_pour();
    b.r.s.session.run("pcb.text.move", json!({"board": b.board, "designator": "U1", "at": [at.x - 500_000, at.y - 500_000]})).unwrap();
    b.settle();
    b.click(at);
    assert_eq!((b.selected(), b.list()), (&[pad][..], Some(vec![pad, b.text, b.part])));

    let (mut b, pad, _, at) = pad_over_a_pour();
    let made = b.r.s.session.run("pcb.place.line", json!({"board": b.board, "layer": 0, "points": [[at.x, at.y - 3_000_000], [at.x, at.y + 3_000_000]], "width": "0.25mm"})).unwrap();
    let track = Sel::Board { board: b.board, id: made["ids"][0].as_u64().unwrap() };
    b.r.s.session.run("edit.select", json!({"items": []})).unwrap();
    b.settle();
    b.click(at);
    assert_eq!((b.selected(), b.list()), (&[pad][..], Some(vec![pad, track, b.part])));

    // A track of the other side under the pad is not seen there, so there is nothing to choose.
    let (mut b, pad, _, at) = pad_over_a_pour();
    b.r.s.session.run("pcb.place.line", json!({"board": b.board, "layer": 1, "points": [[at.x, at.y - 3_000_000], [at.x, at.y + 3_000_000]], "width": "0.25mm"})).unwrap();
    b.r.s.session.run("edit.select", json!({"items": []})).unwrap();
    b.settle();
    b.click(at);
    assert_eq!((b.selected(), b.list()), (&[pad][..], None));
}

/// Pours of other layers behind a track or another pour are not offered, however often one clicks;
/// their own layer or their edge picks them.
#[test]
fn pours_hidden_behind_something_are_not_offered() {
    let mut b = Bench::new();
    let at = pt(26_000_000, 10_000_000);
    for (id, layer, half) in [(9001, 0, 4_000_000), (9002, 1, 6_000_000)] {
        let outline = [(-1, -1), (1, -1), (1, 1), (-1, 1)].map(|(x, y)| at + pt(x * half, y * half)).to_vec();
        let kind = Kind::Pour(pcb::Pour { name: "GND".into(), layer: Layer::Copper(layer), outline, net: None, order: 0, remove_islands: false, settings: Default::default(), fill: Default::default(), poured: 0 });
        b.r.s.session.project.boards[b.board].items.push(pcb::Item { id: coppercraft_model::Id(id), origin: None, net: None, kind }.into());
    }
    b.r.s.session.edits += 1;
    b.settle();
    let (top, bottom) = (Sel::Board { board: b.board, id: 9001 }, Sel::Board { board: b.board, id: 9002 });
    b.click(at);
    let track = b.selected().to_vec();
    assert!(track.len() == 1 && ![top, bottom].contains(&track[0]));
    b.click(at);
    assert_eq!((b.selected(), b.list()), (&track[..], None), "the track is all there is to see there");
    let clear = at + pt(0, 2_000_000);
    for _ in 0..2 {
        b.click(clear);
        assert_eq!((b.selected(), b.list()), (&[top][..], None), "one pour over another is no choice");
    }
    b.r.s.active_layer = b.r.s.layers.iter().position(|l| l.id == Layer::Copper(1)).unwrap();
    b.click(clear + pt(1_000_000, 0));
    assert_eq!((b.selected(), b.list()), (&[bottom][..], None), "with its layer active it is the one on top");
    b.r.s.active_layer = b.r.s.layers.iter().position(|l| l.id == Layer::Copper(0)).unwrap();
    b.click(at + pt(0, 5_000_000));
    assert_eq!(b.selected(), [bottom], "nothing covers it there");
}

#[test]
fn two_regions_one_over_the_other_open_at_once() {
    let mut b = Bench::new();
    let at = pt(30_000_000, 16_000_000);
    for (id, half) in [(9001, 3_000_000), (9002, 2_000_000)] {
        let outline = [(-1, -1), (1, -1), (1, 1), (-1, 1)].map(|(x, y)| at + pt(x * half, y * half)).to_vec();
        let kind = Kind::Region { layer: Layer::Copper(0), kind: pcb::RegionKind::Copper, polygon: coppercraft_model::geom::Polygon { outline, holes: vec![] } };
        b.r.s.session.project.boards[b.board].items.push(pcb::Item { id: coppercraft_model::Id(id), origin: None, net: None, kind }.into());
    }
    b.r.s.session.edits += 1;
    b.settle();
    b.click(at);
    let region = |id| Sel::Board { board: b.board, id };
    assert_eq!((b.selected(), b.list()), (&[region(9002)][..], Some(vec![region(9002), region(9001)])));
}

#[test]
fn the_row_under_the_pointer_lights_up_on_the_board() {
    let mut b = Bench::new();
    b.click(U1);
    assert_eq!(b.r.s.pick_list_row(), None);
    let at = b.row(2);
    b.r.frame(vec![Event::PointerMoved(at)]);
    assert_eq!(b.r.s.pick_list_row(), Some(b.part));
    assert_eq!(b.selected(), [b.track], "pointing selects nothing");
    let away = b.row(0) - vec2(WIDTH, 0.0);
    b.r.frame(vec![Event::PointerMoved(away)]);
    b.r.frame(vec![]);
    assert_eq!(b.r.s.pick_list_row(), None);
    assert!(b.list().is_some());
}

#[test]
fn arrows_enter_tab_and_esc_work_the_list() {
    let mut b = Bench::new();
    b.click(U1);
    b.r.press(Key::ArrowDown);
    assert_eq!((b.r.s.pick_list_row(), b.selected()), (Some(b.text), &[b.track][..]));
    b.r.press(Key::ArrowUp);
    b.r.press(Key::ArrowUp);
    assert_eq!(b.r.s.pick_list_row(), Some(b.part), "it goes round");
    b.r.press(Key::Enter);
    assert_eq!((b.list(), b.selected()), (None, &[b.part][..]));
    // Tab takes the next one and leaves the list open.
    b.click(U1);
    assert_eq!(b.selected(), [b.track]);
    for want in [b.text, b.part, b.track] {
        b.r.press(Key::Tab);
        assert_eq!(b.selected(), [want]);
        assert!(b.list().is_some());
    }
    b.r.press(Key::Escape);
    assert_eq!((b.list(), b.selected()), (None, &[b.track][..]), "Esc closes the list and nothing else");
}

#[test]
fn clicking_again_goes_through_the_list_where_it_stands() {
    let mut b = Bench::new();
    let p = b.click(U1);
    let first = b.row(0);
    for want in [b.text, b.part, b.track] {
        b.r.click(p + vec2(1.0, 0.0));
        assert_eq!(b.selected(), [want]);
        assert_eq!(b.row(0), first);
    }
}

#[test]
fn anything_else_closes_it() {
    let wheel = |by: f32| Event::MouseWheel { source: egui::MouseWheelSource::Wheel, unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, by), phase: egui::TouchPhase::Move, modifiers: Modifiers::NONE };
    let mut b = Bench::new();
    // A click on open board, at the press.
    let p = b.click(U1);
    b.r.button(p + vec2(0.0, 150.0), true);
    assert_eq!(b.list(), None, "a press elsewhere");
    b.r.button(p + vec2(0.0, 150.0), false);
    assert!(b.selected().is_empty());
    // Zooming with the wheel.
    let p = b.click(U1);
    assert!(b.list().is_some());
    b.r.frame(vec![Event::PointerMoved(p), wheel(40.0)]);
    for _ in 0..3 {
        b.r.frame(vec![]);
    }
    assert_eq!(b.list(), None, "zoom");
    // Panning with the right button.
    let p = b.click(U1);
    assert!(b.list().is_some());
    let right = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
    b.r.frame(vec![right(p, true)]);
    for i in 1..4 {
        b.r.frame(vec![Event::PointerMoved(p + vec2(20.0 * i as f32, 0.0))]);
    }
    assert_eq!(b.list(), None, "pan");
    b.r.frame(vec![right(p + vec2(60.0, 0.0), false)]);
    // Any command.
    b.click(U1);
    assert!(b.list().is_some());
    b.r.s.dispatch("pcb.route.interactive");
    assert_eq!(b.list(), None, "a command");
}

#[test]
fn a_drag_and_a_double_click_go_straight_through() {
    let mut b = Bench::new();
    let p = b.click(VIA);
    assert!(b.list().is_some());
    b.r.button(p, true);
    for i in 1..5 {
        b.r.frame(vec![Event::PointerMoved(p + vec2(0.0, 15.0 * i as f32))]);
    }
    assert!(b.r.s.drag.is_some(), "the via follows the pointer");
    assert_eq!(b.list(), None);
    b.r.button(p + vec2(0.0, 60.0), false);
    let Sel::Board { id, .. } = b.via else { unreachable!() };
    let kind = &b.r.s.session.project.boards[b.board].items.iter().find(|i| i.id.0 == id).unwrap().kind;
    assert!(matches!(kind, Kind::Via(v) if v.at.y < VIA.y), "{kind:?}");
    // A double-click keeps what its first click took, and closes the list that click opened.
    let p = b.at(U1);
    b.r.frame(vec![Event::PointerMoved(p)]);
    for _ in 0..2 {
        b.r.button(p, true);
        b.r.button(p, false);
    }
    assert_eq!((b.selected(), b.list()), (&[b.track][..], None));
}

#[test]
fn it_never_appears_while_routing_or_placing() {
    for command in ["pcb.route.interactive", "pcb.place.via", "edit.move.move"] {
        let mut b = Bench::new();
        b.r.s.dispatch(command);
        assert!(b.r.s.tool != Tool::Select || b.r.s.opts.carry != 0, "{command}");
        b.click(U1);
        assert_eq!(b.list(), None, "{command}");
    }
}

#[test]
fn shift_click_keeps_adding() {
    let mut b = Bench::new();
    b.click(VIA);
    b.r.frame(vec![Event::ModifiersChanged(Modifiers::SHIFT)]);
    b.click(U1);
    assert_eq!(b.selected(), [b.via, b.track]);
    // The list swaps what was added for another object of the same spot.
    b.r.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
    b.r.press(Key::ArrowDown);
    b.r.press(Key::Enter);
    assert_eq!(b.selected(), [b.via, b.text]);
    // Shift+click on what is selected still takes it out, with nothing to ask.
    b.r.frame(vec![Event::ModifiersChanged(Modifiers::SHIFT)]);
    b.click(VIA);
    assert_eq!((b.selected(), b.list()), (&[b.text][..], None));
}

#[test]
fn the_rows_say_what_each_object_is() {
    let (s, board, part) = board_with_covered_designator();
    let (_, id, item) = designator(&s, 0);
    let words = |sel| s.pick_row(sel, U1).map(|r| (r.title, r.detail, r.picture.is_empty())).unwrap();
    assert_eq!(words(Sel::Part { board, id, item }), ("Designator U1".into(), "Top Silkscreen".into(), false));
    let (title, detail, blank) = words(part);
    assert_eq!((title.as_str(), blank), ("Component U1", false));
    assert!(detail.ends_with(", Top Layer"), "{detail}");
    let pad = s.session.project.boards[board].components[0].footprint.items.iter().find(|i| matches!(i.kind, Kind::Pad(_))).unwrap().id.0;
    assert_eq!(words(Sel::Part { board, id, item: pad }), ("Pad U1.1".into(), "No Net, Top Layer".into(), false));
}

#[test]
fn the_list_stays_in_the_window_and_off_the_click() {
    let bounds = Rect::from_min_size(pos2(8.0, 8.0), vec2(1184.0, 784.0));
    let size = vec2(WIDTH, 272.0);
    for x in [9.0, 200.0, 600.0, 1000.0, 1190.0] {
        for y in [9.0, 300.0, 500.0, 790.0] {
            let at = pos2(x, y);
            let r = place(at, size, bounds);
            assert!(bounds.contains_rect(r), "{at}: {r:?}");
            assert!(r.distance_to_pos(at) > 8.0, "{at}: {r:?}");
        }
    }
    // Too narrow for either side: above or below the click.
    let narrow = Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, 800.0));
    for y in [20.0, 780.0] {
        let r = place(pos2(250.0, y), size, narrow);
        assert!(narrow.contains_rect(r) && !r.contains(pos2(250.0, y)), "{r:?}");
    }
}

#[test]
fn a_command_click_on_a_selected_pours_border_adds_a_corner_in_real_frames() {
    let mut b = Bench::new();
    let points = json!([["20mm", "20mm"], ["40mm", "20mm"], ["40mm", "30mm"], ["20mm", "30mm"]]);
    let id = b.r.s.session.run("pcb.pour.add", json!({"board": b.board, "layer": 0, "net": "VIN", "points": points})).unwrap()["id"].as_u64().unwrap();
    let pour = Sel::Board { board: b.board, id };
    b.r.s.session.run("edit.select", json!({"items": [pour]})).unwrap();
    b.settle();
    let corners = |b: &Bench| match &b.r.s.session.project.boards[b.board].items.iter().find(|i| i.id.0 == id).unwrap().kind {
        Kind::Pour(p) => p.outline.len(),
        _ => unreachable!(),
    };
    assert_eq!(corners(&b), 4);
    b.r.frame(vec![Event::ModifiersChanged(Modifiers::COMMAND)]);
    b.click(pt(25_000_000, 20_000_000));
    b.settle();
    assert_eq!((corners(&b), b.selected()), (5, &[pour][..]), "a new corner, and the pour is still selected");
    // A plain click still picks as ever.
    b.r.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
    b.click(VIA);
    b.settle();
    assert_eq!((corners(&b), b.selected().contains(&b.via)), (5, true));
}

impl Bench {
    /// Where component U1 is.
    fn u1(&self) -> Point {
        self.r.s.session.project.boards[self.board].components.iter().find(|c| c.designator == "U1").unwrap().placement.at
    }

    /// The first pad of U1: a pad and its part under one point.
    fn pad(&self) -> Point {
        let b = &self.r.s.session.project.boards[self.board];
        let c = b.components.iter().find(|c| c.designator == "U1").unwrap();
        let pad = c.footprint.items.iter().find(|i| matches!(i.kind, Kind::Pad(_))).unwrap().id.0;
        let Some(Kind::Pad(p)) = view::part_item_of(b, c, pad) else { panic!("no pad") };
        p.at
    }

    /// Move the held button `by` screen pixels right of `p`, in a few frames.
    fn pull(&mut self, p: Pos2, by: f32) -> Pos2 {
        for i in 1..=4 {
            self.r.frame(vec![Event::PointerMoved(p + vec2(by * i as f32 / 4.0, 0.0))]);
        }
        p + vec2(by, 0.0)
    }
}

#[test]
fn pausing_on_something_and_then_dragging_still_moves_it() {
    let mut b = Bench::new();
    let (at, was) = (b.pad(), b.u1());
    let p = b.hold(at);
    assert!(b.list().is_some(), "the hold opened the list");
    let to = b.pull(p, 100.0);
    assert!(b.r.s.drag.is_some(), "a move is running");
    assert_eq!(b.list(), None, "and the list is gone");
    b.r.button(to, false);
    let went = b.u1() - was;
    let want = (100.0 / b.r.s.docs[b.r.s.active].zoom * view::NM_PER_MIL) as i64;
    assert!((went.x - want).abs() <= 700_000 && went.y.abs() <= 700_000, "{went:?}, {want}");
    assert_eq!(b.list(), None);
}

#[test]
fn holding_over_part_of_a_selection_keeps_it_and_drags_the_whole_group() {
    let mut b = Bench::new();
    let group = [b.track, b.via];
    b.r.s.session.run("edit.select", json!({"items": group})).unwrap();
    let ends = |b: &Bench| {
        let items = &b.r.s.session.project.boards[b.board].items;
        group.map(|s| {
            let Sel::Board { id, .. } = s else { unreachable!() };
            match &items.iter().find(|i| i.id.0 == id).unwrap().kind {
                Kind::Via(v) => v.at,
                Kind::Track { a, .. } => *a,
                other => panic!("{other:?}"),
            }
        })
    };
    let was = ends(&b);
    let p = b.hold(U1);
    assert!(b.list().is_some());
    assert_eq!(b.selected(), group, "nothing was let go");
    let to = b.pull(p, 100.0);
    assert!(b.r.s.drag.is_some());
    b.r.button(to, false);
    let now = ends(&b);
    assert_eq!(b.selected(), group);
    assert!(now[0] != was[0] && now[1] != was[1], "{was:?} {now:?}");
    assert_eq!(now[0] - was[0], now[1] - was[1], "both by the same distance");
}

#[test]
fn releasing_a_hold_over_a_selected_region_adds_no_corner() {
    let mut b = Bench::new();
    let outline = [(8, 9), (12, 9), (12, 13), (8, 13)].map(|(x, y)| pt(x * 1_000_000, y * 1_000_000)).to_vec();
    let kind = Kind::Region { layer: Layer::Copper(0), kind: pcb::RegionKind::Copper, polygon: coppercraft_model::geom::Polygon { outline: outline.clone(), holes: vec![] } };
    b.r.s.session.project.boards[b.board].items.push(pcb::Item { id: coppercraft_model::Id(9001), origin: None, net: None, kind }.into());
    b.r.s.session.edits += 1;
    b.settle();
    let region = Sel::Board { board: b.board, id: 9001 };
    b.r.s.session.run("edit.select", json!({"items": [region]})).unwrap();
    b.r.s.dev.ctrl = true;
    // On the region's left border, where the track also runs.
    let p = b.hold(pt(8_000_000, 10_000_000));
    assert!(b.list().is_some(), "two things there");
    b.r.button(p, false);
    let items = &b.r.s.session.project.boards[b.board].items;
    let Kind::Region { polygon, .. } = &items.iter().find(|i| i.id.0 == 9001).unwrap().kind else { panic!() };
    assert_eq!(polygon.outline, outline);
}

#[test]
fn empty_and_bad_input_leave_the_list_sound() {
    let mut b = Bench::new();
    let xf = view::Xf { screen: pos2(800.0, 400.0), centre: pos2(0.0, 0.0), zoom: 0.5 };
    let canvas = Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 1000.0));
    assert!(!b.r.s.pick_in_doubt(&[]), "no objects is no choice");
    assert!(!b.r.s.pick_in_doubt(&[b.track]), "one object is no choice");
    assert!(!b.r.s.pick_in_doubt(&[Sel::Sheet { sheet: 0, id: 1 }]));
    assert!(b.r.s.pick_list_rect(canvas, &xf).is_none());
    assert!(!b.r.s.pick_list_live());
    assert_eq!(b.r.s.pick_list_row(), None);
    assert!(!b.r.s.pick_list_key("Enter"));
    // No rows, one row, a sheet, or a missing board object: no list.
    for all in [vec![], vec![b.track], vec![b.track, Sel::Sheet { sheet: 0, id: 1 }], vec![b.track, Sel::Board { board: b.board, id: 999_999 }]] {
        b.r.s.pick_list_open(U1, all, 0, vec![]);
        assert_eq!(b.list(), None);
    }
    // A chosen row past the end stays on the last row.
    let all = vec![b.track, b.text, b.part];
    b.r.s.pick_list_open(U1, all.clone(), 99, vec![]);
    assert_eq!(b.list().unwrap(), all);
    let l = b.r.s.opts.pick_list.as_ref().unwrap();
    assert_eq!((l.chosen, l.row), (all.len() - 1, all.len() - 1));
    // A row past the end of the list selects nothing and closes nothing.
    b.r.s.opts.pick_list = None;
    b.click(U1);
    let before = b.selected().to_vec();
    b.r.s.pick_list_choose(99, false);
    assert!(b.list().is_some(), "a bad row keeps the list");
    assert_eq!(b.selected(), &before[..]);
    b.r.s.pick_list_choose(99, true);
    assert!(b.list().is_some());
    // An empty list takes no key, and no key divides by zero.
    let over = b.r.s.pick_list_over().unwrap();
    b.r.s.opts.pick_list = Some(PickList { at: U1, rows: vec![], chosen: 0, row: 0, by_pointer: false, reveal: false, kept: vec![], over });
    assert!(!b.r.s.pick_list_key("Down"));
    assert!(!b.r.s.pick_list_key("Enter"));
    assert!(b.r.s.pick_list_key("Esc"));
    assert_eq!(b.list(), None);
}

#[test]
fn a_hold_tolerates_a_small_shift_but_not_a_larger_one() {
    let mut b = Bench::new();
    let p = b.at(U1);
    b.r.button(p, true);
    b.r.frame(vec![Event::PointerMoved(p + vec2(HOLD_SLOP - 2.0, 0.0))]);
    for _ in 0..12 {
        b.r.frame(vec![]);
    }
    assert_eq!(b.list().unwrap(), [b.track, b.text, b.part], "within the slop is still a hold");
    b.r.button(p + vec2(HOLD_SLOP - 2.0, 0.0), false);
    assert_eq!(b.list().unwrap(), [b.track, b.text, b.part], "releasing keeps it");
    // Moving past the slop before the time is a drag, not a hold.
    let mut b = Bench::new();
    let p = b.at(U1);
    b.r.button(p, true);
    b.r.frame(vec![Event::PointerMoved(p + vec2(HOLD_SLOP + 2.0, 0.0))]);
    for _ in 0..12 {
        b.r.frame(vec![]);
    }
    assert_eq!(b.list(), None, "past the slop is no hold");
    b.r.button(p + vec2(HOLD_SLOP + 2.0, 0.0), false);
}

#[test]
fn more_rows_than_fit_show_one_page_and_keys_still_reach_the_rest() {
    let mut b = Bench::new();
    let at = pt(19_000_000, 10_000_000);
    let points = json!([[at.x - 2_000_000, at.y], [at.x + 2_000_000, at.y]]);
    for _ in 0..10 {
        b.r.s.session.run("pcb.place.line", json!({"board": b.board, "layer": 0, "points": points.clone(), "width": "0.25mm"})).unwrap();
    }
    b.r.s.session.run("edit.select", json!({"items": []})).unwrap();
    b.settle();
    b.click(at);
    let rows = b.list().unwrap();
    assert_eq!(rows.len(), 10);
    let xf = view::Xf { screen: pos2(800.0, 400.0), centre: pos2(0.0, 0.0), zoom: 0.5 };
    let canvas = Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 1000.0));
    let (rect, shown) = b.r.s.pick_list_rect(canvas, &xf).expect("the list is open");
    assert_eq!(shown, ROWS, "only a page of rows at once");
    let want = 2.0 * PAD + FOOT + ROWS as f32 * ROW;
    assert!((rect.height() - want).abs() < 0.01, "{:?}", rect.height());
    for _ in 0..ROWS {
        b.r.press(Key::ArrowDown);
    }
    assert_eq!(b.r.s.pick_list_row(), Some(rows[ROWS]), "a key reaches a row past the first page");
}

#[test]
fn opening_the_list_adds_no_undo_step_and_undo_closes_it() {
    let mut b = Bench::new();
    let steps = b.r.s.session.history().0.len();
    let p = b.hold(U1);
    assert!(b.list().is_some());
    assert_eq!(b.r.s.session.history().0.len(), steps, "an edit.select is no undo step");
    b.r.button(p, false);
    b.r.press(Key::Tab);
    assert!(b.list().is_some());
    assert_eq!(b.r.s.session.history().0.len(), steps, "choosing from the list is no undo step");
    assert!(b.r.s.pick_list_live());
    b.r.s.session.run("edit.undo", json!({})).unwrap();
    assert!(!b.r.s.pick_list_live(), "an undo makes the list out of date");
    b.r.frame(vec![]);
    assert_eq!(b.list(), None, "and the next frame closes it");
}

#[test]
fn dragging_from_a_hold_undoes_in_one_step() {
    let mut b = Bench::new();
    let (at, was) = (b.pad(), b.u1());
    let steps = b.r.s.session.history().0.len();
    let p = b.hold(at);
    assert!(b.list().is_some());
    assert_eq!(b.r.s.session.history().0.len(), steps, "the hold itself is no undo step");
    let to = b.pull(p, 100.0);
    assert!(b.r.s.drag.is_some());
    b.r.button(to, false);
    assert_ne!(b.u1(), was, "the drag moved it");
    assert_eq!(b.r.s.session.history().0.len(), steps + 1, "one undo step for the drag");
    b.r.s.dispatch("edit.undo");
    assert_eq!(b.u1(), was, "undo puts it back");
    assert_eq!(b.list(), None);
}

#[test]
fn escape_cancels_a_hold_and_cancel_closes_the_list() {
    let mut b = Bench::new();
    let p = b.hold(U1);
    assert!(b.list().is_some());
    b.r.press(Key::Escape);
    assert_eq!((b.list(), b.selected()), (None, &[b.track][..]), "Esc closes the list and keeps the selection");
    assert!(b.r.s.drag.is_none(), "and starts nothing else");
    b.r.button(p, false);
    assert_eq!((b.list(), b.selected(), b.r.s.drag.is_none()), (None, &[b.track][..], true));
    // A second hold opens it again, and Cancel closes that list too.
    let p = b.hold(U1);
    b.r.button(p, false);
    assert!(b.list().is_some());
    b.r.s.dispatch("app.cancel");
    assert_eq!(b.list(), None);
}

#[test]
fn a_hold_does_not_swallow_shift_or_ctrl_clicks() {
    let mut b = Bench::new();
    b.r.s.session.run("edit.select", json!({"items": [b.via]})).unwrap();
    b.r.frame(vec![Event::ModifiersChanged(Modifiers::SHIFT)]);
    let p = b.hold(U1);
    b.r.button(p, false);
    b.r.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
    assert_eq!(b.selected(), [b.via, b.track], "Shift+click still adds to the selection");
    let mut b = Bench::new();
    b.r.s.session.run("edit.select", json!({"items": [b.via]})).unwrap();
    b.r.frame(vec![Event::ModifiersChanged(Modifiers::COMMAND)]);
    let p = b.hold(U1);
    b.r.button(p, false);
    assert_eq!(b.selected(), [b.via], "Ctrl+click still highlights the net instead of selecting");
    assert_eq!(b.r.s.net_hl.map(|h| h.1), b.r.s.session.project.boards[b.board].net("VIN"), "the net is lit");
    b.r.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
}
