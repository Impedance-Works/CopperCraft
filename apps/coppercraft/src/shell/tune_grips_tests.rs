//! Dragging the handles of a selected length tuning pattern.

use super::super::DocKind;
use super::*;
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
