//! A title block down the whole right edge of a sheet: [`Column`] is the band, and each [`Row`]
//! stacks down from its top or up from its bottom. Text wraps, a row whose fields are all empty is
//! left out, and a list row repeats for every note or revision the fields hold.
//!
//! What gives way when the sheet is too short, in order: a long text shrinks, then ends in an
//! ellipsis; then lists drop entries, showing first what each row's `keep` asks for and saying how
//! many are left out. The rows that are not lists always stay.

use super::{Art, Fields, Font, Prim, inter, is_zero};
use crate::Id;
use crate::geom::{Coord, Point, Rect, pt};
use serde::{Deserialize, Serialize};

/// The smallest capitals a text shrinks to before it is cut short.
const SMALLEST: Coord = 1_450_000;

/// The band a column title block fills, and the look of what surrounds it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Column {
    pub width: Coord,
    /// Clear space inside the band: left and right, then top and bottom.
    pub pad: Point,
    #[serde(with = "colour")]
    pub fill: u32,
    /// The thin lines between rows.
    #[serde(with = "colour")]
    pub rule: u32,
    /// The zone numbers and letters.
    #[serde(with = "colour")]
    pub zones: u32,
}

impl Column {
    /// The band on `paper`: its right edge, full height.
    pub fn band(&self, paper: Rect) -> Rect {
        Rect { min: pt(paper.max.x - self.width, paper.min.y), max: paper.max }
    }
}

/// One row of a column title block.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub id: Id,
    /// Stacked up from the bottom of the column instead of down from its top.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bottom: bool,
    /// Clear space above the row.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub gap: Coord,
    /// The row's height with every text on one line; each further line adds its `leading`.
    pub height: Coord,
    /// A thin line across the row's top.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rule: bool,
    /// The numbered fields this row belongs to: "Note" for `{Note1}`, `{Note2}`... The row is left
    /// out when the list is empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub list: String,
    /// Repeat the row for each entry of `list`, `#` in its texts being the entry's number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub each: Option<Each>,
    pub cells: Vec<Cell>,
}

/// How a row repeats over its list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Each {
    /// The highest number first.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub newest_first: bool,
    /// How many entries to make room for before other lists take the rest.
    pub keep: usize,
    /// Drawn after the last entry when some are left out, `#` being how many, in a row this high.
    pub more: Cell,
    pub more_height: Coord,
}

/// One text or logo of a [`Row`], placed from the row's top left corner, y down.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Cell {
    pub x: Coord,
    /// The baseline of a text's first line, or a logo's top.
    pub y: Coord,
    /// The height of the capitals, or a logo's side.
    pub size: Coord,
    /// The right end of the cell; 0 for the column's.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub to: Coord,
    /// The text, with fields in braces.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bold: bool,
    #[serde(default, with = "colour")]
    pub rgb: u32,
    /// The colour in every entry of a list but the first drawn.
    #[serde(default, with = "colour::maybe", skip_serializing_if = "Option::is_none")]
    pub rest: Option<u32>,
    /// The most lines the text may take (0 is one), `leading` apart.
    #[serde(default, skip_serializing_if = "none")]
    pub lines: usize,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub leading: Coord,
    /// Start `x` after the end of the text before this one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub after: bool,
    /// Draw only when this field is set, or with a `!` before it only when it is not.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub when: String,
    /// A logo instead of a text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo: Option<Art>,
}

fn none(n: &usize) -> bool {
    *n == 0
}

/// Colours are `#RRGGBB` in a template.
mod colour {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(c: &u32, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(&format_args!("#{c:06X}"))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
        let t = String::deserialize(d)?;
        crate::sch_look::parse_hex6(&t).ok_or_else(|| D::Error::custom(format!("`{t}` is not a colour: use #RRGGBB")))
    }

    pub mod maybe {
        pub fn serialize<S: serde::Serializer>(c: &Option<u32>, s: S) -> Result<S::Ok, S::Error> {
            super::serialize(&c.unwrap_or_default(), s)
        }

        pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
            super::deserialize(d).map(Some)
        }
    }
}

/// A column's drawing, and in plain words what did not fit on the sheet.
#[derive(Default)]
pub struct Laid {
    pub prims: Vec<Prim>,
    pub cut: Vec<String>,
}

/// A row filled in: what to paint with the row's top left corner at the origin.
struct Block {
    gap: Coord,
    height: Coord,
    prims: Vec<Prim>,
    cut: Vec<String>,
}

/// The rows of one list entry by entry, and how many of them are shown.
struct List<'a> {
    row: &'a Row,
    each: &'a Each,
    entries: Vec<Block>,
    shown: usize,
}

impl List<'_> {
    fn height(&self, shown: usize) -> Coord {
        let rows: Coord = self.entries[..shown].iter().map(|b| b.gap + b.height).sum();
        rows + if shown < self.entries.len() { self.row.gap + self.each.more_height } else { 0 }
    }
}

enum Part<'a> {
    One(Block),
    Many(List<'a>),
}

impl Part<'_> {
    /// The room it takes with no list entry shown.
    fn least(&self) -> Coord {
        match self {
            Part::One(b) => b.gap + b.height,
            Part::Many(l) => l.height(0),
        }
    }
}

/// `text` broken into at most `most` lines no wider than `room`, a word longer than a line
/// broken inside; `None` when it needs more.
fn wrap(text: &str, bold: bool, cap: Coord, room: Coord, most: usize) -> Option<Vec<String>> {
    let fits = |s: &str| inter::width(s, bold, cap) <= room;
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let line = lines.last_mut().expect("starts with a line");
        let joined = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
        if fits(&joined) {
            *line = joined;
            continue;
        }
        if most > 1 && !line.is_empty() {
            lines.push(String::new());
        } else if most <= 1 {
            return None;
        }
        for c in word.chars() {
            let line = lines.last_mut().expect("starts with a line");
            line.push(c);
            if !fits(line) && line.chars().count() > 1 {
                line.pop();
                lines.push(c.to_string());
            }
        }
        if lines.len() > most {
            return None;
        }
    }
    (lines.len() <= most).then_some(lines)
}

/// `text` set in `room`: its lines and cap height, and whether it had to be cut short. It is
/// drawn smaller before it is cut.
fn set(text: &str, c: &Cell, room: Coord) -> (Vec<String>, Coord, bool) {
    let most = c.lines.max(1);
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    // One line shrinks as far as it has to; a wrapped text a little at a time, to stay a heading.
    let least = SMALLEST.min(c.size);
    let one = || (c.size as f64 * room as f64 / inter::width(&text, c.bold, c.size).max(1) as f64) as Coord;
    let sizes = if most == 1 { vec![c.size, one().clamp(least, c.size)] } else { [100, 85, 70].map(|k| (c.size * k / 100).max(least)).to_vec() };
    for &cap in &sizes {
        if let Some(lines) = wrap(&text, c.bold, cap, room, most) {
            return (lines, cap, false);
        }
    }
    let cap = sizes[sizes.len() - 1];
    let mut cut: Vec<char> = text.chars().collect();
    while cut.pop().is_some() {
        let short = format!("{}...", cut.iter().collect::<String>().trim_end());
        if let Some(lines) = wrap(&short, c.bold, cap, room, most) {
            return (lines, cap, true);
        }
    }
    (vec![], cap, true)
}

/// What the rows of a column are filled from.
struct Filler<'a> {
    c: &'a Column,
    rule_width: Coord,
    f: &'a Fields,
}

impl Filler<'_> {
    /// The clear width between the column's sides.
    fn width(&self) -> Coord {
        self.c.width - 2 * self.c.pad.x
    }

    /// `row` showing `cells`, `height` high, with its fields filled in; `None` when it has fields
    /// and all of them are empty. `number` stands for `#`, and `first` is false for the entries of
    /// a list after the first drawn.
    fn block(&self, row: &Row, cells: &[Cell], height: Coord, number: Option<usize>, first: bool) -> Option<Block> {
        let mut out = Block { gap: row.gap, height, prims: vec![], cut: vec![] };
        if row.rule {
            out.prims.push(Prim::Line { a: Point::ZERO, b: pt(self.width(), 0), width: self.rule_width, rgb: self.c.rule });
        }
        let is_set = |n: &str| self.f.get(n).is_some_and(|v| !v.trim().is_empty());
        let (mut extra, mut end) = (0, 0);
        let (mut fields, mut filled) = (false, false);
        for c in cells.iter().filter(|c| c.when.is_empty() || c.when.strip_prefix('!').map_or_else(|| is_set(&c.when), |n| !is_set(n))) {
            if let Some(art) = c.logo {
                out.prims.push(Prim::Logo { min: pt(c.x, -c.y - c.size), max: pt(c.x + c.size, -c.y), fallback: String::new(), art });
                continue;
            }
            let pattern = number.map_or_else(|| c.text.clone(), |n| c.text.replace('#', &n.to_string()));
            let text = self.f.fill(&pattern);
            let empty = text.trim().is_empty();
            fields |= pattern.contains('{');
            filled |= pattern.contains('{') && !empty;
            if empty {
                continue;
            }
            let x = if c.after { end + c.x } else { c.x };
            let room = if c.to > 0 { c.to } else { self.width() } - x;
            let (lines, cap, cut) = set(&text, c, room);
            if cut {
                out.cut.push(format!("\"{}\" is too long and ends in ...", text.trim()));
            }
            let leading = c.leading * cap / c.size.max(1);
            let rgb = if first { c.rgb } else { c.rest.unwrap_or(c.rgb) };
            extra = extra.max(leading * (lines.len() as Coord - 1).max(0));
            let mut wide = 0;
            for (i, line) in lines.into_iter().enumerate() {
                wide = wide.max(inter::width(&line, c.bold, cap));
                out.prims.push(Prim::Text { text: line, at: pt(x, -c.y - leading * i as Coord), height: cap, anchor: (0.0, 0.0), bold: c.bold, rgb, fit: room, font: Font::Inter });
            }
            end = x + wide;
        }
        out.height += extra;
        (!fields || filled).then_some(out)
    }

    /// The rows of one end of the column, filled in, top to bottom.
    fn parts<'a>(&self, rows: impl Iterator<Item = &'a Row>) -> Vec<Part<'a>> {
        let mut out = vec![];
        for row in rows {
            let mut numbers = self.f.entries(&row.list);
            if !row.list.is_empty() && numbers.is_empty() {
                continue;
            }
            let Some(each) = &row.each else {
                out.extend(self.block(row, &row.cells, row.height, None, true).map(Part::One));
                continue;
            };
            if each.newest_first {
                numbers.reverse();
            }
            let mut first = true;
            let entries = numbers.into_iter().filter_map(|n| {
                let block = self.block(row, &row.cells, row.height, Some(n), first)?;
                first = false;
                Some(block)
            }).collect();
            out.push(Part::Many(List { row, each, entries, shown: 0 }));
        }
        out
    }
}

/// Show what fits in `room` below the rows that always stay: each list's `keep` first, then as
/// many more as there is space for.
fn share(lists: &mut [&mut List], mut room: Coord) {
    room -= lists.iter().map(|l| l.height(0)).sum::<Coord>();
    for all in [false, true] {
        for l in lists.iter_mut() {
            let most = if all { l.entries.len() } else { l.each.keep.min(l.entries.len()) };
            while l.shown < most {
                let more = l.height(l.shown + 1) - l.height(l.shown);
                if more > room {
                    break;
                }
                room -= more;
                l.shown += 1;
            }
        }
    }
}

/// Lay `rows` out in column `c` on `paper` with fields `f`.
pub(super) fn lay(c: &Column, rule_width: Coord, rows: &[&Row], paper: Rect, f: &Fields) -> Laid {
    let fill = Filler { c, rule_width, f };
    let band = c.band(paper);
    let mut out = Laid { prims: vec![Prim::Rect { min: band.min, max: band.max, width: 0, rgb: c.fill, fill: Some(c.fill) }], cut: vec![] };
    let mut ends = [false, true].map(|bottom| fill.parts(rows.iter().copied().filter(|r| r.bottom == bottom)));
    let room = band.height() - 2 * c.pad.y;
    let used = |ends: &[Vec<Part>; 2]| -> Coord { ends.iter().flatten().map(Part::least).sum() };
    // A custom sheet shorter than any standard paper loses the rows in the middle of the column.
    while used(&ends) > room {
        if ends[0].pop().is_none() {
            if ends[1].is_empty() {
                break;
            }
            ends[1].remove(0);
        }
        out.cut = vec!["the sheet is too short for every row of the title block".into()];
    }
    let fixed: Coord = ends.iter().flatten().filter(|p| matches!(p, Part::One(_))).map(Part::least).sum();
    let mut lists: Vec<&mut List> = ends.iter_mut().flatten().filter_map(|p| if let Part::Many(l) = p { Some(l) } else { None }).collect();
    share(&mut lists, room - fixed);
    for (parts, bottom) in ends.into_iter().zip([false, true]) {
        let mut blocks = vec![];
        for p in parts {
            match p {
                Part::One(b) => blocks.push(b),
                Part::Many(mut l) => {
                    let all = l.entries.len();
                    l.entries.truncate(l.shown);
                    blocks.append(&mut l.entries);
                    if l.shown < all {
                        out.cut.push(format!("{} of {all} {} entries do not fit and are left out", all - l.shown, l.row.list));
                        blocks.extend(fill.block(l.row, std::slice::from_ref(&l.each.more), l.each.more_height, Some(all - l.shown), true));
                    }
                }
            }
        }
        let mut y = if bottom {
            band.min.y + c.pad.y + blocks.iter().map(|b| b.gap + b.height).sum::<Coord>()
        } else {
            // The first row starts at the top, whatever its gap.
            band.max.y - c.pad.y + blocks.first().map_or(0, |b| b.gap)
        };
        for b in blocks {
            y -= b.gap;
            out.prims.extend(b.prims.into_iter().map(|p| p.moved(pt(band.min.x + c.pad.x, y))));
            out.cut.extend(b.cut);
            y -= b.height;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::{NEW, Orientation, PAPERS, Template, areas, built_in, draw_with, find, paper_size};
    use super::*;
    use crate::sch::Sheet;

    fn column() -> Template {
        find(&built_in(), NEW).unwrap().clone()
    }

    fn fields(notes: usize, revisions: usize, long: usize) -> Fields {
        let mut f = Fields::default();
        let many = |s: &str| vec![s; long].join(" ");
        for (k, v) in [("Title", "Power supply and motor driver"), ("Subtitle", "Input protection, buck converter"), ("Company", "Acme"), ("ProjectName", "Demo"), ("DocumentName", "power.ccsch"), ("DrawnBy", "T. Example"), ("SheetNumber", "1"), ("SheetTotal", "3"), ("CurrentRevision", "B")] {
            f.set(k, &many(v));
        }
        for i in 1..=notes {
            f.set(&format!("Note{i}"), &many(&format!("Note text {i} about the parts.")));
        }
        for i in 1..=revisions {
            f.set(&format!("Rev{i}"), &format!("R{i}"));
            f.set(&format!("Rev{i} Date"), "2026-12-02");
            f.set(&format!("Rev{i} Note"), &many(&format!("Change {i}")));
        }
        f
    }

    /// Where a text or logo of the column is drawn, or `None` for lines and boxes.
    fn boxed(p: &Prim) -> Option<Rect> {
        match p {
            Prim::Text { text, at, height, bold, fit, font: Font::Inter, .. } => {
                let wide = inter::width(text, *bold, *height);
                Some(Rect::new(*at, *at + pt(if *fit > 0 { wide.min(*fit) } else { wide }, *height)))
            }
            Prim::Logo { min, max, .. } => Some(Rect::new(*min, *max)),
            _ => None,
        }
    }

    fn texts(l: &[Prim]) -> Vec<&str> {
        l.iter().filter_map(|p| if let Prim::Text { text, .. } = p { Some(text.as_str()) } else { None }).collect()
    }

    #[test]
    fn nothing_overlaps_or_leaves_the_column_on_any_paper() {
        let t = column();
        for paper in &PAPERS {
            for turn in [Orientation::Landscape, Orientation::Portrait] {
                for (notes, revisions, long) in [(0, 0, 1), (4, 2, 1), (3, 3, 8), (40, 30, 1), (40, 30, 12)] {
                    let sheet = Sheet { size: paper_size(paper, turn), ..Default::default() };
                    let laid = t.lay(&sheet, &fields(notes, revisions, long)).unwrap();
                    let band = t.column.as_ref().unwrap().band(Rect::new(Point::ZERO, sheet.size));
                    let what = format!("{} {} with {notes} notes, {revisions} revisions, x{long}", paper.name, turn.name());
                    let boxes: Vec<(Rect, &Prim)> = laid.prims.iter().filter_map(|p| Some((boxed(p)?, p))).collect();
                    for (i, (a, p)) in boxes.iter().enumerate() {
                        assert!(band.contains(a.min) && band.contains(a.max), "{what}: {p:?} leaves the column");
                        for (b, q) in &boxes[i + 1..] {
                            let apart = a.max.x <= b.min.x || b.max.x <= a.min.x || a.max.y <= b.min.y || b.max.y <= a.min.y;
                            assert!(apart, "{what}: {p:?} runs into {q:?}");
                        }
                    }
                    assert!(!laid.cut.iter().any(|c| c.contains("too short")), "{what}: {:?}", laid.cut);
                    if long == 1 && notes <= 4 {
                        assert!(laid.cut.is_empty(), "{what}: {:?}", laid.cut);
                    }
                    // The circuit's area stops at the column.
                    assert!(areas(&sheet, &t).unwrap().2.max.x < band.min.x, "{what}");
                }
            }
        }
    }

    #[test]
    fn full_lists_keep_the_newest_revisions_and_say_what_is_left_out() {
        let sheet = Sheet { size: pt(297_000_000, 210_000_000), ..Default::default() };
        let laid = column().lay(&sheet, &fields(40, 30, 1)).unwrap();
        let shown = texts(&laid.prims);
        assert!(["R30", "R29", "R28"].iter().all(|r| shown.contains(r)) && !shown.contains(&"R1"), "{shown:?}");
        assert!(shown.iter().any(|t| t.contains("Note text 1 ")), "{shown:?}");
        assert!(shown.iter().any(|t| t.starts_with('+') && t.ends_with("more")) && shown.iter().any(|t| t.starts_with('+') && t.ends_with("older")), "{shown:?}");
        assert!(laid.cut.iter().any(|c| c.contains("Note entries")) && laid.cut.iter().any(|c| c.contains("Rev entries")), "{:?}", laid.cut);
    }

    #[test]
    fn empty_lists_and_fields_leave_nothing_behind() {
        let sheet = Sheet { size: pt(420_000_000, 297_000_000), ..Default::default() };
        let mut f = Fields::default();
        f.set("Title", "Main");
        let t = column();
        let prims = draw_with(&sheet, &t, &f);
        let shown = texts(&prims);
        for no in ["Notes", "Revisions", "Drawn", "Checked", "Number"] {
            assert!(!shown.contains(&no), "{no} is there: {shown:?}");
        }
        assert!(shown.contains(&"Main") && shown.contains(&"Designed with CopperCraft") && !shown.iter().any(|t| t.contains('{')), "{shown:?}");
    }

    #[test]
    fn long_text_wraps_then_shrinks_then_ends_in_dots() {
        let c = Cell { size: 4_000_000, lines: 2, ..Default::default() };
        let room = 40_000_000;
        assert_eq!(set("Power", &c, room), (vec!["Power".to_string()], 4_000_000, false));
        assert_eq!(set("Power supply and driver", &c, room).0.len(), 2);
        let (lines, cap, cut) = set(&"supply ".repeat(40), &c, room);
        assert!(cut && cap < 4_000_000 && lines.len() == 2 && lines[1].ends_with("..."), "{lines:?}");
        let (lines, _, cut) = set(&"W".repeat(12), &c, room);
        assert!(!cut && lines.iter().all(|l| inter::width(l, false, 4_000_000) <= room), "a long word breaks: {lines:?}");
    }

    #[test]
    fn an_after_cell_starts_after_the_widest_line_of_a_wrapped_cell() {
        let c = Column { width: 20_000_000, pad: Point::ZERO, fill: 0, rule: 0, zones: 0 };
        let f = Fields::default();
        let fill = Filler { c: &c, rule_width: 0, f: &f };
        let first = Cell { text: "AAAA AA".into(), y: 0, size: 4_000_000, lines: 2, leading: 5_000_000, ..Default::default() };
        let after = Cell { text: "X".into(), y: -10_000_000, size: 4_000_000, after: true, ..Default::default() };
        let row = Row { cells: vec![first, after], height: 8_000_000, ..Default::default() };
        let block = fill.block(&row, &row.cells, row.height, None, true).unwrap();
        let (mut first_end, mut second_x) = (0, None);
        for p in &block.prims {
            if let Prim::Text { text, at, height, bold, .. } = p {
                if text == "X" {
                    second_x = Some(at.x);
                } else {
                    first_end = first_end.max(at.x + inter::width(text, *bold, *height));
                }
            }
        }
        assert_eq!(second_x, Some(first_end), "the after cell starts after the widest line");
    }

    #[test]
    fn the_first_drawn_revision_keeps_the_highlight_colour_when_the_newest_is_empty() {
        let sheet = Sheet { size: pt(297_000_000, 210_000_000), ..Default::default() };
        let mut f = Fields::default();
        f.set("Title", "Main");
        f.set("Rev1", "R1");
        f.set("Rev2 By", "Sam");
        let laid = column().lay(&sheet, &f).unwrap();
        let colour = laid.prims.iter().find_map(|p| match p {
            Prim::Text { text, rgb, .. } if text == "R1" => Some(*rgb),
            _ => None,
        });
        assert_eq!(colour, Some(0xA8562A), "the first drawn revision is highlighted: {:?}", texts(&laid.prims));
    }
}
