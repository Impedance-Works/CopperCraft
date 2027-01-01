//! What the electrical check finds, marked on the sheet while you edit: a ring at a pin, a wavy line
//! under a name or a part, a band along a wire that joins what it should not. The check runs off the
//! window's thread after each edit; the old marks stay until it is done. Pointing at a mark opens a
//! card that says what is wrong and how to fix it.

use super::jobs::Job;
use super::project_options::{Show, level_square};
use super::{Shell, checks, dialog, view};
use coppercraft_connect::Netlist;
use coppercraft_connect::erc_options::{self, Level, slot_named};
use coppercraft_engine::{Sel, Session};
use coppercraft_model::geom::{Point, Rect as Box2, distance_to_segment};
use coppercraft_model::{Id, Project, sch};
use egui::{Color32, Pos2, Rect, Stroke, pos2, vec2};
use serde_json::{Value, json};
use std::collections::HashMap;

/// How long the pointer rests on a mark before its card opens, in seconds.
const REST: f64 = 0.25;
/// A card says this many findings in full, then how many more there are.
const SAID: usize = 3;

/// One finding, as its card says it.
#[derive(Debug, Clone, PartialEq)]
struct Found {
    kind: String,
    level: Level,
    title: String,
    /// How to fix it, still with command ids in it.
    fix: String,
    /// The row and column of the connection matrix that gave the level.
    types: Option<(usize, usize)>,
    /// Where a No ERC marker waives it.
    waive: Option<(Id, Point)>,
}

#[derive(Debug, Clone, PartialEq)]
enum Shape {
    /// A ring at a pin end, an entry or a spot on a wire.
    Ring(Point),
    /// A wavy line under a box, or down its right side for a name that reads upwards.
    Under(Box2, bool),
    /// A whole wire, with rings where it touches what it should not.
    Wire(Vec<Point>, Vec<Point>),
}

#[derive(Debug)]
struct Mark {
    sheet: Id,
    shape: Shape,
    /// The highest level of what was found here.
    level: Level,
    items: Vec<u64>,
    /// Places in [`Checked::found`].
    found: Vec<usize>,
}

/// One run of the check.
#[derive(Debug, Default)]
struct Checked {
    found: Vec<Found>,
    marks: Vec<Mark>,
    /// The nets of the same design, for the boxes on net labels that touch nothing.
    nets: Option<Netlist>,
}

/// The mark the pointer is on, and its card once it is open.
struct Card {
    mark: usize,
    /// When the pointer came to the mark; never, after a press on it.
    since: f64,
    /// The fixes with menu names in them, worked out when the card opens.
    fixes: Vec<String>,
    rect: Option<Rect>,
}

/// The edits, generation and replacement of the project a check saw.
type Seen = (u64, u64, u64);

#[derive(Default)]
pub struct State {
    now: Checked,
    seen: Option<Seen>,
    job: Option<(Seen, Job<Checked>)>,
    card: Option<Card>,
}

impl State {
    /// Whether a check is running.
    pub(super) fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// The library changed, which the check reads too.
    pub(super) fn stale(&mut self) {
        self.seen = None;
    }
}

fn seen(s: &Session) -> Seen {
    (s.edits, s.project_generation(), s.project_replacement())
}

/// The check, and where its findings are drawn.
fn check(mut session: Session) -> Checked {
    let project = session.project.clone();
    std::thread::scope(|s| {
        let nets = s.spawn(|| coppercraft_connect::netlist(&project));
        let mut out = session.run("sch.erc", json!({})).map_or_else(|_| Checked::default(), |v| marks(&project, &v));
        out.nets = nets.join().ok();
        out
    })
}

pub(super) fn capital(text: &str) -> String {
    let mut c = text.chars();
    c.next().map_or_else(String::new, |first| first.to_uppercase().chain(c).collect())
}

/// Where each finding of `erc` is drawn: at every object it names, together when they are at one place.
fn marks(project: &Project, erc: &Value) -> Checked {
    let mut out = Checked::default();
    let mut placed: HashMap<(Id, i64, i64, i64), Vec<usize>> = HashMap::new();
    for v in erc["violations"].as_array().into_iter().flatten() {
        let text = |key: &str| v[key].as_str().unwrap_or_default();
        let level = Level::parse(text("severity")).unwrap_or(Level::Warning);
        let types = v["types"][0].as_str().and_then(slot_named).zip(v["types"][1].as_str().and_then(slot_named));
        let n = out.found.len();
        out.found.push(Found { kind: text("kind").into(), level, title: capital(text("message")), fix: capital(text("fix")), types, waive: checks::waivable(v).and_then(|_| checks::erc_target(project, v)) });
        for (sheet, id, shape) in shapes(project, v) {
            let (a, b) = match &shape {
                Shape::Ring(at) => (*at, Point::default()),
                Shape::Under(r, _) => (r.min, r.max),
                Shape::Wire(points, _) => (points[0], points[points.len() - 1]),
            };
            let here = placed.entry((sheet, a.x, a.y, b.x ^ b.y)).or_default();
            match here.iter().find(|&&m| out.marks[m].shape == shape) {
                Some(&m) => {
                    let mark = &mut out.marks[m];
                    mark.level = mark.level.max(level);
                    mark.items.extend(id);
                    let same = |f: &usize| out.found[*f].title == out.found[n].title && out.found[*f].kind == out.found[n].kind;
                    if !mark.found.iter().any(same) {
                        mark.found.push(n);
                    }
                }
                None => {
                    here.push(out.marks.len());
                    out.marks.push(Mark { sheet, shape, level, items: id.into_iter().collect(), found: vec![n] });
                }
            }
        }
    }
    // The worst is said first.
    for m in &mut out.marks {
        m.found.sort_by_key(|&f| std::cmp::Reverse(out.found[f].level));
    }
    out
}

/// The shapes of one finding, with their sheets and the objects they belong to.
fn shapes(project: &Project, v: &Value) -> Vec<(Id, Option<u64>, Shape)> {
    let kind = v["kind"].as_str().unwrap_or_default();
    let at = v["at"]["x"].as_i64().zip(v["at"]["y"].as_i64()).map(|(x, y)| Point { x, y });
    let items: Vec<(&sch::Sheet, &sch::Item, Option<&str>)> = v["items"].as_array().into_iter().flatten().filter_map(|r| {
        let sheet: &sch::Sheet = project.sheets.get(r["sheet"].as_u64()? as usize)?;
        Some((sheet, &**sheet.items.iter().find(|i| Some(i.id.0) == r["id"].as_u64())?, r["pin"].as_str()))
    }).collect();
    let end = |&(_, item, pin): &(&sch::Sheet, &sch::Item, Option<&str>)| if let sch::Kind::Component(c) = &item.kind { checks::pin_end(c, pin?) } else { None };
    // About a whole sheet: the object it names is only there to say which one.
    if at.is_none() && erc_options::kind(kind).is_some_and(|k| k.group == "Documents") {
        return vec![];
    }
    // Two drawings at one spot: marked there, not around each of them.
    if let (Some(at), Some((sheet, item, _)), true) = (at, items.first(), kind.starts_with("overlapping_")) {
        return vec![(sheet.id, Some(item.id.0), Shape::Under(Box2::new(at, at), false))];
    }
    if let ("wire_over_pin" | "wire_through_pin", Some((sheet, item, _))) = (kind, items.first())
        && let sch::Kind::Wire { points, .. } = &item.kind
    {
        return vec![(sheet.id, Some(item.id.0), Shape::Wire(points.clone(), items.iter().filter_map(end).collect()))];
    }
    // With several wires no one of them is what joins the names: the spot where they meet is marked.
    let one_wire = items.iter().filter(|x| matches!(x.1.kind, sch::Kind::Wire { .. })).count() == 1;
    items.iter().map(|x @ (sheet, item, _)| {
        let bounds = view::sheet_item_box(item);
        let shape = match &item.kind {
            sch::Kind::Component(_) if end(x).is_some() => Shape::Ring(end(x).unwrap_or_default()),
            sch::Kind::Wire { points, .. } if kind == "net_short" && one_wire => Shape::Wire(points.clone(), vec![points[0], points[points.len() - 1]]),
            sch::Kind::Wire { points, .. } | sch::Kind::Bus { points, .. } | sch::Kind::SignalHarness { points, .. } => {
                let on = |p: &Point| points.windows(2).any(|w| distance_to_segment(*p, w[0], w[1]) < 1000.0);
                Shape::Ring(at.filter(on).unwrap_or(points[0]))
            }
            sch::Kind::BusEntry { a, .. } => Shape::Ring(at.unwrap_or(*a)),
            // One entry of it, when the finding is on its edge.
            sch::Kind::SheetSymbol(_) | sch::Kind::HarnessConnector(_) if at.is_some_and(|p| on_edge(&bounds, p)) => Shape::Ring(at.unwrap_or_default()),
            sch::Kind::NetLabel(_) => Shape::Under(bounds, bounds.max.y - bounds.min.y > bounds.max.x - bounds.min.x),
            _ => Shape::Under(bounds, false),
        };
        (sheet.id, Some(item.id.0), shape)
    }).collect()
}

/// Whether `p` is on the edge of `r`, away from its corners.
fn on_edge(r: &Box2, p: Point) -> bool {
    let (x, y) = (p.x == r.min.x || p.x == r.max.x, p.y == r.min.y || p.y == r.max.y);
    r.contains(p) && x != y
}

/// The ink of a mark: a darker yellow than the level's square, to be seen on a white sheet.
fn ink(level: Level) -> Color32 {
    match level {
        Level::Warning => Color32::from_rgb(0xC9, 0x9A, 0x00),
        l => super::project_options::level_colour(l),
    }
}

/// How large marks are drawn: with the sheet, but never too small to see.
fn size(xf: &view::Xf) -> f32 {
    (xf.zoom / 0.4).clamp(0.6, 1.6)
}

/// The wavy line of a mark, from one end to the other, clear of the box of a selected text.
fn wave(xf: &view::Xf, r: &Box2, upright: bool) -> (Pos2, Pos2) {
    let (k, lo, hi) = (size(xf), xf.p(r.min), xf.p(r.max));
    let off = (7.0 * k).max(6.0);
    // On the screen, min is bottom left.
    if upright {
        let x = hi.x + off;
        return (pos2(x, hi.y), pos2(x, lo.y));
    }
    let y = lo.y + off;
    if hi.x - lo.x < 12.0 * k { (pos2((lo.x + hi.x) / 2.0 - 12.0 * k, y), pos2((lo.x + hi.x) / 2.0 + 12.0 * k, y)) } else { (pos2(lo.x, y), pos2(hi.x, y)) }
}

fn draw_wave(p: &egui::Painter, (a, b): (Pos2, Pos2), k: f32, colour: Color32) {
    let along = (b - a).normalized();
    let (step, up) = (4.0 * k, 2.2 * k * vec2(-along.y, along.x));
    // Only the part on the screen is worth points.
    let clip = p.clip_rect().expand(2.0 * step);
    let steps = ((b - a).length() / step).round().max(2.0) as usize;
    let (from, to) = if along.x.abs() > 0.5 { ((clip.left() - a.x) / step, (clip.right() - a.x) / step) } else { ((clip.top() - a.y) / step, (clip.bottom() - a.y) / step) };
    let shown = (from.max(0.0) as usize)..=(to.max(0.0) as usize).min(steps);
    p.line(shown.map(|i| a + i as f32 * step * along + if i % 2 == 0 { -up } else { up }).collect(), Stroke::new(1.6 * k.max(0.8), colour));
}

impl Mark {
    /// The box of what is drawn, on the screen.
    fn bounds(&self, xf: &view::Xf) -> Rect {
        let k = size(xf);
        match &self.shape {
            Shape::Ring(at) => Rect::from_min_max(xf.p(*at) - vec2(5.0, 5.0) * k, xf.p(*at) + vec2(26.0, 10.0) * k),
            Shape::Under(r, upright) => {
                let (a, b) = wave(xf, r, *upright);
                Rect::from_two_pos(a, b).expand(4.0 * k)
            }
            Shape::Wire(points, _) => Rect::from_points(&points.iter().map(|q| xf.p(*q)).collect::<Vec<_>>()).expand(12.0 * k),
        }
    }

    fn hit(&self, xf: &view::Xf, q: Pos2) -> bool {
        self.bounds(xf).expand(3.0).contains(q) && match &self.shape {
            Shape::Wire(points, _) => {
                let q = xf.world(q);
                points.windows(2).any(|w| xf.len(distance_to_segment(q, w[0], w[1]) as i64) < 9.0)
            }
            _ => true,
        }
    }

    fn draw(&self, p: &egui::Painter, xf: &view::Xf) {
        let (k, colour) = (size(xf), ink(self.level));
        let line = Stroke::new(1.8 * k.max(0.8), colour);
        match &self.shape {
            Shape::Ring(at) => {
                let at = xf.p(*at);
                p.circle_stroke(at, 4.2 * k, line);
                draw_wave(p, (at + vec2(1.0, 6.0) * k, at + vec2(25.0, 6.0) * k), k, colour);
            }
            Shape::Under(r, upright) => draw_wave(p, wave(xf, r, *upright), k, colour),
            Shape::Wire(points, rings) => {
                let line_of = |s: Stroke| p.line(points.iter().map(|q| xf.p(*q)).collect(), s);
                line_of(Stroke::new(9.0 * k, colour.gamma_multiply(0.3)));
                line_of(line);
                // Round the junction dot, which is drawn where wires join.
                for at in rings {
                    p.circle_stroke(xf.p(*at), 11.0 * k, line);
                }
            }
        }
    }
}

/// What a card's buttons ask for.
enum Ask {
    Waive(usize),
    Report(usize),
}

impl Shell {
    /// Take the marks and nets of a check that has finished.
    pub(super) fn sheet_marks_poll(&mut self) {
        let now = seen(&self.session);
        let m = &mut self.sheet_marks;
        let Some((seen, job)) = &mut m.job else { return };
        let Some(result) = job.poll_done() else { return };
        m.seen = Some(*seen);
        m.job = None;
        // A check that fell over leaves no marks: they would be about a design that is gone.
        (m.now, m.card) = (result.unwrap_or_default(), None);
        if let Some(nets) = m.now.nets.take().filter(|_| m.seen == Some(now)) {
            self.cross.netlist = Some((now.0, nets));
        }
    }

    /// Start a check when the design has changed since the last one. One runs at a time.
    fn sheet_marks_check(&mut self, ctx: &egui::Context) {
        let now = seen(&self.session);
        if self.sheet_marks.busy() || self.sheet_marks.seen == Some(now) || self.drag_view.is_some() || self.job_running() {
            return;
        }
        let session = self.session.clone();
        self.sheet_marks.job = Some((now, Job::start("Checking the schematic", ctx, move |_| check(session))));
    }

    /// The marks of sheet `si`. `pointer` is where the pointer is over the sheet being worked in, and
    /// `None` for a sheet that is only looked at, which has no cards.
    pub(super) fn sheet_marks_draw(&mut self, p: &egui::Painter, xf: &view::Xf, si: usize, pointer: Option<Option<Pos2>>) {
        self.sheet_marks_check(p.ctx());
        let Some(sheet) = self.session.project.sheets.get(si).map(|s| s.id) else { return };
        // What is being dragged leaves its marks behind.
        let moving: Vec<u64> = self.drag_view.iter().flat_map(|_| &self.session.selection).filter_map(|s| if let Sel::Sheet { id, .. } = *s { Some(id) } else { None }).collect();
        let screen = p.clip_rect();
        let mut hit = None;
        for (i, m) in self.sheet_marks.now.marks.iter().enumerate() {
            if m.sheet != sheet || !m.bounds(xf).intersects(screen) || m.items.iter().any(|id| moving.contains(id)) {
                continue;
            }
            m.draw(p, xf);
            if pointer.flatten().is_some_and(|q| m.hit(xf, q)) {
                hit = Some(i);
            }
        }
        if let Some(pointer) = pointer {
            self.sheet_marks_card(p, xf, sheet, pointer, hit);
        }
    }

    /// Open, keep or close the card, and do what its buttons say.
    fn sheet_marks_card(&mut self, p: &egui::Painter, xf: &view::Xf, sheet: Id, pointer: Option<Pos2>, hit: Option<usize>) {
        let ctx = p.ctx().clone();
        let (now, pressed) = ctx.input(|i| (i.time, i.pointer.any_pressed()));
        let marks = &self.sheet_marks.now.marks;
        let mut card = self.sheet_marks.card.take().filter(|c| marks.get(c.mark).is_some_and(|m| m.sheet == sheet) && self.drag_view.is_none());
        if pressed && pointer.is_some() {
            // The press is for the sheet; the card comes back when the pointer does.
            card = hit.map(|mark| Card { mark, since: f64::INFINITY, fixes: vec![], rect: None });
        }
        let near = |c: &Card| c.rect.is_some_and(|r| ctx.pointer_latest_pos().is_some_and(|q| r.union(marks[c.mark].bounds(xf)).expand(4.0).contains(q)));
        card = match (card, hit) {
            (Some(c), hit) if near(&c) || hit == Some(c.mark) => Some(c),
            (_, Some(mark)) => Some(Card { mark, since: now, fixes: vec![], rect: None }),
            _ => None,
        };
        let Some(mut card) = card else { return };
        let rest = if dialog::automated() { 0.0 } else { REST };
        if now - card.since < rest {
            if card.since.is_finite() {
                ctx.request_repaint_after_secs((rest - (now - card.since)) as f32);
            }
            self.sheet_marks.card = Some(card);
            return;
        }
        let mark = &marks[card.mark];
        let found: Vec<&Found> = mark.found.iter().map(|&f| &self.sheet_marks.now.found[f]).collect();
        if card.fixes.is_empty() {
            card.fixes = found.iter().take(SAID).map(|f| self.for_people(&f.fix)).collect();
        }
        let (rect, ask) = show_card(&ctx, p.clip_rect(), mark.bounds(xf).left_bottom() + vec2(16.0, 10.0), &found, &card.fixes);
        card.rect = Some(rect);
        let ask = ask.map(|a| match a {
            Ask::Waive(i) => (true, found[i].clone()),
            Ask::Report(i) => (false, found[i].clone()),
        });
        let Some((waive, f)) = ask else {
            self.sheet_marks.card = Some(card);
            return;
        };
        match f.waive.filter(|_| waive) {
            Some((sheet, at)) => self.place_no_erc(sheet, at, Some(f.kind.as_str())),
            None => self.project_options_open(Some(Show { kind: f.kind, types: f.types })),
        }
    }
}

fn show_card(ctx: &egui::Context, within: Rect, at: Pos2, found: &[&Found], fixes: &[String]) -> (Rect, Option<Ask>) {
    let t = solidcraft_theme::Tokens::get();
    let mut ask = None;
    let r = egui::Area::new(egui::Id::unique("sheet mark card")).order(egui::Order::Foreground).fade_in(false).fixed_pos(at).constrain_to(within.shrink(4.0)).show(ctx, |ui| {
        dialog::frame().inner_margin(13).show(ui, |ui| {
            ui.set_width(304.0);
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            for (i, (f, fix)) in found.iter().zip(fixes).enumerate() {
                if i > 0 {
                    ui.add_space(4.0);
                    ui.separator();
                }
                ui.horizontal_top(|ui| {
                    let (square, _) = ui.allocate_exact_size(vec2(12.0, 18.0), egui::Sense::hover());
                    level_square(ui.painter(), square.center(), Some(f.level));
                    ui.add(egui::Label::new(egui::RichText::new(&f.title).size(13.5).strong().color(t.text)).wrap());
                });
                ui.add(egui::Label::new(egui::RichText::new(fix).size(13.0).color(t.text_dim)).wrap());
                ui.horizontal(|ui| {
                    if f.waive.is_some() && dialog::button(ui, "Place No ERC").clicked() {
                        ask = Some(Ask::Waive(i));
                    }
                    if dialog::button(ui, "Report Mode...").clicked() {
                        ask = Some(Ask::Report(i));
                    }
                });
            }
            if found.len() > fixes.len() {
                ui.label(egui::RichText::new(format!("and {} more here (Project > Validate PCB Project lists all)", found.len() - fixes.len())).color(t.text_dim));
            }
        });
    });
    (r.response.rect, ask)
}

#[cfg(test)]
mod tests;
