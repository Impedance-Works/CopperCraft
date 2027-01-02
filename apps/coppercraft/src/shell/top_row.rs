//! The one slim row at the top of a Mac window (#1193), in place of the title bar and the tab row:
//! the window buttons (macOS draws them), Home, Save, Undo, Redo and the document tabs, and on the
//! right the variant, Search Commands, updates and Preferences. A document's own window has the
//! same row without Home, with the buttons for its side panels on the right. Empty places move the
//! window. Windows and Linux keep their title bar and tab strip.

use super::reports::variant_choice;
use super::{Shell, doc_tabs, icons};
use coppercraft_update::State;
use egui::{Align, Color32, Id, Layout, PointerButton, Pos2, Rect, Sense, Ui, UiBuilder, Vec2, ViewportCommand, pos2, vec2};
use solidcraft_theme::Tokens;
use solidcraft_ui_kit::window_chrome::WindowAction;

#[cfg(target_os = "macos")]
mod mac;
#[cfg(test)]
mod tests;

/// As tall as a Mac title bar with a compact tool bar, so its window buttons are in the middle.
pub(super) const HEIGHT: f32 = 40.0;
/// Room for the window buttons; in full screen they are gone.
const LIGHTS: f32 = 80.0;
const EDGE: f32 = 8.0;
const BUTTON: f32 = 28.0;
const SEARCH: f32 = 220.0;
const VARIANT: f32 = 180.0;
const PANELS: f32 = 160.0;
/// Always left empty before the right-hand buttons, to move the window by.
const DRAG: f32 = 24.0;
/// With less room than this for the tabs, the variant goes and Search Commands is only its icon.
const ROOMY_TABS: f32 = 340.0;

/// Whether this window draws the row.
pub(super) fn used(ctx: &egui::Context) -> bool {
    ctx.os() == egui::os::OperatingSystem::Mac
}

/// Where the parts of the row go.
#[derive(Debug, PartialEq)]
struct Places {
    /// Home (main window only), Save, Undo and Redo.
    buttons: Vec<Rect>,
    tabs: Rect,
    variant: Option<Rect>,
    /// The box, or its icon alone when the row is narrow.
    search: Option<Rect>,
    updates: Option<Rect>,
    preferences: Option<Rect>,
    /// A document window's Projects and Properties buttons.
    panels: Option<Rect>,
}

fn places(row: Rect, main: bool, variant: bool, fullscreen: bool) -> Places {
    let square = |x: f32| Rect::from_min_size(pos2(x, row.center().y - BUTTON / 2.0), Vec2::splat(BUTTON));
    let span = |x: f32, width: f32| Rect::from_min_size(pos2(x, row.center().y - BUTTON / 2.0), vec2(width, BUTTON));
    let mut x = row.left() + if fullscreen { EDGE } else { LIGHTS };
    let buttons = (0..if main { 4 } else { 3 }).map(|_| {
        let r = square(x);
        x += BUTTON + 4.0;
        r
    }).collect();
    let left = x + 8.0;
    let mut right = row.right() - EDGE;
    let mut take = |width: f32, gap: f32| {
        right -= width;
        let at = right;
        right -= gap;
        at
    };
    let (mut search, mut updates, mut preferences, mut panels, mut list) = (None, None, None, None, None);
    if main {
        preferences = Some(square(take(BUTTON, 4.0)));
        updates = Some(square(take(BUTTON, 8.0)));
        let listed = if variant { VARIANT + 8.0 } else { 0.0 };
        let roomy = row.right() - EDGE - 2.0 * BUTTON - 12.0 - SEARCH - 8.0 - listed - DRAG - left >= ROOMY_TABS;
        search = Some(if roomy { span(take(SEARCH, 8.0), SEARCH) } else { square(take(BUTTON, 4.0)) });
        list = (roomy && variant).then(|| span(take(VARIANT, 8.0), VARIANT));
    } else {
        panels = Some(span(take(PANELS, 8.0), PANELS));
    }
    let end = (right - DRAG).max(left);
    let tabs = Rect::from_min_max(pos2(left, row.top()), pos2(end, row.bottom()));
    Places { buttons, tabs, variant: list, search, updates, preferences, panels }
}

/// What a double-click on the empty row does, from the Mac's own setting (System Settings >
/// Desktop & Dock): `AppleActionOnDoubleClick`, unset meaning zoom.
fn double_click_action(setting: Option<&str>) -> Option<WindowAction> {
    match setting.map(str::trim) {
        Some("Minimize") => Some(WindowAction::Minimize),
        Some("None") => None,
        _ => Some(WindowAction::Toggle),
    }
}

fn double_click_setting() -> Option<String> {
    if cfg!(test) || !cfg!(target_os = "macos") {
        return None;
    }
    let out = std::process::Command::new("/usr/bin/defaults").args(["read", "-g", "AppleActionOnDoubleClick"]).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn press_id(viewport: egui::ViewportId) -> Id {
    Id::unique(("top-row-press", viewport))
}

fn dragging_id(viewport: egui::ViewportId) -> Id {
    Id::unique(("top-row-dragging", viewport))
}

/// The system takes the button's release when it moves a window, so the next pass of that window
/// is given one where it was pressed. A plugin, as a document window gets no other input hook.
struct Released;

impl egui::Plugin for Released {
    fn debug_name(&self) -> &'static str {
        "coppercraft_top_row"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        if let Some(pos) = ctx.data_mut(|d| d.remove_temp::<Pos2>(press_id(input.viewport_id))) {
            let modifiers = ctx.input(|i| i.modifiers);
            input.events.insert(0, egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers });
        }
    }
}

/// The row's background: a drag on empty space moves the window, a double-click does what the
/// system is set to. Laid out before the buttons and tabs, so they keep their clicks and drags.
fn drag_area(ui: &Ui, rect: Rect) {
    let ctx = ui.ctx();
    ctx.add_plugin(Released);
    let viewport = ctx.viewport_id();
    // By the panel, not the viewport: where windows are drawn inside the main one they share it.
    let id = ui.scope_id().with("top-row-drag");
    let resp = ui.interact(rect, id, Sense::click_and_drag());
    // egui hands a drag that starts on a click-only widget to the drag-sensing one below it, so
    // remember whether the press itself landed on the bare row.
    if ctx.input(|i| i.pointer.any_pressed()) {
        let bare = ctx.viewport(|v| v.hits.click.is_some_and(|w| w.id == id));
        ctx.data_mut(|d| d.insert_temp(id, bare));
    }
    if ctx.input(|i| i.raw.events.iter().any(|e| matches!(e, egui::Event::PointerMoved(_)))) {
        ctx.data_mut(|d| d.remove::<bool>(dragging_id(viewport)));
    }
    if resp.double_clicked() {
        if let Some(action) = double_click_action(double_click_setting().as_deref()) {
            action.send(ctx);
        }
    } else if resp.drag_started_by(PointerButton::Primary) && ctx.data(|d| d.get_temp(id).unwrap_or(false)) {
        let pos = ctx.input(|i| i.pointer.interact_pos());
        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        ctx.data_mut(|d| {
            d.insert_temp(dragging_id(viewport), true);
            if let Some(pos) = pos {
                d.insert_temp(press_id(viewport), pos);
            }
        });
    }
}

/// Whether macOS itself may move the window now. Not while the pointer is on the row, where it
/// would move it by a tab or a button too; the row asks for the move itself ([`drag_area`]).
fn movable(ctx: &egui::Context, row: Rect) -> bool {
    let dragging = ctx.data(|d| d.get_temp(dragging_id(ctx.viewport_id())).unwrap_or(false));
    dragging || ctx.input(|i| i.pointer.latest_pos()).is_none_or(|p| !row.contains(p))
}

/// Make the system's window match: no title bar of its own, the window buttons over the row.
fn keep_window(ctx: &egui::Context, row: Rect, edited: bool) {
    let movable = movable(ctx, row);
    #[cfg(target_os = "macos")]
    if !crate::splash::headless()
        && let Some(title) = ctx.input(|i| i.viewport().title.clone())
    {
        mac::keep(&title, movable, edited);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (movable, edited);
}

/// An icon button of the row. `name` is what it is called to the screen reader.
struct Button {
    name: &'static str,
    icon: &'static str,
    hint: String,
    enabled: bool,
    /// It is where you are.
    lit: bool,
    ink: Option<Color32>,
}

impl Button {
    fn new(name: &'static str, icon: &'static str, hint: impl Into<String>, enabled: bool) -> Self {
        Self { name, icon, hint: hint.into(), enabled, lit: false, ink: None }
    }

    /// Draws it in `rect`; whether it was pressed.
    fn show(self, ui: &mut Ui, rect: Rect) -> bool {
        let Self { name, icon, hint, enabled, lit, ink } = self;
        let sense = if enabled { Sense::click() } else { Sense::hover() };
        let resp = ui.interact(rect, ui.scope_id().with(("top-row", name)), sense).on_hover_text(hint);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, enabled, name));
        let t = Tokens::get();
        if lit || (enabled && resp.hovered()) {
            ui.painter().rect_filled(rect, 6.0, t.hover);
        }
        if resp.has_focus() {
            ui.painter().rect_stroke(rect, 6.0, egui::Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
        }
        let ink = if enabled { ink.unwrap_or(t.text) } else { t.text.gamma_multiply(0.35) };
        icons::paint_two(ui.painter(), Rect::from_center_size(rect.center(), Vec2::splat(18.0)), icon, ink, ink);
        enabled && resp.clicked()
    }
}

/// The box that opens Search Commands.
fn search_box(ui: &mut Ui, rect: Rect, hint: String, enabled: bool) -> bool {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let resp = ui.interact(rect, ui.scope_id().with(("top-row", "Search Commands")), sense).on_hover_text(hint);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, enabled, "Search Commands"));
    let v = ui.visuals();
    let weak = if enabled { v.weak_text_color() } else { v.weak_text_color().gamma_multiply(0.5) };
    let edge = if enabled && (resp.hovered() || resp.has_focus()) { v.widgets.hovered.bg_stroke } else { v.widgets.noninteractive.bg_stroke };
    ui.painter().rect(rect, 6.0, v.text_edit_bg_color(), edge, egui::StrokeKind::Inside);
    let icon = Rect::from_center_size(pos2(rect.left() + 17.0, rect.center().y), Vec2::splat(14.0));
    icons::paint_two(ui.painter(), icon, "search", weak, weak);
    let font = egui::TextStyle::Button.resolve(ui.style());
    ui.painter().text(pos2(icon.right() + 9.0, rect.center().y), egui::Align2::LEFT_CENTER, "Search Commands", font, weak);
    enabled && resp.clicked()
}

fn panel(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, add: impl FnOnce(&mut Ui)) {
    let frame = egui::Frame::NONE.fill(ui.visuals().panel_fill);
    egui::Panel::top(Id::unique(id)).exact_size(HEIGHT).frame(frame).show(ui, add);
}

/// The size of an arrow button at the end of the tab row.
const ARROW: f32 = 20.0;

/// Whether tabs are hidden to the left and to the right of the visible part.
fn hidden_sides(content: f32, width: f32, offset: f32) -> (bool, bool) {
    let max = (content - width).max(0.0);
    let off = offset.clamp(0.0, max);
    (max > 0.5 && off > 0.5, max > 0.5 && off < max - 0.5)
}

/// The tabs `add` draws, in `rect`; they scroll when they do not fit, with an arrow at each side
/// that hides more.
fn tab_area(ui: &mut Ui, rect: Rect, id: impl std::hash::Hash + std::fmt::Debug, add: impl FnOnce(&mut Ui) -> Vec<Rect>) {
    let key = ui.make_persistent_id(("tabs-scroll", &id));
    let pending = ui.ctx().data_mut(|d| d.remove_temp::<f32>(key));
    let out = ui.scope_builder(UiBuilder::new().max_rect(rect).layout(Layout::left_to_right(Align::Center)), |ui| {
        ui.shrink_clip_rect(rect);
        // The wheel alone scrolls the tabs; a drag on a tab moves the tab.
        ui.style_mut().always_scroll_the_only_direction = true;
        let source = egui::scroll_area::ScrollSource { drag: egui::scroll_area::DragScroll::Never, ..Default::default() };
        let mut area = egui::ScrollArea::horizontal()
            .id_salt(id)
            .scroll_source(source)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .auto_shrink([false, false])
            .animated(false);
        if let Some(x) = pending {
            area = area.horizontal_scroll_offset(x);
        }
        area.show(ui, |ui| ui.horizontal_centered(add))
    }).inner;
    let tabs = out.inner;
    let (width, content) = (out.inner_rect.width(), out.content_size.x);
    let max = (content - width).max(0.0);
    let offset = out.state.clamped_offset().x.clamp(0.0, max);
    let (left, right) = hidden_sides(content, width, offset);
    for (to_right, hidden) in [(false, left), (true, right)] {
        if !hidden {
            continue;
        }
        let x = if to_right { rect.right() - ARROW / 2.0 - 2.0 } else { rect.left() + ARROW / 2.0 + 2.0 };
        let r = Rect::from_center_size(pos2(x, rect.center().y), Vec2::new(ARROW, 22.0));
        let resp = ui.interact(r, key.with(("arrow", to_right)), Sense::click());
        let hovered = resp.hovered();
        let tip = if to_right { "Show the tabs to the right" } else { "Show the tabs to the left" };
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, tip));
        let resp = resp.on_hover_text(tip);
        let t = Tokens::get();
        let p = ui.painter();
        p.rect_filled(r, 5.0, if hovered { t.hover } else { ui.visuals().panel_fill });
        let ink = if hovered { t.text } else { ui.visuals().weak_text_color() };
        icons::paint(p, Rect::from_center_size(r.center(), Vec2::splat(14.0)), if to_right { "_tab_right" } else { "_tab_left" }, ink);
        if resp.clicked() {
            let view = out.inner_rect;
            let target = if to_right {
                tabs.inner.iter().find(|tab| tab.right() > view.right() + 0.5).map(|tab| offset + (tab.right() - view.right()) + 2.0)
            } else {
                tabs.inner.iter().rev().find(|tab| tab.left() < view.left() - 0.5).map(|tab| offset - (view.left() - tab.left()) - 2.0)
            };
            if let Some(x) = target {
                ui.ctx().data_mut(|d| d.insert_temp(key, x.clamp(0.0, max)));
                ui.ctx().request_repaint();
            }
        }
    }
}

impl Shell {
    /// The main window's row.
    pub(super) fn top_row(&mut self, ui: &mut Ui) {
        let mut command = None;
        panel(ui, "doc_tabs", |ui| command = self.top_row_contents(ui));
        if let Some(command) = command {
            self.dispatch(command);
        }
    }

    /// Draws the main window's row; returns the command its pressed button asks for.
    fn top_row_contents(&mut self, ui: &mut Ui) -> Option<&'static str> {
        self.update_document_changes();
        let ctx = ui.ctx().clone();
        let row = ui.max_rect();
        let fullscreen = ctx.input(|i| i.viewport().fullscreen) == Some(true);
        let home = self.home.active;
        let open = !self.nothing_open();
        let at = places(row, true, !home && open, fullscreen);
        drag_area(ui, row);
        keep_window(&ctx, row, self.session.dirty);

        let doc = !home && self.doc_open();
        // An Export Set tab keeps its own steps to undo.
        let oj = doc && self.oj_is(self.active);
        let undo = doc && (oj || !self.session.undo.is_empty());
        let redo = doc && (oj || !self.session.redo.is_empty());
        let context = self.context();
        let hint = |shell: &Shell, name: &str, command: &str| match shell.keys.shortcut(command, context) {
            Some(keys) => format!("{name} ({keys})"),
            None => name.into(),
        };
        let mut command = None;
        let left = [("Home", "home", "app.home", true, home), ("Save", "save", "app.save", open, false), ("Undo", "undo", "edit.undo", undo, false), ("Redo", "redo", "edit.redo", redo, false)];
        for ((name, icon, id, enabled, lit), &rect) in left.into_iter().zip(&at.buttons) {
            if (Button { lit, ..Button::new(name, icon, hint(self, name, id), enabled) }).show(ui, rect) {
                command = Some(id);
            }
        }

        let mut act = None;
        if !self.pn_none_open() {
            let shown = self.main_doc().filter(|_| !home);
            let here: Vec<usize> = (0..self.docs.len()).filter(|&i| !self.is_out(i)).collect();
            let fill = Tokens::get().file_background;
            tab_area(ui, at.tabs, "top_row_tabs", |ui| self.doc_tabs_row(ui, &here, shown, fill, doc_tabs::Style::Row, &mut act));
        }

        let mut pick = None;
        if let Some(rect) = at.variant {
            ui.scope_builder(UiBuilder::new().max_rect(rect).layout(Layout::left_to_right(Align::Center)), |ui| {
                ui.spacing_mut().combo_width = rect.width();
                let p = &self.session.project;
                pick = variant_choice(ui, "active_variant", p, p.active_variant().map(|v| v.name.as_str()), true);
            });
        }
        if let Some(rect) = at.search {
            let tip = hint(self, "Search Commands", "app.search_tools");
            let clicked = if rect.width() > BUTTON { search_box(ui, rect, tip, doc) } else { Button::new("Search Commands", "search", tip, doc).show(ui, rect) };
            if clicked {
                command = Some("app.search_tools");
            }
        }
        if let Some(rect) = at.updates {
            let waiting = matches!(self.update_view().state, State::Downloading { .. } | State::Ready(_) | State::Offered(_));
            let ink = waiting.then(|| Tokens::get().accent);
            let tip = if waiting { "Updates: a new version is on its way" } else { "Check for updates" };
            if (Button { ink, ..Button::new("Updates", "update", tip, true) }).show(ui, rect) {
                command = Some("help.check_for_updates");
            }
        }
        if let Some(rect) = at.preferences
            && Button::new("Preferences", "preferences", hint(self, "Preferences", "app.preferences"), true).show(ui, rect)
        {
            command = Some("app.preferences");
        }

        if let Some(act) = act {
            self.tab_act(&ctx, act, None);
        }
        if let Some(pick) = pick {
            self.variant_picked(pick);
        }
        command
    }

    /// The row of the window `win` of documents `here`; `projects` and `properties` say if those side panels are open.
    /// Returns what was done to a tab, and the command a button asks for.
    pub(super) fn window_top_row(&mut self, ui: &mut Ui, win: u64, here: &[usize], shown: Option<usize>, (projects, properties): (&mut bool, &mut bool)) -> (Option<doc_tabs::Act>, Option<&'static str>) {
        let mut act = None;
        let mut command = None;
        self.update_document_changes();
        panel(ui, ("doc_tabs", win), |ui| {
            let ctx = ui.ctx().clone();
            let row = ui.max_rect();
            let fullscreen = ctx.input(|i| i.viewport().fullscreen) == Some(true);
            let at = places(row, false, false, fullscreen);
            drag_area(ui, row);
            keep_window(&ctx, row, self.session.dirty);
            let open = !self.nothing_open();
            let oj = shown.is_some_and(|i| self.oj_is(i));
            let buttons = [("Save", "save", "app.save", open), ("Undo", "undo", "edit.undo", oj || !self.session.undo.is_empty()), ("Redo", "redo", "edit.redo", oj || !self.session.redo.is_empty())];
            for ((name, icon, id, enabled), &rect) in buttons.into_iter().zip(&at.buttons) {
                if Button::new(name, icon, name, enabled).show(ui, rect) {
                    command = Some(id);
                }
            }
            let fill = Tokens::get().file_background;
            tab_area(ui, at.tabs, ("top_row_tabs", win), |ui| self.doc_tabs_row(ui, here, shown, fill, doc_tabs::Style::Row, &mut act));
            if let Some(rect) = at.panels {
                ui.scope_builder(UiBuilder::new().max_rect(rect).layout(Layout::right_to_left(Align::Center)), |ui| {
                    let _ = ui.toggle_value(properties, "Properties").on_hover_text("Show or hide the Properties panel");
                    let _ = ui.toggle_value(projects, "Projects").on_hover_text("Show or hide the Projects panel");
                });
            }
        });
        (act, command)
    }
}
