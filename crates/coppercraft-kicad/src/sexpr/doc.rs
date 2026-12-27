//! A KiCad file that keeps its own text. The tree is byte ranges of the file, so what is not
//! edited is written back as it was: spacing, order, line ends and nodes we do not know.

use super::{MAX_DEPTH, Node};
use std::borrow::Cow;
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sort {
    Atom,
    Str,
    List,
}

/// One node: its bytes, and the number of the first node after it and all it holds.
#[derive(Debug, Clone, Copy)]
struct Span {
    start: u32,
    end: u32,
    next: u32,
    sort: Sort,
}

/// A file's text and the nodes in it, in the order they are written.
#[derive(Debug, Clone)]
pub struct Doc {
    text: String,
    spans: Vec<Span>,
}

/// A node of a [`Doc`].
#[derive(Debug, Clone, Copy)]
pub struct Ref<'a> {
    doc: &'a Doc,
    i: u32,
}

/// The farthest place and the largest size that is read, in millimetres. KiCad's boards end at 2.1 m.
const FARTHEST: f64 = 10_000.0;

/// Whether the numbers in a list of this name are places, sizes, or shares of one. Others hold ids and
/// names, and those can look like a number: 5E300123 is one of KiCad 5's.
fn measures(head: &str) -> bool {
    matches!(head, "at" | "xy" | "xyz" | "start" | "mid" | "end" | "center" | "size" | "offset" | "rect_delta" | "width" | "height" | "length" | "radius" | "thickness" | "drill" | "paper" | "scale"
        | "pos" | "margins" | "left_margin" | "right_margin" | "top_margin" | "bottom_margin" | "linewidth" | "textsize" | "maxlen" | "incrx" | "incry" | "incrlabel" | "repeat"
        | "angle" | "orientation" | "column_widths" | "row_heights" | "span" | "thermal_bridge_angle" | "epsilon_r"
        | "clearance" | "min_thickness" | "thermal_gap" | "thermal_bridge_width" | "solder_mask_margin" | "solder_paste_margin" | "solder_paste_margin_ratio" | "solder_paste_ratio" | "chamfer_ratio"
        | "roundrect_rratio" | "pad_to_mask_clearance" | "pad_to_paste_clearance" | "pad_to_paste_clearance_ratio" | "solder_mask_min_width")
}

/// A damaged file: what is wrong and on which line.
fn damaged(text: &str, at: usize, what: &str) -> String {
    let line = 1 + text.as_bytes()[..at.min(text.len())].iter().filter(|b| **b == b'\n').count();
    format!("line {line}: {what}, so the file is damaged: save it again in KiCad, or get a new copy")
}

impl Doc {
    /// Read a file that holds one list, as all but the custom rules do.
    pub fn parse(text: impl Into<String>) -> Result<Doc, String> {
        let doc = Doc::read(text.into(), false)?;
        match doc.roots().nth(1) {
            _ if doc.spans.is_empty() => Err("the file is empty: get a new copy".into()),
            Some(more) => Err(damaged(&doc.text, more.range().start, "there is more after the end of the first list")),
            None => doc.measured(),
        }
    }

    /// The file, unless a place or size in it is one no drawing has: it would not fit our numbers.
    fn measured(self) -> Result<Doc, String> {
        for list in (0..self.spans.len() as u32).map(|i| Ref { doc: &self, i }).filter(|r| r.is_list() && measures(r.head())) {
            for v in list.children().skip(1).filter(|v| !v.is_list()) {
                let word = v.text().unwrap_or_default();
                if word.parse::<f64>().is_ok_and(|v| !(-FARTHEST..=FARTHEST).contains(&v)) {
                    return Err(damaged(&self.text, v.range().start, &format!("({} ..) has the number {word}, and KiCad's drawings are at most 10 m wide", list.head())));
                }
            }
        }
        Ok(self)
    }

    /// Read a file of any number of lists, with comment lines that start with `#` (`.kicad_dru`).
    pub fn parse_many(text: impl Into<String>) -> Result<Doc, String> {
        Doc::read(text.into(), true)
    }

    fn read(text: String, comments: bool) -> Result<Doc, String> {
        if u32::try_from(text.len()).is_err() {
            return Err("the file is larger than 4 GB, which is more than can be read".into());
        }
        let b = text.as_bytes();
        let mut spans: Vec<Span> = Vec::with_capacity(b.len() / 12);
        let mut open: Vec<usize> = vec![];
        // A byte order mark is not part of the first word.
        let mut i = if b.starts_with(&[0xef, 0xbb, 0xbf]) { 3 } else { 0 };
        while let Some(&c) = b.get(i) {
            let start = i;
            let sort = match c {
                _ if c.is_ascii_whitespace() => {
                    i += 1;
                    continue;
                }
                b'#' if comments => {
                    i += b[i..].iter().position(|c| *c == b'\n').unwrap_or(b.len() - i);
                    continue;
                }
                b')' => {
                    i += 1;
                    let Some(list) = open.pop() else { return Err(damaged(&text, start, "a ) closes nothing")) };
                    spans[list].end = i as u32;
                    spans[list].next = spans.len() as u32;
                    continue;
                }
                b'(' => {
                    if open.len() >= MAX_DEPTH {
                        return Err(damaged(&text, start, &format!("its lists are nested more than {MAX_DEPTH} deep")));
                    }
                    open.push(spans.len());
                    i += 1;
                    Sort::List
                }
                b'"' => {
                    i += 1;
                    loop {
                        match b.get(i) {
                            Some(b'"') => break,
                            Some(b'\\') => i += 2,
                            Some(_) => i += 1,
                            None => return Err(damaged(&text, start, "the text that starts here has no closing quote")),
                        }
                    }
                    i += 1;
                    Sort::Str
                }
                _ => {
                    i += b[i..].iter().position(|c| c.is_ascii_whitespace() || matches!(c, b'(' | b')')).unwrap_or(b.len() - i);
                    Sort::Atom
                }
            };
            spans.push(Span { start: start as u32, end: i as u32, next: spans.len() as u32 + 1, sort });
        }
        match open.last() {
            Some(&list) => Err(damaged(&text, spans[list].start as usize, "the file ends before the list that starts here does")),
            None => Ok(Doc { text, spans }),
        }
    }

    /// The text as it was read.
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn roots(&self) -> Children<'_> {
        Children { doc: self, at: 0, end: self.spans.len() as u32 }
    }

    /// The one list of the file.
    pub fn root(&self) -> Ref<'_> {
        Ref { doc: self, i: 0 }
    }
}

/// The nodes in a list, its head included.
#[derive(Debug, Clone)]
pub struct Children<'a> {
    doc: &'a Doc,
    at: u32,
    end: u32,
}

impl<'a> Iterator for Children<'a> {
    type Item = Ref<'a>;
    fn next(&mut self) -> Option<Ref<'a>> {
        let i = self.at;
        (i < self.end).then(|| {
            self.at = self.doc.spans[i as usize].next;
            Ref { doc: self.doc, i }
        })
    }
}

impl<'a> Ref<'a> {
    fn span(self) -> Span {
        self.doc.spans[self.i as usize]
    }

    /// The bytes of the file it takes.
    pub fn range(self) -> Range<usize> {
        self.span().start as usize..self.span().end as usize
    }

    /// Its text as the file has it.
    pub fn raw(self) -> &'a str {
        &self.doc.text[self.range()]
    }

    pub fn is_list(self) -> bool {
        self.span().sort == Sort::List
    }

    /// What is in the list, its head first. Nothing for a word.
    pub fn children(self) -> Children<'a> {
        Children { doc: self.doc, at: self.i + 1, end: self.span().next }
    }

    /// The lists in it.
    pub fn lists(self) -> impl Iterator<Item = Ref<'a>> + Clone {
        self.children().filter(|c| c.is_list())
    }

    /// The first word of the list, or "" when it has none.
    pub fn head(self) -> &'a str {
        self.children().next().filter(|c| self.is_list() && c.span().sort == Sort::Atom).map_or("", Ref::raw)
    }

    pub fn find_all(self, head: &str) -> impl Iterator<Item = Ref<'a>> {
        self.lists().filter(move |c| c.head() == head)
    }

    pub fn find(self, head: &str) -> Option<Ref<'a>> {
        self.find_all(head).next()
    }

    /// The word or text, with its escapes undone. None for a list.
    pub fn text(self) -> Option<Cow<'a, str>> {
        let raw = self.raw();
        match self.span().sort {
            Sort::List => None,
            Sort::Atom => Some(raw.into()),
            Sort::Str => Some(unescape(&raw[1..raw.len() - 1])),
        }
    }

    /// The nth thing after the head.
    pub fn arg(self, n: usize) -> Option<Ref<'a>> {
        self.children().nth(n + 1)
    }

    /// The nth thing after the head as text; "" when there is none.
    pub fn word(self, n: usize) -> Cow<'a, str> {
        self.arg(n).and_then(Ref::text).unwrap_or_default()
    }

    /// The text of the child `(name text)`.
    pub fn value(self, name: &str) -> Option<Cow<'a, str>> {
        self.find(name)?.arg(0)?.text()
    }

    /// The nth thing after the head as a number.
    pub fn num(self, n: usize) -> Option<f64> {
        self.arg(n)?.raw().parse().ok().filter(|v: &f64| v.is_finite())
    }

    /// The nth thing after the head, in millimetres, as nanometres.
    pub fn nm(self, n: usize) -> Option<i64> {
        nanometres(self.arg(n)?.raw())
    }

    /// `(name)`, `(name yes)` or the bare word `name` in this list: is the setting on?
    pub fn flag(self, name: &str) -> bool {
        self.children().skip(1).any(|c| if c.is_list() { c.head() == name && c.arg(0).is_none_or(|v| matches!(v.raw(), "yes" | "true")) } else { c.raw() == name })
    }

    /// The node on its own.
    pub fn to_node(self) -> Node {
        match self.span().sort {
            Sort::Atom => Node::Atom(self.raw().into()),
            Sort::Str => Node::Str(self.text().unwrap_or_default().into_owned()),
            Sort::List => Node::List(self.children().map(Ref::to_node).collect()),
        }
    }
}

fn unescape(s: &str) -> Cow<'_, str> {
    if !s.contains('\\') {
        return s.into();
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        out.push(if c != '\\' { c } else {
            match chars.next() {
                Some('n') => '\n',
                Some('r') => '\r',
                Some('t') => '\t',
                Some(o) => o,
                None => break,
            }
        });
    }
    out.into()
}

/// Millimetres as written, in whole nanometres. KiCad writes at most six decimals, so this is exact.
pub fn nanometres(s: &str) -> Option<i64> {
    let (minus, digits) = s.strip_prefix('-').map_or((false, s), |d| (true, d));
    let (whole, part) = digits.split_once('.').unwrap_or((digits, ""));
    let plain = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || whole.len() > 9 || part.len() > 6 || !plain(whole) || !plain(part) {
        let v = s.parse::<f64>().ok()? * 1e6;
        return (v.abs() < 1e15).then(|| v.round() as i64);
    }
    let mut v = 0i64;
    for b in whole.bytes().chain(part.bytes()).chain(std::iter::repeat_n(b'0', 6 - part.len())) {
        v = v * 10 + i64::from(b - b'0');
    }
    Some(if minus { -v } else { v })
}

/// Edits to a [`Doc`], each a range of its text and what comes in its place.
#[derive(Debug)]
pub struct Edits<'a> {
    doc: &'a Doc,
    edits: Vec<(Range<usize>, String)>,
}

impl<'a> Edits<'a> {
    pub fn new(doc: &'a Doc) -> Edits<'a> {
        Edits { doc, edits: vec![] }
    }

    pub fn is_empty(&self) -> bool {
        self.edits.is_empty()
    }

    /// How deep in lists the node is: what its lines are indented by.
    fn depth(&self, at: usize) -> usize {
        let line = self.doc.text[..at].rfind('\n').map_or(0, |n| n + 1);
        self.doc.text[line..at].bytes().take_while(|b| *b == b'\t').count()
    }

    /// The line end the file uses.
    fn newline(&self) -> &'static str {
        if self.doc.text.contains("\r\n") { "\r\n" } else { "\n" }
    }

    fn written(&self, new: &Node, depth: usize) -> String {
        let mut out = String::new();
        new.write(&mut out, depth);
        if self.newline() == "\n" { out } else { out.replace('\n', "\r\n") }
    }

    /// Put `new` in the place of `old`. The same text is no edit.
    pub fn replace(&mut self, old: Ref<'a>, new: &Node) {
        let text = self.written(new, self.depth(old.range().start));
        if text != old.raw() {
            self.edits.push((old.range(), text));
        }
    }

    /// Take `old` out, with the space before it.
    pub fn remove(&mut self, old: Ref<'a>) {
        let r = old.range();
        let start = self.doc.text[..r.start].trim_end_matches([' ', '\t', '\r', '\n']).len();
        self.edits.push((start..r.end, String::new()));
    }

    /// Put `new` on a line of its own after `before`.
    pub fn insert_after(&mut self, before: Ref<'a>, new: &Node) {
        let (at, depth) = (before.range().end, self.depth(before.range().start));
        self.insert(at, depth, new);
    }

    /// Put `new` last in the list `parent`.
    pub fn append(&mut self, parent: Ref<'a>, new: &Node) {
        let depth = self.depth(parent.range().start) + 1;
        match parent.children().last() {
            Some(last) => self.insert(last.range().end, depth, new),
            None => self.insert(parent.range().start + 1, depth, new),
        }
        // A list that was on one line gets its closing bracket on a line of its own.
        if parent.lists().next().is_none() {
            let end = parent.range().end - 1;
            let close = format!("{}{}", self.newline(), "\t".repeat(depth - 1));
            if !self.edits.iter().any(|e| e.0 == (end..end) && e.1 == close) {
                self.edits.push((end..end, close));
            }
        }
    }

    fn insert(&mut self, at: usize, depth: usize, new: &Node) {
        let text = format!("{}{}{}", self.newline(), "\t".repeat(depth), self.written(new, depth));
        self.edits.push((at..at, text));
    }

    /// The text with the edits made. Edits inside a node that is itself removed or replaced go
    /// with it; two that overlap in part are a mistake of the caller's, and nothing is written.
    pub fn apply(mut self) -> Result<String, String> {
        let is_insert = |r: &Range<usize>| r.is_empty();
        // By place, inserts before what follows them, and a wider range before those in it. Inserts
        // at one place stay in the order they were made, the closing line of a list last.
        self.edits.sort_by(|(a, x), (b, y)| {
            let closing = |r: &Range<usize>, t: &str| is_insert(r) && t.trim().is_empty();
            a.start.cmp(&b.start).then(is_insert(b).cmp(&is_insert(a))).then(b.end.cmp(&a.end)).then(closing(a, x).cmp(&closing(b, y)))
        });
        let text = &self.doc.text;
        let mut out = String::with_capacity(text.len() + self.edits.iter().map(|e| e.1.len()).sum::<usize>());
        let mut done = 0;
        for (r, new) in &self.edits {
            if r.end <= done && !(is_insert(r) && r.start == done) {
                continue;
            }
            if r.start < done {
                return Err(format!("two edits overlap at byte {} of the KiCad file, so nothing was written; please report this", r.start));
            }
            out.push_str(&text[done..r.start]);
            out.push_str(new);
            done = r.end;
        }
        out.push_str(&text[done..]);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sexpr::node;

    const FILE: &str = "(kicad_pcb\n\t(version 20260206)\n\t(unheard_of \"a \\\"b\\\"\\n\" (deep  (er)))\n\t(segment\n\t\t(start 1.5 -2)\n\t\t(end 3 4)\n\t)\n\t(net)\n)\n";

    fn doc() -> Doc {
        Doc::parse(FILE).unwrap()
    }

    #[test]
    fn no_edit_is_the_same_text() {
        for text in [FILE.to_string(), FILE.replace('\n', "\r\n"), format!("\u{feff}  {FILE}\n\n"), "()".into(), "(a(b)c\"d\")".into()] {
            let d = Doc::parse(text.clone()).unwrap();
            assert_eq!(Edits::new(&d).apply().unwrap(), text);
        }
        let rules = "# mine\n(version 1)\n\n(rule \"x # y\" # why\n (constraint clearance (min 1mm)))\n# end";
        let d = Doc::parse_many(rules).unwrap();
        assert_eq!(d.roots().map(|r| r.head()).collect::<Vec<_>>(), ["version", "rule"]);
        assert_eq!(Edits::new(&d).apply().unwrap(), rules);
    }

    #[test]
    fn nodes_are_found_and_read() {
        let d = doc();
        let seg = d.root().find("segment").unwrap();
        let start = seg.find("start").unwrap();
        assert_eq!((start.nm(0), start.nm(1), start.nm(2)), (Some(1_500_000), Some(-2_000_000), None));
        assert_eq!(d.root().value("unheard_of").unwrap(), "a \"b\"\n");
        assert_eq!(d.root().lists().map(Ref::head).collect::<Vec<_>>(), ["version", "unheard_of", "segment", "net"]);
        assert!(d.root().flag("net") && !d.root().flag("locked"));
        assert_eq!(d.root().to_node(), crate::sexpr::parse(FILE).unwrap());
    }

    #[test]
    fn lengths_are_exact() {
        for (s, v) in [("0.000001", 1), ("-0.1", -100_000), ("123.456789", 123_456_789), ("7", 7_000_000), ("1e-3", 1000), ("0.1234567", 123_457), ("-0", 0), ("100000000000.5", 0)] {
            assert_eq!(nanometres(s), if v == 0 && s.len() > 5 { None } else { Some(v) }, "{s}");
        }
        assert_eq!(nanometres("x"), None);
        assert_eq!(nanometres("NaN"), None);
    }

    /// Lines of `now` that are not in `was`, and the other way round.
    fn changed(was: &str, now: &str) -> (Vec<String>, Vec<String>) {
        let only = |a: &str, b: &str| a.lines().filter(|l| !b.lines().any(|m| m == *l)).map(|l| l.trim().to_string()).collect();
        (only(was, now), only(now, was))
    }

    #[test]
    fn an_edit_changes_its_own_lines() {
        let d = doc();
        let seg = d.root().find("segment").unwrap();
        let mut e = Edits::new(&d);
        e.replace(seg.find("start").unwrap(), &node("start").num(1.5).num(-2.0));
        assert!(e.is_empty());
        e.replace(seg.find("end").unwrap(), &node("end").num(3.0).num(5.0));
        assert_eq!(changed(FILE, &e.apply().unwrap()), (vec!["(end 3 4)".into()], vec!["(end 3 5)".into()]));

        let mut e = Edits::new(&d);
        e.insert_after(seg, &node("via").child(node("at").num(1.0).num(2.0)));
        e.append(seg, &node("width").num(0.2));
        e.append(d.root().find("net").unwrap(), &node("a").int(1));
        e.append(d.root().find("net").unwrap(), &node("b").int(2));
        let now = e.apply().unwrap();
        assert!(now.contains("\t\t(end 3 4)\n\t\t(width 0.2)\n\t)\n\t(via\n\t\t(at 1 2)\n\t)\n\t(net\n\t\t(a 1)\n\t\t(b 2)\n\t)\n)\n"), "{now}");
        Doc::parse(now).unwrap();
    }

    #[test]
    fn a_removed_node_takes_its_line_and_its_edits() {
        let d = doc();
        let seg = d.root().find("segment").unwrap();
        let mut e = Edits::new(&d);
        e.replace(seg.find("end").unwrap(), &node("end").int(0));
        e.remove(seg);
        assert_eq!(e.apply().unwrap(), FILE.replace("\n\t(segment\n\t\t(start 1.5 -2)\n\t\t(end 3 4)\n\t)", ""));
    }

    #[test]
    fn damage_is_refused_with_its_line() {
        for (text, line, what) in [
            (&FILE[..FILE.len() - 3], 1, "ends before the list"),
            (&FILE[..FILE.find("er)").unwrap()], 3, "ends before the list"),
            (&FILE[..FILE.find("b\\").unwrap()], 3, "no closing quote"),
            ("(a\n))", 2, "closes nothing"),
            ("(a)\n(b)", 2, "more after the end"),
            ("(a \"b\\", 1, "no closing quote"),
        ] {
            let e = Doc::parse(text).unwrap_err();
            assert!(e.contains(&format!("line {line}: ")) && e.contains(what) && e.contains("get a new copy"), "{e}");
        }
        assert!(Doc::parse(" \n").unwrap_err().contains("empty"));
    }

    /// The public boards outside the repo, when they are there: `COPPERCRAFT_KICAD_CORPUS`.
    #[test]
    fn public_projects_come_back_byte_for_byte() {
        let Some(dir) = std::env::var_os("COPPERCRAFT_KICAD_CORPUS") else {
            println!("skipped: COPPERCRAFT_KICAD_CORPUS names no folder of KiCad projects");
            return;
        };
        let (mut read, mut refused, mut folders) = (0, vec![], vec![std::path::PathBuf::from(dir)]);
        while let Some(d) = folders.pop() {
            for f in std::fs::read_dir(d).unwrap().flatten().map(|f| f.path()) {
                if f.is_dir() {
                    folders.push(f);
                } else if f.extension().is_some_and(|e| ["kicad_pcb", "kicad_sch", "kicad_sym", "kicad_mod", "kicad_dru", "kicad_wks"].iter().any(|k| e == *k)) {
                    let bytes = std::fs::read(&f).unwrap();
                    match String::from_utf8(bytes).map_err(|e| e.to_string()).and_then(Doc::parse_many) {
                        Ok(d) => {
                            read += 1;
                            let whole: usize = d.roots().map(|r| r.range().len()).sum();
                            assert!(whole > 0 || d.text().trim().is_empty(), "{}", f.display());
                            assert!(Edits::new(&d).apply().unwrap() == d.text(), "{}", f.display());
                        }
                        Err(e) => refused.push(format!("{}: {e}", f.display())),
                    }
                }
            }
        }
        println!("read {read}, refused {}", refused.len());
        assert!(read > 0 && refused.is_empty(), "{refused:#?}");
    }
}
