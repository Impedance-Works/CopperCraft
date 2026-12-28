//! A list row of a side panel: its indent, fold arrow, picture and name, then a dim note and, in
//! the Projects panel, the check and git marks at the right edge.

use super::eco::view::bold;
use super::icons;
use super::panels::project_marks::{Check, Git, Mark};
use egui::{Align, Color32, FontId, Id, Painter, Pos2, Rect, Response, Role, Sense, Shape, Stroke, Ui, WidgetInfo, pos2, vec2};
use solidcraft_theme::Tokens;

pub const ROW: f32 = 20.0;
/// Ordinary text in every side panel, and the dim words beside it: counts, units and notes.
pub const TEXT: f32 = 13.0;
pub const NOTE: f32 = TEXT - 1.0;
const INDENT: f32 = 14.0;
/// The space left of the first row's arrow, and what the arrow and the picture take.
const LEFT: f32 = 4.0;
const ARROW: f32 = 12.0;
const PICTURE: f32 = 16.0;
/// The space right of the marks, and the least a mark takes.
const RIGHT: f32 = 7.0;
const CHECK: f32 = 15.0;
const GIT: f32 = 16.0;
/// Where a row's second column starts, from the start of its name.
const VALUE: f32 = 60.0;

/// The small pictures of the rows and the toolbar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Glyph {
    Project,
    Folder,
    Sheet,
    Board,
    Panel,
    Library,
    Part,
    Symbol,
    Footprint,
    Net,
    Stack,
    Job,
    Variant,
    Save,
    Plus,
    Tick,
    Folds,
    Search,
}

impl Glyph {
    /// Its drawing in `ui/icons.txt`.
    pub(super) fn icon(self) -> &'static str {
        match self {
            Glyph::Project => "project",
            Glyph::Folder => "folder",
            Glyph::Sheet => "sheet",
            Glyph::Board => "board",
            Glyph::Panel => "panel",
            Glyph::Library => "library",
            Glyph::Part => "part",
            Glyph::Symbol => "symbol",
            Glyph::Footprint => "footprint",
            Glyph::Net => "net-row",
            Glyph::Stack => "layer-stack",
            Glyph::Job => "job",
            Glyph::Variant => "variant",
            Glyph::Save => "save",
            Glyph::Plus => "plus",
            Glyph::Tick => "tick",
            Glyph::Folds => "folds",
            Glyph::Search => "search",
        }
    }

    /// Its ink, and the colour of the part that tells its kind.
    fn inks(self, t: &Tokens) -> (Color32, Color32) {
        let ink = t.form_ink;
        match self {
            Glyph::Project => (warn_ink(t), warn_ink(t)),
            Glyph::Folder => (t.form_dim, t.form_dim),
            Glyph::Sheet => (ink, t.accent),
            Glyph::Board | Glyph::Panel | Glyph::Footprint => (ink, t.sketch_ink),
            Glyph::Library | Glyph::Part | Glyph::Symbol => (ink, t.form_tab_ink),
            Glyph::Net | Glyph::Stack | Glyph::Job | Glyph::Variant => (ink, icons::copper()),
            Glyph::Save | Glyph::Plus | Glyph::Tick | Glyph::Folds | Glyph::Search => (ink, ink),
        }
    }

    pub fn paint(self, p: &Painter, r: Rect, (ink, accent): (Color32, Color32)) {
        icons::paint_two(p, r, self.icon(), ink, accent);
    }

    /// Draw it in its own colours in `r`, for a table's cell.
    pub fn draw(self, p: &Painter, r: Rect) {
        self.paint(p, r, self.inks(&Tokens::get()));
    }
}

/// The ground of a row that is picked, under the pointer or has the keyboard.
pub fn lit(ui: &Ui, row: &Response, selected: bool, round: f32) {
    let t = Tokens::get();
    if selected || row.hovered() || row.has_focus() || row.context_menu_opened() {
        ui.painter().rect_filled(row.rect, round, if selected { t.accent_soft } else { t.hover });
    }
    if row.has_focus() {
        ui.painter().rect_stroke(row.rect, round, Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
    }
}

/// Amber that reads as text on the card in both themes.
pub fn warn_ink(t: &Tokens) -> Color32 {
    if solidcraft_theme::is_dark() { t.warning } else { t.pref_note }
}

/// Red that reads as text on the card in both themes.
pub fn error_ink(t: &Tokens) -> Color32 {
    if solidcraft_theme::is_dark() { t.error } else { t.form_error }
}

/// Text on one line in `r`, cut with an ellipsis if it does not fit; returns the width it took.
pub fn line_text(ui: &Ui, r: Rect, align: Align, text: &str, font: FontId, ink: Color32) -> f32 {
    let mut job = egui::text::LayoutJob::simple_singleline(text.into(), font, ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width(r.width().max(0.0));
    let galley = ui.painter().layout_job(job);
    let size = galley.size();
    let x = if align == Align::Max { r.right() - size.x } else { r.left() };
    ui.painter().galley(pos2(x, r.center().y - size.y / 2.0), galley, ink);
    size.x
}

/// The small arrow of what folds: down while it is open, right while it is not.
pub fn arrow(p: &Painter, at: Pos2, open: bool, ink: Color32) {
    let line = if open { [vec2(-3.0, -1.5), vec2(0.0, 1.5), vec2(3.0, -1.5)] } else { [vec2(-1.5, -3.0), vec2(1.5, 0.0), vec2(-1.5, 3.0)] };
    p.add(Shape::line(line.iter().map(|&d| at + d).collect(), Stroke::new(1.0, ink)));
}

/// Whether a row has others inside it, and whether they show.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Fold {
    #[default]
    Leaf,
    Shut,
    Open,
}

impl Fold {
    pub fn of(open: bool) -> Fold {
        if open { Fold::Open } else { Fold::Shut }
    }
}

pub struct Row<'a> {
    pub glyph: Option<Glyph>,
    pub label: &'a str,
    pub depth: usize,
    pub fold: Fold,
    pub selected: bool,
    pub strong: bool,
    /// Has changes that are not saved: a star after its name.
    pub dirty: bool,
    /// A dim second column after the name, at the same place in every row this deep.
    pub value: &'a str,
    pub note: &'a str,
    /// The note is something to fix.
    pub warn: bool,
    pub check: Check,
    pub git: Option<Git>,
}

/// Where a row's marks are: none, or the check and the git mark.
type Marks = Option<(Rect, Rect)>;

impl<'a> Row<'a> {
    pub fn new(glyph: impl Into<Option<Glyph>>, label: &'a str) -> Self {
        Row { glyph: glyph.into(), label, depth: 0, fold: Fold::Leaf, selected: false, strong: false, dirty: false, value: "", note: "", warn: false, check: Check::default(), git: None }
    }

    /// Where rows this deep start their picture, from the left of the panel.
    pub fn indent(depth: usize) -> f32 {
        LEFT + INDENT * depth.min(10) as f32 + ARROW
    }

    /// Whether the pointer is on the arrow of a row this deep (a click there only folds it).
    pub fn on_fold(r: &Response, depth: usize) -> bool {
        r.interact_pointer_pos().is_some_and(|p| p.x < r.rect.left() + Self::indent(depth) + 2.0)
    }

    /// Whether the pointer is on the note at the right of a row.
    pub fn on_note(r: &Response) -> bool {
        r.interact_pointer_pos().is_some_and(|p| p.x > r.rect.right() - 90.0)
    }

    /// Draw it. `tip` is what resting the pointer on the row says; on a mark, the mark says itself.
    pub fn show(&self, ui: &mut Ui, id: Id, tip: impl FnOnce() -> String) -> Response {
        let t = Tokens::get();
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
        let resp = ui.interact(r, id, Sense::click());
        resp.widget_info(|| WidgetInfo::selected(Role::Button, true, self.selected, self.said()));
        lit(ui, &resp, self.selected, 0.0);
        let marks = self.marks(ui, r, &t);
        let right = marks.map_or(r.right() - RIGHT, |m| m.0.left());
        self.text(ui, r, right, &t);
        resp.on_hover_ui(|ui| {
            let on = |m: Rect| ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| m.contains(p));
            let text = match marks {
                Some((check, _)) if on(check) && self.check.mark().is_some() => self.check.words(),
                Some((_, git)) if on(git) && self.git.is_some() => self.git_words(),
                _ => tip(),
            };
            ui.label(text);
        })
    }

    /// The row as a screen reader says it.
    fn said(&self) -> String {
        let mut said = self.label.to_string();
        let check = self.check.mark().map(|_| self.check.words()).unwrap_or_default();
        for more in [self.value, self.note, if self.dirty { "not saved" } else { "" }, &check, &self.git_words()] {
            if !more.is_empty() {
                said = format!("{said}, {more}");
            }
        }
        said
    }

    fn git_words(&self) -> String {
        match (self.git, self.fold == Fold::Shut) {
            (None, _) => String::new(),
            (Some(Git::Changed), false) => "Changed in git".into(),
            (Some(Git::New), false) => "New: not in git yet".into(),
            (Some(Git::Changed), true) => "Files in here are changed in git".into(),
            (Some(Git::New), true) => "Files in here are new: not in git yet".into(),
        }
    }

    fn marks(&self, ui: &Ui, r: Rect, t: &Tokens) -> Marks {
        let mark = self.check.mark();
        if mark.is_none() && self.git.is_none() {
            return None;
        }
        let right = r.right() - RIGHT;
        let col = |right: f32, w: f32| Rect::from_min_max(pos2(right - w, r.top()), pos2(right, r.bottom()));
        let git = col(right, GIT);
        if let Some(g) = self.git {
            let (letter, ink) = match g {
                Git::Changed => ("M", warn_ink(t)),
                Git::New => ("A", t.form_success),
            };
            line_text(ui, git, Align::Max, letter, FontId::proportional(TEXT), ink);
        }
        let mut wide = CHECK;
        let number = |n: usize, ink: Color32| line_text(ui, col(git.left(), 60.0), Align::Max, &n.to_string(), FontId::proportional(TEXT), ink) + 4.0;
        match mark {
            Some(Mark::Errors(n)) => wide = wide.max(number(n, error_ink(t))),
            Some(Mark::Warnings(n)) => wide = wide.max(number(n, warn_ink(t))),
            Some(Mark::Clean) => {
                let at = Rect::from_center_size(pos2(git.left() - 5.0, r.center().y), vec2(12.0, 12.0));
                Glyph::Tick.paint(ui.painter(), at, (t.form_success, t.form_success));
            }
            None => {}
        }
        Some((col(git.left(), wide), git))
    }

    /// The arrow, the picture, the name with its star, and the note up to `right`.
    fn text(&self, ui: &Ui, r: Rect, right: f32, t: &Tokens) {
        let mut left = r.left() + Self::indent(self.depth);
        if self.fold != Fold::Leaf {
            let c = pos2(left - ARROW + 5.0, r.center().y);
            arrow(ui.painter(), c, self.fold == Fold::Open, t.form_dim);
        }
        if let Some(what) = self.glyph {
            // On whole pixels, so its straight lines stay sharp.
            let at: Pos2 = pos2(left, r.center().y - PICTURE / 2.0).round();
            what.paint(ui.painter(), Rect::from_min_size(at, vec2(PICTURE, PICTURE)), what.inks(t));
            left += PICTURE + 5.0;
        }
        let font = if self.strong { bold(ui, TEXT) } else { FontId::proportional(TEXT) };
        let star = if self.dirty { 9.0 } else { 0.0 };
        let mut name = right;
        if !self.note.is_empty() {
            // The name comes first: the note gets what it leaves, or a quarter of the row.
            let wide = ui.painter().layout_no_wrap(self.label.into(), font.clone(), t.form_ink).size().x;
            let from = (left + wide + star + 8.0).min(right - (right - left) / 4.0);
            let ink = if self.warn { warn_ink(t) } else if self.selected { t.form_ink } else { t.form_dim };
            name -= line_text(ui, Rect::from_min_max(pos2(from, r.top()), pos2(right, r.bottom())), Align::Max, self.note, FontId::proportional(NOTE), ink) + 8.0;
        }
        let end = left + line_text(ui, Rect::from_min_max(pos2(left, r.top()), pos2(name - star, r.bottom())), Align::Min, self.label, font, t.form_ink);
        let from = (left + VALUE).max(end + 8.0);
        if !self.value.is_empty() && name - from > 12.0 {
            line_text(ui, Rect::from_min_max(pos2(from, r.top()), pos2(name, r.bottom())), Align::Min, self.value, FontId::proportional(NOTE), if self.selected { t.form_ink } else { t.form_dim });
        }
        if self.dirty {
            line_text(ui, Rect::from_min_max(pos2(end + 3.0, r.top()), pos2(end + 12.0, r.bottom())), Align::Min, "*", FontId::proportional(TEXT), t.form_ink);
        }
    }
}

/// A toolbar button: a picture that says what it does when the pointer rests on it.
pub fn tool(ui: &mut Ui, what: Glyph, name: &str, tip: &str, enabled: bool) -> Response {
    let t = Tokens::get();
    let (r, resp) = ui.allocate_exact_size(vec2(23.0, 22.0), if enabled { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, name));
    if enabled && (resp.hovered() || resp.has_focus()) {
        ui.painter().rect_filled(r, 0.0, t.hover);
    }
    let ink = if enabled { t.form_ink } else { t.form_dim.gamma_multiply(0.5) };
    what.paint(ui.painter(), Rect::from_center_size(r.center(), vec2(15.0, 15.0)), (ink, ink));
    resp.on_hover_text(tip)
}

/// A dim line of text among the rows, where the name of a row this deep would be.
pub fn heading(ui: &mut Ui, text: &str, depth: usize) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    let left = r.left() + if depth == 0 { 10.0 } else { Row::indent(depth) + PICTURE + 5.0 };
    line_text(ui, Rect::from_min_max(pos2(left, r.top()), r.max), Align::Min, text, FontId::proportional(NOTE), Tokens::get().form_dim);
}
