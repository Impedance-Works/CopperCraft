//! Schematic placing tools beyond wires, parts, power ports and net labels: ports, sheet symbols
//! and entries, buses and bus entries, text and No ERC markers, as Altium's Place menu has them.
//! Each click runs the matching `sch.place.*` command.

use super::panels::{harness_types, len_text};
use super::prop_rows as rows;
use super::tool_rows;
use super::tools::{Click, len, tidy, xy};
use super::Shell;
use crate::view;
use coppercraft_engine::commands::{NO_ERC_RULES, PASTE_ARRAY_LIMIT, paste_array_copies};
use coppercraft_engine::sch_snap::{PortHold, port_place};
use coppercraft_keymap::Context;
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::sch;
use egui::{Align2, Color32, FontId, Shape, Stroke, StrokeKind, Ui, vec2};
use serde_json::json;

mod array;
mod break_wire;
mod graphic;
mod nav;
pub(super) mod paste;
pub(super) mod sheet_sync;
mod sheet_files;

#[derive(Clone, PartialEq)]
pub enum Tool {
    Port,
    SheetSymbol,
    SheetEntry,
    Bus { points: Vec<Point> },
    BusEntry,
    Text,
    /// Place > Parameter: a free parameter, typed as Name=Value.
    Parameter,
    NoErc { specific: bool },
    /// Edit > Break Wire: each click cuts a gap in the wire under it.
    BreakWire,
    /// Edit > Select / Deselect by box, line, connection or click (`AREAS`): click one corner or end, then the other.
    Area { kind: usize, first: Option<Point> },
    SignalHarness { points: Vec<Point> },
    HarnessConnector,
    HarnessEntry,
    /// A drawing tool or a directive from `DRAWS`, with the points clicked so far.
    Draw { kind: usize, points: Vec<Point> },
    SmartPaste,
    PasteArray,
    /// Add Sheet From File or Device Sheet Symbol: the file is chosen, the click places its symbol.
    SheetFrom { device: bool, path: String },
    /// A picture from a file: click two opposite corners.
    Graphic { path: String, first: Option<Point> },
}

const ENTRY_MARGIN: Coord = 100 * MIL;

fn entry_offset(at: Coord, length: Coord, step: Coord) -> Coord {
    let first = (ENTRY_MARGIN + step - 1) / step;
    let last = (length - ENTRY_MARGIN) / step;
    if first > last {
        return length.max(0) / 2;
    }
    let closest = (at as f64 / step as f64).round() as Coord;
    closest.clamp(first, last) * step
}

impl Tool {
    /// Whether a tool that takes two points has its first; None for any other tool.
    pub(super) fn two_point(&self) -> Option<bool> {
        match self {
            Self::Draw { kind, points } if DRAWS[*kind].2 == 2 => Some(!points.is_empty()),
            Self::Area { kind, first } if AREAS[*kind].2 != "click" => Some(first.is_some()),
            Self::Graphic { first, .. } => Some(first.is_some()),
            _ => None,
        }
    }

    /// The corners clicked so far with a tool that draws straight edges, and whether they close a shape.
    pub(super) fn corners(&self) -> Option<(&[Point], bool)> {
        match self {
            Self::Draw { kind, points } => match DRAWS[*kind].0 {
                "sch.place.drawing_tools.line" => Some((points, false)),
                "sch.place.drawing_tools.polygon" => Some((points, true)),
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether a `Draw` tool places a directive or connector, which stays on the grid.
    pub(super) fn has_grid_draw(&self) -> bool {
        matches!(self, Self::Draw { kind, .. } if !DRAWS[*kind].0.starts_with("sch.place.drawing_tools."))
    }

    pub(super) fn has_directive_name_field(&self) -> bool {
        matches!(self, Self::Draw { kind, .. } if matches!(DRAWS[*kind].0, "sch.place.directives.blanket" | "sch.place.directives.parameter_set" | "sch.place.directives.net_class"))
    }
}

/// Drawing tools and directives: the command, the status bar name, and how many clicks make one
/// (0: click points, right click to finish).
const DRAWS: &[(&str, &str, usize)] = &[
    ("sch.place.drawing_tools.line", "Line", 0),
    ("sch.place.drawing_tools.rectangle", "Rectangle", 2),
    ("sch.place.drawing_tools.rounded_rectangle", "Rounded Rectangle", 2),
    ("sch.place.drawing_tools.arc", "Arc", 3),
    ("sch.place.drawing_tools.full_circle", "Full Circle", 2),
    ("sch.place.drawing_tools.ellipse", "Ellipse", 2),
    ("sch.place.drawing_tools.polygon", "Polygon", 0),
    ("sch.place.drawing_tools.bezier", "Bezier", 0),
    ("sch.place.drawing_tools.text_frame", "Text Frame", 2),
    ("sch.place.drawing_tools.note", "Note", 2),
    ("sch.place.directives.parameter_set", "Parameter Set", 1),
    ("sch.place.directives.net_class", "Net Class", 1),
    ("sch.place.directives.compile_mask", "Compile Mask", 2),
    ("sch.place.drawing_tools.elliptical_arc", "Elliptical Arc", 3),
    ("sch.place.off_sheet_connector", "Off Sheet Connector", 1),
    ("sch.place.directives.differential_pair", "Differential Pair", 1),
    ("sch.place.directives.blanket", "Blanket", 2),
];
/// Paste Array increment Direction: (label, engine key), as Altium offers them.
const ARRAY_DIRECTION: [(&str, &str); 3] = [("Vertical First", "vertical_first"), ("Horizontal First", "horizontal_first"), ("None", "none")];

const DIRS: [&str; 4] = ["down_right", "up_right", "up_left", "down_left"];
const IOS: [&str; 4] = ["unspecified", "input", "output", "bidirectional"];
const PORT_IOS: [sch::PortIo; 4] = [sch::PortIo::Unspecified, sch::PortIo::Input, sch::PortIo::Output, sch::PortIo::Bidirectional];
const SIDES: [&str; 4] = ["right", "left", "top", "bottom"];
const MIL: Coord = 25_400;
const IO_CHOICES: [(usize, &str, &str); 4] = [
    (0, "Unset", "Unspecified electrical type"),
    (1, "Input", "The port receives a signal"),
    (2, "Output", "The port sends a signal"),
    (3, "Both", "The port sends and receives signals"),
];
const DIR_CHOICES: [(usize, &str, &str); 4] = [
    (0, "Down R", "Down and right"),
    (1, "Up R", "Up and right"),
    (2, "Up L", "Up and left"),
    (3, "Down L", "Down and left"),
];
const SIDE_CHOICES: [(usize, &str, &str); 4] = [
    (0, "Right", "Exit on the right"),
    (1, "Left", "Exit on the left"),
    (2, "Top", "Exit on the top"),
    (3, "Bottom", "Exit on the bottom"),
];

/// Edit > Select and Deselect by area: the engine command, the status bar name and how it is picked
/// (a box, a line, or a click on one object).
const AREAS: &[(&str, &str, &str)] = &[
    ("edit.select.inside_area", "Select Inside Area", "box"),
    ("edit.select.outside_area", "Select Outside Area", "box"),
    ("edit.select.touching_rectangle", "Select Touching Rectangle", "box"),
    ("edit.select.touching_line", "Select Touching Line", "line"),
    ("edit.select.connection", "Select Connection", "click"),
    ("edit.select.toggle_selection", "Toggle Selection", "click"),
    ("edit.deselect.inside_area", "Deselect Inside Area", "box"),
    ("edit.deselect.outside_area", "Deselect Outside Area", "box"),
    ("edit.deselect.touching_rectangle", "Deselect Touching Rectangle", "box"),
    ("edit.deselect.touching_line", "Deselect Touching Line", "line"),
    ("edit.deselect.toggle_selection", "Toggle Selection", "click"),
    ("edit.change", "Change", "click"),
    ("edit.move.bring_to_front_of", "Bring To Front Of", "click"),
    ("edit.move.send_to_back_of", "Send To Back Of", "click"),
];

#[derive(Clone, Copy)]
pub(super) struct SelectedEntry {
    sheet: usize,
    symbol: u64,
    index: usize,
    edits: u64,
}

#[derive(Clone)]
pub(super) struct EntryDrag {
    sheet: usize,
    symbol: u64,
    index: usize,
    name: String,
    from: (sch::Side, Coord),
}

pub struct State {
    pub tool: Option<Tool>,
    port: String,
    port_io: usize,
    /// Which end the Port tool holds on its point; None follows a wire or pin under it.
    pub(super) port_hold: Option<PortHold>,
    entry: String,
    entry_io: usize,
    /// The sheet a new sheet symbol stands for.
    child: Option<usize>,
    pub(super) selected_entry: Option<SelectedEntry>,
    /// The sheet entry being dragged, if any.
    pub(super) entry_drag: Option<EntryDrag>,
    /// A designator or comment text selected on its own.
    pub(super) part_text: Option<super::panels::part_text::Picked>,
    /// The document the right-click menu was opened on, and the object under the click.
    pub(super) menu: Option<(coppercraft_model::Id, Option<coppercraft_model::Id>)>,
    /// Design > Synchronize Sheet Entries and Ports, while its modal is open.
    pub(super) sheet_sync: Option<sheet_sync::Dialog>,
    /// For each visited child sheet, the symbol used to enter it.
    pub(super) hierarchy_parents: std::collections::HashMap<coppercraft_model::Id, coppercraft_model::Id>,
    text: String,
    dir: usize,
    harness_type: String,
    harness_signals: String,
    /// The Harness Connector tool opens its type list on its first frame.
    harness_open: bool,
    harness_side: usize,
    harness_entry: String,
    harness_name: String,
    frame_text: String,
    pset_name: String,
    pset_class: String,
    /// The differential pair directive places the negative side.
    pair_neg: bool,
    no_erc_rule: usize,
    /// Blanket: pair the _P/_N nets inside, and the impedance target ("90R diff").
    blanket_pairs: bool,
    blanket_imp: String,
    smart: array::Smart,
    /// Paste Array: copies down a column, the step between them in mil, the columns and their
    /// step across, how much trailing numbers count up, and whether the steps fit the copy.
    count: u32,
    step: [i64; 2],
    cols: u32,
    col_step: i64,
    increment: i64,
    /// Index into `ARRAY_DIRECTION`: which way the text increment counts.
    direction: usize,
    fit: bool,
    /// The paste tool's ghost (sch_tools/paste.rs).
    paste_ghost: Option<paste::Ghost>,
    /// What Smart Paste or Paste Array would put down (sch_tools/array.rs).
    array_ghost: Option<array::Ghost>,
}

impl Default for State {
    fn default() -> Self {
        Self { tool: None, port: "Port1".into(), port_io: 0, port_hold: None, entry: "Entry1".into(), entry_io: 1, child: None, selected_entry: None, entry_drag: None, part_text: None, menu: None, hierarchy_parents: Default::default(), text: "Text".into(), dir: 0, harness_type: "SPI".into(), harness_signals: "SCK, MOSI, MISO, ~{CS}".into(), harness_open: false, harness_side: 0, harness_entry: "SIG1".into(), harness_name: String::new(), frame_text: "Note text".into(), pset_name: String::new(), pset_class: "Power".into(), pair_neg: false, no_erc_rule: 0, blanket_pairs: false, blanket_imp: String::new(), smart: Default::default(), count: 4, step: [0, -100], cols: 1, col_step: 100, increment: 1, direction: 0, fit: true, paste_ghost: None, array_ghost: None, sheet_sync: None }
    }
}

/// "SIG1" -> "SIG2", "D" -> "D1": the next name after one is placed, as Altium increments them.
#[cfg(test)]
pub(super) fn next_name(s: &str) -> String {
    next_name_by(s, 1)
}

/// `next_name` with Altium's Primary increment: `step` further, counting down when negative.
/// Digits keep their width ("D010" by -2 is "D008"); counting down stops at 0.
pub(super) fn next_name_by(s: &str, step: i64) -> String {
    let base = s.trim_end_matches(|c: char| c.is_ascii_digit());
    let mut digits = s.as_bytes()[base.len()..].to_vec();
    let mut carry = step.unsigned_abs();
    for digit in digits.iter_mut().rev() {
        if carry == 0 {
            break;
        }
        let d = u64::from(*digit - b'0');
        if step >= 0 {
            let sum = d + carry;
            *digit = b'0' + (sum % 10) as u8;
            carry = sum / 10;
        } else {
            let take = carry % 10;
            carry /= 10;
            if d >= take {
                *digit = b'0' + (d - take) as u8;
            } else {
                *digit = b'0' + (d + 10 - take) as u8;
                carry += 1;
            }
        }
    }
    let mut name = base.to_owned();
    if carry > 0 {
        if step >= 0 {
            name.push_str(&carry.to_string());
        } else {
            digits.iter_mut().for_each(|d| *d = b'0');
        }
    }
    name.extend(digits.into_iter().map(char::from));
    name
}

impl Tool {
    fn name(&self) -> &'static str {
        match self {
            Tool::Port => "Port",
            Tool::SheetSymbol => "Sheet Symbol",
            Tool::SheetEntry => "Sheet Entry",
            Tool::Bus { .. } => "Bus",
            Tool::BusEntry => "Bus Entry",
            Tool::Text => "Text String",
            Tool::Parameter => "Parameter",
            Tool::NoErc { specific: false } => "No ERC",
            Tool::NoErc { specific: true } => "Specific No ERC",
            Tool::BreakWire => "Break Wire",
            Tool::Area { kind, .. } => AREAS[*kind].1,
            Tool::SignalHarness { .. } => "Signal Harness",
            Tool::HarnessConnector => "Harness Connector",
            Tool::HarnessEntry => "Harness Entry",
            Tool::Draw { kind, .. } => DRAWS[*kind].1,
            Tool::SmartPaste => "Smart Paste",
            Tool::PasteArray => "Paste Array",
            Tool::SheetFrom { device: false, .. } => "Add Sheet From File",
            Tool::SheetFrom { device: true, .. } => "Device Sheet Symbol",
            Tool::Graphic { .. } => "Graphic",
        }
    }
}

impl Shell {
    /// The status bar name of the active schematic tool, if one of these is running.
    pub(super) fn sch_tool_name(&self) -> Option<&'static str> {
        self.st.tool.as_ref().map(Tool::name)
    }

    /// Menu and Tool Bar commands for these tools. Esc and other tools end them.
    pub(super) fn sch_tool_command(&mut self, command: &str) -> bool {
        let command = match command {
            "sch.place.text_frame" => "sch.place.drawing_tools.text_frame",
            "sch.place.note" => "sch.place.drawing_tools.note",
            "sch.tools.compile_mask" => "sch.place.directives.compile_mask",
            other => other,
        };
        if self.sch_nav_command(command) {
            return true;
        }
        let sheet = self.sheet_index().is_some();
        let predefined = command == "sch.place.signal_harness.predefined_harness_connector";
        let tool = match command {
            "sch.place.port" => Tool::Port,
            "sch.place.sheet_symbol" => Tool::SheetSymbol,
            "sch.place.sheet_entry" => Tool::SheetEntry,
            "sch.place.bus" => Tool::Bus { points: vec![] },
            "sch.place.bus_entry" => Tool::BusEntry,
            "sch.place.text" => Tool::Text,
            "sch.place.parameter" => {
                if !self.st.text.contains('=') {
                    self.st.text = "Parameter1=Value".into();
                }
                Tool::Parameter
            }
            "sch.place.signal_harness" => Tool::SignalHarness { points: vec![] },
            "sch.place.harness_connector" | "sch.place.signal_harness.predefined_harness_connector" => Tool::HarnessConnector,
            "sch.place.harness_entry" => Tool::HarnessEntry,
            "sch.place.directives.no_erc" | "sch.place.directives.generic_no_erc" | "sch.place.no_erc" => Tool::NoErc { specific: false },
            "sch.place.directives.specific_no_erc" => Tool::NoErc { specific: true },
            c if DRAWS.iter().any(|d| d.0 == c) => Tool::Draw { kind: DRAWS.iter().position(|d| d.0 == c).unwrap_or(0), points: vec![] },
            "edit.break_wire" => Tool::BreakWire,
            c if sheet && AREAS.iter().any(|a| a.0 == c) => Tool::Area { kind: AREAS.iter().position(|a| a.0 == c).unwrap_or(0), first: None },
            "edit.smart_paste" => Tool::SmartPaste,
            "sch.place.add_sheet_from_file" | "sch.place.device_sheet_symbol" if sheet => {
                let device = command == "sch.place.device_sheet_symbol";
                match self.sheet_file_pick(device) {
                    Some(path) => Tool::SheetFrom { device, path },
                    None => return true,
                }
            }
            "sch.place.drawing_tools.graphic" if sheet => match self.graphic_pick() {
                Some(t) => t,
                None => return true,
            },
            "sch.design.update_schematics_in_sheet" | "reports.port_cross_reference.add_to_sheet" | "reports.port_cross_reference.remove_from_sheet" if sheet => {
                self.sheet_file_command(command);
                return true;
            }
            "edit.paste_array" if self.keys.clip.as_ref().is_some_and(|c| c["kind"] == "sheet") => Tool::PasteArray,
            "edit.paste_array" if sheet => {
                let copy = self.keys.shortcut_or("edit.copy", self.context(), "Ctrl+C");
                self.messages.push(format!("Paste Array: copy something on a sheet first (select it and press {copy})"));
                return true;
            }
            "edit.rotate" if self.st.tool == Some(Tool::BusEntry) => {
                self.st.dir = (self.st.dir + 1) % DIRS.len();
                return true;
            }
            "app.cancel" if self.st.tool.is_some() => {
                self.opts.resume();
                match &self.st.tool {
                    Some(Tool::Bus { points, .. }) if !points.is_empty() => self.sch_finish_bus(),
                    Some(Tool::SignalHarness { points }) if !points.is_empty() => self.sch_finish_harness(),
                    Some(Tool::Draw { kind, points }) if !points.is_empty() => {
                        if DRAWS[*kind].2 == 0 {
                            self.sch_finish_draw();
                        } else {
                            self.st.tool = Some(Tool::Draw { kind: *kind, points: vec![] });
                        }
                    }
                    _ => self.st.tool = None,
                }
                return true;
            }
            c => {
                // Choosing any other placing tool ends this one.
                if (c.contains(".place.") || c.starts_with("pcb.route")) && self.st.tool.take().is_some() {
                    self.opts.resume();
                }
                return false;
            }
        };
        if !sheet {
            return false;
        }
        self.opts.resume();
        self.tool = super::tools::Tool::Select;
        if tool == Tool::SheetSymbol {
            self.st.child = None;
        }
        if tool == Tool::Port {
            self.st.port_hold = None;
        }
        self.st.harness_open = predefined;
        self.st.tool = Some(tool);
        true
    }

    /// Remember the last harness type picked, with its signals for the placing tool.
    pub(super) fn remember_harness_type(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        self.st.harness_type = name.to_string();
        if let Some((canonical, signals)) = harness_types(&self.session.project).into_iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
            (self.st.harness_type, self.st.harness_signals) = (canonical, signals.join(", "));
        }
    }

    pub(super) fn next_schematic_name(&self) -> String {
        let filename_matches = |file: &str, name: &str| {
            std::path::Path::new(file).file_stem().and_then(|stem| stem.to_str())
                .is_some_and(|stem| stem.eq_ignore_ascii_case(name))
        };
        (1..).map(|index| format!("Sheet{index}")).find(|name| {
            self.session.project.sheets.iter().all(|sheet| {
                !sheet.name.eq_ignore_ascii_case(name)
                    && !filename_matches(&sheet.file, name)
                    && sheet.items.iter().all(|item| match &item.kind {
                        sch::Kind::SheetSymbol(symbol) => !symbol.name.eq_ignore_ascii_case(name)
                            && !filename_matches(&symbol.file, name),
                        _ => true,
                    })
            })
        }).expect("finite sheet list")
    }

    fn sch_finish_bus(&mut self) {
        if let Some(Tool::Bus { points, .. }) = self.st.tool.replace(Tool::Bus { points: vec![] }) {
            let points = tidy(&points);
            if let (Some(sheet), true) = (self.sheet_index(), points.len() >= 2) {
                self.engine("sch.place.bus", json!({"sheet": sheet, "points": xy(&points)}));
            }
        }
    }

    fn sch_finish_harness(&mut self) {
        if let Some(Tool::SignalHarness { points }) = self.st.tool.replace(Tool::SignalHarness { points: vec![] }) {
            let points = tidy(&points);
            if let (Some(sheet), true) = (self.sheet_index(), points.len() >= 2) {
                let mut p = json!({"sheet": sheet, "points": xy(&points)});
                if !self.st.harness_name.trim().is_empty() {
                    p["name"] = json!(self.st.harness_name.trim());
                }
                self.engine("sch.place.signal_harness", p);
            }
        }
    }

    /// Run the drawing tool's command with the points clicked so far, and start the next one.
    fn sch_finish_draw(&mut self) {
        let Some(Tool::Draw { kind, points }) = self.st.tool.replace(Tool::Draw { kind: 0, points: vec![] }) else { return };
        self.st.tool = Some(Tool::Draw { kind, points: vec![] });
        let Some(sheet) = self.sheet_index() else { return };
        if let Some(p) = draw_params(kind, &points, &self.st) {
            let mut p = p;
            p["sheet"] = json!(sheet);
            let command = DRAWS[kind].0;
            let engine = if command.ends_with(".net_class") {
                if self.st.pset_class.trim().is_empty() {
                    self.messages.push("Enter the net class name in Properties before placing it.".into());
                    return;
                }
                "sch.place.directives.parameter_set"
            } else {
                command
            };
            self.engine(engine, p);
        }
    }

    /// A harness connector's exit point within 100 mil of `at`, else `at`: a harness snaps to it.
    fn harness_snap(&self, sheet: usize, at: Point) -> Point {
        let Some(s) = self.session.project.sheets.get(sheet) else { return at };
        s.items
            .iter()
            .filter_map(|i| match &i.kind {
                sch::Kind::HarnessConnector(c) => Some(coppercraft_connect::harness::exit_point(c)),
                _ => None,
            })
            .filter(|e| e.distance(at) <= (100 * MIL) as f64)
            .min_by(|a, b| a.distance(at).total_cmp(&b.distance(at)))
            .unwrap_or(at)
    }

    /// The harness connector under `raw` and the entry offset along its entry edge (on the grid).
    fn harness_connector_at(&self, sheet: usize, raw: Point) -> Option<(u64, Coord)> {
        let s = self.session.project.sheets.get(sheet)?;
        s.items.iter().find_map(|i| {
            let sch::Kind::HarnessConnector(c) = &i.kind else { return None };
            let (l, r, top, bottom) = (c.at.x, c.at.x + c.size.x, c.at.y, c.at.y - c.size.y);
            if raw.x < l || raw.x > r || raw.y > top || raw.y < bottom {
                return None;
            }
            let (along, limit) = if matches!(c.side, sch::Side::Left | sch::Side::Right) { (top - raw.y, c.size.y) } else { (raw.x - l, c.size.x) };
            Some((i.id.0, entry_offset(along, limit, super::viewcmds::sheet_step())))
        })
    }

    /// A click for these tools. Returns false when none is active, so the normal tools get it.
    pub(super) fn sch_tool_click(&mut self, raw: Point, click: Click) -> bool {
        let Some(tool) = self.st.tool.clone() else { return false };
        let Some(sheet) = self.sheet_index() else {
            self.st.tool = None;
            return false;
        };
        if self.opts.paused {
            return true;
        }
        let at = self.sch_point(raw);
        if click == Click::Right || click == Click::Double {
            match tool {
                Tool::Bus { points, .. } if !points.is_empty() => {
                    let path = self.sch_wire_path(*points.last().unwrap_or(&at), at);
                    if click == Click::Double
                        && let Some(Tool::Bus { points, .. }) = &mut self.st.tool
                        && points.last() != Some(&at)
                    {
                        points.extend(path);
                    }
                    self.sch_finish_bus();
                }
                Tool::SignalHarness { points } if !points.is_empty() => {
                    let at = self.harness_snap(sheet, at);
                    let path = self.sch_wire_path(*points.last().unwrap_or(&at), at);
                    if click == Click::Double
                        && let Some(Tool::SignalHarness { points }) = &mut self.st.tool
                        && points.last() != Some(&at)
                    {
                        points.extend(path);
                    }
                    self.sch_finish_harness();
                }
                Tool::Draw { kind, points } if DRAWS[kind].2 == 0 && !points.is_empty() => {
                    if click == Click::Double
                        && let Some(Tool::Draw { points, .. }) = &mut self.st.tool
                        && points.last() != Some(&at)
                    {
                        points.push(at);
                    }
                    self.sch_finish_draw();
                }
                Tool::Draw { kind, points } if !points.is_empty() && click == Click::Right => self.st.tool = Some(Tool::Draw { kind, points: vec![] }),
                _ if click == Click::Right => self.st.tool = None,
                _ => {}
            }
            return true;
        }
        if click != Click::Left {
            return true;
        }
        match tool {
            Tool::Port => {
                let port = self.sch_port(at);
                let mut p = json!({"sheet": sheet, "at": [at.x, at.y], "name": port.name, "io": IOS[self.st.port_io], "width": port.width});
                if let Some(hold) = self.st.port_hold {
                    p["hold"] = json!(hold.name());
                }
                if self.engine("sch.place.port", p).is_some() {
                    self.st.port = next_name_by(&self.st.port, super::prefs::auto_increment().0);
                }
            }
            Tool::SheetSymbol => match self.st.child {
                Some(child) => {
                    self.engine("sch.place.sheet_symbol", json!({"sheet": sheet, "at": [at.x, at.y], "child_sheet": child}));
                }
                None => {
                    let name = self.next_schematic_name();
                    self.engine("sch.place.sheet_symbol", json!({"sheet": sheet, "at": [at.x, at.y], "name": name, "file": coppercraft_engine::commands::sheet_file_name(&self.session.project, &name)}));
                }
            },
            Tool::SheetEntry => match self.sch_entry_placement(sheet, raw) {
                Some((id, _, entry)) => {
                    let p = json!({"sheet": sheet, "id": id, "name": entry.name, "io": entry.io, "side": entry.side, "offset": entry.offset});
                    if self.engine("sch.place.sheet_entry", p).is_some() {
                        self.st.entry = next_name_by(&self.st.entry, super::prefs::auto_increment().0);
                    }
                }
                None => self.messages.push("click a sheet symbol edge to add an entry there".into()),
            },
            Tool::Bus { mut points } => {
                self.sch_wire_click(&mut points, at);
                self.st.tool = Some(Tool::Bus { points });
            }
            Tool::BusEntry => {
                self.engine("sch.place.bus_entry", json!({"sheet": sheet, "at": [at.x, at.y], "dir": DIRS[self.st.dir]}));
            }
            Tool::Text => {
                self.engine("sch.place.text", json!({"sheet": sheet, "at": [at.x, at.y], "text": self.st.text}));
            }
            Tool::Parameter => {
                let (name, value) = self.st.text.split_once('=').unwrap_or((self.st.text.as_str(), ""));
                self.engine("sch.place.parameter", json!({"sheet": sheet, "at": [at.x, at.y], "name": name.trim(), "value": value.trim()}));
            }
            Tool::SignalHarness { mut points } => {
                let at = self.harness_snap(sheet, at);
                self.sch_wire_click(&mut points, at);
                self.st.tool = Some(Tool::SignalHarness { points });
            }
            Tool::HarnessConnector => {
                let known = self.session.project.harness_types.iter().any(|t| t.name == self.st.harness_type);
                let mut p = json!({"sheet": sheet, "at": [at.x, at.y], "type": self.st.harness_type, "side": SIDES[self.st.harness_side]});
                if !known {
                    let names: Vec<String> = self.st.harness_signals.split(',').map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect();
                    p["entries"] = json!(names);
                }
                self.engine("sch.place.harness_connector", p);
            }
            Tool::HarnessEntry => match self.harness_connector_at(sheet, raw) {
                Some((id, offset)) => {
                    let p = json!({"sheet": sheet, "id": id, "name": self.st.harness_entry, "offset": offset});
                    if self.engine("sch.place.harness_entry", p).is_some() {
                        self.st.harness_entry = next_name_by(&self.st.harness_entry, super::prefs::auto_increment().0);
                    }
                }
                None => self.messages.push("click inside a harness connector to add an entry at that height".into()),
            },
            Tool::NoErc { specific } => {
                let violation = specific.then(|| NO_ERC_RULES[self.st.no_erc_rule].0);
                self.engine("sch.place.no_erc", json!({"sheet": sheet, "at": [at.x, at.y], "violation": violation}));
            }
            Tool::Area { kind, first } => {
                let (cmd, _, mode) = AREAS[kind];
                match (first, mode) {
                    (_, "click") => {
                        let done = self.engine(cmd, json!({"sheet": sheet, "at": [raw.x, raw.y]})).is_some();
                        if cmd == "edit.change" && done {
                            // As Altium: the picked object opens in Properties and the tool keeps
                            // running for the next pick (sch_tool_props steps aside for it).
                            self.show_panel("view.panel.properties");
                        } else if cmd.ends_with("_of") && done {
                            self.st.tool = None;
                        }
                    }
                    (None, _) => self.st.tool = Some(Tool::Area { kind, first: Some(at) }),
                    (Some(a), _) => {
                        self.engine(cmd, json!({"sheet": sheet, "a": [a.x, a.y], "b": [at.x, at.y]}));
                        self.st.tool = None;
                    }
                }
            }
            Tool::SheetFrom { device, path } => {
                let path = std::path::Path::new(&path);
                let p = if device {
                    json!({"sheet": sheet, "at": [at.x, at.y], "name": path.file_stem().map(|s| s.to_string_lossy()), "folder": path.parent()})
                } else {
                    json!({"sheet": sheet, "at": [at.x, at.y], "path": path})
                };
                let cmd = if device { "sch.place.device_sheet_symbol" } else { "sch.place.add_sheet_from_file" };
                if self.engine(cmd, p).is_some() {
                    self.st.tool = None;
                }
            }
            Tool::Graphic { path, first } => self.graphic_click(sheet, at, path, first),
            Tool::BreakWire => self.break_wire_click(sheet, raw),
            Tool::Draw { kind, mut points } => {
                points.push(at);
                let done = DRAWS[kind].2 == points.len();
                self.st.tool = Some(Tool::Draw { kind, points });
                if done {
                    self.sch_finish_draw();
                }
            }
            Tool::SmartPaste => match self.array_command(sheet, at) {
                Some((command, p)) => _ = self.engine(command, p),
                None => self.messages.push("Smart Paste: type or paste names in Properties, or copy labels, ports or a part first".into()),
            },
            Tool::PasteArray if paste_array_copies(self.st.count as usize, self.st.cols as usize).is_none() => {
                self.messages.push(format!("Paste Array supports up to {PASTE_ARRAY_LIMIT} copies. Reduce the rows or columns in Properties."));
            }
            Tool::PasteArray if self.keys.clip.is_none() => self.st.tool = None,
            Tool::PasteArray => match self.array_command(sheet, at) {
                Some((command, p)) => {
                    if self.engine(command, p).is_some() {
                        self.st.tool = None;
                    }
                }
                None => self.messages.push("Paste Array step is outside the coordinate range. Reduce the step in Properties.".to_string()),
            },
        }
        true
    }

    /// The port the Port tool would place at `at`, as `sch.place.port` makes it.
    fn sch_port(&self, at: Point) -> sch::Port {
        let width = sch::Port::fit_width(&self.st.port);
        let at = port_place(self.snap_sheet(), at, width, false, self.st.port_hold);
        sch::Port { at, name: self.st.port.clone(), io: PORT_IOS[self.st.port_io], width, height: 100 * MIL, ..Default::default() }
    }

    /// Share the snapped placement between the preview and the click.
    fn sch_entry_placement(&self, sheet: usize, raw: Point) -> Option<(u64, &sch::SheetSymbol, sch::SheetEntry)> {
        let s = self.session.project.sheets.get(sheet)?;
        s.items.iter().rev().find_map(|i| {
            let sch::Kind::SheetSymbol(sym) = &i.kind else { return None };
            let x = raw.x - sym.at.x;
            let y = sym.at.y - raw.y;
            let (w, h) = (sym.size.x, sym.size.y);
            let slack = 50 * MIL;
            if !(-slack..=w + slack).contains(&x) || !(-slack..=h + slack).contains(&y) {
                return None;
            }
            let edges = [
                (x.abs(), sch::Side::Left, y, h), ((w - x).abs(), sch::Side::Right, y, h),
                (y.abs(), sch::Side::Top, x, w), ((h - y).abs(), sch::Side::Bottom, x, w),
            ];
            let (_, side, along, length) = edges.into_iter().min_by_key(|edge| edge.0)?;
            let offset = entry_offset(along, length, super::viewcmds::sheet_step());
            let io = PORT_IOS[self.st.entry_io];
            let entry = sch::SheetEntry { name: self.st.entry.clone(), side, offset, io, ..Default::default() };
            Some((i.id.0, sym, entry))
        })
    }

    pub(super) fn select_sheet_entry(&mut self, raw: Point, tol: Coord) -> bool {
        self.st.selected_entry = None;
        let Some(sheet) = self.sheet_index() else { return false };
        if !super::sch_filter::entries_pickable() {
            return false;
        }
        let Some((symbol, index)) = view::pick_sheet_entry(&self.session.project.sheets[sheet], raw, tol) else { return false };
        let _ = self.session.run("edit.select", json!({"items": []}));
        self.st.selected_entry = Some(SelectedEntry { sheet, symbol, index, edits: self.session.edits });
        true
    }

    pub(super) fn selected_sheet_entry(&self) -> Option<(usize, u64, usize, &sch::SheetSymbol, &sch::SheetEntry)> {
        let selected = self.st.selected_entry?;
        if self.sheet_index() != Some(selected.sheet) || self.session.edits != selected.edits || !self.session.selection.is_empty() {
            return None;
        }
        let (symbol, entry) = view::sheet_entry_ref(self.session.project.sheets.get(selected.sheet)?, selected.symbol, selected.index)?;
        Some((selected.sheet, selected.symbol, selected.index, symbol, entry))
    }

    pub(super) fn update_selected_sheet_entry(&mut self, name: Option<String>, io: Option<sch::PortIo>) {
        let Some((sheet, id, index, _, _)) = self.selected_sheet_entry() else { return };
        let params = json!({"sheet": sheet, "id": id, "entry": index, "name": name, "io": io});
        if self.engine("sch.sheet_entry.set", params).is_some() {
            self.st.selected_entry = Some(SelectedEntry { sheet, symbol: id, index, edits: self.session.edits });
        }
    }

    /// Start dragging the sheet entry under the press, which `select_sheet_entry` has just selected.
    pub(super) fn start_entry_drag(&mut self, start: Point) {
        let Some((sheet, symbol, index, name, from)) = self.selected_sheet_entry().map(|(sheet, symbol, index, _, entry)| (sheet, symbol, index, entry.name.clone(), (entry.side, entry.offset))) else { return };
        self.st.entry_drag = Some(EntryDrag { sheet, symbol, index, name, from });
        (self.drag, self.drag_view) = (Some(start), None);
    }

    fn entry_drag_spot(&self, sheet: usize, symbol: u64, raw: Point) -> Option<(sch::Side, Coord)> {
        let (id, _, entry) = self.sch_entry_placement(sheet, raw)?;
        (id == symbol).then_some((entry.side, entry.offset))
    }

    fn entry_drag_key(side: sch::Side, offset: Coord) -> Point {
        Point { x: offset, y: match side { sch::Side::Left => 0, sch::Side::Right => 1, sch::Side::Top => 2, sch::Side::Bottom => 3 } }
    }

    /// Show a dragged sheet entry at pointer point `now`, refusing a place another entry has.
    pub(super) fn entry_drag_preview(&mut self, now: Point) {
        let Some((sheet, symbol, index, from, name)) = self.st.entry_drag.as_ref().map(|d| (d.sheet, d.symbol, d.index, d.from, d.name.clone())) else { return };
        self.opts.preview_plain = false;
        let Some((side, offset)) = self.entry_drag_spot(sheet, symbol, now) else {
            (self.drag_view, self.opts.drag_refused, self.opts.drag_feedback) = (None, None, None);
            return;
        };
        if (side, offset) == from {
            (self.drag_view, self.opts.drag_refused, self.opts.drag_feedback) = (None, None, None);
            return;
        }
        let key = Self::entry_drag_key(side, offset);
        if self.opts.drag_refused == Some(key) {
            return;
        }
        if self.opts.drag_refused.is_none() && self.drag_view.as_ref().is_some_and(|v| v.0 == key) {
            return;
        }
        let params = json!({"sheet": sheet, "id": symbol, "entry": name, "index": index, "side": side, "offset": offset});
        match self.session.preview_with_result("sch.sheet_entry.move", params) {
            Ok((p, _)) => {
                (self.drag_view, self.opts.drag_refused, self.opts.drag_feedback) = (Some((key, p)), None, None);
            }
            Err(e) => {
                self.opts.drag_refused = Some(key);
                self.opts.drag_feedback = Some(super::tools::LengthFeedback::refusal(e.to_string()));
            }
        }
    }

    /// Finish dragging a sheet entry at pointer point `end`: one move command, or a refusal there.
    pub(super) fn finish_entry_drag(&mut self, end: Point) {
        let Some(drag) = self.st.entry_drag.take() else { return };
        self.drag = None;
        self.opts.drag_text = None;
        (self.opts.drag_refused, self.opts.drag_feedback) = (None, None);
        let view = self.drag_view.take();
        let Some((side, offset)) = self.entry_drag_spot(drag.sheet, drag.symbol, end) else { return };
        if (side, offset) == drag.from {
            return;
        }
        let params = json!({"sheet": drag.sheet, "id": drag.symbol, "entry": drag.name, "index": drag.index, "side": side, "offset": offset});
        let (sheet, symbol, index) = (drag.sheet, drag.symbol, drag.index);
        self.drag_view = view.filter(|v| v.0 == Self::entry_drag_key(side, offset));
        self.engine_job("sch.sheet_entry.move", params, move |shell, result| {
            if result.is_some() {
                shell.st.selected_entry = Some(SelectedEntry { sheet, symbol, index, edits: shell.session.edits });
            }
        });
    }

    /// Canvas input and preview while one of these tools is active. Returns false when none is,
    /// so the normal tools run instead.
    pub(super) fn sch_tool_frame(&mut self, resp: &egui::Response, p: &egui::Painter, xf: view::Xf) -> bool {
        self.lining_zoom(&xf);
        // A part dragged from the Components panel and let go over the canvas goes down where it lands.
        if let Some(drag) = resp.dnd_release_payload::<super::panels::PartDrag>()
            && let Some(at) = resp.hover_pos().or(resp.interact_pointer_pos())
        {
            if !matches!(&self.tool, super::tools::Tool::PlacePart { part, .. } if *part == drag.0) {
                self.pick_part(drag.0.clone());
            }
            let tol = (8.0 / xf.zoom * view::NM_PER_MIL) as coppercraft_model::geom::Coord;
            self.tool_click(xf.world(at), super::tools::Click::Left, tol);
        }
        if self.st.tool.is_none() {
            self.st.array_ghost = None;
            return false;
        }
        if self.sheet_index().is_none() {
            self.st.tool = None;
            return false;
        }
        let raw = self.pointer(resp, &xf);
        if self.two_points() {
            self.canvas_drag(resp, &xf, raw, (super::tools::PICK_PX / xf.zoom * view::NM_PER_MIL) as Coord);
        }
        let right = self.right_clicked(resp);
        if let Some(raw) = raw {
            let click = if resp.double_clicked() {
                Some(Click::Double)
            } else if resp.clicked() {
                Some(Click::Left)
            } else if right {
                Some(Click::Right)
            } else {
                None
            };
            if let Some(c) = click {
                self.sch_tool_click(raw, c);
            }
        }
        self.array_ghost_sync();
        if let (Some(raw), Some(tool)) = (raw, &self.st.tool) {
            self.sch_tool_draw(p, &xf, tool, raw);
            if *tool != Tool::SheetEntry {
                self.snap_marker(p, &xf, raw);
            }
        }
        true
    }

    fn sch_tool_draw(&self, p: &egui::Painter, xf: &view::Xf, tool: &Tool, raw: Point) {
        let (at, guides) = self.sch_line(raw);
        self.draw_lines_up(p, xf, &guides);
        self.draw_edge_size(p, xf, at);
        let navy = Color32::from_rgb(0x00, 0x00, 0x80);
        let c = xf.p(at);
        let thin = Stroke::new(1.0, navy);
        let cross = || {
            p.line_segment([c - vec2(6.0, 0.0), c + vec2(6.0, 0.0)], thin);
            p.line_segment([c - vec2(0.0, 6.0), c + vec2(0.0, 6.0)], thin);
        };
        let font = FontId::proportional(xf.len(100 * MIL).max(9.0));
        match tool {
            Tool::Port => view::port(p, xf, &self.sch_port(at), &sch::Style::default()),
            Tool::SheetSymbol => {
                let r = egui::Rect::from_min_size(c, vec2(xf.len(1500 * MIL), xf.len(1000 * MIL)));
                p.rect(r, 0.0, Color32::from_rgba_unmultiplied(0x80, 0xC0, 0x80, 0x50), Stroke::new(1.5, navy), StrokeKind::Inside);
                let child = self.st.child.and_then(|i| self.session.project.sheets.get(i))
                    .map_or_else(|| self.next_schematic_name(), |s| s.name.clone());
                p.text(r.min - vec2(0.0, 2.0), Align2::LEFT_BOTTOM, child, font, navy);
            }
            Tool::SheetEntry => {
                if let Some((_, symbol, entry)) = self.sheet_index().and_then(|sheet| self.sch_entry_placement(sheet, raw)) {
                    view::sheet_entry(p, xf, symbol, &entry, true);
                }
            }
            Tool::Bus { points, .. } => {
                let mut all = points.clone();
                if let Some(&last) = points.last() {
                    all.extend(self.sch_wire_path(last, at));
                }
                cross();
                if all.len() >= 2 {
                    p.add(Shape::line(all.iter().map(|q| xf.p(*q)).collect(), Stroke::new(xf.len(30 * MIL).max(3.0), navy)));
                }
            }
            Tool::BusEntry => {
                let d = xf.len(100 * MIL);
                let (dx, dy) = match DIRS[self.st.dir] {
                    "down_right" => (d, d),
                    "up_right" => (d, -d),
                    "up_left" => (-d, -d),
                    _ => (-d, d),
                };
                p.line_segment([c, c + vec2(dx, dy)], Stroke::new(xf.len(10 * MIL).max(1.5), navy));
            }
            Tool::SignalHarness { points } => {
                let at = self.sheet_index().map_or(at, |sh| self.harness_snap(sh, at));
                let mut all = points.clone();
                if let Some(&last) = points.last() {
                    all.extend(self.sch_wire_path(last, at));
                }
                let teal = Color32::from_rgb(0x00, 0x77, 0x6B);
                let c = xf.p(at);
                p.line_segment([c - vec2(6.0, 0.0), c + vec2(6.0, 0.0)], Stroke::new(1.0, teal));
                p.line_segment([c - vec2(0.0, 6.0), c + vec2(0.0, 6.0)], Stroke::new(1.0, teal));
                if all.len() >= 2 {
                    p.add(Shape::line(all.iter().map(|q| xf.p(*q)).collect(), Stroke::new(xf.len(60 * MIL).max(4.0), teal)));
                }
            }
            Tool::HarnessConnector => {
                let n = self.st.harness_signals.split(',').filter(|n| !n.trim().is_empty()).count().max(1) as Coord;
                let r = egui::Rect::from_min_size(c, vec2(xf.len(1000 * MIL), xf.len(200 * MIL * (n + 1))));
                let teal = Color32::from_rgb(0x00, 0x77, 0x6B);
                p.rect(r, 0.0, Color32::from_rgba_unmultiplied(0x00, 0x77, 0x6B, 0x30), Stroke::new(1.5, teal), StrokeKind::Inside);
                p.text(r.min - vec2(0.0, 2.0), Align2::LEFT_BOTTOM, &self.st.harness_type, font, teal);
            }
            Tool::HarnessEntry => {
                cross();
                p.text(c + vec2(8.0, -8.0), Align2::LEFT_BOTTOM, &self.st.harness_entry, font, navy);
            }
            Tool::Text => {
                cross();
                p.text(c, Align2::LEFT_BOTTOM, &self.st.text, font, Color32::BLACK);
            }
            Tool::Parameter => {
                cross();
                let value = self.st.text.split_once('=').map_or("", |x| x.1);
                p.text(c, Align2::LEFT_BOTTOM, value, font, Color32::BLACK);
            }
            Tool::NoErc { specific } => view::no_erc(p, c, xf.len(40 * MIL).max(4.0), *specific, xf.len(coppercraft_model::sch_look::LINE_W).max(1.0)),
            Tool::Area { kind, first } => {
                cross();
                if let Some(a) = first {
                    let blue = Stroke::new(1.0, Color32::from_rgb(0x30, 0x60, 0xE0));
                    if AREAS[*kind].2 == "line" {
                        p.line_segment([xf.p(*a), c], blue);
                    } else {
                        p.rect_stroke(egui::Rect::from_two_pos(xf.p(*a), c), 0.0, blue, StrokeKind::Middle);
                    }
                }
            }
            Tool::Graphic { first, .. } => {
                cross();
                if let Some(a) = first {
                    p.rect_stroke(egui::Rect::from_two_pos(xf.p(*a), c), 0.0, Stroke::new(1.0, navy), StrokeKind::Middle);
                }
            }
            Tool::BreakWire => self.break_wire_preview(p, xf, raw),
            Tool::Draw { kind, points } => {
                cross();
                let blue = Stroke::new(1.5, Color32::from_rgb(0x00, 0x00, 0xFF));
                let mut all = points.clone();
                all.push(at);
                let q: Vec<egui::Pos2> = all.iter().map(|x| xf.p(*x)).collect();
                match (DRAWS[*kind].0.rsplit('.').next().unwrap_or(""), q.as_slice()) {
                    ("full_circle" | "arc", [o, r, ..]) => {
                        p.circle_stroke(*o, o.distance(*r), blue);
                    }
                    ("ellipse", [o, r]) => {
                        let (rx, ry) = ((r.x - o.x).abs(), (r.y - o.y).abs());
                        p.add(Shape::closed_line((0..48).map(|i| { let t = i as f32 / 48.0 * std::f32::consts::TAU; *o + vec2(rx * t.cos(), ry * t.sin()) }).collect(), blue));
                    }
                    ("parameter_set", _) => {
                        p.text(c + vec2(8.0, -8.0), Align2::LEFT_BOTTOM, format!("ClassName = {}", self.st.pset_class), font, Color32::from_rgb(0xC0, 0, 0));
                    }
                    (_, [a, b]) if DRAWS[*kind].2 == 2 => {
                        p.rect_stroke(egui::Rect::from_two_pos(*a, *b), 0.0, blue, StrokeKind::Middle);
                    }
                    (_, q) if q.len() >= 2 => {
                        p.add(Shape::line(q.to_vec(), blue));
                    }
                    _ => {}
                }
            }
            Tool::SheetFrom { path, .. } => {
                cross();
                let name = std::path::Path::new(path).file_stem().map_or(String::new(), |s| s.to_string_lossy().into_owned());
                p.text(c + vec2(8.0, -8.0), Align2::LEFT_BOTTOM, name, font, navy);
            }
            Tool::SmartPaste | Tool::PasteArray => {
                cross();
                let say = |text: &str, ink| _ = p.text(c + vec2(8.0, -8.0), Align2::LEFT_BOTTOM, text, font.clone(), ink);
                match self.st.array_ghost.as_ref().map(|g| &g.view) {
                    Some(Ok(ghost)) => ghost.draw(p, xf, at),
                    Some(Err(why)) => say(why, solidcraft_theme::Tokens::get().error),
                    None if matches!(tool, Tool::SmartPaste) => say("Type the names in Properties", navy),
                    None => say("Array exceeds the coordinate range", solidcraft_theme::Tokens::get().error),
                }
            }
        }
    }

    /// Paste Array's row and column steps in mil: fitted to the copy unless typed.
    fn array_steps(&self, clip: &serde_json::Value) -> ([i64; 2], i64) {
        if self.st.fit { array::fit(&array::boxes(clip)) } else { (self.st.step, self.st.col_step) }
    }

    /// The active tool's options in the Properties panel. Returns false when none is active.
    /// Change is running and has picked an object, which Properties shows.
    pub(super) fn change_picked(&self) -> bool {
        matches!(self.st.tool, Some(Tool::Area { kind, .. }) if AREAS[kind].0 == "edit.change") && !self.session.selection.is_empty()
    }

    pub(super) fn sch_tool_props(&mut self, ui: &mut Ui) -> bool {
        let Some(tool) = self.st.tool.clone() else { return false };
        // Change with an object picked: Properties edits that object while the tool runs on.
        if self.change_picked() {
            tool_rows::panel(ui, tool.name(), "Click another object to change it, or press Esc to stop.", |_ui| {});
            return false;
        }
        let sheets: Vec<(usize, String)> = self.session.project.sheets.iter().enumerate().map(|(i, s)| (i, s.name.clone())).collect();
        let me = self.sheet_index();
        // Tab while placing puts the keyboard in the first text field (Tab again walks the rest).
        let focus = std::mem::take(&mut self.opts.focus);
        let mm = self.units_mm;
        let rotate = self.keys.shortcut("edit.rotate", Context::Schematic);
        let fit = if matches!(&tool, Tool::PasteArray) && self.st.fit {
            self.keys.clip.as_ref().map(|clip| array::fit(&array::boxes(clip)))
        } else {
            None
        };
        let draw_id = match &tool {
            Tool::Draw { kind, .. } => DRAWS[*kind].0.rsplit('.').next().unwrap_or(""),
            _ => "",
        };
        let next = match &tool {
            Tool::Port => "Click the sheet to place the port, or press Esc to stop. X swaps the end the port is held by.".into(),
            Tool::SheetEntry => "Click a sheet symbol edge to add an entry there, or press Esc to stop.".into(),
            Tool::SheetSymbol => "Click the sheet to place the sheet symbol, or press Esc to stop.".into(),
            Tool::BusEntry => "Click the sheet to place the bus entry, or press Esc to stop.".into(),
            Tool::Text => "Click the sheet to place the text, or press Esc to stop.".into(),
            Tool::Parameter => "Click the sheet to place the parameter, or press Esc to stop.".into(),
            Tool::Bus { .. } => "Click each corner, right-click to finish, and name it with a net label like D[0..7].".into(),
            Tool::SignalHarness { .. } => "Click corners from one harness connector's exit square to another's, then right-click to finish.".into(),
            Tool::HarnessConnector => "Click the sheet to place the harness connector, or press Esc to stop.".into(),
            Tool::HarnessEntry => "Click inside a harness connector at the height of the new entry, or press Esc to stop.".into(),
            Tool::NoErc { specific: false } => "Click a pin end or blanket edge, or press Esc to stop.".into(),
            Tool::NoErc { specific: true } => "Click a pin, sheet entry, or blanket edge, or press Esc to stop.".into(),
            Tool::Area { kind, first } => match (AREAS[*kind].2, first.is_some()) {
                ("click", _) => "Click objects to pick them, or press Esc to stop.".into(),
                ("line", false) => "Click where the line starts.".into(),
                ("line", true) => "Click where the line ends.".into(),
                (_, false) => "Click the first corner of the box.".into(),
                (_, true) => "Click the opposite corner.".into(),
            },
            Tool::Graphic { first, .. } => (if first.is_none() { "Click one corner of the picture." } else { "Click the opposite corner." }).into(),
            Tool::BreakWire => break_wire::hint(),
            Tool::SheetFrom { path, .. } => format!("Click where the top left corner of the sheet symbol for {path} goes."),
            Tool::Draw { .. } => draw_next(draw_id).into(),
            Tool::SmartPaste => "Set the names and copies, then click where the first name goes, or press Esc to stop.".into(),
            Tool::PasteArray => {
                if paste_array_copies(self.st.count as usize, self.st.cols as usize).is_some() {
                    "Click where the first copy goes, or press Esc to stop.".into()
                } else {
                    format!("Use up to {PASTE_ARRAY_LIMIT} copies in total.")
                }
            }
        };
        let harness_list = if matches!(tool, Tool::HarnessConnector) { harness_types(&self.session.project) } else { vec![] };
        let st = &mut self.st;
        tool_rows::panel(ui, tool.name(), &next, |ui| match tool {
            Tool::Port => rows::section(ui, |ui| {
                tool_rows::text(ui, "Name", "The port name shown on the sheet", &mut st.port, "", false);
                io_row(ui, &mut st.port_io);
            }),
            Tool::SheetEntry => rows::section(ui, |ui| {
                tool_rows::text(ui, "Name", "The entry name shown on the sheet symbol", &mut st.entry, "", false);
                io_row(ui, &mut st.entry_io);
            }),
            Tool::SheetSymbol => rows::section(ui, |ui| {
                rows::row(ui, "Sheet", "The sheet this symbol opens, or unlinked until a sheet is made", |ui| {
                    let now = st.child.and_then(|c| sheets.iter().find(|s| s.0 == c)).map_or("Unlinked symbol", |s| s.1.as_str());
                    rows::dropdown(ui, ui.available_width(), now, |ui| {
                        if ui.selectable_label(st.child.is_none(), "Unlinked symbol").clicked() {
                            st.child = None;
                        }
                        for (i, name) in sheets.iter().filter(|s| Some(s.0) != me) {
                            if ui.selectable_label(st.child == Some(*i), name).clicked() {
                                st.child = Some(*i);
                            }
                        }
                    });
                });
            }),
            Tool::BusEntry => rows::section(ui, |ui| {
                let tip = match &rotate {
                    Some(key) => format!("Which way the bus entry points ({key})"),
                    None => "Which way the bus entry points".to_string(),
                };
                rows::row(ui, "Direction", &tip, |ui| {
                    if let Some(i) = rows::segmented(ui, ui.available_width(), st.dir, &DIR_CHOICES) {
                        st.dir = i;
                    }
                });
            }),
            Tool::Text => rows::section(ui, |ui| {
                tool_rows::text(ui, "Text", "The text to place on the sheet", &mut st.text, "", false);
            }),
            Tool::Parameter => rows::section(ui, |ui| {
                tool_rows::text(ui, "Parameter", "The sheet gets this parameter and the text shows its value", &mut st.text, "Name=Value", false);
            }),
            Tool::SignalHarness { .. } => rows::section(ui, |ui| {
                tool_rows::text(ui, "Name", "The harness name; leave it empty for none", &mut st.harness_name, "", false);
            }),
            Tool::HarnessConnector => rows::section(ui, |ui| {
                let open = std::mem::take(&mut st.harness_open);
                if let Some(v) = tool_rows::combo(ui, "Harness", "The harness type to place; pick one or type a new name", &st.harness_type, "Harness type", &harness_list.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), open) {
                    let v = v.trim();
                    if !v.is_empty() && !v.eq_ignore_ascii_case(&st.harness_type) {
                        st.harness_type = v.to_string();
                    }
                    if let Some((name, signals)) = harness_list.iter().find(|(n, _)| n.eq_ignore_ascii_case(v)) {
                        (st.harness_type, st.harness_signals) = (name.clone(), signals.join(", "));
                    }
                }
                tool_rows::text(ui, "Signals", "The signal names, separated by commas", &mut st.harness_signals, "", false);
                rows::row(ui, "Exit side", "Which side of the connector the harness exits", |ui| {
                    if let Some(i) = rows::segmented(ui, ui.available_width(), st.harness_side, &SIDE_CHOICES) {
                        st.harness_side = i;
                    }
                });
            }),
            Tool::HarnessEntry => rows::section(ui, |ui| {
                tool_rows::text(ui, "Name", "The entry name shown in the connector", &mut st.harness_entry, "", false);
            }),
            Tool::NoErc { specific: true } => rows::section(ui, |ui| {
                rows::row(ui, "Violation", "The ERC violation this marker waives", |ui| {
                    let now = NO_ERC_RULES[st.no_erc_rule].1;
                    rows::dropdown(ui, ui.available_width(), now, |ui| {
                        for (i, (_, label)) in NO_ERC_RULES.iter().enumerate() {
                            if ui.selectable_label(i == st.no_erc_rule, *label).clicked() {
                                st.no_erc_rule = i;
                            }
                        }
                    });
                });
            }),
            Tool::Draw { .. } => draw_props(ui, draw_id, st, focus),
            Tool::SmartPaste => rows::section(ui, |ui| st.smart.ui(ui)),
            Tool::PasteArray => paste_array_props(ui, st, fit, mm),
            Tool::Bus { .. } | Tool::NoErc { specific: false } | Tool::Area { .. } | Tool::Graphic { .. } | Tool::BreakWire | Tool::SheetFrom { .. } => {}
        });
        true
    }

    /// A canvas click from anywhere (the canvas or the dev hook): these tools first, then the rest.
    pub(super) fn any_click(&mut self, raw: Point, click: Click, tol: Coord) {
        // A Net box's eyedropper takes the click first; a right click stops it.
        if super::net_pick::active() {
            match click {
                Click::Left => {
                    self.net_pick_click(raw, tol);
                }
                _ => super::net_pick::cancel(),
            }
            return;
        }
        if click == Click::Left && self.measure_click(raw, tol) {
            return;
        }
        if matches!(click, Click::Left | Click::Right) && self.pe_click(raw, click == Click::Left, tol) {
            return;
        }
        if click != Click::Ctrl && self.sch_tool_click(raw, click) {
            return;
        }
        self.tool_click(raw, click, tol);
    }
}

fn io_row(ui: &mut Ui, value: &mut usize) {
    rows::row(ui, "I/O Type", "How the port connects to other sheets", |ui| {
        if let Some(i) = rows::segmented(ui, ui.available_width(), *value, &IO_CHOICES) {
            *value = i;
        }
    });
}

fn draw_next(id: &str) -> &'static str {
    match id {
        "off_sheet_connector" => "Click where the connector goes: same-named connectors on any sheet are one net.",
        "differential_pair" => "Place it on a wire or the perimeter of a blanket.",
        "net_class" | "parameter_set" => "Click a wire: its net goes in this net class on the PCB.",
        "elliptical_arc" => "Click the center, the corner of the radii box, then the end of the arc (counter-clockwise from the right).",
        "arc" => "Click the center, the start, then the end (counter-clockwise).",
        "full_circle" | "ellipse" => "Click the center, then the edge.",
        "blanket" => "Click two corners, or drag: every net with a wire or label inside gets the class, pairs and impedance.",
        "compile_mask" => "Click two corners, or drag: parts wholly inside are left out of the netlist and PCB.",
        "line" | "polygon" => "Click points, then right-click to finish.",
        "bezier" => "Click 4, 7, 10... points, then right-click to finish.",
        _ => "Click two corners, or drag.",
    }
}

fn draw_props(ui: &mut Ui, id: &str, st: &mut State, focus: bool) {
    let settings = matches!(id, "text_frame" | "note" | "off_sheet_connector" | "differential_pair" | "blanket" | "net_class" | "parameter_set");
    if !settings {
        return;
    }
    rows::section(ui, |ui| match id {
        "text_frame" | "note" => rows::row(ui, "Text", "The text in the frame", |ui| {
            rows::lines(ui, &mut st.frame_text, "");
        }),
        "off_sheet_connector" => {
            tool_rows::text(ui, "Name", "The connector name; same-named connectors join", &mut st.port, "", false);
        }
        "differential_pair" => {
            tool_rows::text(ui, "Pair", "The differential pair name", &mut st.pset_name, "", false);
            if let Some(on) = rows::toggle(ui, "Negative", "The negative side of the pair; off places the positive side", st.pair_neg) {
                st.pair_neg = on;
            }
        }
        "blanket" => {
            tool_rows::text(ui, "Name", "The blanket name", &mut st.pset_name, "", focus);
            tool_rows::text(ui, "Net Class", "The net class the nets inside take", &mut st.pset_class, "", false);
            if let Some(on) = rows::toggle(ui, "Diff pairs", "Pair the _P/_N nets inside", st.blanket_pairs) {
                st.blanket_pairs = on;
            }
            tool_rows::text(ui, "Impedance", "The impedance target, such as 90R diff or 50R", &mut st.blanket_imp, "90R diff, or 50R", false);
        }
        "net_class" => {
            tool_rows::text(ui, "Net Class", "The net class the wire's net goes in", &mut st.pset_class, "", focus);
        }
        "parameter_set" => {
            tool_rows::text(ui, "Name", "The parameter set name", &mut st.pset_name, "", focus);
            tool_rows::text(ui, "Net Class", "The net class the net goes in", &mut st.pset_class, "", false);
        }
        _ => {}
    });
}

fn len_to_mil(text: &str) -> Option<i64> {
    let nm = len(text)?;
    let half = MIL / 2;
    Some(if nm >= 0 { (nm + half) / MIL } else { -((-nm + half) / MIL) })
}

fn paste_array_props(ui: &mut Ui, st: &mut State, fit: Option<([i64; 2], i64)>, mm: bool) {
    // Fitted steps show what the click will use; typing a step stops fitting.
    if st.fit && let Some(fit) = fit {
        (st.step, st.col_step) = fit;
    }
    let before = (st.step, st.col_step);
    rows::section(ui, |ui| {
        rows::row(ui, "Rows", "How many copies go down each column", |ui| {
            rows::number(ui, egui::DragValue::new(&mut st.count).range(1..=PASTE_ARRAY_LIMIT as u32));
        });
        let mut x = len_text(st.step[0].saturating_mul(MIL), mm);
        if tool_rows::length(ui, "Row step X", "The x offset from one row copy to the next", &mut x, "", mm)
            && let Some(mil) = len_to_mil(&x)
        {
            st.step[0] = mil;
        }
        let mut y = len_text(st.step[1].saturating_mul(MIL), mm);
        if tool_rows::length(ui, "Row step Y", "The y offset from one row copy to the next", &mut y, "", mm)
            && let Some(mil) = len_to_mil(&y)
        {
            st.step[1] = mil;
        }
        rows::row(ui, "Columns", "How many copies go across", |ui| {
            rows::number(ui, egui::DragValue::new(&mut st.cols).range(1..=100));
        });
        let mut col = len_text(st.col_step.saturating_mul(MIL), mm);
        if tool_rows::length(ui, "Col step X", "The x offset from one column copy to the next", &mut col, "", mm)
            && let Some(mil) = len_to_mil(&col)
        {
            st.col_step = mil;
        }
        if let Some(on) = rows::toggle(ui, "Fit copy", "Work out the steps from what is copied so copies do not overlap", st.fit) {
            st.fit = on;
        }
        if (st.step, st.col_step) != before {
            st.fit = false;
        }
        array::increment_ui(ui, &mut st.increment, &mut st.direction);
    });
}

/// The command params for a drawing tool from its clicked points, or None when there are too few.
fn draw_params(kind: usize, pts: &[Point], st: &State) -> Option<serde_json::Value> {
    let id = DRAWS[kind].0.rsplit('.').next().unwrap_or("");
    let xy1 = |q: Point| json!([q.x, q.y]);
    let deg = |o: Point, q: Point| ((q.y - o.y) as f64).atan2((q.x - o.x) as f64).to_degrees().rem_euclid(360.0).round();
    Some(match (id, pts) {
        ("line" | "polygon" | "bezier", pts) if pts.len() >= 2 => json!({"points": xy(pts)}),
        ("full_circle", [o, r]) => json!({"centre": xy1(*o), "radius": o.distance(*r).round() as Coord}),
        ("ellipse", [o, r]) => json!({"centre": xy1(*o), "radius": [(r.x - o.x).abs(), (r.y - o.y).abs()]}),
        ("elliptical_arc", [o, r, a]) => {
            let (rx, ry) = (((r.x - o.x).abs()).max(1) as f64, ((r.y - o.y).abs()).max(1) as f64);
            let end = (((a.y - o.y) as f64) / ry).atan2(((a.x - o.x) as f64) / rx).to_degrees().rem_euclid(360.0).round();
            json!({"centre": xy1(*o), "radius": [rx as Coord, ry as Coord], "start": 0, "end": end})
        }
        ("off_sheet_connector", [at]) => json!({"at": xy1(*at), "name": st.port.trim()}),
        ("net_class", [at]) => json!({"at": xy1(*at), "name": "Net Class", "params": {"ClassName": st.pset_class.trim()}}),
        ("differential_pair", [at]) => json!({"at": xy1(*at), "name": st.pset_name.trim(), "polarity": if st.pair_neg { "negative" } else { "positive" }}),
        ("arc", [o, a, b]) => json!({"centre": xy1(*o), "radius": o.distance(*a).round() as Coord, "start": deg(*o, *a), "end": deg(*o, *b)}),
        ("parameter_set", [at]) => {
            let mut p = json!({"at": xy1(*at), "params": {"ClassName": st.pset_class.trim()}});
            if !st.pset_name.trim().is_empty() {
                p["name"] = json!(st.pset_name.trim());
            }
            p
        }
        ("blanket", [a, b]) => {
            let mut p = json!({"a": xy1(*a), "b": xy1(*b), "name": st.pset_name.trim()});
            if st.blanket_pairs {
                p["differential_pairs"] = json!(true);
            }
            if !st.pset_class.trim().is_empty() {
                p["class"] = json!(st.pset_class.trim());
            }
            if !st.blanket_imp.trim().is_empty() {
                p["impedance"] = json!(st.blanket_imp.trim());
            }
            p
        }
        ("text_frame" | "note", [a, b]) => json!({"a": xy1(*a), "b": xy1(*b), "text": st.frame_text}),
        (_, [a, b]) => json!({"a": xy1(*a), "b": xy1(*b)}),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_bar_text_frame_and_note_start_their_drawing_tools() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.active = shell.docs.iter().position(|doc| doc.sheet().is_some()).unwrap();
        for (command, name) in [("sch.place.text_frame", "Text Frame"), ("sch.place.note", "Note")] {
            shell.dispatch(command);
            assert_eq!(shell.sch_tool_name(), Some(name));
        }
    }

    #[test]
    fn cancelling_a_line_tool_drops_an_empty_one_and_finishes_a_line() {
        use super::*;
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.active = shell.docs.iter().position(|doc| doc.sheet().is_some()).unwrap();
        let sheet = shell.sheet_index().unwrap();
        let n = shell.session.project.sheets[sheet].items.len();
        shell.dispatch("sch.place.drawing_tools.line");
        shell.dispatch("app.cancel");
        assert!(shell.st.tool.is_none(), "no corner yet: the tool closes");
        shell.dispatch("sch.place.drawing_tools.line");
        let (p, q) = (coppercraft_model::geom::pt(1000 * MIL, 1000 * MIL), coppercraft_model::geom::pt(2000 * MIL, 1000 * MIL));
        assert!(shell.sch_tool_click(p, Click::Left));
        shell.dispatch("app.cancel");
        assert_eq!(shell.session.project.sheets[sheet].items.len(), n, "one corner is not a line");
        assert!(shell.sch_tool_click(p, Click::Left));
        assert!(shell.sch_tool_click(q, Click::Left));
        shell.dispatch("app.cancel");
        assert_eq!(shell.session.project.sheets[sheet].items.len(), n + 1, "two corners make a line on cancel");
        let last = shell.session.project.sheets[sheet].items.last().unwrap();
        let sch::Kind::Shape(sch::Shape::Line { a, b, .. }) = &last.kind else { panic!("expected a line") };
        assert_eq!((*a, *b), (p, q));
        shell.dispatch("app.cancel");
        shell.dispatch("edit.undo");
        assert_eq!(shell.session.project.sheets[sheet].items.len(), n);
    }

    #[test]
    fn add_sheet_from_file_places_on_click_and_cross_references_ports() {
        use super::*;
        let dir = std::env::temp_dir().join(format!("coppercraft-app-sheetfile-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut other = coppercraft_engine::session();
        other.run("project.new", json!({"name": "P"})).unwrap();
        other.run("sch.sheet.add", json!({"name": "Power"})).unwrap();
        other.run("sch.place.port", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "name": "VIN", "io": "input"})).unwrap();
        let file = dir.join("Power.ccsch");
        other.run("project.save", json!({"path": file})).unwrap();
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.active = shell.docs.iter().position(|doc| doc.sheet().is_some()).unwrap();
        shell.st.tool = Some(Tool::SheetFrom { device: false, path: file.display().to_string() });
        assert_eq!(shell.sch_tool_name(), Some("Add Sheet From File"));
        assert!(shell.sch_tool_click(coppercraft_model::geom::pt(1000 * MIL, 2000 * MIL), Click::Left));
        assert!(shell.st.tool.is_none(), "one click places it");
        assert_eq!(shell.session.project.sheets.len(), 2);
        assert!(shell.session.project.sheets[0].items.iter().any(|i| matches!(&i.kind, sch::Kind::SheetSymbol(s) if s.entries.len() == 1)));
        // A port on the top sheet with the same name points at the one on Power.
        shell.session.run("sch.place.port", json!({"sheet": 0, "at": ["5000mil", "3000mil"], "name": "VIN", "io": "output"})).unwrap();
        shell.sheet_file_command("reports.port_cross_reference.add_to_sheet");
        let xrefs = |shell: &Shell| coppercraft_connect::xref::port_xrefs(&shell.session.project, 0).iter().filter(|x| x.text.starts_with("[Power")).count();
        assert_eq!(xrefs(&shell), 1);
        shell.sheet_file_command("reports.port_cross_reference.remove_from_sheet");
        assert_eq!(xrefs(&shell), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sheet_symbol_stays_unlinked_until_the_child_is_created_explicitly() {
        use super::*;
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.active = shell.docs.iter().position(|doc| doc.sheet().is_some()).unwrap();
        shell.session.run("sch.place.sheet_symbol", json!({
            "sheet": 0, "at": ["4000mil", "2000mil"], "name": "Sheet2", "file": "Sheet2.SchDoc",
        })).unwrap();
        shell.dispatch("sch.place.sheet_symbol");
        assert_eq!(shell.sch_tool_name(), Some("Sheet Symbol"));
        assert!(shell.sch_tool_click(coppercraft_model::geom::pt(1000 * MIL, 2000 * MIL), Click::Left));
        assert_eq!(shell.session.project.sheets.len(), 1);
        let items = &shell.session.project.sheets[0].items;
        let sch::Kind::SheetSymbol(orphan) = &items[0].kind else { panic!("missing original symbol") };
        assert_eq!(coppercraft_connect::child_sheet(&shell.session.project, orphan), None);
        let sch::Kind::SheetSymbol(symbol) = &items[1].kind else {
            panic!("no sheet symbol was placed")
        };
        assert_eq!(coppercraft_connect::child_sheet(&shell.session.project, symbol), None);
        assert_ne!(symbol.name, orphan.name);
        let id = items[1].id.0;
        shell.session.run("sch.place.sheet_entry", json!({
            "sheet": 0, "id": id, "name": "ENABLE", "side": "left", "offset": "200mil", "io": "input",
        })).unwrap();
        shell.session.run("sch.design.create_sheet_from_symbol", json!({"sheet": 0, "id": id})).unwrap();
        let sch::Kind::SheetSymbol(symbol) = &shell.session.project.sheets[0].items[1].kind else { panic!("missing sheet symbol") };
        assert_eq!(coppercraft_connect::child_sheet(&shell.session.project, symbol), Some(1));
        let sch::Kind::Port(port) = &shell.session.project.sheets[1].items[0].kind else { panic!("missing child port") };
        assert_eq!((port.name.as_str(), port.io), ("ENABLE", sch::PortIo::Input));
        shell.session.undo();
        assert_eq!(shell.session.project.sheets.len(), 1);
        assert_eq!(shell.session.project.sheets[0].items.len(), 2);
        shell.add_document(crate::shell::DocKind::Schematic);
        assert_eq!(shell.session.project.sheets.len(), 2);
        assert_eq!(shell.session.project.sheets[1].name, "Sheet4");
        for item in &shell.session.project.sheets[0].items {
            let sch::Kind::SheetSymbol(symbol) = &item.kind else { panic!("missing sheet symbol") };
            assert_eq!(coppercraft_connect::child_sheet(&shell.session.project, symbol), None);
        }
    }

    #[test]
    fn place_select_and_rename_sheet_entry_without_moving_its_wire() {
        use super::*;
        use coppercraft_model::geom::pt;

        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.active = shell.docs.iter().position(|doc| doc.sheet().is_some()).unwrap();
        let symbol = shell.session.run("sch.place.sheet_symbol", json!({
            "sheet": 0, "at": ["1000mil", "2000mil"], "name": "Child", "file": "Child.SchDoc",
        })).unwrap()["id"].as_u64().unwrap();
        shell.dispatch("sch.place.sheet_entry");
        let top = pt(1500 * MIL, 1990 * MIL);
        let (id, sheet_symbol, preview) = shell.sch_entry_placement(0, top).unwrap();
        assert_eq!((id, preview.side), (symbol, sch::Side::Top));
        let anchor = coppercraft_connect::entry_point(sheet_symbol, &preview);
        assert_eq!(preview.offset % super::super::viewcmds::sheet_step(), 0);
        assert!(shell.sch_tool_click(top, Click::Left));
        assert!(shell.sch_tool_click(top, Click::Right));
        shell.session.run("sch.place.wire", json!({"sheet": 0, "points": [[anchor.x, anchor.y], [anchor.x, anchor.y + 500 * MIL]]})).unwrap();
        let (_, entry) = view::sheet_entry_ref(&shell.session.project.sheets[0], symbol, 0).unwrap();
        assert_eq!(entry, &preview);

        shell.tool_click(anchor, Click::Left, 25 * MIL);
        assert_eq!(shell.selected_sheet_entry().unwrap().4.name, preview.name);
        assert!(shell.session.selection.is_empty());
        shell.update_selected_sheet_entry(Some("ENABLE".into()), Some(sch::PortIo::Output));
        let (_, _, _, sheet_symbol, entry) = shell.selected_sheet_entry().unwrap();
        assert_eq!((entry.name.as_str(), entry.io), ("ENABLE", sch::PortIo::Output));
        assert_eq!(coppercraft_connect::entry_point(sheet_symbol, entry), anchor);
        let wire = &shell.session.project.sheets[0].items[1];
        assert!(matches!(&wire.kind, sch::Kind::Wire { points, .. } if points.contains(&anchor)));
        let wire_id = wire.id.0;
        shell.cancel();
        assert!(shell.selected_sheet_entry().is_none());

        let wire = coppercraft_engine::Sel::Sheet { sheet: 0, id: wire_id };
        shell.session.run("edit.select", json!({"items": [wire]})).unwrap();
        shell.drag_begin(anchor, 25 * MIL);
        assert!(shell.opts.drag_text.is_some(), "the existing wire grip takes priority over the entry");
        assert_eq!(shell.session.selection, [wire]);
        assert!(shell.selected_sheet_entry().is_none());
    }

    fn entry_shell() -> (Shell, u64) {
        use super::*;
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.active = shell.docs.iter().position(|doc| doc.sheet().is_some()).unwrap();
        let symbol = shell.session.run("sch.place.sheet_symbol", json!({
            "sheet": 0, "at": ["1000mil", "3000mil"], "size": ["1000mil", "800mil"], "name": "Child", "file": "Child.SchDoc",
            "entries": [
                {"name": "IN", "side": "left", "offset": "200mil", "io": "input"},
                {"name": "OUT", "side": "right", "offset": "200mil", "io": "output"},
            ],
        })).unwrap()["id"].as_u64().unwrap();
        (shell, symbol)
    }

    fn entry_places(shell: &Shell, symbol: u64) -> Vec<(sch::Side, Coord)> {
        use super::*;
        let Some((sym, _)) = view::sheet_entry_ref(&shell.session.project.sheets[0], symbol, 0) else { panic!("missing sheet symbol") };
        sym.entries.iter().map(|e| (e.side, e.offset)).collect()
    }

    #[test]
    fn delete_removes_the_selected_sheet_entry() {
        use super::*;
        use coppercraft_model::geom::pt;
        let (mut shell, symbol) = entry_shell();
        let anchor = pt(1000 * MIL, 2800 * MIL);
        shell.tool_click(anchor, Click::Left, 25 * MIL);
        assert_eq!(shell.selected_sheet_entry().unwrap().4.name.as_str(), "IN");
        let edits = shell.session.edits;
        shell.dispatch("edit.delete");
        assert!(shell.selected_sheet_entry().is_none());
        assert_eq!(entry_places(&shell, symbol), [(sch::Side::Right, 200 * MIL)]);
        assert!(matches!(&shell.session.project.sheets[0].items[0].kind, sch::Kind::SheetSymbol(_)), "the symbol stays");
        assert_eq!(shell.session.edits, edits + 1, "one undo step");
        shell.dispatch("edit.undo");
        assert_eq!(entry_places(&shell, symbol), [(sch::Side::Left, 200 * MIL), (sch::Side::Right, 200 * MIL)]);
    }

    #[test]
    fn dragging_a_sheet_entry_moves_it_along_and_onto_another_edge_and_esc_puts_it_back() {
        use super::*;
        use coppercraft_model::geom::pt;
        let (mut shell, symbol) = entry_shell();
        let anchor = pt(1000 * MIL, 2800 * MIL);
        shell.tool_click(anchor, Click::Left, 25 * MIL);
        assert_eq!(shell.selected_sheet_entry().unwrap().4.name.as_str(), "IN");
        // Along the left edge to 400mil.
        let along = pt(1000 * MIL, 2600 * MIL);
        let undo = shell.session.undo.len();
        shell.drag_begin(anchor, 25 * MIL);
        shell.drag_preview(along);
        assert!(shell.drag_view.is_some(), "the preview shows it moved");
        assert_eq!(entry_places(&shell, symbol)[0], (sch::Side::Left, 200 * MIL), "the project changes only on drop");
        shell.drag_end(along);
        assert_eq!(entry_places(&shell, symbol), [(sch::Side::Left, 400 * MIL), (sch::Side::Right, 200 * MIL)]);
        assert_eq!(shell.session.undo.len(), undo + 1, "one drag is one undo step");
        assert_eq!(shell.selected_sheet_entry().unwrap().4.name.as_str(), "IN");
        // Onto the top edge at 300mil.
        let top = pt(1300 * MIL, 3000 * MIL);
        shell.drag_begin(pt(1000 * MIL, 2600 * MIL), 25 * MIL);
        shell.drag_preview(top);
        shell.drag_end(top);
        assert_eq!(entry_places(&shell, symbol), [(sch::Side::Top, 300 * MIL), (sch::Side::Right, 200 * MIL)]);
        // Esc during a drag puts it back and adds no undo step.
        let was = entry_places(&shell, symbol);
        let undo = shell.session.undo.len();
        shell.drag_begin(pt(1300 * MIL, 3000 * MIL), 25 * MIL);
        shell.drag_preview(anchor);
        assert!(shell.drag_view.is_some());
        shell.dispatch("app.cancel");
        assert!(shell.drag.is_none() && shell.drag_view.is_none());
        assert_eq!(entry_places(&shell, symbol), was);
        assert_eq!(shell.session.undo.len(), undo);
        // Dropping on another entry is refused in plain words.
        let collide = pt(2000 * MIL, 2800 * MIL);
        shell.drag_begin(pt(1300 * MIL, 3000 * MIL), 25 * MIL);
        shell.drag_preview(collide);
        let refusal = shell.opts.drag_feedback.as_ref().expect("a refusal is shown").lines(true).join(" ");
        assert!(refusal.contains("IN") && refusal.contains("OUT"), "{refusal}");
        shell.drag_end(collide);
        assert_eq!(entry_places(&shell, symbol), was, "a refused drop changes nothing");
        assert_eq!(shell.session.undo.len(), undo);
        assert!(shell.messages.last().is_some_and(|m| m.contains("IN") && m.contains("OUT")), "{:?}", shell.messages.last());
    }

    #[test]
    fn specific_no_erc_uses_its_selected_rule() {
        use super::*;
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.active = shell.docs.iter().position(|doc| doc.sheet().is_some()).unwrap();
        shell.dispatch("sch.place.directives.specific_no_erc");
        assert_eq!(shell.sch_tool_name(), Some("Specific No ERC"));
        shell.st.no_erc_rule = NO_ERC_RULES.iter().position(|(id, _)| *id == "wire_through_pin").unwrap();
        shell.session.run("sch.place.directives.blanket", json!({
            "sheet": 0, "a": ["1003mil", "1000mil"], "b": ["2200mil", "2000mil"],
        })).unwrap();
        shell.session.run("sch.place.net_label", json!({
            "sheet": 0, "at": ["1017mil", "1500mil"], "text": "NEARBY",
        })).unwrap();
        let raw = coppercraft_model::geom::pt(1007 * MIL, 1500 * MIL);
        let preview = shell.sch_point(raw);
        assert_eq!(preview, coppercraft_model::geom::pt(1003 * MIL, 1500 * MIL));
        assert!(shell.sch_tool_click(raw, Click::Left));
        assert!(matches!(&shell.session.project.sheets[0].items[2].kind,
            sch::Kind::NoErc { at, violation: Some(rule) } if *at == preview && rule == "wire_through_pin"));
    }

    #[test]
    fn entries_stay_on_grid_at_custom_symbol_edges() {
        use super::*;
        assert_eq!(entry_offset(750 * MIL, 813 * MIL, 25 * MIL), 700 * MIL);
        assert_eq!(entry_offset(80 * MIL, 813 * MIL, 25 * MIL), 100 * MIL);
    }

    #[test]
    fn port_preview_matches_the_placed_port_for_every_io_type() {
        use super::*;
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.active = shell.docs.iter().position(|doc| doc.sheet().is_some()).unwrap();
        shell.st.port = "SIG".into();
        for (i, io) in PORT_IOS.iter().enumerate() {
            shell.st.port_io = i;
            let at = coppercraft_model::geom::pt((1000 + 500 * i as Coord) * MIL, 2000 * MIL);
            let expected = shell.sch_port(at);
            shell.session.run("sch.place.port", json!({"sheet": 0, "at": [at.x, at.y], "name": shell.st.port, "io": io, "width": sch::Port::fit_width(&shell.st.port)})).unwrap();
            let sheet = &shell.session.project.sheets[0];
            let Some(sch::Kind::Port(placed)) = sheet.items.last().map(|item| &item.kind) else { panic!("no port placed for {io:?}") };
            assert_eq!(expected.shape(), placed.shape(), "{io:?}");
            let gap = coppercraft_model::sch_look::TEXT_GAP;
            assert_eq!(expected.text_place(gap), placed.text_place(gap), "{io:?}");
        }
    }

    #[test]
    fn port_preview_and_click_agree_on_a_wire_going_right() {
        use super::*;
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.active = shell.docs.iter().position(|doc| doc.sheet().is_some()).unwrap();
        let si = shell.sheet_index().unwrap();
        let at = coppercraft_model::geom::pt(2000 * MIL, 2000 * MIL);
        shell.session.run("sch.place.wire", json!({"sheet": si, "points": [[at.x, at.y], [at.x + 1000 * MIL, at.y]]})).unwrap();
        shell.st.port = "LONG_NAME".into();
        shell.dispatch("sch.place.port");
        let shown = shell.sch_port(at);
        assert_eq!(shown.at, at - coppercraft_model::geom::pt(shown.width, 0), "the preview holds the right end on the wire");
        assert!(shell.sch_tool_click(at, Click::Left));
        let placed = shell.session.project.sheets[si].items.iter().rev().find_map(|i| if let sch::Kind::Port(p) = &i.kind { Some(p.clone()) } else { None }).unwrap();
        assert_eq!(placed, shown, "the click places what the preview showed");
        assert_eq!(shell.st.port, super::next_name_by("LONG_NAME", super::super::prefs::auto_increment().0), "the name still counts up");
    }

    #[test]
    fn x_swaps_the_port_end_while_the_port_tool_is_on() {
        use super::*;
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.active = shell.docs.iter().position(|doc| doc.sheet().is_some()).unwrap();
        let si = shell.sheet_index().unwrap();
        let at = coppercraft_model::geom::pt(2000 * MIL, 2000 * MIL);
        shell.session.run("sch.place.wire", json!({"sheet": si, "points": [[at.x, at.y], [at.x + 1000 * MIL, at.y]]})).unwrap();
        shell.st.port = "SIG".into();
        shell.dispatch("sch.place.port");
        shell.opts.pointer = Some(at);
        assert_eq!(shell.sch_port(at).at, at - coppercraft_model::geom::pt(shell.sch_port(at).width, 0));
        shell.dispatch("edit.mirror_x");
        let left = shell.sch_port(at);
        assert_eq!(left.at, at, "X swaps the held end by hand");
        assert!(shell.sch_tool_click(at, Click::Left));
        let placed = shell.session.project.sheets[si].items.iter().rev().find_map(|i| if let sch::Kind::Port(p) = &i.kind { Some(p.clone()) } else { None }).unwrap();
        assert_eq!(placed, left, "the click places the end X chose");
        shell.dispatch("edit.mirror_x");
        let right = shell.sch_port(at);
        assert_eq!(right.at, at - coppercraft_model::geom::pt(right.width, 0), "X swaps back");
        shell.dispatch("app.cancel");
        shell.dispatch("sch.place.port");
        assert_eq!(shell.st.port_hold, None, "leaving the tool forgets the hand choice");
        let again = shell.sch_port(at);
        assert_eq!(again.at, at - coppercraft_model::geom::pt(again.width, 0), "it follows the wire again");
    }

    #[test]
    fn tab_while_placing_a_blanket_types_its_name() {
        use super::*;
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.active = shell.docs.iter().position(|doc| doc.sheet().is_some()).unwrap();
        shell.dispatch("sch.place.directives.blanket");
        shell.key_command("edit.properties");
        assert!(shell.opts.paused, "Tab pauses the blanket tool");
        for events in [vec![], vec![egui::Event::Text("USB 90R".into())]] {
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                shell.sch_tool_props(ui);
            });
            out.textures_delta.clear();
        }
        assert_eq!(shell.st.pset_name, "USB 90R", "the Name field has the keyboard");
        let a = coppercraft_model::geom::pt(10 * MIL, 10 * MIL);
        shell.any_click(a, Click::Left, MIL);
        assert!(shell.opts.paused);
        shell.resume_tool();
        assert!(matches!(&shell.st.tool, Some(Tool::Draw { points, .. }) if points.is_empty()), "a click while paused does not place a corner");
        shell.any_click(a, Click::Left, MIL);
        assert!(matches!(&shell.st.tool, Some(Tool::Draw { points, .. }) if points.len() == 1));
    }

    #[test]
    fn change_keeps_running_and_properties_shows_the_pick() {
        use super::*;
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.active = shell.docs.iter().position(|doc| doc.sheet().is_some()).unwrap();
        shell.session.run("sch.place.net_label", json!({"sheet": 0, "at": ["1000mil", "1000mil"], "text": "SDA"})).unwrap();
        shell.session.selection.clear();
        shell.dispatch("edit.change");
        assert!(!shell.change_picked());
        assert!(shell.sch_tool_click(coppercraft_model::geom::pt(1000 * MIL, 1000 * MIL), Click::Left));
        assert!(matches!(shell.st.tool, Some(Tool::Area { .. })), "Change keeps running after a pick");
        assert!(shell.change_picked(), "the picked label is what Properties shows");
        let ctx = egui::Context::default();
        let mut shown = true;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| shown = shell.sch_tool_props(ui));
        out.textures_delta.clear();
        assert!(!shown, "the tool's options step aside for the object");
    }

    #[test]
    fn tab_on_a_via_does_not_arm_focus_for_the_next_tool() {
        use super::*;
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.active = shell.docs.iter().position(|doc| doc.board().is_some()).unwrap();
        shell.dispatch("pcb.place.via");
        assert!(matches!(shell.tool, super::super::tools::Tool::Via));
        shell.key_command("edit.properties");
        assert!(shell.opts.paused);
        assert!(shell.opts.focus, "Tab goes to the via's diameter");
        shell.dispatch("app.cancel");
        assert!(!shell.opts.paused);
        assert!(!shell.opts.focus);
    }

    #[test]
    fn switching_from_a_paused_blanket_places_the_next_tool_on_its_first_click() {
        use super::*;
        for command in ["sch.place.port", "sch.place.net_label"] {
            let mut shell = Shell::new(&egui::Context::default(), None);
            let sheet = shell.docs.iter().position(|doc| doc.sheet().is_some()).unwrap();
            shell.active = sheet;
            let si = shell.sheet_index().unwrap();
            shell.dispatch("sch.place.directives.blanket");
            shell.key_command("edit.properties");
            assert!(shell.opts.paused && shell.opts.focus);

            shell.dispatch(command);
            assert!(!shell.opts.paused && !shell.opts.focus, "{command}");
            let before = shell.session.project.sheets[si].items.len();
            shell.any_click(coppercraft_model::geom::pt(10 * MIL, 10 * MIL), Click::Left, MIL);
            assert_eq!(shell.session.project.sheets[si].items.len(), before + 1, "{command}");
        }
    }

    #[test]
    fn names_count_up() {
        assert_eq!(super::next_name("SIG1"), "SIG2");
        assert_eq!(super::next_name("D"), "D1");
        assert_eq!(super::next_name_by("D0", -1), "D0");
        assert_eq!(super::next_name_by("D010", -2), "D008");
        assert_eq!(super::next_name_by("D100", -1), "D099");
        assert_eq!(super::next_name_by("A3", 4), "A7");
        assert_eq!(super::next_name_by("A8", 4), "A12");
        assert_eq!(super::next_name_by("A8", 0), "A8");
        assert_eq!(super::next_name("A9"), "A10");
        assert_eq!(super::next_name("D009"), "D010");
        assert_eq!(super::next_name("N18446744073709551615"), "N18446744073709551616");
        assert_eq!(super::next_name("N999999999999999999999"), "N1000000000000000000000");
    }

    #[test]
    fn predefined_harness_connector_starts_the_tool_with_its_type_list_open() {
        use super::*;
        let ctx = crate::shell::popout::fake::context();
        let mut shell = Shell::new(&ctx, None);
        shell.active = shell.docs.iter().position(|doc| doc.sheet().is_some()).unwrap();
        assert!(crate::shell::soon::is_built("sch.place.signal_harness.predefined_harness_connector"), "the menu item is built");
        shell.dispatch("sch.place.signal_harness.predefined_harness_connector");
        assert_eq!(shell.sch_tool_name(), Some("Harness Connector"));
        let mut words = vec![];
        for _ in 0..2 {
            words = crate::shell::popout::fake::pass(&ctx, vec![], |ui| {
                shell.sch_tool_props(ui);
            }).0;
        }
        assert!(words.iter().any(|t| t.0 == "HDMI"), "the type list is open: {:?}", words.iter().map(|t| &t.0).collect::<Vec<_>>());
    }

    /// A long hint once stretched the first column and pushed the boxes off the panel.
    #[test]
    fn every_drawing_tool_fits_a_narrow_panel() {
        use super::*;
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        for (kind, d) in DRAWS.iter().enumerate() {
            shell.st.tool = Some(Tool::Draw { kind, points: vec![] });
            let mut used = 0.0;
            for _ in 0..3 {
                let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
                    used = ui.scope(|ui| {
                        ui.set_max_width(300.0);
                        assert!(shell.sch_tool_props(ui));
                    }).response.rect.width();
                });
                frame.textures_delta.clear();
            }
            assert!(used <= 301.0, "{} is {used} wide", d.1);
        }
    }
}
