//! The Layer Stack Manager's Stackup tab: the board-wide settings, the table of rows and, when
//! the window has room, the cross-section beside it ([`stack_draw`](super::stack_draw)). The
//! drawing is made from the board each frame, so it follows every edit; hovering or clicking a
//! band lights its row and the other way round. Every edit runs `pcb.stackup` or `pcb.stackup.layer`.

use crate::shell::prop_rows::{self, Shown};
use super::stack_draw::{self as draw, oz};
use super::{len_number, len_text, swatch, with_unit};
use crate::shell::Shell;
use crate::view;
use coppercraft_engine::commands::stackup::{FINISHES, MASKS, SILKS};
use coppercraft_model::geom::Coord;
use coppercraft_model::pcb::{self, StackKind};
use egui::{Align, Color32, Layout, Rect, Sense, Stroke, Ui, Vec2, vec2};
use serde_json::{Value, json};

type Ops = Vec<(&'static str, Value)>;

/// The height of a label line in the drawing, and the space kept between it and the table.
const LINE: f32 = 16.0;
const GAP: f32 = 16.0;
/// The widest the page is drawn, and when the board settings go on a second line.
const MAX_WIDTH: f32 = 1130.0;
const WIDE: f32 = 960.0;
/// From this width the finish and the two colours fit on one line.
const FAB_ROW: f32 = 720.0;
/// A card's inner margin and edge.
const CARD: egui::Margin = egui::Margin { left: 18, right: 18, top: 14, bottom: 14 };
const EDGE: f32 = 1.0;

/// What the table and the drawing tell each other within a frame.
struct Link {
    /// The row the pointer was on last frame and the row clicked.
    hover: Option<usize>,
    pick: Option<usize>,
    /// Scroll the table to the picked row: it was picked in the drawing.
    reveal: bool,
    /// The row the pointer is on this frame.
    over: Option<usize>,
    /// The Dk values to mark.
    assumed: draw::Assumed,
}

/// A bare number typed into a copper weight cell is in ounces.
fn typed_oz(t: &str) -> String {
    let t = t.trim();
    if t.parse::<f64>().is_ok() { format!("{t}oz") } else { t.to_string() }
}

fn oz_number(t: Coord) -> String {
    oz(t).trim_end_matches("oz").to_string()
}

fn is_copper(l: &pcb::StackLayer) -> bool {
    matches!(l.kind, StackKind::Signal | StackKind::Plane)
}

fn block_id() -> egui::Id {
    egui::Id::unique("layer_stack_block_rect")
}

/// A card: the panel's colour and border, rounded, with its contents padded.
fn card<R>(ui: &mut Ui, width: f32, height: Option<f32>, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    let t = solidcraft_theme::Tokens::get();
    let inner = (width - 2.0 * f32::from(CARD.left) - 2.0 * EDGE).max(0.0);
    egui::Frame::NONE
        .fill(t.dialog_bg)
        .stroke(Stroke::new(EDGE, t.control_border))
        .corner_radius(8)
        .inner_margin(CARD)
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_width(inner);
                if let Some(h) = height {
                    ui.set_min_height((h - f32::from(CARD.top) - f32::from(CARD.bottom) - 2.0 * EDGE).max(0.0));
                }
                add(ui)
            })
            .inner
        })
}

/// The copper count choices and the stackup picker. True when the stackup picker is asked for.
fn copper_layers(ui: &mut Ui, b: &pcb::Board, bi: usize, ops: &mut Ops) -> bool {
    let cu = b.stack.copper_count();
    ui.label(prop_rows::dim("Copper layers", prop_rows::text_size(ui)));
    let choices = [
        (2usize, "2", "Rebuild the stack with 2 copper layers, keeping the finished thickness"),
        (4, "4", "Rebuild the stack with 4 copper layers, keeping the finished thickness"),
        (6, "6", "Rebuild the stack with 6 copper layers, keeping the finished thickness"),
        (8, "8", "Rebuild the stack with 8 copper layers, keeping the finished thickness"),
    ];
    if let Some(n) = prop_rows::segmented(ui, 180.0, cu, &choices) {
        ops.push(("pcb.stackup", json!({"board": bi, "layers": n})));
    }
    let (text, hover) = preset(b);
    prop_rows::button(ui, &text, prop_rows::text_size(ui)).on_hover_text(hover).clicked()
}

/// A label and its length box, laid out from the right when the row is right-aligned.
fn length_field(ui: &mut Ui, rtl: bool, label: &str, id: impl std::hash::Hash + std::fmt::Debug, width: f32, value: &str, unit: &str) -> Option<String> {
    let word = |ui: &mut Ui| ui.label(prop_rows::dim(label, prop_rows::text_size(ui)));
    if rtl {
        let out = prop_rows::field(ui, id, width, Shown { value, hint: "", unit });
        word(ui);
        out
    } else {
        word(ui);
        prop_rows::field(ui, id, width, Shown { value, hint: "", unit })
    }
}

fn finished_field(ui: &mut Ui, rtl: bool, b: &pcb::Board, bi: usize, mm: bool, ops: &mut Ops) {
    let shown = len_number(b.thickness(), mm);
    let unit = if mm { "mm" } else { "mil" };
    if let Some(t) = length_field(ui, rtl, "Finished", ("stack", bi, "total"), 96.0, &shown, unit) {
        ops.push(("pcb.stackup", json!({"board": bi, "thickness": with_unit(&t, mm)})));
    }
}

fn outer_field(ui: &mut Ui, rtl: bool, b: &pcb::Board, bi: usize, ops: &mut Ops) {
    let outer = b.stack.layers.iter().find(|l| is_copper(l)).map_or(35_000, |l| l.thickness);
    let shown = oz_number(outer);
    if let Some(t) = length_field(ui, rtl, "Outer copper", ("stack", bi, "outer"), 74.0, &shown, "oz") {
        ops.push(("pcb.stackup", json!({"board": bi, "copper": typed_oz(&t)})));
    }
}

fn inner_field(ui: &mut Ui, rtl: bool, b: &pcb::Board, bi: usize, ops: &mut Ops) {
    let inner = b.stack.layers.iter().filter(|l| is_copper(l)).nth(1).map_or(35_000, |l| l.thickness);
    let shown = oz_number(inner);
    if let Some(t) = length_field(ui, rtl, "Inner", ("stack", bi, "inner"), 74.0, &shown, "oz") {
        ops.push(("pcb.stackup", json!({"board": bi, "inner_copper": typed_oz(&t)})));
    }
}

/// The finished thickness and copper weights. From the right the groups are added in reverse.
fn stack_fields(ui: &mut Ui, b: &pcb::Board, bi: usize, mm: bool, ops: &mut Ops, rtl: bool) {
    if rtl {
        if b.stack.copper_count() > 2 {
            inner_field(ui, true, b, bi, ops);
        }
        outer_field(ui, true, b, bi, ops);
        finished_field(ui, true, b, bi, mm, ops);
    } else {
        finished_field(ui, false, b, bi, mm, ops);
        outer_field(ui, false, b, bi, ops);
        if b.stack.copper_count() > 2 {
            inner_field(ui, false, b, bi, ops);
        }
    }
}

/// A fab setting: its saved value in a drop-down of the usual choices, or "Nothing set", with
/// room to type another value.
fn fab_field(ui: &mut Ui, bi: usize, key: &'static str, label: &str, now: Option<&str>, choices: &[&str], ops: &mut Ops) {
    let saved = now.unwrap_or("");
    ui.label(prop_rows::dim(label, prop_rows::text_size(ui)));
    let hint = if now.is_some() { "" } else { "Nothing set" };
    let Some(v) = prop_rows::combo(ui, ("stack-fab", bi, key), 136.0, Shown { value: saved, hint, unit: "" }, choices) else { return };
    let v = v.trim();
    if !v.is_empty() && !v.eq_ignore_ascii_case(saved) {
        ops.push(("pcb.stackup", json!({"board": bi, key: v})));
    }
}

/// The surface finish, solder mask and silkscreen colours the fab notes name.
fn fab_fields(ui: &mut Ui, b: &pcb::Board, bi: usize, width: f32, ops: &mut Ops) {
    let fab = b.fab.as_ref();
    fn set(s: Option<&str>) -> Option<&str> {
        s.filter(|v| !v.trim().is_empty())
    }
    let finishes: Vec<&str> = FINISHES.iter().map(|f| f.0).collect();
    let fields = [
        ("finish", "Surface finish", set(fab.map(|f| f.finish.as_str())), finishes.as_slice()),
        ("mask", "Solder mask", set(fab.map(|f| f.mask.as_str())), MASKS),
        ("silk", "Silkscreen", set(fab.map(|f| f.silk.as_str())), SILKS),
    ];
    if width >= FAB_ROW {
        ui.horizontal(|ui| {
            for (key, label, now, choices) in fields {
                fab_field(ui, bi, key, label, now, choices, ops);
                ui.add_space(8.0);
            }
        });
    } else {
        // In two columns, so the boxes line up.
        egui::Grid::new(("stack-fab-rows", bi)).num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            for (key, label, now, choices) in fields {
                fab_field(ui, bi, key, label, now, choices, ops);
                ui.end_row();
            }
        });
    }
}

/// The board-wide settings card: copper count, stackup picker, finished thickness and weights,
/// surface finish and colours. True when the stackup picker is asked for.
fn stack_bar(ui: &mut Ui, b: &pcb::Board, bi: usize, mm: bool, width: f32, ops: &mut Ops) -> bool {
    let mut choose = false;
    ui.spacing_mut().interact_size.y = prop_rows::CONTROL;
    if width >= WIDE {
        ui.horizontal(|ui| {
            choose = copper_layers(ui, b, bi, ops);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| stack_fields(ui, b, bi, mm, ops, true));
        });
    } else {
        ui.horizontal(|ui| choose = copper_layers(ui, b, bi, ops));
        ui.add_space(8.0);
        ui.horizontal(|ui| stack_fields(ui, b, bi, mm, ops, false));
    }
    ui.add_space(8.0);
    fab_fields(ui, b, bi, width, ops);
    choose
}

/// The button that opens the stackup picker: the stackup the board has, if one was chosen.
fn preset(b: &pcb::Board) -> (String, String) {
    let Some(s) = &b.stackup else { return ("Choose a stackup...".into(), "Choose a fab's published stackup, or one that several fabs can make".into()) };
    let whole = format!("{}{}{}", s.fab, if s.fab.is_empty() { "" } else { " " }, s.name);
    let short = if s.name.chars().count() > 34 { s.name.chars().take(33).collect() } else { s.name.clone() };
    (format!("Stackup: {short}{}…", if s.changed { " (changed)" } else { "" }), format!("{whole}{}. Click to choose another.", if s.changed { ", with changes made here" } else { "" }))
}

/// Under the table: what to check before ordering a board with this stackup.
fn stack_note(ui: &mut Ui, b: &pcb::Board, assumed: bool) {
    let t = solidcraft_theme::Tokens::get();
    let Some(s) = b.stackup.as_ref().filter(|s| s.fab.is_empty() || assumed) else { return };
    let mut job = egui::text::LayoutJob::default();
    let font = egui::TextStyle::Body.resolve(ui.style());
    let (head, tail) = if s.fab.is_empty() {
        ("Any-fab stackup: thickness and Dk differ from fab to fab. ".to_string(), "Choose your fab's own stackup before you order controlled impedance.".to_string())
    } else {
        (String::new(), format!("{} gives none for them, so check the widths with the fab before you order controlled impedance.", s.fab))
    };
    let amber = if !assumed { "" } else if s.fab.is_empty() { "Dk values are assumed. " } else { "The Dk values outlined in amber are assumed. " };
    for (text, ink) in [(head.as_str(), t.text), (amber, t.warning), (tail.as_str(), t.text)] {
        job.append(text, 0.0, egui::TextFormat::simple(font.clone(), ink));
    }
    ui.add_space(8.0);
    ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
        crate::shell::dialog::mark(ui, crate::shell::dialog::Mark::Warning, 16.0);
        let room = ui.available_width();
        ui.scope(|ui| {
            ui.set_max_width(room);
            ui.add(egui::Label::new(job).wrap());
        });
    });
}

/// The cells of row `i` after its number.
#[allow(clippy::too_many_arguments)]
fn stack_row(ui: &mut Ui, b: &pcb::Board, bi: usize, i: usize, num: &str, color: Color32, amber: bool, mm: bool, ops: &mut Ops) {
    let l = &b.stack.layers[i];
    let set = |k: &str, v: Value| ("pcb.stackup.layer", json!({"board": bi, "layer": i, k: v}));
    let copper = is_copper(l);
    let t = solidcraft_theme::Tokens::get();
    ui.label(prop_rows::dim(num, prop_rows::text_size(ui)));
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        swatch(ui, color);
        if let Some(text) = prop_rows::field(ui, ("stack", bi, i, "name"), 128.0, Shown { value: l.shown(), hint: "", unit: "" }) {
            ops.push(set("name", text.into()));
        }
    });
    if copper {
        let mut plane = l.kind == StackKind::Plane;
        prop_rows::dropdown(ui, 92.0, if plane { "Plane" } else { "Signal" }, |ui| {
            ui.selectable_value(&mut plane, false, "Signal");
            ui.selectable_value(&mut plane, true, "Plane");
        });
        if plane != (l.kind == StackKind::Plane) {
            ops.push(set("kind", (if plane { "plane" } else { "signal" }).into()));
        }
    } else {
        ui.label(match l.kind {
            StackKind::Dielectric => "Dielectric",
            StackKind::SolderMask => "Solder mask",
            StackKind::Overlay => "Silkscreen",
            StackKind::Paste => "Paste",
            _ => "",
        });
    }
    if let Some(text) = prop_rows::field(ui, ("stack", bi, i, "material"), 108.0, Shown { value: &l.material, hint: "", unit: "" }) {
        ops.push(set("material", text.into()));
    }
    let shown = if copper { oz_number(l.thickness) } else { len_number(l.thickness, mm) };
    let unit = if copper { "oz" } else if mm { "mm" } else { "mil" };
    if let Some(text) = prop_rows::field(ui, ("stack", bi, i, "thickness"), 84.0, Shown { value: &shown, hint: "", unit }) {
        ops.push(set("thickness", (if copper { typed_oz(&text) } else { with_unit(&text, mm) }).into()));
    }
    if l.kind == StackKind::Dielectric {
        let shown = l.dielectric_constant.map(|d| format!("{d:.2}")).unwrap_or_default();
        let typed = ui.scope(|ui| {
            let typed = prop_rows::field(ui, ("stack", bi, i, "dk"), 54.0, Shown { value: &shown, hint: "", unit: "" });
            if amber {
                let rect = ui.min_rect();
                ui.painter().rect_stroke(rect, 6.0, Stroke::new(1.0, t.warning), egui::StrokeKind::Inside);
                ui.interact(rect, ui.id().with("assumed"), Sense::hover()).on_hover_text("Assumed: the fab gives no Dk for this. Type the real one when you know it.");
            }
            typed
        }).inner;
        if let Some(text) = typed {
            ops.push(set("dk", text.trim().parse::<f64>().map_or(Value::from(text.as_str()), Value::from)));
        }
    } else {
        ui.label("");
    }
}

/// The table, one row per stack layer. A row lights when it is picked or the pointer is on it or
/// on its band, and a click anywhere in it picks it. Returns the table's own width.
fn stack_table(ui: &mut Ui, b: &pcb::Board, bi: usize, mm: bool, row_colors: &[Color32], ops: &mut Ops, link: &mut Link) -> f32 {
    let t = solidcraft_theme::Tokens::get();
    let pointer = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_clicked()));
    let note_w = ui.available_width();
    let mut copper = 0usize;
    // Every row is as high as its boxes, so the words beside them line up.
    ui.spacing_mut().interact_size.y = prop_rows::CONTROL;
    let grid = egui::Grid::new("stack").num_columns(6).min_col_width(20.0).spacing(vec2(8.0, 8.0)).show(ui, |ui| {
        for h in ["#", "Name", "Type", "Material", "Thickness", "Dk"] {
            ui.label(prop_rows::dim(h, prop_rows::note_size(ui)));
        }
        ui.end_row();
        for i in 0..b.stack.layers.len() {
            let top = ui.min_rect().bottom();
            let back = ui.painter().add(egui::Shape::Noop);
            let num = if is_copper(&b.stack.layers[i]) { copper += 1; copper.to_string() } else { String::new() };
            stack_row(ui, b, bi, i, &num, row_colors[i], link.assumed.at(i), mm, ops);
            let all = ui.min_rect();
            let row = Rect::from_min_max(egui::pos2(all.left() - 4.0, top + 1.0), egui::pos2(all.right() + 4.0, all.bottom() + 2.0));
            ui.end_row();
            if pointer.0.is_some_and(|p| row.contains(p)) && ui.clip_rect().contains(pointer.0.unwrap_or_default()) {
                link.over = Some(i);
                if pointer.1 {
                    link.pick = Some(i);
                }
            }
            let fill = if link.pick == Some(i) { Some(t.accent_soft) } else if link.hover == Some(i) { Some(t.hover) } else { None };
            if let Some(fill) = fill {
                ui.painter().set(back, egui::Shape::rect_filled(row, 2.0, fill));
            }
            if link.reveal && link.pick == Some(i) {
                ui.scroll_to_rect(row, None);
            }
        }
    });
    ui.scope(|ui| {
        ui.set_max_width(note_w);
        stack_note(ui, b, link.assumed.any());
    });
    grid.response.rect.width()
}

/// The drawing's colours: copper and paste in their layer colours, the board material, mask,
/// silkscreen and plating as the 3D view shows this board's fab settings.
/// `stack` is the board's, or one it could have.
pub(in crate::shell) fn colors(b: &pcb::Board, stack: &pcb::LayerStack, assumed: draw::Assumed) -> draw::Colors {
    let t = solidcraft_theme::Tokens::get();
    let look = coppercraft_3d::Look::of(b);
    let rgb = |c: coppercraft_3d::Rgb, k: f32| Color32::from_rgb(c.0, c.1, c.2).lerp_to_gamma(Color32::WHITE, k);
    let cu = stack.copper_count();
    let rows = stack.layers.iter().map(|l| match l.kind {
        StackKind::Dielectric => rgb(look.core, if l.ply == Some(pcb::Ply::Prepreg) { 0.3 } else { 0.0 }),
        StackKind::SolderMask => rgb(look.mask, 0.0),
        StackKind::Overlay => rgb(look.silk, 0.0),
        _ => l.layer.map(|x| view::layer_color(x, cu)).unwrap_or(Color32::from_gray(0x70)),
    });
    draw::Colors { rows: rows.collect(), plating: rgb(look.finish, 0.0), page: t.file_background, ink: t.form_ink, dim: t.form_dim, accent: t.accent, accent_soft: t.accent_soft, hover: t.hover, amber: t.warning, assumed }
}

impl Shell {
    /// The Layer Stack Manager: the copper count, finished thickness and copper weights for the
    /// whole board, and each layer's name, kind, material, thickness and Dk, all as commands.
    pub(in crate::shell) fn pn_stack(&mut self, ui: &mut Ui, bi: usize, view: Vec2) {
        // Altium's two tabs: the stack itself, and impedance profiles solved from it.
        let tab = egui::Id::unique("layer_stack_tab");
        let mut impedance: bool = ui.data(|d| d.get_temp(tab)).unwrap_or(false);
        let mm = self.units_mm;
        let subtitle = self.session.project.boards.get(bi).map(|b| format!("{}, {} copper layers, {} {} finished", b.name, b.stack.copper_count(), len_number(b.thickness(), mm), if mm { "mm" } else { "mil" }));
        let width = view.x.min(MAX_WIDTH);
        let left = ((view.x - width) / 2.0).max(0.0);
        let rect = ui.scope(|ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
                ui.add_space(left);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
                    ui.set_width(width);
                    let mut switched = None;
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            switched = prop_rows::segmented(ui, 170.0, impedance, &[(false, "Stackup", "Show the stack of layers"), (true, "Impedance", "Show the impedance profiles solved from the stack")]);
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 3.0;
                                    ui.add(egui::Label::new(egui::RichText::new("Layer Stack").size(prop_rows::text_size(ui) * 1.6).strong()).truncate());
                                    if let Some(sub) = &subtitle {
                                        ui.add(egui::Label::new(prop_rows::dim(sub, prop_rows::note_size(ui))).truncate());
                                    }
                                });
                            });
                        });
                    });
                    if let Some(new) = switched {
                        impedance = new;
                    }
                    ui.data_mut(|d| d.insert_temp(tab, impedance));
                    ui.add_space(14.0);
                    if impedance {
                        card(ui, width, None, |ui| self.pn_impedance(ui, bi));
                        return;
                    }
                    let Some(b) = self.session.project.boards.get(bi) else { return };
                    let mut ops: Ops = vec![];
                    let assumed = draw::Assumed::new(&b.stack.layers, b.stackup.as_ref().map_or(&[], |s| &s.assumed));
                    let row_colors = colors(b, &b.stack, assumed.clone()).rows;
                    let mut link = Link { hover: self.pn.stack_hover, pick: self.pn.stack_pick.filter(|p| *p < b.stack.layers.len()), reveal: std::mem::take(&mut self.pn.stack_reveal), over: None, assumed };
                    let choose = card(ui, width, None, |ui| stack_bar(ui, b, bi, mm, width, &mut ops)).inner;
                    if b.stack.layers.is_empty() {
                        ui.weak("This board has no stack yet: pick a copper layer count above");
                    }
                    ui.add_space(GAP);
                    // The drawing takes what the table leaves; with less than it needs it is not shown.
                    let width_id = egui::Id::unique("layer_stack_table_width");
                    let table_w: f32 = ui.data(|d| d.get_temp(width_id)).unwrap_or(600.0);
                    let drawn = draw::Drawn::new(b, &b.stack);
                    let marks = draw::Assumed::new(&drawn.stack.layers, b.stackup.as_ref().map_or(&[], |s| &s.assumed));
                    let draw_avail = (width - table_w - GAP).max(0.0);
                    let inner_w = (draw_avail - 2.0 * f32::from(CARD.left) - 2.0 * EDGE).max(0.0);
                    let show_draw = draw::fit(ui, &drawn.stack.layers, &draw::blind_spans(b), vec2(inner_w, 480.0), LINE, mm, &marks).is_some();
                    let table_card_width = if show_draw { table_w.min(width) } else { width };
                    let mut reveal_clicked = false;
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                        ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
                            let table = card(ui, table_card_width, None, |ui| stack_table(ui, b, bi, mm, &row_colors, &mut ops, &mut link));
                            let table_h = table.response.rect.height();
                            ui.data_mut(|d| d.insert_temp(width_id, table.inner + 2.0 * f32::from(CARD.left) + 2.0 * EDGE));
                            if !show_draw {
                                return;
                            }
                            ui.add_space(GAP);
                            let inner_h = (table_h - f32::from(CARD.top) - f32::from(CARD.bottom) - 2.0 * EDGE).max(0.0);
                            let Some(lay) = draw::fit(ui, &drawn.stack.layers, &draw::blind_spans(b), vec2(inner_w, inner_h), LINE, mm, &marks) else { return };
                            card(ui, draw_avail, Some(table_h), |ui| {
                                let (rect, resp) = ui.allocate_exact_size(lay.size, Sense::click());
                                let over = resp.hover_pos().and_then(|p| lay.row_at((p - rect.min).to_pos2())).and_then(|i| drawn.own(i));
                                if resp.clicked() {
                                    // A second click on the same band lets it go.
                                    link.pick = over.filter(|o| Some(*o) != link.pick);
                                    reveal_clicked = true;
                                }
                                link.over = link.over.or(over);
                                draw::paint(&ui.painter_at(rect), rect.min, &lay, &drawn.stack.layers, &colors(b, &drawn.stack, marks), mm, &len_text(b.thickness(), mm), link.over.and_then(|i| drawn.drawn(i)), link.pick.and_then(|i| drawn.drawn(i)));
                            });
                        });
                    });
                    if reveal_clicked {
                        self.pn.stack_reveal = link.pick.is_some();
                    }
                    (self.pn.stack_hover, self.pn.stack_pick) = (link.over, link.pick);
                    self.engine_each(ops);
                    if choose {
                        self.stackup_open(bi);
                    }
                }).response.rect
            }).inner
        }).inner;
        ui.data_mut(|d| d.insert_temp(block_id(), rect));
    }
}

#[cfg(test)]
mod tests {
    use super::block_id;
    use crate::shell::popout::fake;
    use crate::shell::Shell;
    use egui::{Event, Key, Modifiers, Pos2, Rect, vec2};
    use serde_json::json;

    fn ready(ctx: &egui::Context) -> Shell {
        let mut s = Shell::new(ctx, None);
        s.session.run("pcb.board.add", json!({"name": "USB Hub"})).unwrap();
        s.session.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
        s
    }

    fn click(ctx: &egui::Context, s: &mut Shell, w: f32, h: f32, at: Pos2) {
        for events in fake::click(at) {
            let _ = frame_with(ctx, s, w, h, events);
        }
    }

    fn press(ctx: &egui::Context, s: &mut Shell, w: f32, h: f32, key: Key, modifiers: Modifiers) {
        let _ = frame_with(ctx, s, w, h, vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }]);
        let _ = frame_with(ctx, s, w, h, vec![]);
    }

    fn fab_value(s: &Shell, key: &str) -> String {
        let f = s.session.project.boards[0].fab.as_ref().unwrap();
        match key {
            "finish" => f.finish.clone(),
            "mask" => f.mask.clone(),
            _ => f.silk.clone(),
        }
    }

    fn frame_with(ctx: &egui::Context, s: &mut Shell, w: f32, h: f32, events: Vec<egui::Event>) -> egui::FullOutput {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w, h))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| s.pn_stack(ui, 0, vec2(w, h)));
        out.textures_delta.clear();
        out
    }

    fn frame(ctx: &egui::Context, s: &mut Shell, w: f32, h: f32) -> egui::FullOutput {
        frame_with(ctx, s, w, h, vec![])
    }

    fn shown(ctx: &egui::Context, s: &mut Shell, w: f32, h: f32) -> Vec<(String, Rect)> {
        let mut out = vec![];
        for _ in 0..3 {
            out = crate::shell::popout::fake::text(&frame(ctx, s, w, h).shapes);
        }
        out
    }

    fn find(shown: &[(String, Rect)], text: &str) -> Rect {
        shown.iter().find(|(t, _)| t == text).unwrap_or_else(|| panic!("no {text}: {:?}", shown.iter().map(|t| &t.0).collect::<Vec<_>>())).1
    }

    fn texts(s: &egui::Shape, out: &mut Vec<String>) {
        match s {
            egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
            egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
            _ => {}
        }
    }

    #[test]
    fn the_stack_block_is_centred_across_and_starts_at_the_top() {
        let ctx = egui::Context::default();
        let mut s = ready(&ctx);
        let (w, h) = (1600.0, 1000.0);
        for _ in 0..3 {
            let _ = frame(&ctx, &mut s, w, h);
        }
        let block: Rect = ctx.data(|d| d.get_temp(block_id())).unwrap_or(Rect::from_min_max(Pos2::ZERO, Pos2::ZERO));
        assert!(block.width() > 0.0 && block.height() > 0.0, "no block: {block:?}");
        assert!(block.width() <= 1130.0 + 0.01, "the block is wider than 1130: {block:?}");
        let (left, right) = (block.left(), w - block.right());
        assert!((left - right).abs() <= 2.0, "left {left} and right {right} space differ");
        assert!(block.top().abs() <= 1.0, "the block does not start at the top: {block:?}");
    }

    #[test]
    fn the_switch_buttons_stay_put_when_layers_are_added_or_pages_switch() {
        for (w, h) in [(1600.0, 1000.0), (1600.0, 600.0)] {
            let ctx = egui::Context::default();
            let mut s = ready(&ctx);
            let before = find(&shown(&ctx, &mut s, w, h), "Stackup");
            s.session.run("pcb.stackup", json!({"board": 0, "layers": 8})).unwrap();
            let added = find(&shown(&ctx, &mut s, w, h), "Stackup");
            assert!((before.min - added.min).length() <= 0.01, "adding four layers moved the switch at {h}: {before:?} {added:?}");
            let impedance = find(&shown(&ctx, &mut s, w, h), "Impedance").center();
            for events in crate::shell::popout::fake::click(impedance) {
                let _ = frame_with(&ctx, &mut s, w, h, events);
            }
            let switched = shown(&ctx, &mut s, w, h);
            assert!(switched.iter().any(|(t, _)| t == "Profiles"), "the Impedance page is not shown: {:?}", switched.iter().map(|t| &t.0).collect::<Vec<_>>());
            let moved = find(&switched, "Stackup");
            assert!((before.min - moved.min).length() <= 0.01, "switching pages moved the switch at {h}: {before:?} {moved:?}");
            let stackup = find(&switched, "Stackup").center();
            for events in crate::shell::popout::fake::click(stackup) {
                let _ = frame_with(&ctx, &mut s, w, h, events);
            }
            let back = find(&shown(&ctx, &mut s, w, h), "Stackup");
            assert!((before.min - back.min).length() <= 0.01, "switching back moved the switch at {h}: {before:?} {back:?}");
        }
    }

    #[test]
    fn a_narrow_page_hides_the_drawing_and_fits_the_block() {
        let ctx = egui::Context::default();
        let mut s = ready(&ctx);
        let (w, h) = (700.0, 900.0);
        let mut painted = vec![];
        for _ in 0..3 {
            let out = frame(&ctx, &mut s, w, h);
            painted.clear();
            out.shapes.iter().for_each(|s| texts(&s.shape, &mut painted));
        }
        let block: Rect = ctx.data(|d| d.get_temp(block_id())).unwrap_or(Rect::from_min_max(Pos2::ZERO, Pos2::ZERO));
        assert!(block.left() >= -0.01 && block.right() <= w + 0.01, "the block does not fit {w}: {block:?}");
        assert!(painted.iter().all(|t| !t.starts_with("Not to scale")), "the drawing is still shown");
    }

    #[test]
    fn the_warning_stays_inside_a_narrow_page() {
        let ctx = egui::Context::default();
        let mut s = ready(&ctx);
        s.session.project.boards[0].stackup = Some(coppercraft_model::pcb::ChosenStackup { id: "portable-4l-1.6".into(), name: "Everyday 4-layer".into(), ..Default::default() });
        let (w, h) = (500.0, 900.0);
        let shown = shown(&ctx, &mut s, w, h);
        let (text, rect) = shown.iter().find(|(t, _)| t.starts_with("Any-fab stackup")).unwrap_or_else(|| panic!("the warning is missing: {:?}", shown.iter().map(|t| &t.0).collect::<Vec<_>>()));
        assert!(rect.left() >= 0.0 && rect.right() <= w, "the warning runs past the page: {rect:?} {text:?}");
    }

    #[test]
    fn fab_fields_show_what_is_set_or_that_nothing_is() {
        let ctx = egui::Context::default();
        let mut s = ready(&ctx);
        let (w, h) = (1600.0, 1000.0);
        let words = shown(&ctx, &mut s, w, h);
        for label in ["Surface finish", "Solder mask", "Silkscreen"] {
            find(&words, label);
        }
        assert_eq!(words.iter().filter(|(t, _)| t == "Nothing set").count(), 3, "each field says nothing is set");
        s.session.run("pcb.stackup", json!({"board": 0, "finish": "ENIG", "mask": "blue", "silk": "yellow"})).unwrap();
        let words = shown(&ctx, &mut s, w, h);
        for value in ["ENIG", "Blue", "Yellow"] {
            find(&words, value);
        }
        assert!(words.iter().all(|(t, _)| t != "Nothing set"), "the saved values replace the empty text");
    }

    #[test]
    fn a_fab_dropdown_sets_the_value_through_the_command_in_one_undo_step() {
        let ctx = egui::Context::default();
        let mut s = ready(&ctx);
        s.session.run("pcb.stackup", json!({"board": 0, "finish": "ENIG", "mask": "Green", "silk": "White"})).unwrap();
        let (w, h) = (1600.0, 1000.0);
        let at = find(&shown(&ctx, &mut s, w, h), "ENIG").center();
        click(&ctx, &mut s, w, h, at);
        let words = shown(&ctx, &mut s, w, h);
        find(&words, "OSP");
        let before = s.session.undo.len();
        click(&ctx, &mut s, w, h, find(&words, "OSP").center());
        assert_eq!(fab_value(&s, "finish"), "OSP");
        assert_eq!(s.session.undo.len(), before + 1, "one edit is one undo step");
        s.session.run("edit.undo", json!({})).unwrap();
        assert_eq!(fab_value(&s, "finish"), "ENIG");
        find(&shown(&ctx, &mut s, w, h), "ENIG");
    }

    #[test]
    fn a_typed_fab_value_is_kept_and_undo_puts_it_back() {
        let ctx = egui::Context::default();
        let mut s = ready(&ctx);
        let (w, h) = (1600.0, 1000.0);
        for (key, old, typed, want) in [("finish", "ENIG", "lead free HASL", "HASL lead-free"), ("mask", "Green", "matte black", "Matte black"), ("silk", "White", "yellow", "Yellow")] {
            let mut p = json!({"board": 0});
            p[key] = json!(old);
            s.session.run("pcb.stackup", p).unwrap();
            let at = find(&shown(&ctx, &mut s, w, h), old).center();
            click(&ctx, &mut s, w, h, at);
            press(&ctx, &mut s, w, h, Key::A, Modifiers::COMMAND);
            let _ = frame_with(&ctx, &mut s, w, h, vec![Event::Text(typed.into())]);
            press(&ctx, &mut s, w, h, Key::Enter, Modifiers::NONE);
            assert_eq!(fab_value(&s, key), want, "{key}: typed `{typed}` is kept");
            find(&shown(&ctx, &mut s, w, h), want);
            s.session.run("edit.undo", json!({})).unwrap();
            assert_eq!(fab_value(&s, key), old, "{key}: undo puts `{old}` back");
        }
    }
}
