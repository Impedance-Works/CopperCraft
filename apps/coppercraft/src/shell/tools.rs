//! Interactive tools: parts, wires, power ports, net labels and junctions on sheets; routing and
//! vias on boards; select, move, rotate and delete on both. Every change is an engine command.

mod draw;
mod drag;
pub(super) use drag::LengthFeedback;

use super::{DocKind, Shell};
use crate::view::{self, on_board};
use coppercraft_engine::Sel;
use coppercraft_model::geom::{Coord, Placement, Point, pt};
use coppercraft_model::{pcb, sch};
use egui::{Align2, Color32, FontId, Shape, Stroke};
use serde_json::{Value, json};

/// 100 mil, the schematic snap grid.
#[cfg(test)]
const SHEET_GRID: Coord = 2_540_000;
/// 0.25 mm, the board snap grid.
#[cfg(test)]
const BOARD_GRID: Coord = 250_000;
/// How near (in screen pixels) the cursor must be to pick an object or snap to a pad.
pub(super) const PICK_PX: f32 = 8.0;

/// What a board click for a reference point is for: Copy, Cut, or Align on an axis (shell/boardpaste.rs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ref {
    Copy,
    Cut,
    AlignH,
    AlignV,
}

impl Ref {
    /// The `edit.align` mode this reference point runs, if it is Align's.
    pub fn align_mode(self) -> Option<&'static str> {
        match self {
            Ref::AlignH => Some("hcenter"),
            Ref::AlignV => Some("vcenter"),
            _ => None,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Ref::Copy => "Copy",
            Ref::Cut => "Cut",
            Ref::AlignH => "Align Horizontal Centers",
            Ref::AlignV => "Align Vertical Centers",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Ref::Copy | Ref::Cut => "Copy Reference",
            Ref::AlignH => "Align Horizontal Centers: click the reference point",
            Ref::AlignV => "Align Vertical Centers: click the reference point",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Tool {
    Select,
    PlacePart { part: String, rotation: f64 },
    Wire { points: Vec<Point> },
    Power { net: String, style: Option<sch::PowerStyle> },
    Label { text: String },
    Junction,
    /// No ERC: a click on a pin marks it as deliberately unconnected.
    NoErc,
    Route { points: Vec<Point>, net: Option<String>, layer: u8 },
    Via,
    /// Pasting: the clipboard JSON follows the cursor until a click drops it.
    Paste { clip: Value },
    /// Board shape: two corners of a rectangle, or the corners of a polygon.
    Shape { points: Vec<Point>, rect: bool },
    /// Polygon pour: its corners so far.
    Pour { points: Vec<Point> },
    /// A silkscreen string.
    Text,
    /// A mounting hole.
    Hole,
    /// Differential pair routing: the first part, pair name and pad clicked.
    DiffPair { from: Option<(String, String, Point)> },
    /// Arrange Within Rectangle: the first corner once clicked.
    Arrange { corner: Option<Point> },
    /// Fill, Solid Region, cutouts and keepouts (shell/areas.rs): the corners so far.
    Area { kind: super::areas::Area, points: Vec<Point> },
    /// Board Copy, Cut or Align waiting for its reference point (shell/boardpaste.rs).
    Reference { kind: Ref },
    /// Board Paste Array: the circle's centre once clicked (circular arrays).
    Array { clip: Value, center: Option<Point> },
    /// Via stitching's area: the first corner once clicked (shell/stitching.rs).
    StitchArea { first: Option<Point> },
    /// Place > Pad Array on a board: the click puts the array down (shell/pad_array.rs).
    PadArray,
    /// Place > Dimension: the points clicked so far (shell/dimtool.rs).
    Dimension { points: Vec<Point> },
    /// Pads, arcs, origin, Select Net, Unroute and Edit Board Shape (shell/board_edit.rs).
    Edit(super::board_edit::Edit),
    /// Interactive differential pair routing (shell/live_pair.rs).
    Pair,
    /// Break Track, Drag Track End, Slice Tracks and Move Component: the first pick (shell/trackedit.rs).
    Track { op: super::trackedit::Op, from: Option<(Point, u64)> },
    /// Lasso Select: the corners clicked so far (shell/selmore.rs).
    Lasso { points: Vec<Point> },
    /// Inside Area, Outside Area and Toggle Selection on a board: which of `AREAS`, and the first corner (shell/selmore.rs).
    Pick { area: usize, corner: Option<Point> },
    /// Interactive (Diff Pair) Length Tuning (shell/tune_tool.rs).
    Tune(Box<super::tune_tool::Tune>),
    /// Board Planning Mode's split line and move board shape tools (shell/planning.rs).
    Plan(super::planning::PlanTool),
}

/// Tool options the Properties panel edits, kept between uses.
pub struct Opts {
    pub power_net: String,
    pub label: String,
    increment_label: bool,
    /// Font and justification for the next net labels; None uses the default or the pin rule.
    label_font: coppercraft_model::pcb::TextFont,
    pub(super) label_justify: Option<sch::Justify>,
    /// Width and colour for the next wires, from the Tab-pause Properties (Small and the theme colour by default).
    wire_width: String,
    wire_color: String,
    pub width: String,
    /// Via tool sizes as typed; empty follows the RoutingVias rule for the net under the pointer.
    pub via_diameter: String,
    pub via_hole: String,
    pub search: String,
    /// The route width was typed in, so it no longer follows the Width rule.
    pub width_set: bool,
    /// Via (diameter, hole) chosen while routing (Shift+V); None follows the Routing Via rule.
    pub route_via: Option<(Coord, Coord)>,
    /// The board the via sizes were picked on; another board follows its own rule.
    pub via_board: Option<usize>,
    /// Choose Via Size opened from the Via tool.
    pub via_size_pick: Option<super::size_pick::SizePick>,
    /// The rule's via size last looked up; see `via_rule_size`.
    pub via_rule: std::cell::RefCell<Option<super::via_pick::RuleSize>>,
    /// Routing corner style, an index into boardtools::CORNERS.
    pub corner: u8,
    /// Space while routing: the other leg of each corner comes first.
    pub route_flip: bool,
    /// Routing arc radius (comma and period); None is four track widths.
    pub arc_radius: Option<coppercraft_model::geom::Coord>,
    /// The part being placed goes on the bottom side (L) / is mirrored in x, y (X, Y).
    pub bottom: bool,
    pub mirror: (bool, bool),
    pub corner_radius: String,
    pub pour_net: Option<String>,
    pub text: String,
    pub text_height: String,
    pub text_rotation: f64,
    pub hole: String,
    /// The designator being dragged on its own (instead of the selection).
    pub drag_text: Option<String>,
    /// Where the last plain click was and what it picked: a second click there takes the next object.
    pub last_pick: Option<(Point, Sel)>,
    /// Tab was pressed while placing: put the cursor in the tool's name field.
    pub focus: bool,
    /// P,P: the Components search takes the keyboard on its next draw.
    pub search_focus: bool,
    /// Tab paused the tool to edit its Properties (pause.rs).
    pub paused: bool,
    /// Where the pointer was last on the drawing: the tool stays there while paused.
    pub pointer: Option<Point>,
    /// The copper layer picked for the track while paused.
    pub paused_layer: Option<u8>,
    /// Routing conflict mode, an index into live_route::MODES.
    pub route_mode: u8,
    /// Sizes and choices for the next differential pairs.
    pub pair: super::live_pair::Kept,
    /// Move Selection (M,S) is armed: the next drag moves objects without dragging their wires along.
    pub plain_move: bool,
    /// Move or Move Selection (M,M and M,S): 1 waits for the click that picks what to move, 2 carries it until the next click.
    pub carry: u8,
    /// Whether the live drag preview was drawn as a plain move.
    pub preview_plain: bool,
    /// Whether Alt was held for the preview on show.
    pub preview_alt: bool,
    /// A drag offset whose push was refused: the preview keeps the last offset that worked.
    pub drag_refused: Option<Point>,
    /// Net length changes or why a linked bump drag is blocked, while one is held.
    pub drag_feedback: Option<drag::LengthFeedback>,
    /// The same after the drop, with when it was made, until it fades.
    pub drag_drop_feedback: Option<(drag::LengthFeedback, std::time::Instant)>,
    /// Shift is held over the canvas.
    pub shift: bool,
    /// Alt is held: a drag of one half of a pair leaves the other.
    pub alt: bool,
    /// Where a box selection on the board started (a drag that began on nothing).
    pub boxsel: Option<super::boxsel::BoxSel>,
    /// Ctrl (Cmd on a Mac) held, set each frame: a box toggles what it takes.
    pub ctrl: bool,
    /// The list of what the last click could have meant.
    pub pick_list: Option<super::pick_list::PickList>,
    /// The press-and-hold that opens the list of what is under the pointer.
    pub hold: super::pick_list::Hold,
}

impl Default for Opts {
    fn default() -> Self {
        Self { power_net: "GND".into(), label: "NET1".into(), increment_label: false, label_font: Default::default(), label_justify: Default::default(), wire_width: "Small".into(), wire_color: String::new(), width: "0.25mm".into(), via_diameter: String::new(), via_hole: String::new(), search: String::new(), width_set: false, route_via: None, via_board: None, via_size_pick: None, via_rule: Default::default(), corner: 0, route_flip: false, arc_radius: None, bottom: false, mirror: (false, false), corner_radius: "0mm".into(), pour_net: None, text: "TEXT".into(), text_height: "1mm".into(), text_rotation: 0.0, hole: "3.2mm".into(), drag_text: None, last_pick: None, focus: false, search_focus: false, paused: false, pointer: None, paused_layer: None, route_mode: 0, pair: Default::default(), plain_move: false, shift: false, alt: false, carry: 0, preview_plain: false, preview_alt: false, drag_refused: None, drag_feedback: None, drag_drop_feedback: None, boxsel: None, ctrl: false, pick_list: None, hold: Default::default() }
    }
}

impl Opts {
    /// Leave the Tab pause and discard any focus request the Properties panel has yet to consume.
    pub(super) fn resume(&mut self) -> bool {
        let was_paused = std::mem::take(&mut self.paused);
        self.paused_layer = None;
        if was_paused {
            self.focus = false;
        }
        was_paused
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Click {
    Left,
    Right,
    Double,
    /// Ctrl+click: highlight the net under the cursor.
    Ctrl,
}

// ---- pure geometry, unit tested below

pub use coppercraft_engine::sch_snap::snap;

/// The points after `a` of a wire to `b`: horizontal first, then vertical.
#[cfg(test)]
pub fn l_path(a: Point, b: Point) -> Vec<Point> {
    if a.x == b.x || a.y == b.y { vec![b] } else { vec![pt(b.x, a.y), b] }
}

/// Drop repeated points and the middle of straight runs.
pub fn tidy(points: &[Point]) -> Vec<Point> {
    let mut out: Vec<Point> = vec![];
    for &q in points {
        if out.last() == Some(&q) {
            continue;
        }
        if out.len() >= 2 {
            let (a, b) = (out[out.len() - 2], out[out.len() - 1]);
            if (b - a).cross(q - b) == 0 && (b - a).dot(q - b) > 0 {
                out.pop();
            }
        }
        out.push(q);
    }
    out
}

pub(super) fn xy(points: &[Point]) -> Value {
    json!(points.iter().map(|q| [q.x, q.y]).collect::<Vec<_>>())
}

pub(super) fn len(s: &str) -> Option<Coord> {
    serde_json::from_value::<coppercraft_engine::commands::Len>(json!(s)).ok().map(|l| l.0)
}

impl Tool {
    pub fn name(&self) -> &'static str {
        match self {
            Tool::Select => "Select",
            Tool::PlacePart { .. } => "Place Part",
            Tool::Wire { .. } => "Wire",
            Tool::Power { .. } => "Power Port",
            Tool::Label { .. } => "Net Label",
            Tool::Junction => "Junction",
            Tool::NoErc => "No ERC",
            Tool::Route { .. } => "Interactive Routing",
            Tool::Via => "Via",
            Tool::Paste { .. } => "Paste",
            Tool::Shape { .. } => "Board Shape",
            Tool::Pour { .. } => "Polygon Pour",
            Tool::Text => "String",
            Tool::Hole => "Hole",
            Tool::DiffPair { .. } => "Auto Route Pair",
            Tool::Pair => "Interactive Differential Pair Routing",
            Tool::Arrange { .. } => "Arrange Within Rectangle",
            Tool::Area { kind, .. } => kind.name(),
            Tool::Edit(e) => e.name(),
            Tool::Reference { kind } => kind.name(),
            Tool::Array { .. } => "Paste Array",
            Tool::StitchArea { .. } => "Stitching Area",
            Tool::PadArray => "Pad Array",
            Tool::Dimension { .. } => "Dimension",
            Tool::Track { op, .. } => op.name(),
            Tool::Lasso { .. } => "Lasso Select",
            Tool::Pick { area, .. } => super::selmore::AREAS[*area].1,
            Tool::Tune(t) => t.name(),
            Tool::Plan(t) => t.name(),
        }
    }
}

fn power_style(net: &str, style: Option<sch::PowerStyle>) -> sch::PowerStyle {
    style.unwrap_or_else(|| {
        if net.to_ascii_uppercase().contains("GND") { sch::PowerStyle::PowerGround } else { sch::PowerStyle::Bar }
    })
}

impl Shell {
    pub(super) fn sheet_index(&self) -> Option<usize> {
        self.docs.get(self.active)?.sheet()
    }

    pub(super) fn board_index(&self) -> Option<usize> {
        self.docs.get(self.active)?.board()
    }

    /// The board a project command acts on: the board in front, or the board of the report in front.
    pub(super) fn command_board(&self) -> Option<usize> {
        self.board_index().or_else(|| {
            let doc = self.docs.get(self.active)?;
            self.dr_is(self.active).then(|| self.check_reports.get(doc.page.report()?).filter(|r| !r.erc).map(|r| r.board)).flatten()
        })
    }

    /// Commands the tools own. Returns false for anything else (and for a tool in the wrong editor).
    pub(super) fn tool_command(&mut self, command: &str) -> bool {
        if self.edit_tool(command) {
            return true;
        }
        if self.tool_key(command) || self.board_tool(command) || self.pair_tool(command) || self.tune_tool(command) || self.area_tool(command) || self.stitch_command(command) || self.pad_array_command(command) || self.dim_tool(command) || self.align_command(command) || self.panelize_command(command) || self.outputs_command(command) || self.track_command(command) || self.selmore_command(command) || self.part_action(command) {
            return true;
        }
        let (sheet, board) = (self.sheet_index().is_some(), self.board_index().is_some());
        let tool = match command {
            "sch.place.wire" if sheet => Tool::Wire { points: vec![] },
            "sch.place.power_port" if sheet => Tool::Power { net: self.opts.power_net.clone(), style: None },
            "sch.place.power.gnd" if sheet => Tool::Power { net: "GND".into(), style: Some(sch::PowerStyle::PowerGround) },
            "sch.place.power.vcc" if sheet => Tool::Power { net: "VCC".into(), style: Some(sch::PowerStyle::Bar) },
            "sch.place.power.plus_12" if sheet => Tool::Power { net: "+12".into(), style: Some(sch::PowerStyle::Bar) },
            "sch.place.power.plus_5" if sheet => Tool::Power { net: "+5".into(), style: Some(sch::PowerStyle::Bar) },
            "sch.place.power.plus_3v3" if sheet => Tool::Power { net: "+3.3".into(), style: Some(sch::PowerStyle::Bar) },
            "sch.place.power.minus_5" if sheet => Tool::Power { net: "-5".into(), style: Some(sch::PowerStyle::Bar) },
            "sch.place.power.arrow" if sheet => Tool::Power { net: self.opts.power_net.clone(), style: Some(sch::PowerStyle::Arrow) },
            "sch.place.power.bar" if sheet => Tool::Power { net: self.opts.power_net.clone(), style: Some(sch::PowerStyle::Bar) },
            "sch.place.power.wave" if sheet => Tool::Power { net: self.opts.power_net.clone(), style: Some(sch::PowerStyle::Wave) },
            "sch.place.power.circle" if sheet => Tool::Power { net: self.opts.power_net.clone(), style: Some(sch::PowerStyle::Circle) },
            "sch.place.power.signal_ground" if sheet => Tool::Power { net: "GND".into(), style: Some(sch::PowerStyle::SignalGround) },
            "sch.place.power.earth" if sheet => Tool::Power { net: "GND".into(), style: Some(sch::PowerStyle::Earth) },
            "sch.place.net_label" if sheet => Tool::Label { text: self.opts.label.clone() },
            "sch.place.manual_junction" if sheet => Tool::Junction,
            "sch.place.directives.no_erc" | "sch.place.directives.generic_no_erc" if sheet => Tool::NoErc,
            "sch.place.part" | "pcb.place.component" if sheet || board => {
                self.show_panel("view.panel.components");
                self.opts.search_focus = true;
                (self.opts.bottom, self.opts.mirror) = (false, (false, false));
                Tool::Select
            }
            "pcb.route.interactive" | "pcb.place.interactive_routing" if board => Tool::Route { points: vec![], net: None, layer: 0 },
            "pcb.place.via" if board => Tool::Via,
            "edit.rotate" => {
                if !self.session.selection.is_empty() {
                    self.engine_start("edit.rotate", json!({}));
                }
                return true;
            }
            "edit.delete" => {
                let selected = self.selected_sheet_entry().map(|(sheet, symbol, index, _, entry)| (sheet, symbol, index, entry.name.clone()));
                if let Some((sheet, symbol, index, name)) = selected {
                    let p = json!({"sheet": sheet, "id": symbol, "entry": name, "index": index});
                    if self.engine("sch.sheet_entry.remove", p).is_some() {
                        self.st.selected_entry = None;
                    }
                } else if !self.session.selection.is_empty() {
                    self.engine_start("edit.delete", json!({}));
                }
                return true;
            }
            "app.cancel" => {
                self.cancel();
                return true;
            }
            _ => return false,
        };
        self.opts.resume();
        self.opts.via_size_pick = None;
        self.tool = tool;
        true
    }

    pub(super) fn show_panel(&mut self, panel: &str) {
        self.dock_show(panel);
    }

    /// Esc, and a right click in a tool, as in Altium: the first ends what is in progress (the
    /// track or wire chain, a shape's corners, a half-drawn arc or dimension) and keeps the tool;
    /// the next leaves the tool. With the select tool Esc clears the selection.
    pub(super) fn cancel(&mut self) {
        if self.review.escape() {
            return;
        }
        if self.poly_drop() || self.tune_drop() {
            return;
        }
        if self.st.entry_drag.take().is_some() {
            (self.drag, self.drag_view, self.opts.drag_refused) = (None, None, None);
            self.clear_drag_feedback();
            return;
        }
        self.st.selected_entry = None;
        self.st.part_text = None;
        if self.tune_suggest_dismiss() {
            return;
        }
        use super::board_edit::Edit;
        self.opts.resume();
        if self.opts.carry != 0 {
            self.opts.carry = 0;
            self.opts.plain_move = false;
            (self.drag, self.drag_view) = (None, None);
            self.clear_drag_feedback();
            return;
        }
        match self.tool.clone() {
            Tool::Wire { points, .. } | Tool::Route { points, .. } if !points.is_empty() => self.finish(),
            Tool::Shape { points, rect: false } | Tool::Pour { points } if !points.is_empty() => self.board_finish(),
            Tool::Shape { points, rect: true } if !points.is_empty() => self.tool = Tool::Shape { points: vec![], rect: true },
            Tool::Arrange { corner: Some(_) } => self.tool = Tool::Arrange { corner: None },
            Tool::Pair if self.live_pair.is_some() => self.pair_finish(),
            Tool::DiffPair { from: Some(_) } => self.tool = Tool::DiffPair { from: None },
            Tool::Tune(t) if t.start.is_some() || t.edit.is_some() => self.tool = Tool::Tune(Box::new(t.dropped())),
            Tool::Plan(super::planning::PlanTool::Split { a: Some(_) }) => self.tool = Tool::Plan(super::planning::PlanTool::Split { a: None }),
            Tool::Plan(super::planning::PlanTool::Move { from: Some(_) }) => self.tool = Tool::Plan(super::planning::PlanTool::Move { from: None }),
            Tool::StitchArea { first: Some(_) } => self.tool = Tool::StitchArea { first: None },
            Tool::Track { op, from: Some(_) } => self.tool = Tool::Track { op, from: None },
            Tool::Lasso { points } if !points.is_empty() => self.lasso_finish(),
            Tool::Pick { area, corner: Some(_) } => self.tool = Tool::Pick { area, corner: None },
            Tool::Dimension { points } if !points.is_empty() => {
                self.dim_click(points[0], Click::Right);
            }
            Tool::Area { points, .. } if !points.is_empty() => self.area_finish(),
            Tool::Reference { .. } => self.reference_done(None),
            Tool::Edit(Edit::Arc { centre: Some(_), .. }) => self.tool = Tool::Edit(Edit::Arc { centre: None, start: None }),
            Tool::Edit(Edit::Draw { kind, pts }) if !pts.is_empty() => self.tool = Tool::Edit(Edit::Draw { kind, pts: vec![] }),
            Tool::Edit(Edit::Shape { held: Some(_) }) => self.tool = Tool::Edit(Edit::Shape { held: None }),
            Tool::Select => {
                self.set_net_hl(None);
                let _ = self.session.run("edit.select", json!({"items": []}));
                self.cross_frame();
            }
            _ => self.tool = Tool::Select,
        }
    }

    /// Commit the wire or track in progress (if it has a length) and start the next one.
    fn finish(&mut self) {
        match std::mem::replace(&mut self.tool, Tool::Select) {
            Tool::Wire { points, .. } => {
                let points = tidy(&points);
                if let (Some(sheet), true) = (self.sheet_index(), points.len() >= 2) {
                    let mut p = json!({"sheet": sheet, "points": xy(&points), "inline": true});
                    if self.opts.wire_width != "Small" { p["width"] = json!(self.opts.wire_width); }
                    if !self.opts.wire_color.trim().is_empty() { p["color"] = json!(self.opts.wire_color.trim()); }
                    self.engine("sch.place.wire", p);
                }
                self.tool = Tool::Wire { points: vec![] };
            }
            Tool::Route { .. } => self.live_finish(),
            other => self.tool = other,
        }
    }

    /// A snapped board point and, when it lands on a pad, via or track end, that object's net
    /// (None for no net).
    pub(super) fn board_snap(&self, raw: Point, tol: Coord) -> (Point, Option<Option<String>>) {
        let (at, copper, _) = self.board_line(raw, tol);
        (at, copper)
    }

    /// Where the active tool would put something for a raw cursor point.
    pub(super) fn tool_point(&self, raw: Point, tol: Coord) -> Point {
        self.tool_line(raw, tol).0
    }

    /// One click on the canvas at a raw document point.
    pub(super) fn tool_click(&mut self, raw: Point, click: Click, tol: Coord) {
        let list = self.opts.pick_list.take();
        if self.tool_click_prefix(raw, click, tol) {
            return;
        }
        // Picking uses the raw pointer. Placement tools share one snap result for the click.
        let at = if self.tool == Tool::Select { raw } else { self.tool_point(raw, tol) };
        if self.tool_click_dispatch(raw, at, click, tol) || self.tool_click_before_place(raw, click, tol) {
            return;
        }
        self.tool_click_tool(raw, at, tol, list);
    }

    /// The click checks that come before any tool acts: pause, Ctrl highlight, right-click
    /// cancel and the pour's first net. True when the click is used up.
    fn tool_click_prefix(&mut self, raw: Point, click: Click, tol: Coord) -> bool {
        // Paused by Tab: of the clicks, only one on the overlay's button carries on.
        if self.opts.paused {
            return true;
        }
        if click == Click::Ctrl && !self.plan_on() {
            // Highlight the net under the cursor on every document; on nothing, or copper on no
            // net, clear it.
            let name = self.net_at(raw, tol);
            self.set_net_hl(name);
            return true;
        }
        // A right click is Esc in every tool but the select tool (where it is the context menu),
        // and the array and stitching tools, which go back to their dialogs.
        if click == Click::Right && (self.tool != Tool::Select || self.opts.carry != 0) && !matches!(self.tool, Tool::Array { .. } | Tool::StitchArea { first: None } | Tool::PadArray) {
            self.cancel();
            return true;
        }
        // A pour with no net chosen takes the net of the copper under its first click (Altium's
        // default); after that the last-used net stays.
        if click == Click::Left && self.opts.pour_net.is_none() && matches!(&self.tool, Tool::Pour { points } if points.is_empty()) {
            self.opts.pour_net = self.copper_net(raw, tol).flatten();
        }
        false
    }

    /// The edit, plan and per-tool click handlers. True when one took the click.
    fn tool_click_dispatch(&mut self, raw: Point, at: Point, click: Click, tol: Coord) -> bool {
        self.edit_tool_click(raw, at, click, tol)
            || self.plan_click(raw, at, click)
            || self.board_tool_click(at, click)
            || self.pair_click(raw, at, click, tol)
            || self.pair_tool_click(at, click, tol)
            || self.tune_click(at, click, tol)
            || self.area_tool_click(at, click)
            || self.bpaste_click(raw, at, click, tol)
            || self.stitch_click(at, click)
            || self.pad_array_click(at, click)
            || self.dim_click(at, click)
            || self.track_click(raw, at, click, tol)
            || self.lasso_click(raw, click)
            || self.area_pick_click(raw, at, click, tol)
    }

    /// The double click, other-button and select-carry checks. True when the click is used up.
    fn tool_click_before_place(&mut self, raw: Point, click: Click, tol: Coord) -> bool {
        if click == Click::Double && self.tool == Tool::Select && self.opts.carry == 0 && !self.opts.shift {
            if self.select_sheet_entry(raw, tol) {
                self.dispatch("edit.properties");
            } else if let Some(hit) = self.held_pick(raw, tol).or_else(|| self.pick_at(raw, tol)) {
                self.sch_double_click(hit);
            }
            return true;
        }
        let selection_click = self.tool == Tool::Select && self.opts.carry == 0;
        if click != Click::Left && !(selection_click && self.opts.shift && click == Click::Double) {
            if matches!(self.tool, Tool::Wire { .. } | Tool::Route { .. }) {
                self.finish();
            }
            return true;
        }
        self.tool == Tool::Select && self.carry_click(raw, tol)
    }

    /// Place or start the active tool at the click.
    fn tool_click_tool(&mut self, raw: Point, at: Point, tol: Coord, list: Option<super::pick_list::PickList>) {
        let (sheet, board) = (self.sheet_index().unwrap_or(0), self.board_index().unwrap_or(0));
        match self.tool.clone() {
            Tool::Edit(_) => {}
            Tool::Shape { .. } | Tool::Pour { .. } | Tool::Text | Tool::Hole | Tool::DiffPair { .. } | Tool::Pair | Tool::Arrange { .. } | Tool::Area { .. } | Tool::Reference { .. } | Tool::Array { .. } | Tool::StitchArea { .. } | Tool::PadArray | Tool::Dimension { .. } | Tool::Track { .. } | Tool::Lasso { .. } | Tool::Pick { .. } | Tool::Tune(_) | Tool::Plan(_) => {}
            Tool::Select => {
                if self.opts.shift {
                    if self.toggle_part_text(raw, tol) {
                        return;
                    }
                    let all = self.choices_at(raw, tol);
                    if let Some(&hit) = all.first() {
                        self.st.selected_entry = None;
                        let before = self.session.selection.clone();
                        self.toggle_clicked_selection(hit);
                        if !before.contains(&hit) && self.pick_in_doubt(&all) {
                            self.pick_list_open(raw, all, 0, before);
                        }
                    }
                    return;
                }
                if self.select_part_text(raw, tol) || self.select_sheet_entry(raw, tol) {
                    return;
                }
                let again = self.held_pick(raw, tol).is_some();
                let (all, next) = self.next_picks(raw, tol);
                let hit = all.get(next).copied();
                self.opts.last_pick = hit.map(|h| (raw, h));
                if hit.is_none() {
                    self.set_net_hl(None);
                }
                let _ = self.session.run("edit.select", json!({"items": hit.into_iter().collect::<Vec<_>>()}));
                // A click again in the same spot leaves the list where it was.
                let at = list.filter(|l| l.is_at(raw, tol)).map_or(raw, |l| l.at);
                if again || self.pick_in_doubt(&all) {
                    self.pick_list_open(at, all, next, vec![]);
                }
            }
            Tool::Wire { mut points } => {
                // A second click on the last point ends the wire there, as in Altium.
                let again = points.len() >= 2 && points.last() == Some(&at);
                self.sch_wire_click(&mut points, at);
                // A wire ends on the pin end, wire or port it reaches, as in Altium.
                let done = again || self.sch_wire_lands(&points, at);
                self.tool = Tool::Wire { points };
                if done {
                    self.finish();
                }
            }
            Tool::Route { .. } => {
                let starting = self.live.is_none();
                let start = if starting { self.route_from(raw, tol) } else { None };
                let (snapped, copper, on) = start.unwrap_or_else(|| {
                    let (at, copper) = self.board_snap(raw, tol);
                    (at, copper, None)
                });
                // Started on copper of another layer: route there, as Altium does.
                self.route_layer_current(on);
                let no_copper_note = starting && self.layers[self.active_layer].id.is_copper();
                // A click beside the pad the route starts on snaps back onto it, which would end
                // the route before it began: take that as a click where the cursor is.
                let copper = copper.filter(|_| self.live.as_ref().is_none_or(|l| !l.stops.is_empty() || snapped != l.from));
                self.live_click(if copper.is_some() { snapped } else { at }, copper);
                if no_copper_note && self.live.as_ref().is_some_and(|l| l.r.net().is_none()) {
                    self.messages.push("No copper here: starting a free track on no net (start on a pad, via or track to route a net)".into());
                }
            }
            // On a board the part's footprint goes on alone (designator R? and so on).
            Tool::PlacePart { part, rotation } if self.board_index().is_some() => {
                let at = self.board_part_origin(&part, rotation, at);
                self.engine_start("pcb.place.footprint", json!({"board": board, "part": part, "at": [at.x, at.y], "rotation": rotation, "bottom": self.opts.bottom}));
            }
            Tool::PlacePart { part, rotation } => {
                // The pins, not the origin, land on the grid; X and Y mirror in place.
                let pl = self.sch_part_placement(&part, rotation, at);
                let p = json!({"sheet": sheet, "part": part, "at": [pl.at.x, pl.at.y], "rotation": pl.rotation, "mirror": pl.mirror, "value": self.pn_place_value(), "designator": self.pn_place_designator(), "inline": true});
                if self.engine("sch.place.part", p).is_some() {
                    self.pn_placed();
                }
            }
            Tool::Power { net, style } => {
                let style = power_style(&net, style);
                let ground = style.is_ground();
                let p = json!({"sheet": sheet, "at": [at.x, at.y], "net": net, "style": style, "angle": self.sch_power_angle(ground)});
                self.engine("sch.place.power_port", p);
            }
            Tool::Label { text } => {
                let mut p = super::font_pick::params(&self.opts.label_font, "");
                let (angle, justify) = self.sch_label_place(at);
                p.extend([("sheet", json!(sheet)), ("at", json!([at.x, at.y])), ("text", json!(text)), ("angle", json!(angle)), ("justify", json!(justify))].map(|(k, v)| (k.to_string(), v)));
                let p = serde_json::Value::Object(p);
                if self.engine("sch.place.net_label", p).is_some() && self.opts.increment_label && text.ends_with(|c: char| c.is_ascii_digit()) {
                    let next = super::sch_tools::next_name_by(&text, super::prefs::auto_increment().0);
                    (self.tool, self.opts.label) = (Tool::Label { text: next.clone() }, next);
                }
            }
            Tool::Junction => {
                self.engine("sch.place.manual_junction", json!({"sheet": sheet, "at": [at.x, at.y]}));
            }
            Tool::NoErc => {
                self.engine("sch.place.no_erc", json!({"sheet": sheet, "at": [at.x, at.y]}));
            }
            Tool::Paste { clip } => {
                self.paste_at(clip, at, sheet, board);
                self.tool = Tool::Select;
            }
            Tool::Via => {
                // A click beside the open size list only closes it.
                if self.opts.via_size_pick.take().is_some() {
                    return;
                }
                // A via on copper of one net takes it, in the open none; on two or more nets a list asks.
                self.via_place(board, at);
            }
        }
    }

    /// Keep Shift and Ctrl (Cmd on a Mac) as held over a canvas. Returns whether the real Ctrl is.
    pub(super) fn read_modifiers(&mut self, resp: &egui::Response) -> bool {
        let held = resp.ctx.input(|i| i.modifiers);
        let ctrl = held.command || held.ctrl;
        (self.opts.shift, self.opts.ctrl, self.opts.alt) = (held.shift || self.dev.shift, ctrl || self.dev.ctrl, held.alt);
        ctrl
    }

    /// Canvas input and the tool overlay, after the document is drawn.
    pub(super) fn tool_frame(&mut self, resp: &egui::Response, p: &egui::Painter, xf: view::Xf) {
        self.plan_guard();
        self.lining_zoom(&xf);
        let tol = (PICK_PX / xf.zoom * view::NM_PER_MIL) as Coord;
        let raw = self.pointer(resp, &xf);
        // Drawing on a comment takes the pointer.
        if self.review_drawing(resp, &xf) {
            self.review_draw(p, &xf);
            return;
        }
        // Read before the click: the right click that ends a tool must not also open the menu.
        let busy = self.tool != Tool::Select || self.opts.carry != 0;
        // A click on a comment's pin opens it and does nothing else.
        let hold = self.review_click(resp) || self.pick_list_hold(resp, &xf, raw, tol);
        let two = self.two_points();
        if two && !hold {
            self.canvas_drag(resp, &xf, raw, tol);
        }
        let right = self.right_clicked(resp);
        if let Some(raw) = raw {
            let ctrl = self.read_modifiers(resp);
            if !hold && resp.double_clicked() {
                self.cross.centre |= self.tool == Tool::Select && self.st.tool.is_none();
                self.tool_click(raw, Click::Double, tol);
            // Before the click picks: Ctrl on the border of the selected polygon would let go of it.
            } else if !hold && resp.clicked() && !busy && self.poly_click(raw, tol) {
            } else if !hold && resp.clicked() {
                self.tool_click(raw, if ctrl && self.tool == Tool::Select { Click::Ctrl } else { Click::Left }, tol);
            } else if right {
                self.tool_click(raw, Click::Right, tol);
            }
        }
        if self.tool == Tool::Select && !two && !hold {
            self.canvas_drag(resp, &xf, raw, tol);
        }
        // The net under the cursor, for the status bar.
        self.lib_board_menu(resp, raw, tol);
        self.sch_menu(resp, raw, tol, busy);
        self.hover_net = raw.filter(|_| !self.plan_on()).and_then(|q| Some(self.copper_net(q, tol)?.unwrap_or_else(|| "No Net".into())));
        if let (Some(_), Some(now)) = (self.drag, raw) {
            self.drag_preview(now);
            if let Some(start) = self.drag.filter(|_| self.drag_view.is_some()) {
                self.draw_lines_up(p, &xf, &self.drag_line(start, now).1);
            }
        }
        self.drag_feedback_draw(p, &xf, raw);
        if let Some(cur) = raw.filter(|_| self.opts.boxsel.is_some()) {
            self.box_frame(p, &xf, cur);
        }
        // Hover highlight, as Altium's: the object the select tool would pick, when nothing is
        // being dragged or boxed.
        let hover = raw.filter(|_| self.tool == Tool::Select && self.drag.is_none() && self.opts.boxsel.is_none() && self.opts.carry == 0 && (resp.hovered() || self.dev.cursor.is_some()));
        self.pick_list_frame(&resp.ctx, p.clip_rect(), &xf, tol);
        let timed = super::stages::time("selection");
        self.draw_selection(p, &xf, hover, tol);
        drop(timed);
        self.poly_draw(p, &xf, hover, tol);
        self.tune_grips_draw(p, &xf, hover, tol);
        self.edit_overlay(p, &xf);
        self.review_draw(p, &xf);
        self.via_pick_popup(&resp.ctx, p, &xf);
        self.size_pick_popup(&resp.ctx, &xf);
        self.pair_sync();
        if let (Some(raw), Tool::Route { .. } | Tool::Pair, false) = (raw, &self.tool, self.opts.paused) {
            let at = self.tool_point(raw, tol);
            let _t = super::stages::time("route");
            self.live_move(at);
            self.pair_move(at);
        }
        self.paste_ghost_sync();
        self.board_ghost_sync();
        if let Some(raw) = raw {
            if self.tool != Tool::Select {
                let (at, guides) = self.tool_line(raw, tol);
                self.draw_tool(p, &xf, at);
                self.draw_lines_up(p, &xf, &guides);
                self.draw_edge_size(p, &xf, at);
            }
            if self.kind() == DocKind::Schematic {
                self.snap_marker(p, &xf, raw);
            } else if let Some(at) = self.route_target(raw, tol) {
                super::sch_snap::draw_marker(p, xf.p(at), 7.0);
            }
        }
    }

    fn grid(&self) -> Coord {
        if self.kind() == DocKind::Schematic { super::viewcmds::sheet_step() } else { super::board_props::step() }
    }

    /// Start placing library part `id` (the Components panel, or `part:<id>` in dev clicks).
    pub(super) fn pick_part(&mut self, id: String) {
        if self.replace_take(&id) {
            return;
        }
        self.opts.resume();
        self.st.tool = None;
        {
            // A board takes the footprint alone; anywhere else the part goes on a sheet.
            if self.sheet_index().is_none()
                && self.board_index().is_none()
                && let Some(i) = self.docs.iter().position(|d| d.kind == DocKind::Schematic)
            {
                self.active = i;
            }
            (self.opts.bottom, self.opts.mirror) = (false, (false, false));
            self.tool = Tool::PlacePart { part: id, rotation: 0.0 };
        }
    }
}

/// The pad, via or track end under `raw` (within `tol` or the pad's half size), or the grid point.
/// The inner option is the copper's net. Only the layers `seen` lets through pull.
fn board_snap(b: &pcb::Board, raw: Point, tol: Coord, grid: Coord, seen: &dyn Fn(pcb::Layer) -> bool) -> (Point, Option<Option<String>>) {
    // Snap Options and Snapping Distance from the board's Properties (board_props).
    let o = super::board_props::snap();
    match o.object(b, raw, tol, seen) {
        Some((c, net)) => (c, Some(net.and_then(|n| b.net_name(n)).map(str::to_string))),
        None => (o.free(raw, grid), None),
    }
}

/// Where a route starts: on a pad, via or track end under the cursor, else anywhere along a track
/// or arc under it (its centre line, on its layer, which comes back too), else on the nearest
/// pad, via or track end within three grid steps; with none, a free track on no net starts at the
/// grid point.
pub(super) fn route_start(b: &pcb::Board, raw: Point, tol: Coord, grid: Coord, seen: &dyn Fn(pcb::Layer) -> bool) -> (Point, Option<Option<String>>, Option<pcb::Layer>) {
    match board_snap(b, raw, tol, grid, seen) {
        (_, None) => match track_under(b, raw, tol, &|l, _| seen(l)) {
            Some((at, layer, net)) => (at, Some(net), Some(layer)),
            None => {
                let (at, copper) = board_snap(b, raw, tol.max(3 * grid), grid, seen);
                (at, copper, None)
            }
        },
        (at, copper) => (at, copper, None),
    }
}

/// The free track or arc under `q` (nearest first) of those `of` lets through by layer and net: the
/// closest point on its centre line, its layer and its net.
pub(super) fn track_under(b: &pcb::Board, q: Point, tol: Coord, of: &dyn Fn(pcb::Layer, Option<pcb::NetId>) -> bool) -> Option<(Point, pcb::Layer, Option<String>)> {
    let foot = |a: Point, c: Point| {
        let (dx, dy) = ((c.x - a.x) as f64, (c.y - a.y) as f64);
        let l2 = dx * dx + dy * dy;
        let t = if l2 == 0.0 { 0.0 } else { (((q.x - a.x) as f64 * dx + (q.y - a.y) as f64 * dy) / l2).clamp(0.0, 1.0) };
        let p = pt(a.x + (dx * t).round() as Coord, a.y + (dy * t).round() as Coord);
        (p, q.distance(p))
    };
    let mut best: Option<(f64, Point, pcb::Layer, Option<pcb::NetId>)> = None;
    for it in &b.items {
        let layer = view::layer_of(&it.kind);
        if !matches!(layer, pcb::Layer::Copper(_)) || !of(layer, it.net) {
            continue;
        }
        let (width, pts) = match &it.kind {
            pcb::Kind::Track { a, b, width, .. } => (*width, vec![*a, *b]),
            pcb::Kind::Arc { arc, width, .. } => (*width, arc.flatten(1_000)),
            _ => continue,
        };
        for w in pts.windows(2) {
            let (p, d) = foot(w[0], w[1]);
            if d <= (width / 2 + tol) as f64 && best.as_ref().is_none_or(|x| d < x.0) {
                best = Some((d, p, layer, it.net));
            }
        }
    }
    best.map(|(_, p, l, n)| (p, l, n.and_then(|n| b.net_name(n)).map(str::to_string)))
}

impl Shell {
    /// Name the net of the power port or net label being placed (the dropdown's pick).
    pub(super) fn pick_net(&mut self, name: &str) {
        match &mut self.tool {
            Tool::Power { net, .. } => (*net, self.opts.power_net) = (name.into(), name.into()),
            Tool::Label { text } => (*text, self.opts.label) = (name.into(), name.into()),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
