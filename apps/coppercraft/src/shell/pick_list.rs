//! The list beside the pointer when a click on the board could mean several objects: a picture, a
//! name and the layer of each. The click has already selected the best one, so the list never has to
//! be answered, and an ordinary click on a pad or a part does not open it ([`Shell::pick_in_doubt`]);
//! a second click in the same spot, or holding the primary button still (with no modifier key) over
//! two or more objects, always does. A row under the pointer (or the arrow keys) lights up on the board; a click or Enter
//! selects it; a click again in the same spot or Tab takes the next one; Esc or anything else done
//! in the window closes it.

use super::{Shell, panels::arrays, tools::Tool};
use crate::view;
use coppercraft_engine::Sel;
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::pcb::{self, Kind, Layer, RegionKind};
use egui::{Color32, Pos2, Rect, Shape, pos2, vec2};
use serde_json::json;

const WIDTH: f32 = 330.0;
const ROW: f32 = 56.0;
const PAD: f32 = 6.0;
/// The hint under the rows, with its line.
const FOOT: f32 = 36.0;
/// More rows than this scroll.
const ROWS: usize = 8;
/// How long the primary button must stay still, in seconds, before the list opens on a hold.
const HOLD_TIME: f64 = 0.5;
/// How far (screen pixels) the pointer may move and still count as held still.
const HOLD_SLOP: f32 = 6.0;

/// The press-and-hold that opens the list: where and when it began, and whether it already opened it.
#[derive(Default)]
pub struct Hold {
    start: Option<(Pos2, Point, f64)>,
    fired: bool,
}

struct Row {
    sel: Sel,
    title: String,
    detail: String,
    swatch: Color32,
    picture: Vec<Shape>,
}

pub struct PickList {
    /// Where the click was: the list stays there while clicks in the same spot go through it.
    pub at: Point,
    rows: Vec<Row>,
    /// The row that is selected.
    chosen: usize,
    /// The row the arrow keys or the pointer are on.
    row: usize,
    /// The pointer, not the arrow keys, put `row` where it is.
    by_pointer: bool,
    /// Bring `row` into view: a key moved it.
    reveal: bool,
    /// What a Shift+click added to: a row is selected together with these.
    kept: Vec<Sel>,
    /// What the list was opened over. Once any of it changes, the list is out of date.
    over: Over,
}

#[derive(PartialEq)]
struct Over {
    tab: usize,
    edits: u64,
    centre: Pos2,
    zoom: f32,
    selection: Vec<Sel>,
}

impl PickList {
    pub(super) fn is_at(&self, q: Point, tol: Coord) -> bool {
        self.at.distance(q) <= (tol / 2) as f64
    }
}

/// The list of `size` beside a click at `at`, inside `bounds` and never over the click itself, so a
/// second click or a drag there still reaches the board.
fn place(at: Pos2, size: egui::Vec2, bounds: Rect) -> Rect {
    let fit = |v: f32, lo: f32, hi: f32| v.min(hi).max(lo);
    let (left, right) = (at.x - 46.0 - size.x, at.x + 46.0);
    let y = fit(at.y + 14.0, bounds.top(), bounds.bottom() - size.y);
    let min = if right + size.x <= bounds.right() {
        pos2(right, y)
    } else if left >= bounds.left() {
        pos2(left, y)
    } else {
        let below = at.y + 24.0;
        let y = if below + size.y <= bounds.bottom() { below } else { fit(at.y - 24.0 - size.y, bounds.top(), bounds.bottom() - size.y) };
        pos2(fit(right, bounds.left(), bounds.right() - size.x), y)
    };
    Rect::from_min_size(min, size)
}

impl Shell {
    /// Offer everything under a click at `at` when it is more than one object of a board. Object
    /// `chosen` is already selected, together with `kept`.
    pub(super) fn pick_list_open(&mut self, at: Point, all: Vec<Sel>, chosen: usize, kept: Vec<Sel>) {
        if all.len() < 2 || self.board_index().is_none() {
            return;
        }
        let rows: Option<Vec<Row>> = all.into_iter().map(|s| self.pick_row(s, at)).collect();
        if let (Some(rows), Some(over)) = (rows, self.pick_list_over()) {
            let chosen = chosen.min(rows.len().saturating_sub(1));
            self.opts.pick_list = Some(PickList { at, rows, chosen, row: chosen, by_pointer: false, reveal: true, kept, over });
        }
    }

    /// Open the list for the primary button held still over two or more objects. True while the
    /// press belongs to a hold, so its click does nothing. Moving the pointer on with the button
    /// still down closes the list and drags from where the press was.
    pub(super) fn pick_list_hold(&mut self, resp: &egui::Response, xf: &view::Xf, raw: Option<Point>, tol: Coord) -> bool {
        let ctx = &resp.ctx;
        let (now, origin, pointer, since, down, modified) = ctx.input(|i| (
            i.time,
            i.pointer.press_origin(),
            i.pointer.latest_pos().or(i.pointer.interact_pos()),
            i.pointer.press_start_time(),
            i.pointer.primary_down(),
            i.modifiers.any(),
        ));
        if self.opts.hold.fired {
            if !down {
                self.opts.hold = Hold::default();
            } else if let Some((from, world, _)) = self.opts.hold.start
                && pointer.is_some_and(|p| from.distance(p) > HOLD_SLOP)
            {
                (self.opts.hold, self.opts.pick_list) = (Hold::default(), None);
                self.drag_begin(world, tol);
            }
            return true;
        }
        let live = self.tool == Tool::Select
            && self.opts.carry == 0
            && !self.opts.paused
            && self.drag.is_none()
            && self.opts.boxsel.is_none()
            && self.board_index().is_some()
            && !modified;
        if !down || !live {
            self.opts.hold.start = None;
            return false;
        }
        if self.opts.hold.start.is_none() {
            let (Some(origin), Some(began)) = (origin, since) else { return false };
            if pointer.is_none() || !resp.is_pointer_button_down_on() || self.pick_list_live() {
                return false;
            }
            let world = raw.unwrap_or_else(|| xf.world(origin));
            self.opts.hold.start = Some((origin, world, began));
        }
        let Some((from, world, began)) = self.opts.hold.start else { return false };
        if pointer.is_some_and(|p| from.distance(p) > HOLD_SLOP) {
            self.opts.hold.start = None;
            return false;
        }
        let left = HOLD_TIME - (now - began);
        if left > 0.0 {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
            return false;
        }
        let all = self.choices_at(world, tol);
        if all.len() < 2 {
            self.opts.hold.start = None;
            return false;
        }
        // A press on something already selected keeps the whole selection, so that it can be moved.
        let chosen = all.iter().position(|s| self.session.selection.contains(s) && !self.in_area(*s, world, tol));
        let kept = match chosen {
            Some(i) => self.session.selection.iter().copied().filter(|s| *s != all[i]).collect(),
            None => {
                let _ = self.session.run("edit.select", json!({"items": [all[0]]}));
                vec![]
            }
        };
        let chosen = chosen.unwrap_or(0);
        self.opts.last_pick = Some((world, all[chosen]));
        self.pick_list_open(world, all, chosen, kept);
        self.opts.hold.fired = true;
        true
    }

    /// Whether a first click on `all` leaves a real choice. The part that owns another of them is
    /// none, nor are pours, regions and embedded boards behind something else; those alone, one over the other, are.
    pub(super) fn pick_in_doubt(&self, all: &[Sel]) -> bool {
        let area = |s: &Sel| {
            let Some(b) = self.board_index().and_then(|i| self.session.project.boards.get(i)) else { return false };
            let is = |k: &Kind| matches!(k, Kind::Pour(_) | Kind::Region { .. });
            match *s {
                Sel::Board { board, id } => self.board_item(board, id).is_some_and(|i| is(&i.kind)) || b.arrays.iter().any(|a| a.id.0 == id),
                Sel::Part { id, item, .. } => view::part_item(b, id, item).is_some_and(|(_, k)| is(&k)),
                Sel::Sheet { .. } => false,
            }
        };
        let owner = |s: &Sel| matches!(*s, Sel::Board { id, .. } if all.iter().any(|o| matches!(*o, Sel::Part { id: part, .. } if part == id)));
        let (areas, things): (Vec<&Sel>, Vec<&Sel>) = all.iter().partition(|s| area(s));
        if things.is_empty() { areas.len() > 1 } else { things.into_iter().filter(|s| !owner(s)).count() > 1 }
    }

    fn pick_list_over(&self) -> Option<Over> {
        let d = self.docs.get(self.active)?;
        Some(Over { tab: self.active, edits: self.session.edits, centre: d.centre, zoom: d.zoom, selection: self.session.selection.clone() })
    }

    /// Whether the list is open and still about what is on screen.
    pub(super) fn pick_list_live(&self) -> bool {
        self.opts.pick_list.as_ref().is_some_and(|l| {
            self.tool == Tool::Select && self.drag.is_none() && self.opts.boxsel.is_none() && self.opts.carry == 0 && !self.opts.paused && self.pick_list_over().is_some_and(|o| o == l.over)
        })
    }

    /// The object of the row in use, to light up on the board.
    pub(super) fn pick_list_row(&self) -> Option<Sel> {
        self.opts.pick_list.as_ref().filter(|l| l.row != l.chosen).and_then(|l| l.rows.get(l.row)).map(|r| r.sel)
    }

    fn pick_row(&self, sel: Sel, near: Point) -> Option<Row> {
        let (board, id, item) = match sel {
            Sel::Board { board, id } => (board, id, None),
            Sel::Part { board, id, item } => (board, id, Some(item)),
            Sel::Sheet { .. } => return None,
        };
        let b = self.session.project.boards.get(board)?;
        let own = if item.is_none() { self.board_item(board, id) } else { None };
        let copper = b.stack.copper_count();
        let colour = |l: Layer| self.layers.iter().find(|x| x.id == l).map_or_else(|| view::layer_color(l, copper), |x| x.color);
        if let Some(a) = arrays::array(&self.session.project, board, id) {
            // Its copies as plain shapes.
            let copies = coppercraft_model::panel::outlines(&self.session.project, a).into_iter().map(|r| Kind::Region { layer: Layer::MultiLayer, polygon: coppercraft_model::geom::Polygon::new(r), kind: RegionKind::Copper });
            let picture = view::thumb_of(&copies.collect::<Vec<_>>(), near, &colour);
            return Some(Row { sel, title: arrays::TITLE.into(), detail: format!("{}, {} x {}", a.child, a.rows, a.cols), swatch: colour(Layer::MultiLayer), picture });
        }
        let (title, detail, layer) = self.pick_words(b, own, id, item)?;
        Some(Row { sel, title, detail, swatch: colour(layer), picture: view::thumb(b, own.map(|i| &i.kind), id, item, near, &colour) })
    }

    /// The name of an object, the line under it, and the layer that gives it its colour. `found` is
    /// the object when it is a board item.
    fn pick_words(&self, b: &pcb::Board, found: Option<&pcb::Item>, id: u64, item: Option<u64>) -> Option<(String, String, Layer)> {
        let name = |l: Layer| self.layers.iter().find(|x| x.id == l).map_or_else(|| l.word(), |x| x.name.to_string());
        let part = b.components.iter().find(|c| c.id.0 == id);
        if let (Some(c), None) = (part, item) {
            let layer = if c.bottom() { Layer::Copper((b.stack.copper_count().max(1) - 1) as u8) } else { Layer::Copper(0) };
            // Its comment, or its value, or else its footprint.
            let what = [".Comment", ".Value"].iter().map(|n| coppercraft_model::part_text::special(c, n)).find(|t| !t.is_empty() && !t.starts_with('.')).unwrap_or_else(|| c.footprint.name.clone());
            return Some((format!("Component {}", c.designator), format!("{what}, {}", name(layer)), layer));
        }
        let (own, net, kind) = match (part, item) {
            (Some(c), Some(item)) => {
                let i = c.footprint.items.iter().find(|i| i.id.0 == item)?;
                (Some((c, &i.kind)), i.net, view::part_item(b, id, item)?.1)
            }
            _ => found.map(|i| (None, i.net, i.kind.clone()))?,
        };
        let layer = view::layer_of(&kind);
        let size = |v: Coord| format!("{} {}", super::panels::len_number(v, self.units_mm), if self.units_mm { "mm" } else { "mil" });
        let of = |what: &str| own.map_or_else(|| what.to_string(), |(c, _)| format!("{what} in {}", c.designator));
        let copper = matches!(layer, Layer::Copper(_) | Layer::Plane(_) | Layer::MultiLayer);
        let mut detail = vec![name(layer)];
        let title = match &kind {
            Kind::Text(t) => match own {
                Some((c, Kind::Text(raw))) if raw.text.eq_ignore_ascii_case(".Designator") || raw.text == c.designator => format!("Designator {}", t.text),
                Some((_, Kind::Text(raw))) if raw.text.eq_ignore_ascii_case(".Comment") => format!("Comment {}", t.text),
                _ => format!("Text {}", t.text.trim()),
            },
            Kind::Pad(p) => own.map_or_else(|| format!("Pad {}", p.name), |(c, _)| format!("Pad {}.{}", c.designator, p.name)),
            Kind::Track { width, .. } | Kind::Arc { width, .. } => {
                detail.push(size(*width));
                of(if matches!(kind, Kind::Track { .. }) { "Track" } else { "Arc" })
            }
            Kind::Via(v) => {
                detail = vec![format!("{} to {}", name(v.from), name(v.to))];
                of("Via")
            }
            Kind::Fill { .. } => of("Fill"),
            Kind::Region { kind, .. } => of(match kind {
                RegionKind::Copper => "Region",
                RegionKind::Cutout => "Cutout",
                RegionKind::BoardCutout => "Board Cutout",
                RegionKind::KeepOut => "Keepout",
                RegionKind::Teardrop => "Teardrop",
            }),
            Kind::Pour(_) => "Polygon Pour".into(),
            Kind::Dimension(_) => "Dimension".into(),
        };
        if copper && !matches!(kind, Kind::Text(_) | Kind::Dimension(_) | Kind::Region { kind: RegionKind::Cutout | RegionKind::BoardCutout | RegionKind::KeepOut, .. }) {
            let net = if let Kind::Pad(p) = &kind { p.net.or(net) } else { net };
            detail.insert(0, net.and_then(|n| b.net_name(n)).unwrap_or("No Net").to_string());
        }
        Some((title, detail.join(", "), layer))
    }

    /// Select row `i`, as a click on the board would have, and leave the list open or not.
    fn pick_list_choose(&mut self, i: usize, stay: bool) {
        let Some(mut l) = self.opts.pick_list.take() else { return };
        let Some(sel) = l.rows.get(i).map(|r| r.sel) else {
            self.opts.pick_list = Some(l);
            return;
        };
        let mut items = l.kept.clone();
        if !items.contains(&sel) {
            items.push(sel);
        }
        let _ = self.session.run("edit.select", json!({"items": items}));
        self.opts.last_pick = Some((l.at, sel));
        if stay && let Some(over) = self.pick_list_over() {
            (l.chosen, l.row, l.by_pointer, l.reveal, l.over) = (i, i, false, true, over);
            self.opts.pick_list = Some(l);
        }
    }

    /// One key while the list is open; true when the list took it. Every other key works as usual.
    pub(super) fn pick_list_key(&mut self, key: &str) -> bool {
        if !self.pick_list_live() {
            return false;
        }
        let Some(l) = self.opts.pick_list.as_mut() else { return false };
        let n = l.rows.len();
        if n == 0 && !matches!(key, "Esc" | "Escape") {
            return false;
        }
        let row = l.row;
        let mut go = |to: usize| (l.row, l.by_pointer, l.reveal) = (to, false, true);
        match key {
            "Up" | "ArrowUp" => go((row + n - 1) % n),
            "Down" | "ArrowDown" => go((row + 1) % n),
            "Enter" => self.pick_list_choose(row, false),
            "Tab" => {
                let i = (l.chosen + 1) % n;
                self.pick_list_choose(i, true);
            }
            "Esc" | "Escape" => self.opts.pick_list = None,
            _ => return false,
        }
        true
    }

    /// Take the list's own keys out of this frame's input; true when there were any.
    pub(super) fn pick_list_keys(&mut self, ctx: &egui::Context) -> bool {
        // A chord begun with the list open finishes first.
        if !self.pick_list_live() || self.keys.pending.is_some() || ctx.egui_wants_keyboard_input() {
            return false;
        }
        let mut keys = vec![];
        ctx.input_mut(|i| i.events.retain(|e| {
            let egui::Event::Key { key, pressed: true, modifiers, .. } = e else { return true };
            // `pcb_tab_events` marks a plain Tab that is the board's.
            let plain = !modifiers.any() || (*key == egui::Key::Tab && *modifiers == egui::Modifiers::COMMAND);
            let name = match key {
                egui::Key::ArrowUp => "Up",
                egui::Key::ArrowDown => "Down",
                egui::Key::Enter => "Enter",
                egui::Key::Tab => "Tab",
                egui::Key::Escape => "Esc",
                _ => return true,
            };
            if plain {
                keys.push(name);
            }
            !plain
        }));
        for k in &keys {
            self.pick_list_key(k);
        }
        !keys.is_empty()
    }

    /// Where the list is drawn, and how many of its rows show at once.
    fn pick_list_rect(&self, canvas: Rect, xf: &view::Xf) -> Option<(Rect, usize)> {
        let l = self.opts.pick_list.as_ref()?;
        let free = super::docking::uncovered().map_or(canvas, |f| f.intersect(canvas));
        let bounds = if free.width() > WIDTH + 16.0 && free.height() > 200.0 { free } else { canvas }.shrink(8.0);
        let frame = 2.0 * PAD + FOOT;
        let shown = l.rows.len().min(ROWS).min(((bounds.height() - frame) / ROW).max(1.0) as usize);
        Some((place(xf.p(l.at), vec2(WIDTH, frame + shown as f32 * ROW), bounds), shown))
    }

    /// Close the list when it is out of date or something else was pressed; otherwise draw it and
    /// take what was chosen in it.
    pub(super) fn pick_list_frame(&mut self, ctx: &egui::Context, canvas: Rect, xf: &view::Xf, tol: Coord) {
        let live = self.pick_list_live();
        let Some((rect, shown)) = self.pick_list_rect(canvas, xf).filter(|_| live) else {
            self.opts.pick_list = None;
            return;
        };
        let (pressed, pointer, moved) = ctx.input(|i| (i.pointer.any_pressed(), i.pointer.interact_pos(), i.pointer.delta() != egui::Vec2::ZERO));
        let Some(l) = self.opts.pick_list.as_mut() else { return };
        // A press in the same spot may be the next click there, or the start of a drag.
        if pressed && pointer.is_some_and(|q| !rect.contains(q) && !l.is_at(xf.world(q), tol)) {
            self.opts.pick_list = None;
            return;
        }
        let (over, clicked) = draw(ctx, rect, shown, l);
        match over {
            Some(i) if moved => (l.row, l.by_pointer) = (i, true),
            None if l.by_pointer => (l.row, l.by_pointer) = (l.chosen, false),
            _ => {}
        }
        if let Some(i) = clicked {
            self.pick_list_choose(i, false);
        }
    }
}

/// Draw the list at `rect`: the row the pointer is on, and the row it clicked.
fn draw(ctx: &egui::Context, rect: Rect, shown: usize, l: &mut PickList) -> (Option<usize>, Option<usize>) {
    let t = solidcraft_theme::Tokens::get();
    let (mut over, mut clicked) = (None, None);
    let reveal = std::mem::take(&mut l.reveal);
    egui::Area::new(egui::Id::unique("pick_list")).fixed_pos(rect.min).constrain(false).order(egui::Order::Foreground).fade_in(false).show(ctx, |ui| {
        let (_, back) = ui.allocate_exact_size(rect.size(), egui::Sense::click_and_drag());
        let p = ui.painter();
        p.add(ui.visuals().popup_shadow.as_shape(rect, 10.0));
        p.rect(rect, 10.0, t.dialog_bg, egui::Stroke::new(1.0, t.dialog_border), egui::StrokeKind::Inside);
        let foot = rect.bottom() - PAD - FOOT;
        p.hline(rect.x_range().shrink(PAD), foot + 4.0, egui::Stroke::new(1.0, t.dialog_rule));
        let hint = if l.kept.is_empty() { "Click again or press Tab for the next one" } else { "Press Tab for the next one" };
        p.text(pos2(rect.left() + PAD + 8.0, foot + 21.0), egui::Align2::LEFT_CENTER, hint, egui::FontId::proportional(12.5), t.text_dim);
        let rows = Rect::from_min_size(rect.min + vec2(PAD, PAD), vec2(rect.width() - 2.0 * PAD, shown as f32 * ROW));
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(rows));
        inner.spacing_mut().item_spacing = egui::Vec2::ZERO;
        egui::ScrollArea::vertical().id_salt(back.id).auto_shrink(false).max_height(rows.height()).show(&mut inner, |ui| {
            for (i, row) in l.rows.iter().enumerate() {
                let (r, resp) = ui.allocate_exact_size(vec2(rows.width(), ROW), egui::Sense::click());
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, i == l.chosen, format!("{}, {}", row.title, row.detail)));
                if reveal && i == l.row {
                    resp.scroll_to_me(None);
                }
                if resp.hovered() {
                    over = Some(i);
                }
                if resp.clicked() {
                    clicked = Some(i);
                }
                if ui.is_rect_visible(r) {
                    draw_row(ui, r, row, i, l);
                }
            }
        });
    });
    (over, clicked)
}

fn draw_row(ui: &egui::Ui, r: Rect, row: &Row, i: usize, l: &PickList) {
    let t = solidcraft_theme::Tokens::get();
    let p = ui.painter();
    if i == l.row {
        p.rect_filled(r, 6.0, t.selected_bg);
    } else if i == l.chosen {
        // What is selected stays marked while another row is in use.
        p.rect_stroke(r.shrink(1.0), 6.0, egui::Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
    }
    let picture = Rect::from_min_size(pos2(r.left() + 8.0, r.center().y - view::THUMB.y / 2.0), view::THUMB);
    p.rect_filled(picture, 4.0, view::palette().picture_ground(view::rgb(0x14161B)));
    let clip = p.with_clip_rect(picture.intersect(p.clip_rect()));
    clip.extend(row.picture.iter().cloned().map(|mut s| {
        s.translate(picture.min.to_vec2());
        s
    }));
    let left = picture.right() + 12.0;
    let text = |x: f32, y: f32, text: &str, font: egui::FontId, colour: Color32| {
        let mut job = egui::text::LayoutJob::simple_singleline(text.into(), font, colour);
        job.wrap = egui::text::TextWrapping::truncate_at_width(r.right() - 36.0 - x);
        let g = p.layout_job(job);
        p.galley(pos2(x, y - g.size().y / 2.0), g, colour);
    };
    text(left, r.center().y - 9.0, &row.title, solidcraft_ui_kit::type_face::medium(14.0), t.text);
    p.rect_filled(Rect::from_center_size(pos2(left + 4.0, r.center().y + 9.0), vec2(8.0, 8.0)), 2.0, row.swatch);
    text(left + 14.0, r.center().y + 9.0, &row.detail, egui::FontId::proportional(12.5), if i == l.row { t.text } else { t.text_dim });
    p.text(pos2(r.right() - 12.0, r.center().y), egui::Align2::RIGHT_CENTER, i + 1, egui::FontId::proportional(12.5), t.text_dim);
}

#[cfg(test)]
mod tests;
