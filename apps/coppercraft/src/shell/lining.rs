//! Lining things up while drawing, placing and moving, the same on boards and sheets: a polygon's
//! edge holds 45 or 90 degrees (Shift+Space), a corner meets its first one square, and centres,
//! edges and equal gaps of what is nearby pull gently (Snap To Axes), each with a thin line that
//! shows what it lined up with. The geometry is `coppercraft_engine::line_up`.

use super::board_edit::{Draw, Edit};
use super::sch_tools::Tool as SchTool;
use super::tools::Tool;
use super::{DocKind, Shell, prefs, viewcmds};
use crate::view::{self, Nearby};
use coppercraft_engine::line_up::{Corner, Guide, Hold, Rule};
use coppercraft_engine::{Sel, commands, sch_snap};
use coppercraft_model::geom::{Coord, Point, Rect, pt};
use coppercraft_model::{Id, copper, pcb, sch};
use egui::{Align2, Color32, FontId, Shape, Stroke, vec2};

/// How far a guide pulls from, and how far away the objects it knows of may be, on screen.
const REACH_PX: f32 = 8.0;
const NEAR_PX: f32 = 300.0;

/// What a point or a move lines up with: where it goes, and the lines that show why.
pub type Lined = (Point, Vec<Guide>);

#[derive(Default)]
pub struct State {
    /// The angles a drawn edge keeps to.
    hold: Hold,
    /// [`REACH_PX`] and [`NEAR_PX`] at this frame's zoom; 0 before the first frame, when nothing lines up.
    reach: Coord,
    span: Coord,
}

impl Shell {
    /// Follow the zoom, before this frame's input is read.
    pub(super) fn lining_zoom(&mut self, xf: &view::Xf) {
        let px = view::NM_PER_MIL / xf.zoom;
        (self.lining.reach, self.lining.span) = ((REACH_PX * px) as Coord, (NEAR_PX * px) as Coord);
    }

    /// The corner being drawn with a tool that draws straight edges. None for any other tool.
    fn corner_in_hand(&self) -> Option<Corner> {
        let (points, closes): (&[Point], bool) = match (&self.st.tool, &self.tool) {
            _ if self.lining.span == 0 => return None,
            (Some(t), _) => t.corners()?,
            (None, Tool::Shape { points, rect: false } | Tool::Pour { points }) => (points, true),
            (None, Tool::Area { kind, points }) if !kind.rect() => (points, !kind.open()),
            (None, Tool::Edit(Edit::Draw { kind: Draw::Slot, pts })) => (pts, false),
            _ => return None,
        };
        Some(Corner { last: points.last().copied(), first: points.first().copied().filter(|_| closes && points.len() >= 2), hold: self.lining.hold })
    }

    /// The angle hold's name while a tool that has one is in hand.
    pub(super) fn hold_name(&self) -> Option<&'static str> {
        self.corner_in_hand().map(|c| c.hold.name())
    }

    /// The corner angle hold a drawn outline keeps, for its panel.
    pub(super) fn corner_hold(&self) -> Hold {
        self.lining.hold
    }

    /// Set the corner angle hold from the panel.
    pub(super) fn set_corner_hold(&mut self, hold: Hold) {
        self.lining.hold = hold;
    }

    /// Shift+Space with such a tool: the next angle hold. False for any other command or tool.
    pub(super) fn hold_key(&mut self, command: &str) -> bool {
        let mine = command == "edit.cycle_corner_mode" && self.corner_in_hand().is_some();
        if mine {
            self.lining.hold = self.lining.hold.next();
            self.messages.push(format!("Corner mode: {}", self.lining.hold.name()));
        }
        mine
    }

    /// Where the active tool puts `raw`, with what it lined up with.
    pub(super) fn tool_line(&self, raw: Point, tol: Coord) -> Lined {
        match self.kind() {
            DocKind::Schematic => self.sch_line(raw),
            DocKind::Pcb => {
                let (at, _, guides) = self.board_line(raw, tol);
                (at, guides)
            }
        }
    }

    /// A board tool's point: what is under the pointer, the held angle, a guide, then the grid. The
    /// middle value is the net of the copper it landed on (the inner None for copper on no net).
    pub(super) fn board_line(&self, raw: Point, tol: Coord) -> (Point, Option<Option<String>>, Vec<Guide>) {
        let o = super::board_props::snap();
        let grid = super::board_props::step();
        let on_grid = sch_snap::snap(raw, grid);
        let Some((index, b)) = self.board_index().and_then(|i| Some((i, self.session.project.boards.get(i)?))) else { return (on_grid, None, vec![]) };
        let seen = |l| self.can_pick(l);
        let corner = self.corner_in_hand();
        let grid_tool = self.grid_tool();
        // The first corner closes the shape whatever the angle.
        if let Some(first) = corner.and_then(|c| c.first).filter(|f| *f == on_grid || f.distance(raw) <= self.lining.reach as f64) {
            return (first, None, vec![]);
        }
        if (self.opts.ctrl || self.dev.ctrl) && (grid_tool || matches!(self.tool, Tool::PlacePart { .. } | Tool::Via | Tool::Edit(_))) {
            return (raw, None, vec![]);
        }
        if let Some((at, net)) = self.own_copper(index, b, raw, tol) {
            return (at, Some(b.net_name(net).map(str::to_string)), vec![]);
        }
        // A drawn corner takes the middle of a pad only when it is right there: pours are drawn over pads.
        let hit = if !grid_tool {
            if self.tool == Tool::Via { o.object_via(b, raw, tol, &seen) } else { o.object(b, raw, tol, &seen) }
        } else if corner.is_some() {
            o.object(b, raw, 0, &seen).filter(|(at, _)| at.distance(raw) <= self.lining.reach as f64)
        } else {
            None
        };
        if let Some((at, net)) = hit {
            return (at, Some(net.and_then(|n| b.net_name(n)).map(str::to_string)), vec![]);
        }
        // Ctrl frees a track from the grid, but it still lands on copper.
        if (self.opts.ctrl || self.dev.ctrl) && matches!(self.tool, Tool::Route { .. }) {
            return (raw, None, vec![]);
        }
        if let Some((at, guide)) = self.straight_on(raw, grid) {
            return (at, None, vec![guide]);
        }
        let reach = if o.axes { self.lining.reach.min(o.axis_range) } else { 0 };
        let rule = |near| Rule { near, reach, grid, on_grid: false, pitch: false };
        let look = |at: Rect, pads: bool, net: Option<pcb::NetId>| if reach > 0 { self.board_near(index, b, at, &[], pads, net) } else { vec![] };
        let here = Rect::new(raw, raw);
        let (at, guides) = match &self.tool {
            _ if corner.is_none() && reach == 0 => (on_grid, vec![]),
            Tool::Paste { .. } | Tool::Reference { .. } | Tool::Array { .. } | Tool::Lasso { .. } | Tool::Pick { .. } | Tool::Tune(_) | Tool::Plan(_) | Tool::Pair => (on_grid, vec![]),
            // A part is lined up by its box, not by the pointer.
            Tool::PlacePart { part, rotation } => match self.session.library.get(part) {
                Some(p) => {
                    let placed = coppercraft_model::geom::Placement { at: self.board_part_origin(part, *rotation, on_grid), rotation: *rotation, mirror: self.opts.bottom };
                    let held = commands::footprint_box(&p.footprint, &placed);
                    let (d, guides) = rule(&look(held, false, None)).moved(held, raw - on_grid, Point::ZERO);
                    (on_grid + d, guides)
                }
                None => (on_grid, vec![]),
            },
            // A track lines up only with where it may end.
            Tool::Route { net, .. } => match net.as_deref().and_then(|n| b.nets.iter().position(|x| x.name == n)) {
                Some(n) => rule(&look(here, true, Some(pcb::NetId(n as u32)))).corner(raw, &Corner { hold: Hold::Any, ..Corner::default() }),
                None => (on_grid, vec![]),
            },
            _ => rule(&look(here, true, None)).corner(raw, &corner.unwrap_or(Corner { hold: Hold::Any, ..Corner::default() })),
        };
        (at, None, guides)
    }

    /// Where the track being routed lands on copper of its own net near `raw`, which comes before any
    /// other net's: the middle of a pad or via when anywhere over it, else a track's end, else the
    /// closest point along a track. Only what the track's layer touches.
    fn own_copper(&self, index: usize, b: &pcb::Board, raw: Point, tol: Coord) -> Option<(Point, pcb::NetId)> {
        let o = super::board_props::snap();
        let l = self.live.as_ref().filter(|l| o.objects && l.board() == index)?;
        let (net, layer, reach) = (l.route().net()?, l.route().layer(), tol.max(o.distance));
        let on = |x| (x == layer || x == pcb::Layer::MultiLayer) && self.can_pick(x);
        let track = || {
            let (at, ..) = super::tools::track_under(b, raw, reach, &|x, n| n == Some(net) && on(x))?;
            let ends = b.items.iter().filter(|i| i.net == Some(net) && on(view::layer_of(&i.kind))).filter_map(|i| if let pcb::Kind::Track { a, b, .. } = &i.kind { Some([*a, *b]) } else { None });
            Some(ends.flatten().filter(|p| p.distance(raw) <= reach as f64).min_by_key(|p| p.distance(raw) as i64).unwrap_or(at))
        };
        let cache = self.pick_cache(index, b);
        cache.land_on(b, raw, 0, net, &on).or_else(|| cache.land_on(b, raw, reach, net, &on)).or_else(track).map(|at| (at, net))
    }

    /// A magnet along the line of the last piece of the track being routed (Snap To Axes, off
    /// with Ctrl): near it the end sits exactly on it, ahead, and the grid counts along it only.
    fn straight_on(&self, raw: Point, grid: Coord) -> Option<(Point, Guide)> {
        if !super::board_props::snap().axes {
            return None;
        }
        // The track or pair in hand: where it goes on from, which way, and where its head is now.
        let (from, way, corner, end) = match &self.tool {
            Tool::Route { .. } => self.live.as_ref().and_then(|l| Some((l.route().anchor(), l.route().heading()?, l.route().corner(), l.end())))?,
            Tool::Pair => self.live_pair.as_ref().and_then(|l| Some((l.pair().anchor(), l.pair().heading()?, l.pair().options().corner, l.prop.end)))?,
            _ => return None,
        };
        // A way within half a degree of 45 degree steps is that step; others need any angle.
        let angle = (way.y as f64).atan2(way.x as f64).to_degrees();
        let step = (angle / 45.0).round();
        let exact = (angle - step * 45.0).abs() < 0.5;
        let legal = match corner {
            coppercraft_route::Corner::Any => true,
            coppercraft_route::Corner::D90 | coppercraft_route::Corner::Arc90 => exact && step.rem_euclid(2.0) == 0.0,
            _ => exact,
        };
        let angle = if exact { step * 45.0 } else { angle }.to_radians();
        let (ux, uy) = (angle.cos(), angle.sin());
        let along = |p: Point| (p.x - from.x) as f64 * ux + (p.y - from.y) as f64 * uy;
        let away = |p: Point| ((p.x - from.x) as f64 * uy - (p.y - from.y) as f64 * ux).abs();
        // It lets go a little further out than it catches, so the end does not flicker.
        let on_now = along(end) > 0.0 && away(end) < 2.0;
        let reach = if on_now { self.lining.reach } else { self.lining.reach * 3 / 4 };
        if !legal || away(raw) > reach as f64 || along(raw) <= 0.0 {
            return None;
        }
        let t = along(raw);
        let near = sch_snap::snap(from + pt((ux * t).round() as Coord, (uy * t).round() as Coord), grid);
        let at = match (exact, step.rem_euclid(4.0) as u8) {
            (true, 0) => pt(near.x, from.y),
            (true, 2) => pt(from.x, near.y),
            (true, _) => pt(near.x, from.y + (near.x - from.x) * if ux * uy > 0.0 { 1 } else { -1 }),
            (false, _) => {
                let t = (t / grid as f64).round() * grid as f64;
                from + pt((ux * t).round() as Coord, (uy * t).round() as Coord)
            }
        };
        (along(at) > 0.0).then_some((at, Guide { a: from, b: at, gap: None }))
    }

    /// The copper a click of the routing tool would start or end on, for its marker.
    pub(super) fn route_target(&self, raw: Point, tol: Coord) -> Option<Point> {
        if !matches!(self.tool, Tool::Route { .. }) || self.opts.paused {
            return None;
        }
        let (at, copper) = if self.live.is_some() {
            self.board_snap(raw, tol)
        } else {
            let (at, copper, _) = self.route_from(raw, tol)?;
            (at, copper)
        };
        copper.map(|_| at)
    }

    /// Whether the copper at `at` can be joined from `layer`. True where there is none to ask.
    pub(super) fn copper_reaches(&self, at: Point, layer: pcb::Layer) -> bool {
        let Some((index, b)) = self.board_index().and_then(|i| Some((i, self.session.project.boards.get(i)?))) else { return true };
        let layers = copper::layers(b);
        let (place, mut any) = (|l| copper::position(&layers, l), false);
        let joins = self.pick_cache(index, b).under(b, at, 0).filter(|c| c.0 == pcb::Layer::MultiLayer || place(c.0).is_some()).any(|(l, _, _, ends)| {
            any = true;
            let Some([from, to]) = ends else { return l == pcb::Layer::MultiLayer || l == layer };
            let (from, to) = (place(from), place(to));
            from.min(to) <= place(layer) && place(layer) <= from.max(to)
        });
        joins || !any
    }

    /// Where a click at `raw` starts a route: [`super::tools::route_start`], with the current layer
    /// first when copper on it is under the click, and the layer to start on. That is the current
    /// one where the copper found is on it, else the nearest signal layer the copper is on, shown
    /// ones first. None leaves it to `route_start_layer`: no copper, or it goes through a plane.
    pub(super) fn route_from(&self, raw: Point, tol: Coord) -> Option<(Point, Option<Option<String>>, Option<pcb::Layer>)> {
        let index = self.board_index()?;
        let b = self.session.project.boards.get(index)?;
        let (layers, now) = (copper::layers(b), self.layers.get(self.active_layer)?.id);
        let (cache, place) = (self.pick_cache(index, b), |l| copper::position(&layers, l));
        let here = place(now);
        // The copper at a point: its layer, its net, and the first and last position it is on.
        let copper_at = |q: Point, tol: Coord| -> Vec<_> {
            let on = cache.under(b, q, tol).filter(|c| self.can_pick(c.0) && (c.0 == pcb::Layer::MultiLayer || place(c.0).is_some()));
            on.map(|(l, net, _, ends)| {
                let [from, to] = ends.unwrap_or([l, l]).map(place);
                (l, net, from.zip(to).map_or((0, layers.len() - 1), |(a, z)| (a.min(z), a.max(z))))
            }).collect()
        };
        let reaches = |(first, last): (usize, usize), p: Option<usize>| p.is_some_and(|p| (first..=last).contains(&p));
        let mut under = copper_at(raw, 0);
        if under.is_empty() {
            under = copper_at(raw, tol);
        }
        let first = under.iter().any(|c| reaches(c.2, here));
        let missed = under.iter().any(|c| c.0 == pcb::Layer::MultiLayer && !reaches(c.2, here));
        let pull = |l| self.can_pick(l) && (!first || l == now || l == pcb::Layer::MultiLayer && !missed);
        let (at, net, line) = super::tools::route_start(b, raw, tol, prefs::board_grid(), &pull);
        let Some(name) = &net else { return Some((at, net, None)) };
        let mut found = copper_at(at, 0);
        found.retain(|c| pull(c.0) && c.1.and_then(|n| b.net_name(n)) == name.as_deref());
        if copper::plane(b, now).is_some() && found.iter().any(|c| c.2 == (0, layers.len() - 1)) {
            return Some((at, net, None));
        }
        let hidden = |l| self.layers.iter().any(|x| x.id == l && !x.visible);
        let signal = layers.iter().enumerate().filter(|(i, l)| copper::plane(b, **l).is_none() && found.iter().any(|c| reaches(c.2, Some(*i))));
        let near = signal.min_by_key(|(i, l)| (Some(*i) != here, hidden(**l), i.abs_diff(here.unwrap_or(0))));
        Some((at, net, near.map(|(_, l)| *l).or(line)))
    }

    /// Make the layer a route starts on the current one.
    pub(super) fn route_layer_current(&mut self, layer: Option<pcb::Layer>) {
        if let Some(i) = layer.and_then(|l| self.layers.iter().position(|x| x.id == l)) {
            self.active_layer = i;
        }
    }

    /// The boxes on board `index` near `at` to line up with, and the board's own. `skip` is what is
    /// being dragged, if anything is.
    fn board_near(&self, index: usize, b: &pcb::Board, at: Rect, skip: &[Id], pads: bool, net: Option<pcb::NetId>) -> Vec<Rect> {
        // A pour takes its shape from what is on the board, so only another pour lines up with it.
        let pours = skip.is_empty() || b.items.iter().any(|i| matches!(i.kind, pcb::Kind::Pour(_)) && skip.contains(&i.id));
        let mut near = self.pick_cache(index, b).nearby(b, &Nearby { at, span: self.lining.span, skip, on: &|l| self.can_pick(l), pads, net, pours });
        near.extend(Some(coppercraft_model::panel::outline_box(b)).filter(|r| net.is_none() && r.min.x < r.max.x));
        near
    }

    /// How far a guide pulls on the active board now, 0 with Snap To Axes off, and everything near
    /// `at` there is to line up with, less `skip`, each with what it is.
    pub(super) fn board_near_named(&self, index: usize, b: &pcb::Board, at: Rect, skip: Id) -> (Coord, Vec<(Rect, &'static str)>) {
        let o = super::board_props::snap();
        let reach = if o.axes { self.lining.reach.min(o.axis_range) } else { 0 };
        if reach == 0 {
            return (0, vec![]);
        }
        let mut near = self.pick_cache(index, b).nearby_named(b, &Nearby { at, span: self.lining.span, skip: &[skip], on: &|l| self.can_pick(l), pads: true, net: None, pours: true });
        near.extend(Some((coppercraft_model::panel::outline_box(b), "board edge")).filter(|(r, _)| r.min.x < r.max.x));
        (reach, near)
    }

    /// A board drag of the selection from `start` to `now` that the grid alone would move by
    /// `grid_by`: lined up with what is near.
    pub(super) fn board_drag_line(&self, ids: &[Id], start: Point, now: Point, grid_by: Point) -> Lined {
        let o = super::board_props::snap();
        let reach = if o.axes { self.lining.reach.min(o.axis_range) } else { 0 };
        let found = self.board_index().filter(|_| reach > 0).and_then(|i| Some((i, self.session.project.boards.get(i)?)));
        let Some((index, b)) = found else { return (grid_by, vec![]) };
        let parts = || b.components.iter().filter(|c| ids.contains(&c.id));
        let loose = ids.iter().filter_map(|id| self.board_item(index, id.0)).filter_map(|i| view::level_box(&i.kind));
        let Some(held) = parts().map(|c| commands::footprint_box(&c.footprint, &c.placement.xf())).chain(loose).reduce(|a, b| a.union(b)) else { return (grid_by, vec![]) };
        let by = now - start;
        let mut near = self.board_near(index, b, Rect { min: held.min + by, max: held.max + by }, ids, parts().next().is_none(), None);
        // The ends of tracks plugged into it come along.
        near.retain(|r| r.min != r.max || !held.contains(r.min));
        Rule { near: &near, reach, grid: super::board_props::step(), on_grid: false, pitch: false }.moved(held, by, grid_by)
    }

    /// Whether what the sheet tool in hand places lines up with other objects: `Some(true)` for what
    /// has pins or meets wires, which stays on the grid. Wires follow only what they connect to.
    fn sheet_lines(&self) -> Option<bool> {
        match (&self.st.tool, &self.tool) {
            (Some(t), _) => t.lines_up(),
            (None, Tool::PlacePart { .. } | Tool::Power { .. } | Tool::Label { .. }) => Some(true),
            _ => None,
        }
    }

    /// A sheet tool's point `at` (on the grid, on no hot spot) lined up with what is near `raw`.
    pub(super) fn sheet_line(&self, sheet: &sch::Sheet, raw: Point, at: Point) -> Lined {
        let reach = if self.ssnap.axes { self.lining.reach.min(prefs::elec_range_setting()) } else { 0 };
        let corner = self.corner_in_hand();
        let Some(on_grid) = self.sheet_lines().filter(|_| reach > 0 || corner.is_some()) else { return (at, vec![]) };
        let rule = |near| Rule { near, reach, grid: viewcmds::sheet_step(), on_grid, pitch: true };
        let look = |r: Rect| if reach > 0 { self.sheet_near(sheet, r, &[]) } else { vec![] };
        if let (None, Tool::PlacePart { part, rotation }) = (&self.st.tool, &self.tool) {
            let ghost = self.session.library.get(part).and_then(|p| self.pn_place_ghost(p, self.sch_part_placement(part, *rotation, at)));
            let Some(held) = ghost.map(|g| view::component_box(&g)) else { return (at, vec![]) };
            let (d, guides) = rule(&look(held)).moved(held, raw - at, Point::ZERO);
            return (at + d, guides);
        }
        if let Some(first) = corner.and_then(|c| c.first).filter(|f| *f == at || f.distance(raw) <= self.lining.reach as f64) {
            return (first, vec![]);
        }
        rule(&look(Rect::new(raw, raw))).corner(raw, &corner.unwrap_or(Corner { hold: Hold::Any, ..Corner::default() }))
    }

    /// The boxes of the parts, names and drawings of `sheet` near `at`, less `skip`.
    fn sheet_near(&self, sheet: &sch::Sheet, at: Rect, skip: &[Id]) -> Vec<Rect> {
        let room = at.inflate(self.lining.span);
        let near = |i: &&sch::Item| sheet_mark(&i.kind).is_none_or(|q| room.contains(q)) && !skip.contains(&i.id);
        let boxes = sheet.items.iter().map(|i| &**i).filter(near).filter(|i| sheet_kind(&i.kind).is_some()).map(view::sheet_item_box);
        boxes.filter(|r| room.intersects(r)).collect()
    }

    /// A sheet drag of the selection that the grid alone would move by `grid_by`, lined up.
    pub(super) fn sheet_drag_line(&self, sheet: &sch::Sheet, ids: &[Id], by: Point, grid_by: Point) -> Lined {
        let reach = if self.ssnap.axes { self.lining.reach.min(prefs::elec_range_setting()) } else { 0 };
        let held = || sheet.items.iter().filter(|i| ids.contains(&i.id)).filter_map(|i| Some((&**i, sheet_kind(&i.kind)?)));
        let Some(at) = held().filter(|_| reach > 0).map(|(i, _)| view::sheet_item_box(i)).reduce(|a, b| a.union(b)) else { return (grid_by, vec![]) };
        // Anything held that meets wires, a wire too, keeps all of it on the grid.
        let on_grid = held().count() < ids.len() || held().any(|(_, grid)| grid);
        let near = self.sheet_near(sheet, Rect { min: at.min + by, max: at.max + by }, ids);
        Rule { near: &near, reach, grid: viewcmds::sheet_step(), on_grid, pitch: true }.moved(at, by, grid_by)
    }

    /// The selection on the active board.
    pub(super) fn board_ids(&self) -> Vec<Id> {
        let index = self.board_index();
        self.session.selection.iter().filter_map(|s| if let Sel::Board { board, id } = *s { (Some(board) == index).then_some(Id(id)) } else { None }).collect()
    }

    /// Draw the lines something lined up with, and the size of equal gaps.
    pub(super) fn draw_lines_up(&self, p: &egui::Painter, xf: &view::Xf, guides: &[Guide]) {
        let (line, text) = if self.kind() == DocKind::Pcb { (view::on_board(Color32::from_rgb(0xFF, 0x4F, 0xD8)), view::on_board(Color32::from_rgb(0xFF, 0x8F, 0xE6))) } else { (Color32::from_rgb(0xD4, 0x24, 0x9F), Color32::from_rgb(0xB0, 0x15, 0x7F)) };
        let pen = Stroke::new(1.2, line);
        for g in guides {
            let (mut a, mut b) = (xf.p(g.a), xf.p(g.b));
            let along = (b - a).normalized();
            let Some(gap) = g.gap else {
                (a, b) = (a - along * 24.0, b + along * 24.0);
                p.extend(Shape::dashed_line(&[a, b], pen, 4.0, 4.0));
                continue;
            };
            // Clear of the objects: under a row, right of a column.
            let off = if along.x.abs() > 0.5 { vec2(0.0, 14.0) } else { vec2(14.0, 0.0) };
            (a, b) = (a + off, b + off);
            let tick = along.rot90() * 6.0;
            for ends in [[a, b], [a - tick, a + tick], [b - tick, b + tick]] {
                p.line_segment(ends, pen);
            }
            let side = if off.x == 0.0 { Align2::CENTER_TOP } else { Align2::LEFT_CENTER };
            p.text(a.lerp(b, 0.5) + off.normalized() * 8.0, side, super::panels::len_text(gap, self.units_mm), FontId::proportional(12.0), text);
        }
    }

    /// The length and angle of the edge being drawn to `at`, beside the pointer.
    pub(super) fn draw_edge_size(&self, p: &egui::Painter, xf: &view::Xf, at: Point) {
        let Some(d) = self.corner_in_hand().and_then(|c| c.last).map(|l| at - l).filter(|d| *d != Point::ZERO) else { return };
        let angle = (d.y as f64).atan2(d.x as f64).to_degrees().rem_euclid(180.0);
        let angle = format!("{angle:.1}");
        let text = format!("{} · {}°", super::panels::len_text((d.x as f64).hypot(d.y as f64) as Coord, self.units_mm), angle.trim_end_matches(".0"));
        draw_tag(p, xf.p(at) + vec2(16.0, -34.0), text);
    }
}

/// A few words in a dark box, its top left corner at `at`.
pub(super) fn draw_tag(p: &egui::Painter, at: egui::Pos2, text: String) {
    let words = p.layout_no_wrap(text, FontId::proportional(12.0), Color32::WHITE);
    let r = egui::Rect::from_min_size(at, words.size() + vec2(12.0, 8.0));
    p.rect_filled(r, 4.0, Color32::from_rgb(0x2A, 0x30, 0x3A));
    p.galley(r.min + vec2(6.0, 4.0), words, Color32::WHITE);
}

impl SchTool {
    /// Whether what this places lines up with other objects (see [`Shell::sheet_lines`]).
    fn lines_up(&self) -> Option<bool> {
        match self {
            Self::Port | Self::SheetSymbol | Self::SheetFrom { .. } | Self::HarnessConnector => Some(true),
            Self::Text | Self::Parameter | Self::Graphic { .. } => Some(false),
            Self::Draw { .. } => Some(self.has_grid_draw()),
            _ => None,
        }
    }
}

/// Whether a sheet object is one others line up with, and whether it must stay on the grid.
fn sheet_kind(k: &sch::Kind) -> Option<bool> {
    use sch::Kind;
    match k {
        Kind::Component(_) | Kind::NetLabel(_) | Kind::PowerPort(_) | Kind::Port(_) | Kind::SheetSymbol(_) | Kind::HarnessConnector(_) | Kind::ParameterSet(_) | Kind::Blanket(_) => Some(true),
        Kind::Text(_) | Kind::Shape(_) | Kind::TextFrame(_) | Kind::Image(_) | Kind::CompileMask { .. } => Some(false),
        Kind::Wire { .. } | Kind::Bus { .. } | Kind::SignalHarness { .. } | Kind::BusEntry { .. } | Kind::Junction { .. } | Kind::NoErc { .. } => None,
    }
}

/// Where a small object is, so its words are measured only when it is near.
fn sheet_mark(k: &sch::Kind) -> Option<Point> {
    match k {
        sch::Kind::NetLabel(l) => Some(l.at),
        sch::Kind::PowerPort(p) => Some(p.at),
        _ => None,
    }
}

#[cfg(test)]
#[path = "lining_tests.rs"]
mod tests;
