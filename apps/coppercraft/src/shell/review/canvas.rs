//! Comments over a sheet or board: their drawings, and a numbered pin beside what each is about.
//! The design under them is drawn as always.

use super::{Item, Open, Shell, colour};
use crate::shell::prefs;
use crate::shell::tools::Tool;
use crate::view;
use coppercraft_model::frame;
use coppercraft_model::geom::Point;
use coppercraft_model::review::{Markup, Status};
use coppercraft_model::sch;
use coppercraft_render::{REVIEW_COLOR, review_text_height};
use egui::{Align2, Color32, FontId, Painter, Pos2, Rect, Stroke, vec2};

/// A pin's radius on screen.
pub(super) const PIN: f32 = 10.0;
/// A drawing's line width on screen.
const LINE: f32 = 2.5;

/// Draws one shape over the design and says how much of the screen it took. Text stands on `paper`.
fn paint(p: &Painter, xf: &view::Xf, unit: i64, paper: Color32, shape: &Markup) -> Rect {
    let ink = view::rgb(REVIEW_COLOR);
    let mut took = Rect::NOTHING;
    for path in shape.paths(unit) {
        let points: Vec<Pos2> = path.iter().map(|q| xf.p(*q)).collect();
        took = took.union(Rect::from_points(&points));
        p.add(egui::Shape::line(points, Stroke::new(LINE, ink)));
    }
    if let Markup::Text { at, text } = shape {
        // A light backing keeps it readable over copper and wires; never too small to read.
        let text = p.layout_no_wrap(text.clone(), FontId::proportional((xf.len(unit) * 1.4).clamp(13.0, 64.0)), ink);
        let at = Align2::LEFT_BOTTOM.anchor_size(xf.p(*at), text.size());
        p.rect_filled(at.expand2(vec2(3.0, 1.0)), 2.0, paper);
        p.galley(at.min, text, ink);
        took = took.union(at);
    }
    took
}

/// The pin, widened to take in what is drawn with it.
fn wide(pin: Rect, drawn: Rect) -> Rect {
    let both = pin.union(drawn);
    Rect::from_x_y_ranges(both.x_range(), pin.y_range())
}

/// `tip`, moved right until its marker is clear of `pins`, so comments on one thing stand side by side.
fn beside_others(pins: &[(String, Rect)], mut tip: Pos2) -> Pos2 {
    while pins.iter().any(|(_, r)| r.center().distance(tip + vec2(PIN, -PIN)) < PIN * 1.5) {
        tip.x += PIN * 1.8;
    }
    tip
}

/// A teardrop marker whose sharp corner is at `tip`, with `text` in it.
pub(super) fn pin(p: &Painter, tip: Pos2, fill: Color32, text: &str, chosen: bool) -> Rect {
    let c = tip + vec2(PIN, -PIN);
    // The sharp corner, then round from the bottom over the right and the top to the left.
    let mut points = vec![tip];
    points.extend((0..=18).map(|i| {
        let a = (90.0 - 15.0 * i as f32).to_radians();
        c + vec2(a.cos(), a.sin()) * PIN
    }));
    p.add(egui::Shape::circle_filled(c + vec2(0.0, 1.5), PIN + 1.5, Color32::from_black_alpha(50)));
    p.add(egui::Shape::convex_polygon(points, fill, Stroke::new(if chosen { 2.5 } else { 1.5 }, Color32::WHITE)));
    p.text(c, Align2::CENTER_CENTER, text, FontId::proportional(11.5), Color32::WHITE);
    Rect::from_center_size(c, vec2(2.0, 2.0) * PIN)
}

impl Shell {
    /// The board or sheet in front: (is a board, its index).
    pub(super) fn review_doc(&self) -> Option<(bool, usize)> {
        self.board_index().map(|b| (true, b)).or_else(|| self.sheet_index().map(|s| (false, s)))
    }

    /// Open the comment whose pin was clicked. True while the pointer is on a pin, so the click
    /// does nothing else.
    pub(in crate::shell) fn review_click(&mut self, resp: &egui::Response) -> bool {
        if self.tool != Tool::Select || self.st.tool.is_some() || self.opts.carry != 0 {
            return false;
        }
        let Some(at) = resp.hover_pos().or_else(|| resp.interact_pointer_pos()) else { return false };
        let Some((id, _)) = self.review.pins.iter().rev().find(|(_, r)| r.contains(at)).cloned() else { return false };
        resp.ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        if resp.clicked() {
            self.review.open_thread(&id);
        }
        true
    }

    /// The top right corner of the part `item` is about, so its pin does not cover it; else the spot.
    fn review_tip(&self, item: &Item, board: bool, doc: usize) -> Point {
        let spot = item.shown.spot;
        let Some(t) = item.shown.comment.anchor.object.as_ref().filter(|t| !spot.deleted && t.pin.is_empty()) else { return spot.at };
        let project = &self.session.project;
        let corner = if board {
            project.boards.get(doc).and_then(|b| b.components.iter().find(|c| c.id == t.id)).map(|c| view::footprint_box(c).max)
        } else {
            project.sheets.get(doc).and_then(|s| s.items.iter().find(|i| i.id == t.id)).and_then(|i| match &i.kind {
                sch::Kind::Component(c) => c
                    .symbol
                    .pins
                    .iter()
                    .filter(|q| q.part == 0 || q.part == c.part)
                    .map(|q| c.placement.apply(q.hot()))
                    .reduce(|a, b| Point { x: a.x.max(b.x), y: a.y.max(b.y) }),
                _ => None,
            })
        };
        corner.unwrap_or(spot.at)
    }

    pub(in crate::shell) fn review_draw(&mut self, p: &Painter, xf: &view::Xf) {
        self.review.pins.clear();
        let Some((board, doc)) = self.review_doc() else { return };
        let open = match &self.review.open {
            Some(Open::Thread { id, .. }) => Some(id.clone()),
            _ => None,
        };
        let items = self.review.items.clone();
        let here = items.iter().filter(|i| i.shown.spot.doc == Some(doc) && i.shown.comment.anchor.board == board);
        let listed = |i: &&Item| self.review.filter[Status::ALL.iter().position(|s| *s == i.shown.comment.status).unwrap_or(0)] || open.as_ref() == Some(&i.shown.comment.id);
        let here: Vec<&Item> = here.filter(listed).collect();
        let ink = view::rgb(REVIEW_COLOR);
        let unit = review_text_height(board);
        // The sheet's own colour behind text; the usual paper on a board.
        let sheet = (!board).then(|| self.session.project.sheets.get(doc)).flatten();
        let paper = view::rgb(sheet.map_or(frame::PAPER, |s| frame::paper_color(s)));
        // What the open comment's drawing covers, which its popup stays clear of.
        let mut drawn = Rect::NOTHING;
        if prefs::get().review_drawings {
            for item in &here {
                for shape in &item.shown.markup {
                    let took = paint(p, xf, unit, paper, shape);
                    if open.as_ref() == Some(&item.shown.comment.id) {
                        drawn = drawn.union(took);
                    }
                }
            }
        }
        // What is being drawn, and what a comment not yet added holds.
        if let Some(Open::New { board: b, doc: d, shapes, .. }) = &self.review.open
            && (*b, *d) == (board, doc)
        {
            shapes.iter().for_each(|s| drawn = drawn.union(paint(p, xf, unit, paper, s)));
        }
        if let Some(pencil) = &mut self.review.pencil {
            if let Some(shape) = pencil.shape() {
                paint(p, xf, unit, paper, &shape);
            }
            if let Some((at, _)) = pencil.text {
                pencil.field = xf.p(at);
            }
        }
        let mut pins: Vec<(String, Rect)> = vec![];
        for item in &here {
            let c = &item.shown.comment;
            let mut tip = xf.p(self.review_tip(item, board, doc)) + vec2(1.0, -1.0);
            tip = beside_others(&pins, tip);
            let r = pin(p, tip, colour(c.status), &c.number.to_string(), open.as_ref() == Some(&c.id));
            if open.as_ref() == Some(&c.id) {
                self.review.beside = Some((wide(r, drawn), p.clip_rect()));
            }
            pins.push((c.id.clone(), r));
        }
        self.review.pins = pins;
        if let Some(Open::New { board: b, doc: d, at, .. }) = &self.review.open
            && (*b, *d) == (board, doc)
        {
            let r = pin(p, beside_others(&self.review.pins, xf.p(*at) + vec2(1.0, -1.0)), ink, "+", true);
            self.review.beside = Some((wide(r, drawn), p.clip_rect()));
        }
    }
}
