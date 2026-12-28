//! Native file dialogs, and opening a file in another program, with a stand-in for
//! automated runs. Tests and headless runs (`recovery::automated`) must never pop a window or
//! launch a program, so there:
//! - a folder or save dialog answers with a fresh folder under the system temp folder,
//! - an open dialog answers the file in COPPERCRAFT_PICK, else "cancelled" (there is no file to pick),
//! - opening a file in another program is skipped,
//!
//! and each one is noted in a per-thread log (`take_log`) so tests can see what a command asked.
//! The builders mirror rfd's, so a call site only swaps `rfd::FileDialog` for `dialog::FileDialog`.

use super::popout;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

thread_local! {
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// No real dialogs or programs: a test, or a run driven by the COPPERCRAFT_* hooks.
pub fn automated() -> bool {
    cfg!(test) || super::recovery::automated()
}

pub(super) fn note(line: String) {
    LOG.with(|l| l.borrow_mut().push(line));
}

/// What dialogs and launches this thread asked for since the last call, oldest first.
#[cfg_attr(not(test), allow(dead_code))]
pub fn take_log() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

/// A new empty folder for one automated answer.
fn scratch() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("coppercraft-auto-{}", std::process::id())).join(N.fetch_add(1, Ordering::Relaxed).to_string());
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub struct FileDialog {
    inner: rfd::FileDialog,
    title: String,
    name: Option<String>,
    ext: Option<String>,
}

impl FileDialog {
    pub fn new() -> Self {
        Self { inner: rfd::FileDialog::new(), title: String::new(), name: None, ext: None }
    }

    pub fn set_title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self.inner = self.inner.set_title(self.title.clone());
        self
    }

    pub fn add_filter(mut self, name: impl Into<String>, extensions: &[impl ToString]) -> Self {
        if self.ext.is_none() {
            self.ext = extensions.first().map(|e| e.to_string());
        }
        self.inner = self.inner.add_filter(name, extensions);
        self
    }

    pub fn set_file_name(mut self, name: impl Into<String>) -> Self {
        let name = name.into();
        self.name = Some(name.clone());
        self.inner = self.inner.set_file_name(name);
        self
    }

    pub fn set_directory<P: AsRef<Path>>(mut self, dir: P) -> Self {
        self.inner = self.inner.set_directory(dir);
        self
    }

    fn what(&self) -> &str {
        if self.title.is_empty() { "a file" } else { &self.title }
    }

    /// The file a headless run named for its open dialogs.
    fn automated_pick(&self) -> Option<PathBuf> {
        let file = std::env::var_os("COPPERCRAFT_PICK").map(PathBuf::from);
        note(match &file {
            Some(f) => format!("open: {} -> {}", self.what(), f.display()),
            None => format!("open dialog cancelled: {}", self.what()),
        });
        file
    }

    pub fn pick_file(self) -> Option<PathBuf> {
        if automated() {
            return self.automated_pick();
        }
        self.inner.pick_file()
    }

    pub fn pick_files(self) -> Option<Vec<PathBuf>> {
        if automated() {
            return self.automated_pick().map(|p| vec![p]);
        }
        self.inner.pick_files()
    }

    pub fn pick_folder(self) -> Option<PathBuf> {
        if automated() {
            let dir = scratch();
            note(format!("folder: {} -> {}", self.what(), dir.display()));
            return Some(dir);
        }
        self.inner.pick_folder()
    }

    pub fn pick_folders(self) -> Option<Vec<PathBuf>> {
        self.pick_folder().map(|d| vec![d])
    }

    pub fn save_file(self) -> Option<PathBuf> {
        if automated() {
            let name = self.name.clone().unwrap_or_else(|| format!("untitled.{}", self.ext.as_deref().unwrap_or("txt")));
            let path = scratch().join(name);
            note(format!("save: {} -> {}", self.what(), path.display()));
            return Some(path);
        }
        self.inner.save_file()
    }
}

/// Open a file or folder in the system's program for it (Finder, the PDF viewer).
pub fn launch(path: &Path) -> std::io::Result<()> {
    if automated() {
        note(format!("would open {}", path.display()));
        return Ok(());
    }
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program).arg(path).spawn().map(drop)
}

/// Standard dialog sizes. A dialog opens at its class's size, centred on the main window, and
/// never shrinks to its content: a short list leaves space rather than a tiny window. It stays
/// resizable, and egui keeps the size the user gives it per dialog for the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    /// Confirmations and one-line prompts.
    Small,
    /// As Small, this wide, with a line under the buttons.
    Note { width: u16, foot: &'static str },
    /// Properties and forms.
    Medium,
    /// Tables and lists: Review Changes, Footprint Manager, Rules, and the like.
    Large,
    /// A page with pictures beside its form, this high: the Footprint Wizard's steps.
    Wide(u16),
    /// This wide and high, its content up to the edges: What's New.
    Edge(u16, u16),
    /// A list beside a page about the chosen row, this high: the stackup picker.
    Panes(u16),
}

impl Size {
    /// Whether it is as high as what it shows.
    fn fits(self) -> bool {
        matches!(self, Size::Small | Size::Note { .. })
    }

    /// The opening size, capped at 90% of the window.
    pub fn of(self, ctx: &egui::Context) -> egui::Vec2 {
        let (w, h): (f32, f32) = match self {
            Size::Small => (420.0, 200.0),
            Size::Note { width, .. } => (width.into(), 200.0),
            Size::Medium => (640.0, 480.0),
            Size::Large => (1000.0, 680.0),
            Size::Wide(h) => (1180.0, h.into()),
            Size::Edge(w, h) => (w.into(), h.into()),
            Size::Panes(h) => (1280.0, h.into()),
        };
        let r = ctx.content_rect();
        egui::vec2(w.min(r.width() * 0.9), h.min(r.height() * 0.9))
    }
}

/// Move a dialog at `rect` to its own window when `leave`, or when its `handle` is dragged out.
fn leave_main(ctx: &egui::Context, id: egui::Id, handle: egui::Id, rect: egui::Rect, leave: bool) {
    let out = if leave { Some(popout::Out::over(ctx, rect)) } else { ctx.read_response(handle).and_then(|h| popout::dragged_out(ctx, &h, rect.size())) };
    if out.is_some() {
        popout::keep(ctx, id, out);
        ctx.request_repaint();
    }
}

/// Put a dialog that is opening in the middle of the main window; it grows about its middle after
/// that. egui by itself opens it where it last was, also in an earlier session or on a larger
/// screen, so a dialog once left in a corner kept opening there.
fn centred<'a>(ctx: &egui::Context, id: egui::Id, window: egui::Window<'a>) -> egui::Window<'a> {
    let open = ctx.memory(|m| m.areas().visible_last_frame(&egui::LayerId::new(egui::Order::Foreground, id)));
    popout::in_main(ctx, !open);
    if open {
        return window;
    }
    // A window that only its title bar moves would ignore the position it is given here.
    window.drag_area(egui::WindowDrag::Anywhere).current_pos(ctx.content_rect().center())
}

/// A modal (backdrop and centred frame). Like [`Popup`] it appears at full opacity from its
/// first frame, so a click that lands while it opens hits the control under it.
fn modal(id: egui::Id) -> egui::Modal {
    egui::Modal::new(id).area(egui::Modal::default_area(id).fade_in(false))
}

/// Nothing in the window takes the pointer this frame, and nothing is drawn: a task has begun
/// and its popup is not due yet.
pub fn block_input(ctx: &egui::Context, id: &str) {
    modal(egui::Id::unique(("block", id))).backdrop_color(egui::Color32::TRANSPARENT).frame(egui::Frame::NONE).show(ctx, |_| {});
}

/// What a popup lists, worked out again only when its key changes, not on every frame.
pub struct Kept<K, T>(Option<(K, T)>);

impl<K, T> Default for Kept<K, T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<K: PartialEq, T> Kept<K, T> {
    pub fn get(&mut self, key: K, make: impl FnOnce() -> T) -> &T {
        self.get_with(key, |_| make())
    }

    /// [`Kept::get`] for a `make` that reads the key.
    pub fn get_with(&mut self, key: K, make: impl FnOnce(&K) -> T) -> &T {
        let old = self.0.take().filter(|(k, _)| *k == key);
        &self.0.insert(old.unwrap_or_else(|| {
            let made = make(&key);
            (key, made)
        })).1
    }

    /// What was made last, if anything.
    pub fn now(&self) -> Option<&T> {
        self.0.as_ref().map(|k| &k.1)
    }
}

const HEADER: f32 = 44.0;
const FOOTER: f32 = 54.0;

/// The one popup: a title bar with a short subtitle, a scrolling body, and a footer with the
/// status on the left and the buttons on the right. Small fits its content; Medium and Large are
/// that size and resizable.
pub struct Popup<'a> {
    pub id: &'a str,
    pub title: &'a str,
    /// One short line saying what it applies to. May be empty.
    pub subtitle: &'a str,
    pub size: Size,
}

/// Which part of a [`Popup`] the content closure is asked to draw.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Body,
    /// The footer's buttons, laid out right to left: add the [`main_button`] first.
    Buttons,
    /// What is left of the footer.
    Status,
}

/// What the user did to the popup itself this frame.
#[derive(Clone, Copy, Debug)]
pub struct Shown {
    /// Cancel: the title bar's close button or Esc.
    pub close: bool,
    /// Run the main action: Enter.
    pub enter: bool,
    pub rect: egui::Rect,
}

const UNSHOWN: Shown = Shown { close: false, enter: false, rect: egui::Rect::NOTHING };

/// Where a [`Popup`] is drawn, and whether its button to leave or go back was pressed.
enum Place<'a> {
    Modal,
    Main(&'a mut bool),
    Out(&'a mut bool),
}

impl Popup<'_> {
    /// A window: what is behind it stays usable.
    pub fn show(&self, ctx: &egui::Context, mut content: impl FnMut(&mut egui::Ui, Part)) -> Shown {
        let s = self.size.of(ctx);
        let id = egui::Id::unique(("popup", self.id));
        if let Some(out) = popout::kept(ctx, id) {
            let (mut shown, mut back) = (UNSHOWN, false);
            let closed = popout::window(ctx, id, self.title, out, true, |ui| {
                let keys = Keys::read(ui.ctx());
                let fill = egui::Frame::NONE.fill(solidcraft_theme::Tokens::get().dialog_bg);
                shown.close |= egui::CentralPanel::default().frame(fill).show(ui, |ui| self.contents(ui, s, Place::Out(&mut back), &mut content)).inner;
                keys.apply(ui.ctx(), None, &mut shown);
            });
            shown.close |= closed;
            if back {
                popout::keep(ctx, id, None);
            }
            return shown;
        }
        let mut leave = false;
        let mut window = egui::Window::new(self.title)
            .id(id)
            .order(egui::Order::Foreground)
            .fade_in(false)
            .title_bar(false)
            .frame(frame())
            .pivot(egui::Align2::CENTER_CENTER);
        window = match self.size {
            s if s.fits() => window.resizable(false),
            _ => window.resizable(true).default_size(s).min_size(s * 0.5).max_size(ctx.content_rect().size()),
        };
        // Read before the body: a drop-down it holds takes Esc for itself.
        let keys = Keys::read(ctx);
        let opening = !ctx.memory(|m| m.areas().visible_last_frame(&egui::LayerId::new(egui::Order::Foreground, id)));
        let Some(r) = centred(ctx, id, window).show(ctx, |ui| self.contents(ui, s, Place::Main(&mut leave), content)) else { return UNSHOWN };
        leave_main(ctx, id, id.with("move"), r.response.rect, leave);
        let mut shown = Shown { close: r.inner.unwrap_or(false), enter: false, rect: r.response.rect };
        let layer = r.response.layer_id;
        Keys::note(ctx);
        if in_front(ctx, layer, opening) && ctx.memory(|m| m.allows_interaction(layer)) {
            keys.apply(ctx, Some(layer), &mut shown);
        }
        shown
    }

    /// A modal: nothing behind it can be used until it is answered. A click beside it closes it.
    pub fn show_modal(&self, ctx: &egui::Context, content: impl FnMut(&mut egui::Ui, Part)) -> Shown {
        self.modal(ctx, true, content)
    }

    /// A modal that a click beside it does not close: for a running task, which only its own
    /// Cancel may stop.
    pub fn show_blocking(&self, ctx: &egui::Context, content: impl FnMut(&mut egui::Ui, Part)) -> Shown {
        self.modal(ctx, false, content)
    }

    fn modal(&self, ctx: &egui::Context, beside_closes: bool, content: impl FnMut(&mut egui::Ui, Part)) -> Shown {
        let s = self.size.of(ctx);
        let keys = Keys::read(ctx);
        let r = modal(egui::Id::unique(("popup", self.id))).frame(frame()).show(ctx, |ui| {
            ui.set_width(s.x);
            if !self.size.fits() {
                ui.set_height(s.y);
            }
            self.contents(ui, s, Place::Modal, content)
        });
        let mut shown = Shown { close: r.inner || (beside_closes && r.backdrop_response.clicked()), enter: false, rect: r.response.rect };
        if r.is_top_modal {
            keys.apply(ctx, Some(r.response.layer_id), &mut shown);
        }
        shown
    }

    /// Draws all three parts; true when the close button was pressed.
    fn contents(&self, ui: &mut egui::Ui, size: egui::Vec2, place: Place<'_>, mut content: impl FnMut(&mut egui::Ui, Part)) -> bool {
        let t = solidcraft_theme::Tokens::get();
        let fit = self.size.fits() && !matches!(place, Place::Out(_));
        if fit {
            ui.set_width(size.x);
        }
        let gap = ui.spacing().item_spacing;
        ui.spacing_mut().item_spacing.y = 0.0;
        let width = ui.available_width();
        let height = ui.available_height();

        let (head, _) = ui.allocate_exact_size(egui::vec2(width, HEADER), egui::Sense::hover());
        ui.painter().rect_filled(head, egui::CornerRadius { nw: 10, ne: 10, sw: 0, se: 0 }, t.panel_header);
        ui.painter().hline(head.x_range(), head.bottom(), egui::Stroke::new(1.0, t.dialog_rule));
        let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(head.shrink2(egui::vec2(8.0, 0.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
        let close = bar.add(egui::Button::new(egui::RichText::new("\u{d7}").size(20.0).color(t.text_dim)).frame(false).min_size(egui::vec2(28.0, 28.0))).on_hover_text("Close (Esc)").clicked();
        let (out, moved) = match place {
            Place::Out(moved) => (true, Some(moved)),
            Place::Main(moved) if popout::possible(bar.ctx()) => (false, Some(moved)),
            _ => (false, None),
        };
        if let Some(moved) = moved {
            let (rect, _) = bar.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::hover());
            *moved |= popout::button(&mut bar, egui::Id::unique(("popup", self.id)), rect, out);
        }
        bar.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.add(egui::Label::new(egui::RichText::new(self.title).size(15.0).strong().color(t.text)).selectable(false));
            ui.add(egui::Label::new(egui::RichText::new(self.subtitle).size(13.0).color(t.text_dim)).selectable(false).truncate());
        });

        let rest = if fit { ui.ctx().content_rect().height() * 0.7 } else { (height - HEADER - FOOTER).max(40.0) };
        let margin: i8 = if matches!(self.size, Size::Edge(..)) { 0 } else { 16 };
        let rest = rest - 2.0 * f32::from(margin);
        egui::Frame::NONE.inner_margin(margin).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt((self.id, "body")).max_height(rest).min_scrolled_height(rest).auto_shrink([false, fit]).show(ui, |ui| {
                ui.spacing_mut().item_spacing = gap.max(egui::vec2(8.0, 8.0));
                content(ui, Part::Body);
            });
        });

        let (foot, _) = ui.allocate_exact_size(egui::vec2(width, FOOTER), egui::Sense::hover());
        ui.painter().hline(foot.x_range(), foot.top(), egui::Stroke::new(1.0, t.dialog_rule));
        let mut row = ui.new_child(egui::UiBuilder::new().max_rect(foot.shrink2(egui::vec2(16.0, 0.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
        row.spacing_mut().item_spacing.x = 8.0;
        content(&mut row, Part::Buttons);
        row.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.visuals_mut().override_text_color = Some(t.text_dim);
            content(ui, Part::Status);
        });
        if let Size::Note { foot, .. } = self.size {
            egui::Frame::NONE.inner_margin(egui::Margin { left: 16, right: 16, top: 0, bottom: 14 }).show(ui, |ui| ui.add(egui::Label::new(egui::RichText::new(foot).color(t.text_dim)).wrap()));
        }
        close
    }
}

pub fn frame() -> egui::Frame {
    let t = solidcraft_theme::Tokens::get();
    egui::Frame::NONE.fill(t.dialog_bg).stroke(egui::Stroke::new(1.0, t.dialog_border)).corner_radius(10).shadow(egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: egui::Color32::from_black_alpha(80) })
}

fn front_key() -> egui::Id {
    egui::Id::unique("popup in front")
}

/// Whether the popup called `id` has the keys, in the main window or in one of its own.
pub fn has_keys(ctx: &egui::Context, id: &str) -> bool {
    let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique(("popup", id)));
    ctx.viewport_id() != egui::ViewportId::ROOT || ctx.data(|d| d.get_temp::<Option<egui::LayerId>>(front_key())).flatten() == Some(layer)
}

/// Whether Esc and Enter belong to a popup in the main window now, not to the board.
pub fn takes_keys(ctx: &egui::Context) -> bool {
    let front = ctx.data(|d| d.get_temp::<Option<egui::LayerId>>(front_key())).flatten();
    ctx.memory(|m| m.top_modal_layer().is_some() || front.is_some_and(|l| m.areas().is_visible(&l)))
}

/// Whether the keys go to the popup on `layer`, while others and the board can be used beside it:
/// it has just opened, or it was the last thing pressed. A menu opened from a popup is still that
/// popup's.
fn in_front(ctx: &egui::Context, layer: egui::LayerId, opening: bool) -> bool {
    let key = front_key();
    let was = ctx.data(|d| d.get_temp::<Option<egui::LayerId>>(key)).flatten();
    let gone = |l: &egui::LayerId| !ctx.memory(|m| m.areas().is_visible(l));
    let mut now = if opening || was.as_ref().is_some_and(gone) { Some(layer) } else { was };
    if ctx.input(|i| i.pointer.any_pressed())
        && let Some(at) = ctx.pointer_interact_pos()
    {
        match ctx.layer_id_at(at) {
            Some(l) if l == layer => now = Some(layer),
            Some(l) if l.order >= egui::Order::Foreground => {}
            _ => now = None,
        }
    }
    if now != was {
        ctx.data_mut(|d| d.insert_temp(key, now));
    }
    now == Some(layer)
}

/// Esc and Enter as they stood before the popup's widgets saw them.
struct Keys {
    esc: bool,
    enter: bool,
    /// The text box being typed in.
    typing: Option<egui::Id>,
}

impl Keys {
    fn read(ctx: &egui::Context) -> Self {
        let focused = ctx.memory(|m| m.focused());
        // A box drawn before the popup has let go already when Enter ended its line.
        let last = ctx.data(|d| d.get_temp::<egui::Id>(Self::last_typed())).filter(|id| focused.is_none() && ctx.memory(|m| m.had_focus_last_frame(*id)));
        let typing = focused.filter(|_| ctx.text_edit_focused()).or(last);
        // A focused button or box takes Enter for itself; a text field does not.
        let other_focus = focused.is_some() && typing.is_none();
        Keys {
            esc: !egui::Popup::is_any_open(ctx) && ctx.input(|i| i.key_pressed(egui::Key::Escape)),
            enter: !other_focus && !egui::Popup::is_any_open(ctx) && ctx.input(|i| i.key_pressed(egui::Key::Enter)),
            typing,
        }
    }

    fn last_typed() -> egui::Id {
        egui::Id::unique("popup last typed")
    }

    /// Whether Enter belongs to the text box being typed in: it starts a new line there (a box of
    /// one line has let go of the keyboard by now), or the box is not on the popup's `layer`.
    fn typed(&self, ctx: &egui::Context, layer: Option<egui::LayerId>) -> bool {
        let Some(id) = self.typing else { return false };
        ctx.memory(|m| m.has_focus(id)) || layer.is_some_and(|l| ctx.read_response(id).is_some_and(|r| r.layer_id != l))
    }

    /// Remember the text box being typed in, for the next frame's [`Self::read`].
    fn note(ctx: &egui::Context) {
        if ctx.text_edit_focused() && let Some(id) = ctx.memory(|m| m.focused()) {
            ctx.data_mut(|d| d.insert_temp(Self::last_typed(), id));
        }
    }

    /// Hand the keys to this popup, so nothing under it acts on them too.
    fn apply(self, ctx: &egui::Context, layer: Option<egui::LayerId>, shown: &mut Shown) {
        if self.esc {
            shown.close |= ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        }
        if self.enter && !self.typed(ctx, layer) {
            shown.enter = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        }
    }
}

fn styled_button(ui: &mut egui::Ui, button: egui::Button<'_>, enabled: bool) -> egui::Response {
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = egui::vec2(16.0, 6.0);
        ui.add_enabled(enabled, button.min_size(egui::vec2(0.0, 32.0)).corner_radius(6))
    })
    .inner
}

/// A popup's ordinary button.
pub fn button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    button_when(ui, text, true)
}

/// [`button`], greyed unless `enabled`.
pub fn button_when(ui: &mut egui::Ui, text: &str, enabled: bool) -> egui::Response {
    let edge = egui::Stroke::new(1.0, solidcraft_theme::Tokens::get().control_border);
    styled_button(ui, egui::Button::new(text).stroke(edge), enabled)
}

/// The popup's main action, filled with the accent colour. Say what it will do ("Place 10 Pads").
pub fn main_button(ui: &mut egui::Ui, text: &str, enabled: bool) -> egui::Response {
    let t = solidcraft_theme::Tokens::get();
    styled_button(ui, egui::Button::new(egui::RichText::new(text).color(t.on_accent)).fill(t.accent), enabled)
}

/// A one-line text field.
pub fn field(ui: &mut egui::Ui, text: &mut String, width: f32) -> egui::Response {
    search(ui, text, "", width)
}

/// A one-line text field that says in `hint`, while it is empty, what it searches.
pub fn search(ui: &mut egui::Ui, text: &mut String, hint: &str, width: f32) -> egui::Response {
    let edge = egui::Stroke::new(1.0, solidcraft_theme::Tokens::get().control_border);
    ui.scope(|ui| {
        ui.visuals_mut().widgets.inactive.bg_stroke = edge;
        ui.add(egui::TextEdit::singleline(text).hint_text(hint).desired_width(width).margin(egui::Margin::symmetric(8, 5)))
    })
    .inner
}

/// [`search`] for a filter: true while it is typed in.
pub fn filter_field(ui: &mut egui::Ui, text: &mut String, width: f32, hint: &str) -> bool {
    let r = search(ui, text, hint, width);
    r.has_focus() || r.lost_focus()
}

/// Keep the cursor in a prompt's field while nothing else has it.
pub fn keep_focus(ui: &egui::Ui, field: &egui::Response) {
    if !field.lost_focus() && ui.memory(|m| m.focused().is_none()) {
        field.request_focus();
    }
}

/// Whether Enter ended the line in `field`, a box with its own button beside it. The key goes to
/// that button, not to the popup's main action.
pub fn take_enter(ui: &egui::Ui, field: &egui::Response) -> bool {
    field.lost_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
}

/// What stops the main action, for the footer. Hover shows all of a long one.
pub fn problem(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(egui::RichText::new(text).color(solidcraft_theme::Tokens::get().error)).truncate());
}

/// Either/or: the choices side by side, the chosen one filled. True when it changed.
pub fn either_or<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, choices: &[(T, &str)]) -> bool {
    let t = solidcraft_theme::Tokens::get();
    let before = *value;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.spacing_mut().button_padding = egui::vec2(12.0, 5.0);
        for (i, (v, label)) in choices.iter().enumerate() {
            let on = *v == *value;
            let (first, last) = (i == 0, i + 1 == choices.len());
            let corners = egui::CornerRadius { nw: if first { 6 } else { 0 }, sw: if first { 6 } else { 0 }, ne: if last { 6 } else { 0 }, se: if last { 6 } else { 0 } };
            let b = egui::Button::new(*label).corner_radius(corners).min_size(egui::vec2(0.0, 30.0));
            if ui.add(if on { b.fill(t.accent_soft).stroke(egui::Stroke::new(1.0, t.accent)) } else { b }).clicked() {
                *value = *v;
            }
        }
    });
    before != *value
}

/// What a row or a filter is about.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(dead_code, reason = "the Review Changes window uses these next")]
pub enum Mark {
    Added,
    Changed,
    Removed,
    Warning,
    Checked,
}

/// The small square sign for a [`Mark`]; hover names it.
#[allow(dead_code, reason = "the Review Changes window uses this next")]
pub fn mark(ui: &mut egui::Ui, kind: Mark, side: f32) -> egui::Response {
    let t = solidcraft_theme::Tokens::get();
    let (colour, name, lines): (_, _, &[&[(f32, f32)]]) = match kind {
        Mark::Added => (t.form_success, "Add", &[&[(5.0, 10.0), (15.0, 10.0)], &[(10.0, 5.0), (10.0, 15.0)]]),
        Mark::Changed => (t.accent, "Change", &[&[(4.0, 7.0), (14.0, 7.0), (11.0, 4.0)], &[(16.0, 13.0), (6.0, 13.0), (9.0, 16.0)]]),
        Mark::Removed => (t.error, "Remove", &[&[(5.0, 10.0), (15.0, 10.0)]]),
        Mark::Warning => (t.warning, "Warning", &[&[(10.0, 4.0), (10.0, 11.0)], &[(10.0, 14.0), (10.0, 15.5)]]),
        Mark::Checked => (t.form_success, "Checked", &[&[(4.0, 10.0), (8.5, 14.5), (16.0, 6.0)]]),
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
    if kind != Mark::Checked {
        ui.painter().rect_filled(rect, 5, colour.gamma_multiply(0.22));
    }
    for line in lines {
        let points = line.iter().map(|&(x, y)| rect.min + egui::vec2(x, y) * (side / 20.0)).collect();
        ui.painter().line(points, egui::Stroke::new(1.8, colour));
    }
    response.on_hover_text(name)
}

/// A filter with its count, lit when chosen.
#[allow(dead_code, reason = "the Review Changes window uses this next")]
pub fn chip(ui: &mut egui::Ui, text: &str, count: usize, on: bool, kind: Option<Mark>) -> egui::Response {
    let t = solidcraft_theme::Tokens::get();
    let edge = if on { t.accent } else { t.dialog_rule };
    let fill = if on { t.accent_soft } else { egui::Color32::TRANSPARENT };
    egui::Frame::NONE
        .fill(fill)
        .stroke(egui::Stroke::new(1.0, edge))
        .corner_radius(7)
        .inner_margin(egui::Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(kind) = kind {
                    mark(ui, kind, 18.0);
                }
                ui.add(egui::Label::new(text).selectable(false));
                ui.add(egui::Label::new(egui::RichText::new(count.to_string()).strong()).selectable(false));
            });
        })
        .response
        .interact(egui::Sense::click())
}

/// A progress bar across the width; `None` when the total is unknown, which slides a block along.
pub fn bar(ui: &mut egui::Ui, height: f32, fraction: Option<f32>) {
    let t = solidcraft_theme::Tokens::get();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::hover());
    ui.painter().rect_filled(rect, height / 2.0, t.field);
    let (from, to) = match fraction {
        Some(f) => (0.0, f.clamp(0.0, 1.0)),
        None => {
            ui.ctx().request_repaint();
            let at = (ui.input(|i| i.time) * 0.8).rem_euclid(1.25) as f32;
            ((at - 0.25).max(0.0), at.min(1.0))
        }
    };
    if to > from {
        let part = egui::Rect::from_x_y_ranges(rect.left() + rect.width() * from..=rect.left() + rect.width() * to, rect.y_range());
        ui.painter().rect_filled(part, height / 2.0, t.accent);
    }
}

#[cfg(test)]
mod tests;
