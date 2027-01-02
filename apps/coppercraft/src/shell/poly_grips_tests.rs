//! Dragging the grips of pours, regions, cutouts and keepouts.

use super::super::popout::fake;
use super::super::DocKind;
use super::*;
use coppercraft_model::geom::Polygon;

const MM: Coord = 1_000_000;
const TOL: Coord = 300_000;

fn at(x: f64, y: f64) -> Point {
    pt((x * MM as f64) as Coord, (y * MM as f64) as Coord)
}

/// A 60 by 40 mm board with a poured GND pour from (10, 10) to (30, 20), selected.
fn shell() -> (Shell, u64) {
    let mut s = Shell::new(&egui::Context::default(), None);
    let mut run = |id: &str, v| s.session.run(id, v).unwrap();
    run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["60mm", "40mm"]}));
    run("pcb.place.via", json!({"board": 0, "at": ["20mm", "15mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "GND"}));
    let id = run("pcb.pour.add", json!({"board": 0, "layer": 0, "net": "GND", "points": ring(10, 10, 30, 20)}))["id"].as_u64().unwrap();
    s.rebuild_docs();
    s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).unwrap();
    select(&mut s, id);
    s.session.undo.clear();
    (s, id)
}

fn ring(x0: i64, y0: i64, x1: i64, y1: i64) -> Value {
    json!([[x0 * MM, y0 * MM], [x1 * MM, y0 * MM], [x1 * MM, y1 * MM], [x0 * MM, y1 * MM]])
}

fn select(s: &mut Shell, id: u64) {
    s.session.run("edit.select", json!({"items": [Sel::Board { board: 0, id }]})).unwrap();
}

fn drag(s: &mut Shell, from: Point, to: Point) {
    s.drag_begin(from, TOL);
    s.drag_preview(from + pt((to.x - from.x) / 2, (to.y - from.y) / 2));
    s.drag_preview(to);
    s.drag_end(to);
}

fn corners(s: &Shell, id: u64) -> Vec<Point> {
    corners_of(&s.session.project.boards[0].items.iter().find(|i| i.id.0 == id).unwrap().kind).unwrap().0.to_vec()
}

fn fill(s: &Shell, id: u64) -> Vec<Polygon> {
    match &s.session.project.boards[0].items.iter().find(|i| i.id.0 == id).unwrap().kind {
        pcb::Kind::Pour(p) => p.fill.to_vec(),
        _ => vec![],
    }
}

#[test]
fn a_round_grip_slides_its_edge_and_a_square_one_moves_its_corner() {
    let (mut s, id) = shell();
    let copper = fill(&s, id);
    drag(&mut s, at(30.0, 15.0), at(34.02, 17.0));
    assert_eq!(corners(&s, id), [at(10.0, 10.0), at(34.0, 10.0), at(34.0, 20.0), at(10.0, 20.0)], "sideways only, on the grid");
    drag(&mut s, at(34.0, 20.0), at(36.03, 25.01));
    assert_eq!(corners(&s, id), [at(10.0, 10.0), at(34.0, 10.0), at(36.0, 25.0), at(10.0, 20.0)], "only that corner");
    assert_eq!(s.session.undo.len(), 2, "one undo for each drag");
    assert!(!copper.is_empty() && fill(&s, id) == copper, "nothing is repoured");
    assert_eq!(coppercraft_pour::stale(&s.session.project.boards[0]), [Id(id)]);
    s.dispatch("edit.undo");
    s.dispatch("edit.undo");
    assert_eq!(corners(&s, id), [at(10.0, 10.0), at(30.0, 10.0), at(30.0, 20.0), at(10.0, 20.0)]);
    assert!(coppercraft_pour::stale(&s.session.project.boards[0]).is_empty(), "undo leaves it up to date again");
}

#[test]
fn ctrl_leaves_the_grid_and_esc_puts_it_back() {
    let (mut s, id) = shell();
    let was = corners(&s, id);
    s.drag_begin(at(30.0, 15.0), TOL);
    s.drag_preview(at(35.0, 15.0));
    assert!(s.poly_held().unwrap().good.is_some());
    s.dispatch("app.cancel");
    assert!(s.poly.held.is_none() && s.drag.is_none());
    s.drag_end(at(36.0, 15.0));
    assert_eq!((corners(&s, id), s.session.undo.len(), s.session.selection.len()), (was, 0, 1), "and it stays selected");
    s.dev.ctrl = true;
    drag(&mut s, at(30.0, 15.0), at(33.012_345, 15.0));
    assert_eq!(corners(&s, id)[1], at(33.012_345, 10.0));
}

#[test]
fn a_click_and_a_drag_that_goes_nowhere_change_nothing() {
    let (mut s, id) = shell();
    let was = corners(&s, id);
    drag(&mut s, at(30.0, 15.0), at(30.0, 15.0));
    // Along the edge is not sideways.
    drag(&mut s, at(30.0, 15.0), at(30.0, 18.0));
    assert_eq!((corners(&s, id), s.session.undo.len()), (was, 0));
}

#[test]
fn an_edge_stops_level_with_a_pad_and_says_so() {
    let (mut s, id) = shell();
    s.session.run("pcb.place.pad", json!({"board": 0, "at": [35_123_456, 5 * MM], "size": ["2mm", "1mm"], "hole": 0, "layer": 0})).unwrap();
    select(&mut s, id);
    let view = Xf { screen: egui::Pos2::ZERO, zoom: 1.0, centre: egui::Pos2::ZERO };
    s.lining_zoom(&view);
    s.drag_begin(at(30.0, 15.0), TOL);
    s.drag_preview(at(35.08, 15.0));
    let held = s.poly_held().unwrap().good.as_ref().unwrap();
    assert_eq!(held.2.iter().map(|g| g.1).collect::<Vec<_>>(), [Some("pad")], "{:?}", held.2);
    s.drag_end(at(35.08, 15.0));
    assert_eq!(corners(&s, id)[1].x, 35_123_456);
}

#[test]
fn a_corner_finds_45_degrees_from_its_neighbour() {
    let (mut s, id) = shell();
    s.lining_zoom(&Xf { screen: egui::Pos2::ZERO, zoom: 1.0, centre: egui::Pos2::ZERO });
    // 45 degrees out from (30, 10), a little off it.
    drag(&mut s, at(30.0, 20.0), at(37.02, 16.91));
    let c = corners(&s, id)[2] - at(30.0, 10.0);
    assert!(c.x == c.y && (c.x - 7 * MM).abs() <= MM / 5, "{c:?}");
}

#[test]
fn a_shape_that_would_cross_itself_stays_at_the_last_one_that_does_not() {
    let (mut s, id) = shell();
    s.drag_begin(at(30.0, 20.0), TOL);
    s.drag_preview(at(28.0, 15.0));
    s.drag_preview(at(5.0, 15.0));
    assert_eq!(s.canvas_action(None, TOL), Action::Refused);
    s.drag_end(at(5.0, 15.0));
    assert_eq!(corners(&s, id)[2], at(28.0, 15.0));
    assert!(s.messages.items.iter().any(|m| m.text.contains("cross")), "it says why");
}

#[test]
fn corners_are_added_with_shift_and_removed_with_delete() {
    let (mut s, id) = shell();
    s.dev.shift = true;
    drag(&mut s, at(30.0, 15.0), at(34.0, 15.0));
    s.dev.shift = false;
    assert_eq!(corners(&s, id), [at(10.0, 10.0), at(30.0, 10.0), at(34.0, 15.0), at(30.0, 20.0), at(10.0, 20.0)]);
    s.drag_begin(at(34.0, 15.0), TOL);
    s.dispatch("edit.delete");
    s.drag_end(at(40.0, 15.0));
    assert_eq!(corners(&s, id), [at(10.0, 10.0), at(30.0, 10.0), at(30.0, 20.0), at(10.0, 20.0)]);
    s.drag_begin(at(30.0, 15.0), TOL);
    s.dispatch("edit.delete");
    s.drag_end(at(40.0, 15.0));
    assert_eq!(corners(&s, id).len(), 4, "a held edge is not the whole pour");
}

#[test]
fn a_command_click_on_an_edge_adds_a_corner_and_one_undo_takes_it_back() {
    let (mut s, id) = shell();
    let was = corners(&s, id);
    let area = coppercraft_model::geom::ring_area(&was);
    s.dev.ctrl = true;
    drag(&mut s, at(13.0, 10.15), at(13.0, 10.15));
    s.dev.ctrl = false;
    let now = corners(&s, id);
    assert_eq!(now, [at(10.0, 10.0), at(13.0, 10.0), at(30.0, 10.0), at(30.0, 20.0), at(10.0, 20.0)]);
    assert_eq!(coppercraft_model::geom::ring_area(&now), area, "the shape does not change");
    assert_eq!(s.session.selection, [Sel::Board { board: 0, id }], "still selected");
    assert_eq!(s.session.undo.len(), 1, "one undo");
    s.dispatch("edit.undo");
    assert_eq!(corners(&s, id), was);
}

#[test]
fn a_command_click_dragged_moves_the_new_corner() {
    let (mut s, id) = shell();
    s.dev.ctrl = true;
    drag(&mut s, at(13.0, 10.0), at(14.0, 8.0));
    s.dev.ctrl = false;
    assert_eq!(corners(&s, id), [at(10.0, 10.0), at(14.0, 8.0), at(30.0, 10.0), at(30.0, 20.0), at(10.0, 20.0)]);
    assert_eq!(s.session.undo.len(), 1);
}

#[test]
fn a_command_click_on_a_corner_adds_nothing() {
    let (mut s, id) = shell();
    let was = corners(&s, id);
    s.dev.ctrl = true;
    drag(&mut s, at(30.0, 20.0), at(30.0, 20.0));
    s.dev.ctrl = false;
    assert_eq!((corners(&s, id), s.session.undo.len()), (was, 0));
    assert_eq!(s.session.selection, [Sel::Board { board: 0, id }]);
}

#[test]
fn a_command_click_away_from_the_border_still_changes_the_selection() {
    let (mut s, id) = shell();
    let pad = s.session.run("pcb.place.pad", json!({"board": 0, "at": ["45mm", "30mm"], "size": ["1mm", "1mm"], "hole": 0, "layer": 0})).unwrap()["id"].as_u64().unwrap();
    select(&mut s, id);
    let was = corners(&s, id);
    s.dev.ctrl = true;
    drag(&mut s, at(45.0, 30.0), at(45.0, 30.0));
    s.dev.ctrl = false;
    assert_eq!(s.session.selection, [Sel::Board { board: 0, id: pad }]);
    assert_eq!(corners(&s, id), was);
}

#[test]
fn a_pad_on_the_pour_is_still_picked_and_the_edge_off_its_grip_moves_it_whole() {
    let (mut s, id) = shell();
    let pad = s.session.run("pcb.place.pad", json!({"board": 0, "at": ["25mm", "10mm"], "size": ["1mm", "1mm"], "hole": 0, "layer": 0})).unwrap()["id"].as_u64().unwrap();
    select(&mut s, id);
    let was = corners(&s, id);
    s.session.run("edit.select", json!({"items": []})).unwrap();
    drag(&mut s, at(25.2, 10.2), at(25.2, 5.2));
    assert_eq!(s.session.selection, [Sel::Board { board: 0, id: pad }]);
    assert_eq!(corners(&s, id), was);
    select(&mut s, id);
    drag(&mut s, at(10.0, 17.0), at(12.0, 17.0));
    assert_eq!(corners(&s, id)[0], at(12.0, 10.0));
    assert_eq!(corners(&s, id)[2], at(32.0, 20.0));
}

#[test]
fn regions_cutouts_and_keepouts_have_the_same_grips() {
    let (mut s, _) = shell();
    for kind in ["copper", "pour_cutout", "keepout"] {
        let id = s.session.run("pcb.place.region", json!({"board": 0, "kind": kind, "points": ring(40, 10, 50, 20)})).unwrap()["id"].as_u64().unwrap();
        select(&mut s, id);
        drag(&mut s, at(50.0, 15.0), at(52.0, 15.0));
        assert_eq!(corners(&s, id)[1], at(52.0, 10.0), "{kind}");
    }
}

#[test]
fn selected_pour_outlines_stay_inside_their_bounds_when_degenerate() {
    let (mut s, id) = shell();
    let star: Vec<Point> = (0..5).map(|i| Point::polar(Point::ZERO, 9 * MM, 90.0 + i as f64 * 144.0)).collect();
    let cases = [
        ("normal", vec![at(-8.0, -8.0), at(8.0, -8.0), at(8.0, 8.0), at(-8.0, 8.0)]),
        ("crossing", star),
        ("repeated", vec![at(-6.0, -6.0), at(6.0, -6.0), at(6.0, 6.0), at(6.0, 6.0), at(-6.0, 6.0)]),
        ("doubling back", vec![at(-7.0, -7.0), at(1.0, -7.0), at(1.0, 1.0), at(1.0, -7.0), at(7.0, -7.0), at(7.0, 7.0), at(-7.0, 7.0)]),
    ];
    let ctx = egui::Context::default();
    let xf = Xf { screen: egui::Pos2::new(500.0, 500.0), centre: egui::Pos2::ZERO, zoom: 0.5 };
    let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 1000.0)));
    for (name, ring) in cases {
        if let pcb::Kind::Pour(p) = &mut s.session.project.boards[0].items.iter_mut().find(|i| i.id.0 == id).unwrap().kind {
            p.outline = ring.clone();
        }
        let bounds: egui::Rect = ring.iter().map(|q| xf.p(*q)).fold(egui::Rect::NOTHING, |r, q| r.union(egui::Rect::from_min_max(q, q))).expand(20.0);
        let mut out = ctx.run_ui(egui::RawInput { screen_rect, ..Default::default() }, |ui| s.poly_draw(ui.painter(), &xf, None, TOL));
        out.textures_delta.clear();
        for prim in ctx.tessellate(out.shapes, 1.0) {
            let egui::epaint::Primitive::Mesh(m) = prim.primitive else { continue };
            for v in &m.vertices {
                assert!(v.pos.x.is_finite() && v.pos.y.is_finite() && bounds.contains(v.pos), "{name}: draws at {}, outside {bounds:?}", v.pos);
            }
        }
    }
}

#[test]
fn the_pointer_shows_what_a_grip_does_and_a_short_edge_has_none() {
    let (mut s, id) = shell();
    assert_eq!(s.canvas_action(Some(at(30.0, 20.0)), TOL), Action::Corner);
    assert_eq!(s.canvas_action(Some(at(30.0, 15.0)), TOL), Action::Side(at(30.0, 10.0), at(30.0, 20.0)));
    s.drag_begin(at(30.0, 15.0), TOL);
    assert_eq!(s.canvas_action(None, TOL), Action::Side(at(30.0, 10.0), at(30.0, 20.0)));
    s.dispatch("app.cancel");
    let far = corners(&s, id);
    assert_eq!(grips(&far, TOL).len(), 8);
    assert_eq!(grips(&far, 3 * MM).iter().filter(|g| matches!(g.0, Grip::Edge(_))).count(), 2, "zoomed out, the short sides have no room for one");
    s.session.run("edit.select", json!({"items": []})).unwrap();
    assert_eq!(s.canvas_action(Some(at(30.0, 15.0)), TOL), Action::Idle, "only what is selected");
}

/// The words of Properties.
fn panel(ctx: &egui::Context, s: &mut Shell, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
    let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(360.0, 1200.0)));
    let mut out = ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| {
        s.view_props(ui);
        s.jobs_frame(ui.ctx());
    });
    out.textures_delta.clear();
    out.shapes.iter().filter_map(|x| if let egui::Shape::Text(t) = &x.shape { Some((t.galley.job.text.clone(), t.visual_bounding_rect())) } else { None }).collect()
}

#[test]
fn corner_help_waits_in_a_closed_fold_until_opened() {
    let ctx = egui::Context::default();
    let (mut s, _) = shell();
    let find = |shown: Vec<(String, egui::Rect)>, what: &str| shown.into_iter().find(|t| t.0.contains(what)).map(|t| t.1.center());
    let shown = panel(&ctx, &mut s, vec![]);
    assert!(find(shown.clone(), "Round grip").is_none(), "its help is closed at first");
    let at = find(shown, "Editing corners").expect("the fold is there");
    fake::click(at).into_iter().for_each(|events| drop(panel(&ctx, &mut s, events)));
    assert!(find(panel(&ctx, &mut s, vec![]), "Round grip").is_some(), "the help shows once the fold is opened");
}

#[test]
fn properties_says_the_shape_changed_until_it_is_repoured() {
    let ctx = egui::Context::default();
    let (mut s, id) = shell();
    let says = |s: &mut Shell, what: &str| panel(&ctx, s, vec![]).into_iter().find(|t| t.0.contains(what));
    assert!(says(&mut s, "Out of date").is_none());
    assert!(says(&mut s, "Corners").is_some() && says(&mut s, "Editing corners").is_some());
    s.drag_begin(at(30.0, 15.0), TOL);
    s.drag_preview(at(34.0, 15.0));
    assert!(says(&mut s, "The shape changed").is_some(), "already while it is held");
    s.drag_end(at(34.0, 15.0));
    assert!(says(&mut s, "The shape changed").is_some());
    let button = says(&mut s, "Repour").unwrap().1;
    for events in fake::click(button.center()) {
        panel(&ctx, &mut s, events);
    }
    while s.job_running() {
        panel(&ctx, &mut s, vec![]);
    }
    assert!(coppercraft_pour::stale(&s.session.project.boards[0]).is_empty());
    assert!(says(&mut s, "Out of date").is_none());
    assert_eq!(corners(&s, id)[1], at(34.0, 10.0));
}
