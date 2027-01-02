//! The board editor's Selection Filter, Snap Options and visible grid (shown by `board_panel`).
//! They are app-wide, like Altium's, and are read by picking, box selection, snapping and the
//! canvas grid.

use super::sel_filter::{self, on};
use super::Shell;
use crate::view;
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::{Id, pcb};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU16, AtomicU32, Ordering::Relaxed};

/// The Selection Filter buttons, in Altium's order. A bit of [`filter`] per button.
pub const OBJECTS: [&str; 13] = ["Components", "3D Bodies", "Keepouts", "Tracks", "Arcs", "Pads", "Vias", "Regions", "Polygons", "Fills", "Texts", "Rooms", "Other"];
pub const ALL: u16 = sel_filter::all(OBJECTS.len());
pub(super) static FILTER: AtomicU16 = AtomicU16::new(ALL);

/// What Snap To Objects snaps to, as buttons in the snap options. A bit of [`Snap::kinds`] each.
pub const SNAP_KINDS: [&str; 9] = ["Pads", "Vias", "Tracks", "Arcs", "Regions", "Polygons", "Fills", "Board Outline", "Components"];
pub const ALL_KINDS: u16 = sel_filter::all(SNAP_KINDS.len());
pub(super) static KINDS: AtomicU16 = AtomicU16::new(ALL_KINDS);

#[cfg(test)]
thread_local! {
    /// One test's own filter: [`FILTER`] is shared with the tests that run beside it.
    pub(super) static ONLY: std::cell::Cell<Option<u16>> = const { std::cell::Cell::new(None) };
    /// One test's own Snap settings, for the same reason.
    pub(super) static SNAP_ONLY: std::cell::Cell<Option<Snap>> = const { std::cell::Cell::new(None) };
}

/// The Selection Filter: bit `i` on means objects of `OBJECTS[i]` can be picked.
pub fn filter() -> u16 {
    #[cfg(test)]
    if let Some(f) = ONLY.get() {
        return f;
    }
    FILTER.load(Relaxed)
}

/// The Selection Filter button a board item belongs to (an index into [`OBJECTS`]).
pub fn object_of(k: &pcb::Kind) -> usize {
    use pcb::Kind::*;
    let keepout = |l: &pcb::Layer| *l == pcb::Layer::KeepOut;
    match k {
        Track { layer, .. } | Arc { layer, .. } | Fill { layer, .. } | Region { layer, .. } if keepout(layer) => 2,
        Region { kind: pcb::RegionKind::KeepOut, .. } => 2,
        Track { .. } => 3,
        Arc { .. } => 4,
        Pad(_) => 5,
        Via(_) => 6,
        Region { .. } => 7,
        Pour(_) => 8,
        Fill { .. } => 9,
        Text(_) => 10,
        Dimension(_) => 12,
    }
}

/// Whether the filter `f` lets through a board object of kind `k`, or a whole part for `None`.
pub fn lets(f: u16, k: Option<&pcb::Kind>) -> bool {
    on(f, k.map_or(0, object_of))
}

/// Snap Options and Snapping Distance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snap {
    pub grids: bool,
    pub axes: bool,
    pub objects: bool,
    /// How far from a pad, via or track end the cursor jumps onto it.
    pub distance: Coord,
    /// How far from a pad, via or track end in x or y the cursor lines up with it (Snap To Axes).
    pub axis_range: Coord,
    /// Which of [`SNAP_KINDS`] Snap To Objects snaps to.
    pub kinds: u16,
}

static GRIDS: AtomicBool = AtomicBool::new(true);
static AXES: AtomicBool = AtomicBool::new(true);
static OBJECTS_ON: AtomicBool = AtomicBool::new(true);
/// 8 mil and 20 mil, Altium's defaults.
static DISTANCE: AtomicI64 = AtomicI64::new(203_200);
static AXIS_RANGE: AtomicI64 = AtomicI64::new(508_000);

pub fn snap() -> Snap {
    #[cfg(test)]
    if let Some(s) = SNAP_ONLY.get() {
        return s;
    }
    Snap { grids: GRIDS.load(Relaxed), axes: AXES.load(Relaxed), objects: OBJECTS_ON.load(Relaxed), distance: DISTANCE.load(Relaxed), axis_range: AXIS_RANGE.load(Relaxed), kinds: KINDS.load(Relaxed) }
}

pub(super) fn set_snap(s: Snap) {
    GRIDS.store(s.grids, Relaxed);
    AXES.store(s.axes, Relaxed);
    OBJECTS_ON.store(s.objects, Relaxed);
    DISTANCE.store(s.distance, Relaxed);
    AXIS_RANGE.store(s.axis_range, Relaxed);
}

/// The step board points snap to: the board grid, or 1 nm with Snap To Grids off.
pub fn step() -> Coord {
    if snap().grids { super::prefs::board_grid() } else { 1 }
}

impl Snap {
    /// The pad, via or track end `raw` snaps onto: one under the pointer first, else within the
    /// pick tolerance or snap distance, nearest first, on the layers `seen` lets through. None with
    /// Snap To Objects off.
    pub fn object(&self, b: &pcb::Board, raw: Point, tol: Coord, seen: &dyn Fn(pcb::Layer) -> bool) -> Option<(Point, Option<pcb::NetId>)> {
        self.object_but(b, raw, tol, &[], seen)
    }

    /// As [`Snap::object`], never onto the items and parts `moving` being dragged, nor onto the
    /// ends of tracks plugged into them, which come along.
    pub fn object_but(&self, b: &pcb::Board, raw: Point, tol: Coord, moving: &[Id], seen: &dyn Fn(pcb::Layer) -> bool) -> Option<(Point, Option<pcb::NetId>)> {
        self.object_where(b, raw, tol, Some(moving), seen)
    }

    /// The pad, via or track end `raw` snaps onto for the Via tool: a pad's centre pulls only
    /// within the snapping distance (`tol` or [`Snap::distance`]), not across the whole pad.
    pub fn object_via(&self, b: &pcb::Board, raw: Point, tol: Coord, seen: &dyn Fn(pcb::Layer) -> bool) -> Option<(Point, Option<pcb::NetId>)> {
        self.object_where(b, raw, tol, None, seen)
    }

    fn object_where(&self, b: &pcb::Board, raw: Point, tol: Coord, moving: Option<&[Id]>, seen: &dyn Fn(pcb::Layer) -> bool) -> Option<(Point, Option<pcb::NetId>)> {
        if !self.objects {
            return None;
        }
        // Pads, vias and track ends, less the kinds turned off.
        let kind = |i: usize| on(self.kinds, i);
        let pads_by_half = moving.is_some();
        let moving: std::collections::HashSet<Id> = moving.unwrap_or(&[]).iter().copied().collect();
        let still = |id: Id| !moving.contains(&id);
        let reach = tol.max(self.distance);
        // Asked on every frame of a drag: how far off a thing is comes first, as it leaves out most.
        let near = |c: Point, half: Coord| raw.distance(c) <= half.max(reach) as f64;
        let held = std::cell::LazyCell::new(|| if moving.is_empty() { vec![] } else { view::anchors(b, &|id| !still(id), &|_| true) });
        let loose = |p: Point, net| !held.iter().any(|(c, half, n)| *n == net && c.distance(p) <= *half as f64);
        let mut all = if kind(0) {
            let half = |h: Coord| if pads_by_half { h } else { 0 };
            view::pads_near(b, &still, seen, Some((raw, reach))).into_iter().map(|(c, h, n)| (c, half(h), n)).collect()
        } else {
            vec![]
        };
        for i in &b.items {
            let there = || still(i.id) && seen(view::layer_of(&i.kind));
            match &i.kind {
                pcb::Kind::Via(v) if kind(1) && near(v.at, v.diameter / 2) && there() => all.push((v.at, v.diameter / 2, i.net)),
                pcb::Kind::Track { a, b, width, .. } if kind(2) => all.extend([*a, *b].into_iter().filter(|p| near(*p, width / 2) && there() && loose(*p, i.net)).map(|p| (p, width / 2, i.net))),
                _ => {}
            }
        }
        all.into_iter().filter(|(c, half, _)| near(*c, *half)).min_by_key(|(c, half, _)| (raw.distance(*c) > *half as f64, raw.distance(*c) as i64)).map(|(c, _, n)| (c, n))
    }

    /// Where a point on no object goes: the grid point (Snap To Grids).
    pub fn free(&self, raw: Point, grid: Coord) -> Point {
        if self.grids { super::tools::snap(raw, grid) } else { raw }
    }
}

pub(super) static FINE: AtomicBool = AtomicBool::new(true);
pub(super) static COARSE: AtomicBool = AtomicBool::new(true);
pub(super) static MULT: AtomicU32 = AtomicU32::new(5);
pub(super) const MULTS: [u32; 4] = [2, 5, 10, 20];

/// The visible grid steps in mils (the canvas unit): fine at the snap grid, coarse at a multiple of it.
pub fn visible() -> (Option<f32>, Option<f32>) {
    let g = super::prefs::board_grid() as f32 / view::NM_PER_MIL;
    (FINE.load(Relaxed).then_some(g), COARSE.load(Relaxed).then_some(g * MULT.load(Relaxed) as f32))
}

/// View > Grids > Toggle Visible Grid: hide both grids, or show both again. Returns whether they show.
pub fn toggle_visible() -> bool {
    let on = !(FINE.load(Relaxed) || COARSE.load(Relaxed));
    FINE.store(on, Relaxed);
    COARSE.store(on, Relaxed);
    on
}

/// View > Grids > Toggle Snap Grid: Snap To Grids on or off. Returns whether it is on.
pub fn toggle_snap_grids() -> bool {
    !GRIDS.fetch_xor(true, Relaxed)
}

/// The buttons that choose what Snap To Objects snaps to.
fn snap_kinds(ui: &mut egui::Ui) {
    sel_filter::buttons_for(ui, &SNAP_KINDS, &KINDS, "Whether Snap To Objects snaps to");
}

/// The snap options on their own (Tool Bar > Snapping > Snap Options), usable with a tool active.
pub fn snap_options(ui: &mut egui::Ui) {
    let mut s = snap();
    let mut changed = ui.checkbox(&mut s.grids, "Snap To Grids").changed();
    changed |= ui.checkbox(&mut s.axes, "Snap To Axes").on_hover_text("Line up with a nearby pad, via or track end in x or y").changed();
    changed |= ui.checkbox(&mut s.objects, "Snap To Objects").on_hover_text("Jump onto the centres, ends, corners and edges of objects").changed();
    if changed {
        set_snap(s);
    }
    ui.add_enabled_ui(s.objects, snap_kinds);
}

/// Snap To Objects on or off (Shift+E). Returns whether it is on.
pub fn toggle_snap_objects() -> bool {
    !OBJECTS_ON.fetch_xor(true, Relaxed)
}

/// Snap To Axes on or off. Returns whether it is on.
pub fn toggle_snap_axes() -> bool {
    !AXES.fetch_xor(true, Relaxed)
}

impl Shell {
    /// What is under `raw` on the active board that the filter `f` lets through, in picking order.
    pub(super) fn board_under(&self, raw: Point, tol: Coord, f: u16) -> Vec<view::Under> {
        let Some((index, b)) = self.board_index().and_then(|i| Some((i, self.session.project.boards.get(i)?))).filter(|_| !self.plan_on()) else { return vec![] };
        let cache = self.pick_cache(index, b);
        let looks = super::panels::layer_looks(&self.layers, self.active_layer, &self.pn.show);
        view::under(b, raw, tol, &view::Look { cache: &cache, active: self.layers.get(self.active_layer).map(|l| l.id), shown: &|l| self.can_pick(l), single: self.pn.show.single, looks: &looks, drawn: &|k| self.pn.show.kinds[view::object_kind(k)], on: &|k| lets(f, k) })
    }

    /// What picking keeps about board `index`, up to date.
    pub(super) fn pick_cache(&self, index: usize, b: &pcb::Board) -> std::cell::RefMut<'_, view::BoardPickCache> {
        let mut cache = self.board_pick_cache.borrow_mut();
        let mark = self.flats.mark(self.session.edits);
        if !cache.is_of(mark, index) {
            // Text is picked where its words are drawn.
            let own = coppercraft_model::panel::own_text(&self.session.project, index);
            cache.update(mark, index, own.as_ref().unwrap_or(b));
        }
        cache
    }

    /// Item `id` of board `index`, without going through every object of the board.
    pub(super) fn board_item(&self, index: usize, id: u64) -> Option<&pcb::Item> {
        let b = self.session.project.boards.get(index)?;
        self.pick_cache(index, b).item(b, id)
    }

    /// The board item or part under `raw` that `want` accepts first, whatever the filter says.
    pub(super) fn board_find<T>(&self, raw: Point, tol: Coord, want: impl Fn(&pcb::Board, u64) -> Option<T>) -> Option<T> {
        let b = self.session.project.boards.get(self.board_index()?)?;
        self.board_under(raw, tol, ALL).into_iter().filter(|u| u.item.is_none()).find_map(|u| want(b, u.id))
    }

    /// Dev hook from COPPERCRAFT_PANELS: `bp:off=Vias+Tracks` turns Selection Filter buttons off,
    /// `bp:axes` turns Snap To Axes on, `bp:nogrids` turns Snap To Grids off.
    pub(super) fn bp_dev(&mut self, arg: &str) {
        match arg.split_once('=') {
            Some(("off", list)) => {
                for name in list.split('+') {
                    if let Err(e) = sel_filter::turn_off(&OBJECTS, &FILTER, name) {
                        self.messages.push(format!("bp: {e}"));
                    }
                }
            }
            None if arg == "axes" => AXES.store(true, Relaxed),
            None if arg == "nogrids" => GRIDS.store(false, Relaxed),
            _ => self.messages.push(format!("bp: unknown dev hook {arg}")),
        }
    }

    /// The board's own Properties fields: a PCB with nothing selected and the Select tool.
    pub(super) fn bp_active(&self) -> bool {
        self.kind() == super::DocKind::Pcb && self.session.selection.is_empty() && self.tool == super::tools::Tool::Select && self.st.tool.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::geom::pt;

    fn board() -> pcb::Board {
        let via = pcb::Via { at: pt(1_000_000, 2_000_000), diameter: 600_000, hole: 300_000, from: pcb::Layer::Copper(0), to: pcb::Layer::Copper(1), mask: Default::default() };
        let mut b = pcb::Board::default();
        b.items.push(pcb::Item { id: coppercraft_model::Id(1), origin: None, net: None, kind: pcb::Kind::Via(via) }.into());
        b.items.push(pcb::Item { id: coppercraft_model::Id(2), origin: None, net: None, kind: pcb::Kind::Track { layer: pcb::Layer::Copper(0), a: pt(5_000_000, 0), b: pt(9_000_000, 0), width: 250_000 } }.into());
        b
    }

    #[test]
    fn the_filter_gates_clicks() {
        let b = board();
        let vias = 1 << 6;
        let mut cache = view::BoardPickCache::default();
        cache.update(0, 0, &b);
        let pick = |f: u16| view::under(&b, pt(1_000_000, 2_000_000), 10_000, &view::Look { cache: &cache, active: None, shown: &|_| true, single: false, looks: &[], drawn: &|_| true, on: &|k| lets(f, k) }).first().map(|u| u.id);
        assert_eq!(pick(ALL), Some(1));
        assert_eq!(pick(ALL & !vias), None);
    }

    #[test]
    fn snap_options_change_where_points_land() {
        let b = board();
        let s = Snap { grids: true, axes: false, objects: true, distance: 203_200, axis_range: 508_000, kinds: ALL_KINDS };
        let raw = pt(1_400_000, 2_100_000);
        assert_eq!(s.object(&b, raw, 10_000, &|_| true).map(|o| o.0), None, "0.41 mm away is past 8 mil and the via's half size");
        assert_eq!(Snap { distance: 500_000, ..s }.object(&b, raw, 10_000, &|_| true).map(|o| o.0), Some(pt(1_000_000, 2_000_000)));
        assert_eq!(Snap { objects: false, distance: 500_000, ..s }.object(&b, raw, 10_000, &|_| true), None);
        assert_eq!(s.free(raw, 250_000), pt(1_500_000, 2_000_000));
        assert_eq!(Snap { grids: false, ..s }.free(raw, 250_000), raw);
    }

    #[test]
    fn keepouts_and_copper_sort_apart() {
        let t = |layer| pcb::Kind::Track { layer, a: pt(0, 0), b: pt(1, 0), width: 1 };
        assert_eq!(OBJECTS[object_of(&t(pcb::Layer::KeepOut))], "Keepouts");
        assert_eq!(OBJECTS[object_of(&t(pcb::Layer::Copper(0)))], "Tracks");
    }
}
