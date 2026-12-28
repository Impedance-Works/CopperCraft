//! A pour that can never fill, as pours above it in the order cover all of it: striped on the
//! board, and a warning in Properties with Fix This.

use super::{Layer, Shell, jobs::Job, prop_rows as rows};
use crate::view::Xf;
use coppercraft_engine::commands::pour_manage::labels;
use coppercraft_model::{Id, Shared, geom::Point, pcb};
use egui::{Align2, Color32, FontId, Pos2, Rect, Shape, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::json;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const AMBER: Color32 = Color32::from_rgb(0xF0, 0xB0, 0x3F);
const BOX: Color32 = Color32::from_rgb(0x1C, 0x1F, 0x26);
/// Across the stripes: one is this wide, every so many points.
const STRIPE: (f32, f32) = (5.0, 16.0);

/// One pour that never fills.
#[derive(Clone)]
pub struct Mark {
    pub id: Id,
    layer: pcb::Layer,
    outline: Vec<Point>,
    /// Its net, or its name.
    name: String,
    /// The pours above it, in words.
    by: String,
    several: bool,
}

/// How long the pours stay as they are before they are looked at again, so a run of edits is
/// looked at once.
const SETTLE: Duration = Duration::from_millis(200);

/// What is known of the marks of one board.
struct Known {
    board: Shared<pcb::Board>,
    marks: Rc<Vec<Mark>>,
    /// Whether these are all the marks of `board`.
    all: bool,
    /// When its pours last changed, once they have.
    changed: Option<Instant>,
    /// When they were last asked for.
    asked: Instant,
}

/// The marks of the boards on screen. Working them out takes a while on a big board, so it is done
/// on a thread of its own, one board at a time, and only when a pour, the stack or a net changed:
/// neither the view nor another edit pays for them.
#[derive(Default)]
pub struct BlockedPours {
    known: Vec<Known>,
    job: Option<(Shared<pcb::Board>, Job<Vec<Mark>>)>,
}

/// The pours of `b`, each with its layer.
fn pours(b: &pcb::Board) -> impl Iterator<Item = (&pcb::Item, pcb::Layer)> {
    b.items.iter().filter_map(|i| if let pcb::Kind::Pour(p) = &i.kind { Some((&**i, p.layer)) } else { None })
}

/// Whether both boards have the very same layers and nets.
fn same_frame(a: &pcb::Board, b: &pcb::Board) -> bool {
    a.stack == b.stack && a.nets == b.nets
}

/// Whether both boards have the very same pours, layers and nets.
fn same_pours(a: &pcb::Board, b: &pcb::Board) -> bool {
    pours(a).map(|p| std::ptr::from_ref(p.0)).eq(pours(b).map(|p| std::ptr::from_ref(p.0))) && same_frame(a, b)
}

/// Whether the pours on `layer` are the very same on both boards: only those decide its marks.
fn same_on(a: &pcb::Board, b: &pcb::Board, layer: pcb::Layer) -> bool {
    let on = |b| pours(b).filter(move |p| p.1 == layer).map(|p| std::ptr::from_ref(p.0));
    on(a).eq(on(b))
}

impl Known {
    /// Follow the board to `b`. Of the marks, those a changed pour could have undone go.
    fn follow(&mut self, b: &Shared<pcb::Board>) {
        if Shared::same(&self.board, b) {
            return;
        }
        if !same_pours(&self.board, b) {
            let frame = same_frame(&self.board, b);
            let sure = self.marks.iter().filter(|m| frame && same_on(&self.board, b, m.layer)).cloned().collect();
            (self.marks, self.all, self.changed) = (Rc::new(sure), false, Some(Instant::now()));
        }
        self.board = b.clone();
    }
}

impl BlockedPours {
    /// The marks of `b` that are certain now. Never waits: the others follow when they are known.
    pub fn of(&mut self, b: &Shared<pcb::Board>, ctx: &egui::Context) -> Rc<Vec<Mark>> {
        let at = self.known.iter().position(|k| k.board.id == b.id).unwrap_or_else(|| {
            // Boards of a project closed since are let go.
            if self.known.len() >= 8 {
                self.known.remove(0);
            }
            self.known.push(Known { board: b.clone(), marks: Rc::default(), all: false, changed: None, asked: Instant::now() });
            self.known.len() - 1
        });
        self.known[at].asked = Instant::now();
        self.known[at].follow(b);
        self.take();
        let k = &self.known[at];
        if !k.all && self.job.is_none() {
            let wait = k.changed.map_or(Duration::ZERO, |t| SETTLE.saturating_sub(t.elapsed()));
            // The end of a drag repaints by itself.
            if wait > Duration::ZERO {
                ctx.request_repaint_after(wait);
            } else if !ctx.input(|i| i.pointer.any_down()) {
                let board = b.clone();
                self.job = Some((b.clone(), Job::start("Checking the pour order", ctx, move |_| marks(&board))));
            }
        }
        k.marks.clone()
    }

    /// The marks of `b` to draw while `held` is on screen in its place: the board as a drag would
    /// leave it. `b` stays the one that is followed, or Properties and the canvas would each undo
    /// what the other asked for, every frame. Marks on a layer whose pours the drag moves are left out.
    pub fn during(&mut self, b: &Shared<pcb::Board>, held: Option<&pcb::Board>, ctx: &egui::Context) -> Rc<Vec<Mark>> {
        let marks = self.of(b, ctx);
        match held {
            Some(h) if !marks.is_empty() && !same_pours(b, h) => Rc::new(marks.iter().filter(|m| same_frame(b, h) && same_on(b, h, m.layer)).cloned().collect()),
            _ => marks,
        }
    }

    /// Take the result of the job once it is over, unless the pours it looked at are not those of
    /// the board any more.
    fn take(&mut self) {
        let Some(done) = self.job.as_mut().and_then(|j| j.1.poll_done()) else { return };
        let Some((board, _)) = self.job.take() else { return };
        if let Some(k) = self.known.iter_mut().find(|k| k.board.id == board.id && same_pours(&k.board, &board)) {
            // A check that failed is not tried again on the same pours.
            (k.marks, k.all) = (Rc::new(done.unwrap_or_default()), true);
        }
    }

    /// Whether marks are still being worked out, for a picture that waits for them.
    pub(super) fn busy(&self) -> bool {
        // Nothing more is asked of a board no longer on screen.
        self.known.iter().any(|k| !k.all && k.asked.elapsed().as_secs() < 1)
    }

    /// The words of [`draw`] once more, over the tint of what is selected on board `b`.
    pub fn say_again(&self, p: &egui::Painter, xf: &Xf, b: &pcb::Board, layers: &[Layer]) {
        for m in self.known.iter().filter(|k| k.board.id == b.id).flat_map(|k| k.marks.iter()).filter(|m| m.shows(layers)) {
            say(p, m, Rect::from_points(&m.outline.iter().map(|q| xf.p(*q)).collect::<Vec<_>>()));
        }
    }
}

impl Mark {
    fn shows(&self, layers: &[Layer]) -> bool {
        layers.iter().any(|l| l.id == self.layer && l.visible)
    }
}

fn marks(b: &pcb::Board) -> Vec<Mark> {
    #[cfg(test)]
    tests::RUNS.with(|n| n.set(n.get() + 1));
    coppercraft_pour::blocked(b).into_iter().filter_map(|x| {
        let pcb::Kind::Pour(p) = &b.items.iter().find(|i| i.id == x.id)?.kind else { return None };
        Some(Mark { id: x.id, layer: p.layer, outline: p.outline.clone(), name: labels(b, &[x.id]), by: labels(b, &x.by), several: x.by.len() > 1 })
    }).collect()
}

/// Stripe each pour of `marks` whose layer shows, and say why where the words fit in it.
pub fn draw(p: &egui::Painter, xf: &Xf, marks: &[Mark], layers: &[Layer]) {
    let amber = crate::view::on_board(AMBER);
    for m in marks.iter().filter(|m| m.shows(layers)) {
        let mut ring: Vec<Pos2> = m.outline.iter().map(|q| xf.p(*q)).collect();
        let Some(&first) = ring.first() else { continue };
        let bounds = Rect::from_points(&ring);
        let seen = bounds.intersect(p.clip_rect());
        if !seen.is_positive() {
            continue;
        }
        ring.push(first);
        let stripe = Stroke::new(STRIPE.0, amber.gamma_multiply(0.6));
        p.extend(stripes(&ring, seen).into_iter().map(|s| Shape::line_segment(s, stripe)));
        p.extend(crate::view::dashes(p.clip_rect(), &ring, Stroke::new(2.5, amber), 9.0, 6.0));
        say(p, m, bounds);
    }
}

/// The 45 degree lines across the closed `ring`, at `seen` of it. They start from the ring's first
/// point, so they stay put on the board while it is panned.
fn stripes(ring: &[Pos2], seen: Rect) -> Vec<[Pos2; 2]> {
    let step = STRIPE.1 * std::f32::consts::SQRT_2;
    let from = ring[0].x + ring[0].y;
    let (lo, hi) = (seen.min.x + seen.min.y, seen.max.x + seen.max.y);
    let mut out = vec![];
    for k in ((lo - from) / step).ceil() as i32..=((hi - from) / step).floor() as i32 {
        // Half a point off the corners, so a line never runs through one.
        let u = from + k as f32 * step + 0.37;
        let mut xs: Vec<f32> = ring.windows(2).filter_map(|e| {
            let (a, b) = (e[0].x + e[0].y - u, e[1].x + e[1].y - u);
            ((a > 0.0) != (b > 0.0)).then(|| e[0].x + (e[1].x - e[0].x) * a / (a - b))
        }).collect();
        xs.sort_by(f32::total_cmp);
        let (left, right) = (seen.min.x.max(u - seen.max.y), seen.max.x.min(u - seen.min.y));
        out.extend(xs.chunks_exact(2).map(|x| (x[0].max(left), x[1].min(right))).filter(|x| x.1 > x.0).map(|(a, b)| [pos2(a, u - a), pos2(b, u - b)]));
    }
    out
}

fn say(p: &egui::Painter, m: &Mark, bounds: Rect) {
    let line = |text: String, size, c| p.layout_no_wrap(text, FontId::proportional(size), c);
    let head = p.layout_no_wrap(format!("{} will never pour", m.name), super::eco::view::bold_font(p.ctx(), 14.0), Color32::WHITE);
    let why = line(format!("{} above it {} all of it", m.by, if m.several { "cover" } else { "covers" }), 13.0, Color32::from_rgb(0xC9, 0xCC, 0xD4));
    let size = vec2(head.size().x.max(why.size().x) + 28.0, head.size().y + why.size().y + 22.0);
    if size.x > bounds.width() || size.y > bounds.height() {
        return;
    }
    let r = Rect::from_center_size(bounds.center(), size);
    p.rect(r, 6.0, BOX, Stroke::new(1.0, AMBER), StrokeKind::Inside);
    let y = r.top() + 9.0;
    p.galley(Align2::CENTER_TOP.anchor_size(pos2(r.center().x, y), head.size()).min, head.clone(), Color32::WHITE);
    p.galley(Align2::CENTER_TOP.anchor_size(pos2(r.center().x, y + head.size().y + 4.0), why.size()).min, why.clone(), Color32::WHITE);
}

/// What Properties says of a pour that never fills.
pub struct Warning {
    pub board: usize,
    pub id: u64,
    pub why: String,
}

impl Shell {
    /// The warning for pour `id`, when it can never fill.
    pub(super) fn blocked_warning(&mut self, board: usize, id: u64) -> Option<Warning> {
        let marks = self.blocked.of(self.session.project.boards.get(board)?, self.jobs.ctx());
        let m = marks.iter().find(|m| m.id.0 == id)?;
        let why = if m.several { format!("It is covered by {}, which are higher in the pour order.", m.by) } else { format!("It is enclosed by {}, which is higher in the pour order.", m.by) };
        Some(Warning { board, id, why })
    }

    /// The warning under the header of Properties, with its fix.
    pub(super) fn blocked_band(&mut self, ui: &mut Ui, w: &Warning) {
        rows::warning(ui, AMBER, "This pour will never pour", &w.why, |ui| {
            if rows::filled(ui, "Fix This", "Pour it before the pours that cover it. Nothing is repoured until you ask", AMBER, BOX) {
                self.engine_start("pcb.pour.unblock", json!({"board": w.board, "id": w.id}));
            }
            if rows::button_in(ui, "Pour Manager", 14.0, 32.0).on_hover_text("Tools > Polygon Pours > Polygon Manager: every pour in its order").clicked() {
                self.areas.manager = true;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::jobs::Job;
    use super::super::popout::fake;
    use super::super::{DocKind, Shell};
    use super::Mark;
    use coppercraft_engine::Sel;
    use coppercraft_model::Shared;
    use egui::{Pos2, Rect, pos2, vec2};
    use serde_json::json;
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    thread_local! {
        /// How often this thread worked marks out.
        pub(super) static RUNS: Cell<usize> = const { Cell::new(0) };
    }

    /// What is known of the marks now, as one frame asks for them.
    fn ask(ctx: &egui::Context, s: &mut Shell) -> Rc<Vec<Mark>> {
        s.blocked.of(&s.session.project.boards[0], ctx)
    }

    /// The marks once they are all known.
    fn settled(ctx: &egui::Context, s: &mut Shell) -> Rc<Vec<Mark>> {
        let start = Instant::now();
        loop {
            let marks = ask(ctx, s);
            if !s.blocked.busy() {
                return marks;
            }
            assert!(start.elapsed().as_secs() < 60, "the marks never came");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn ids(marks: &[Mark]) -> Vec<u64> {
        marks.iter().map(|m| m.id.0).collect()
    }

    /// GND and VIN side by side and +3V3 across both, below them in the order. The +3V3 pour is selected.
    fn covered(ctx: &egui::Context) -> (Shell, [u64; 2], u64) {
        let mut s = Shell::new(ctx, None);
        let mut run = |id: &str, v| s.session.run(id, v).unwrap();
        run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["40mm", "30mm"]}));
        let mut pour = |net: &str, x: [u32; 2], y: [u32; 2]| run("pcb.pour.add", json!({"board": 0, "layer": 0, "net": net, "points": ([(0, 0), (1, 0), (1, 1), (0, 1)].map(|(i, j)| [format!("{}mm", x[i]), format!("{}mm", y[j])])), "settings": {"remove_islands": false}}))["id"].as_u64().unwrap();
        let (g, v) = ([pour("GND", [1, 15], [1, 29]), pour("VIN", [15, 29], [1, 29])], pour("+3V3", [10, 20], [10, 20]));
        run("pcb.pour.reorder", json!({"board": 0, "ids": [g[0], g[1], v]}));
        run("edit.select", json!({"items": [Sel::Board { board: 0, id: v }]}));
        s.rebuild_docs();
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).unwrap();
        (s, g, v)
    }

    fn panel(ctx: &egui::Context, s: &mut Shell, events: Vec<egui::Event>) -> Vec<(String, Rect)> {
        let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(360.0, 900.0)));
        let mut out = ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| {
            s.view_props(ui);
        });
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|x| if let egui::Shape::Text(t) = &x.shape { Some((t.galley.job.text.clone(), t.visual_bounding_rect())) } else { None }).collect()
    }

    #[test]
    fn properties_warns_of_a_pour_that_never_fills_and_fixes_it_in_one_step() {
        let ctx = egui::Context::default();
        let (mut s, g, v) = covered(&ctx);
        s.jobs.wait_not_at_all();
        let order = |s: &Shell| coppercraft_pour::pour_ids(&s.session.project.boards[0]).iter().map(|i| i.0).collect::<Vec<_>>();
        panel(&ctx, &mut s, vec![]);
        settled(&ctx, &mut s);
        let seen = panel(&ctx, &mut s, vec![]);
        let at = |t: &str| seen.iter().find(|x| x.0 == t).unwrap_or_else(|| panic!("no {t} in {seen:?}")).1;
        at("It is covered by GND and VIN, which are higher in the pour order.");
        assert_eq!(s.prop("order").as_deref(), Some("3 of 3"));
        let fills = coppercraft_pour::fills_poured();
        for events in fake::click(at("Fix This").center()) {
            panel(&ctx, &mut s, events);
        }
        let start = std::time::Instant::now();
        while s.job_running() && start.elapsed().as_secs() < 60 {
            s.jobs_frame(&ctx);
        }
        assert_eq!((order(&s), coppercraft_pour::fills_poured()), (vec![g[0], v, g[1]], fills), "{:?}", s.messages.last());
        assert!(!panel(&ctx, &mut s, vec![]).iter().any(|t| t.0 == "Fix This"));
        assert_eq!(s.prop("order").as_deref(), Some("2 of 3"));
        s.dispatch("edit.undo");
        assert_eq!(order(&s), [g[0], g[1], v]);
        // One of the same outline: the new pour covers the old one alone.
        let over = s.session.run("pcb.pour.add", json!({"board": 0, "layer": 0, "net": "SIG", "points": [["10mm", "10mm"], ["20mm", "10mm"], ["20mm", "20mm"], ["10mm", "20mm"]], "settings": {"remove_islands": false}})).unwrap()["id"].as_u64().unwrap();
        s.session.run("pcb.pour.reorder", json!({"board": 0, "ids": [over, v, g[0], g[1]]})).unwrap();
        panel(&ctx, &mut s, vec![]);
        settled(&ctx, &mut s);
        let seen = panel(&ctx, &mut s, vec![]);
        assert!(seen.iter().any(|t| t.0 == "It is enclosed by SIG, which is higher in the pour order."), "{seen:?}");
    }

    #[test]
    fn the_order_row_moves_the_pour() {
        let ctx = egui::Context::default();
        let (mut s, g, v) = covered(&ctx);
        s.set_prop("order", json!(0));
        assert_eq!(coppercraft_pour::pour_ids(&s.session.project.boards[0]).iter().map(|i| i.0).collect::<Vec<_>>(), [v, g[0], g[1]]);
    }

    #[test]
    fn an_edit_that_leaves_the_pours_alone_costs_nothing() {
        let ctx = egui::Context::default();
        let (mut s, ..) = covered(&ctx);
        let first = settled(&ctx, &mut s);
        assert_eq!(first.len(), 1);
        s.session.run("pcb.place.via", json!({"board": 0, "at": ["35mm", "25mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "GND"})).unwrap();
        assert!(!Shared::same(&s.blocked.known[0].board, &s.session.project.boards[0]));
        assert!(Rc::ptr_eq(&first, &ask(&ctx, &mut s)) && !s.blocked.busy());
    }

    #[test]
    fn opening_and_editing_never_work_the_marks_out_on_the_windows_thread() {
        let ctx = egui::Context::default();
        let (mut s, g, v) = covered(&ctx);
        assert_eq!(ask(&ctx, &mut s).len(), 0, "a board just opened waits for nothing");
        assert_eq!(ids(&settled(&ctx, &mut s)), [v]);
        s.session.run("pcb.pour.reorder", json!({"board": 0, "ids": [v, g[0], g[1]]})).unwrap();
        assert_eq!(ask(&ctx, &mut s).len(), 0, "the mark is no longer certain");
        assert!(s.blocked.job.is_none(), "it waits for the edits to end");
        assert_eq!(settled(&ctx, &mut s).len(), 0);
        s.dispatch("edit.undo");
        assert_eq!(ids(&settled(&ctx, &mut s)), [v]);
        panel(&ctx, &mut s, vec![]);
        assert_eq!(RUNS.with(Cell::get), 0);
    }

    #[test]
    fn a_result_for_older_pours_is_dropped() {
        let ctx = egui::Context::default();
        let (mut s, g, v) = covered(&ctx);
        let marks = settled(&ctx, &mut s);
        let (worker, job) = Job::pair("Checking the pour order", &ctx);
        s.blocked.job = Some((s.session.project.boards[0].clone(), job));
        s.session.run("pcb.pour.reorder", json!({"board": 0, "ids": [v, g[0], g[1]]})).unwrap();
        ask(&ctx, &mut s);
        std::thread::sleep(super::SETTLE);
        ask(&ctx, &mut s);
        assert!(s.blocked.job.as_ref().is_some_and(|j| !Shared::same(&j.0, &s.session.project.boards[0])), "one at a time");
        worker.finish(marks.to_vec());
        assert_eq!(ask(&ctx, &mut s).len(), 0);
        assert_eq!(settled(&ctx, &mut s).len(), 0);
    }

    #[test]
    fn nothing_starts_while_the_pointer_is_down() {
        let ctx = egui::Context::default();
        let (mut s, ..) = covered(&ctx);
        let press = |pressed| egui::Event::PointerButton { pos: pos2(5.0, 5.0), button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let mut frame = |events| {
            ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| drop(ask(ui.ctx(), &mut s))).textures_delta.clear();
            s.blocked.job.is_some()
        };
        assert!(!frame(vec![egui::Event::PointerMoved(pos2(5.0, 5.0)), press(true)]) && !frame(vec![]));
        assert!(frame(vec![press(false)]));
    }

    /// Canvas and Properties, as one frame of the window runs them.
    fn frame(ctx: &egui::Context, s: &mut Shell) {
        let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0)));
        ctx.run_ui(egui::RawInput { screen_rect, ..Default::default() }, |ui| {
            s.view_props(ui);
            s.canvas(ui, false);
        }).textures_delta.clear();
    }

    #[test]
    fn a_drag_never_has_the_pours_looked_at_again() {
        let ctx = egui::Context::default();
        let (mut s, _, v) = covered(&ctx);
        let via = s.session.run("pcb.place.via", json!({"board": 0, "at": ["35mm", "25mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "GND"})).unwrap()["id"].as_u64().unwrap();
        let first = settled(&ctx, &mut s);
        let at = coppercraft_model::geom::pt(35_000_000, 25_000_000);
        s.drag_begin(at, 50_000);
        assert_eq!(s.session.selection, [Sel::Board { board: 0, id: via }]);
        for step in 1..5 {
            s.drag_preview(at + coppercraft_model::geom::pt(step * 1_000_000, 0));
            assert!(s.drag_view.is_some());
            frame(&ctx, &mut s);
            assert!(!s.blocked.busy() && s.blocked.job.is_none(), "step {step}");
        }
        assert!(Rc::ptr_eq(&first, &ask(&ctx, &mut s)));
        // A pour that is dragged itself loses its mark until it is dropped.
        (s.drag, s.drag_view) = (None, None);
        s.session.run("edit.select", json!({"items": [Sel::Board { board: 0, id: v }]})).unwrap();
        s.drag = Some(at);
        s.drag_preview(at + coppercraft_model::geom::pt(1_000_000, 0));
        for _ in 0..3 {
            frame(&ctx, &mut s);
            assert!(!s.blocked.busy());
        }
        let held = s.drag_view.as_ref().unwrap().1.boards[0].clone();
        assert_eq!(s.blocked.during(&s.session.project.boards[0], Some(&held), &ctx).len(), 0);
        assert_eq!(ids(&ask(&ctx, &mut s)), [v]);
    }

    #[test]
    fn a_change_on_another_layer_leaves_the_marks() {
        let ctx = egui::Context::default();
        let (mut s, _, v) = covered(&ctx);
        let add = |s: &mut Shell, layer: u32| s.session.run("pcb.pour.add", json!({"board": 0, "layer": layer, "net": "GND", "points": [["2mm", "2mm"], ["5mm", "2mm"], ["5mm", "5mm"]]})).unwrap()["id"].as_u64().unwrap();
        let bottom = add(&mut s, 1);
        settled(&ctx, &mut s);
        s.session.run("edit.select", json!({"items": [Sel::Board { board: 0, id: bottom }]})).unwrap();
        s.dispatch("edit.delete");
        assert_eq!(ids(&ask(&ctx, &mut s)), [v]);
        assert!(!s.blocked.known[0].all, "the bottom layer is still looked at");
        add(&mut s, 0);
        assert_eq!(ask(&ctx, &mut s).len(), 0);
        assert_eq!(ids(&settled(&ctx, &mut s)), [v]);
    }

    #[test]
    fn stripes_stay_inside_the_pour() {
        // An L: nothing in its notch.
        let ring = [(0.0, 0.0), (100.0, 0.0), (100.0, 40.0), (40.0, 40.0), (40.0, 100.0), (0.0, 100.0), (0.0, 0.0)].map(|(x, y)| pos2(x, y));
        let all = super::stripes(&ring, Rect::from_min_max(Pos2::ZERO, pos2(100.0, 100.0)));
        assert!(all.len() > 5);
        for [a, b] in all {
            let m = a + (b - a) / 2.0;
            assert!(((a.x - b.x) + (a.y - b.y)).abs() < 0.01 && !(m.x > 40.1 && m.y > 40.1), "{a:?} {b:?}");
        }
    }
}
