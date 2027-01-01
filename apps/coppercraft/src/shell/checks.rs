//! Board checks in the editor: the live ratsnest, Design Rule Check with markers, and the
//! fabrication outputs job.

use super::msgs::{Kind, Sev, rule_class};
use super::panels::Seen;
use super::{DocKind, Shell};
use crate::view;
use coppercraft_engine::commands::NO_ERC_RULES;
use coppercraft_drc::Rat;
use coppercraft_model::geom::Point;
use coppercraft_model::{Id, Project, pcb, sch};
use egui::{Align2, Color32, FontId, Pos2, Rect, Shape, Stroke, pos2, vec2};
use std::collections::{HashMap, HashSet};
use serde_json::json;

/// What a finished DRC shows besides Messages.
enum Show {
    Nothing,
    /// The report, or the popup when the check found nothing.
    Found,
    /// The report, asked for by name.
    Report,
}

/// The end of the pin ERC calls `R1.2`, when it is a pin of `c`.
pub(super) fn pin_end(c: &sch::Component, pin: &str) -> Option<Point> {
    let number = pin.strip_prefix(c.designator.as_str())?.strip_prefix('.')?.rsplit('.').next()?;
    let pin = c.symbol.pins.iter().find(|p| p.number == number && (p.part == 0 || p.part == c.part))?;
    Some(c.placement.apply(pin.hot()))
}

/// The kind of `violation` when a No ERC marker can waive it where [`erc_target`] says. A marker only
/// takes effect on the pin or edge ERC names, not on a guessed centre.
pub(super) fn waivable(violation: &serde_json::Value) -> Option<&str> {
    let exact = violation["at"]["x"].is_i64() || violation["items"].as_array().into_iter().flatten().any(|r| r["pin"].is_string());
    violation["kind"].as_str().filter(|k| exact && NO_ERC_RULES.iter().any(|(rule, _)| rule == k))
}

/// A point from ERC itself, or the first referenced pin or object's location.
pub(super) fn erc_target(project: &Project, violation: &serde_json::Value) -> Option<(Id, Point)> {
    let exact = violation["at"]["x"].as_i64().zip(violation["at"]["y"].as_i64())
        .map(|(x, y)| Point { x, y });
    violation["items"].as_array()?.iter().find_map(|r| {
        let sheet = project.sheets.get(r["sheet"].as_u64()? as usize)?;
        if let Some(at) = exact {
            return Some((sheet.id, at));
        }
        let id = Id(r["id"].as_u64()?);
        let item = sheet.items.iter().find(|i| i.id == id)?;
        if let sch::Kind::Component(c) = &item.kind
            && let Some(at) = r["pin"].as_str().and_then(|pin| pin_end(c, pin))
        {
            return Some((sheet.id, at));
        }
        let bounds = view::sheet_item_box(item);
        (!bounds.is_empty()).then(|| (sheet.id, bounds.centre()))
    })
}

/// The ratsnest of `b`, worked out again only where the board differs from the cached one. `before`
/// is the board as it was at the start of the drag that `b` shows.
pub fn rats<'a>(cache: &'a mut super::board_open::Rats, b: &pcb::Board, before: Option<&pcb::Board>) -> &'a [Rat] {
    cache.update(b, before)
}

/// Thin lines for the unrouted connections.
pub fn draw_rats(p: &egui::Painter, xf: &view::Xf, rats: &[Rat]) {
    for r in rats {
        p.line_segment([xf.p(r.a), xf.p(r.b)], Stroke::new(1.0, view::palette().unrouted()));
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum MarkStyle {
    Rule,
    Thermal,
    Open,
}

impl MarkStyle {
    fn from_kind(kind: &str) -> Self {
        match kind {
            "unrouted" | "unconnected_pin" => Self::Open,
            "polygon_connect" => Self::Thermal,
            _ => Self::Rule,
        }
    }
}

pub(super) struct DrcMarker {
    at: Point,
    style: MarkStyle,
    messages: Vec<String>,
    area: Vec<Vec<Point>>,
}

fn parse_point(q: &serde_json::Value) -> Option<Point> {
    let [x, y] = q.as_array()?.as_slice() else { return None };
    Some(Point { x: x.as_i64()?, y: y.as_i64()? })
}

fn parse_area(v: &serde_json::Value) -> Vec<Vec<Point>> {
    let mut areas = Vec::new();
    for poly in v["area"].as_array().into_iter().flatten() {
        let Some(pts) = poly.as_array().and_then(|points| points.iter().map(parse_point).collect::<Option<Vec<_>>>()) else { continue };
        if pts.len() >= 3 {
            areas.push(pts);
        }
    }
    areas
}

/// Keep every finding in the report, but stack findings at the same board position in one badge.
pub(super) fn drc_markers(drc: &serde_json::Value) -> Vec<DrcMarker> {
    let mut markers: Vec<DrcMarker> = Vec::new();
    let mut by_position: HashMap<Point, usize> = HashMap::new();
    for v in drc["violations"].as_array().into_iter().flatten() {
        let (Some(x), Some(y)) = (v["at"]["x"].as_i64(), v["at"]["y"].as_i64()) else { continue };
        let at = Point { x, y };
        let style = MarkStyle::from_kind(v["kind"].as_str().unwrap_or_default());
        let message = v["message"].as_str().unwrap_or_default();
        let area = parse_area(v);
        let index = *by_position.entry(at).or_insert_with(|| {
            markers.push(DrcMarker { at, style, messages: vec![], area: vec![] });
            markers.len() - 1
        });
        let m = &mut markers[index];
        m.style = m.style.max(style);
        if !m.messages.iter().any(|s| s == message) {
            m.messages.push(message.to_owned());
        }
        m.area.extend(area);
    }
    markers
}

fn draw_connection_badge(p: &egui::Painter, at: Pos2, style: MarkStyle) -> Pos2 {
    let clip = p.clip_rect();
    let dx = if at.x + 24.0 > clip.right() { -14.0 } else { 14.0 };
    let dy = if at.y - 24.0 < clip.top() { 14.0 } else { -14.0 };
    let c = at + vec2(dx, dy);
    let palette = view::palette();
    let ink = if style == MarkStyle::Open { palette.open_mark() } else { palette.thermal_mark() };
    let dark = palette.mark_ground();
    p.line_segment([at, c], Stroke::new(2.5, dark));
    p.line_segment([at, c], Stroke::new(1.0, ink));
    p.circle(c, 8.5, dark, Stroke::new(1.3, ink));
    let s = Stroke::new(1.4, ink);
    if style == MarkStyle::Open {
        // Two separate terminals, with a gap between them.
        p.circle_stroke(c + vec2(-3.5, 0.0), 2.2, s);
        p.circle_stroke(c + vec2(3.5, 0.0), 2.2, s);
    } else {
        p.circle_stroke(c, 2.3, s);
        for d in [vec2(-1.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0)] {
            p.line_segment([c + 2.3 * d, c + 5.2 * d], s);
        }
    }
    c
}

/// A set of rule markers drawn as one diamond.
#[derive(Debug)]
struct MarkGroup {
    at: Pos2,
    members: Vec<usize>,
    count: usize,
}

/// Group markers that would overlap on the screen: each joins the first group within reach of it, so
/// a dense row stays a row of diamonds. A grid keeps a large board cheap.
fn group_marks(points: &[(Pos2, usize)]) -> Vec<MarkGroup> {
    const REACH: f32 = 20.0;
    let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    let mut groups: Vec<MarkGroup> = Vec::new();
    for (i, &(at, count)) in points.iter().enumerate() {
        let (cx, cy) = ((at.x / REACH).floor() as i32, (at.y / REACH).floor() as i32);
        let near = (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| (cx + dx, cy + dy)));
        let found = near.filter_map(|cell| grid.get(&cell)).flatten().copied().filter(|&g| groups[g].at.distance_sq(at) < REACH * REACH).min();
        if let Some(g) = found {
            groups[g].members.push(i);
            groups[g].count += count;
        } else {
            grid.entry((cx, cy)).or_default().push(groups.len());
            groups.push(MarkGroup { at, members: vec![i], count });
        }
    }
    groups
}

/// The crosshatch of `poly`: lines both ways, 6 points apart, cut to its edges. The pattern moves
/// with the polygon, and only lines that can cross `clip` are made.
fn hatch_lines(poly: &[Pos2], clip: Rect) -> Vec<[Pos2; 2]> {
    let mut out = Vec::new();
    let r = Rect::from_points(poly).intersect(clip);
    let (min_x, max_x, min_y, max_y) = (r.left(), r.right(), r.top(), r.bottom());
    if min_x > max_x || min_y > max_y {
        return out;
    }
    let step = 6.0 * std::f32::consts::SQRT_2;
    let n = poly.len();
    for (nx, ny) in [(1.0_f32, -1.0_f32), (1.0, 1.0)] {
        let c_of = |x: f32, y: f32| x * nx + y * ny;
        let c_min = c_of(min_x, min_y).min(c_of(min_x, max_y)).min(c_of(max_x, min_y)).min(c_of(max_x, max_y));
        let c_max = c_of(min_x, min_y).max(c_of(min_x, max_y)).max(c_of(max_x, min_y)).max(c_of(max_x, max_y));
        let origin = c_of(poly[0].x, poly[0].y);
        let mut k = ((c_min - origin) / step).ceil() as i64;
        while origin + (k as f32) * step <= c_max {
            let c = origin + (k as f32) * step;
            let mut hits = Vec::new();
            for (i, &a) in poly.iter().enumerate() {
                let b = poly[(i + 1) % n];
                let da = a.x * nx + a.y * ny - c;
                let db = b.x * nx + b.y * ny - c;
                if (da < 0.0) != (db < 0.0) {
                    hits.push(a.lerp(b, da / (da - db)));
                }
            }
            hits.sort_by(|a, b| a.x.total_cmp(&b.x));
            for pair in hits.chunks_exact(2) {
                out.push([pair[0], pair[1]]);
            }
            k += 1;
        }
    }
    out
}

fn is_convex(poly: &[Pos2]) -> bool {
    let n = poly.len();
    let mut turn = 0.0_f32;
    for (i, &a) in poly.iter().enumerate() {
        let b = poly[(i + 1) % n];
        let c = poly[(i + 2) % n];
        let cross = (b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x);
        if cross.abs() <= 1e-3 {
            continue;
        }
        if turn * cross < 0.0 {
            return false;
        }
        turn = cross;
    }
    true
}

fn screen_polys(m: &DrcMarker, xf: &view::Xf) -> Vec<Vec<Pos2>> {
    m.area.iter().map(|poly| poly.iter().map(|q| xf.p(*q)).collect()).collect()
}

fn draw_rule_marker(p: &egui::Painter, at: Pos2, count: usize) {
    let diamond = |r: f32| vec![at + vec2(0.0, -r), at + vec2(r, 0.0), at + vec2(0.0, r), at + vec2(-r, 0.0)];
    let palette = view::palette();
    let white = view::on_board(Color32::WHITE);
    p.add(Shape::convex_polygon(diamond(9.5), palette.mark_ground(), Stroke::NONE));
    p.add(Shape::closed_line(diamond(9.5), Stroke::new(2.0, palette.rule_mark())));
    p.add(Shape::closed_line(diamond(11.25), Stroke::new(1.5, white)));
    let label = match count {
        0 | 1 => "!".to_string(),
        2..=99 => count.to_string(),
        _ => "99+".to_string(),
    };
    p.text(at, Align2::CENTER_CENTER, label, FontId::proportional(11.0), white);
}

fn draw_rule_area(p: &egui::Painter, polys: &[Vec<Pos2>], clip: Rect) {
    let palette = view::palette();
    let (dark, green) = (palette.mark_ground(), palette.rule_mark());
    // What the hatching stands on: the copper under it, shaded on a dark board and faded on a light one.
    let [r, g, b, _] = dark.to_array();
    let fill = palette.or_classic(Color32::from_rgba_unmultiplied(r, g, b, 120), Color32::from_rgba_unmultiplied(0, 0, 0, 120));
    for poly in polys {
        if is_convex(poly) {
            p.add(Shape::convex_polygon(poly.clone(), fill, Stroke::NONE));
        }
    }
    for poly in polys {
        for [a, b] in hatch_lines(poly, clip) {
            p.line_segment([a, b], Stroke::new(1.2, green));
        }
    }
    for (width, color) in [(4.0, dark), (1.8, view::on_board(Color32::WHITE))] {
        for poly in polys {
            p.add(Shape::closed_line(poly.clone(), Stroke::new(width, color)));
        }
    }
}

enum Hovered {
    Marker(usize, Pos2, f32),
    Group(usize, Pos2, f32),
}

impl Hovered {
    fn dist(&self) -> f32 {
        match self {
            Self::Marker(_, _, d) | Self::Group(_, _, d) => *d,
        }
    }
}

fn open_tooltip(p: &egui::Painter, id: egui::Id, at: Pos2, title: &str, messages: &[&str], more: usize) {
    egui::Tooltip::always_open(p.ctx().clone(), p.layer_id(), id, at + vec2(0.0, 10.0)).show(|ui| {
        ui.strong(title);
        for message in messages {
            ui.label(*message);
        }
        if more > 0 {
            ui.label(format!("and {more} more"));
        }
    });
}

pub(super) fn draw_marks(p: &egui::Painter, xf: &view::Xf, board: usize, marks: &[DrcMarker], hover: Option<Pos2>) {
    let clip = p.clip_rect();
    let mut hovered: Option<Hovered> = None;
    let mut points = Vec::new();
    let mut rule_marks = Vec::new();
    for (i, m) in marks.iter().enumerate() {
        let at = xf.p(m.at);
        // The area can be in view when its middle is not.
        let polys = if m.style == MarkStyle::Rule { screen_polys(m, xf) } else { vec![] };
        let bounds = polys.iter().fold(Rect::NOTHING, |r, poly| r.union(Rect::from_points(poly)));
        let large = !polys.is_empty() && bounds.size().max_elem() >= 12.0;
        if !(if large { clip.intersects(bounds.expand(4.0)) } else { clip.expand(24.0).contains(at) }) {
            continue;
        }
        if m.style == MarkStyle::Rule {
            if large {
                draw_rule_area(p, &polys, clip);
                if let Some(q) = hover {
                    let world = xf.world(q);
                    if m.area.iter().any(|poly| view::inside(poly, world)) {
                        let d = q.distance_sq(at);
                        if hovered.as_ref().is_none_or(|h| d < h.dist()) {
                            hovered = Some(Hovered::Marker(i, q, d));
                        }
                    }
                }
                continue;
            }
            points.push((at, m.messages.len()));
            rule_marks.push(i);
            continue;
        }
        let c = draw_connection_badge(p, at, m.style);
        if let Some(q) = hover {
            let d = q.distance_sq(c);
            if d <= 100.0 && hovered.as_ref().is_none_or(|h| d < h.dist()) {
                hovered = Some(Hovered::Marker(i, c, d));
            }
        }
    }
    let groups = group_marks(&points);
    for (gi, g) in groups.iter().enumerate() {
        draw_rule_marker(p, g.at, g.count);
        if let Some(q) = hover {
            let d = q.distance_sq(g.at);
            if d <= 144.0 && hovered.as_ref().is_none_or(|h| d < h.dist()) {
                hovered = Some(Hovered::Group(gi, g.at, d));
            }
        }
    }
    let Some(h) = hovered else { return };
    match h {
        Hovered::Marker(i, at, _) => {
            let m = &marks[i];
            let title = match m.style {
                MarkStyle::Rule => "Design rule violation",
                MarkStyle::Thermal => "Thermal relief",
                MarkStyle::Open => "Open connection",
            };
            let id = egui::Id::unique(("pcb-drc-marker", board, m.at));
            let messages: Vec<&str> = m.messages.iter().map(String::as_str).collect();
            open_tooltip(p, id, at, title, &messages, 0);
        }
        Hovered::Group(gi, at, _) => {
            let g = &groups[gi];
            let first = rule_marks[g.members[0]];
            let id = egui::Id::unique(("pcb-drc-marker", board, marks[first].at));
            if g.members.len() == 1 {
                let messages: Vec<&str> = marks[first].messages.iter().map(String::as_str).collect();
                open_tooltip(p, id, at, "Design rule violation", &messages, 0);
            } else {
                let mut told = HashSet::new();
                let mut messages: Vec<&str> = g.members.iter().flat_map(|&i| &marks[rule_marks[i]].messages).map(String::as_str).filter(|m| told.insert(*m)).collect();
                let more = messages.len().saturating_sub(8);
                messages.truncate(8);
                open_tooltip(p, id, at, "Design rule violation", &messages, more);
            }
        }
    }
}

impl Shell {
    /// Tools > Design Rule Check: every violation goes to Messages (click one to go there) and
    /// stays marked on the board until the next run.
    pub(super) fn run_drc(&mut self, board: usize) {
        self.run_drc_then(board, true, |_, _| {});
    }

    /// `tab`: the person asked for this check, so say what it found: the report, or the popup
    /// when clean. `then` hears whether the check ran.
    pub(super) fn run_drc_then(&mut self, board: usize, tab: bool, then: impl FnOnce(&mut Shell, bool) + 'static) {
        self.drc_then(board, if tab { Show::Found } else { Show::Nothing }, then);
    }

    fn drc_then(&mut self, board: usize, show: Show, then: impl FnOnce(&mut Shell, bool) + 'static) {
        let seen = Seen::of(&self.session);
        self.engine_job("pcb.drc", json!({"board": board, "areas": true}), move |shell, v| {
            if let Some(v) = &v {
                shell.keep_check(Some(board), seen, v);
                shell.drc_done(board, v);
                match show {
                    Show::Nothing => {}
                    Show::Found => shell.drc_result(board, v),
                    Show::Report => {
                        let report = shell.drc_report(board, v);
                        shell.add_check_report(report);
                    }
                }
            }
            then(shell, v.is_some());
        });
    }

    /// The Projects panel's tick: ERC, then DRC of every board. The results go to Messages and to
    /// the marks in the panel, with no report tabs.
    pub(super) fn check_project(&mut self) {
        if self.session.project.sheets.is_empty() {
            return self.check_every_board();
        }
        self.erc_then(false, Shell::check_every_board);
    }

    /// DRC of every board, with no report tabs.
    pub(super) fn check_every_board(&mut self) {
        // The board in front comes last, so its violations are the ones marked on the canvas.
        let front = self.board_index();
        let mut boards: Vec<usize> = (0..self.session.project.boards.len()).collect();
        boards.sort_by_key(|&b| Some(b) == front);
        self.check_boards(boards.into_iter());
    }

    fn check_boards(&mut self, mut boards: std::vec::IntoIter<usize>) {
        if let Some(board) = boards.next() {
            self.run_drc_then(board, false, move |shell, ran| {
                // Cancel stops the rest too.
                if ran {
                    shell.check_boards(boards);
                }
            });
        }
    }

    fn drc_done(&mut self, board: usize, v: &serde_json::Value) {
        let doc = self.board_doc(board);
        self.messages.check_again("Design Rule Check", Some(&doc));
        let from = self.messages.len();
        let marks = drc_markers(v);
        let words = self.found_words(board);
        let mut per_rule: std::collections::BTreeMap<String, usize> = Default::default();
        for x in v["violations"].as_array().into_iter().flatten() {
            let at = Point { x: x["at"]["x"].as_i64().unwrap_or(0), y: x["at"]["y"].as_i64().unwrap_or(0) };
            let sev = if x["severity"] == "warning" { Sev::Warning } else { Sev::Error };
            let class = rule_class(x["kind"].as_str().unwrap_or("?"));
            *per_rule.entry(class.clone()).or_default() += 1;
            // In plain words, with what the check wrote in full under it.
            let full = x["message"].as_str().unwrap_or_default();
            let said = self.for_people(&words.get(full).cloned().unwrap_or_else(|| full.into()));
            let detail = self.for_people(full);
            let m = self.messages.note(sev, Kind::Drc, &class, said);
            m.at = Some((board, at));
            m.detail = detail;
            m.violation = Some(json!({"kind": x["kind"], "items": x["items"], "message": x["message"]}));
            m.source = "Design Rule Check".into();
        }
        // The summary rows say what ran; the DRC chip counts only the violations above.
        let checked = coppercraft_engine::commands::drc_report::checked_count(v);
        // A capped list: the counts are the true ones, and the text says it stopped.
        let listed: usize = per_rule.values().sum();
        for (class, n) in coppercraft_engine::commands::drc_report::totals(v) {
            per_rule.insert(class, n);
        }
        let count: usize = per_rule.values().sum();
        let stopped = (listed < count).then(|| format!("DRC stopped listing early: {listed}+ violation(s) ({count} found), showing {listed} of {count}. Board Options sets the limit; the report file lists all."));
        let text = if count == 0 && checked == 0 { "No rules were checked: every design rule is turned off".to_string() } else if count == 0 { format!("DRC passed: {checked} rule(s) checked, 0 violations") } else { format!("DRC finished: {count} violation(s) in {} of {checked} rules", per_rule.len()) };
        let mut text = stopped.unwrap_or(text);
        if let Some(note) = v["stale_note"].as_str() {
            text = format!("{text}. {note}");
        }
        self.messages.note(Sev::Info, Kind::Drc, "", text).source = "Design Rule Check".into();
        for (class, n) in &per_rule {
            self.messages.note(Sev::Info, Kind::Drc, class, format!("{class}: {n} violation(s)")).source = "Design Rule Check".into();
        }
        self.drc = Some((board, marks));
        self.messages.set_doc_from(from, &doc);
    }

    /// A violation was waived: take its marker off the board and its row out of Messages.
    pub(super) fn drop_finding(&mut self, board: usize, at: Point, message: &str) {
        if let Some((_, marks)) = self.drc.as_mut().filter(|d| d.0 == board) {
            marks.iter_mut().filter(|m| m.at == at).for_each(|m| m.messages.retain(|s| s != message));
            marks.retain(|m| !m.messages.is_empty());
        }
        if let Some(i) = self.messages.items.iter().position(|m| m.kind == Kind::Drc && m.at == Some((board, at)) && m.detail == message) {
            self.messages.items.remove(i);
        }
    }

    /// Reports > Design Rule Check: the check and its report tab, and the HTML report written to
    /// Project Outputs (the temp folder for a project not saved yet) as a file for others.
    pub(super) fn run_drc_report(&mut self, board: usize) {
        self.drc_then(board, Show::Report, move |shell, _| {
            let params = if shell.session.path.is_some() { json!({"board": board}) } else { json!({"board": board, "path": std::env::temp_dir()}) };
            shell.engine_start("pcb.drc.report", params);
        });
    }

    /// The board's name, as the Projects panel shows it.
    fn board_doc(&self, board: usize) -> String {
        self.session.project.boards.get(board).map(|b| b.name.clone()).unwrap_or_default()
    }

    /// Engine text with command ids turned into menu paths (and shortcuts). A command with no menu item is named by its title; an unknown id stays.
    pub(super) fn for_people(&self, text: &str) -> String {
        super::summary::for_people(text, |id| {
            let menu = super::summary::menu_id(id);
            let path = super::guide::menu_path(&self.ui.pcb_menus, menu).or_else(|| super::guide::menu_path(&self.ui.sch_menus, menu));
            // The shortest shortcut too, as Getting Started shows them: "Place > Wire (P,W)".
            let chord = self.keys.map.bindings.iter().filter(|b| b.command == menu).map(|b| super::keys::shortcut_text(&b.keys, super::keys::mac())).min_by_key(|k| (k.contains(','), k.len()));
            let name = path.map(|p| p.join(" > ")).or_else(|| self.session.command(id).map(|c| c.title.to_string()))?;
            Some(match chord {
                Some(k) => format!("{name} ({k})"),
                None => name,
            })
        })
    }

    /// Tools > Check Design for Fabrication: the verdict, then each failing check with its
    /// problems (click one with a location to jump there) and how to fix it.
    pub(super) fn run_check(&mut self, board: usize) {
        self.engine_job("design.check", json!({"board": board}), move |shell, v| {
            if let Some(v) = v {
                shell.check_done(board, &v);
            }
        });
    }

    fn check_done(&mut self, board: usize, v: &serde_json::Value) {
        let doc = self.board_doc(board);
        self.messages.check_again("Check Design for Fabrication", None);
        let from = self.messages.len();
        let checks: Vec<&serde_json::Value> = v["checks"].as_array().into_iter().flatten().collect();
        let failing: Vec<&&serde_json::Value> = checks.iter().filter(|c| c["ok"] != true).collect();
        let blocking = failing.iter().filter(|c| c["blocking"] == true).count();
        let ready = v["ready"] == true;
        let text = if ready { "Ready to order: every blocking check passes".to_string() } else { format!("Not ready to order: {blocking} blocking check(s) fail") };
        self.messages.note(if ready { Sev::Info } else { Sev::Error }, Kind::Drc, "", text).source = "Check Design for Fabrication".into();
        for c in failing {
            let name = c["name"].as_str().unwrap_or("?").to_string();
            let sev = if c["blocking"] == true { Sev::Error } else { Sev::Warning };
            let title = c["title"].as_str().filter(|s| !s.is_empty()).map_or_else(|| format!("{name}: {} problem(s)", c["count"]), str::to_string);
            let advice = c["advice"].as_str().filter(|s| !s.is_empty()).or_else(|| c["fix"].as_str()).unwrap_or("");
            let advice = self.for_people(advice);
            let text = if advice.is_empty() { self.for_people(&title) } else { format!("{} {}", self.for_people(&title), advice) };
            let m = self.messages.note(sev, Kind::Drc, &name, text);
            m.detail = if advice.is_empty() { String::new() } else { format!("Fix: {advice}") };
            m.source = "Check Design for Fabrication".into();
            // Details that are only part names are already in the sentence above.
            if !matches!(name.as_str(), "mpn" | "lcsc" | "value" | "annotated") {
                let details: Vec<&serde_json::Value> = c["details"].as_array().into_iter().flatten().collect();
                for d in details.iter().take(10) {
                    let at = d["at"]["x"].as_i64().map(|x| (board, Point { x, y: d["at"]["y"].as_i64().unwrap_or(0) }));
                    let fix = d["fix"].as_str().map(|f| format!("Fix: {}", self.for_people(f))).unwrap_or_default();
                    let text = self.for_people(d["message"].as_str().or(d.as_str()).unwrap_or(""));
                    let m = self.messages.note(sev, Kind::Drc, &name, text);
                    (m.at, m.detail, m.source) = (at, fix, "Check Design for Fabrication".into());
                }
                // The check lists only the first of many: `count` is all of them.
                let count = c["count"].as_u64().unwrap_or(0) as usize;
                if count > 10 {
                    self.messages.note(Sev::Info, Kind::Drc, &name, format!("and {} more", count - 10)).source = "Check Design for Fabrication".into();
                }
            }
        }
        self.messages.set_doc_from(from, &doc);
    }

    /// Tools > ERC: every schematic violation goes to Messages, errors first.
    pub(super) fn run_erc(&mut self) {
        self.erc_then(true, |_| {});
    }

    /// ERC, its report in a tab of its own with `tab`, and `then` once Messages has the result.
    pub(super) fn erc_then(&mut self, tab: bool, then: impl FnOnce(&mut Shell) + 'static) {
        let seen = Seen::of(&self.session);
        self.engine_job("sch.erc", json!({"show_suppressed": true}), move |shell, v| {
            if let Some(v) = v {
                shell.erc_done(tab, seen, &v);
            }
            then(shell);
        });
    }

    fn erc_done(&mut self, tab: bool, seen: Seen, v: &serde_json::Value) {
        use coppercraft_connect::erc_options::Level;

        self.messages.check_again("Electrical Rules Check", None);
        self.keep_check(None, seen, v);
        let leveled = |key: &str| -> Vec<_> {
            let mut list: Vec<_> = v[key].as_array().into_iter().flatten().map(|x| (x, x["severity"].as_str().and_then(Level::parse).unwrap_or(Level::Warning))).collect();
            list.sort_by_key(|(_, level)| !level.blocking());
            list
        };
        // The rows No ERC markers waive come last, hidden until the Suppressed chip is on.
        let (list, waived) = (leveled("violations"), leveled("suppressed"));
        for (&(x, level), suppressed) in list.iter().map(|r| (r, false)).chain(waived.iter().map(|r| (r, true))) {
            let fix = x["fix"].as_str().map(|f| format!("; fix: {}", self.for_people(f))).unwrap_or_default();
            let sev = if level.blocking() { Sev::Error } else { Sev::Warning };
            let rule = x["title"].as_str().map_or_else(|| super::keys::humanize(x["kind"].as_str().unwrap_or("?")), String::from);
            let target = erc_target(&self.session.project, x);
            let message = self.for_people(&coppercraft_engine::commands::drc_report::erc_message(x));
            let m = self.messages.note(sev, Kind::Erc, &rule, message);
            m.detail = fix.trim_start_matches("; ").to_string();
            m.source = "Electrical Rules Check".into();
            m.doc = target.and_then(|t| self.session.project.sheets.iter().find(|s| s.id == t.0)).map(|s| s.name.clone()).unwrap_or_default();
            m.sch = target;
            m.suppressed = suppressed;
            let pin = x["items"].as_array().into_iter().flatten().find_map(|r| r["pin"].as_str());
            let place = || pin.map_or_else(|| x["objects"][0].as_str().unwrap_or("this place").to_string(), |p| format!("pin {p}"));
            m.waive = waivable(x).filter(|_| !suppressed).map(|k| (k.to_string(), place()));
        }
        if list.is_empty() {
            let m = self.messages.note(Sev::Info, Kind::Erc, "", "No electrical rule violations".into());
            // It covers the whole project, so this names no one document.
            (m.source, m.doc) = ("Electrical Rules Check".into(), String::new());
        }
        if tab {
            self.erc_result(v);
        }
    }

    /// Messages > right-click > Place No ERC: mark the violation's place, for one kind or every kind.
    pub(super) fn place_no_erc(&mut self, sheet: Id, at: Point, violation: Option<&str>) {
        let Some(si) = self.session.project.sheets.iter().position(|s| s.id == sheet) else { return };
        self.engine("sch.place.no_erc", json!({"sheet": si, "at": [at.x, at.y], "violation": violation}));
    }

    /// The project's output folder (Preferences > Outputs), or a folder you pick if the project
    /// is not saved yet.
    fn output_folder(&mut self) -> Option<std::path::PathBuf> {
        match &self.session.path {
            // The project is a folder, or a .ccprj inside one: outputs go in that folder.
            Some(p) => Some(super::prefs::output_dir(p)),
            None => crate::shell::dialog::FileDialog::new().set_title("Folder for fabrication outputs (save the project to use Project Outputs)").pick_folder(),
        }
    }

    /// File > Fabrication Outputs > Gerber Files: the default job (Gerbers, drill, job file, BOM,
    /// pick and place and the drawings) into the project's output folder.
    pub(super) fn fab_outputs(&mut self, board: usize) {
        let from = self.messages.len();
        let Some(dir) = self.output_folder() else { return };
        self.engine_job("outjob.run", json!({"board": board, "dir": dir}), move |shell, v| match v {
            Some(v) => shell.fab_outputs_done(board, from, &v),
            // Not in `engine`, because the Export Set tab shows its own runs' errors.
            None => {
                if let Some(e) = shell.messages.last().cloned() {
                    let name = shell.messages.source.clone();
                    shell.transfer_failed(&name, &e);
                }
            }
        });
    }

    fn fab_outputs_done(&mut self, board: usize, from: usize, v: &serde_json::Value) {
        for o in v["outputs"].as_array().into_iter().flatten() {
            self.messages.note(Sev::Info, Kind::Output, "", format!("{}: {}", o["output"].as_str().unwrap_or("?"), o["path"].as_str().unwrap_or(""))).source = "Fabrication Outputs".into();
            for f in o["files"].as_array().into_iter().flatten() {
                self.messages.note(Sev::Info, Kind::Output, "", f.as_str().unwrap_or("").to_string()).source = "Fabrication Outputs".into();
            }
        }
        self.transfer_warnings("Exported", "Fabrication Outputs", v);
        self.messages.set_doc_from(from, &self.board_doc(board));
    }

    /// File > Fabrication Outputs > Gerber X2 Files: the board's Gerber X2 and drill files only,
    /// ahead of writing them in the export window, into the project's output folder.
    pub(super) fn gerber_x2_files(&mut self, board: usize) {
        let Some(dir) = self.output_folder() else { return };
        self.export_open_into(&super::export_window::KINDS[1], json!({"board": board, "x2": true}), dir);
    }

    /// Show the schematic sheet with `at` in the middle, reopening its tab if needed.
    pub(super) fn go_to_sheet(&mut self, id: Id, at: Point) {
        let Some(sheet) = self.session.project.sheets.iter().position(|sheet| sheet.id == id) else {
            self.messages.push("The ERC result refers to a removed sheet. Run ERC again.".into());
            return;
        };
        self.pn_open_doc(DocKind::Schematic, sheet);
        let Some(d) = self.docs.get_mut(self.active).filter(|d| d.sheet() == Some(sheet)) else { return };
        d.centre = pos2(at.x as f32 / view::NM_PER_MIL, at.y as f32 / view::NM_PER_MIL);
        d.zoom = d.zoom.max(3.0);
        d.fit = None;
    }

    /// Show board `board` centred on `at`, zoomed in enough to see the spot, reopening its tab if needed.
    pub(super) fn go_to(&mut self, board: usize, at: Point) {
        if self.session.project.boards.get(board).is_none() {
            self.messages.push("The DRC result refers to a removed board. Run DRC again.".into());
            return;
        }
        self.pn_open_doc(DocKind::Pcb, board);
        let Some(d) = self.docs.get_mut(self.active).filter(|d| d.board() == Some(board)) else { return };
        d.centre = pos2(at.x as f32 / view::NM_PER_MIL, at.y as f32 / view::NM_PER_MIL);
        d.zoom = d.zoom.max(3.0);
        d.fit = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_markers_stack_findings_at_one_pad() {
        let findings = json!({"violations": [
            {"kind": "polygon_connect", "at": {"x": 10, "y": 20}, "message": "GND needs more spokes"},
            {"kind": "unrouted", "at": {"x": 10, "y": 20}, "message": "GND still has an open connection"},
            {"kind": "polygon_connect", "at": {"x": 30, "y": 40}, "message": "VBUS needs more spokes"},
            {"kind": "unconnected_pin", "at": {"x": 50, "y": 60}, "message": "A pad has no copper connection"},
        ]});
        let marks = drc_markers(&findings);
        assert_eq!(marks.len(), 3);
        assert_eq!(marks[0].style, MarkStyle::Open);
        assert_eq!(marks[0].messages, ["GND needs more spokes", "GND still has an open connection"]);
        assert_eq!(marks[1].style, MarkStyle::Thermal);
        assert_eq!(marks[2].style, MarkStyle::Open);
    }

    #[test]
    fn a_drag_that_has_moved_nothing_keeps_the_ratsnest() {
        let mut s = Shell::new(&egui::Context::default(), None).session;
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        // Only the nets of what moved are worked out again, so the via is on the line's net.
        s.project.boards[0].nets.push(pcb::Net { name: "A".into() });
        let id = s.run("pcb.place.via", json!({"board": 0, "at": [0, 0], "diameter": 600, "hole": 300, "net": "A"})).unwrap()["id"].clone();
        let [still, moved] = [0, 700].map(|dx| s.preview("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": id}], "dx": dx, "dy": 0})).unwrap().boards[0].clone());
        let b = &s.project.boards[0];
        // A line that is not on the board, to tell the cached lines from new ones.
        let mut cache = coppercraft_drc::LiveRats::given(b, vec![Rat { net: pcb::NetId(0), a: Point::ZERO, b: Point::ZERO }]);
        assert_eq!(rats(&mut cache, &still, Some(b)).len(), 1);
        assert_eq!(rats(&mut cache, &moved, Some(b)).len(), 0);
    }

    #[test]
    fn a_violation_row_places_a_no_erc_that_silences_it() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.engine("sch.sheet.add", json!({"name": "Main"})).unwrap();
        shell.engine("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "3000mil"], "designator": "R1"})).unwrap();
        shell.engine("sch.erc.set_level", json!({"kind": "unconnected_pin", "level": "Warning"})).unwrap();
        let unconnected = |s: &mut Shell| s.session.run("sch.erc", json!({})).unwrap()["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == "unconnected_pin").count();
        for specific in [true, false] {
            let before = unconnected(&mut shell);
            assert!(before > 0);
            shell.messages.items.clear();
            shell.run_erc();
            let row = shell.messages.items.iter().find(|m| m.waive.as_ref().is_some_and(|w| w.0 == "unconnected_pin")).expect("a row that can be waived");
            let ((sheet, at), kind) = (row.sch.unwrap(), row.waive.clone().map(|w| w.0));
            shell.place_no_erc(sheet, at, kind.as_deref().filter(|_| specific));
            assert_eq!(unconnected(&mut shell), before - 1, "specific: {specific}");
        }
    }

    #[test]
    fn a_generic_no_erc_silences_whatever_kind_the_row_is() {
        for kind in ["unconnected_pin", "single_pin_net"] {
            let mut shell = Shell::new(&egui::Context::default(), None);
            shell.engine("sch.sheet.add", json!({"name": "Main"})).unwrap();
            shell.engine("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "3000mil"], "designator": "R1"})).unwrap();
            for k in ["unconnected_pin", "single_pin_net"] {
                shell.engine("sch.erc.set_level", json!({"kind": k, "level": "Warning"})).unwrap();
            }
            if kind == "single_pin_net" {
                let erc = shell.session.run("sch.erc", json!({})).unwrap();
                let pin = erc["violations"].as_array().unwrap().iter().find(|v| v["items"][0]["pin"] == "R1.1").unwrap();
                shell.engine("sch.place.net_label", json!({"sheet": 0, "at": [pin["at"]["x"], pin["at"]["y"]], "text": "LONE"})).unwrap();
            }
            let count = |s: &mut Shell| s.session.run("sch.erc", json!({})).unwrap()["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == kind).count();
            let before = count(&mut shell);
            assert!(before > 0, "{kind}");
            shell.run_erc();
            let row = shell.messages.items.iter().find(|m| m.waive.as_ref().is_some_and(|w| w.0 == kind)).expect(kind);
            assert!(row.waive.as_ref().unwrap().1.starts_with("pin R1."), "{kind}");
            let (sheet, at) = row.sch.unwrap();
            shell.place_no_erc(sheet, at, None);
            assert_eq!(count(&mut shell), before - 1, "{kind}");
        }
    }

    #[test]
    fn restoring_history_discards_stale_erc_results() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.engine("sch.sheet.add", json!({"name": "ERC target"})).unwrap();
        for command in ["edit.undo", "edit.redo"] {
            shell.messages.note(Sev::Error, Kind::Erc, "ERC", "Finding from the previous snapshot".into());
            assert_eq!(shell.messages.design_len(), 1);
            shell.engine(command, json!({})).unwrap();
            assert_eq!(shell.messages.design_len(), 0, "{command}");
        }
    }

    #[test]
    fn erc_without_coordinates_reopens_and_centres_its_referenced_sheet() {
        let mut s = Shell::new(&egui::Context::default(), None);
        let sheet = s.session.project.sheets.len();
        s.session.run("sch.sheet.add", json!({"name": "Cross-probe target"})).unwrap();
        s.session.run("sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "designator": "R1", "at": ["1000mil", "1000mil"]})).unwrap();
        let second = s.session.run("sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "designator": "R2", "at": ["2000mil", "1000mil"]})).unwrap();
        s.session.run("sch.set_param", json!({"sheet": sheet, "id": second["id"], "name": "Designator", "value": "R1"})).unwrap();
        let erc = s.session.run("sch.erc", json!({})).unwrap();
        let duplicate = erc["violations"].as_array().unwrap().iter().find(|v| v["kind"] == "duplicate_designator").unwrap();
        assert!(duplicate["at"].is_null());
        let (target, at) = erc_target(&s.session.project, duplicate).expect("the duplicate references its components");
        let sheet_doc = &s.session.project.sheets[sheet];
        let item = sheet_doc.items.iter().find(|i| Some(i.id.0) == duplicate["items"][0]["id"].as_u64()).unwrap();
        assert_eq!(target, sheet_doc.id);
        assert_eq!(at, view::sheet_item_box(item).centre());

        let sch::Kind::Component(c) = &item.kind else { panic!("expected a resistor") };
        let pin = &c.symbol.pins[0];
        let pin_ref = json!({"items": [{"sheet": sheet, "id": item.id.0, "pin": format!("{}.{}", c.designator, pin.number)}]});
        assert_eq!(erc_target(&s.session.project, &pin_ref), Some((target, c.placement.apply(pin.hot()))));

        s.rebuild_docs();
        assert!(s.docs.iter().any(|d| d.sheet() == Some(sheet)));
        s.pn_close_doc(DocKind::Schematic, sheet);
        assert!(!s.docs.iter().any(|d| d.sheet() == Some(sheet)));
        s.go_to_sheet(target, at);
        let doc = &s.docs[s.active];
        assert_eq!(doc.sheet(), Some(sheet));
        assert_eq!(doc.centre, pos2(at.x as f32 / view::NM_PER_MIL, at.y as f32 / view::NM_PER_MIL));
        assert!(doc.zoom >= 3.0 && doc.fit.is_none());
    }

    #[test]
    fn a_board_go_to_reopens_its_closed_tab_and_centres_it() {
        let mut s = Shell::new(&egui::Context::default(), None);
        let board = s.session.project.boards.len();
        s.session.run("pcb.board.add", json!({"name": "Report target"})).unwrap();
        s.rebuild_docs();
        s.pn_close_doc(DocKind::Pcb, board);
        assert!(!s.docs.iter().any(|d| d.board() == Some(board)));
        let at = Point { x: 2_000_000, y: 3_000_000 };
        s.go_to(board, at);
        let doc = &s.docs[s.active];
        assert_eq!(doc.board(), Some(board));
        assert_eq!(doc.centre, pos2(at.x as f32 / view::NM_PER_MIL, at.y as f32 / view::NM_PER_MIL));
        assert!(doc.zoom >= 3.0 && doc.fit.is_none());
    }

    #[test]
    fn rule_markers_group_when_near_and_keep_the_total_count() {
        let points = [(pos2(0.0, 0.0), 1), (pos2(10.0, 0.0), 2), (pos2(100.0, 100.0), 3), (pos2(105.0, 100.0), 1)];
        let groups = group_marks(&points);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].at, pos2(0.0, 0.0));
        assert_eq!(groups[0].members, [0, 1]);
        assert_eq!(groups[0].count, 3);
        assert_eq!(groups[1].at, pos2(100.0, 100.0));
        assert_eq!(groups[1].members, [2, 3]);
        assert_eq!(groups[1].count, 4);
    }

    #[test]
    fn a_dense_row_of_markers_stays_a_row() {
        let row: Vec<_> = (0..100).map(|i| (pos2(i as f32 * 10.0, 0.0), 1)).collect();
        let groups = group_marks(&row);
        assert_eq!(groups.len(), 50);
        assert!(groups.iter().all(|g| g.count == 2));
    }

    #[test]
    fn the_hatch_moves_with_its_area() {
        let clip = Rect::from_min_max(pos2(-500.0, -500.0), pos2(500.0, 500.0));
        let square = [pos2(0.0, 0.0), pos2(50.0, 0.0), pos2(50.0, 50.0), pos2(0.0, 50.0)];
        let by = vec2(3.0, 1.0);
        let (still, moved) = (hatch_lines(&square, clip), hatch_lines(&square.map(|p| p + by), clip));
        assert_eq!(still.len(), moved.len());
        assert!(still.iter().zip(&moved).all(|(a, b)| (a[0] + by).distance(b[0]) < 0.01 && (a[1] + by).distance(b[1]) < 0.01));
    }

    #[test]
    fn rule_markers_across_a_grid_border_still_group() {
        let groups = group_marks(&[(pos2(19.9, 5.0), 1), (pos2(20.1, 5.0), 1)]);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].members, [0, 1]);
        assert_eq!(groups[0].count, 2);
    }

    #[test]
    fn hatch_segments_stay_inside_a_square() {
        let square = [pos2(0.0, 0.0), pos2(100.0, 0.0), pos2(100.0, 100.0), pos2(0.0, 100.0)];
        let clip = Rect::from_min_max(pos2(-10.0, -10.0), pos2(110.0, 110.0));
        let segs = hatch_lines(&square, clip);
        assert!(!segs.is_empty());
        for [a, b] in segs {
            for p in [a, b] {
                assert!((-0.01..=100.01).contains(&p.x) && (-0.01..=100.01).contains(&p.y), "{p:?}");
            }
        }
    }

    #[test]
    fn hatch_segments_skip_the_gap_of_a_concave_u() {
        let u = [pos2(0.0, 0.0), pos2(30.0, 0.0), pos2(30.0, 30.0), pos2(20.0, 30.0), pos2(20.0, 10.0), pos2(10.0, 10.0), pos2(10.0, 30.0), pos2(0.0, 30.0)];
        let clip = Rect::from_min_max(pos2(-5.0, -5.0), pos2(35.0, 35.0));
        let segs = hatch_lines(&u, clip);
        assert!(!segs.is_empty());
        for [a, b] in segs {
            for t in [0.0_f32, 0.25, 0.5, 0.75, 1.0] {
                let p = a.lerp(b, t);
                let in_gap = (10.01..19.99).contains(&p.x) && (10.01..29.99).contains(&p.y);
                assert!(!in_gap, "segment {a:?} to {b:?} crosses the gap");
            }
        }
    }

    #[test]
    fn rule_areas_are_read_and_bad_polygons_dropped() {
        let findings = json!({"violations": [
            {"kind": "clearance", "at": {"x": 10, "y": 20}, "message": "Too close", "area": [
                [[0, 0], [10, 0], [10, 10]],
                [[0, 0], [10, 0]],
                [[0, 0], [10, 0], ["bad", 10]],
                "not a polygon"
            ]},
            {"kind": "clearance", "at": {"x": 10, "y": 20}, "message": "Also close", "area": [[[5, 5], [6, 5], [6, 6]]]},
            {"kind": "clearance", "at": {"x": 30, "y": 40}, "message": "No area"}
        ]});
        let marks = drc_markers(&findings);
        assert_eq!(marks.len(), 2);
        assert_eq!(marks[0].area, vec![
            vec![Point { x: 0, y: 0 }, Point { x: 10, y: 0 }, Point { x: 10, y: 10 }],
            vec![Point { x: 5, y: 5 }, Point { x: 6, y: 5 }, Point { x: 6, y: 6 }],
        ]);
        assert!(marks[1].area.is_empty());
        assert_eq!(marks[1].messages, ["No area"]);
    }
    #[test]
    fn a_design_check_sentence_names_parts_and_a_new_run_replaces_the_old_rows() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.session.run("pcb.board.add", json!({"name": "One"})).unwrap();
        shell.session.run("pcb.board.add", json!({"name": "Two"})).unwrap();
        let v = json!({"ready": false, "checks": [{
            "name": "mpn", "ok": false, "blocking": false, "count": 2, "details": ["C1", "C10"], "fix": "sch.set_param {}",
            "title": "2 parts have no MPN, so the assembler can't buy them: C1, C10",
            "advice": "Open the BOM and fill in the MPN column, or set the part to Do Not Fit."
        }]});
        // Board 0 is the one a new project starts with.
        shell.check_done(1, &v);
        let rows: Vec<_> = shell.messages.items.iter().filter(|m| m.source == "Check Design for Fabrication").collect();
        assert!(rows.iter().any(|m| m.text.starts_with("2 parts have no MPN, so the assembler can't buy them: C1, C10") && m.text.contains("Open the BOM")), "{:?}", rows.iter().map(|m| &m.text).collect::<Vec<_>>());
        assert!(rows.iter().any(|m| m.detail.contains("Open the BOM") && m.detail.contains("MPN")), "{:?}", rows.iter().map(|m| &m.detail).collect::<Vec<_>>());
        assert!(!rows.iter().any(|m| m.text == "C1" || m.text == "mpn: 2 problem(s)" || m.text.starts_with("and ")), "{:?}", rows.iter().map(|m| &m.text).collect::<Vec<_>>());
        let first = rows.len();
        shell.check_done(2, &v);
        let now: Vec<_> = shell.messages.items.iter().filter(|m| m.source == "Check Design for Fabrication").collect();
        assert_eq!(now.len(), first, "the old run's rows are gone");
        assert!(now.iter().all(|m| m.doc == "Two"), "{:?}", now.iter().map(|m| &m.doc).collect::<Vec<_>>());
    }

    #[test]
    fn engine_command_ids_read_as_menu_paths_or_titles() {
        let shell = Shell::new(&egui::Context::default(), None);
        let mut seen = 0;
        for c in shell.session.commands() {
            let id = c.id;
            let menu = super::super::summary::menu_id(id);
            let path = super::super::guide::menu_path(&shell.ui.pcb_menus, menu).or_else(|| super::super::guide::menu_path(&shell.ui.sch_menus, menu));
            let text = format!("use {id} now");
            let said = shell.for_people(&text);
            match path {
                Some(p) => assert!(said.starts_with(&format!("use {}", p.join(" > "))), "{id}: {said}"),
                None => assert!(said.starts_with(&format!("use {}", c.title)), "{id} has no menu item, so its title: {said}"),
            }
            seen += 1;
        }
        assert!(seen > 200, "{seen}");
        assert!(shell.for_people("move one of them (pcb.move)").starts_with("move one of them (Edit > Move > Move"));
        assert!(shell.for_people("set it (sch.set_param {\"name\": \"MPN\"})").starts_with("set it (Edit > Properties"));
        assert_eq!(shell.for_people("unknown.cmd stays"), "unknown.cmd stays");
    }

}
