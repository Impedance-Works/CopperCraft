//! A list row of a side panel: its indent, fold arrow, picture and name, then a dim note and, in
//! the Projects panel, the check and git marks at the right edge.

use super::fonts::bold;
use super::marks::{Check, Git, Mark};
use egui::{Align, Color32, FontId, Id, Painter, Pos2, Rect, Response, Role, Sense, Shape, Stroke, Ui, Vec2, WidgetInfo, pos2, vec2};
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

/// The small pictures of the rows and the toolbar, on a 16 x 16 grid.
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

type Line = &'static [(f32, f32)];

impl Glyph {
    fn lines(self) -> &'static [Line] {
        const PAGE: Line = &[(3., 2.), (10., 2.), (13., 5.), (13., 14.), (3., 14.), (3., 2.)];
        match self {
            Glyph::Project | Glyph::Folder => &[&[(2., 4.), (6., 4.), (7.5, 6.), (14., 6.), (14., 13.), (2., 13.), (2., 4.)]],
            Glyph::Sheet => &[PAGE, &[(5., 9.), (6.5, 9.), (7.5, 7.), (9., 11.), (10., 9.), (11., 9.)]],
            Glyph::Board => &[&[(2., 3.), (14., 3.), (14., 13.), (2., 13.), (2., 3.)], &[(5., 10.), (5., 8.), (7., 6.), (11., 6.)]],
            Glyph::Panel => &[
                &[(2., 3.), (7., 3.), (7., 7.), (2., 7.), (2., 3.)],
                &[(9., 3.), (14., 3.), (14., 7.), (9., 7.), (9., 3.)],
                &[(2., 9.), (7., 9.), (7., 13.), (2., 13.), (2., 9.)],
                &[(9., 9.), (14., 9.), (14., 13.), (9., 13.), (9., 9.)],
            ],
            Glyph::Library => &[
                &[(3., 3.), (6., 3.), (6., 13.), (3., 13.), (3., 3.)],
                &[(6., 3.), (9., 3.), (9., 13.), (6., 13.)],
                &[(10., 4.), (12.6, 3.3), (14.6, 12.7), (12., 13.3), (10., 4.)],
            ],
            Glyph::Part => &[
                &[(5., 3.), (11., 3.), (11., 13.), (5., 13.), (5., 3.)],
                &[(2., 5.5), (5., 5.5)],
                &[(2., 10.5), (5., 10.5)],
                &[(11., 5.5), (14., 5.5)],
                &[(11., 10.5), (14., 10.5)],
            ],
            Glyph::Symbol => &[&[(4., 3.), (13., 8.), (4., 13.), (4., 3.)], &[(1.5, 5.5), (4., 5.5)], &[(1.5, 10.5), (4., 10.5)], &[(13., 8.), (15., 8.)]],
            Glyph::Footprint => &[
                &[(5., 2.5), (11., 2.5), (11., 13.5), (5., 13.5), (5., 2.5)],
                &[(1.5, 4.5), (4., 4.5)],
                &[(1.5, 8.), (4., 8.)],
                &[(1.5, 11.5), (4., 11.5)],
                &[(12., 4.5), (14.5, 4.5)],
                &[(12., 8.), (14.5, 8.)],
                &[(12., 11.5), (14.5, 11.5)],
            ],
            Glyph::Net => &[&[(2., 12.), (8., 12.), (8., 4.), (14., 4.)]],
            Glyph::Stack => &[
                &[(8., 1.5), (15., 5.), (8., 8.5), (1., 5.), (8., 1.5)],
                &[(1., 8.), (8., 11.5), (15., 8.)],
                &[(1., 11.), (8., 14.5), (15., 11.)],
            ],
            Glyph::Job => &[PAGE, &[(5.5, 8.), (10.5, 8.)], &[(5.5, 10.5), (10.5, 10.5)]],
            Glyph::Variant => &[&[(4., 3.), (4., 13.)], &[(4., 6.), (5.1, 7.5), (7.5, 8.), (9.9, 8.5), (11., 10.), (11., 13.)]],
            Glyph::Save => &[&[(3., 3.), (11., 3.), (13., 5.), (13., 13.), (3., 13.), (3., 3.)], &[(5.5, 3.), (5.5, 6.5), (9.5, 6.5), (9.5, 3.)], &[(5., 13.), (5., 9.), (11., 9.), (11., 13.)]],
            Glyph::Plus => &[&[(8., 3.5), (8., 12.5)], &[(3.5, 8.), (12.5, 8.)]],
            Glyph::Tick => &[&[(3., 8.5), (6.2, 11.5), (13., 4.5)]],
            Glyph::Folds => &[&[(4., 6.), (8., 3.), (12., 6.)], &[(4., 10.), (8., 13.), (12., 10.)]],
            Glyph::Search => &[&[(7., 2.5), (10.2, 3.8), (11.5, 7.), (10.2, 10.2), (7., 11.5), (3.8, 10.2), (2.5, 7.), (3.8, 3.8), (7., 2.5)], &[(10.2, 10.2), (14., 14.)]],
        }
    }

    fn ink(self, t: &Tokens) -> Color32 {
        match self {
            Glyph::Project => warn_ink(t),
            Glyph::Sheet => if solidcraft_theme::is_dark() { Tokens::dark() } else { Tokens::light() }.accent,
            Glyph::Board | Glyph::Panel | Glyph::Footprint => t.sketch_ink,
            Glyph::Library | Glyph::Part | Glyph::Symbol => t.form_tab_ink,
            Glyph::Folder | Glyph::Net | Glyph::Stack | Glyph::Job | Glyph::Variant => t.form_dim,
            Glyph::Save | Glyph::Plus | Glyph::Tick | Glyph::Folds | Glyph::Search => t.form_ink,
        }
    }

    pub fn paint(self, p: &Painter, r: Rect, stroke: Stroke) {
        let s = r.width() / 16.0;
        for line in self.lines() {
            p.add(Shape::line(line.iter().map(|&(x, y)| r.min + vec2(x * s, y * s)).collect(), stroke));
        }
    }

    /// Draw it in its own colour in `r`, for a table's cell.
    pub fn draw(self, p: &Painter, r: Rect) {
        self.paint(p, r, Stroke::new(1.2, self.ink(&Tokens::get())));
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

fn badge_font(t: &Tokens) -> FontId {
    FontId::proportional((t.font_small - 1.0).max(9.0))
}

fn badge_size(ui: &Ui, t: &Tokens, text: &str) -> Vec2 {
    let galley = ui.painter().layout_no_wrap(text.into(), badge_font(t), t.accent);
    galley.size() + vec2(10.0, 4.0)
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
    /// A small pill beside the name, such as the project's format; it takes its own clicks.
    pub badge: Option<&'a str>,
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
        Row { glyph: glyph.into(), label, depth: 0, fold: Fold::Leaf, selected: false, strong: false, dirty: false, badge: None, value: "", note: "", warn: false, check: Check::default(), git: None }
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
        self.show_badged(ui, id, tip).0
    }

    /// [`Row::show`], also returning the badge's own response when the row has one.
    pub fn show_badged(&self, ui: &mut Ui, id: Id, tip: impl FnOnce() -> String) -> (Response, Option<Response>) {
        let t = Tokens::get();
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
        let resp = ui.interact(r, id, Sense::click());
        resp.widget_info(|| WidgetInfo::selected(Role::Button, true, self.selected, self.said()));
        lit(ui, &resp, self.selected, 0.0);
        let marks = self.marks(ui, r, &t);
        let right = marks.map_or(r.right() - RIGHT, |m| m.0.left());
        let badge_rect = self.text(ui, r, right, &t);
        let badge = badge_rect.map(|rect| {
            let text = self.badge.unwrap_or_default();
            let br = ui.interact(rect, id.with("badge"), Sense::click());
            br.widget_info(|| WidgetInfo::labeled(Role::Button, true, text));
            ui.painter().rect_filled(rect, rect.height() / 2.0, t.accent_soft);
            if br.hovered() || br.has_focus() {
                ui.painter().rect_stroke(rect, rect.height() / 2.0, Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
            }
            let galley = ui.painter().layout_no_wrap(text.into(), badge_font(&t), t.accent);
            ui.painter().galley(rect.center() - galley.size() / 2.0, galley, t.accent);
            br.on_hover_cursor(egui::CursorIcon::PointingHand)
        });
        let resp = resp.on_hover_ui(|ui| {
            let on = |m: Rect| ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| m.contains(p));
            let text = match marks {
                Some((check, _)) if on(check) && self.check.mark().is_some() => self.check.words(),
                Some((_, git)) if on(git) && self.git.is_some() => self.git_words(),
                _ => tip(),
            };
            ui.label(text);
        });
        (resp, badge)
    }

    /// The row as a screen reader says it.
    fn said(&self) -> String {
        let mut said = self.label.to_string();
        let badge = self.badge.unwrap_or_default();
        let check = self.check.mark().map(|_| self.check.words()).unwrap_or_default();
        for more in [badge, self.value, self.note, if self.dirty { "not saved" } else { "" }, &check, &self.git_words()] {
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
                Glyph::Tick.paint(ui.painter(), at, Stroke::new(1.4, t.form_success));
            }
            None => {}
        }
        Some((col(git.left(), wide), git))
    }

    /// The arrow, the picture, the name with its star, and the note up to `right`; returns where
    /// the badge goes when the row has one and it fits.
    fn text(&self, ui: &Ui, r: Rect, right: f32, t: &Tokens) -> Option<Rect> {
        let mut left = r.left() + Self::indent(self.depth);
        if self.fold != Fold::Leaf {
            let c = pos2(left - ARROW + 5.0, r.center().y);
            arrow(ui.painter(), c, self.fold == Fold::Open, t.form_dim);
        }
        if let Some(what) = self.glyph {
            // On whole pixels, so its straight lines stay sharp.
            let at: Pos2 = pos2(left, r.center().y - PICTURE / 2.0).round();
            what.paint(ui.painter(), Rect::from_min_size(at, vec2(PICTURE, PICTURE)), Stroke::new(1.1, what.ink(t)));
            left += PICTURE + 5.0;
        }
        let font = if self.strong { bold(ui, TEXT) } else { FontId::proportional(TEXT) };
        let star_span = if self.dirty { 12.0 } else { 0.0 };
        let badge_size = self.badge.map(|b| badge_size(ui, t, b));
        let badge_gap = badge_size.map_or(0.0, |s| 6.0 + s.x);
        let mut name = right;
        if !self.note.is_empty() {
            // The name comes first: the note gets what it leaves, or a quarter of the row.
            let wide = ui.painter().layout_no_wrap(self.label.into(), font.clone(), t.form_ink).size().x + star_span + badge_gap;
            let from = (left + wide + 8.0).min(right - (right - left) / 4.0);
            let ink = if self.warn { warn_ink(t) } else if self.selected { t.form_ink } else { t.form_dim };
            name -= line_text(ui, Rect::from_min_max(pos2(from, r.top()), pos2(right, r.bottom())), Align::Max, self.note, FontId::proportional(NOTE), ink) + 8.0;
        }
        let room = (name - star_span - badge_gap).max(left);
        let end = left + line_text(ui, Rect::from_min_max(pos2(left, r.top()), pos2(room, r.bottom())), Align::Min, self.label, font, t.form_ink);
        let from = (left + VALUE).max(end + 8.0);
        if !self.value.is_empty() && name - from > 12.0 {
            line_text(ui, Rect::from_min_max(pos2(from, r.top()), pos2(name, r.bottom())), Align::Min, self.value, FontId::proportional(NOTE), if self.selected { t.form_ink } else { t.form_dim });
        }
        if self.dirty {
            line_text(ui, Rect::from_min_max(pos2(end + 3.0, r.top()), pos2(end + 12.0, r.bottom())), Align::Min, "*", FontId::proportional(TEXT), t.form_ink);
        }
        let size = badge_size?;
        let rect = Rect::from_min_size(pos2(end + star_span + 6.0, r.center().y - size.y / 2.0), size);
        (rect.left() >= left && rect.right() <= name).then_some(rect)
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
    let ink = if enabled { what.ink(&t) } else { t.form_dim.gamma_multiply(0.5) };
    what.paint(ui.painter(), Rect::from_center_size(r.center(), vec2(15.0, 15.0)), Stroke::new(1.1, ink));
    resp.on_hover_text(tip)
}

/// A dim line of text among the rows, where the name of a row this deep would be.
pub fn heading(ui: &mut Ui, text: &str, depth: usize) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    let left = r.left() + if depth == 0 { 10.0 } else { Row::indent(depth) + PICTURE + 5.0 };
    line_text(ui, Rect::from_min_max(pos2(left, r.top()), r.max), Align::Min, text, FontId::proportional(NOTE), Tokens::get().form_dim);
}
