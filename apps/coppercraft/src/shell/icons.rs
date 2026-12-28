//! Coppercraft's own icons, drawn from `ui/icons.txt` on a 20 x 20 grid. Same meaning and position
//! as the Altium tools they stand for, our own drawing.

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2};
use solidcraft_theme::Tokens;
use solidcraft_ui_kit::icons as kit;
use std::collections::HashMap;
use std::sync::LazyLock;

/// The drawings of `ui/icons.txt` by name.
static ICONS: LazyLock<HashMap<&str, Vec<Step>>> = LazyLock::new(|| {
    let mut icons: HashMap<&str, Vec<Step>> = HashMap::new();
    for (name, steps) in lines() {
        let mut out = vec![];
        for s in steps.split(';').map(str::trim) {
            if let Some(part) = s.strip_prefix('$') {
                out.extend_from_slice(icons.get(part).map_or(&[][..], Vec::as_slice));
            } else if let Some(part) = s.strip_prefix("T$") {
                out.extend(icons.get(part).into_iter().flatten().map(Step::flipped));
            } else {
                out.extend(Step::read(s));
            }
        }
        icons.insert(name, out);
    }
    icons
});

/// The file's icons: a name and its steps.
fn lines() -> impl Iterator<Item = (&'static str, &'static str)> {
    include_str!("../../ui/icons.txt").lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once(' '))
}

/// One step of an icon: what to draw, whether in copper, its points, and the single numbers and the
/// words after them.
#[derive(Clone, Debug, PartialEq)]
struct Step {
    draw: char,
    copper: bool,
    points: Vec<Vec2>,
    numbers: Vec<f32>,
    text: &'static str,
}

/// The lines of a letter, on a box one high.
type Letter = &'static [&'static [(f32, f32)]];

/// The letters of `n` steps.
const LETTERS: [(char, Letter); 9] = [
    ('V', &[&[(0.0, 0.0), (0.32, 1.0), (0.64, 0.0)]]),
    ('C', &[&[(0.6, 0.12), (0.45, 0.0), (0.15, 0.0), (0.0, 0.2), (0.0, 0.8), (0.15, 1.0), (0.45, 1.0), (0.6, 0.88)]]),
    ('D', &[&[(0.0, 0.0), (0.3, 0.0), (0.6, 0.25), (0.6, 0.75), (0.3, 1.0), (0.0, 1.0), (0.0, 0.0)]]),
    ('1', &[&[(0.0, 0.2), (0.25, 0.0), (0.25, 1.0)]]),
    ('+', &[&[(0.0, 0.5), (0.6, 0.5)], &[(0.3, 0.2), (0.3, 0.8)]]),
    ('-', &[&[(0.0, 0.5), (0.5, 0.5)]]),
    ('2', &[&[(0.0, 0.15), (0.15, 0.0), (0.45, 0.0), (0.6, 0.2), (0.55, 0.42), (0.0, 1.0), (0.6, 1.0)]]),
    ('3', &[&[(0.0, 0.0), (0.55, 0.0), (0.25, 0.4), (0.45, 0.45), (0.6, 0.68), (0.45, 1.0), (0.15, 1.0), (0.0, 0.88)]]),
    ('5', &[&[(0.55, 0.0), (0.05, 0.0), (0.0, 0.45), (0.4, 0.4), (0.6, 0.65), (0.45, 1.0), (0.15, 1.0), (0.0, 0.9)]]),
];

fn letter(c: char) -> Letter {
    LETTERS.iter().find(|l| l.0 == c).map_or(&[], |l| l.1)
}

/// `points` with each corner rounded by `n`; the ends of an open line stay.
fn rounded(points: Vec<Pos2>, n: f32, closed: bool) -> Vec<Pos2> {
    if n <= 0.0 {
        return points;
    }
    let len = points.len();
    let mut out = vec![];
    for (i, &p) in points.iter().enumerate() {
        if !closed && (i == 0 || i == len - 1) {
            out.push(p);
            continue;
        }
        let toward = |q: Pos2| p + (q - p) * (n.min(p.distance(q) / 2.0) / p.distance(q));
        let (u, v) = (toward(points[(i + len - 1) % len]), toward(points[(i + 1) % len]));
        out.extend((0..=8).map(|j| {
            let t = j as f32 / 8.0;
            u.lerp(p, t).lerp(p.lerp(v, t), t)
        }));
    }
    out
}

/// An open line with square ends, half its width past each point.
fn open(p: &Painter, mut points: Vec<Pos2>, stroke: Stroke) {
    let n = points.len();
    if n < 2 {
        return;
    }
    let half = stroke.width / 2.0;
    let (first, last) = (points[0] - points[1], points[n - 1] - points[n - 2]);
    points[0] += first.normalized() * half;
    points[n - 1] += last.normalized() * half;
    p.add(Shape::line(points, stroke));
}

impl Step {
    fn read(s: &'static str) -> Option<Step> {
        let (copper, s) = s.strip_prefix('*').map_or((false, s), |s| (true, s));
        let mut step = Step { draw: s.chars().next()?, copper, points: vec![], numbers: vec![], text: "" };
        for word in s[1..].split_whitespace() {
            if step.draw == 'n' && !step.numbers.is_empty() {
                step.text = word;
            } else if let Some((x, y)) = word.split_once(',') {
                step.points.push(vec2(x.parse().ok()?, y.parse().ok()?));
            } else {
                step.numbers.push(word.parse().ok()?);
            }
        }
        Some(step)
    }

    /// The step with x and y exchanged.
    fn flipped(&self) -> Step {
        Step { points: self.points.iter().map(|q| vec2(q.y, q.x)).collect(), ..self.clone() }
    }

    /// Paint the step with (0, 0) at `origin` and `s` points to a grid step, in lines `w` wide.
    /// Straight edges go on whole screen pixels, `ppp` of them to a point.
    fn paint(&self, p: &Painter, origin: Pos2, s: f32, w: f32, ppp: f32, ink: Color32) {
        let thin = Stroke::new(w, ink);
        let n = self.numbers.first().copied().unwrap_or(0.0);
        // The middle of a line, so that its edge is on a pixel; and the edge of a filled shape.
        let line = |v: f32| ((v - w / 2.0) * ppp).round() / ppp + w / 2.0;
        let edge = |v: f32| (v * ppp).round() / ppp;
        let place = |snap: &dyn Fn(f32) -> f32| -> Vec<Pos2> { self.points.iter().map(|q| origin + *q * s).map(|q| pos2(snap(q.x), snap(q.y))).collect() };
        let at = place(if self.draw == 'R' || self.draw == 'f' { &edge } else { &line });
        let Some(&first) = at.first() else { return };
        let corners = || Rect::from_two_pos(first, at[at.len() - 1]);
        let shape = match self.draw {
            'l' => return open(p, rounded(at, n * s, false), thin),
            'd' => {
                for side in at.windows(2) {
                    let length = side[0].distance(side[1]);
                    let dashes = (length / (4.7 * s)).round().max(1.0);
                    let (step, along) = (length / dashes, (side[1] - side[0]) / length);
                    for i in 0..=dashes as usize {
                        let at = i as f32 * step;
                        let (from, to) = ((at - step * 0.2).max(0.0), (at + step * 0.2).min(length));
                        open(p, vec![side[0] + along * from, side[0] + along * to], thin);
                    }
                }
                return;
            }
            'p' => Shape::closed_line(rounded(at, n * s, true), thin),
            'f' => Shape::convex_polygon(rounded(at, n * s, true), ink, Stroke::NONE),
            'r' => Shape::rect_stroke(corners(), n * s, thin, StrokeKind::Middle),
            'R' => Shape::rect_filled(corners(), n * s, ink),
            'o' => Shape::circle_stroke(first, n * s, thin),
            'O' => Shape::circle_filled(first, n * s, ink),
            'e' => Shape::ellipse_stroke(first, self.points[1] * s, thin),
            'a' => {
                let (from, to) = (self.numbers[1], self.numbers[2]);
                let angle = |i: i32| -(from + (to - from) * i as f32 / 32.0).to_radians();
                return open(p, (0..=32).map(|i| first + Vec2::angled(angle(i)) * n * s).collect(), thin);
            }
            'b' => {
                let curve = |i: i32| {
                    let t = i as f32 / 24.0;
                    let mix = |a: Pos2, b: Pos2| a.lerp(b, t);
                    let (a, b, c) = (mix(at[0], at[1]), mix(at[1], at[2]), mix(at[2], at[3]));
                    mix(mix(a, b), mix(b, c))
                };
                return open(p, (0..=24).map(curve).collect(), thin);
            }
            'n' => {
                let wide = |c: char| letter(c).iter().copied().flatten().fold(0.0, |w: f32, q| w.max(q.0)) * n;
                let gap = 2.3;
                let width: f32 = self.text.chars().map(wide).sum::<f32>() + gap * (self.text.chars().count() as f32 - 1.0);
                let (mut x, y) = (self.points[0].x - width / 2.0, self.points[0].y - n / 2.0);
                for c in self.text.chars() {
                    for part in letter(c) {
                        let q = |&(u, v): &(f32, f32)| {
                            let q = origin + vec2(x + u * n, y + v * n) * s;
                            pos2(if "+-1".contains(c) { line(q.x) } else { q.x }, line(q.y))
                        };
                        open(p, part.iter().map(q).collect(), thin);
                    }
                    x += wide(c) + gap;
                }
                return;
            }
            _ => return,
        };
        p.add(shape);
    }
}

/// The copper of the icons and of the tool bar.
pub fn copper() -> Color32 {
    if solidcraft_theme::is_dark() { Color32::from_rgb(224, 138, 76) } else { Color32::from_rgb(196, 106, 44) }
}

/// The ink of a tool in use.
pub fn hot() -> Color32 {
    if solidcraft_theme::is_dark() { Color32::from_rgb(240, 162, 107) } else { Color32::from_rgb(163, 76, 20) }
}

/// The colour of the copper parts of an icon drawn in `ink`: copper beside the usual ink, the
/// opposite of the warm ink of a tool in use, and the ink itself for any other (a tool that cannot
/// be used, or an icon on a filled button).
fn accent(ink: Color32) -> Color32 {
    let t = Tokens::get();
    if ink == t.text || ink == t.form_ink {
        copper()
    } else if ink == hot() {
        if solidcraft_theme::is_dark() { Color32::from_rgb(255, 241, 228) } else { t.text }
    } else {
        ink
    }
}

/// Paint icon `name`; a plain box stands for a name with no drawing.
pub fn paint(p: &Painter, r: Rect, name: &str, ink: Color32) {
    paint_two(p, r, name, ink, accent(ink));
}

/// The same with the colour of the copper parts said by the caller.
pub fn paint_two(p: &Painter, r: Rect, name: &str, ink: Color32, accent: Color32) {
    let size = r.width();
    let s = size / 20.0;
    // 1.5 at 20, a little heavier for its size in the small ones.
    let width = (size * if size > 18.0 { 0.075 } else { 0.078 }).max(1.0);
    let Some(steps) = ICONS.get(name) else {
        p.rect_stroke(Rect::from_center_size(r.center(), r.size() * 0.6), 2.0, Stroke::new(width, ink), StrokeKind::Middle);
        return;
    };
    let ppp = p.ctx().pixels_per_point();
    let origin = pos2((r.min.x * ppp).round() / ppp, (r.min.y * ppp).round() / ppp);
    for step in steps {
        step.paint(p, origin, s, width, ppp, if step.copper { accent } else { ink });
    }
}

/// Document type icons, in colour, from `assets/doctypes` (made by `scripts/doctype_icons.py`, which
/// also makes the Finder `.icns` of each). Names: project, schematic, pcb, panel, outjob, rules,
/// sheet, library and import (an Altium or KiCad document).
const DOC_PNGS: [(&str, &[u8]); 9] = [
    ("project", include_bytes!("../../assets/doctypes/png/project.png")),
    ("schematic", include_bytes!("../../assets/doctypes/png/schematic.png")),
    ("pcb", include_bytes!("../../assets/doctypes/png/pcb.png")),
    ("panel", include_bytes!("../../assets/doctypes/png/panel.png")),
    ("outjob", include_bytes!("../../assets/doctypes/png/outjob.png")),
    ("rules", include_bytes!("../../assets/doctypes/png/rules.png")),
    ("sheet", include_bytes!("../../assets/doctypes/png/sheet.png")),
    ("library", include_bytes!("../../assets/doctypes/png/library.png")),
    ("import", include_bytes!("../../assets/doctypes/png/import.png")),
];

/// The document icon for a file name or bare extension: `USB.ccpcb` or `ccpcb` gives "pcb".
/// A board that is a panel (it has embedded board arrays) should use "panel" instead.
pub fn doc_type(file: &str) -> &'static str {
    let ext = file.rsplit('.').next().unwrap_or(file).to_ascii_lowercase();
    match ext.as_str() {
        "ccprj" => "project",
        "ccsch" => "schematic",
        "ccpcb" => "pcb",
        "ccpanel" => "panel",
        "ccoutjob" | "outjob" => "outjob",
        "ccrules" => "rules",
        "ccsheet" => "sheet",
        "cclib" => "library",
        _ => "import",
    }
}

/// Paints document icon `name` (see [`doc_type`]) filling `r`; 16 x 16 points is the usual size.
pub fn doc(p: &Painter, r: Rect, name: &str) {
    use std::cell::RefCell;
    thread_local!(static TEX: RefCell<HashMap<&'static str, egui::TextureHandle>> = RefCell::new(HashMap::new()));
    let Some(&(key, png)) = DOC_PNGS.iter().find(|(n, _)| *n == name).or(DOC_PNGS.last()) else { return };
    let id = TEX.with(|t| {
        t.borrow_mut()
            .entry(key)
            .or_insert_with(|| {
                let img = image::load_from_memory(png).map(|i| i.to_rgba8()).unwrap_or_default();
                let size = [img.width() as usize, img.height() as usize];
                p.ctx().load_texture(format!("doc-{key}"), egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()), egui::TextureOptions::LINEAR)
            })
            .id()
    });
    p.image(id, r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
}

/// The drawings the shared controls of the Agents panel ask for by name: the kit has none of its
/// own, and draws nothing for a name that is not here. 64 x 64, in the one colour of the control.
static KIT: kit::IconSet = kit::IconSet::new(kit::IconData {
    role_names: &["line"],
    role_source_hex: &["#000000"],
    palette: [&[[0, 0, 0]], &[[255, 255, 255]]],
    masters: &[
        ("chevron_right", "tool", "<svg><path d='M24 14L42 32L24 50' stroke='currentColor' stroke-width='7'/></svg>"),
        ("chevron_down", "tool", "<svg><path d='M14 24L32 42L50 24' stroke='currentColor' stroke-width='7'/></svg>"),
        ("plus", "tool", "<svg><path d='M32 12L32 52M12 32L52 32' stroke='currentColor' stroke-width='6'/></svg>"),
        ("send", "tool", "<svg><path d='M32 54L32 12M14 30L32 12L50 30' stroke='currentColor' stroke-width='6'/></svg>"),
        ("stop", "tool", "<svg><path d='M16 16L48 16L48 48L16 48Z' fill='currentColor'/></svg>"),
        ("shield", "tool", "<svg><path d='M32 7L54 15L54 32C54 45 45 53 32 58C19 53 10 45 10 32L10 15Z' stroke='currentColor' stroke-width='6'/></svg>"),
    ],
    ..kit::IconData::EMPTY
});

/// Give the shared controls their drawings, before the first frame.
pub fn install() {
    kit::install(&KIT);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::outline::{Node, Ui};

    /// What `name` draws, so two names for one drawing count as one icon.
    fn drawing(name: &str) -> Option<String> {
        ICONS.get(name).map(|steps| format!("{steps:?}"))
    }

    #[test]
    fn every_active_bar_tool_has_its_own_icon() {
        let ui = Ui::load();
        let mut wrong = vec![];
        let mut seen: HashMap<String, &Node> = HashMap::new();
        for tool in [&ui.sch_bar, &ui.pcb_bar, &ui.plan_bar].into_iter().flatten().flat_map(|g| &g.children).filter(|n| !n.separator) {
            let name = tool.attr("icon").unwrap_or_default();
            let Some(drawing) = drawing(name) else {
                wrong.push(format!("{} has no drawing called {name:?}", tool.label));
                continue;
            };
            // One tool can be in two bars, under a command of each editor.
            let same = |a: &str, b: &str| a.trim_end_matches("...") == b.trim_end_matches("...") || [["String", "Text String"], ["Part...", "Component..."]].iter().any(|s| s.contains(&a) && s.contains(&b));
            match seen.get(&drawing) {
                Some(other) if other.command != tool.command && !same(&other.label, &tool.label) => wrong.push(format!("{} and {} share {name:?}", other.label, tool.label)),
                _ => drop(seen.insert(drawing, tool)),
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn every_drawing_reads_and_stays_on_its_grid() {
        let mut above: Vec<&str> = vec![];
        for (name, steps) in lines() {
            for s in steps.split(';').map(str::trim) {
                if let Some(part) = s.strip_prefix("T$").or_else(|| s.strip_prefix('$')) {
                    assert!(above.contains(&part), "{name}: no {part} above it");
                    continue;
                }
                let s = Step::read(s).unwrap_or_else(|| panic!("{name}: {s:?} does not read"));
                assert!("lpfdrRoOeabn".contains(s.draw), "{name}: {}", s.draw);
                assert!(s.points.len() >= match s.draw { 'b' => 4, 'l' | 'd' | 'p' | 'r' | 'R' | 'e' => 2, 'f' => 3, _ => 1 }, "{name}: {}", s.draw);
                assert!(s.numbers.len() >= match s.draw { 'a' => 3, 'o' | 'O' | 'n' => 1, _ => 0 }, "{name}: {}", s.draw);
                assert!(s.text.chars().all(|c| !letter(c).is_empty()), "{name}: {}", s.text);
                assert!(s.points.iter().all(|p| (0.0..=20.0).contains(&p.x) && (0.0..=20.0).contains(&p.y)), "{name}");
            }
            above.push(name);
        }
        assert_eq!(above.len(), ICONS.len(), "a name is there twice");
    }

    #[test]
    fn icons_have_a_copper_part() {
        // Plain signs of the panels and their buttons: there is no part to tell them apart by.
        const PLAIN: [&str; 7] = ["folder", "plus", "tick", "folds", "search", "panel-menu", "panel-close"];
        for (name, _) in lines().filter(|(n, _)| !n.starts_with('_')) {
            assert_eq!(ICONS[name].iter().any(|s| s.copper), !PLAIN.contains(&name), "{name}");
        }
    }

    #[test]
    fn every_name_the_program_asks_for_is_drawn() {
        // Beside the Active Bar: the panel rows, the part editor, output jobs and panel buttons.
        let names = "project folder sheet board panel library part symbol footprint net-row job variant save plus tick folds search \
            select text pad pin line silkscreen rectangle round-rectangle polygon-outline ellipse bezier arc hole-pad fill region keepout courtyard \
            via notes dimension drawing polygon table net route wire panel-menu panel-close";
        for name in names.split_whitespace() {
            assert!(ICONS.contains_key(name), "{name}");
        }
    }
}
