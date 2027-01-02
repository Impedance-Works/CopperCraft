//! Panels, Altium's way: a panel is its own board document (`<name>.ccpcb` in the project)
//! holding Embedded Board Arrays (copies of another board of the project, drawn from it live) plus
//! its own outline, rails, fiducials, tooling holes and breakaway features. `pcb.panel.new` makes
//! one, `pcb.place.embedded_board` places or edits an array by hand, and `pcb.panel.auto` lays the
//! whole panel out from a fab preset (again whenever asked, replacing only what it made before).
//! Outputs and checks flatten it ([`coppercraft_model::panel::flatten`]). Fab numbers come from
//! `templates/panels/*.ccpanel`, each with the page it was read from.

use super::check::outline_ring;
use super::stack_moves::{Moves, carry};
use super::{Len, P, parse_len};
use crate::{Command, Error, Session, params};
use coppercraft_model::geom::{Coord, Point, Rect, mm, pt, ring_contains, to_mm};
use coppercraft_model::panel::{self, AUTO, is_auto};
use coppercraft_model::pcb::{self, Board, Edge, EmbeddedBoard, Hole, Item, Kind, Layer, Pad, PadShape};
use coppercraft_model::{Id, Origin, Project};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay::{Overlay, ShapeType};
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::i_float::int::point::IntPoint;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_PANEL_NEW, &PCB_PANEL_AUTO, &PCB_PLACE_EMBEDDED]
}

/// Built-in panel presets: the fab's published panel rules.
const PRESETS: &[(&str, &str)] = &[
    ("JLCPCB", include_str!("../../../../templates/panels/JLCPCB.ccpanel")),
    ("PCBWay", include_str!("../../../../templates/panels/PCBWay.ccpanel")),
];

/// A fab's panel rules, read from its `.ccpanel` preset.
#[derive(Debug, Clone)]
pub(crate) struct Rules {
    pub name: String,
    pub v: BTreeMap<String, String>,
}

impl Rules {
    pub fn len(&self, k: &str) -> Coord {
        self.v.get(k).and_then(|s| parse_len(s)).unwrap_or_else(|| panic!("panel preset {} has no length `{k}`", self.name))
    }
    fn flag(&self, k: &str) -> bool {
        self.v.get(k).is_some_and(|s| s == "true")
    }
    fn count(&self, k: &str) -> usize {
        self.v.get(k).and_then(|s| s.parse().ok()).unwrap_or_else(|| panic!("panel preset {} has no count `{k}`", self.name))
    }
}

fn parse_preset(text: &str) -> Rules {
    let mut lines = text.lines().filter(|l| !l.trim().is_empty()).map(|l| serde_json::from_str::<Value>(l).expect("panel preset line is JSON"));
    let head = lines.next().unwrap_or_default();
    let v = lines.filter_map(|l| Some((l["key"].as_str()?.to_string(), l["value"].as_str()?.to_string()))).collect();
    Rules { name: head["name"].as_str().unwrap_or("").to_string(), v }
}

/// The preset called `name` (case and punctuation ignored; a unique prefix is enough).
pub(crate) fn preset(name: &str) -> crate::Result<Rules> {
    let key = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    let k = key(name);
    PRESETS.iter().find(|(n, _)| !k.is_empty() && key(n).starts_with(&k)).map(|(_, t)| parse_preset(t)).ok_or_else(|| {
        let names: Vec<String> = PRESETS.iter().map(|(n, _)| format!("\"{n}\"")).collect();
        Error::Refused(format!("no panel preset `{name}`: use one of {}", names.join(", ")))
    })
}

/// A fab preset's own gap between copies and strip width, as the preset writes them.
pub fn panel_lengths(name: &str, vscore: bool) -> Option<(String, String)> {
    let v = preset(name).ok()?.v;
    Some((v.get(if vscore { "vscore_gap" } else { "route_gap" })?.clone(), v.get("rail_width")?.clone()))
}

/// A fab preset's own fiducial: dot, mask opening and distance from the strip's end. The opening is
/// the one a dot `size` across gets, or the preset's own dot when that is not a length.
pub fn fiducial_lengths(name: &str, size: &str) -> Option<[String; 3]> {
    let r = preset(name).ok()?;
    let mask = match serde_json::from_value::<Len>(size.into()) {
        Ok(l) if l.0 > 0 => format!("{}mm", coppercraft_model::geom::to_mm(l.0 + r.len("fiducial_mask") - r.len("fiducial"))),
        _ => r.v.get("fiducial_mask")?.clone(),
    };
    Some([r.v.get("fiducial")?.clone(), mask, r.v.get("fiducial_from_end")?.clone()])
}

/// The preset a panel is checked against: the one `pcb.panel.auto` used, else the one whose fab its design rules came from, else JLCPCB.
pub(crate) fn preset_for(b: &Board) -> Rules {
    if let Some(r) = b.items.iter().find_map(|i| i.origin.as_ref().filter(|o| o.file == AUTO)).and_then(|o| preset(&o.stream).ok()) {
        return r;
    }
    let fab = b.fab.as_ref().and_then(|f| f.rules.as_ref()).map(|r| r.name.clone()).unwrap_or_default();
    PRESETS.iter().find(|(n, _)| fab.to_ascii_lowercase().starts_with(&n.to_ascii_lowercase())).map(|(_, t)| parse_preset(t)).unwrap_or_else(|| parse_preset(PRESETS[0].1))
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Sep {
    VScore,
    MouseBite,
    Tab,
}

fn sep(s: Option<&str>) -> crate::Result<Sep> {
    let k: String = s.unwrap_or("mousebite").chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    match k.as_str() {
        "vscore" | "vcut" | "vgroove" | "score" => Ok(Sep::VScore),
        "mousebite" | "mousebites" | "stamphole" | "stampholes" | "perforated" => Ok(Sep::MouseBite),
        "tab" | "tabs" | "tabrouted" | "breakaway" => Ok(Sep::Tab),
        _ => Err(Error::Refused(format!("separation `{}` is not known: use \"vscore\", \"mousebite\" or \"tab\"", s.unwrap_or("")))),
    }
}

/// Which panel sides carry a rail: left, right, bottom, top.
fn sides(s: &str) -> crate::Result<[bool; 4]> {
    let k: String = s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    Ok(match k.as_str() {
        "tb" | "topbottom" | "bottomtop" | "horizontal" => [false, false, true, true],
        "lr" | "leftright" | "rightleft" | "vertical" => [true, true, false, false],
        "all" | "four" | "lrtb" | "tblr" => [true; 4],
        "none" | "no" | "" => [false; 4],
        "top" => [false, false, false, true],
        "bottom" => [false, false, true, false],
        "left" => [true, false, false, false],
        "right" => [false, true, false, false],
        _ => return Err(Error::Refused(format!("rail sides `{s}` are not known: use \"top_bottom\", \"left_right\", \"all\" or \"none\""))),
    })
}

fn rect_edges(r: Rect) -> Vec<Edge> {
    let c = [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)];
    (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect()
}

fn rect(x0: Coord, y0: Coord, x1: Coord, y1: Coord) -> Rect {
    Rect { min: pt(x0.min(x1), y0.min(y1)), max: pt(x0.max(x1), y0.max(y1)) }
}

pub(super) type Contour = Vec<IntPoint<i64>>;

pub(super) fn contour(pts: &[Point]) -> Contour {
    let mut c: Contour = pts.iter().map(|p| IntPoint::new(p.x, p.y)).collect();
    let area: f64 = (0..c.len()).map(|i| {
        let (p, q) = (c[i], c[(i + 1) % c.len()]);
        p.x as f64 * q.y as f64 - q.x as f64 * p.y as f64
    }).sum();
    if area < 0.0 {
        c.reverse();
    }
    c
}

fn rect_contour(r: Rect) -> Contour {
    contour(&[r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)])
}

fn ring_edges(c: &Contour) -> Vec<Edge> {
    (0..c.len()).map(|i| {
        let (p, q) = (c[i], c[(i + 1) % c.len()]);
        Edge::Line { a: pt(p.x, p.y), b: pt(q.x, q.y) }
    }).collect()
}

/// A hole with no copper: tooling holes and mouse bites.
fn npth(at: Point, dia: Coord, name: &str) -> Kind {
    Kind::Pad(Pad { name: name.into(), at, angle: 0.0, layer: Layer::MultiLayer, shape: PadShape::Round, size: pt(dia, dia), bottom: None, mid: None, expansion: Default::default(), hole: Some(Hole { diameter: dia, slot: None, plated: false }), net: None })
}

/// Whether the child's outline is one axis-aligned rectangle (what a V-score can separate).
fn is_rectangle(b: &Board) -> bool {
    b.outline.len() == 4 && b.outline.iter().all(|e| matches!(e, Edge::Line { a, b } if a.x == b.x || a.y == b.y))
}

/// How far an outline may be off its own box and still count as touching it.
const SNAP: Coord = 10_000;

/// The rails (left, right, bottom, top) of a `pw` x `ph` panel.
fn rail_contours([l, r, b, t]: [bool; 4], rw: Coord, pw: Coord, ph: Coord) -> Vec<Contour> {
    [(l, rect(0, 0, rw, ph)), (r, rect(pw - rw, 0, pw, ph)), (b, rect(0, 0, pw, rw)), (t, rect(0, ph - rw, pw, ph))].into_iter().filter(|x| x.0).map(|x| rect_contour(x.1)).collect()
}

/// The panel's outline and cutouts from everything it is made of, refused when that is not one piece.
fn one_piece(subject: &[Contour]) -> crate::Result<(Vec<Edge>, Vec<Vec<Edge>>)> {
    let mut o: Overlay<i64> = Overlay::new(subject.iter().map(Vec::len).sum());
    for c in subject {
        o.add_contour(c, ShapeType::Subject);
    }
    let shapes = o.overlay(OverlayRule::Subject, FillRule::NonZero);
    match shapes.as_slice() {
        [one] => Ok((ring_edges(&one[0]), one[1..].iter().map(ring_edges).collect())),
        _ => Err(Error::Refused(format!("the panel comes apart in {} pieces: some copies are held by no tab (add rails with `rails`, or check the board's outline)", shapes.len()))),
    }
}

/// The stretches of a `w` x `h` outline that lie straight along one side of its box.
fn straight(ring: &[Point], w: Coord, h: Coord, vertical: bool, far: bool) -> Vec<(Coord, Coord)> {
    let at = match (far, vertical) { (false, _) => 0, (true, true) => w, (true, false) => h };
    let split = |p: Point| if vertical { (p.x, p.y) } else { (p.y, p.x) };
    (0..ring.len()).filter_map(|i| {
        let ((e0, a), (e1, b)) = (split(ring[i]), split(ring[(i + 1) % ring.len()]));
        ((e0 - at).abs() < SNAP && (e1 - at).abs() < SNAP && a != b).then_some((a.min(b), a.max(b)))
    }).collect()
}

/// Whether V-scores can hold a board that is not a rectangle: each side they join (to a rail, to
/// the next copy; left, right, bottom, top) needs a straight stretch of at least a fifth of it.
fn held_by_scores(ring: &[Point], w: Coord, h: Coord, joins: [(bool, bool, bool); 4], board: &str) -> crate::Result<()> {
    for (i, (rail, next, vertical)) in joins.into_iter().enumerate() {
        let runs = |far| straight(ring, w, h, vertical, far);
        let (own, other) = (runs(i % 2 == 1), runs(i % 2 == 0));
        let to_rail: Coord = own.iter().map(|r| r.1 - r.0).sum();
        let to_next: Coord = own.iter().flat_map(|a| other.iter().map(move |b| (a.1.min(b.1) - a.0.max(b.0)).max(0))).sum();
        let need = if vertical { h } else { w } / 5;
        if rail && to_rail < need || next && to_next < need {
            let side = ["left", "right", "bottom", "top"][i];
            return Err(Error::Refused(format!("a V-score cannot hold `{board}` by its {side} side: too little of that edge is straight and level with the board's furthest point. Use separation \"mousebite\"{}", if next { "" } else { ", or leave the rail off that side" })));
        }
    }
    Ok(())
}

#[derive(Deserialize)]
struct Rails {
    width: Option<Len>,
    sides: Option<String>,
}

fn one() -> u32 {
    1
}
fn yes() -> bool {
    true
}

#[derive(Deserialize)]
struct A {
    #[serde(default)]
    board: usize,
    #[serde(default = "one")]
    rows: u32,
    #[serde(default = "one")]
    cols: u32,
    gap: Option<Len>,
    rails: Option<Rails>,
    fiducials: Option<super::panel_fiducials::Arg>,
    #[serde(default = "yes")]
    tooling_holes: bool,
    separation: Option<String>,
    preset: Option<String>,
    name: Option<String>,
    vcut_marks: Option<bool>,
    strip_text: Option<super::strip_text::Arg>,
    /// pcb.panel.auto: the board to panelize when the panel holds none yet.
    child: Option<String>,
    /// pcb.panel.new: lay the panel out from the preset (false: one copy, no outline, place by hand).
    #[serde(default = "yes")]
    auto: bool,
}

/// What `pcb.panel.auto` made, for its reply.
#[derive(Default)]
struct Made {
    items: Vec<Kind>,
    vscores: usize,
    vcut_labels: usize,
    tabs: usize,
    bites: usize,
    tooling: usize,
}

/// The name a new panel of `board` gets by default: `sensor-node-x12` for 12 copies, with -2, -3...
/// after it when a board already has that name or file.
pub fn panel_name(p: &Project, board: &str, copies: u32) -> String {
    let base = format!("{board}-x{copies}");
    let taken = |n: &str| p.boards.iter().any(|b| b.name.eq_ignore_ascii_case(n) || b.file.eq_ignore_ascii_case(&format!("{n}.ccpcb")));
    (1..).map(|i| if i == 1 { base.clone() } else { format!("{base}-{i}") }).find(|n| !taken(n)).unwrap_or_default()
}

cmd!(PCB_PANEL_NEW, "pcb.panel.new", "New Panel", "Make a panel of board `board` for the fab to build and assemble many at once: a new board document (`name`, default `<board>-x<copies>`: \"sensor-node-x12\" for 3 x 4) in the project holding copies of the board, drawn from it live. It is laid out as pcb.panel.auto does (same parameters: rows, cols, separation, rails, strip_text, preset...) unless `auto` is false, which gives one copy and no outline to arrange by hand with pcb.place.embedded_board. Everything on the panel can be moved or edited afterwards.", edits: true,
    example: json!({"board": 0, "rows": 2, "cols": 3, "separation": "mousebite", "rails": {"width": "5mm", "sides": "top_bottom"}, "strip_text": {"top": "{Board}  REV {Rev}  {Date}", "bottom": "PANEL {PanelX} x {PanelY}"}, "preset": "JLCPCB"}),
    run: |s, v| {
        let a: A = params("pcb.panel.new", v)?;
        let child = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {} (the project has {})", a.board, s.project.boards.len())))?;
        if child.outline.is_empty() {
            return Err(Error::Refused(format!("board `{}` has no outline (Design > Board Shape first)", child.name)));
        }
        if !child.arrays.is_empty() {
            return Err(Error::Refused(format!("board `{}` is already a panel: make the panel from the single board", child.name)));
        }
        let name = a.name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| panel_name(&s.project, &child.name, if a.auto { a.rows.saturating_mul(a.cols) } else { 1 }));
        if s.project.boards.iter().any(|x| x.name.eq_ignore_ascii_case(&name)) {
            return Err(Error::Refused(format!("there is already a board called `{name}`: give the panel another `name`")));
        }
        let bb = panel::outline_box(child);
        let (child_name, stack, classes, rules, fab) = (child.name.clone(), child.stack.clone(), child.classes.clone(), child.rules.clone(), child.fab.clone());
        let child_ref = if child.file.is_empty() { child_name.clone() } else { child.file.clone() };
        let id = s.project.new_id();
        let array = EmbeddedBoard { id: s.project.new_id(), child: child_ref, at: Point::ZERO - bb.min, rows: 1, cols: 1, spacing: pt(bb.width(), bb.height()), rotation: 0.0, mirror: false };
        s.project.boards.push(Board { id, name: name.clone(), file: format!("{name}.ccpcb"), stack, classes, rules, fab, arrays: vec![array], ..Default::default() }.into());
        let pi = s.project.boards.len() - 1;
        if !a.auto {
            if a.strip_text.is_some() {
                return Err(Error::Refused("strip_text needs the panel's strips: leave `auto` out so they are laid out, or place text by hand with pcb.place.text (it takes the same {values})".into()));
            }
            return Ok(json!({"board": pi, "name": name, "child": child_name, "copies": 1}));
        }
        auto_panel(s, pi, a.board, &a)
    });

cmd!(PCB_PANEL_AUTO, "pcb.panel.auto", "Auto Panel", "Lay out panel `board` from a fab preset: a `rows` x `cols` Embedded Board Array of its board (`child`, by file or name; default the board it already embeds), the outline, rails (`rails`: {width, sides: \"top_bottom\" | \"left_right\" | \"all\" | \"none\"}), three fiducials and the tooling holes, centred across the rails (`fiducials`: false for none, or {size, mask, from_edge, from_end}: the dot, its mask opening, and its centre from the panel edge, \"centre\" by default, and from the rail's end; `fiducial_advice` in the result says when the fab asks for another distance), and the breakaway features: `separation` \"vscore\" (straight score lines on Mechanical 9, no gap; a board that is not a rectangle needs straight stretches on the scored sides, and its notches are routed out; with `vcut_marks` (the JLCPCB default) the lines are also drawn on the outline layer with a \"V-CUT\" label in the rails, as the fab asks), \"mousebite\" (routed gaps with tabs perforated by rows of small non-plated holes; the default) or \"tab\" (plain tabs). Every number not given comes from `preset` (\"JLCPCB\", the default, or \"PCBWay\": templates/panels lists each with its source page). Text for the strips goes in `strip_text`: {top, bottom, layer: \"top_silk\" (default) | \"bottom_silk\", align: \"left\" | \"centre\" (default) | \"right\", height (default 1.5mm)}; a strip keeps the width of its text when laid out again, and it keeps clear of holes, fiducials and V-score lines, text too long for the strip is left off with a warning that says by how much, a strip not named keeps its text and \"\" clears it. Text can show values that follow the panel: {Board} {Rev} {Date} {Fab} {PanelX} {PanelY} {Columns} {Rows} {Copies} {Strip} {Separation} {GapX} {GapY} {StepX} {StepY} {BoardX} {BoardY} {Layers} {Thickness} and project parameters by name. Running it again replaces the arrays, outline and everything it made before; objects added by hand stay, and the panel takes the board's layer stack as it is now. Outputs, pcb.drc and design.check on the panel see every copy; designators get the copy number (R1_1, R1_2...).", edits: true,
    example: json!({"board": 1, "rows": 2, "cols": 3, "separation": "vscore", "rails": {"sides": "all"}, "preset": "JLCPCB"}),
    run: |s, v| {
        let a: A = params("pcb.panel.auto", v)?;
        let p = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {} (the project has {})", a.board, s.project.boards.len())))?;
        let child = match (&a.child, p.arrays.first()) {
            (Some(c), _) => c.clone(),
            (None, Some(x)) => x.child.clone(),
            (None, None) => return Err(Error::Refused(format!("`{}` embeds no board yet: give `child` (the board to panelize), or start from the board with pcb.panel.new", p.name))),
        };
        let ci = child_index(&s.project, &child)?;
        if ci == a.board {
            return Err(Error::Refused(format!("`{}` cannot embed itself: run pcb.panel.new on it to make a separate panel", p.name)));
        }
        auto_panel(s, a.board, ci, &a)
    });

fn child_index(p: &Project, child: &str) -> crate::Result<usize> {
    let probe = EmbeddedBoard { id: Id(0), child: child.into(), at: Point::ZERO, rows: 1, cols: 1, spacing: Point::ZERO, rotation: 0.0, mirror: false };
    panel::child(p, &probe).map(|(i, _)| i).map_err(Error::Refused)
}

/// Lay out panel `pi` as `ci`'s panel from `a` (pcb.panel.new and pcb.panel.auto).
fn auto_panel(s: &mut Session, pi: usize, ci: usize, a: &A) -> crate::Result<Value> {
        let r = preset(a.preset.as_deref().unwrap_or("JLCPCB"))?;
        let sep = sep(a.separation.as_deref())?;
        let child = s.project.boards[ci].clone();
        let child = &child;
        if child.outline.is_empty() {
            return Err(Error::Refused(format!("board `{}` has no outline (Design > Board Shape first)", child.name)));
        }
        if !child.arrays.is_empty() {
            return Err(Error::Refused(format!("board `{}` is itself a panel: embed the single board", child.name)));
        }
        if !(1..=50).contains(&a.rows) || !(1..=50).contains(&a.cols) {
            return Err(Error::Refused(format!("a panel has 1 to 50 rows and 1 to 50 columns ({} rows x {} cols asked)", a.rows, a.cols)));
        }
        let mut warnings = vec![];
        let fiducials = super::panel_fiducials::Fiducials::of(&s.project.boards[pi]).asked(a.fiducials.as_ref())?;
        let strip_text = super::strip_text::Texts::read(&s.project, pi, a.strip_text.as_ref())?;
        if sep == Sep::VScore && child.thickness() < r.len("vscore_min_thickness") {
            return Err(Error::Refused(format!("`{}` is {:.2} mm thick and {} V-scores boards of {} mm or more: use separation \"mousebite\"", child.name, to_mm(child.thickness()), r.name, to_mm(r.len("vscore_min_thickness")))));
        }
        let gap = match (a.gap, sep) {
            (Some(g), Sep::VScore) if g.0 != 0 => return Err(Error::Refused(format!("V-scored boards touch ({} panels them with no gap): leave `gap` out, or use separation \"mousebite\" for a routed gap", r.name))),
            (Some(g), _) => g.0,
            (None, Sep::VScore) => r.len("vscore_gap"),
            (None, _) => r.len("route_gap"),
        };
        if sep != Sep::VScore && gap < r.len("route_min_gap") {
            return Err(Error::Refused(format!("a {:.2} mm gap is under {}'s {:.2} mm minimum for routed panels: use `gap` \"{}mm\" or more", to_mm(gap), r.name, to_mm(r.len("route_min_gap")), to_mm(r.len("route_min_gap")))));
        }
        let rails = a.rails.as_ref().map_or(Rails { width: None, sides: None }, |x| Rails { width: x.width, sides: x.sides.clone() });
        let [l, rr, b, t] = sides(rails.sides.as_deref().unwrap_or("top_bottom"))?;
        let rw = rails.width.map_or(r.len("rail_width"), |w| w.0);
        if (l || rr || b || t) && rw < r.len("rail_min_width") {
            return Err(Error::Refused(format!("{:.2} mm rails are under {}'s {:.2} mm minimum: use a rail `width` of \"{}mm\" or more", to_mm(rw), r.name, to_mm(r.len("rail_min_width")), to_mm(r.len("rail_width")))));
        }
        let bb = panel::outline_box(child);
        let (w, h) = (bb.width(), bb.height());
        let fg = if sep == Sep::VScore { 0 } else { gap };
        let x0 = if l { rw + fg } else { 0 };
        let y0 = if b { rw + fg } else { 0 };
        let (cols, rows) = (a.cols as i64, a.rows as i64);
        let pw = x0 + cols * w + (cols - 1) * gap + if rr { fg + rw } else { 0 };
        let ph = y0 + rows * h + (rows - 1) * gap + if t { fg + rw } else { 0 };
        let cell = |r: i64, c: i64| rect(x0 + c * (w + gap), y0 + r * (h + gap), x0 + c * (w + gap) + w, y0 + r * (h + gap) + h);
        let ring: Vec<Point> = outline_ring(child).into_iter().map(|p| p - bb.min).collect();
        let mut m = Made::default();
        let outer = rect(0, 0, pw, ph);
        let mut outline = rect_edges(outer);
        let mut cutouts: Vec<Vec<Edge>> = vec![];
        match sep {
            Sep::VScore => {
                let mut xs = vec![];
                if l { xs.push(x0); }
                xs.extend((1..cols).map(|c| x0 + c * w));
                if rr { xs.push(x0 + cols * w); }
                let mut ys = vec![];
                if b { ys.push(y0); }
                ys.extend((1..rows).map(|r| y0 + r * h));
                if t { ys.push(y0 + rows * h); }
                let min_sp = r.len("vscore_min_spacing");
                if w < min_sp || h < min_sp {
                    warnings.push(format!("V-scores closer than {}'s {:.1} mm minimum: the board is {:.2} x {:.2} mm", r.name, to_mm(min_sp), to_mm(w), to_mm(h)));
                }
                for x in &xs {
                    m.items.push(Kind::Track { layer: Layer::VSCORE, a: pt(*x, 0), b: pt(*x, ph), width: mm(0.1) });
                }
                for y in &ys {
                    m.items.push(Kind::Track { layer: Layer::VSCORE, a: pt(0, *y), b: pt(pw, *y), width: mm(0.1) });
                }
                m.vscores = xs.len() + ys.len();
                if !is_rectangle(child) {
                    let joins = [(l, cols > 1, true), (rr, cols > 1, true), (b, rows > 1, false), (t, rows > 1, false)];
                    held_by_scores(&ring, w, h, joins, &child.name)?;
                    // The boards and rails touch along the scores; what the outlines leave between them is routed out.
                    let near = |v: Coord, side: Coord| if v.abs() < SNAP { 0 } else if (v - side).abs() < SNAP { side } else { v };
                    let snapped: Vec<Point> = ring.iter().map(|p| pt(near(p.x, w), near(p.y, h))).collect();
                    let mut subject = rail_contours([l, rr, b, t], rw, pw, ph);
                    for c in (0..rows).flat_map(|r| (0..cols).map(move |c| (r, c))) {
                        subject.push(contour(&snapped.iter().map(|p| *p + cell(c.0, c.1).min).collect::<Vec<_>>()));
                    }
                    (outline, cutouts) = one_piece(&subject)?;
                    warnings.push(format!("`{}` is not a plain rectangle: the notches and corners beside the V-scores are routed out, so tell the fab the panel needs both", child.name));
                }
                // The fab's own marks on the outline layer: each line again, and a "V-CUT" label in a
                // rail where the line ends (never on a board, and never outside the panel, which would
                // change the size the fab reads off the outline).
                if a.vcut_marks.unwrap_or(r.flag("vcut_mark_on_outline")) {
                    let th = r.len("vcut_mark_height");
                    let text = |at: Point, angle: f64| Kind::Text(pcb::Text { layer: Layer::OUTLINE_MARKS, at, text: "V-CUT".into(), height: th, width: None, stroke: th / 8, angle, mirror: false, font: Default::default(), text_box: None, on_baseline: false });
                    let mut unlabelled = 0;
                    // Each label sits on the line's side toward the panel centre, so it stays inside.
                    let tl = coppercraft_gerber::font::strokes("V-CUT", th, false).iter().map(|(a, b)| a.x.max(b.x)).max().unwrap_or(th * 4);
                    let beside = |at: Coord, mid: Coord| if at > mid { at - mm(0.5) - tl } else { at + mm(0.5) };
                    for x in &xs {
                        m.items.push(Kind::Track { layer: Layer::OUTLINE_MARKS, a: pt(*x, 0), b: pt(*x, ph), width: mm(0.1) });
                        match (t, b) {
                            (true, _) => m.items.push(text(pt(beside(*x, pw / 2), ph - rw / 2 - th / 2), 0.0)),
                            (_, true) => m.items.push(text(pt(beside(*x, pw / 2), rw / 2 - th / 2), 0.0)),
                            _ => unlabelled += 1,
                        }
                    }
                    for y in &ys {
                        m.items.push(Kind::Track { layer: Layer::OUTLINE_MARKS, a: pt(0, *y), b: pt(pw, *y), width: mm(0.1) });
                        match (l, rr) {
                            (true, _) => m.items.push(text(pt(rw / 2 + th / 2, beside(*y, ph / 2)), 90.0)),
                            (_, true) => m.items.push(text(pt(pw - rw / 2 + th / 2, beside(*y, ph / 2)), 90.0)),
                            _ => unlabelled += 1,
                        }
                    }
                    m.vcut_labels = xs.len() + ys.len() - unlabelled;
                    if m.vcut_labels == 0 {
                        warnings.push(format!("no rail to hold the \"V-CUT\" labels {} asks for on the outline layer (the V-score lines are there): add rails (`rails.sides`) or write V-CUT in the order notes", r.name));
                    }
                }
            }
            Sep::MouseBite | Sep::Tab => {
                let tw = r.len(if sep == Sep::MouseBite { "mousebite_tab_width" } else { "tab_width" });
                let every = r.len("tab_every");
                let (d, hg) = (r.len("mousebite_hole"), r.len("mousebite_hole_gap"));
                let pitch = d + hg;
                let k = ((tw - d) / pitch + 1).max(1) as usize;
                if sep == Sep::MouseBite && k < r.count("mousebite_min_holes") {
                    warnings.push(format!("{k} mouse-bite holes fit a {:.1} mm tab, under {}'s {} a set", to_mm(tw), r.name, r.count("mousebite_min_holes")));
                }
                let over = mm(0.5);
                let mut subject = rail_contours([l, rr, b, t], rw, pw, ph);
                // Holes just outside the board edge (`out` is the side away from the board), so
                // the drill never cuts into its copper; breaking leaves a serrated edge.
                let bites = |m: &mut Made, along_x: bool, edge: Coord, out: i64, centre: Coord| {
                    if sep != Sep::MouseBite {
                        return;
                    }
                    let edge = edge + out * d / 2;
                    for i in 0..k {
                        let o = centre - (k as i64 - 1) * pitch / 2 + i as i64 * pitch;
                        let at = if along_x { pt(o, edge) } else { pt(edge, o) };
                        m.items.push(npth(at, d, ""));
                        m.bites += 1;
                    }
                };
                // Silkscreen near the board edge (cell-relative), so tabs and their holes slide clear of
                // edge connectors instead of landing on their silk (copper is kept clear by the hole offset).
                let col = coppercraft_gerber::collect(child, &coppercraft_gerber::Options::default());
                let keep: Vec<Rect> = col.silk.iter().flatten().map(|p| {
                    let b = prim_box(p);
                    Rect { min: b.min - bb.min, max: b.max - bb.min }
                }).collect();
                let reach = d + mm(0.5);
                let blocked = |vertical: bool, at: Coord| -> Vec<(Coord, Coord)> {
                    keep.iter().filter_map(|k| {
                        let (c0, c1, a0, a1) = if vertical { (k.min.x, k.max.x, k.min.y, k.max.y) } else { (k.min.y, k.max.y, k.min.x, k.max.x) };
                        (c1 > at - reach && c0 < at + reach).then_some((a0 - mm(0.3), a1 + mm(0.3)))
                    }).collect()
                };
                // Where the tabs go along one side of a copy (cell-relative), the same for every copy:
                // spread out, on the board's edge rather than over a notch, and clear of silkscreen.
                let mut spots = |vertical: bool, far_side: bool, neighbour: bool, name: &str| -> Vec<Coord> {
                    let (len, across) = if vertical { (h, w) } else { (w, h) };
                    let rel = if far_side { across } else { 0 };
                    let mut silk = blocked(vertical, rel);
                    if neighbour {
                        silk.extend(blocked(vertical, across - rel));
                    }
                    let deep = mm(0.2);
                    let on_board = |m: Coord, rel: Coord| {
                        let e = if rel == 0 { deep } else { rel - deep };
                        [m - tw / 2 + mm(0.05), m, m + tw / 2 - mm(0.05)].iter().all(|m| ring_contains(&ring, if vertical { pt(e, *m) } else { pt(*m, e) }))
                    };
                    let meets: Vec<Coord> = (0..=(len - tw).max(0) / mm(0.25)).map(|i| tw / 2 + i * mm(0.25)).filter(|m| on_board(*m, rel) && (!neighbour || on_board(*m, across - rel))).collect();
                    let clear = |m: Coord| silk.iter().all(|(a0, a1)| m + tw / 2 <= *a0 || m - tw / 2 >= *a1);
                    let n = ((len + every - 1) / every).max(1);
                    let mut out: Vec<Coord> = vec![];
                    let mut under_silk = false;
                    for i in 0..n {
                        let want = len * (2 * i + 1) / (2 * n);
                        let nearest = |ok: &dyn Fn(Coord) -> bool| meets.iter().copied().filter(|m| ok(*m) && out.iter().all(|o| (o - m).abs() >= tw * 2)).min_by_key(|m| (m - want).abs());
                        // Exactly the middle of its share when nothing is in the way there.
                        let mid = if clear(want) && on_board(want, rel) && (!neighbour || on_board(want, across - rel)) && out.iter().all(|o| (o - want).abs() >= tw * 2) { Some(want) } else { nearest(&clear) };
                        // Under silkscreen rather than none: a share of the side left without one lets the board twist.
                        let mid = mid.or_else(|| nearest(&|m| (m - want).abs() <= len / (2 * n)).inspect(|_| under_silk = true));
                        out.extend(mid);
                    }
                    if out.is_empty() {
                        warnings.push(format!("no tab on the {name} of the boards: `{}` has no stretch of edge there wide enough for one", child.name));
                    } else if under_silk {
                        warnings.push(format!("a tab on the {name} of each board sits under silkscreen: no spot there is clear of it"));
                    }
                    out
                };
                // Tabs across the gap on the right and top (to the next copy or the rail), and on
                // the left and bottom only to a rail.
                let mut side = |on: bool, vertical: bool, far_side: bool, neighbour: bool, name: &str| if on { spots(vertical, far_side, neighbour, name) } else { vec![] };
                let (right_next, right_rail) = (side(cols > 1, true, true, true, "facing left and right sides"), side(rr, true, true, false, "right side"));
                let (top_next, top_rail) = (side(rows > 1, false, true, true, "facing top and bottom sides"), side(t, false, true, false, "top side"));
                let (left_rail, bottom_rail) = (side(l, true, false, false, "left side"), side(b, false, false, false, "bottom side"));
                for ri in 0..rows {
                    for ci in 0..cols {
                        let c = cell(ri, ci);
                        subject.push(contour(&ring.iter().map(|p| *p + c.min).collect::<Vec<_>>()));
                        let (last_col, last_row) = (ci + 1 == cols, ri + 1 == rows);
                        let none = vec![];
                        for (mids, vertical, edge, far, neighbour) in [
                            (if last_col { &right_rail } else { &right_next }, true, c.max.x, c.max.x + if last_col { fg } else { gap }, !last_col),
                            (if ci == 0 { &left_rail } else { &none }, true, c.min.x, c.min.x - fg, false),
                            (if last_row { &top_rail } else { &top_next }, false, c.max.y, c.max.y + if last_row { fg } else { gap }, !last_row),
                            (if ri == 0 { &bottom_rail } else { &none }, false, c.min.y, c.min.y - fg, false),
                        ] {
                            for mid in mids.iter().map(|m| m + if vertical { c.min.y } else { c.min.x }) {
                                let (e0, e1) = (edge.min(far) - over, edge.max(far) + over);
                                let tab = if vertical { rect(e0, mid - tw / 2, e1, mid + tw / 2) } else { rect(mid - tw / 2, e0, mid + tw / 2, e1) };
                                subject.push(rect_contour(tab));
                                m.tabs += 1;
                                let sign = if far > edge { -1 } else { 1 };
                                bites(&mut m, !vertical, edge, -sign, mid);
                                if neighbour {
                                    bites(&mut m, !vertical, far, sign, mid);
                                }
                            }
                        }
                    }
                }
                (outline, cutouts) = one_piece(&subject)?;
            }
        }
        // Rails: tooling holes and fiducials centred across the rail.
        let horizontal = b || t;
        let rail_sides: Vec<bool> = if horizontal { vec![b, t] } else { vec![l, rr] };
        let span = if horizontal { pw } else { ph };
        let at = |along: Coord, across: Coord, far: bool| {
            let across = if far { (if horizontal { ph } else { pw }) - across } else { across };
            if horizontal { pt(along, across) } else { pt(across, along) }
        };
        let any_rail = l || rr || b || t;
        if (fiducials.is_some() || a.tooling_holes) && !any_rail {
            warnings.push("no rails, so no fiducials or tooling holes: add `rails` for assembly".into());
        }
        if any_rail && a.tooling_holes {
            let e = r.len("tooling_hole_from_end");
            for (i, on) in rail_sides.iter().enumerate() {
                if *on {
                    for x in [e, span - e] {
                        m.items.push(npth(at(x, rw / 2, i == 1), r.len("tooling_hole"), "Tooling"));
                        m.tooling += 1;
                    }
                }
            }
        }
        let mut advice = None;
        let mut dots = vec![];
        if let Some(f) = fiducials.filter(|_| any_rail) {
            let mut layers = vec![Layer::Copper(0)];
            if child.components.iter().any(|c| c.bottom()) {
                layers.push(Layer::Copper(child.stack.copper_count().max(2) as u8 - 1));
            }
            let holes = m.items.iter().filter_map(|k| if let Kind::Pad(p) = k { (p.name == "Tooling").then_some((p.at, p.size.x)) } else { None }).collect();
            let strips = super::panel_fiducials::Strips { panel: outer, width: rw, level: horizontal, there: [rail_sides[0], rail_sides[1]], holes };
            (dots, advice) = super::panel_fiducials::place(&f, &strips, &r, &layers, &mut warnings)?;
        }
        // Panel size against the fab's limits.
        let (wmm, hmm) = (to_mm(pw), to_mm(ph));
        if sep == Sep::VScore {
            let (lo, hi) = (r.len("vscore_min_panel"), r.len("vscore_max_panel"));
            if pw < lo || ph < lo || pw > hi || ph > hi {
                warnings.push(format!("the panel is {wmm:.1} x {hmm:.1} mm, outside {}'s V-score panel limits of {:.0} to {:.0} mm a side: change rows, cols or rails", r.name, to_mm(lo), to_mm(hi)));
            }
        } else if pw.max(ph) > r.len("route_max_side") {
            warnings.push(format!("the panel's longest side is {:.1} mm; {} asks for under {:.0} mm", wmm.max(hmm), r.name, to_mm(r.len("route_max_side"))));
        }

        let child_ref = if child.file.is_empty() { child.name.clone() } else { child.file.clone() };
        let array = EmbeddedBoard { id: s.project.new_id(), child: child_ref, at: pt(x0, y0) - bb.min, rows: a.rows, cols: a.cols, spacing: pt(w + gap, h + gap), rotation: 0.0, mirror: false };
        let origin = Origin { file: AUTO.into(), stream: r.name.clone(), index: 0 };
        let fiducial_count = dots.len();
        let items: Vec<Item> = m.items.drain(..).map(|k| (k, 0)).chain(dots).map(|(kind, index)| Item { id: s.project.new_id(), origin: Some(Origin { index, ..origin.clone() }), net: None, kind }).collect();
        let pb = &mut s.project.boards[pi];
        pb.items.retain(|i| !is_auto(i));
        // The board's stack as it is now; copper added by hand on the panel's bottom stays there.
        let moves = Moves::onto(pb, &child.stack);
        carry(pb, &moves, |b, blocked| super::stackup_apply::refusal(b, moves.count(), blocked))?;
        (pb.stack, pb.stackup) = (child.stack.clone(), child.stackup.clone());
        pb.items.extend(items.into_iter().map(Into::into));
        (pb.outline, pb.cutouts, pb.arrays) = (outline, cutouts, vec![array]);
        let strips = super::strip_text::Strips { bottom: b, top: t, width: rw, panel: outer };
        let texts = strip_text.place(s, pi, &strips, &r.name, &mut warnings)?;
        Ok(json!({"board": pi, "name": s.project.boards[pi].name, "child": child.name, "copies": a.rows * a.cols, "size_mm": [wmm, hmm], "separation": format!("{sep:?}").to_ascii_lowercase(), "gap": gap, "rail_width": if any_rail { rw } else { 0 },
            "vscores": m.vscores, "vcut_labels": m.vcut_labels, "tabs": m.tabs, "mouse_bites": m.bites, "fiducials": fiducial_count, "fiducial_advice": advice, "tooling_holes": m.tooling, "strip_text": texts, "preset": r.name, "warnings": warnings}))
}

cmd!(PCB_PLACE_EMBEDDED, "pcb.place.embedded_board", "Embedded Board Array", "Place an Embedded Board Array on panel `board`: `rows` x `cols` copies (1 to 50 each) of the board `child` (by file or name), the first copy's origin at `at`, `spacing` origin to origin (default: the child's size, copies touching), turned `rotation` degrees. With `id` it edits that array instead, changing only the fields given. The copies follow the child as it changes; the child must have as many copper layers as the panel. pcb.panel.auto lays out a whole panel (rails, fiducials, breakaway) in one step.", edits: true,
    example: json!({"board": 1, "child": "Main", "at": ["5mm", "5mm"], "rows": 2, "cols": 2}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct B { board: usize, id: Option<u64>, child: Option<String>, at: Option<P>, rows: Option<u32>, cols: Option<u32>, spacing: Option<P>, rotation: Option<f64>, #[serde(default)] mirror: bool }
        let a: B = params("pcb.place.embedded_board", v)?;
        if a.mirror {
            return Err(Error::Refused("bottom-side (mirrored) copies are not built yet: leave `mirror` out and place the copies top side up".into()));
        }
        let pb = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {} (the project has {})", a.board, s.project.boards.len())))?;
        let mut arr = match a.id {
            Some(id) => pb.arrays.iter().find(|x| x.id.0 == id).cloned().ok_or_else(|| {
                let ids: Vec<String> = pb.arrays.iter().map(|x| x.id.0.to_string()).collect();
                Error::Refused(format!("`{}` has no embedded board array {id} (it has [{}]): leave `id` out to place a new one", pb.name, ids.join(", ")))
            })?,
            None => EmbeddedBoard { id: Id(0), child: a.child.clone().ok_or_else(|| Error::Refused("give `child`, the board to embed (its file or name)".into()))?, at: Point::ZERO, rows: 1, cols: 1, spacing: Point::ZERO, rotation: 0.0, mirror: false },
        };
        if let Some(c) = a.child { arr.child = c; }
        let ci = child_index(&s.project, &arr.child)?;
        if ci == a.board {
            return Err(Error::Refused("a board cannot embed itself: choose another `child`".into()));
        }
        let child = &s.project.boards[ci];
        if !child.arrays.is_empty() {
            return Err(Error::Refused(format!("`{}` is itself a panel: embed the single board", child.name)));
        }
        panel::check_layers(&s.project.boards[a.board], child).map_err(Error::Refused)?;
        let bb = panel::outline_box(child);
        if a.id.is_none() && a.spacing.is_none() && bb.is_empty() {
            return Err(Error::Refused(format!("board `{}` has no outline (Design > Board Shape first): draw its outline, or give `spacing` between the copies", child.name)));
        }
        if let Some(n) = a.rows && !(1..=50).contains(&n) {
            return Err(Error::Refused(format!("`rows` is a number of copies from 1 to 50, not {n}: give a number from 1 to 50")));
        }
        if let Some(n) = a.cols && !(1..=50).contains(&n) {
            return Err(Error::Refused(format!("`cols` is a number of copies from 1 to 50, not {n}: give a number from 1 to 50")));
        }
        if let Some(p) = a.at { arr.at = p.pt(); }
        if let Some(n) = a.rows { arr.rows = n; }
        if let Some(n) = a.cols { arr.cols = n; }
        if let Some(r) = a.rotation { arr.rotation = r.rem_euclid(360.0); }
        arr.spacing = match a.spacing { Some(p) => p.pt(), None if a.id.is_none() => pt(bb.width(), bb.height()), None => arr.spacing };
        let copies = arr.rows.saturating_mul(arr.cols);
        let board = super::board_mut(s, a.board)?;
        let id = match a.id {
            Some(_) => {
                let id = arr.id;
                *board.arrays.iter_mut().find(|x| x.id == id).expect("found above") = arr;
                id
            }
            None => {
                let id = s.project.new_id();
                arr.id = id;
                super::board_mut(s, a.board)?.arrays.push(arr);
                id
            }
        };
        Ok(json!({"id": id.0, "copies": copies}))
    });

/// Panel checks for design.check: the panel's size against its preset, V-score copper clearance,
/// and copies too close to the panel's routed edges are DRC's job. Empty for a plain board.
pub(crate) fn panel_checks(p: &Project, bi: usize, flat: &Board) -> (Value, Vec<Value>) {
    let Some(b) = p.boards.get(bi).filter(|b| !b.arrays.is_empty()) else { return (Value::Null, vec![]) };
    let r = preset_for(b);
    let mut fails = vec![];
    let bb = panel::outline_box(flat);
    let copies: u32 = b.arrays.iter().map(|a| a.rows * a.cols).sum();
    let scores: Vec<(Point, Point)> = flat.items.iter().filter_map(|i| match &i.kind {
        Kind::Track { layer, a, b, .. } if *layer == Layer::VSCORE => Some((*a, *b)),
        _ => None,
    }).collect();
    if !scores.is_empty() {
        let (lo, hi) = (r.len("vscore_min_panel"), r.len("vscore_max_panel"));
        if bb.width() < lo || bb.height() < lo || bb.width() > hi || bb.height() > hi {
            fails.push(json!(format!("the V-scored panel is {:.1} x {:.1} mm; {} takes {:.0} to {:.0} mm a side", to_mm(bb.width()), to_mm(bb.height()), r.name, to_mm(lo), to_mm(hi))));
        }
        let clear = r.len("vscore_copper_clearance");
        let col = coppercraft_gerber::collect(flat, &coppercraft_gerber::Options::default());
        let mut near = 0;
        let mut first = None;
        for (prim, _) in col.copper.iter().flatten() {
            let pb = prim_box(prim);
            for (a, b) in &scores {
                let d = if a.x == b.x { (pb.min.x - a.x).max(a.x - pb.max.x) } else { (pb.min.y - a.y).max(a.y - pb.max.y) };
                if d < clear {
                    near += 1;
                    first.get_or_insert(pb.centre());
                }
            }
        }
        if let Some(at) = first {
            fails.push(json!(format!("{near} copper shapes are within {:.2} mm of a V-score (the first near ({:.2}, {:.2}) mm): move them in, or use separation \"mousebite\"", to_mm(clear), to_mm(at.x), to_mm(at.y))));
        }
    } else if bb.width().max(bb.height()) > r.len("route_max_side") {
        fails.push(json!(format!("the panel's longest side is {:.1} mm; {} asks for under {:.0} mm", to_mm(bb.width().max(bb.height())), r.name, to_mm(r.len("route_max_side")))));
    }
    fails.extend(super::strip_text::checks(p, bi).into_iter().map(Value::from));
    (json!({"copies": copies, "preset": r.name, "width_mm": to_mm(bb.width()), "height_mm": to_mm(bb.height())}), fails)
}

fn prim_box(p: &coppercraft_gerber::Prim) -> Rect {
    use coppercraft_gerber::{Ap, Prim};
    match p {
        Prim::Flash(at, ap) => {
            let (w, h) = match ap {
                Ap::C(d) => (*d, *d),
                Ap::R(w, h) | Ap::O(w, h) | Ap::RoundRect(w, h, _) => (*w, *h),
            };
            rect(at.x - w / 2, at.y - h / 2, at.x + w / 2, at.y + h / 2)
        }
        Prim::Draw(a, b, w) => rect(a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y)).inflate(w / 2),
        Prim::Arc(a, w) => a.bbox().inflate(w / 2),
        Prim::Region(poly) => poly.bbox(),
    }
}

#[cfg(test)]
mod tests {
    use super::{Edge, Kind, Point, mm, outline_ring, pt, ring_contains};
    use crate::Session;
    use serde_json::json;

    #[test]
    fn every_preset_has_every_number_with_a_source() {
        for (name, text) in super::PRESETS {
        let r = super::preset(name).unwrap();
        let site = format!("https://{}", if *name == "PCBWay" { "www.pcbway.com/" } else { "jlcpcb.com/" });
        for k in ["rail_width", "rail_min_width", "tooling_hole", "tooling_hole_from_end", "fiducial", "fiducial_mask", "fiducial_inset", "fiducial_from_end", "vscore_gap", "vscore_copper_clearance", "vscore_min_panel", "vscore_max_panel", "vscore_min_thickness", "vscore_min_spacing", "route_gap", "route_min_gap", "mousebite_hole", "mousebite_hole_gap", "mousebite_tab_width", "tab_width", "tab_every", "route_max_side"] {
            r.len(k);
        }
        r.count("mousebite_min_holes");
        for k in ["vcut_mark_height"] {
            r.len(k);
        }
        for l in text.lines().skip(1) {
            let v: serde_json::Value = serde_json::from_str(l).unwrap();
            let src = v["source"].as_str().unwrap();
            assert!(src == "coppercraft" || src.starts_with(&site), "{l}");
            assert!(!v["says"].as_str().unwrap().is_empty());
        }
        }
    }

    /// Altium's way: the panel is its own document embedding the board, laid out by preset, and
    /// laid out again without losing what was added by hand.
    #[test]
    fn a_panel_document_embeds_the_board_and_regenerates() {
        let mut s = led();
        let n = s.project.boards[0].components.len();
        let r = s.run("pcb.panel.new", json!({"board": 0, "auto": false})).unwrap();
        let pi = r["board"].as_u64().unwrap() as usize;
        assert_eq!(s.project.boards[pi].arrays.len(), 1);
        assert!(s.project.boards[pi].outline.is_empty());
        let r = s.run("pcb.panel.auto", json!({"board": pi, "rows": 2, "cols": 2, "preset": "pcbway"})).unwrap();
        assert_eq!((r["copies"].as_u64(), r["preset"].as_str()), (Some(4), Some("PCBWay")), "{r}");
        // A hand-placed text stays when the panel is laid out again; the old rails' holes do not pile up.
        s.run("pcb.place.text", json!({"board": pi, "text": "LOT", "at": ["3mm", "3mm"], "layer": "Top Overlay"})).unwrap();
        let holes = |s: &Session| s.project.boards[pi].items.iter().filter(|i| matches!(&i.kind, coppercraft_model::pcb::Kind::Pad(p) if p.name == "Tooling")).count();
        let before = holes(&s);
        let r = s.run("pcb.panel.auto", json!({"board": pi, "rows": 2, "cols": 3, "preset": "pcbway"})).unwrap();
        assert_eq!(r["copies"], 6);
        assert_eq!(holes(&s), before);
        assert!(s.project.boards[pi].items.iter().any(|i| matches!(&i.kind, coppercraft_model::pcb::Kind::Text(t) if t.text == "LOT")));
        // Edit the array by id: one row, moved.
        let id = s.project.boards[pi].arrays[0].id.0;
        s.run("pcb.place.embedded_board", json!({"board": pi, "id": id, "rows": 1})).unwrap();
        assert_eq!(coppercraft_model::panel::flatten(&s.project, pi).unwrap().components.len(), 3 * n);
        let e = s.run("pcb.place.embedded_board", json!({"board": pi, "id": 999999})).unwrap_err().to_string();
        assert!(e.contains("leave `id` out"), "{e}");
        // The copies are drawn from the board: a part added to it shows up on every copy.
        s.run("pcb.place.embedded_board", json!({"board": pi, "id": id, "rows": 2})).unwrap();
        let des = s.project.boards[0].components[0].designator.clone();
        let mut c = s.project.boards[0].components[0].clone();
        c.designator = "X9".into();
        c.id = s.project.new_id();
        s.project.boards[0].components.push(c);
        let flat = coppercraft_model::panel::flatten(&s.project, pi).unwrap();
        assert_eq!(flat.components.len(), 6 * (n + 1));
        assert!(flat.components.iter().any(|c| c.designator == format!("{des}_6")));
        // Saved as its own .ccpcb in the project, and Gerbers come from the flattened panel.
        let dir = std::env::temp_dir().join(format!("coppercraft-paneldoc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        s.run("project.save", json!({"path": dir.join("p.ccprj")})).unwrap();
        let name = s.project.boards[pi].name.clone();
        let doc = std::fs::read_to_string(dir.join(format!("{name}.ccpcb"))).unwrap();
        assert!(doc.contains(&format!("\"child\":\"{}", s.project.boards[0].file)) || doc.contains(&s.project.boards[0].name), "{doc}");
        assert!(std::fs::read_to_string(dir.join("p.ccprj")).unwrap().contains(&format!("{name}.ccpcb")));
        let g = s.run("export.gerbers", json!({"board": pi, "dir": dir.join("g")})).unwrap();
        let top = g["files"].as_array().unwrap().iter().map(|f| f.as_str().unwrap()).find(|f| f.contains("F_Cu") || f.contains("Top")).unwrap_or_else(|| panic!("{g}"));
        let t = std::fs::read_to_string(dir.join("g").join(top)).unwrap();
        assert!(t.contains("_6"), "copy nets in the Gerber's netlist attributes");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn led() -> Session {
        let mut s = crate::session();
        s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
        s
    }

    #[test]
    fn a_mousebite_panel_flattens_for_outputs_and_checks() {
        let mut s = led();
        let n = s.project.boards[0].components.len();
        let r = s.run("pcb.panel.new", json!({"board": 0, "rows": 2, "cols": 3})).unwrap();
        assert_eq!(r["copies"], 6, "{r}");
        assert!(r["mouse_bites"].as_u64().unwrap() >= 5 * 4, "{r}");
        assert_eq!(r["fiducials"], 3);
        assert_eq!(r["tooling_holes"], 4);
        let pi = r["board"].as_u64().unwrap() as usize;
        let flat = coppercraft_model::panel::flatten(&s.project, pi).unwrap();
        assert_eq!(flat.components.len(), 6 * n);
        assert!(!flat.cutouts.is_empty());
        // The panel saves and opens with its array.
        let dir = std::env::temp_dir().join(format!("coppercraft-panel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        s.run("project.save", json!({"path": dir.join("p.ccprj")})).unwrap();
        let mut t = crate::session();
        t.run("project.open", json!({"path": dir.join("p.ccprj")})).unwrap();
        assert_eq!(t.project.boards[pi].arrays.len(), 1);
        // Outputs: the PnP has one row per placed part per copy; the BOM counts them all.
        let out = t.run("outjob.run", json!({"board": pi, "dir": "out"})).unwrap();
        let pnp = std::fs::read_dir(dir.join("out")).unwrap().flatten().flat_map(|d| walk(&d.path())).find(|p| p.to_string_lossy().ends_with("PnP.csv")).unwrap_or_else(|| panic!("{out}"));
        let text = std::fs::read_to_string(pnp).unwrap();
        // A part row starts with its copy's designator (`R1_3`, quoted or not), whatever the columns.
        let row = |l: &str| l.trim_start_matches('"').split(['"', ',']).next().is_some_and(|d| d.rsplit_once('_').is_some_and(|(a, k)| !a.is_empty() && k.parse::<u32>().is_ok()));
        assert_eq!(text.lines().filter(|l| row(l)).count(), 6 * (n - 1), "all but the logo: {text}");
        assert!(text.contains("_6"));
        let drc = t.run("pcb.drc", json!({"board": pi})).unwrap();
        assert!(drc["count"].is_u64());
        let check = t.run("design.check", json!({"board": pi})).unwrap();
        assert_eq!(check["panel"]["copies"], 6, "{check}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A new panel is called after its board and number of copies; a typed name is kept, a taken
    /// default gets -2, and laying a panel out again never renames it or its file.
    #[test]
    fn a_new_panel_is_named_after_its_board_and_copies() {
        let mut s = rect_board();
        let mut new = |p: serde_json::Value| s.run("pcb.panel.new", p).unwrap()["name"].as_str().unwrap().to_string();
        assert_eq!(new(json!({"board": 0, "rows": 3, "cols": 4})), "R-x12");
        assert_eq!(new(json!({"board": 0, "rows": 2, "cols": 6})), "R-x12-2");
        assert_eq!(new(json!({"board": 0, "rows": 2, "cols": 2, "name": " "})), "R-x4");
        assert_eq!(new(json!({"board": 0, "auto": false})), "R-x1");
        assert_eq!(new(json!({"board": 0, "cols": 2, "name": "Mine"})), "Mine");
        let e = s.run("pcb.panel.new", json!({"board": 0, "cols": 2, "name": "mine"})).unwrap_err().to_string();
        assert!(e.contains("another `name`"), "{e}");
        // A panel from an older version keeps its name too.
        s.run("pcb.panel.new", json!({"board": 0, "cols": 2, "name": "R Panel"})).unwrap();
        for (b, name) in [(1, "R-x12"), (6, "R Panel")] {
            s.run("pcb.panel.auto", json!({"board": b, "rows": 1, "cols": 2})).unwrap();
            assert_eq!((s.project.boards[b].name.as_str(), s.project.boards[b].file.as_str()), (name, format!("{name}.ccpcb").as_str()));
        }
    }

    fn walk(p: &std::path::Path) -> Vec<std::path::PathBuf> {
        if p.is_dir() { std::fs::read_dir(p).unwrap().flatten().flat_map(|d| walk(&d.path())).collect() } else { vec![p.to_path_buf()] }
    }

    /// A 100 x 60 mm card like a PCI Express one: a connector tongue along part of the bottom, a notch in the left side.
    fn card() -> Session {
        let mut s = rect_board();
        let pts = [(0, 10), (20, 10), (20, 0), (70, 0), (70, 10), (100, 10), (100, 60), (0, 60), (0, 40), (8, 40), (8, 30), (0, 30)].map(|(x, y)| pt(mm(x as f64), mm(y as f64)));
        s.project.boards[0].outline = (0..pts.len()).map(|i| Edge::Line { a: pts[i], b: pts[(i + 1) % pts.len()] }).collect();
        s.project.boards[0].components.clear();
        s.project.boards[0].items.clear();
        s
    }

    #[test]
    fn a_board_with_notches_panels_with_tabs_on_its_edge() {
        let mut s = card();
        let r = s.run("pcb.panel.new", json!({"board": 0, "rows": 2, "cols": 20, "rails": {"sides": "all"}})).unwrap();
        // Every tab meets the board, so there is nothing to say, however many copies there are.
        assert_eq!(r["warnings"].as_array().unwrap().iter().filter(|w| w.as_str().unwrap().contains("tab")).count(), 0, "{r:#}");
        let b = &s.project.boards[1];
        let ring = outline_ring(&s.project.boards[0]);
        // The bottom rail's holes for the first copy are all under the tongue.
        let first = b.arrays[0].at;
        let below: Vec<Point> = b.items.iter().filter_map(|i| match &i.kind { Kind::Pad(p) if p.name.is_empty() && p.at.y < first.y && p.at.x < first.x + mm(100.0) && p.at.x > first.x => Some(p.at - first), _ => None }).collect();
        assert!(!below.is_empty() && below.iter().all(|p| ring_contains(&ring, pt(p.x, mm(1.0)))), "{below:?}");
    }

    #[test]
    fn a_board_with_notches_v_scores_with_the_notches_routed_out() {
        let mut s = card();
        let r = s.run("pcb.panel.new", json!({"board": 0, "rows": 1, "cols": 2, "separation": "vscore"})).unwrap();
        assert_eq!(r["vscores"], 3);
        let b = &s.project.boards[1];
        // Between the bottom rail and the boards: left of the first tongue, between the two, right of the second (the
        // first and last open to the panel's sides). The second copy's notch is closed by the first copy.
        assert_eq!(b.cutouts.len(), 2, "{:#?}", b.cutouts);
        assert!(r["warnings"][0].as_str().unwrap().contains("routed out"), "{r:#}");
    }

    #[test]
    fn a_panel_of_one_board_gets_its_rails() {
        for sep in ["mousebite", "vscore"] {
            let mut s = rect_board();
            let r = s.run("pcb.panel.new", json!({"board": 0, "rows": 1, "cols": 1, "separation": sep})).unwrap();
            assert_eq!((r["copies"].as_u64(), r["tooling_holes"].as_u64()), (Some(1), Some(4)), "{r:#}");
            assert!(r["name"].as_str().unwrap().ends_with("-x1"));
        }
    }

    #[test]
    fn panelize_refuses_with_the_fix() {
        let mut s = led();
        let e = s.run("pcb.panel.new", json!({"board": 0, "rows": 0, "cols": 1})).unwrap_err().to_string();
        assert!(e.contains("1 to 50 rows"), "{e}");
        let e = s.run("pcb.panel.new", json!({"board": 0, "cols": 2, "gap": "0.5mm"})).unwrap_err().to_string();
        assert!(e.contains("1.2"), "{e}");
        // A twelve-sided board: only short stretches reach its sides.
        let corner = |i: usize| pt((mm(20.0) as f64 * (i as f64 * 30.0).to_radians().cos()) as i64, (mm(20.0) as f64 * (i as f64 * 30.0).to_radians().sin()) as i64);
        let round = (0..12).map(|i| Edge::Line { a: corner(i), b: corner((i + 1) % 12) }).collect();
        let square = std::mem::replace(&mut s.project.boards[0].outline, round);
        let e = s.run("pcb.panel.new", json!({"board": 0, "cols": 2, "separation": "vscore"})).unwrap_err().to_string();
        s.project.boards[0].outline = square;
        assert!(e.contains("cannot hold") && e.contains("\"mousebite\""), "{e}");
        let mut r = rect_board();
        let e = r.run("pcb.panel.new", json!({"board": 0, "cols": 2, "separation": "vscore", "gap": "2mm"})).unwrap_err().to_string();
        assert!(e.contains("leave `gap` out"), "{e}");
        let e = s.run("pcb.panel.new", json!({"board": 0, "cols": 2, "separation": "laser"})).unwrap_err().to_string();
        assert!(e.contains("\"vscore\""), "{e}");
    }

    /// A 30 x 20 mm rectangular board with a track 0.2 mm in from its bottom edge.
    /// An array is one object to the edit commands: whole, exact and undoable.
    #[test]
    fn the_edit_commands_take_an_array_as_one_object() {
        use coppercraft_model::panel::{array_box, outlines};
        let mut s = rect_board();
        let p = s.run("pcb.panel.new", json!({"board": 0, "rows": 2, "cols": 3, "separation": "tab"})).unwrap()["board"].as_u64().unwrap() as usize;
        let start = s.project.boards[p].clone();
        let a0 = start.arrays[0].clone();
        let item = json!({"in": "board", "board": p, "id": a0.id.0});
        let now = |s: &Session| s.project.boards[p].arrays[0].clone();
        let sorted = |s: &Session, a: &_| {
            let mut v: Vec<Vec<_>> = outlines(&s.project, a).into_iter().map(|r| { let mut r: Vec<_> = r.into_iter().map(|q| (q.x, q.y)).collect(); r.sort_unstable(); r.dedup(); r }).collect();
            v.sort();
            v
        };
        // Picked by a point on any copy, but not in the gap between two; a hole of the rail wins.
        let copy = |i: usize| outlines(&s.project, &a0)[i].iter().copied().collect::<coppercraft_model::geom::Rect>();
        let (mid, gap) = (copy(4).centre(), (copy(0).max.x + copy(1).min.x) / 2);
        assert_eq!(s.run("edit.change", json!({"board": p, "at": [mid.x, mid.y]})).unwrap()["item"], item);
        let other = s.run("edit.change", json!({"board": p, "at": [gap, mid.y], "tolerance": 0}));
        assert!(other.is_err() || other.unwrap()["item"] != item);
        // Moved with all its copies; the rest of the panel stays.
        s.run("edit.move", json!({"items": [item], "dx": "2mm", "dy": "-1mm"})).unwrap();
        assert_eq!(now(&s).at, a0.at + super::pt(2_000_000, -1_000_000));
        assert_eq!((&s.project.boards[p].items, &s.project.boards[p].outline), (&start.items, &start.outline));
        s.run("edit.undo", json!({})).unwrap();
        assert_eq!(s.project.boards[p].arrays, start.arrays);
        // A quarter turn turns every copy about one point; four are where it began.
        let c = array_box(&s.project, &a0).centre();
        s.run("edit.rotate", json!({"items": [item], "about": [c.x, c.y]})).unwrap();
        let turned = now(&s);
        assert_eq!((turned.rows, turned.cols, turned.rotation, turned.spacing.x), (3, 2, 90.0, a0.spacing.y));
        let mut want: Vec<Vec<_>> = outlines(&s.project, &a0).into_iter().map(|r| { let mut r: Vec<_> = r.into_iter().map(|q| { let q = (q - c).rotated(90.0) + c; (q.x, q.y) }).collect(); r.sort_unstable(); r.dedup(); r }).collect();
        want.sort();
        assert_eq!(sorted(&s, &turned), want);
        s.run("edit.undo", json!({})).unwrap();
        for _ in 0..4 {
            s.run("edit.rotate", json!({"items": [item]})).unwrap();
        }
        assert_eq!(now(&s), a0);
        // Refused with what to do, and nothing changes.
        for (command, params, says) in [("edit.rotate", json!({"items": [item], "angle": 30}), "90, 180 or 270"), ("edit.mirror", json!({"items": [item], "axis": "x"}), "edit.rotate"), ("edit.copy", json!({"items": [item]}), "pcb.place.embedded_board")] {
            let e = s.run(command, params).unwrap_err().to_string();
            assert!(e.contains(says), "{e}");
            assert_eq!(now(&s), a0);
        }
        s.run("pcb.place.embedded_board", json!({"board": p, "id": a0.id.0, "rows": 1, "cols": 1})).unwrap();
        s.run("edit.rotate", json!({"items": [item], "angle": 30})).unwrap();
        assert_eq!(now(&s).rotation, 30.0);
        assert_eq!(s.run("edit.delete", json!({"items": [item]})).unwrap()["deleted"], 1);
        assert!(s.project.boards[p].arrays.is_empty());
        assert_eq!(s.project.boards[p].items, start.items);
        s.run("edit.undo", json!({})).unwrap();
        assert_eq!(s.project.boards[p].arrays.len(), 1);
    }

    fn rect_board() -> Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "R"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["5mm", "0.3mm"], ["10mm", "0.3mm"]], "width": "0.2mm", "net": "A"})).unwrap();
        s
    }

    /// Silkscreen along a whole side costs no tab: the board would twist on the ones left.
    #[test]
    fn a_side_covered_in_silkscreen_keeps_all_its_tabs() {
        let mut s = rect_board();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["100mm", "20mm"]})).unwrap();
        s.run("pcb.place.fill", json!({"board": 0, "layer": "top_silk", "a": ["0mm", "19.4mm"], "b": ["100mm", "19.6mm"]})).unwrap();
        let r = s.run("pcb.panel.new", json!({"board": 0, "rows": 1, "cols": 1})).unwrap();
        assert_eq!(r["tabs"], 4, "{r}");
        assert!(r["warnings"].to_string().contains("top side of each board sits under silkscreen"), "{r}");
    }

    #[test]
    fn a_vscore_panel_scores_every_boundary() {
        let mut s = rect_board();
        let r = s.run("pcb.panel.new", json!({"board": 0, "rows": 2, "cols": 2, "separation": "vscore"})).unwrap();
        // One line between the columns and one between the rows, plus one at each rail.
        assert_eq!(r["vscores"], 1 + 1 + 2, "{r}");
        assert_eq!(r["size_mm"], json!([60.0, 50.0]), "{r}");
        // 60 x 50 mm is under JLCPCB's 70 mm minimum V-score panel.
        assert!(r["warnings"].to_string().contains("70"), "{r}");
        let pi = r["board"].as_u64().unwrap() as usize;
        let c = s.run("design.check", json!({"board": pi})).unwrap();
        let panel = c["checks"].as_array().unwrap().iter().find(|x| x["name"] == "panel").unwrap().to_string();
        assert!(panel.contains("of a V-score"), "{panel}");
        assert!(panel.contains("70 to 475"), "{panel}");
        // JLCPCB's marks: every line on the outline layer too, labelled V-CUT in the rails where a
        // rail meets it (the two vertical lines; top_bottom rails do not meet the horizontal ones).
        assert_eq!(r["vcut_labels"], 1, "{r}");
        let gerbers = s.run("export.gerbers", json!({"board": pi, "dir": std::env::temp_dir().join(format!("coppercraft-vcut-{}", std::process::id()))})).unwrap();
        let dir = std::path::PathBuf::from(gerbers["dir"].as_str().unwrap());
        let edge = std::fs::read_to_string(dir.join(gerbers["files"].as_array().unwrap().iter().map(|f| f.as_str().unwrap()).find(|f| f.contains("Edge_Cuts")).unwrap())).unwrap();
        let score = gerbers["files"].as_array().unwrap().iter().any(|f| f.as_str().unwrap().contains("V_Score"));
        assert!(score, "{gerbers}");
        // The outline Gerber holds the 4-sided profile plus 4 lines and the label's strokes.
        assert!(edge.matches("D01*").count() > 4 + 4 + 5, "{edge}");
        let _ = std::fs::remove_dir_all(&dir);
        let r = s.run("pcb.panel.new", json!({"board": 0, "rows": 2, "cols": 2, "separation": "vscore", "vcut_marks": false, "name": "Plain"})).unwrap();
        assert_eq!(r["vcut_labels"], 0, "{r}");
    }

    /// A 2-layer panel whose board has since grown to 4 layers: tracks T, IN1 and B on its top,
    /// first inner and bottom layers, and one laid by hand on the panel's own bottom.
    fn outgrown() -> (Session, usize) {
        let mut s = rect_board();
        let line = |b: usize, layer: usize, y: &str, net: &str| json!({"board": b, "layer": layer, "points": [["5mm", y], ["10mm", y]], "width": "0.2mm", "net": net});
        s.run("pcb.place.line", line(0, 1, "5mm", "B")).unwrap();
        let pi = s.run("pcb.panel.new", json!({"board": 0, "cols": 2})).unwrap()["board"].as_u64().unwrap() as usize;
        s.run("pcb.place.line", line(pi, 1, "2mm", "HAND")).unwrap();
        s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
        s.run("pcb.place.line", line(0, 1, "8mm", "IN1")).unwrap();
        (s, pi)
    }

    /// Copper layers are numbered from the top, so a 4-layer board in a 2-layer panel would plot
    /// its first inner layer as the panel's bottom and lose the real bottom.
    #[test]
    fn a_panel_with_another_layer_count_is_refused_by_every_output() {
        let (mut s, pi) = outgrown();
        let dir = std::env::temp_dir().join(format!("coppercraft-panel-layers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (id, more) in [
            ("export.gerbers", json!({"dir": dir})),
            ("export.nc_drill", json!({"dir": dir})),
            ("export.pick_and_place", json!({"dir": dir})),
            ("export.pdf.fab_drawing", json!({"path": dir.join("fab.pdf")})),
            ("export.pdf.assembly", json!({"path": dir.join("asm.pdf")})),
            ("outjob.run", json!({"dir": dir})),
            ("reports.test_point_report", json!({"dir": dir})),
            ("export.ipc2581", json!({"path": dir})),
            ("export.step", json!({"path": dir})),
            ("reports.bill_of_materials", json!({})),
            ("reports.pick_place", json!({})),
            ("pcb.drc", json!({})),
            ("design.check", json!({})),
        ] {
            let mut v = more;
            v["board"] = json!(pi);
            let e = s.run(id, v).map_or_else(|e| e.to_string(), |r| panic!("{id} ran: {r}"));
            for want in ["`R` has 4 copper layers", "`R-x2` has 2", "pcb.panel.auto", "pcb.stackup"] {
                assert!(e.contains(want), "{id}: no `{want}` in: {e}");
            }
        }
        assert!(!dir.exists() || std::fs::read_dir(&dir).unwrap().next().is_none(), "a refused output wrote files");
    }

    #[test]
    fn placing_a_board_with_another_layer_count_is_refused() {
        let (mut s, pi) = outgrown();
        let before = s.project.boards[pi].arrays.clone();
        let e = s.run("pcb.place.embedded_board", json!({"board": pi, "child": "R"})).unwrap_err().to_string();
        assert!(e.contains("`R` has 4 copper layers") && e.contains("`R-x2` has 2"), "{e}");
        assert_eq!(s.project.boards[pi].arrays, before);
        // Giving the panel the layers by hand is the other way out.
        s.run("pcb.stackup", json!({"board": pi, "layers": 4})).unwrap();
        s.run("pcb.place.embedded_board", json!({"board": pi, "child": "R"})).unwrap();
    }

    #[test]
    fn auto_panel_takes_the_boards_stack_again() {
        use coppercraft_model::pcb::{Kind, Layer};
        let (mut s, pi) = outgrown();
        s.run("pcb.panel.auto", json!({"board": pi, "cols": 2})).unwrap();
        assert_eq!(s.project.boards[pi].stack, s.project.boards[0].stack);
        let flat = coppercraft_model::panel::flatten(&s.project, pi).unwrap();
        let on = |net: &str| flat.items.iter().find_map(|i| match i.kind {
            Kind::Track { layer, .. } if i.net.and_then(|n| flat.net_name(n)) == Some(net) => Some(layer),
            _ => None,
        });
        // The track laid by hand on the panel's bottom is still on its bottom.
        assert_eq!([on("A_2"), on("IN1_2"), on("B_2"), on("HAND")], [0, 1, 3, 3].map(|n| Some(Layer::Copper(n))));
        let col = coppercraft_gerber::collect(&flat, &coppercraft_gerber::Options::default());
        assert_eq!(col.copper.len(), 4);
        s.run("pcb.drc", json!({"board": pi})).unwrap();
        // Back to 2 layers with hand-laid copper on an inner layer: refused, not moved elsewhere.
        s.run("pcb.place.line", json!({"board": pi, "layer": 2, "points": [["5mm", "3mm"], ["10mm", "3mm"]], "width": "0.2mm"})).unwrap();
        let inner: Vec<_> = s.project.boards[0].items.iter().filter(|i| matches!(i.kind, Kind::Track { layer: Layer::Copper(1), .. })).map(|i| i.id).collect();
        s.project.boards[0].items.retain(|i| !inner.contains(&i.id));
        s.run("pcb.stackup", json!({"board": 0, "layers": 2})).unwrap();
        let e = s.run("pcb.panel.auto", json!({"board": pi, "cols": 2})).unwrap_err().to_string();
        assert!(e.contains("a 2-layer board does not have that layer"), "{e}");
        assert_eq!(s.project.boards[pi].stack.copper_count(), 4);
    }

    /// Two boards with different mask and paste rules in one panel: each copy's pads keep their own
    /// board's openings, a pad's own expansion still wins, and the rails follow the panel's rules.
    #[test]
    fn copies_keep_their_boards_mask_and_paste_expansion() {
        use coppercraft_model::geom::{BoardPlacement, Point, mm, pt};
        use coppercraft_model::pcb::{Board, Component, Expansion, Footprint, Item, Kind, Layer, Pad, PadShape, Rule, RuleKind};
        let pad = |id: u64, dia: f64, expansion: Expansion| Item {
            id: coppercraft_model::Id(id),
            origin: None,
            net: None,
            kind: Kind::Pad(Pad { name: "1".into(), at: pt(mm(10.0), mm(10.0)), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Round, size: pt(mm(dia), mm(dia)), bottom: None, mid: None, expansion, hole: None, net: None }),
        };
        let rules = |b: &mut Board, mask: &str, paste: &str| {
            for (kind, v) in [(RuleKind::SolderMaskExpansion, mask), (RuleKind::PasteMaskExpansion, paste)] {
                b.rules.retain(|r| r.kind() != kind);
                let mut r = Rule::new(kind, "expansion", 1);
                r.set("EXPANSION", v);
                b.rules.push(r);
            }
        };
        let mut s = rect_board();
        s.run("pcb.board.add", json!({"name": "S"})).unwrap();
        s.run("pcb.outline.rect", json!({"board": 1, "a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        let r = &mut s.project.boards[0];
        rules(r, "0.1mm", "-0.1mm");
        r.items.push(pad(9001, 1.0, Expansion::default()).into());
        r.items.push(pad(9002, 3.0, Expansion { mask: Some(mm(0.01)), paste: None, tented: Default::default() }).into());
        let b = &mut s.project.boards[1];
        rules(b, "0.2mm", "-0.2mm");
        let footprint = Footprint { name: "P".into(), items: vec![pad(9003, 2.2, Expansion::default())], ..Default::default() };
        let placement = BoardPlacement { at: Point::ZERO, rotation: 0.0, mirror: false };
        b.components.push(Component { part: Default::default(), id: coppercraft_model::Id(9004), origin: None, designator: "U1".into(), placement, footprint, params: vec![], unique_id: "u".into(), locked: false }.into());
        let pi = s.run("pcb.panel.new", json!({"board": 0, "cols": 2})).unwrap()["board"].as_u64().unwrap() as usize;
        s.run("pcb.place.embedded_board", json!({"board": pi, "child": "S", "at": ["100mm", 0]})).unwrap();
        let p = &mut s.project.boards[pi];
        rules(p, "0.35mm", "-0.3mm");
        p.items.push(pad(9005, 5.0, Expansion::default()).into());
        let fiducial = p.items.iter().find_map(|i| match &i.kind {
            Kind::Pad(p) if p.name == "Fiducial" => Some(p.size.x + 2 * p.expansion.mask.unwrap()),
            _ => None,
        });
        let panel_rules = p.rules.clone();

        let flat = coppercraft_model::panel::flatten(&s.project, pi).unwrap();
        assert_eq!(flat.rules, panel_rules);
        let dir = std::env::temp_dir().join(format!("coppercraft-panel-mask-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = s.run("export.gerbers", json!({"board": pi, "dir": dir})).unwrap();
        let circles = |layer: &str| {
            let f = g["files"].as_array().unwrap().iter().map(|f| f.as_str().unwrap()).find(|f| f.contains(layer)).unwrap_or_else(|| panic!("{g}"));
            let t = std::fs::read_to_string(dir.join(f)).unwrap();
            let mut v: Vec<i64> = t.lines().filter(|l| l.starts_with("%ADD")).filter_map(|l| l.split_once("C,")?.1.trim_end_matches("*%").parse::<f64>().ok()).map(mm).collect();
            v.sort();
            v
        };
        // The 1 mm pad and the 3 mm pad with its own mask are on R, the 2.2 mm one on S's part, the
        // 5 mm one on the panel itself, whose 0.6 mm mouse bites and 2 mm tooling holes
        // open by its rule too.
        let mut want: Vec<i64> = [1.2, 3.02, 2.6, 5.7, 1.3, 2.7].map(mm).into();
        want.push(fiducial.unwrap());
        want.sort();
        assert_eq!(circles("F_Mask"), want);
        assert_eq!(circles("F_Paste"), [0.8, 1.8, 2.8, 4.4].map(mm));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A 2 x 3 panel of the LED board, and the folder to write to.
    fn six(name: &str) -> (Session, usize, std::path::PathBuf) {
        let mut s = led();
        let pi = s.run("pcb.panel.new", json!({"board": 0, "rows": 2, "cols": 3})).unwrap()["board"].as_u64().unwrap() as usize;
        let dir = std::env::temp_dir().join(format!("coppercraft-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        (s, pi, dir)
    }

    #[test]
    fn ipc2581_and_step_cover_every_copy() {
        let (mut s, pi, dir) = six("panel-ipc");
        let read = |r: serde_json::Value| std::fs::read_to_string(r["path"].as_str().unwrap()).unwrap();
        let one = read(s.run("export.ipc2581", json!({"board": 0, "path": dir.join("one.xml")})).unwrap());
        let x = read(s.run("export.ipc2581", json!({"board": pi, "path": dir.join("panel.xml")})).unwrap());
        let step = read(s.run("export.step", json!({"board": pi, "path": dir.join("panel.step")})).unwrap());
        let b = &s.project.boards[0];
        // Drills: six boards' and the panel's own tooling holes and mouse bites.
        let drills = |b: &coppercraft_model::pcb::Board| coppercraft_gerber::collect(b, &Default::default()).drills.len();
        let own = drills(&s.project.boards[pi]);
        assert!(own > 0);
        assert_eq!((one.matches("<Hole ").count(), x.matches("<Hole ").count()), (drills(b), 6 * drills(b) + own));
        assert_eq!(x.matches("<Component ").count(), 6 * b.components.len());
        for k in 1..=6 {
            // Copper: every copy has as much on each net as the board.
            for n in &b.nets {
                let sets = one.matches(&format!("<Set net=\"{}\"", n.name)).count();
                assert_eq!(x.matches(&format!("<Set net=\"{}_{k}\"", n.name)).count(), sets, "{}_{k}", n.name);
                assert!(sets > 0, "{} has no copper", n.name);
            }
            for c in &b.components {
                assert!(x.contains(&format!("\"{}_{k}\"", c.designator)), "IPC-2581 has no {}_{k}", c.designator);
                // A printed logo has no pads and no body.
                let solid = c.footprint.items.iter().any(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Pad(_)));
                assert_eq!(step.contains(&format!("'{}_{k}'", c.designator)), solid, "{}_{k} in STEP", c.designator);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The part reports count every copy, as the export set's BOM and pick and place do.
    #[test]
    fn reports_on_a_panel_list_every_copy() {
        let (mut s, pi, _) = six("panel-reports");
        // The logo is printed: neither bought nor placed.
        let n = s.project.boards[0].components.len() - 1;
        let r = s.run("reports.pick_place", json!({"board": pi})).unwrap();
        assert_eq!(r["rows"].as_array().unwrap().len(), 6 * n, "{r}");
        let quantity = |s: &mut Session, b: usize| -> u64 {
            let r = s.run("reports.bill_of_materials", json!({"board": b, "columns": ["Designator", "Quantity"]})).unwrap();
            r["rows"].as_array().unwrap().iter().map(|r| r[1].as_u64().or_else(|| r[1].as_str()?.parse().ok()).unwrap()).sum()
        };
        assert_eq!((quantity(&mut s, 0), quantity(&mut s, pi)), (n as u64, 6 * n as u64));
        for id in ["reports.pick_place", "reports.bill_of_materials"] {
            assert!(s.run(id, json!({"board": 7})).unwrap_err().to_string().contains("there is no board 7"));
        }
    }

    #[test]
    fn a_kicad_export_says_a_panels_boards_are_left_out() {
        let (mut s, pi, dir) = six("panel-kicad");
        let w = s.run("export.kicad", json!({"dir": dir})).unwrap()["warnings"].clone();
        let name = &s.project.boards[pi].name;
        let named: Vec<&str> = w.as_array().unwrap().iter().filter_map(|w| w.as_str()).filter(|w| w.contains(&format!("`{name}`"))).collect();
        assert!(named.len() == 1 && named[0].contains("export.gerbers"), "{w}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The panel took the board's rules when it was made; the board's mask rule has changed since.
    #[test]
    fn a_boards_new_mask_rule_reaches_its_panel() {
        use coppercraft_model::pcb::{Kind, RuleKind};
        let mut s = rect_board();
        s.run("pcb.place.pad", json!({"board": 0, "at": ["10mm", "10mm"], "size": ["1.5mm", "1.5mm"], "layer": "top", "shape": "round"})).unwrap();
        let pi = s.run("pcb.panel.new", json!({"board": 0, "cols": 2})).unwrap()["board"].as_u64().unwrap() as usize;
        let b = &mut s.project.boards[0];
        b.rules.retain(|r| r.kind() != RuleKind::SolderMaskExpansion);
        let mut r = coppercraft_model::pcb::Rule::new(RuleKind::SolderMaskExpansion, "mask", 1);
        r.set("EXPANSION", "0.17mm");
        b.rules.push(r);
        s.run("pcb.panel.auto", json!({"board": pi, "cols": 2})).unwrap();
        let dir = std::env::temp_dir().join(format!("coppercraft-panel-newmask-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = s.run("export.gerbers", json!({"board": pi, "dir": dir})).unwrap();
        let f = g["files"].as_array().unwrap().iter().map(|f| f.as_str().unwrap()).find(|f| f.contains("F_Mask")).unwrap();
        let t = std::fs::read_to_string(dir.join(f)).unwrap();
        assert!(t.contains("C,1.840000") && !s.project.boards[pi].items.iter().any(|i| matches!(&i.kind, Kind::Pad(p) if p.size.x == 1_500_000)), "{t}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A rule for some of the board's pads names its parts and nets, which the copies rename.
    #[test]
    fn a_boards_scoped_mask_and_paste_rules_reach_its_panel() {
        let mut s = rect_board();
        for (x, net) in [("10mm", "A"), ("20mm", "B")] {
            s.run("pcb.place.pad", json!({"board": 0, "at": [x, "10mm"], "size": ["1.5mm", "1.5mm"], "layer": "top", "shape": "round", "net": net})).unwrap();
        }
        for (name, kind, v) in [("AMask", "SolderMaskExpansion", "0.17mm"), ("APaste", "PasteMaskExpansion", "-0.1mm")] {
            s.run("rules.set", json!({"name": name, "kind": kind, "scope1": "InNet('A')", "values": {"EXPANSION": v}})).unwrap();
        }
        let pi = s.run("pcb.panel.new", json!({"board": 0, "cols": 2})).unwrap()["board"].as_u64().unwrap() as usize;
        let dir = std::env::temp_dir().join(format!("coppercraft-panel-scopedmask-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = s.run("export.gerbers", json!({"board": pi, "dir": dir})).unwrap();
        let read = |what: &str| {
            let f = g["files"].as_array().unwrap().iter().map(|f| f.as_str().unwrap()).find(|f| f.contains(what)).unwrap();
            std::fs::read_to_string(dir.join(f)).unwrap()
        };
        let (mask, paste) = (read("F_Mask"), read("F_Paste"));
        assert!(mask.contains("C,1.840000"), "A's pads: {mask}");
        assert!(paste.contains("C,1.300000") && paste.contains("C,1.500000"), "A's pads, and B's: {paste}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
