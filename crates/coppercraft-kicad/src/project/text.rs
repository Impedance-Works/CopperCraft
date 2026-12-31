//! Texts on the board and in parts.

use super::board::Cx;
use super::graphic::{Frame, pts_ring};
use super::layers::names;
use super::notes::Notes;
use crate::import::{child_text, num, pin_hidden};
use crate::sexpr::Node;
use coppercraft_model::geom::{Point, Polygon, mm, pt};
use coppercraft_model::pcb::{Item, Kind, Layer, RegionKind, Text, TextFont};
use coppercraft_model::stroke_font;

// Measured from KiCad's plots, in text heights.
/// The distance between lines of text.
const LINE_PITCH: f64 = 1.61;
/// From the point of a text to its first letter, besides the width of its strokes.
const INDENT: f64 = 0.19;
/// How far KiCad's capitals stand above where a text's height alone would put them, for a text
/// below, about and above its point.
const RAISED: [f64; 3] = [-0.04, 0.05, 0.13];

/// From the point of a text to the corner of its letters nearest to it, across and up: for a text
/// that starts above its point (`up` 1) or ends below it (-1).
pub(crate) fn inset(height: i64, width: i64, stroke: i64, up: i64) -> Point {
    pt((width as f64 * INDENT).round() as i64 + stroke, (height as f64 * RAISED[(up + 1) as usize]).round() as i64)
}

/// How a text is set: its `(effects ..)`.
pub(super) struct Style {
    pub height: i64,
    pub width: i64,
    stroke: i64,
    pub font: TextFont,
    /// -1 left, 0 centred, 1 right.
    pub across: i64,
    /// 1 above the point, 0 centred, -1 below.
    pub up: i64,
    pub mirror: bool,
    /// The direction the file gives when placement is turned for KiCad's readable part text.
    keep: Option<f64>,
}

pub(super) fn yes(n: &Node, name: &str) -> bool {
    n.find(name).is_some_and(|c| c.arg(0).is_none_or(|v| v == "yes")) || matches!(n, Node::List(v) if v.iter().any(|c| matches!(c, Node::Atom(a) if a == name)))
}

pub(super) fn style(n: &Node) -> Style {
    let e = n.find("effects");
    let font = e.and_then(|e| e.find("font"));
    let size = font.and_then(|f| f.find("size"));
    let height = size.map_or(1.0, |s| num(s, 0));
    let wide = size.map_or(height, |s| if s.arg(1).is_some() { num(s, 1) } else { height });
    let width = if wide > 0.0 { wide } else { height };
    let bold = font.is_some_and(|f| yes(f, "bold"));
    let stroke = font.and_then(|f| child_text(f, "thickness")).and_then(|t| t.parse::<f64>().ok()).filter(|t| *t > 0.0).unwrap_or(height * if bold { 0.2 } else { 0.15 });
    let justify = e.and_then(|e| e.find("justify"));
    let has = |w: &str| justify.is_some_and(|j| yes(j, w));
    let face = font.and_then(|f| child_text(f, "face")).filter(|f| !f.is_empty());
    Style {
        height: mm(height),
        width: mm(width),
        stroke: mm(stroke),
        font: face.map_or(TextFont::Stroke, |family| TextFont::TrueType { family: family.into(), bold, italic: font.is_some_and(|f| yes(f, "italic")) }),
        across: i64::from(has("right")) - i64::from(has("left")),
        up: i64::from(has("bottom")) - i64::from(has("top")),
        mirror: has("mirror"),
        keep: None,
    }
}

/// Whether a text or field is hidden, which KiCad writes on it or in its effects.
pub(super) fn hidden(n: &Node) -> bool {
    pin_hidden(n) || n.find("effects").is_some_and(pin_hidden)
}

/// The longest text variables make, in bytes: one that would go past it is left as it is written.
pub(super) const LONGEST: usize = 64 * 1024;

/// `text` with each `${NAME}` of KiCad's that `get` knows replaced. Capitals count in NAME.
pub(super) fn fill(text: &str, mut get: impl FnMut(&str) -> Option<String>) -> String {
    let mut get = |name: &str, len: usize| get(name).filter(|v| len + v.len() <= LONGEST);
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find("${") {
        let Some(len) = rest[i..].find('}') else { break };
        let name = &rest[i + 2..i + len];
        out.push_str(&rest[..i]);
        match get(name, out.len()) {
            Some(v) => out.push_str(&v),
            None => out.push_str(&rest[i..=i + len]),
        }
        rest = &rest[i + len + 1..];
    }
    out + rest
}

/// The same, with a note of those that `get` does not know.
pub(super) fn resolved(text: &str, mut get: impl FnMut(&str) -> Option<String>, notes: &mut Notes, who: &str) -> String {
    fill(text, |name| {
        let value = get(name);
        if value.is_none() {
            notes.note(&format!("a text has the KiCad variable ${{{name}}}, which is shown as it is"), who);
        }
        value
    })
}

/// The letters of `text` as KiCad stored them, on the board: for a text in an outline font on a
/// layer that is made of its exact shapes. The font can be missing or another one here.
fn drawn_letters(n: &Node, text: &str, layer: Layer, s: &Style) -> Option<Vec<Polygon>> {
    let made = layer.is_copper() || matches!(layer, Layer::TopSolder | Layer::BottomSolder | Layer::TopPaste | Layer::BottomPaste);
    let cache = n.find("render_cache").filter(|c| made && s.font != TextFont::Stroke && c.arg(0) == Some(text))?;
    let knockout = n.find("layer").is_some_and(|l| yes(l, "knockout"));
    let rings = cache.find_all("polygon").map(|p| pts_ring(p, &crate::import::fp)).filter(|r| r.len() >= 3);
    let out: Vec<Polygon> = rings.flat_map(|r| coppercraft_pour::unslit(&r)).collect();
    (!knockout && !out.is_empty()).then_some(out)
}

/// Twice the middle of a text's local marks, for keeping its drawn place when its angle turns.
fn middle(text: &str, s: &Style) -> Point {
    let (lo, hi) = {
        let (mut lo, mut hi) = (pt(i64::MAX, i64::MAX), pt(i64::MIN, i64::MIN));
        let mut put = |p: Point| {
            lo = pt(lo.x.min(p.x), lo.y.min(p.y));
            hi = pt(hi.x.max(p.x), hi.y.max(p.y));
        };
        if s.font.is_stroke() {
            for (a, b) in stroke_font::strokes(text, s.height, s.mirror) {
                put(a);
                put(b);
            }
        } else {
            let t = Text { layer: Layer::TopOverlay, at: Point::ZERO, text: text.into(), height: s.height, width: (s.width != s.height).then_some(s.width), stroke: s.stroke, angle: 0.0, mirror: s.mirror, font: s.font.clone(), text_box: None };
            for p in coppercraft_shapes::font::board_outline(&t) {
                for p in p.outline.iter().chain(p.holes.iter().flatten()) {
                    put(*p);
                }
            }
        }
        (lo, hi)
    };
    if lo.x > hi.x { pt(stroke_font::width(text, s.height) * if s.mirror { -1 } else { 1 }, s.height) } else { pt(lo.x + hi.x, lo.y + hi.y) }
}

impl Cx<'_> {
    /// `text` with the variables of the part being read and of the board filled in.
    pub(super) fn resolve(&mut self, text: &str, who: &str) -> String {
        resolved(text, |v| self.part_vars.get(v).or_else(|| self.vars.get(v)).cloned(), &mut self.notes, who)
    }

    pub(super) fn note_upside_down(&mut self, s: &Style, angle: f64, who: &str) {
        if matches!((if s.mirror { -angle } else { angle }).rem_euclid(360.0).round() as i64, 91..=270) {
            self.notes.note("a text that KiCad prints upside down is turned to read on screen and in fabrication files; its direction is kept", who);
        }
    }

    /// The items of one text: a line of text each. `special` is what our text says when it is a
    /// field of the part.
    pub fn text(&mut self, n: &Node, text: &str, special: Option<&str>, frame: &Frame, uuid: &str, who: &str) -> Vec<Item> {
        let Some(name) = names(n).first().map(ToString::to_string) else { return vec![] };
        let special = special.or(match text {
            "${REFERENCE}" => Some(".Designator"),
            "${VALUE}" => Some(".Comment"),
            _ => None,
        });
        let text = match special {
            Some(s) => s.to_string(),
            None => self.resolve(text, who),
        };
        if text.trim().is_empty() {
            return vec![];
        }
        // KiCad plots a text on Edge.Cuts with the outline, which it is no part of.
        let Some(layer) = (if name == "Edge.Cuts" { Some(Layer::OUTLINE_MARKS) } else { self.layer(&name) }) else {
            self.notes.note(&format!("texts on the KiCad layer {name}, which has no layer here, are left out"), who);
            return vec![];
        };
        let mut s = style(n);
        if n.find("layer").is_some_and(|l| yes(l, "knockout")) {
            self.notes.fab("a knockout text is drawn as plain text", who);
        }
        let at = n.find("at");
        let mut angle = at.map_or(0.0, |a| num(a, 2)).rem_euclid(360.0);
        if angle > 90.0 && angle <= 270.0 && frame.part && !yes(n, "unlocked") {
            // KiCad turns a part's text to read on the board; its place is where that draws it.
            s.keep = Some(angle);
            angle = (angle + 180.0).rem_euclid(360.0);
        } else {
            self.note_upside_down(&s, angle, who);
        }
        let point = at.map_or((0.0, 0.0), |a| (num(a, 0), num(a, 1)));
        if special.is_none()
            && let Some(shapes) = drawn_letters(n, &text, layer, &s)
        {
            self.notes.note("lettering in an outline font on copper, solder mask or paste is the shapes KiCad stored, and not a text to edit", who);
            return shapes.into_iter().map(|mut polygon| {
                polygon.outline.iter_mut().chain(polygon.holes.iter_mut().flatten()).for_each(|p| *p = frame.place.unapply(*p));
                self.item(uuid, Kind::Region { layer: frame.layer(layer), polygon, kind: RegionKind::Copper }, None)
            }).collect();
        }
        // On the board, where the text's own directions are plain.
        let anchor = frame.place.apply(frame.local(point));
        let shown = special.map(|s| self.part_vars.get(if s == ".Comment" { "VALUE" } else { "REFERENCE" }).cloned().unwrap_or_default());
        self.lines(&text.split('\n').collect::<Vec<_>>(), &s, (anchor, angle), shown.as_deref(), (frame, layer), uuid)
    }

    /// Lines of text set as `s` says about a point on the board, at an angle there. `shown` is what
    /// a field says, for its width.
    pub(super) fn lines(&mut self, lines: &[&str], s: &Style, (anchor, angle): (Point, f64), shown: Option<&str>, (frame, layer): (&Frame, Layer), uuid: &str) -> Vec<Item> {
        let pitch = (s.height as f64 * LINE_PITCH).round() as i64;
        let below = pitch * (lines.len() as i64 - 1);
        let Point { x: indent, y: raised } = inset(s.height, s.width, s.stroke, s.up);
        let base = match s.up {
            1 => below,
            0 => (below - s.height) / 2,
            _ => -s.height,
        } + raised;
        let turn = frame.place.xf().rotation;
        let mirror = s.mirror != frame.place.mirror;
        let stored = s.keep.unwrap_or(angle);
        let local = if frame.place.mirror { turn - stored } else { stored - turn };
        let mut out = vec![];
        for (i, line) in lines.iter().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
            let width = stroke_font::width_spaced(shown.unwrap_or(line), s.width, false);
            let along = (-width * (s.across + 1) / 2 - s.across * indent) * if s.mirror { -1 } else { 1 };
            let mut at: Point = anchor + pt(along, base - pitch * i as i64).rotated(angle);
            if s.keep.is_some() {
                at = at + middle(shown.unwrap_or(line), s).rotated(angle);
            }
            let t = Text {
                layer: frame.layer(layer),
                at: frame.place.unapply(at),
                text: (*line).to_string(),
                height: s.height,
                width: (s.width != s.height).then_some(s.width),
                stroke: s.stroke,
                angle: local.rem_euclid(360.0),
                mirror,
                font: s.font.clone(),
                text_box: None,
            };
            out.push(self.item(uuid, Kind::Text(t), None));
        }
        out
    }
}
