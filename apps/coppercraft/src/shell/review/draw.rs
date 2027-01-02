//! Drawing for a comment: the pen, arrow, box, cloud and text tools, their bar, and what they
//! have drawn. A comment still being written keeps its shapes until it is added; on a saved one
//! each shape is a `review.markup` command.

use super::{Open, Shell, shape_json};
use crate::shell::tools::Tool;
use crate::view;
use coppercraft_model::geom::Point;
use coppercraft_model::review::Markup;
use coppercraft_ui::popup::{frame, keep_focus, main_button};
use egui::{Key, PointerButton, Pos2, RichText, Sense, Ui, vec2};
use serde_json::json;
use solidcraft_theme::Tokens;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Pen,
    Arrow,
    Box,
    Cloud,
    Text,
}

/// Each tool with its icon and name.
const KINDS: [(Kind, &str, &str); 5] = [(Kind::Pen, "markup-pen", "Pen"), (Kind::Arrow, "markup-arrow", "Arrow"), (Kind::Box, "rectangle", "Box"), (Kind::Cloud, "markup-cloud", "Cloud"), (Kind::Text, "text", "Text")];

/// How far the pointer moves, in screen pixels, before it draws.
const STEP: f32 = 3.0;

/// The drawing tool in hand.
pub(super) struct Pencil {
    pub kind: Kind,
    pub board: bool,
    pub doc: usize,
    /// The saved comment drawn on; `None` while it is being written.
    pub id: Option<String>,
    /// The shape in hand: its press and where the pointer is, or the pen's path.
    pub stroke: Vec<Point>,
    /// A text being typed: where, and what so far.
    pub text: Option<(Point, String)>,
    /// Where that text's field goes on screen.
    pub field: Pos2,
    /// Shapes added to a saved comment with this bar, which Undo may take back.
    added: usize,
}

impl Pencil {
    /// The shape in hand as it would be drawn.
    pub fn shape(&self) -> Option<Markup> {
        let (a, b) = (*self.stroke.first()?, *self.stroke.last()?);
        if self.stroke.len() < 2 || (a == b && self.kind != Kind::Pen) {
            return None;
        }
        Some(match self.kind {
            Kind::Pen => Markup::Pen { points: self.stroke.clone() },
            Kind::Arrow => Markup::Arrow { a, b },
            Kind::Box => Markup::Box { a, b },
            Kind::Cloud => Markup::Cloud { a, b },
            Kind::Text => return None,
        })
    }
}

/// A square button with a tool's icon.
fn tool_button(ui: &mut Ui, icon: &str, name: &str, on: bool) -> bool {
    let t = Tokens::get();
    let (r, resp) = ui.allocate_exact_size(vec2(28.0, 26.0), Sense::click());
    if on {
        ui.painter().rect(r, 5.0, t.accent_soft, egui::Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
    } else if resp.hovered() {
        ui.painter().rect_filled(r, 5.0, t.hover);
    }
    coppercraft_ui::icons::paint(ui.painter(), egui::Rect::from_center_size(r.center(), vec2(18.0, 18.0)), icon, t.text);
    resp.on_hover_text(name).clicked()
}

/// The popup's row of tools. The one pressed.
pub(super) fn tool_row(ui: &mut Ui) -> Option<Kind> {
    let mut picked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.label(RichText::new("Draw").size(12.0).color(Tokens::get().text_dim));
        ui.add_space(6.0);
        for (kind, icon, name) in KINDS {
            if tool_button(ui, icon, name, false) {
                picked = Some(kind);
            }
        }
    });
    picked
}

impl Shell {
    /// Take a drawing tool for the comment in the popup.
    pub(super) fn review_pencil(&mut self, kind: Kind) {
        let Some((board, doc)) = self.review_doc() else { return };
        let id = match &self.review.open {
            Some(Open::Thread { id, .. }) => Some(id.clone()),
            Some(Open::New { .. }) => None,
            None => return,
        };
        self.tool = Tool::Select;
        self.st.tool = None;
        self.review.pencil = Some(Pencil { kind, board, doc, id, stroke: vec![], text: None, field: Pos2::ZERO, added: 0 });
    }

    /// Comment and Draw: a new comment with the cloud in hand.
    pub(in crate::shell) fn review_new_drawing(&mut self) {
        self.review_new();
        self.review_pencil(Kind::Cloud);
    }

    /// The pointer while drawing. True while it is, so the design's own tools do nothing.
    pub(in crate::shell) fn review_drawing(&mut self, resp: &egui::Response, xf: &view::Xf) -> bool {
        let here = self.review_doc();
        let busy = self.tool != Tool::Select || self.st.tool.is_some() || self.opts.carry != 0;
        let Some(pencil) = &mut self.review.pencil else { return false };
        // Another tool or another document puts the pencil down.
        if busy || here != Some((pencil.board, pencil.doc)) {
            self.review.pencil = None;
            return false;
        }
        resp.ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        if resp.secondary_clicked() {
            self.review.escape();
            return true;
        }
        let at = resp.interact_pointer_pos();
        if pencil.kind == Kind::Text {
            if let (true, Some(at)) = (resp.clicked(), at) {
                pencil.text = Some((xf.world(at), String::new()));
            }
            return true;
        }
        if resp.drag_started_by(PointerButton::Primary) {
            pencil.stroke = resp.ctx.input(|i| i.pointer.press_origin()).map(|s| xf.world(s)).into_iter().collect();
        }
        if resp.dragged_by(PointerButton::Primary)
            && let (Some(at), Some(last)) = (at, pencil.stroke.last())
        {
            if pencil.kind != Kind::Pen {
                pencil.stroke.truncate(1);
                pencil.stroke.push(xf.world(at));
            } else if xf.p(*last).distance(at) > STEP {
                pencil.stroke.push(xf.world(at));
            }
        }
        if resp.drag_stopped_by(PointerButton::Primary) {
            // A slip of the hand is not a shape.
            let moved = pencil.stroke.iter().any(|q| xf.p(*q).distance(xf.p(pencil.stroke[0])) > STEP);
            let shape = pencil.shape().filter(|_| moved);
            pencil.stroke.clear();
            if let Some(shape) = shape {
                self.review_shape(shape);
            }
        }
        true
    }

    fn review_shape(&mut self, shape: Markup) {
        let Some(id) = self.review.pencil.as_ref().and_then(|p| p.id.clone()) else {
            if let Some(Open::New { shapes, .. }) = &mut self.review.open {
                shapes.push(shape);
            }
            return;
        };
        if self.review_run("review.markup", json!({"comment": id, "shapes": [shape_json("", &shape)]}))
            && let Some(p) = &mut self.review.pencil
        {
            p.added += 1;
        }
    }

    fn review_undo(&mut self) {
        let Some(pencil) = &mut self.review.pencil else { return };
        let Some(id) = pencil.id.clone() else {
            if let Some(Open::New { shapes, .. }) = &mut self.review.open {
                shapes.pop();
            }
            return;
        };
        if pencil.added == 0 {
            return;
        }
        pencil.added -= 1;
        // The list is read again after each shape, so the last one is the newest.
        let _ = self.review.comments.refresh(self.session.path.as_deref(), std::time::Instant::now());
        let last = self.review.comments.list.iter().find(|c| c.id == id).and_then(|c| c.markup.last()).map(|(id, _)| id.clone());
        if let Some(shape) = last {
            self.review_run("review.markup", json!({"comment": id, "erase": [shape]}));
        }
    }

    /// The bar over the canvas while drawing, and the field of a text being typed.
    pub(super) fn review_bar(&mut self, ctx: &egui::Context, canvas: egui::Rect) {
        let Some(pencil) = &self.review.pencil else { return };
        let number = match &pencil.id {
            Some(id) => self.review.item(id).map(|i| i.shown.comment.number),
            None => Some(self.review.items.iter().map(|i| i.shown.comment.number).max().unwrap_or(0) + 1),
        };
        let Some(number) = number else { return self.review.put_down() };
        let kind = pencil.kind;
        let (mut picked, mut undo, mut done) = (None, false, false);
        egui::Window::new("Drawing")
            .title_bar(false)
            .resizable(false)
            .fade_in(false)
            .order(egui::Order::Foreground)
            .frame(frame().inner_margin(egui::Margin::symmetric(10, 6)))
            .pivot(egui::Align2::CENTER_TOP)
            .fixed_pos(canvas.center_top() + vec2(0.0, 46.0))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label(RichText::new(format!("Comment {number}")).color(Tokens::get().text));
                    ui.add_space(6.0);
                    for (k, icon, name) in KINDS {
                        if tool_button(ui, icon, name, k == kind) {
                            picked = Some(k);
                        }
                    }
                    undo = tool_button(ui, "undo", "Undo the last shape", false);
                    ui.add_space(16.0);
                    done = main_button(ui, "Done", true).clicked();
                });
            });
        if let (Some(kind), Some(p)) = (picked, &mut self.review.pencil) {
            (p.kind, p.text, p.stroke) = (kind, None, vec![]);
        }
        self.review_text_field(ctx);
        if undo {
            self.review_undo();
        }
        if done {
            self.review.put_down();
        }
    }

    fn review_text_field(&mut self, ctx: &egui::Context) {
        let Some(pencil) = &mut self.review.pencil else { return };
        let field = pencil.field;
        let Some((at, words)) = &mut pencil.text else { return };
        let (mut enter, mut away) = (false, false);
        egui::Area::new(egui::Id::unique("comment text")).order(egui::Order::Foreground).pivot(egui::Align2::LEFT_BOTTOM).fixed_pos(field).show(ctx, |ui| {
            let r = ui.add(egui::TextEdit::singleline(words).hint_text("Text, then Enter").desired_width(200.0));
            keep_focus(ui, &r);
            enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            away = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape));
        });
        let shape = (enter && !words.trim().is_empty()).then(|| Markup::Text { at: *at, text: words.trim().into() });
        if enter || away {
            pencil.text = None;
        }
        if let Some(shape) = shape {
            self.review_shape(shape);
        }
    }
}
