//! Drawing the stackup picker: the filters, the list, the chosen stackup and what it does to the
//! board. Only the rows in view are drawn, and nothing is worked out here. Lengths are in mm
//! whatever the board's units: that is what the fabs publish.

use super::{ANY, Act, Chosen, LAYERS, Picker, cat, in_the_way};
use crate::shell::dialog::{Mark, Part, Popup, Size, button, either_or, filter_field, main_button, mark};
use crate::shell::text::sentence;
use crate::shell::panels::{len_text, stack, stack_draw as draw};
use coppercraft_engine::commands::stackup_apply::{Change, Plan};
use coppercraft_engine::stackups::{Row, Stackup, Status};
use coppercraft_model::geom::{Coord, to_mm};
use coppercraft_model::pcb::{self, Ply};
use egui::text::LayoutJob;
use egui::{Align, Align2, Color32, FontId, Label, Layout, Rect, RichText, Sense, Stroke, Ui, UiBuilder, pos2, vec2};
use solidcraft_theme::Tokens;

const TEXT: f32 = 13.0;
const ROW: f32 = 26.0;
/// The list's width, and that of the text beside the drawing: any wider and the drawing of a
/// stackup with an assumed Dk has no room left for its thicknesses.
const LIST: f32 = 436.0;
const FACTS: f32 = 300.0;
const GAP: f32 = 16.0;

pub(super) fn show(p: &mut Picker, b: &pcb::Board, ctx: &egui::Context) -> Act {
    let mut act = Act::default();
    if !egui::Popup::is_any_open(ctx) {
        for (key, by) in [(egui::Key::ArrowDown, 1), (egui::Key::ArrowUp, -1)] {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key)) {
                p.step(by);
            }
        }
    }
    let n = b.stack.copper_count();
    let subtitle = format!("{}, now {n} copper layers, {} mm", b.name, short(b.thickness()));
    let mut typing = false;
    let shown = Popup { id: "stackup_picker", title: "Choose a Stackup", subtitle: &subtitle, size: Size::Panes(740) }.show_modal(ctx, |ui, part| {
        ui.style_mut().override_font_id = Some(FontId::proportional(TEXT));
        match part {
            Part::Body => typing = body(p, b, ui, &mut act),
            Part::Buttons => buttons(p, ui, &mut act),
            Part::Status => status(p, ui),
        }
    });
    act.close |= shown.close;
    act.apply |= shown.enter && !typing;
    act
}

/// Millimetres with no more digits than it takes, to 0.001.
fn short(t: Coord) -> String {
    format!("{}", (to_mm(t) * 1000.0).round() / 1000.0)
}

fn width(w: Option<Coord>, digits: usize) -> String {
    w.map_or("-".into(), |w| format!("{:.digits$}", to_mm(w)))
}

/// `2026-12-24` as 24 Dec 2026.
fn day(iso: &str) -> String {
    let mut f = iso.split('-').map(|x| x.parse::<usize>().unwrap_or(0));
    let (y, m, d) = (f.next().unwrap_or(0), f.next().unwrap_or(0), f.next().unwrap_or(0));
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"].get(m.wrapping_sub(1)).copied().unwrap_or("");
    format!("{d} {month} {y}")
}

fn body(p: &mut Picker, b: &pcb::Board, ui: &mut Ui, act: &mut Act) -> bool {
    let bottom = ui.clip_rect().bottom() - 1.0;
    ui.spacing_mut().item_spacing.y = 12.0;
    // The row takes its height from the ui it is in, and centres each thing in it on that.
    let typing = ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = 30.0;
        filters(p, ui)
    }).inner;
    // A filter changed in this frame shows in this frame.
    p.refresh();
    let area = Rect::from_min_max(ui.cursor().min, pos2(ui.max_rect().right(), bottom));
    ui.allocate_rect(area, Sense::hover());
    let at = area.left() + LIST.min(area.width() * 0.4);
    list(p, &mut ui.new_child(UiBuilder::new().id_salt("list").max_rect(Rect::from_min_max(area.min, pos2(at, area.bottom())))), act);
    if let (Some(c), Some(plan)) = (&p.chosen, p.plan()) {
        page(c, plan, b, &mut ui.new_child(UiBuilder::new().id_salt("page").max_rect(Rect::from_min_max(pos2(at + GAP, area.top()), area.max))));
    }
    typing
}

fn combo<T: PartialEq + Clone>(ui: &mut Ui, id: &str, width: f32, value: &mut T, now: String, choices: impl FnOnce() -> Vec<(T, String)>) {
    ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, Tokens::get().control_border);
    egui::ComboBox::from_id_salt(id).width(width).height(400.0).selected_text(now).show_ui(ui, |ui| {
        for (v, text) in choices() {
            ui.selectable_value(value, v, text);
        }
    });
}

/// The row of filters; true while the search is typed in.
fn filters(p: &mut Picker, ui: &mut Ui) -> bool {
    let any = |v: Vec<(Coord, String)>| std::iter::once((None, "Any".to_string())).chain(v.into_iter().map(|(v, s)| (Some(v), s))).collect::<Vec<_>>();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let name = |ui: &mut Ui, text: &str| drop(ui.add(Label::new(RichText::new(text).color(Tokens::get().text_dim)).selectable(false)));
        name(ui, "Fab");
        let label = |f: &str| if f == ANY { "Any fab".to_string() } else { f.to_string() };
        let mut fab = p.filter.fab.clone().unwrap_or(ANY.into());
        combo(ui, "fab", 150.0, &mut fab, label(&p.filter.fab.clone().unwrap_or(ANY.into())), || std::iter::once(ANY).chain(cat::catalogue().fabs.iter().map(|f| f.name)).map(|f| (f.to_string(), label(f))).collect());
        p.filter.fab = Some(fab);
        ui.add_space(12.0);
        name(ui, "Copper layers");
        either_or(ui, &mut p.filter.layers, &LAYERS);
        ui.add_space(12.0);
        name(ui, "Thickness");
        let mut t = p.filter.thickness;
        let now = t.map_or("Any".into(), |t| format!("{} mm", short(t)));
        combo(ui, "thickness", 90.0, &mut t, now, || any(p.thicknesses().into_iter().map(|t| (t, format!("{} mm", short(t)))).collect()));
        p.filter.thickness = t;
        ui.add_space(12.0);
        name(ui, "Outer copper");
        let mut o = p.filter.outer;
        let now = o.map_or("Any".into(), |o| format!("{o}oz"));
        combo(ui, "outer", 80.0, &mut o, now, || std::iter::once((None, "Any".to_string())).chain(p.weights().into_iter().map(|o| (Some(o), format!("{o}oz")))).collect());
        p.filter.outer = o;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            filter_field(ui, &mut p.filter.search, 174.0, "Search stackups")
        }).inner
    }).inner
}

/// One line of text at `at`, cut to `width`; how wide it came to.
fn put(ui: &Ui, at: egui::Pos2, align: Align2, text: &str, ink: Color32, width: f32) -> f32 {
    let g = egui::WidgetText::from(RichText::new(text).color(ink)).into_galley(ui, Some(egui::TextWrapMode::Truncate), width, FontId::proportional(TEXT));
    let r = align.anchor_size(at, g.size());
    ui.painter().galley(r.min, g, ink);
    r.width()
}

/// Several colours in one run of wrapped text.
fn run(parts: &[(&str, Color32)], width: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    for (text, ink) in parts {
        job.append(text, 0.0, egui::TextFormat::simple(FontId::proportional(TEXT), *ink));
    }
    job.wrap.max_width = width;
    job
}

/// A small tinted label; how wide it came to.
fn tag(ui: &Ui, left: egui::Pos2, status: Status, long: bool) -> f32 {
    let t = Tokens::get();
    let ink = match status {
        Status::Portable | Status::Default => t.form_success,
        Status::Paid | Status::Unsourced => t.warning,
        Status::Standard | Status::Option => t.text_dim,
    };
    let text = if long && status == Status::Standard { "No extra cost" } else { status.text() };
    let g = ui.painter().layout_no_wrap(text.into(), FontId::proportional(12.0), if ink == t.text_dim { t.text } else { ink });
    let r = Rect::from_min_size(pos2(left.x, left.y - 8.5), vec2(g.size().x + 12.0, 17.0));
    ui.painter().rect_filled(r, 4, ink.gamma_multiply(0.2));
    ui.painter().galley(r.center() - g.size() / 2.0, g, ink);
    r.width()
}

/// A number column of the list: its heading, its right edge from the list's, and its text.
type Col = (&'static str, f32, fn(&Stackup) -> String);

fn columns(p: &Picker) -> Vec<Col> {
    let layers: fn(&Stackup) -> String = |s| s.copper().to_string();
    if p.any_fab() {
        return vec![("Layers", 194.0, layers), ("mm", 153.0, |s| short(s.nominal)), ("Outer", 100.0, |s| format!("{}oz", s.outer_oz())), ("Fabs", 55.0, |s| s.made_by.len().to_string())];
    }
    let mut v: Vec<Col> = vec![];
    // One count chosen: no need to repeat it.
    if p.filter.layers.is_none_or(|(a, z)| a != z) {
        v.push(("Layers", 236.0, layers));
    }
    let prepreg = p.rows.iter().all(|s| s.first_gap().1);
    v.push((if prepreg { "Prepreg 1, mm" } else { "L1 to L2, mm" }, 138.0, |s| short(s.first_gap().0)));
    v
}

fn under_list(p: &Picker) -> String {
    let all = cat::catalogue();
    if p.any_fab() {
        let n = all.stackups.iter().filter(|s| s.fab.is_some() && s.status != Status::Unsourced).count();
        return format!("Fabs: how many publish a build this close. For controlled impedance, choose your fab above: {n} stackups from {} fabs.", all.fabs.len());
    }
    let n = p.rows.len();
    let amber = if p.rows.iter().any(|s| s.guessed(0)) { " Amber: worked out with an assumed Dk." } else { "" };
    let fab = all.fabs.iter().find(|f| Some(f.name) == p.filter.fab.as_deref()).map_or("", |f| f.note);
    format!("{n} stackup{}.{amber}{}{fab}", if n == 1 { "" } else { "s" }, if fab.is_empty() { "" } else { " " })
}

fn list(p: &mut Picker, ui: &mut Ui, act: &mut Act) {
    let t = Tokens::get();
    let area = ui.max_rect();
    ui.spacing_mut().item_spacing.y = 0.0;
    if p.rows.is_empty() {
        return nothing(p, ui);
    }
    let note = ui.painter().layout_job(run(&[(&under_list(p), t.text_dim)], area.width()));
    let room = area.height() - ROW - note.size().y - 12.0;
    let height = (p.rows.len() as f32 * ROW).min(room.max(3.0 * ROW));
    let frame = Rect::from_min_size(area.min, vec2(area.width(), height + ROW + 2.0));
    ui.painter().rect(frame, 6, t.dialog_bg, Stroke::new(1.0, t.control_border), egui::StrokeKind::Inside);
    let head = Rect::from_min_size(frame.min, vec2(frame.width(), ROW));
    ui.painter().rect_filled(head.shrink(1.0), egui::CornerRadius { nw: 6, ne: 6, sw: 0, se: 0 }, t.panel_header);
    let cols = columns(p);
    // The 50 ohm column: at the edge, or left of the cost.
    let ohm = if p.any_fab() { 8.0 } else { 95.0 };
    let y = head.center().y;
    put(ui, pos2(head.left() + 9.0, y), Align2::LEFT_CENTER, "Name", t.text_dim, 100.0);
    for (name, x, _) in &cols {
        put(ui, pos2(head.right() - x, y), Align2::RIGHT_CENTER, name, t.text_dim, 100.0);
    }
    put(ui, pos2(head.right() - ohm, y), Align2::RIGHT_CENTER, "50 Ω", t.text_dim, 60.0);
    let names = frame.width() - cols.first().map_or(0.0, |c| c.1) - 9.0 - if cols.len() == 1 { 92.0 } else { 46.0 };
    let mut rows = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(head.left_bottom() + vec2(1.0, 0.0), vec2(frame.width() - 2.0, height))));
    let mut scroll = egui::ScrollArea::vertical().id_salt("stackups").auto_shrink(false).min_scrolled_height(0.0).max_height(height);
    let at = p.chosen.as_ref().and_then(|c| p.rows.iter().position(|s| s.id == c.stackup.id));
    if let Some(i) = at.filter(|_| std::mem::take(&mut p.reveal)) {
        let now: f32 = ui.data(|d| d.get_temp(ui.scope_id().with("top"))).unwrap_or(0.0);
        // Move no further than it takes to see it.
        scroll = scroll.vertical_scroll_offset(now.clamp(((i + 1) as f32 * ROW - height).max(0.0), i as f32 * ROW));
    }
    let shown = scroll.show_rows(&mut rows, ROW, p.rows.len(), |ui, range| {
        for i in range {
            let s = p.rows[i];
            let (r, press) = ui.allocate_exact_size(vec2(frame.width() - 2.0, ROW), Sense::click());
            let on = Some(i) == at;
            press.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, on, s.name));
            let fill = if on { t.accent_soft } else if press.hovered() { t.hover } else if i % 2 == 1 { t.panel_header.gamma_multiply(0.5) } else { Color32::TRANSPARENT };
            ui.painter().rect_filled(r, 0, fill);
            let y = r.center().y;
            put(ui, pos2(r.left() + 8.0, y), Align2::LEFT_CENTER, s.name, t.text, names);
            for (_, x, text) in &cols {
                put(ui, pos2(r.right() + 1.0 - x, y), Align2::RIGHT_CENTER, &text(s), t.text, 100.0);
            }
            let ink = if s.guessed(0) && !p.any_fab() { t.warning } else { t.text };
            put(ui, pos2(r.right() + 1.0 - ohm, y), Align2::RIGHT_CENTER, &width(p.width(s), 2), ink, 60.0);
            if !p.any_fab() && s.status != Status::Standard {
                tag(ui, pos2(r.right() - 78.0, y), s.status, false);
            }
            if press.clicked() || press.double_clicked() {
                p.choose(s);
            }
            // The plan for a row chosen in this frame is not there yet: the first click made it.
            act.apply |= press.double_clicked() && on;
            press.on_hover_text(s.title());
        }
    });
    let id = ui.scope_id().with("top");
    ui.data_mut(|d| d.insert_temp(id, shown.state.clamped_offset().y));
    ui.painter().galley(frame.left_bottom() + vec2(0.0, 8.0), note, t.text_dim);
}

/// An empty list, and the fabs where the same filters find something.
fn nothing(p: &mut Picker, ui: &mut Ui) {
    let t = Tokens::get();
    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
    let fab = p.filter.fab.as_deref().filter(|f| *f != ANY).map_or("No portable stackup".into(), |f| format!("No {f} stackup"));
    ui.label(format!("{fab} matches these filters."));
    if p.elsewhere.is_empty() {
        ui.label(RichText::new("No other fab here has one either. Set a filter back to All or Any.").color(t.text_dim));
    } else {
        ui.label(RichText::new("These fabs have some:").color(t.text_dim));
        ui.horizontal_wrapped(|ui| {
            for (f, n) in p.elsewhere.clone() {
                if button(ui, &format!("{f} ({n})")).clicked() {
                    p.filter.fab = Some(f.into());
                }
            }
        });
    }
    if button(ui, "Clear Filters").clicked() {
        p.filter = cat::Filter { fab: p.filter.fab.take(), ..Default::default() };
    }
}

/// The chosen stackup: its name, drawing and facts, and at the foot what it does to the board.
fn page(c: &Chosen, plan: &Plan, b: &pcb::Board, ui: &mut Ui) {
    let t = Tokens::get();
    let (area, s) = (ui.max_rect(), c.stackup);
    let y = area.top() + 9.0;
    let g = ui.painter().layout_no_wrap(s.name.into(), FontId::proportional(15.0), t.text);
    let mut x = area.left() + g.size().x + 10.0;
    ui.painter().galley(pos2(area.left(), y - g.size().y / 2.0), g, t.text);
    x += tag(ui, pos2(x, y), s.status, true) + 10.0;
    put(ui, pos2(x, y), Align2::LEFT_CENTER, s.purpose, t.text_dim, area.right() - x);

    let foot = on_this_board(plan, ui);
    let mid = Rect::from_min_max(pos2(area.left(), area.top() + 24.0), pos2(area.right(), foot - 12.0));
    let drawn = draw::Drawn::new(b, &plan.stack);
    let layers = &drawn.stack.layers;
    let assumed = draw::Assumed::new(layers, &s.assumed());
    let room = vec2(mid.width() - FACTS - 20.0, mid.height());
    let lay = draw::fit(ui, layers, &[], room, 16.0, true, &assumed);
    if let Some(lay) = &lay {
        let finished: Coord = plan.stack.thickness();
        draw::paint(&ui.painter_at(Rect::from_min_size(mid.min, lay.size)), mid.min, lay, layers, &stack::colors(b, &drawn.stack, assumed), true, &len_text(finished, true), None, None);
    }
    let left = if lay.is_some() { mid.right() - FACTS } else { mid.left() };
    let mut ui = ui.new_child(UiBuilder::new().id_salt("facts").max_rect(Rect::from_min_max(pos2(left, mid.top()), mid.max)));
    egui::ScrollArea::vertical().id_salt("facts").auto_shrink(false).show(&mut ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.set_width(FACTS.min(mid.width()) - 8.0);
        widths(c, ui);
        if s.status == Status::Portable { made_by(c, ui) } else { source(s, ui) }
    });
}

/// A line of the facts: cells at their left (`false`) or right edge.
fn line(ui: &mut Ui, cells: &[(f32, bool, &str, Color32)]) -> Rect {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    for (x, right, text, ink) in cells {
        put(ui, pos2(r.left() + x, r.center().y), if *right { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER }, text, *ink, r.width());
    }
    r
}

fn dim(ui: &mut Ui, text: &str) {
    ui.add(Label::new(RichText::new(text).color(Tokens::get().text_dim)).wrap());
}

fn warn(ui: &mut Ui, parts: &[(&str, Color32)]) {
    ui.add_space(10.0);
    ui.horizontal_top(|ui| {
        mark(ui, Mark::Warning, 16.0);
        ui.add(Label::new(run(parts, ui.available_width())).wrap());
    });
}

fn widths(c: &Chosen, ui: &mut Ui) {
    let t = Tokens::get();
    let (s, end) = (c.stackup, ui.available_width());
    let ours = s.status == Status::Portable;
    let across = ours && c.across.iter().any(Option::is_some);
    let last = match c.inner {
        _ if across => "Outer, across fabs".to_string(),
        Some((i, _)) => format!("Inner (L{}, L{})", i + 1, s.copper() - i),
        None => String::new(),
    };
    let outer = if last.is_empty() { end } else if across { end - 144.0 } else { end - 122.0 };
    let ink = |i: usize| if !ours && s.guessed(i) { t.warning } else { t.text };
    line(ui, &[(0.0, false, "Track widths, mm", t.text_dim), (outer, true, "Outer", t.text_dim), (end, true, &last, t.text_dim)]);
    for (i, name) in ["50 Ω single", "90 Ω pair", "100 Ω pair"].into_iter().enumerate() {
        let (text, colour) = match (across, c.inner) {
            (true, _) => (c.across[i].map_or("-".into(), |(a, z)| if width(Some(a), 3) == width(Some(z), 3) { width(Some(a), 3) } else { format!("{} to {}", width(Some(a), 3), width(Some(z), 3)) }), t.text_dim),
            (_, Some((n, w))) => (width(w[i], 3), ink(n)),
            _ => (String::new(), t.text),
        };
        line(ui, &[(0.0, false, name, t.text), (outer, true, &width(c.outer[i], 3), ink(0)), (end, true, &text, colour)]);
    }
    ui.add_space(4.0);
    let planes: Vec<String> = s.planes().iter().map(|k| format!("L{}", k + 1)).collect();
    dim(ui, &format!("Pair gap 0.15 mm, no mask{}{}.", if planes.is_empty() { "" } else { ", planes on " }, planes.join(", ")));
}

/// A portable stackup: how far to trust its impedance, and the fabs' own builds of it.
fn made_by(c: &Chosen, ui: &mut Ui) {
    let t = Tokens::get();
    warn(ui, &[(c.stackup.impedance, t.text), (" Dk values are assumed.", t.warning)]);
    if c.made_by.is_empty() {
        return;
    }
    ui.add_space(12.0);
    let end = ui.available_width();
    let fab = |s: &Stackup| s.fab.unwrap_or("");
    let wide = |text: &str| ui.painter().layout_no_wrap(text.into(), FontId::proportional(TEXT), t.text).size().x;
    let x = c.made_by.iter().map(|m| wide(fab(m.0))).fold(wide("Made by"), f32::max).min(130.0) + 18.0;
    line(ui, &[(0.0, false, "Made by", t.text_dim), (x, false, "Their stackup", t.text_dim), (end, true, "Difference", t.text_dim)]);
    for (s, off) in &c.made_by {
        let r = line(ui, &[(0.0, false, fab(s), t.text), (end, true, &format!("{off} %"), t.text_dim)]);
        link(ui, Rect::from_min_max(pos2(r.left() + x, r.top()), pos2(r.right() - 62.0, r.bottom())), s.name, s.source);
    }
    ui.add_space(4.0);
    dim(ui, &format!("Read from the fabs' own pages on {}.", day(cat::catalogue().read)));
}

fn link(ui: &mut Ui, at: Rect, text: &str, url: &str) {
    let mut ui = ui.new_child(UiBuilder::new().id_salt((text, at.top() as i32)).max_rect(at).layout(Layout::left_to_right(Align::Center)));
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
    ui.hyperlink_to(text, url).on_hover_text(url);
}

/// The Dk values the fab leaves out: which plies, and the value when there is one.
fn missing(s: &Stackup) -> (String, Option<f64>) {
    let mut plies: Vec<(String, f64)> = vec![];
    for r in s.dielectrics() {
        if let Row::Dielectric { ply, dk, assumed: true, glass, .. } = r {
            let name = if *ply == Ply::Core { "the core".to_string() } else if glass.is_empty() { "the prepreg".into() } else { format!("{glass} prepreg") };
            if !plies.contains(&(name.clone(), *dk)) {
                plies.push((name, *dk));
            }
        }
    }
    let mut names: Vec<&str> = plies.iter().map(|x| x.0.as_str()).collect();
    names.dedup();
    let last = names.pop().unwrap_or("");
    let text = if names.is_empty() { last.to_string() } else { format!("{} and {last}", names.join(", ")) };
    (text, plies.first().filter(|_| plies.len() == 1).map(|x| x.1))
}

/// A fab's stackup: where it was read, and what the page leaves out.
fn source(s: &Stackup, ui: &mut Ui) {
    let t = Tokens::get();
    let fab = s.fab.unwrap_or("The fab");
    if s.status == Status::Unsourced {
        warn(ui, &[("There is no published source for this stackup. ", t.text), ("Every value is assumed", t.warning), (", so check them with the fab before you order.", t.text)]);
        return;
    }
    ui.add_space(12.0);
    dim(ui, "Source");
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    link(ui, r, s.source.trim_start_matches("https://").trim_start_matches("www."), s.source);
    dim(ui, &format!("Read {}. The plies add up to {} mm.", day(cat::catalogue().read), short(s.thickness())));
    // A missing Dk is said in full below.
    if !s.note.is_empty() && !s.note.starts_with("the page gives no Dk") {
        ui.add_space(6.0);
        dim(ui, &sentence(s.note));
    }
    if !s.assumed().is_empty() {
        let (plies, dk) = missing(s);
        let value = dk.map_or("The values in amber are assumed".into(), |dk| format!("{dk:.2} is assumed"));
        warn(ui, &[(&format!("{fab} gives no Dk for {plies}. "), t.text), (&value, t.warning), (", so check the widths with the fab before you order.", t.text)]);
    }
}

/// The engine's own list of changes in a box at the foot of the page; where its top edge is.
fn on_this_board(plan: &Plan, ui: &mut Ui) -> f32 {
    let t = Tokens::get();
    let area = ui.max_rect();
    let blocked = !plan.blocked.is_empty();
    let lines: Vec<_> = plan.changes.iter().map(|(k, text)| (*k, ui.painter().layout_job(run(&[(text, t.text)], area.width() - 50.0)))).collect();
    let height = 34.0 + lines.iter().map(|l| l.1.size().y.max(16.0) + 7.0).sum::<f32>() + 5.0;
    let r = Rect::from_min_max(pos2(area.left(), area.bottom() - height), area.max);
    let (fill, edge) = if blocked { (t.error.gamma_multiply(0.15), t.error.gamma_multiply(0.6)) } else { (t.panel_header.gamma_multiply(0.4), t.control_border) };
    ui.painter().rect(r, 6, fill, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
    put(ui, r.min + vec2(13.0, 19.0), Align2::LEFT_CENTER, "On this board", t.text_dim, 200.0);
    let mut y = r.top() + 34.0;
    for (kind, text) in lines {
        let sign = match kind {
            Change::Kept => Mark::Checked,
            Change::Added => Mark::Added,
            Change::Removed => Mark::Removed,
            Change::Changed => Mark::Changed,
            Change::Warning => Mark::Warning,
        };
        let h = text.size().y;
        mark(&mut ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(pos2(r.left() + 13.0, y), vec2(16.0, 16.0)))), sign, 16.0);
        ui.painter().galley(pos2(r.left() + 37.0, y + (16.0 - h).max(0.0) / 2.0), text, t.text);
        y += h.max(16.0) + 7.0;
    }
    r.top()
}

fn buttons(p: &Picker, ui: &mut Ui, act: &mut Act) {
    act.apply |= main_button(ui, "Use This Stackup", p.can_apply()).clicked();
    if let Some(plan) = p.plan().filter(|x| !x.blocked.is_empty()) {
        let what = in_the_way(plan).1.replace("polygon", "Polygon").replace("object", "Object");
        act.show = button(ui, &format!("Show {what}")).on_hover_text("Close this, and select them on the board").clicked();
    }
    act.close = button(ui, "Cancel").clicked();
}

fn status(p: &Picker, ui: &mut Ui) {
    let t = Tokens::get();
    let job = match p.plan() {
        Some(x) if !x.blocked.is_empty() => {
            let (ids, what) = in_the_way(x);
            run(&[("Nothing has changed.", t.error), (&format!(" {what} {} in the way.", if ids.len() == 1 { "is" } else { "are" }), t.text_dim)], f32::INFINITY)
        }
        Some(_) => run(&[("One undo step.", t.text_dim)], f32::INFINITY),
        None => return,
    };
    ui.add(Label::new(job).selectable(false).truncate());
}
