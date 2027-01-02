//! A bill of materials as the app shows it: the rows `reports.bill_of_materials` gives, what is wrong
//! with each, and the table that the BOM tab, the preview of an export, Pick and Place and Variant
//! Management draw their rows in.

use coppercraft_outjob::{share, wrap};
use egui::{Color32, Rect, Sense, Stroke, Ui, pos2, vec2};
use serde_json::Value;
use solidcraft_theme::Tokens;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Ok,
    Warning,
    Error,
    NotFitted,
}

impl Status {
    pub fn color(self) -> Color32 {
        let t = Tokens::get();
        match self {
            Status::Ok => t.form_success,
            Status::Warning => t.warning,
            Status::Error => t.error,
            Status::NotFitted => t.text_dim,
        }
    }
}

pub struct Line {
    /// Its number in the whole bill, whatever is shown of it.
    pub number: u64,
    pub parts: Vec<String>,
    pub status: Status,
    /// The kinds of its problems.
    pub problems: Vec<String>,
    /// The columns that look different here, by place.
    pub looks: Vec<(usize, Look)>,
    pub cells: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Look {
    /// The variant changes it.
    Changed,
    Dim,
    /// Something the buyer misses.
    Missing,
    Error,
}

pub struct Problem {
    pub kind: String,
    pub error: bool,
    pub parts: Vec<String>,
    pub details: Vec<String>,
}

pub struct Bill {
    pub columns: Vec<String>,
    pub lines: Vec<Line>,
    pub problems: Vec<Problem>,
    pub available: Vec<String>,
}

fn words(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().map(|v| v.as_str().unwrap_or_default().replace('\n', " ")).collect()
}

/// "1 line", "3 lines".
pub fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

impl Bill {
    pub fn read(v: &Value) -> Bill {
        let columns = words(&v["columns"]);
        let lines = v["lines"].as_array().into_iter().flatten().zip(v["rows"].as_array().into_iter().flatten()).map(|(l, r)| Line {
            number: l["number"].as_u64().unwrap_or(0),
            parts: words(&l["parts"]),
            status: match l["status"].as_str() {
                Some("error") => Status::Error,
                Some("warning") => Status::Warning,
                Some("not_fitted") => Status::NotFitted,
                _ => Status::Ok,
            },
            problems: words(&l["problems"]),
            looks: words(&l["changed"]).iter().filter_map(|c| Some((columns.iter().position(|x| x == c)?, Look::Changed))).collect(),
            cells: words(r),
        }).collect();
        let problems = v["problems"].as_array().into_iter().flatten().map(|p| Problem {
            kind: p["kind"].as_str().unwrap_or_default().into(),
            error: p["severity"] == "error",
            parts: words(&p["parts"]),
            details: words(&p["details"]),
        }).collect();
        Bill { columns, lines, problems, available: words(&v["available"]) }
    }

    /// A table with nothing wrong in it, each line about the part in its first cell.
    pub fn plain(columns: Vec<String>, rows: impl Iterator<Item = (Vec<String>, Vec<(usize, Look)>)>) -> Bill {
        let lines = rows.zip(1..).map(|((cells, looks), number)| Line { number, parts: cells.first().cloned().into_iter().collect(), status: Status::Ok, problems: vec![], looks, cells }).collect();
        Bill { columns, lines, problems: vec![], available: vec![] }
    }

    /// Every column under its own name.
    pub fn cols(&self) -> Vec<Col> {
        self.columns.iter().enumerate().map(|(i, c)| Col::Cell(i, c.clone())).collect()
    }

    /// How many lines fail the check `kind`; the parts themselves when they are on no line.
    pub fn failing(&self, kind: &str) -> usize {
        match self.lines.iter().filter(|l| l.problems.iter().any(|p| p == kind)).count() {
            0 => self.problems.iter().filter(|p| p.kind == kind && kind == "not_on_board").map(|p| p.parts.len()).sum(),
            n => n,
        }
    }

    /// The lines with an error, and those with a warning (with the parts that are on no line).
    pub fn wrong(&self) -> (usize, usize) {
        let of = |s| self.lines.iter().filter(|l| l.status == s).count();
        (of(Status::Error), of(Status::Warning) + self.failing("not_on_board"))
    }

    /// How many parts the bill buys, and how many it leaves off.
    pub fn parts(&self) -> (usize, usize) {
        let of = |off| self.lines.iter().filter(|l| (l.status == Status::NotFitted) == off).map(|l| l.parts.len()).sum();
        (of(false), of(true))
    }

    fn shown(&self, f: &Filter) -> Vec<usize> {
        let find = f.search.trim().to_lowercase();
        let has = |l: &Line| find.is_empty() || l.cells.iter().any(|c| c.to_lowercase().contains(&find));
        let fails = |l: &Line| f.check.as_ref().is_none_or(|k| l.problems.contains(k));
        (0..self.lines.len()).filter(|&i| {
            let l = &self.lines[i];
            (f.not_fitted || l.status != Status::NotFitted) && fails(l) && has(l)
        }).collect()
    }
}

/// Which lines the table shows.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Filter {
    pub not_fitted: bool,
    pub search: String,
    /// Only the lines that fail this check.
    pub check: Option<String>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Col {
    Number,
    Status,
    /// A column of the bill, by place, under this heading.
    Cell(usize, String),
}

impl Col {
    fn title(&self) -> &str {
        match self {
            Col::Number => "#",
            Col::Status => "Status",
            Col::Cell(_, t) => t,
        }
    }

    fn text(&self, l: &Line) -> String {
        match self {
            Col::Number => l.number.to_string(),
            Col::Status if l.status == Status::NotFitted => "Not Fitted".into(),
            Col::Status => String::new(),
            Col::Cell(i, _) => match l.cells.get(*i).map(String::as_str) {
                Some("") if self.missing(l) => "None".into(),
                c => c.unwrap_or_default().into(),
            },
        }
    }

    /// Whether a long text is cut short to keep its row one line high.
    fn one_line(&self) -> bool {
        self.title() == "Description"
    }

    /// Whether the buyer misses what this column does not say.
    fn missing(&self, l: &Line) -> bool {
        let kind = match self.title() {
            "MPN" => "no_part_number",
            "Supplier PN" => "no_supplier_number",
            _ => return false,
        };
        l.problems.iter().any(|p| p == kind)
    }
}

const PAD: egui::Vec2 = vec2(8.0, 6.0);
/// What the square before a text takes.
const MARK: f32 = 18.0;

/// A table of a bill: only the rows in view are drawn, and the layout is kept until the bill, what is
/// shown of it or the width changes.
#[derive(Default)]
pub struct Table {
    bill: Option<Rc<Bill>>,
    key: Option<(Filter, [u32; 2], Vec<Col>)>,
    /// The lines shown, and the top of each with the end of the last.
    pub shown: Vec<usize>,
    tops: Vec<f32>,
    /// The height of the heading, as high as its tallest title.
    head: f32,
    widths: Vec<f32>,
    glyphs: HashMap<char, f32>,
    /// The column of the bill whose heading stands out.
    pub current: Option<usize>,
    /// A cell with a frame around it, by line and column shown, and where it was drawn.
    pub at: Option<(usize, usize)>,
    pub at_rect: Option<Rect>,
}

/// What was clicked in a [`Table`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Hit {
    /// The line of the bill, or none for the heading.
    pub line: Option<usize>,
    /// The column shown.
    pub col: usize,
    pub double: bool,
}

impl Table {
    fn width(&self, s: &str) -> f32 {
        s.chars().filter_map(|c| self.glyphs.get(&c)).sum()
    }

    /// `text` as it stands in a column `w` wide.
    fn lines(&self, text: &str, w: f32) -> Vec<String> {
        let room = w - 2.0 * PAD.x;
        if self.width(text) <= room { vec![text.to_string()] } else { wrap(text, |s| self.width(s) > room) }
    }

    /// `text` on one line in a column `w` wide, ending in an ellipsis when it does not fit.
    fn cut(&self, text: &str, w: f32) -> String {
        let room = w - 2.0 * PAD.x;
        if self.width(text) <= room {
            return text.to_string();
        }
        let mut used = self.width("\u{2026}");
        let kept: String = text.chars().take_while(|c| { used += self.glyphs.get(c).copied().unwrap_or(0.0); used <= room }).collect();
        format!("{}\u{2026}", kept.trim_end())
    }

    fn lay_out(&mut self, ui: &Ui, bill: &Rc<Bill>, filter: &Filter, cols: &[Col], font: &egui::FontId, line: f32) {
        let avail = (ui.available_width() - 12.0).max(200.0);
        let key = (filter.clone(), [avail.to_bits(), font.size.to_bits()], cols.to_vec());
        if self.key.as_ref() == Some(&key) && self.bill.as_ref().is_some_and(|b| Rc::ptr_eq(b, bill)) {
            return;
        }
        // Columns keep their width while the table is searched or filtered.
        let texts: Vec<Vec<String>> = cols.iter().map(|c| std::iter::once(c.title().to_string()).chain(bill.lines.iter().map(|l| c.text(l))).collect()).collect();
        self.glyphs.clear();
        ui.fonts_mut(|f| {
            for c in texts.iter().flatten().flat_map(|s| s.chars()).chain(['\u{2026}']) {
                self.glyphs.entry(c).or_insert_with(|| f.glyph_width(font, c));
            }
        });
        let marked = |c: &Col| matches!(c, Col::Cell(n, _) if bill.lines.iter().any(|l| l.looks.contains(&(*n, Look::Missing)) || l.looks.contains(&(*n, Look::Error))));
        let marks: Vec<f32> = cols.iter().map(|c| if marked(c) { MARK } else { 0.0 }).collect();
        let pads: Vec<f32> = marks.iter().map(|m| 2.0 * PAD.x + 1.0 + m).collect();
        let mut widths: Vec<f32> = texts.iter().zip(&pads).map(|(c, p)| (c.iter().map(|s| self.width(s)).fold(0.0, f32::max) + p).min(avail * 0.5)).collect();
        let spare = avail - widths.iter().sum::<f32>();
        if spare < 0.0 {
            // What a column keeps: its title and a status whole, the words of the rest, and nothing
            // of one that is cut short.
            let least: Vec<f32> = cols.iter().zip(&texts).zip(&pads).map(|((c, t), p)| {
                let of = |(i, s): (usize, &String)| match c {
                    _ if i == 0 || *c == Col::Status => self.width(s),
                    _ if c.one_line() => 0.0,
                    _ => s.split(' ').map(|w| self.width(w)).fold(0.0, f32::max),
                };
                t.iter().enumerate().map(of).fold(0.0, f32::max) + p
            }).collect();
            // Narrower than its words, the table scrolls sideways instead of breaking them.
            let floor: f32 = least.iter().zip(&widths).map(|(l, w)| l.min(*w)).sum();
            widths = share(&widths, &least, avail.max(floor + 1.0));
        } else {
            let wide = |c: &Col| matches!(c, Col::Cell(..));
            let total: f32 = cols.iter().zip(&widths).filter(|c| wide(c.0)).map(|c| c.1).sum();
            for (_, w) in cols.iter().zip(&mut widths).filter(|c| wide(c.0)) {
                *w += spare * *w / total;
            }
        }
        self.shown = bill.shown(filter);
        // The first text of every column is its title.
        let height = |i: usize| cols.iter().zip(&texts).zip(widths.iter().zip(&marks)).filter(|((c, _), _)| i == 0 || !c.one_line()).map(|((_, t), (w, m))| self.lines(&t[i], w - m).len()).max().unwrap_or(1) as f32 * line + 2.0 * PAD.y;
        let head = height(0);
        let mut tops = vec![0.0];
        for &i in &self.shown {
            tops.push(tops[tops.len() - 1] + height(i + 1));
        }
        (self.head, self.tops) = (head, tops);
        self.widths = widths;
        (self.bill, self.key) = (Some(bill.clone()), Some(key));
    }

    fn col_at(&self, x: f32) -> usize {
        let mut end = 0.0;
        self.widths.iter().position(|w| { end += w; x < end }).unwrap_or(self.widths.len().saturating_sub(1))
    }

    /// Draw the table in what is left of `ui`; returns what was clicked.
    pub fn show(&mut self, ui: &mut Ui, bill: &Rc<Bill>, filter: &Filter, cols: &[Col], selected: Option<usize>) -> Option<Hit> {
        let t = Tokens::get();
        let font = egui::TextStyle::Body.resolve(ui.style());
        let line = ui.fonts_mut(|f| f.row_height(&font)).ceil();
        self.lay_out(ui, bill, filter, cols, &font, line);
        let head = self.head;
        let total = vec2(self.widths.iter().sum(), head + self.tops[self.shown.len()]);
        if total.x > ui.available_width() {
            // More columns than there is room for: the bar says so without the mouse over it.
            ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
        }
        let (mut hit, mut at_rect) = (None, None);
        egui::ScrollArea::both().auto_shrink([false, false]).show_viewport(ui, |ui, view| {
            let (all, _) = ui.allocate_exact_size(total, Sense::hover());
            let (top, end) = (all.top() + view.top(), all.left() + total.x.max(view.right()));
            let clicked = |r: &egui::Response, line| {
                let p = r.interact_pointer_pos().filter(|_| r.clicked())?;
                Some(Hit { line, col: self.col_at(p.x - all.left()), double: r.double_clicked() })
            };
            let first = self.tops.partition_point(|y| *y <= view.top()).saturating_sub(1);
            let rows = self.shown.iter().enumerate().skip(first).take_while(|(k, _)| self.tops[*k] < view.bottom());
            for (k, &i) in rows {
                let l = &bill.lines[i];
                let r = Rect::from_min_max(pos2(all.left(), all.top() + head + self.tops[k]), pos2(end, all.top() + head + self.tops[k + 1]));
                let mut resp = ui.interact(r, ui.scope_id().with(("bom-line", i)), Sense::click());
                hit = clicked(&resp, Some(i)).or(hit);
                if selected == Some(i) {
                    ui.painter().rect_filled(r, 0.0, t.selected_bg);
                }
                let mut x = r.left();
                for (n, (c, w)) in cols.iter().zip(&self.widths).enumerate() {
                    let mut cell = Rect::from_min_size(pos2(x, r.top()), vec2(*w, r.height()));
                    x += w;
                    if self.at == Some((i, n)) {
                        ui.painter().rect_stroke(cell.shrink(1.0), 2.0, Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
                        at_rect = Some(cell);
                    }
                    if *c == Col::Status && l.status != Status::NotFitted {
                        square(ui, pos2(cell.left() + PAD.x + 7.0, r.top() + PAD.y + line / 2.0), l.status.color());
                        if !l.problems.is_empty() && resp.hover_pos().is_some_and(|p| cell.contains(p) && p.y > top + head) {
                            let said: Vec<&str> = l.problems.iter().map(|k| title(k)).collect();
                            resp = resp.on_hover_text(said.join("\n"));
                        }
                    }
                    let look = |k| matches!(c, Col::Cell(n, _) if l.looks.contains(&(*n, k)));
                    if let Some(color) = look(Look::Missing).then_some(t.warning).or(look(Look::Error).then_some(t.error)) {
                        square(ui, pos2(cell.left() + PAD.x + 6.0, r.top() + PAD.y + line / 2.0), color);
                        cell.min.x += MARK;
                    }
                    if c.one_line() && self.cut(&c.text(l), cell.width()) != c.text(l) && resp.hover_pos().is_some_and(|p| cell.contains(p) && p.y > top + head) {
                        resp = resp.on_hover_text(c.text(l));
                    }
                    let color = if l.status == Status::NotFitted || look(Look::Dim) { t.text_dim } else if c.missing(l) { t.warning } else { t.text };
                    self.cell(ui, cell, &c.text(l), c, (color, look(Look::Changed) || look(Look::Error)), &font);
                }
                ui.painter().hline(r.x_range(), r.bottom(), Stroke::new(1.0, t.file_border));
            }
            // The heading stays in view, over the rows.
            let bar = Rect::from_min_max(pos2(all.left(), top), pos2(end, top + head));
            hit = clicked(&ui.interact(bar, ui.scope_id().with("bom-head"), Sense::click()), None).or(hit);
            ui.painter().rect_filled(bar, 0.0, t.panel_header);
            ui.painter().hline(bar.x_range(), bar.bottom(), Stroke::new(1.0, t.file_border));
            let mut x = all.left();
            for (c, w) in cols.iter().zip(&self.widths) {
                let on = matches!(c, Col::Cell(n, _) if self.current == Some(*n));
                self.cell(ui, Rect::from_min_size(pos2(x, top), vec2(*w, head)), c.title(), c, (if on { t.text } else { t.text_dim }, on), &font);
                x += w;
            }
            // A cell under the heading or out of view is no place to type in.
            at_rect = at_rect.filter(|r| r.top() >= bar.bottom() - 1.0 && ui.clip_rect().contains_rect(r.shrink(2.0)));
        });
        self.at_rect = at_rect;
        hit
    }

    /// [`Table::show`] in `frame`, with a line around it.
    #[allow(clippy::too_many_arguments, reason = "those of show, and where")]
    pub fn show_in(&mut self, ui: &mut Ui, id: &str, frame: Rect, bill: &Rc<Bill>, filter: &Filter, cols: &[Col], selected: Option<usize>) -> Option<Hit> {
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(frame.shrink(1.0)).id_salt(id));
        inner.set_clip_rect(frame.shrink(1.0).intersect(ui.clip_rect()));
        let hit = self.show(&mut inner, bill, filter, cols, selected);
        ui.painter().rect_stroke(frame, 4.0, Stroke::new(1.0, Tokens::get().dialog_border), egui::StrokeKind::Inside);
        hit
    }

    fn cell(&self, ui: &Ui, r: Rect, text: &str, col: &Col, (color, bold): (Color32, bool), font: &egui::FontId) {
        if text.is_empty() {
            return;
        }
        let right = matches!(col.title(), "Quantity" | "Qty");
        let said = if col.one_line() { self.cut(text, r.width()) } else { self.lines(text, r.width()).join("\n") };
        let galley = ui.painter().layout_no_wrap(said, font.clone(), color);
        let x = if right { r.right() - PAD.x - galley.size().x } else { r.left() + PAD.x };
        // The app has no bold font: drawn twice, a hair apart.
        for dx in if bold { &[0.0, 0.6][..] } else { &[0.0][..] } {
            ui.painter().galley(pos2(x + dx, r.top() + PAD.y), galley.clone(), color);
        }
    }
}

/// The rest of a popup's body, which a table fills and scrolls by itself.
pub fn rest(ui: &Ui) -> Rect {
    let (at, clip) = (ui.cursor().min, ui.clip_rect());
    Rect::from_min_max(at, pos2(at.x + ui.available_width(), clip.bottom().max(at.y + 160.0)))
}

/// The coloured square that marks a line or a check.
pub fn square(ui: &Ui, centre: egui::Pos2, color: Color32) {
    ui.painter().rect_filled(Rect::from_center_size(centre, vec2(12.0, 12.0)), 3.0, color);
}

/// The check that finds problems of `kind`, by its name in the list.
pub fn title(kind: &str) -> &str {
    CHECKS.iter().find(|c| c.0 == kind).map_or(kind, |c| c.1)
}

/// The checks of a bill, by problem kind. The first six are always listed, the others when they fail.
pub const CHECKS: [(&str, &str); 9] = [
    ("value_part_number", "Value does not match the MPN"),
    ("board_differs", "Board does not match the schematic"),
    ("no_supplier_number", "No supplier part number"),
    ("no_part_number", "No MPN"),
    ("several_part_numbers", "One line, two MPNs"),
    ("not_on_board", "Part is not on the board"),
    ("alternate_footprint", "Alternate has another footprint"),
    ("not_in_schematic", "Part is not in the schematic"),
    ("only_on_board", "Field is only on the board"),
];
