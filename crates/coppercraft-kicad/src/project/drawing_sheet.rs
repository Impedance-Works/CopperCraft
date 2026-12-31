//! A KiCad drawing sheet (`.kicad_wks`) read as a sheet template: its lines, rectangles and texts,
//! placed for one size of paper.

use crate::import::num;
use crate::sexpr::Node;
use coppercraft_model::Id;
use coppercraft_model::frame::{Object, Style, Template};
use coppercraft_model::geom::{Coord, Point, Rect, mm, pt};
use coppercraft_model::sch::Justify;

struct Sheet {
    paper: Point,
    left: Coord,
    right: Coord,
    top: Coord,
    bottom: Coord,
    line_width: Coord,
    text_size: Coord,
    /// The title block: what is placed once, from the bottom right corner only.
    block: Rect,
    objects: Vec<Object>,
    notes: Vec<String>,
    next: u64,
}

struct Repeat {
    count: usize,
    x: Coord,
    y: Coord,
    label: i64,
}

impl Sheet {
    fn w(&self) -> Coord {
        self.paper.x - self.left - self.right
    }
    fn h(&self) -> Coord {
        self.paper.y - self.top - self.bottom
    }
    /// A KiCad coordinate as millimetres right and up from the margin box's bottom left.
    fn local(&self, p: (Coord, Coord, &str)) -> (Coord, Coord) {
        match p.2 {
            "ltcorner" => (p.0, self.h() - p.1),
            "lbcorner" => (p.0, p.1),
            "rtcorner" => (self.w() - p.0, self.h() - p.1),
            _ => (self.w() - p.0, p.1),
        }
    }
    fn inside(&self, q: (Coord, Coord)) -> bool {
        q.0 >= 0 && q.0 <= self.w() && q.1 >= 0 && q.1 <= self.h()
    }
    /// The one margin our template has for all four sides.
    fn margin(&self) -> Coord {
        self.right.max(self.bottom)
    }
    /// A local point in the template's coordinates, from the drawing border's bottom right.
    fn point(&self, q: (Coord, Coord)) -> Point {
        pt(q.0 - self.w() + self.margin() - self.right, q.1 + self.bottom - self.margin())
    }
    fn block_add(&mut self, r: &Repeat, points: &[(&str, Point)]) {
        if r.count == 1 && points.iter().all(|p| p.0 == "rbcorner") {
            points.iter().for_each(|p| self.block.add(p.1));
        }
    }
    fn id(&mut self) -> Id {
        self.next += 1;
        Id(self.next)
    }

    fn line(&mut self, n: &Node) {
        let (Some(a), Some(b)) = (raw(n, "start"), raw(n, "end")) else { return };
        let r = repeat(n);
        for i in 0..r.count {
            let (dx, dy) = (r.x.saturating_mul(i as Coord), r.y.saturating_mul(i as Coord));
            let (qa, qb) = (self.local(shift(a, dx, dy)), self.local(shift(b, dx, dy)));
            if !self.inside(qa) || !self.inside(qb) {
                break;
            }
            let (pa, pb) = (self.point(qa), self.point(qb));
            self.block_add(&r, &[(a.2, pa), (b.2, pb)]);
            let id = self.id();
            self.objects.push(Object::Line { id, a: pa, b: pb });
        }
    }

    fn rect(&mut self, n: &Node) {
        let (Some(a), Some(b)) = (raw(n, "start"), raw(n, "end")) else { return };
        let r = repeat(n);
        for i in 0..r.count {
            let (dx, dy) = (r.x.saturating_mul(i as Coord), r.y.saturating_mul(i as Coord));
            let (qa, qb) = (self.local(shift(a, dx, dy)), self.local(shift(b, dx, dy)));
            if !self.inside(qa) || !self.inside(qb) {
                break;
            }
            let bounds = Rect::new(self.point(qa), self.point(qb));
            self.block_add(&r, &[(a.2, bounds.min), (b.2, bounds.max)]);
            let id = self.id();
            self.objects.push(Object::Rect { id, min: bounds.min, max: bounds.max, shade: false });
        }
    }

    fn text(&mut self, n: &Node) {
        let (Some(pos), Some(text)) = (raw(n, "pos"), n.arg(0)) else { return };
        let font = n.find("font");
        let size = font.and_then(|f| f.find("size")).map_or(self.text_size, |s| {
            let h = if s.arg(1).is_some() { num(s, 1) } else { num(s, 0) };
            if h > 0.0 { mm(h) } else { self.text_size }
        });
        let style = if flag(font, "bold") { Style::Strong } else { Style::Value };
        let justify = justify(n);
        let fit = n.find("maxlen").map(|m| mm(num(m, 0))).filter(|w| *w > 0).unwrap_or(0);
        let r = repeat(n);
        for i in 0..r.count {
            let (dx, dy) = (r.x.saturating_mul(i as Coord), r.y.saturating_mul(i as Coord));
            let q = self.local(shift(pos, dx, dy));
            if !self.inside(q) {
                break;
            }
            let label = if i > 0 && r.label != 0 { step_label(text, r.label.saturating_mul(i as i64)) } else { text.to_string() };
            let at = self.point(q);
            self.block_add(&r, &[(pos.2, at)]);
            let id = self.id();
            self.objects.push(Object::Text { id, at, text: variables(&label), size, justify, style, fit });
        }
    }
}

fn raw<'a>(n: &'a Node, head: &'a str) -> Option<(Coord, Coord, &'a str)> {
    let p = n.find(head)?;
    Some((mm(num(p, 0)), mm(num(p, 1)), p.arg(2).unwrap_or("rbcorner")))
}

fn shift(p: (Coord, Coord, &str), dx: Coord, dy: Coord) -> (Coord, Coord, &str) {
    (p.0.saturating_add(dx), p.1.saturating_add(dy), p.2)
}

fn repeat(n: &Node) -> Repeat {
    let count = n.find("repeat").map_or(1.0, |r| num(r, 0));
    let count = if count.is_finite() { count.round().clamp(0.0, 100.0) as usize } else { 1 };
    Repeat {
        count,
        x: n.find("incrx").map_or(0, |r| mm(num(r, 0))),
        y: n.find("incry").map_or(0, |r| mm(num(r, 0))),
        label: n.find("incrlabel").map_or(1, |r| num(r, 0).round() as i64),
    }
}

fn flag(n: Option<&Node>, name: &str) -> bool {
    let Some(Node::List(v)) = n else { return false };
    v.iter().any(|c| matches!(c, Node::Atom(a) if a == name) || c.head() == Some(name) && c.arg(0).is_none_or(|v| v == "yes" || v == "true"))
}

/// Text with no setting starts at its position, half its height above and below it.
fn justify(n: &Node) -> Justify {
    use Justify::*;
    let (mut across, mut up) = (-1i8, 0i8);
    if let Some(Node::List(parts)) = n.find("justify") {
        for p in parts.iter().skip(1) {
            match p.text() {
                Some("left") => across = -1,
                Some("right") => across = 1,
                Some("center" | "centre") => across = 0,
                Some("top") => up = 1,
                Some("bottom") => up = -1,
                _ => {}
            }
        }
    }
    let rows = [[BottomLeft, BottomCentre, BottomRight], [MiddleLeft, MiddleCentre, MiddleRight], [TopLeft, TopCentre, TopRight]];
    rows[(up + 1) as usize][(across + 1) as usize]
}

/// `${VAR}` text as our `{Field}` text.
fn variables(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find("${") {
        out.push_str(&rest[..open]);
        let after = &rest[open + 2..];
        let Some(close) = after.find('}') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let name = &after[..close];
        let field = crate::wks::VARS.iter().find(|(_, v)| v.eq_ignore_ascii_case(name)).map_or_else(|| name.to_string(), |(f, _)| (*f).to_string());
        out.push('{');
        out.push_str(&field);
        out.push('}');
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

/// A label one repeat step on: a number goes up by `step`, else a letter steps by it.
fn step_label(text: &str, step: i64) -> String {
    if let Some((start, end)) = digit_run(text) {
        let run = &text[start..end];
        if let Ok(n) = run.parse::<i64>() {
            let v = n.saturating_add(step);
            let s = if run.starts_with('0') && run.len() > 1 && v >= 0 { format!("{:0width$}", v, width = run.len()) } else { v.to_string() };
            return format!("{}{s}{}", &text[..start], &text[end..]);
        }
    }
    if let Some((i, c)) = text.char_indices().rev().find(|(_, c)| c.is_ascii_alphabetic()) {
        let base = if c.is_ascii_uppercase() { b'A' } else { b'a' };
        let n = (c as i64 - base as i64 + step).rem_euclid(26) as u8;
        let mut out = String::with_capacity(text.len());
        out.push_str(&text[..i]);
        out.push((base + n) as char);
        out.push_str(&text[i + c.len_utf8()..]);
        return out;
    }
    text.to_string()
}

fn digit_run(text: &str) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut i = bytes.len();
    while i > 0 {
        i -= 1;
        if bytes[i].is_ascii_digit() {
            let end = i + 1;
            while i > 0 && bytes[i - 1].is_ascii_digit() {
                i -= 1;
            }
            return Some((i, end));
        }
    }
    None
}

/// Read the drawing sheet `root` as a template named `name`, placed for `paper`.
pub(super) fn read(root: &Node, name: &str, paper: Point) -> (Template, Vec<String>) {
    let setup = root.find("setup");
    let setting = |head: &str, default: f64| setup.and_then(|s| s.find(head)).map_or(default, |n| num(n, 0));
    let text_size = setup.and_then(|s| s.find("textsize")).map_or(1.5, |n| if n.arg(1).is_some() { num(n, 1) } else { num(n, 0) });
    let mut sheet = Sheet {
        paper,
        left: mm(setting("left_margin", 10.0)),
        right: mm(setting("right_margin", 10.0)),
        top: mm(setting("top_margin", 10.0)),
        bottom: mm(setting("bottom_margin", 10.0)),
        line_width: mm(setting("linewidth", 0.15)),
        text_size: mm(if text_size > 0.0 { text_size } else { 1.5 }),
        block: Rect::EMPTY,
        objects: vec![],
        notes: vec![],
        next: 0,
    };
    let (mut pictures, mut polygons) = (0usize, 0usize);
    if let Node::List(children) = root {
        for n in children.iter().skip(1) {
            match n.head() {
                Some("line") => sheet.line(n),
                Some("rect") => sheet.rect(n),
                Some("tbtext") => sheet.text(n),
                Some("bitmap") => pictures += 1,
                Some("polygon") => polygons += 1,
                _ => {}
            }
        }
    }
    let skipped = pictures + polygons;
    if skipped > 0 {
        sheet.notes.push(if skipped == 1 {
            "1 picture or polygon in the drawing sheet is left out".into()
        } else {
            format!("{skipped} pictures and polygons in the drawing sheet are left out")
        });
    }
    let margin = sheet.margin();
    let Sheet { line_width, block, objects, notes, .. } = sheet;
    let template = Template {
        coppercraft_logo: false,
        block_bounds: Some(block),
        name: name.into(),
        description: String::new(),
        margin,
        strip: 0,
        zone: 0,
        frame_width: 0,
        line_width,
        outer_width: 0,
        zone_ticks: 0,
        altium: false,
        column: None,
        objects,
    };
    (template, notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(root: &Node, name: &str) -> (Template, Vec<String>) {
        super::read(root, name, pt(mm(297.0), mm(210.0)))
    }

    /// Our template has one margin, KiCad's sheet four: the objects stay where they are on the paper.
    #[test]
    fn uneven_margins_do_not_move_the_drawing() {
        let root = crate::sexpr::parse("(kicad_wks (setup (left_margin 20) (right_margin 5) (top_margin 10) (bottom_margin 8)) (line (start 0 0 rbcorner) (end 0 0 ltcorner)))").unwrap();
        let (t, _) = read(&root, "Uneven");
        let Object::Line { a, b, .. } = t.objects[0] else { panic!("{:?}", t.objects) };
        let paper = |p: Point| pt(mm(297.0) - t.margin + p.x, t.margin + p.y);
        assert_eq!((paper(a), paper(b)), (pt(mm(292.0), mm(8.0)), pt(mm(20.0), mm(200.0))));
    }

    /// The page's border and zone letters are not the title block, or checks would find every part on it.
    #[test]
    fn only_what_hangs_on_the_bottom_right_corner_is_the_title_block() {
        let root = crate::sexpr::parse(r#"(kicad_wks (rect (start 0 0 ltcorner) (end 0 0)) (tbtext "1" (pos 25 1) (repeat 3) (incrx 50)) (line (start 90 20) (end 2 20)) (tbtext "x" (pos 80 4)))"#).unwrap();
        assert_eq!(read(&root, "Block").0.block(), Rect::new(pt(mm(-90.0), mm(4.0)), pt(mm(-2.0), mm(20.0))));
    }

    #[test]
    fn an_invented_drawing_sheet_becomes_a_template() {
        let root = crate::sexpr::parse(
            r#"(kicad_wks
                (version 20231118)
                (setup (textsize 1.5 1.5) (linewidth 0.15) (textlinewidth 0.15) (left_margin 10) (right_margin 10) (top_margin 10) (bottom_margin 10))
                (rect (name "") (start 20 20 ltcorner) (end 80 60 ltcorner) (linewidth 0.2))
                (line (name "") (start 5 5 ltcorner) (end 50 5 ltcorner) (linewidth 0.15))
                (tbtext "${TITLE}" (name "") (pos 10 10 rbcorner) (font (size 1.3 1.3)) (justify left))
                (tbtext "A" (name "") (pos 10 10 lbcorner) (font (size 1.3 1.3)) (justify left) (repeat 3) (incrx 50))
            )"#,
        )
        .unwrap();
        let (t, notes) = read(&root, "House");
        assert_eq!(t.name, "House");
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(t.margin, mm(10.0));
        let rects: Vec<_> = t.objects.iter().filter_map(|o| if let Object::Rect { min, max, shade, .. } = o { Some((*min, *max, *shade)) } else { None }).collect();
        assert_eq!(rects, [(pt(mm(20.0) - mm(277.0), mm(130.0)), pt(mm(80.0) - mm(277.0), mm(170.0)), false)]);
        let lines: Vec<_> = t.objects.iter().filter_map(|o| if let Object::Line { a, b, .. } = o { Some((*a, *b)) } else { None }).collect();
        assert_eq!(lines, [(pt(mm(5.0) - mm(277.0), mm(185.0)), pt(mm(50.0) - mm(277.0), mm(185.0)))]);
        let texts: Vec<_> = t.objects.iter().filter_map(|o| match o {
            Object::Text { at, text, size, justify, style, fit, .. } => Some((*at, text.clone(), *size, *justify, *style, *fit)),
            _ => None,
        }).collect();
        assert_eq!(texts.len(), 4);
        assert_eq!(texts[0], (pt(mm(-10.0), mm(10.0)), "{Title}".into(), mm(1.3), Justify::MiddleLeft, Style::Value, 0));
        assert_eq!(texts[1..].iter().map(|t| t.1.as_str()).collect::<Vec<_>>(), ["A", "B", "C"]);
        assert_eq!(texts[1..].iter().map(|t| t.0).collect::<Vec<_>>(), [
            pt(mm(10.0) - mm(277.0), mm(10.0)),
            pt(mm(60.0) - mm(277.0), mm(10.0)),
            pt(mm(110.0) - mm(277.0), mm(10.0)),
        ]);
    }

    /// As KiCad 10 draws them: only text that says so is centred on its position.
    #[test]
    fn text_with_no_justify_setting_starts_at_its_position() {
        let root = crate::sexpr::parse(r#"(kicad_wks (tbtext "a" (pos 90 9)) (tbtext "b" (pos 90 9) (justify center)) (tbtext "c" (pos 90 9) (justify top)) (tbtext "d" (pos 90 9) (justify right)))"#).unwrap();
        let sides: Vec<_> = read(&root, "Sides").0.objects.iter().filter_map(|o| if let Object::Text { justify, .. } = o { Some(*justify) } else { None }).collect();
        assert_eq!(sides, [Justify::MiddleLeft, Justify::MiddleCentre, Justify::TopLeft, Justify::MiddleRight]);
    }

    #[test]
    fn a_written_drawing_sheet_reads_back_the_same_lines_and_texts() {
        let mut t = coppercraft_model::frame::built_in().into_iter().find(|t| t.name == "None").unwrap();
        t.margin = mm(10.0);
        t.line_width = mm(0.15);
        t.objects = vec![
            Object::Rect { id: Id(1), min: pt(mm(-120.0), mm(20.0)), max: pt(mm(-50.0), mm(60.0)), shade: false },
            Object::Line { id: Id(2), a: pt(mm(-100.0), mm(30.0)), b: pt(mm(-60.0), mm(30.0)) },
            Object::Text { id: Id(3), at: pt(mm(-80.0), mm(40.0)), text: "{Title} {Revision} {SheetNumber}/{SheetTotal}".into(), size: mm(2.5), justify: Justify::MiddleLeft, style: Style::Strong, fit: 0 },
        ];
        let written = crate::wks::worksheet(&coppercraft_model::Project::default(), &t, pt(mm(297.0), mm(210.0)));
        let root = crate::sexpr::parse(&written).unwrap();
        let (back, notes) = read(&root, "Round");
        assert!(notes.is_empty(), "{notes:?}");
        let lines = |t: &Template| t.objects.iter().filter_map(|o| if let Object::Line { a, b, .. } = o { Some((*a, *b)) } else { None }).collect::<Vec<_>>();
        let texts = |t: &Template| t.objects.iter().filter_map(|o| match o {
            Object::Text { at, text, size, justify, style, fit, .. } => Some((*at, text.clone(), *size, *justify, *style, *fit)),
            _ => None,
        }).collect::<Vec<_>>();
        assert_eq!(lines(&back), lines(&t));
        assert_eq!(texts(&back), texts(&t));
        let rects = |t: &Template| t.objects.iter().filter_map(|o| if let Object::Rect { min, max, shade, .. } = o { Some((*min, *max, *shade)) } else { None }).collect::<Vec<_>>();
        assert_eq!(rects(&back), rects(&t));
    }
}
