//! Dragging the handles of a selected length tuning pattern.

use super::super::DocKind;
use super::*;
use coppercraft_model::geom::mm;
use coppercraft_model::tuning::TuningSize;

const MM: Coord = 1_000_000;
const TOL: Coord = 300_000;

/// A 20 mm track on net A tuned to `target`, selected, on the window `ctx`.
fn shell_on(ctx: &egui::Context, target: &str, amplitude: Option<&str>) -> (Shell, u64) {
    let mut s = Shell::new(ctx, None);
    // Every step has its answer at once, whatever else the machine is doing.
    s.tune.wait.0 = std::time::Duration::from_secs(60);
    for (name, x) in [("a", "0mm"), ("b", "20mm")] {
        s.session.run("pcb.place.pad", json!({"board": 0, "name": name, "at": [x, "0mm"], "size": ["0.25mm", "0.25mm"], "shape": "round", "net": "A"})).unwrap();
    }
    s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["0mm", "0mm"], ["20mm", "0mm"]], "width": "0.2mm", "net": "A"})).unwrap();
    let mut p = json!({"board": 0, "net": "A", "target": target});
    if let Some(a) = amplitude {
        p["amplitude"] = json!(a);
        p["spacing"] = json!("0.4mm");
    }
    let id = s.session.run("pcb.route.tune_length", p).unwrap()["tuned"][0]["patterns"][0].as_u64().unwrap();
    s.rebuild_docs();
    s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).unwrap();
    select(&mut s, id);
    s.session.undo.clear();
    (s, id)
}

/// A 20 mm track on net A tuned to `target`, selected.
pub(in crate::shell) fn shell(target: &str, amplitude: Option<&str>) -> (Shell, u64) {
    shell_on(&egui::Context::default(), target, amplitude)
}

fn select(s: &mut Shell, id: u64) {
    let member = s.session.project.boards[0].tuning(Id(id)).unwrap().lanes[0].members[0].0;
    s.session.run("edit.select", json!({"items": [Sel::Board { board: 0, id: member }]})).unwrap();
}

fn base(s: &Shell, id: u64) -> Base {
    let b: &pcb::Board = &s.session.project.boards[0];
    base_of(0, b, b.tuning(Id(id)).unwrap()).unwrap()
}

fn drag(s: &mut Shell, from: Point, to: Point) {
    s.drag_begin(from, TOL);
    s.drag_preview(from + pt((to.x - from.x) / 2, (to.y - from.y) / 2));
    s.drag_preview(to);
    s.drag_end(to);
}

#[test]
fn dragging_the_amplitude_handle_sets_manual_amplitude_in_one_undo() {
    let (mut s, id) = shell("26mm", None);
    let was = base(&s, id);
    let t = s.session.project.boards[0].tuning(Id(id)).unwrap();
    assert_eq!(t.settings.size, TuningSize::Auto);
    let step = t.settings.amplitude_step;
    let target = ((was.amplitude as f64 / step as f64).round() as i64 + 5).max(1) * step;
    let from = was.amplitude_at();
    let to = was.amplitude_point(target);
    drag(&mut s, from, to);
    let t = s.session.project.boards[0].tuning(Id(id)).unwrap();
    assert_eq!(t.settings.size, TuningSize::Manual);
    assert_eq!(t.settings.amplitude, target);
    assert_eq!(s.session.undo.len(), 1, "one undo");
    s.dispatch("edit.undo");
    assert_eq!(s.session.project.boards[0].tuning(Id(id)).unwrap().settings.size, TuningSize::Auto);
}

#[test]
fn dragging_the_end_handle_shortens_the_run() {
    let (mut s, id) = shell("22mm", Some("0.5mm"));
    let was = base(&s, id);
    let len = was.end.distance(was.start);
    let k = 0.7;
    let to = pt(was.start.x + ((was.end.x - was.start.x) as f64 * k) as Coord, was.start.y + ((was.end.y - was.start.y) as f64 * k) as Coord);
    drag(&mut s, was.end, to);
    let now = base(&s, id);
    assert!(now.end.distance(now.start) < len, "the run is shorter");
    assert_eq!(s.session.undo.len(), 1);
}

#[test]
fn the_end_handle_slides_out_onto_the_straight_track_beside_the_run() {
    let (mut s, id) = shell("22mm", Some("0.5mm"));
    let was = base(&s, id);
    assert!(was.end.x < 18 * MM, "there is straight track past the run");
    drag(&mut s, was.end, pt(19 * MM, was.end.y));
    assert!(base(&s, id).end.x > was.end.x + MM / 2, "the run reaches further along the track");
    assert_eq!(s.session.undo.len(), 1);
}

#[test]
fn escape_during_a_drag_changes_nothing() {
    let (mut s, id) = shell("22mm", Some("0.5mm"));
    let before = (*s.session.project.boards[0]).clone();
    let b = base(&s, id);
    let to = pt(b.end.x - 5 * MM, b.end.y);
    s.drag_begin(b.end, TOL);
    s.drag_preview(to);
    assert!(s.tune_held().is_some());
    s.dispatch("app.cancel");
    assert!(s.tune.held.is_none() && s.drag.is_none());
    s.drag_end(to);
    assert_eq!(*s.session.project.boards[0], before);
    assert_eq!(s.session.undo.len(), 0);
}

#[test]
fn a_refused_amplitude_leaves_the_pattern_as_it_was() {
    let (mut s, id) = shell("26mm", Some("1mm"));
    no_bump_fits_one_step(&mut s, id);
    let before = (*s.session.project.boards[0]).clone();
    let b = base(&s, id);
    let to = b.amplitude_point(b.step);
    drag(&mut s, b.amplitude_at(), to);
    assert_eq!(*s.session.project.boards[0], before);
    assert_eq!(s.session.undo.len(), 0, "no undo for a refusal");
    assert!(s.messages.items.iter().any(|m| m.text.contains("Length Tuning Properties:")), "it says why");
}

#[test]
fn two_patterns_selected_show_no_handles() {
    let (mut s, first) = shell("22mm", Some("0.5mm"));
    for (name, x) in [("c", "0mm"), ("d", "20mm")] {
        s.session.run("pcb.place.pad", json!({"board": 0, "name": name, "at": [x, "10mm"], "size": ["0.25mm", "0.25mm"], "shape": "round", "net": "B"})).unwrap();
    }
    s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["0mm", "10mm"], ["20mm", "10mm"]], "width": "0.2mm", "net": "B"})).unwrap();
    let second = s.session.run("pcb.route.tune_length", json!({"board": 0, "net": "B", "target": "22mm", "amplitude": "0.5mm", "spacing": "0.4mm"})).unwrap()["tuned"][0]["patterns"][0].as_u64().unwrap();
    let b = base(&s, first);
    let m0 = s.session.project.boards[0].tuning(Id(first)).unwrap().lanes[0].members[0].0;
    let m1 = s.session.project.boards[0].tuning(Id(second)).unwrap().lanes[0].members[0].0;
    s.session.run("edit.select", json!({"items": [Sel::Board { board: 0, id: m0 }, Sel::Board { board: 0, id: m1 }]})).unwrap();
    assert!(!matches!(s.canvas_action(Some(b.start), TOL), Action::Corner));
    assert!(!matches!(s.canvas_action(Some(b.amplitude_at()), TOL), Action::Side(a, e) if (a, e) == (b.start, b.end)));
    s.drag_begin(b.start, TOL);
    assert!(s.tune.held.is_none());
    s.drag_end(b.start);
}

#[test]
fn a_slow_check_does_not_hold_up_the_drag_and_release_waits_for_it() {
    let (mut s, id) = shell("26mm", None);
    s.tune.wait.0 = std::time::Duration::ZERO;
    let was = base(&s, id);
    let step = s.session.project.boards[0].tuning(Id(id)).unwrap().settings.amplitude_step;
    let target = ((was.amplitude as f64 / step as f64).round() as i64 + 5) * step;
    let (from, to) = (was.amplitude_at(), was.amplitude_point(target));
    s.drag_begin(from, TOL);
    s.drag_preview(to);
    let h = s.tune.held.as_ref().unwrap();
    assert_eq!(h.shown(), Some(Change::Amplitude(target)), "the preview follows the pointer");
    let ctx = egui::Context::default();
    let began = std::time::Instant::now();
    while s.tune.held.as_ref().unwrap().unanswered && began.elapsed().as_secs() < 60 {
        s.tune_poll(&ctx);
        std::thread::yield_now();
    }
    assert_eq!(s.tune.held.as_ref().unwrap().good, Some(Change::Amplitude(target)), "the answer arrives with the pointer at rest");
    s.drag_preview(was.amplitude_point(target + step));
    s.drag_end(was.amplitude_point(target + step));
    assert_eq!(s.session.project.boards[0].tuning(Id(id)).unwrap().settings.amplitude, target + step);
    assert_eq!(s.session.undo.len(), 1);
}

#[test]
fn escape_during_a_slow_check_changes_nothing() {
    let (mut s, id) = shell("26mm", None);
    s.tune.wait.0 = std::time::Duration::ZERO;
    let before = s.session.project.clone();
    let was = base(&s, id);
    let step = s.session.project.boards[0].tuning(Id(id)).unwrap().settings.amplitude_step;
    let target = ((was.amplitude as f64 / step as f64).round() as i64 + 5) * step;
    s.drag_begin(was.amplitude_at(), TOL);
    s.drag_preview(was.amplitude_point(target));
    let (tell, answer) = std::sync::mpsc::channel();
    let mut h = s.tune.held.take().unwrap();
    (h.asked, h.unanswered, h.checking) = (Some(Change::Amplitude(target)), true, Some((Change::Amplitude(target), answer)));
    s.tune.held = Some(h);
    s.dispatch("app.cancel");
    drop(tell);
    assert!(s.tune.held.is_none() && s.drag.is_none());
    let ctx = egui::Context::default();
    s.tune_poll(&ctx);
    assert_eq!(s.session.project, before, "Esc leaves the pattern as it was");
    assert_eq!(s.session.undo.len(), 0, "Esc adds no undo step");
}

#[test]
fn a_slow_refusal_is_reported_and_changes_nothing() {
    let (mut s, id) = shell("26mm", Some("1mm"));
    s.tune.wait.0 = std::time::Duration::ZERO;
    no_bump_fits_one_step(&mut s, id);
    let before = s.session.project.clone();
    let b = base(&s, id);
    let to = b.amplitude_point(b.step);
    s.drag_begin(b.amplitude_at(), TOL);
    s.drag_preview(to);
    let ctx = egui::Context::default();
    let began = std::time::Instant::now();
    while s.tune.held.as_ref().is_some_and(|h| h.unanswered) && began.elapsed().as_secs() < 60 {
        s.tune_poll(&ctx);
        std::thread::yield_now();
    }
    let h = s.tune.held.as_ref().unwrap();
    assert!(!h.unanswered && h.refused.is_some(), "the refused change arrives after the pointer rests");
    assert_eq!(h.good, None, "a refused change never becomes the one shown");
    s.drag_end(to);
    assert_eq!(s.session.project, before, "a refused slow check leaves the pattern as it was");
    assert_eq!(s.session.undo.len(), 0, "no undo for a refusal");
    assert!(s.messages.items.iter().any(|m| m.text.contains("Length Tuning Properties:")), "it says why");
}

/// Make one step of the height handle lower than any bump can be, so a drag there is refused.
fn no_bump_fits_one_step(s: &mut Shell, id: u64) {
    s.session.run("pcb.tuning.set", json!({"board": 0, "id": id, "amplitude_step": "1um"})).unwrap();
    select(s, id);
    s.session.undo.clear();
}

/// A pair tuned to 24 mm, running left to right, its pattern selected.
fn pair_shell_selected() -> (Shell, u64) {
    let (mut s, _) = shell("22mm", Some("0.5mm"));
    let mut first = 0;
    for (net, y) in [("D+", "10mm"), ("D-", "9.6mm")] {
        for (name, x) in [("a", "0mm"), ("b", "20mm")] {
            s.session.run("pcb.place.pad", json!({"board": 0, "name": name, "at": [x, y], "size": ["0.25mm", "0.25mm"], "shape": "round", "net": net})).unwrap();
        }
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["0mm", y], ["20mm", y]], "width": "0.2mm", "net": net})).unwrap();
        if first == 0 {
            first = s.session.project.boards[0].items.last().unwrap().id.0;
        }
    }
    s.session.run("pcb.design.diff_pair.add", json!({"board": 0, "name": "D", "pos": "D+", "neg": "D-"})).ok();
    let id = s.session.run("pcb.route.tune_length", json!({"board": 0, "item": first, "pair": "D", "target": "24mm"})).unwrap()["tuned"][0]["patterns"][0].as_u64().unwrap();
    s.rebuild_docs();
    select(&mut s, id);
    s.session.undo.clear();
    (s, id)
}

fn ends(l: &coppercraft_model::tuning::Lane) -> (Point, Point) {
    (l.base.first().unwrap().a, l.base.last().unwrap().b)
}

/// The two ends of the run, and whether copper stands to its left and to its right.
fn shape_of(s: &Shell, id: u64) -> ((Point, Point), (bool, bool)) {
    let b: &pcb::Board = &s.session.project.boards[0];
    let t = b.tuning(Id(id)).unwrap();
    let mut sides = (false, false);
    for lane in &t.lanes {
        let (a, e) = ends(lane);
        for i in b.lane_items(lane) {
            let points = match &i.kind {
                pcb::Kind::Track { a, b, .. } => vec![*a, *b],
                pcb::Kind::Arc { arc, .. } => arc.flatten(1000),
                _ => vec![],
            };
            for p in points {
                let d = signed_distance(a, e, p);
                sides.0 |= d > 150_000.0;
                sides.1 |= d < -150_000.0;
            }
        }
    }
    (ends(&t.lanes[0]), sides)
}

fn height_drag_keeps_the_run(mut s: Shell, id: u64, style: &str, side: &str) {
    s.session.run("pcb.tuning.set", json!({"board": 0, "id": id, "style": style, "side": side, "keep_run": true})).unwrap_or_else(|e| panic!("{style} {side}: {e}"));
    select(&mut s, id);
    // A trombone has a least height, so it is raised before it is lowered.
    let factors = if style == "trombone" { [2.0, 0.6] } else { [0.6, 1.5] };
    for factor in factors {
        let (was, amplitude) = (shape_of(&s, id), base(&s, id).amplitude);
        let b = base(&s, id);
        let want = ((amplitude as f64 * factor / b.step as f64).round() as Coord) * b.step;
        drag(&mut s, b.amplitude_at(), b.amplitude_point(want));
        let now = shape_of(&s, id);
        assert_eq!(s.session.project.boards[0].tuning(Id(id)).unwrap().settings.amplitude, want, "{style} {side} x{factor}: {:?}", s.messages.items.last().map(|m| &m.text));
        assert!(now.0.0.distance(was.0.0) <= 2.0 && now.0.1.distance(was.0.1) <= 2.0, "{style} {side} x{factor}: the ends stay, {:?} became {:?}", was.0, now.0);
        assert_eq!(now.1, was.1, "{style} {side} x{factor}: the bumps stay on their side");
        select(&mut s, id);
    }
}

#[test]
fn the_height_handle_keeps_the_side_and_the_ends() {
    for style in ["accordion", "trombone", "sawtooth"] {
        for side in ["left", "right"] {
            let (s, id) = shell("24mm", Some("1mm"));
            height_drag_keeps_the_run(s, id, style, side);
            let (s, id) = pair_shell_selected();
            height_drag_keeps_the_run(s, id, style, side);
        }
    }
}

/// The panel's texts for the selected pattern.
fn panel(s: &mut Shell) -> Vec<String> {
    let ctx = egui::Context::default();
    super::super::tune_suggest::tests::properties_frame(&ctx, s, vec![]).into_iter().map(|t| t.0).collect()
}

/// The panel says what `pcb.tuning.list` says: the whole net's length against the target, and the
/// bumps' own length beside it.
fn panel_agrees(mut s: Shell, id: u64) {
    let list = s.session.run("pcb.tuning.list", json!({"board": 0, "id": id})).unwrap();
    let p = &list["patterns"][0];
    let text = |v: &serde_json::Value| super::super::panels::len_text(v.as_i64().unwrap(), s.units_mm);
    let (net, diff) = (text(&p["length"]), text(&p["difference"]));
    let own = p["nets"].as_array().unwrap().iter().filter_map(|n| n["pattern_length"].as_i64()).max().unwrap();
    assert!(p["length"].as_i64().unwrap() > own, "the net is longer than its bumps: {p}");
    let own = super::super::panels::len_text(own, s.units_mm);
    let seen = panel(&mut s);
    let after = |label: &str| seen.iter().skip_while(|t| *t != label).nth(1).cloned().unwrap_or_default();
    assert!(after("Length").ends_with(&net), "{net}: {seen:?}");
    assert_eq!(after("In Pattern"), own, "{seen:?}");
    assert!(after("Difference").ends_with(&diff), "{diff}: {seen:?}");
    for n in p["nets"].as_array().unwrap().iter().skip(1) {
        assert!(seen.iter().any(|t| t == "Partner") && seen.iter().any(|t| t.contains(n["net"].as_str().unwrap())), "{seen:?}");
    }
}

#[test]
fn the_panel_shows_the_whole_net_against_the_target() {
    let (s, id) = shell("26mm", None);
    panel_agrees(s, id);
    let (s, id) = pair_shell_selected();
    panel_agrees(s, id);
}

/// A net tuned to its MatchedLengths group.
#[test]
fn the_panel_shows_the_whole_net_of_a_matched_group() {
    let (mut s, _) = shell("22mm", Some("0.5mm"));
    for (net, y, x) in [("B", "10mm", "20mm"), ("C", "20mm", "26mm")] {
        for (name, at) in [("c", "0mm"), ("d", x)] {
            s.session.run("pcb.place.pad", json!({"board": 0, "name": name, "at": [at, y], "size": ["0.25mm", "0.25mm"], "shape": "round", "net": net})).unwrap();
        }
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["0mm", y], [x, y]], "width": "0.2mm", "net": net})).unwrap();
    }
    s.session.run("rules.set", json!({"name": "Group", "kind": "MatchedLengths", "scope1": "InNet('B') or InNet('C')", "values": {"TOLERANCE": "0.1mm"}})).unwrap();
    let id = s.session.run("pcb.route.tune_length", json!({"board": 0, "net": "B"})).unwrap()["tuned"][0]["patterns"][0].as_u64().unwrap();
    s.rebuild_docs();
    select(&mut s, id);
    panel_agrees(s, id);
}

/// Bumps that go to both sides stay so where one side has less room than the new height.
#[test]
fn a_taller_height_keeps_both_sides_where_one_has_less_room() {
    let (mut s, id) = shell("24mm", Some("1mm"));
    s.session.run("pcb.tuning.set", json!({"board": 0, "id": id, "single_side": false, "keep_run": true})).unwrap();
    for (name, x) in [("c", "1mm"), ("d", "19mm")] {
        s.session.run("pcb.place.pad", json!({"board": 0, "name": name, "at": [x, "-1.5mm"], "size": ["0.25mm", "0.25mm"], "shape": "round", "net": "B"})).unwrap();
    }
    s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["1mm", "-1.5mm"], ["19mm", "-1.5mm"]], "width": "0.2mm", "net": "B"})).unwrap();
    select(&mut s, id);
    s.session.undo.clear();
    let was = shape_of(&s, id);
    assert_eq!(was.1, (true, true), "the pattern starts with bumps on both sides");
    let b = base(&s, id);
    drag(&mut s, b.amplitude_at(), b.amplitude_point(2 * MM));
    assert!((s.session.project.boards[0].tuning(Id(id)).unwrap().settings.amplitude - 2 * MM).abs() <= b.step, "{:?}", s.messages.items.last().map(|m| &m.text));
    let now = shape_of(&s, id);
    assert!(now.0.0.distance(was.0.0) <= 2.0 && now.0.1.distance(was.0.1) <= 2.0, "{was:?} became {now:?}");
    assert_eq!(now.1, was.1);
}

#[test]
fn a_pending_slow_check_asks_for_the_frame_that_takes_its_answer() {
    let ctx = egui::Context::default();
    let (mut s, id) = shell_on(&ctx, "26mm", None);
    s.tune.wait.0 = std::time::Duration::ZERO;
    let was = base(&s, id);
    let step = s.session.project.boards[0].tuning(Id(id)).unwrap().settings.amplitude_step;
    let target = ((was.amplitude as f64 / step as f64).round() as i64 + 5) * step;
    let to = was.amplitude_point(target);
    s.drag_begin(was.amplitude_at(), TOL);
    let (tell, answer) = std::sync::mpsc::channel();
    let mut h = s.tune.held.take().unwrap();
    (h.asked, h.unanswered, h.checking) = (Some(Change::Amplitude(target)), true, Some((Change::Amplitude(target), answer)));
    s.tune.held = Some(h);
    for _ in 0..4 {
        let mut out = ctx.run_ui(egui::RawInput::default(), |_| {});
        out.textures_delta.clear();
    }
    let mut out = ctx.run_ui(egui::RawInput::default(), |_| {
        assert!(s.tune_move(to));
    });
    out.textures_delta.clear();
    let delay = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    assert_eq!(delay, std::time::Duration::ZERO, "the check waits with the pointer at rest, so the window must ask for another frame");
    drop(tell);
}

/// A pair's length is its longest net's, so that is the net named beside it, also when the
/// pattern's first lane is on the shorter one.
#[test]
fn a_pair_names_the_net_whose_length_it_shows() {
    let (mut s, id) = pair_shell_selected();
    // Copper added to D- after the tuning: it is now the longer net.
    s.session.run("pcb.place.pad", json!({"board": 0, "name": "c", "at": ["20mm", "7mm"], "size": ["0.25mm", "0.25mm"], "shape": "round", "net": "D-"})).unwrap();
    s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["20mm", "9.6mm"], ["20mm", "7mm"]], "width": "0.2mm", "net": "D-"})).unwrap();
    s.rebuild_docs();
    let b = &s.session.project.boards[0];
    let first = b.tuning(Id(id)).and_then(|t| b.lane_on(&t.lanes[0])).and_then(|l| l.0).unwrap();
    assert_eq!(b.net_name(first), Some("D+"), "the first lane is the shorter net's");
    let seen = panel(&mut s);
    let after = |label: &str| seen.iter().skip_while(|t| *t != label).nth(1).cloned().unwrap_or_default();
    assert!(after("Length").starts_with("D- "), "{seen:?}");
    assert!(after("Partner").starts_with("D+ "), "{seen:?}");
    let text = s.edit_text(id);
    let lines: Vec<_> = text.lines().collect();
    assert!(lines[0].starts_with("D- ") && lines[1].starts_with("D+ "), "{text}");
}

/// 20 mm of track with bumps on part of it, nothing selected.
fn midway() -> (Shell, u64) {
    let (mut s, id) = shell("24mm", Some("1mm"));
    s.session.run("pcb.tuning.delete", json!({"board": 0, "id": id})).unwrap();
    let id = s.session.run("pcb.route.tune_length", json!({"board": 0, "net": "A", "target": "22mm", "amplitude": "1mm", "spacing": "0.4mm"})).unwrap()["tuned"][0]["patterns"][0].as_u64().unwrap();
    s.rebuild_docs();
    s.session.run("edit.select", json!({"items": []})).unwrap();
    s.session.undo.clear();
    (s, id)
}

/// A point on the tallest leg of pattern `id`, and where its run starts.
fn on_a_bump(s: &Shell, id: u64) -> (Point, Coord) {
    let b = &s.session.project.boards[0];
    let t = b.tuning(Id(id)).unwrap();
    let top = b.lane_items(&t.lanes[0]).filter_map(|i| if let pcb::Kind::Track { a, b, .. } = i.kind { Some(pt((a.x + b.x) / 2, (a.y + b.y) / 2)) } else { None }).max_by_key(|p| p.y.abs()).unwrap();
    (top, t.lanes[0].base[0].a.x)
}

#[test]
fn a_drag_on_the_bumps_slides_them_along_their_track() {
    let (mut s, id) = midway();
    let (grab, from) = on_a_bump(&s, id);
    let was = s.session.project.boards[0].items.clone();
    // Sideways: nothing moves.
    drag(&mut s, grab, grab + pt(0, mm(3.0)));
    assert_eq!(s.session.project.boards[0].items, was);
    assert!(s.session.undo.is_empty());
    drag(&mut s, grab, grab + pt(mm(2.0), mm(3.0)));
    let b = &s.session.project.boards[0];
    assert!((b.tuning(Id(id)).expect("still a pattern").lanes[0].base[0].a.x - from - mm(2.0)).abs() < 10);
    assert!(b.items.iter().all(|i| !matches!(i.kind, pcb::Kind::Track { a, b, .. } if a.x != b.x && a.y != b.y)), "a track turned");
    s.session.run("edit.undo", json!({})).unwrap();
    assert_eq!(s.session.project.boards[0].items, was, "one step");
}
