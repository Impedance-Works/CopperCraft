//! The tool bar of the sheet, the board and the part editor: a strip that hangs from the top edge
//! of the document. The tool in use is copper, a button that would do nothing now is dimmed, and
//! the corner mark of a button opens the list of its tools.

use super::tools::Tool;
use super::{DocKind, Shell, docking, icons, keys, outline, soon};
use coppercraft_engine::Sel;
use egui::epaint::Shadow;
use egui::{Align2, Color32, CornerRadius, FontId, Id, Pos2, Rect, RectAlign, Response, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, pos2, vec2};

/// A button is this wide and high; one with a list gives its right end to the corner mark.
const CELL: egui::Vec2 = vec2(36.0, 32.0);
const CORNER: f32 = 11.0;
/// The radius of the two lower corners of the strip, which is also the room at its ends.
const CUT: f32 = 11.0;
const SPLIT: f32 = 9.0;
const ICON: f32 = 20.0;
const LIST_WIDTH: f32 = 256.0;

struct Look {
    fill: Color32,
    edge: Color32,
    split: Color32,
    pointed: Color32,
    ink: Color32,
    mark: Color32,
    quiet: Color32,
    dim: Color32,
    /// The ink of the tool in use, and the line under it.
    hot: Color32,
    copper: Color32,
}

impl Look {
    fn of(ui: &Ui) -> Self {
        let t = solidcraft_theme::Tokens::get();
        let c = Color32::from_rgb;
        if ui.visuals().dark_mode {
            Self { fill: t.toolbar, edge: c(89, 98, 122), split: c(69, 76, 91), pointed: c(69, 78, 96), ink: t.text, mark: c(185, 193, 207), quiet: c(170, 178, 192), dim: c(109, 118, 135), hot: icons::hot(), copper: icons::copper() }
        } else {
            Self { fill: t.toolbar, edge: c(140, 149, 164), split: c(200, 206, 216), pointed: c(214, 221, 232), ink: t.text, mark: c(84, 93, 108), quiet: c(88, 97, 112), dim: c(160, 167, 178), hot: icons::hot(), copper: icons::copper() }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Face<'a> {
    Icon(&'a str),
    Text(&'a str),
    Split,
}

/// One button of the strip, or the line between two groups.
pub(super) struct Cell<'a> {
    pub face: Face<'a>,
    /// What a screen reader calls it.
    pub name: &'a str,
    pub tip: String,
    /// The name of its list, for a button with more than one tool.
    pub list: Option<&'a str>,
    pub on: bool,
    pub able: bool,
    pub built: bool,
}

impl<'a> Cell<'a> {
    pub fn new(face: Face<'a>, name: &'a str, tip: impl Into<String>) -> Self {
        Self { face, name, tip: tip.into(), list: None, on: false, able: true, built: true }
    }

    pub fn split() -> Self {
        Self::new(Face::Split, "", "")
    }

    pub fn on(self, on: bool) -> Self {
        Self { on, ..self }
    }
}

/// The buttons in rows no wider than `room`: for each row the place of each cell in it, and its
/// width with its ends. A line between groups is left out where a row begins or ends.
fn rows(widths: &[(f32, bool)], room: f32) -> Vec<(Vec<(usize, f32)>, f32)> {
    let mut out: Vec<(Vec<(usize, f32)>, f32)> = vec![];
    let (mut x, mut split) = (0.0, None);
    for (i, &(w, is_split)) in widths.iter().enumerate() {
        if is_split {
            split = (x > 0.0).then_some((i, w));
            continue;
        }
        let gap = split.map_or(0.0, |(_, w)| w);
        if out.is_empty() || x + gap + w + CUT + 1.0 > room && x > 0.0 {
            out.push((vec![], 0.0));
            (x, split) = (CUT + 1.0, None);
        }
        let Some(row) = out.last_mut() else { continue };
        if let Some((i, w)) = split.take() {
            row.0.push((i, x));
            x += w;
        }
        row.0.push((i, x));
        x += w;
        row.1 = x + CUT + 1.0;
    }
    out
}

/// The outline of a strip that fills `r`, from its upper left corner round the bottom.
fn outline_of(r: Rect) -> Vec<Pos2> {
    let c = CUT.min(r.height() / 2.0);
    // A quarter circle round `x`, `from` a right angle on, in steps too short to see.
    let bend = |x: f32, from: f32| (0..=12).map(move |i| pos2(x, r.bottom() - c) + c * Vec2::angled((from - i as f32 / 12.0) * std::f32::consts::FRAC_PI_2));
    std::iter::once(r.left_top()).chain(bend(r.left() + c, 2.0)).chain(bend(r.right() - c, 1.0)).chain([r.right_top()]).collect()
}

/// A hanging strip: shadow, fill and edge. Its top edge is only drawn when `closed`.
fn ground(r: Rect, look: &Look, closed: bool) -> Shape {
    let cut = CornerRadius { nw: 0, ne: 0, sw: CUT as u8, se: CUT as u8 };
    let shadow = Shadow { offset: [0, 3], blur: 5, spread: 0, color: Color32::from_black_alpha(0x77) };
    let edge = outline_of(r.shrink2(vec2(0.5, 0.0)).with_max_y(r.bottom() - 0.5));
    let stroke = Stroke::new(1.0, look.edge);
    let line = if closed { Shape::closed_line(edge.clone(), stroke) } else { Shape::line(edge.clone(), stroke) };
    Shape::Vec(vec![shadow.as_shape(r, cut).into(), Shape::convex_polygon(edge, look.fill, Stroke::NONE), line])
}

/// Hang `cells` from the top of the part of `canvas` no panel covers. `each` gets the response of
/// every button, the one of its corner mark, and the place its list hangs from.
pub(super) fn strip(ctx: &egui::Context, id: Id, canvas: Rect, cells: &[Cell], mut each: impl FnMut(&mut Ui, usize, Response, Option<Response>, Rect)) {
    let free = docking::bar_area(canvas);
    let font = FontId::proportional(13.0);
    let widths: Vec<(f32, bool)> = cells
        .iter()
        .map(|c| match c.face {
            Face::Icon(_) => (CELL.x, false),
            Face::Text(t) => (ctx.fonts_mut(|f| f.layout_no_wrap(t.into(), font.clone(), Color32::WHITE).size().x).ceil() + 16.0, false),
            Face::Split => (SPLIT, true),
        })
        .collect();
    let rows = rows(&widths, free.width() - 10.0);
    let width = rows.iter().map(|r| r.1).fold(0.0, f32::max);
    // On whole pixels, so its lines stay sharp.
    let at = pos2((free.center().x - width / 2.0).round(), free.top());
    egui::Area::new(id).fixed_pos(at).constrain(false).fade_in(false).order(egui::Order::Foreground).show(ctx, |ui| {
        // Neither the strip nor its shadow is drawn over the tabs it hangs from.
        ui.set_clip_rect(canvas);
        let (all, _) = ui.allocate_exact_size(vec2(width, CELL.y * rows.len() as f32 + 1.0), Sense::hover());
        let look = Look::of(ui);
        let strips: Vec<Rect> = rows.iter().enumerate().map(|(n, row)| Rect::from_min_size(pos2((all.center().x - row.1 / 2.0).round(), all.top() + CELL.y * n as f32), vec2(row.1, CELL.y + 1.0))).collect();
        for (n, r) in strips.iter().enumerate().rev() {
            ui.painter().add(ground(*r, &look, n > 0));
        }
        for ((places, _), strip) in rows.iter().zip(&strips) {
            for &(i, x) in places {
                let r = Rect::from_min_size(strip.min + vec2(x, 0.0), vec2(widths[i].0, CELL.y));
                if let Some((button, corner)) = cell(ui, r, &cells[i], &look, &font) {
                    each(ui, i, button, corner, Rect::from_x_y_ranges(r.x_range(), strip.top()..=strip.bottom() - 1.0));
                }
            }
        }
    });
}

/// Draw a button in `r`. All of it but the corner runs the tool; the corner is as high as the
/// strip, so the small mark in it is easy to hit.
fn cell(ui: &mut Ui, r: Rect, c: &Cell, look: &Look, font: &FontId) -> Option<(Response, Option<Response>)> {
    if matches!(c.face, Face::Split) {
        ui.painter().vline(r.center().x, r.top()..=r.bottom(), Stroke::new(1.0, look.split));
        return None;
    }
    let id = ui.scope_id().with((c.list.unwrap_or(c.name), "tool"));
    let (left, right) = r.split_left_right_at_x(r.right() - CORNER);
    let button = ui.interact(if c.list.is_some() { left } else { r }, id, Sense::click());
    let corner = c.list.map(|_| ui.interact(right, id.with("corner"), Sense::click()));
    button.widget_info(|| WidgetInfo::selected(egui::Role::Button, c.able, c.on, c.name));
    if let (Some(corner), Some(list)) = (&corner, c.list) {
        corner.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, format!("{list} tools")));
    }
    let p = ui.painter();
    if button.hovered() || corner.as_ref().is_some_and(Response::hovered) {
        p.rect_filled(r, 0.0, look.pointed);
    }
    let ink = |usual| if !c.able { look.dim } else if c.on { look.hot } else { usual };
    match c.face {
        // The icon stands where the mark leaves room for it, in a button without one too.
        Face::Icon(name) => icons::paint(p, Rect::from_center_size(r.center() - vec2(3.0, 0.0), vec2(ICON, ICON)), name, ink(look.ink)),
        Face::Text(t) => drop(p.text(r.center(), Align2::CENTER_CENTER, t, font.clone(), ink(look.ink))),
        Face::Split => {}
    }
    if corner.is_some() {
        let at = r.right_bottom() - vec2(3.0, 5.0);
        p.add(Shape::convex_polygon(vec![at - vec2(0.0, 6.0), at, at - vec2(6.0, 0.0)], ink(look.mark), Stroke::NONE));
    }
    if c.on {
        let (a, b, y) = (r.left() + 4.0, r.right() - 4.0, r.bottom());
        p.add(Shape::convex_polygon(vec![pos2(a + 3.0, y - 3.0), pos2(b - 3.0, y - 3.0), pos2(b, y), pos2(a, y)], look.copper, Stroke::NONE));
    }
    if !c.built {
        // A dot marks a tool that is not built yet.
        p.circle_filled(r.right_top() + vec2(-7.0, 7.0), 2.5, solidcraft_theme::Tokens::get().accent);
    }
    for (response, r) in [(Some(&button), left), (corner.as_ref(), right)] {
        if response.is_some_and(Response::has_focus) {
            p.rect_stroke(if c.list.is_some() { r } else { button.rect }, 2.0, Stroke::new(1.5, solidcraft_theme::Tokens::get().accent), StrokeKind::Inside);
        }
    }
    Some((button.on_hover_text(&c.tip), corner.map(|r| r.on_hover_text(format!("{} tools", c.list.unwrap_or_default())))))
}

/// One tool in the list of a button.
struct Entry<'a> {
    node: &'a outline::Node,
    command: &'a str,
    on: bool,
    built: bool,
    /// Why it would do nothing now.
    why: Option<&'static str>,
}

impl Entry<'_> {
    fn tip(&self) -> String {
        let label = &self.node.label;
        match self.why {
            Some(why) => format!("{label}\n{why}"),
            None => format!("{label}{}", if self.built { "" } else { " (Soon)" }),
        }
    }
}

/// The list of a button, in the strip's own look. Returns the entry chosen.
fn list(ui: &mut Ui, title: &str, entries: &[Entry], shortcut: impl Fn(&str) -> Option<String>) -> Option<usize> {
    let look = Look::of(ui);
    let back = ui.painter().add(Shape::Noop);
    let (font, small) = (FontId::proportional(13.5), FontId::proportional(11.5));
    let wide = |ui: &Ui, s: &str| ui.painter().layout_no_wrap(s.into(), font.clone(), look.ink).size().x;
    let need = |e: &Entry| 62.0 + wide(ui, &e.node.label) + shortcut(e.command).map_or(0.0, |k| wide(ui, &k)) + if e.built { 0.0 } else { 46.0 };
    let width = entries.iter().map(need).fold(LIST_WIDTH, f32::max).ceil();
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.add_space(3.0);
    let (head, _) = ui.allocate_exact_size(vec2(width, 20.0), Sense::hover());
    ui.painter().text(pos2(head.left() + 12.0, head.center().y), Align2::LEFT_CENTER, title, small, look.quiet);
    let mut chosen = None;
    for (i, e) in entries.iter().enumerate() {
        let (r, row) = ui.allocate_exact_size(vec2(width, 22.0), Sense::click());
        row.widget_info(|| WidgetInfo::selected(egui::Role::Button, e.why.is_none(), e.on, &e.node.label));
        let p = ui.painter();
        if row.hovered() || row.has_focus() {
            let r = r.shrink2(vec2(1.0, 0.0));
            p.rect_filled(r, 0.0, look.pointed);
            p.rect_filled(r.with_max_x(r.left() + 3.0), 0.0, look.copper);
        }
        let ink = if e.why.is_some() || !e.built { look.dim } else if e.on { look.hot } else { look.ink };
        icons::paint(p, Rect::from_center_size(pos2(r.left() + 20.0, r.center().y), vec2(16.0, 16.0)), e.node.attr("icon").unwrap_or("box"), ink);
        p.text(pos2(r.left() + 36.0, r.center().y), Align2::LEFT_CENTER, &e.node.label, font.clone(), ink);
        let mut right = r.right() - 12.0;
        if !e.built {
            right -= soon::pill(ui, right, r.center().y) + 8.0;
        }
        if let Some(keys) = shortcut(e.command) {
            ui.painter().text(pos2(right, r.center().y), Align2::RIGHT_CENTER, keys, font.clone(), look.quiet);
        }
        let row = if let Some(why) = e.why { row.on_hover_text(why) } else { row };
        if row.clicked() && e.why.is_none() {
            chosen = Some(i);
        }
    }
    ui.add_space(8.0);
    ui.painter().set(back, ground(ui.min_rect(), &look, true));
    chosen
}

/// Open the group once after a hold. The subsequent release belongs to the popup,
/// so it must not dispatch the primary tool or dismiss the menu.
pub(super) fn hold(ui: &Ui, response: &Response) -> (bool, bool) {
    const HOLD_SECONDS: f64 = 0.6;
    let id = response.id.with("tool_hold");
    let prior = ui.data(|data| data.get_temp::<(f64, bool)>(id));
    let (down, now) = ui.input(|input| {
        // Egui can stop tracking a potential click after its timeout while the
        // button is still held. Once acquired, track the physical button state.
        let owned = prior.is_some() || response.is_pointer_button_down_on();
        (owned && input.pointer.primary_down(), input.time)
    });
    if !down {
        ui.data_mut(|data| data.remove::<(f64, bool)>(id));
        return (prior.is_some_and(|(_, held)| held), false);
    }
    let (start, held) = prior.unwrap_or((now, false));
    let left = start + HOLD_SECONDS - now;
    let just_held = !held && left <= 0.0;
    if !held && !just_held {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(left));
    }
    ui.data_mut(|data| data.insert_temp(id, (start, held || just_held)));
    (held || just_held, just_held)
}

/// The one name of a command that the sheet and the board each have an id for.
pub(super) fn same(command: &str) -> &str {
    match command {
        "sch.move.move" => "edit.move.move",
        "sch.move.drag" => "edit.move.drag",
        "sch.move.selection" => "edit.move.move_selection",
        c => c,
    }
}

/// What the bar keeps between frames.
#[derive(Default)]
pub(super) struct State {
    /// The command that started the tool in use, which tells apart those with one tool behind them.
    started: String,
    /// The board and selection last looked at, and whether a part of that board is in it.
    parts: Option<(u64, usize, Vec<Sel>, bool)>,
    /// A test collects here what the bar asks for, in place of running it.
    #[cfg(test)]
    asked: Option<Vec<String>>,
}

impl Shell {
    pub(super) fn active_bar_overlay(&mut self, ui: &mut Ui, canvas: Rect) {
        let part = self.bar_part();
        let (name, bar) = self.bar();
        let id = Id::unique(("active_bar", name));
        let (keys, context): (&keys::Keys, _) = (&self.keys, self.context());
        let mut chosen: Option<String> = None;
        let (mut cells, mut groups) = (vec![], vec![]);
        for group in bar {
            if group.separator {
                cells.push(Cell::split());
                groups.push((Id::NULL, 0, vec![]));
                continue;
            }
            let nodes = if group.children.is_empty() { std::slice::from_ref(group) } else { &group.children[..] };
            let entries: Vec<Entry> = nodes
                .iter()
                .filter(|n| !n.separator)
                .map(|node| {
                    let command = node.command.as_deref().unwrap_or_default();
                    Entry { node, command, on: self.bar_runs(node), built: soon::is_built_in(command, context), why: self.bar_refuses(command, part) }
                })
                .collect();
            let saved_id = id.with(("primary_tool", &group.label));
            let saved = ui.data(|d| d.get_temp::<String>(saved_id));
            // The tool in use, which lights the group however it was started.
            let on = |started: bool| entries.iter().position(|e| e.on && (!started || same(e.command) == self.bar.started));
            let used = on(true).or_else(|| on(false));
            // The button itself shows only what its own list picked, else its first tool.
            let shown = entries.iter().position(|e| saved.as_deref() == Some(e.command)).unwrap_or(0);
            let Some(e) = entries.get(shown) else { continue };
            let list = (entries.len() > 1).then_some(group.label.as_str());
            cells.push(Cell { list, on: used.is_some(), able: e.why.is_none(), built: e.built, ..Cell::new(Face::Icon(e.node.attr("icon").unwrap_or("box")), &e.node.label, e.tip()) });
            groups.push((saved_id, shown, entries));
        }
        strip(ui.ctx(), id, canvas, &cells, |ui, i, button, corner, from| {
            let (saved_id, shown, entries) = &groups[i];
            let (held, just_held) = if corner.is_some() { hold(ui, &button) } else { (false, false) };
            if button.clicked() && !held && cells[i].able {
                chosen = Some(entries[*shown].command.to_string());
            }
            let Some(corner) = corner else { return };
            let open = if button.secondary_clicked() || corner.secondary_clicked() || just_held {
                Some(egui::SetOpenCommand::Bool(true))
            } else if corner.clicked() {
                Some(egui::SetOpenCommand::Toggle)
            } else {
                None
            };
            let close = if held { egui::PopupCloseBehavior::IgnoreClicks } else { egui::PopupCloseBehavior::CloseOnClickOutside };
            let title = cells[i].list.unwrap_or_default();
            let popup = egui::Popup::menu(&corner).open_memory(open).close_behavior(close).anchor(from).align(RectAlign::BOTTOM_START).align_alternatives(&[RectAlign::BOTTOM_END]).gap(0.0);
            popup.frame(egui::Frame::NONE).accessible_name(format!("{title} tools")).show(|ui| {
                let Some(e) = list(ui, title, entries, |c| keys.shortcut(c, context)).map(|n| &entries[n]) else { return };
                if e.built {
                    ui.data_mut(|d| d.insert_temp(*saved_id, e.command.to_string()));
                }
                chosen = Some(e.command.to_string());
                ui.close();
            });
        });
        if let Some(c) = chosen {
            #[cfg(test)]
            if let Some(asked) = &mut self.bar.asked {
                return asked.push(c);
            }
            self.dispatch(&c);
        }
    }

    /// The bar of the active document, and its name.
    fn bar(&self) -> (&'static str, &[outline::Node]) {
        if self.kind() == DocKind::Schematic {
            ("schematic", &self.ui.sch_bar)
        } else if self.plan_on() {
            ("planning", &self.ui.plan_bar)
        } else {
            ("pcb", &self.ui.pcb_bar)
        }
    }

    /// Remember `command` when it is a tool of the bar and that tool now runs.
    pub(super) fn bar_started(&mut self, command: &str) {
        let command = same(command);
        let tools = || self.bar().1.iter().flat_map(|g| &g.children);
        if tools().any(|n| n.command.as_deref().map(same) == Some(command) && self.bar_runs(n)) {
            self.bar.started = command.into();
        }
    }

    /// Whether the tool in use is the bar's `node`, however it was started.
    fn bar_runs(&self, node: &outline::Node) -> bool {
        let (command, label) = (same(node.command.as_deref().unwrap_or_default()), node.label.trim_end_matches("..."));
        if let Some(name) = self.mode_name().or_else(|| self.sch_tool_name()) {
            return match name {
                "Select Inside Area" => command == "edit.select.inside_area",
                "Select Connection" => command == "edit.select.connection",
                _ => name == label,
            };
        }
        let sheet = self.kind() == DocKind::Schematic;
        match &self.tool {
            Tool::Select if self.opts.carry == 0 => false,
            // On a sheet only Drag keeps the wires on; on a board only Move Selection leaves them.
            Tool::Select => match command {
                "edit.move.move" => !sheet && !self.opts.plain_move || sheet && !self.ssnap.keep,
                "edit.move.drag" => if sheet { self.ssnap.keep } else { !self.opts.plain_move },
                "edit.move.move_selection" => if sheet { !self.ssnap.keep } else { self.opts.plain_move },
                _ => false,
            },
            Tool::PlacePart { .. } => matches!(command, "sch.place.part" | "pcb.place.component"),
            Tool::Power { .. } => command.starts_with("sch.place.power"),
            Tool::Junction => command == "sch.place.manual_junction",
            Tool::Shape { rect, .. } => command.ends_with(if *rect { ".define_from_rectangle" } else { ".redefine_board_shape" }),
            Tool::Pick { area: 0, .. } => command == "edit.select.inside_area",
            Tool::Dimension { .. } => label == self.dimtool.kind.title(),
            tool => tool.name() == label,
        }
    }

    /// Whether a part of the board on screen is selected. Looked up when the selection changes.
    fn bar_part(&mut self) -> bool {
        let Some(board) = self.board_index() else { return false };
        let (edits, sel) = (self.session.edits, &self.session.selection);
        if let Some((e, b, s, part)) = &self.bar.parts && (*e, *b) == (edits, board) && s == sel {
            return *part;
        }
        let ids: std::collections::HashSet<u64> = sel.iter().filter_map(|s| if let Sel::Board { board: b, id } = s { (*b == board).then_some(*id) } else { None }).collect();
        let part = !ids.is_empty() && self.session.project.boards.get(board).is_some_and(|b| b.components.iter().any(|c| ids.contains(&c.id.0)));
        self.bar.parts = Some((edits, board, sel.clone(), part));
        part
    }

    /// Why `command` would do nothing now, in the words of its button's tooltip. Only for what the
    /// app already knows; `part` says whether a part of the board is selected.
    fn bar_refuses(&self, command: &str, part: bool) -> Option<&'static str> {
        let n = self.session.selection.len();
        let one = "Select one or more objects first";
        match command {
            "edit.align.align_to_grid" => (n < 1).then_some(one),
            "edit.align.distribute_horizontally" | "edit.align.distribute_vertically" => (n < 3).then_some("Select three or more objects first"),
            c if c.starts_with("edit.align.") => (n < 2).then_some("Select two or more objects first"),
            // These also turn what is being placed or moved, and a part's text picked on a sheet.
            "edit.rotate" | "edit.mirror_x" | "edit.mirror_y" => (n < 1 && !self.tool_active() && self.st.tool.is_none() && self.st.part_text.is_none()).then_some(one),
            "edit.move.flip_selection" => (!part).then_some("Select the parts to flip first"),
            "pcb.route.fanout.component" => (!part).then_some("Select the part to fan out first"),
            "edit.select.connected_copper" => (n < 1).then_some("Select a track, via or pad first"),
            "reports.measure_selected_objects" => (n < 1).then_some(one),
            "pcb.design.board_shape.from_selected" | "pcb.design.board_shape.define_from_selected_objects" => (n < 1).then_some("Select the lines that draw the edge of the board first"),
            "pcb.board.split_line.remove" => {
                let board = self.board_index().and_then(|i| self.session.project.boards.get(i));
                board.is_none_or(|b| b.options.as_ref().is_none_or(|o| o.splits.is_empty())).then_some("This board has no split lines")
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::focus::tests::Rig;

    fn find(r: &Rig, label: &str, below: f32) -> Rect {
        r.said.iter().find(|(said, at)| said == label && at.top() >= below).unwrap_or_else(|| panic!("{label} is not drawn")).1
    }

    /// What one click at `at` asks for.
    fn asked(r: &mut Rig, at: Rect) -> Vec<String> {
        r.click(at.center());
        r.frame(vec![]);
        std::mem::take(r.s.bar.asked.as_mut().unwrap())
    }

    fn ones(command: &str) -> Vec<String> {
        vec![command.to_string()]
    }

    /// A button or corner on the active bar, whose label may also be text in a panel.
    fn on_bar(r: &Rig, label: &str) -> Rect {
        r.said.iter().find(|(said, at)| said == label && (at.height() - CELL.y).abs() < 1.0 && at.width() <= CELL.x + 1.0).unwrap_or_else(|| panic!("{label} is not on the bar")).1
    }

    /// What a click on the bar button or corner with `label` asks for.
    fn asked_bar(r: &mut Rig, label: &str) -> Vec<String> {
        let at = on_bar(r, label);
        asked(r, at)
    }

    #[test]
    fn a_menu_tool_leaves_the_wire_button_while_the_list_changes_it_and_escape_keeps_it() {
        use crate::shell::tools::Tool;
        let mut r = Rig::new(DocKind::Schematic);
        r.ctx.enable_accesskit();
        r.frame(vec![]);
        r.s.bar.asked = Some(vec![]);
        assert_eq!(asked_bar(&mut r, "Wire"), ones("sch.place.wire"));
        r.s.dispatch("sch.place.manual_junction");
        assert_eq!(r.s.tool, Tool::Junction);
        r.frame(vec![]);
        assert_eq!(asked_bar(&mut r, "Wire"), ones("sch.place.wire"), "a menu tool leaves the button on Wire");
        r.press(egui::Key::Escape);
        assert_eq!(r.s.tool, Tool::Select);
        r.frame(vec![]);
        assert_eq!(asked_bar(&mut r, "Wire"), ones("sch.place.wire"), "after Escape the button still starts Wire");
        let corner = on_bar(&r, "Wire tools");
        assert!(asked(&mut r, corner).is_empty());
        let row = find(&r, "Bus", corner.bottom());
        assert_eq!(asked(&mut r, row), ones("sch.place.bus"));
        r.frame(vec![]);
        assert_eq!(asked_bar(&mut r, "Bus"), ones("sch.place.bus"), "a tool from the list changes the button");
        r.s.dispatch("sch.place.manual_junction");
        r.frame(vec![]);
        assert_eq!(asked_bar(&mut r, "Bus"), ones("sch.place.bus"), "a menu tool leaves the picked button alone");
        r.press(egui::Key::Escape);
        r.frame(vec![]);
        assert_eq!(asked_bar(&mut r, "Bus"), ones("sch.place.bus"), "after Escape the picked button stays");
    }

    #[test]
    fn every_group_button_keeps_its_tool_when_a_menu_starts_another_and_changes_only_from_its_list() {
        use serde_json::json;
        for kind in [DocKind::Schematic, DocKind::Pcb] {
            let mut r = Rig::new(kind);
            r.ctx.enable_accesskit();
            let selection: Vec<Sel> = if kind == DocKind::Pcb {
                for x in [20, 50] {
                    r.s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[format!("{x}mm"), "20mm".to_string()], [format!("{}mm", x + 10), "20mm".to_string()]], "width": "0.25mm"})).unwrap();
                }
                r.s.session.project.boards[0].items.iter().rev().take(2).map(|i| Sel::Board { board: 0, id: i.id.0 }).collect()
            } else {
                r.s.session.project.sheets[0].items.iter().filter(|i| matches!(i.kind, coppercraft_model::sch::Kind::Component(_))).take(2).map(|i| Sel::Sheet { sheet: 0, id: i.id.0 }).collect()
            };
            let groups: Vec<outline::Node> = r.s.bar().1.iter().filter(|g| !g.separator && g.children.iter().filter(|n| !n.separator).count() > 1).cloned().collect();
            r.s.bar.asked = Some(vec![]);
            for group in &groups {
                let nodes: Vec<&outline::Node> = group.children.iter().filter(|n| !n.separator).collect();
                let first = nodes[0];
                let first_cmd = first.command.clone().unwrap_or_default();
                let alt = nodes.iter().skip(1).find(|n| n.command.as_deref().is_some_and(soon::is_built)).or(nodes.get(1));
                r.s.session.selection = selection.clone();
                r.frame(vec![]);
                assert_eq!(asked_bar(&mut r, &first.label), ones(&first_cmd), "{} starts at {}", group.label, first.label);
                let Some(alt) = alt else { continue };
                let alt_cmd = alt.command.clone().unwrap_or_default();
                r.s.dispatch(&alt_cmd);
                r.s.session.selection = selection.clone();
                r.frame(vec![]);
                assert_eq!(asked_bar(&mut r, &first.label), ones(&first_cmd), "{} after menu {alt_cmd}", group.label);
                r.press(egui::Key::Escape);
                r.s.session.selection = selection.clone();
                r.frame(vec![]);
                assert_eq!(asked_bar(&mut r, &first.label), ones(&first_cmd), "{} after Esc from {alt_cmd}", group.label);
                if !soon::is_built(&alt_cmd) {
                    continue;
                }
                let corner = on_bar(&r, &format!("{} tools", group.label));
                assert!(asked(&mut r, corner).is_empty(), "{} corner", group.label);
                let row = find(&r, &alt.label, corner.bottom());
                assert_eq!(asked(&mut r, row), ones(&alt_cmd), "{} picks {}", group.label, alt.label);
                r.s.session.selection = selection.clone();
                r.frame(vec![]);
                assert_eq!(asked_bar(&mut r, &alt.label), ones(&alt_cmd), "{} shows {}", group.label, alt.label);
                r.press(egui::Key::Escape);
                r.s.session.selection = selection.clone();
                r.frame(vec![]);
                assert_eq!(asked_bar(&mut r, &alt.label), ones(&alt_cmd), "{} after Esc keeps {}", group.label, alt.label);
            }
        }
    }

    #[test]
    fn every_button_of_the_bar_files_is_drawn_and_asks_for_its_command() {
        for (kind, planning) in [(DocKind::Schematic, false), (DocKind::Pcb, false), (DocKind::Pcb, true)] {
            let mut r = Rig::new(kind);
            r.ctx.enable_accesskit();
            if planning {
                r.s.dispatch("view.board_planning_mode");
            }
            r.frame(vec![]);
            r.frame(vec![]);
            r.s.bar.asked = Some(vec![]);
            let groups: Vec<outline::Node> = r.s.bar().1.iter().filter(|g| !g.separator).cloned().collect();
            for group in &groups {
                let nodes: Vec<&outline::Node> = if group.children.is_empty() { vec![group] } else { group.children.iter().filter(|n| !n.separator).collect() };
                let wanted = |r: &Rig, n: &outline::Node| {
                    let command = n.command.clone().unwrap_or_default();
                    if r.s.bar_refuses(&command, false).is_some() { vec![] } else { vec![command] }
                };
                let button = find(&r, &nodes[0].label, 0.0);
                let want = wanted(&r, nodes[0]);
                assert_eq!(asked(&mut r, button), want, "{}", nodes[0].label);
                if nodes.len() < 2 {
                    continue;
                }
                let list = format!("{} tools", group.label);
                for node in &nodes {
                    let corner = find(&r, &list, 0.0);
                    assert!(asked(&mut r, corner).is_empty());
                    let row = find(&r, &node.label, corner.bottom());
                    let want = wanted(&r, node);
                    assert_eq!(asked(&mut r, row), want, "{} in {list}", node.label);
                    if want.is_empty() {
                        // A row that cannot work leaves the list open.
                        let corner = find(&r, &list, 0.0);
                        asked(&mut r, corner);
                    }
                }
            }
        }
    }
}
