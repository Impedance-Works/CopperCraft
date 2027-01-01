//! The symbol and footprint editor. A part open for editing (`part.open`, `part.new`) shows as two
//! document tabs: its symbol on a schematic canvas and its footprint on a PCB canvas. Their page is
//! `Page::Part` with the part's place in `Session::editing`, so nothing that reads sheets or boards
//! by index finds them. Every change runs a `part.*` command.

mod check;
mod clip;
mod draw;
mod pad;
mod pick;
mod pins;
mod preview3d;
mod props;
mod select;
mod several;

pub(super) use props::kind_name;
pub(in crate::shell) use preview3d::{footprint_source, one_part_board};

use crate::shell::dialog::{Kept, Part, Popup, Size, button, main_button};
use super::super::boxsel::BoxSel;
use super::super::tool_bar::{self, Cell, Face};
use super::super::{DocKind, Page, Shell, grid};
use super::library::{footprint_extent, symbol_extent};
use super::with_unit;
use pick::{hit, mark, sym_text};
use crate::view;
use coppercraft_engine::sch_snap::snap;
use coppercraft_model::geom::{Arc, Coord, Placement, Point, pt};
use coppercraft_model::{pcb, sch};
use egui::{Align2, Color32, FontId, Pos2, Sense, Stroke, Ui, pos2, vec2};
use serde_json::{Value, json};

const MIL: Coord = 25_400;
/// What is selected, and what a click would select.
const HL: Color32 = Color32::from_rgb(0x30, 0xA0, 0xFF);

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(in crate::shell) enum PeTool {
    #[default]
    Select,
    Pin,
    Line,
    Rect,
    RoundRect,
    Polygon,
    Ellipse,
    Bezier,
    Arc,
    Text,
    Pad,
    ThPad,
    Silk,
    Courtyard,
    Fill,
    Region,
    Keepout,
}

impl PeTool {
    fn name(self) -> &'static str {
        match self {
            PeTool::Select => "Select",
            PeTool::Pin => "Pin",
            PeTool::Line => "Line",
            PeTool::Rect => "Rectangle",
            PeTool::RoundRect => "Rounded Rectangle",
            PeTool::Polygon => "Polygon",
            PeTool::Ellipse => "Ellipse",
            PeTool::Bezier => "Bezier",
            PeTool::Arc => "Arc",
            PeTool::Text => "Text",
            PeTool::Pad => "SMD Pad",
            PeTool::ThPad => "Through-Hole Pad",
            PeTool::Silk => "Silk Line",
            PeTool::Courtyard => "Courtyard Line",
            PeTool::Fill => "Fill",
            PeTool::Region => "Solid Region",
            PeTool::Keepout => "Keepout Region",
        }
    }
    fn icon(self) -> &'static str {
        match self {
            PeTool::Select => "select",
            PeTool::Text => "text",
            PeTool::Pad => "pad",
            PeTool::Pin => "pin",
            PeTool::Line => "line",
            PeTool::Silk => "silkscreen",
            PeTool::Rect => "rectangle",
            PeTool::RoundRect => "round-rectangle",
            PeTool::Polygon => "polygon-outline",
            PeTool::Ellipse => "ellipse",
            PeTool::Bezier => "bezier",
            PeTool::Arc => "arc",
            PeTool::ThPad => "hole-pad",
            PeTool::Fill => "fill",
            PeTool::Region => "region",
            PeTool::Keepout => "keepout",
            PeTool::Courtyard => "courtyard",
        }
    }
    /// The keys that start it and how it ends, for its tooltip.
    fn keys(self, symbol: bool) -> &'static str {
        match self {
            PeTool::Pin => " (P, P)",
            PeTool::Line => " (P, L)",
            PeTool::Rect => " (P, R)",
            PeTool::Text => if symbol { " (P, T)" } else { " (P, S)" },
            PeTool::Arc => " (P, A)",
            PeTool::RoundRect => " (P, O)",
            PeTool::Polygon => " (P, Y); right click to finish",
            PeTool::Ellipse => " (P, E)",
            PeTool::Bezier => " (P, B); 4, 7, 10... points, right click to finish",
            PeTool::Fill => " (P, F)",
            PeTool::Region => " (P, R); right click to finish",
            PeTool::Keepout => "; no copper may enter it; right click to finish",
            _ => "",
        }
    }
    fn command(self) -> &'static str {
        match self {
            PeTool::Select => "part.tool.select",
            PeTool::Pin => "part.tool.pin",
            PeTool::Line => "part.tool.line",
            PeTool::Rect => "part.tool.rect",
            // The Schematic Library editor's Place menu items (ui/menus/schlib.txt).
            PeTool::RoundRect => "schlib.place.rounded_rectangle",
            PeTool::Polygon => "schlib.place.polygon",
            PeTool::Ellipse => "schlib.place.ellipse",
            PeTool::Bezier => "schlib.place.bezier",
            PeTool::Arc => "part.tool.arc",
            PeTool::Text => "part.tool.text",
            PeTool::Pad => "part.tool.pad",
            PeTool::ThPad => "part.tool.th_pad",
            PeTool::Silk => "part.tool.silk",
            PeTool::Courtyard => "part.tool.courtyard",
            PeTool::Fill => "part.tool.fill",
            PeTool::Region => "part.tool.region",
            PeTool::Keepout => "part.tool.keepout",
        }
    }
    const SYMBOL: [PeTool; 10] = [PeTool::Select, PeTool::Pin, PeTool::Line, PeTool::Rect, PeTool::RoundRect, PeTool::Polygon, PeTool::Ellipse, PeTool::Bezier, PeTool::Arc, PeTool::Text];
    /// Tools that take any number of points and finish on a right click: the fewest they need.
    fn open_points(self) -> Option<usize> {
        match self {
            PeTool::Polygon | PeTool::Region | PeTool::Keepout => Some(3),
            PeTool::Bezier => Some(4),
            _ => None,
        }
    }
    const FOOTPRINT: [PeTool; 10] = [PeTool::Select, PeTool::Pad, PeTool::ThPad, PeTool::Silk, PeTool::Courtyard, PeTool::Arc, PeTool::Text, PeTool::Fill, PeTool::Region, PeTool::Keepout];
}

/// What is selected in the part editor.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(in crate::shell) enum PeSel {
    Pin { part: String, unit: u32, index: usize, number: String },
    Shape(usize),
    /// A pad by its footprint item id, so one of several that share a name is picked alone.
    Pad(u64),
    /// Any other footprint item, by id.
    Item(u64),
}

impl PeSel {
    /// Footprint item `id` of `part`.
    fn on_footprint(part: &coppercraft_parts::Part, id: u64) -> Self {
        if pad_item(part, id).is_some() { Self::Pad(id) } else { Self::Item(id) }
    }
    fn added_pin(part: &str, value: &Value) -> Option<Self> {
        Some(Self::Pin {
            part: part.into(),
            unit: value["unit"].as_u64()? as u32,
            index: value["index"].as_u64()? as usize,
            number: value["pin"].as_str()?.to_string(),
        })
    }
}

/// One footprint pad tool's settings: what the next pad looks like, the drill of a through-hole
/// pad, and the row one click places. The surface-mount and through-hole tools each keep their own.
#[derive(Clone)]
struct PadOptions {
    w: String,
    h: String,
    hole: String,
    shape: String,
    layer: String,
    count: String,
    rows: String,
    pitch: String,
    row_pitch: String,
}

impl PadOptions {
    fn smd() -> Self {
        Self { w: "1.5mm".into(), h: "0.6mm".into(), hole: "1mm".into(), shape: "roundrect".into(), layer: "top".into(), count: "1".into(), rows: "1".into(), pitch: "2.54mm".into(), row_pitch: "2.54mm".into() }
    }
    fn th() -> Self {
        Self { w: "1.7mm".into(), h: "1.7mm".into(), hole: "1mm".into(), shape: "round".into(), layer: "multilayer".into(), count: "1".into(), rows: "1".into(), pitch: "2.54mm".into(), row_pitch: "2.54mm".into() }
    }
}

/// The rows read from a pin table and the symbol made of them, or why there is none.
type PinSymbol = (Result<Vec<coppercraft_parts::pintable::PinRow>, String>, Result<sch::Symbol, String>);

pub(in crate::shell) struct PeState {
    pub tool: PeTool,
    /// Points clicked so far by a line, rectangle or arc tool.
    points: Vec<Point>,
    pub sel: Vec<PeSel>,
    /// The selection box being dragged.
    boxsel: Option<BoxSel<PeSel>>,
    /// Where a drag that moves the selection was pressed.
    grab: Option<Point>,
    /// The clipboard follows the cursor until a click puts it down.
    paste: bool,
    /// The two-point shape being drawn by a drag.
    draw: Option<crate::shell::two_points::Press>,
    /// The part and side (symbol or not) `sel` was made on: another tab starts with none.
    on: (String, bool),
    /// Direction new pins point out of the body (Space turns it).
    pin_angle: f64,
    pin_type: String,
    /// The SMD and through-hole pad tools, each with its own settings.
    pad: PadOptions,
    th_pad: PadOptions,
    /// Text being typed in a Properties field, by field key.
    cells: std::collections::HashMap<String, String>,
    /// The Footprint Wizard, while it is open.
    pub wizard: Option<super::fp_wizard::Wizard>,
    /// The pasted pin table of Symbol From Pins, while its window is open.
    pub pin_table: Option<String>,
    /// The pins and the symbol that text gives.
    pin_symbol: Kept<String, PinSymbol>,
    /// The Component Pin Editor window is open.
    pub pin_editor: bool,
    /// The rows ticked in it, by unit and place in the unit, and the part they belong to.
    ticked: (String, std::collections::BTreeSet<(u32, usize)>),
    /// Check the Part's window, while it is open.
    check: Option<check::Check>,
    /// Draw the datasheet land pattern over the footprint (part.compare_land_pattern).
    pub land: bool,
    /// The unit (from 1) of a multi-unit part shown in the symbol tab, as Altium's Part A, Part B.
    pub unit: u32,
    /// What the Text tool writes.
    text: String,
}

impl Default for PeState {
    fn default() -> Self {
        Self {
            tool: PeTool::Select,
            points: vec![],
            sel: vec![],
            boxsel: None,
            grab: None,
            paste: false,
            draw: None,
            on: Default::default(),
            pin_angle: 180.0,
            pin_type: "passive".into(),
            pad: PadOptions::smd(),
            th_pad: PadOptions::th(),
            cells: Default::default(),
            wizard: None,
            pin_table: None,
            pin_symbol: Kept::default(),
            pin_editor: false,
            ticked: Default::default(),
            check: None,
            land: false,
            unit: 1,
            text: "Text".into(),
        }
    }
}

/// The snap grid: 50 mil on a symbol, 0.05 mm on a footprint.
fn step(symbol: bool) -> Coord {
    if symbol { 50 * MIL } else { 50_000 }
}
fn mils(c: Coord) -> String {
    format!("{}mil", (c as f64 / MIL as f64 * 100.0).round() / 100.0)
}
fn mms(c: Coord) -> String {
    format!("{}mm", (c as f64 / 1e4).round() / 100.0)
}
/// Exact to the nanometre, so a pad set to 0.975 mm reads 0.975.
fn mm_num(c: Coord) -> String {
    format!("{}", c as f64 / 1e6)
}
fn mil_num(c: Coord) -> String {
    format!("{}", (c as f64 / MIL as f64 * 1e4).round() / 1e4)
}

/// Unit `unit` (from 1) of a part's symbol: the one symbol of an ordinary part.
fn unit_symbol(part: &coppercraft_parts::Part, unit: u32) -> &sch::Symbol {
    part.units.get(unit.max(1) as usize - 1).unwrap_or(&part.symbol)
}

/// The footprint canvas's layers and whether each shows, in drawing order: mask and paste, copper,
/// then silk and courtyard on top.
const FP_LAYERS: [(pcb::Layer, bool); 9] = [(pcb::Layer::TopSolder, false), (pcb::Layer::TopPaste, false), (pcb::Layer::Mechanical(13), true), (pcb::Layer::KeepOut, true), (pcb::Layer::Copper(1), true), (pcb::Layer::Copper(0), true), (pcb::Layer::MultiLayer, true), (pcb::Layer::TopOverlay, true), (pcb::Layer::COURTYARD, true)];

/// The engine's name for a footprint layer chosen on the layer tabs.
fn fp_layer_arg(l: pcb::Layer) -> String {
    match l {
        pcb::Layer::TopOverlay => "top_silk".into(),
        pcb::Layer::BottomOverlay => "bottom_silk".into(),
        pcb::Layer::TopPaste => "top_paste".into(),
        pcb::Layer::BottomPaste => "bottom_paste".into(),
        pcb::Layer::TopSolder => "top_solder".into(),
        pcb::Layer::BottomSolder => "bottom_solder".into(),
        pcb::Layer::Copper(0) => "top".into(),
        pcb::Layer::Copper(1) => "bottom".into(),
        pcb::Layer::Copper(n) => format!("copper{n}"),
        pcb::Layer::Plane(n) => format!("plane{n}"),
        pcb::Layer::Mechanical(n) => format!("mechanical{n}"),
        pcb::Layer::KeepOut => "keepout".into(),
        pcb::Layer::DrillGuide => "drill_guide".into(),
        pcb::Layer::DrillDrawing => "drill_drawing".into(),
        pcb::Layer::MultiLayer => "multilayer".into(),
    }
}

/// The pin types part.pin.add and part.pin.set take, as the Type lists offer them.
const PIN_TYPES: [&str; 9] = ["in", "out", "bidir", "power", "power_out", "passive", "open_collector", "open_emitter", "hiz"];

/// A unit's letter, as in U1A: 1 is A.
fn unit_letter(unit: u32) -> char {
    (b'A' + (unit.clamp(1, 26) - 1) as u8) as char
}

/// The datasheet's recommended pads as outlines, each with its name.
fn datasheet_pads(p: &egui::Painter, xf: &view::Xf, part: &coppercraft_parts::Part) {
    let ds = view::on_board(Color32::from_rgb(0xFF, 0xB0, 0x20));
    for q in coppercraft_parts::datasheet::recorded_pads(part) {
        let nm = |v: f64| (v * 1e6) as Coord;
        let r = egui::Rect::from_two_pos(xf.p(pt(nm(q.x - q.w / 2.0), nm(q.y - q.h / 2.0))), xf.p(pt(nm(q.x + q.w / 2.0), nm(q.y + q.h / 2.0))));
        p.rect_stroke(r, 0.0, Stroke::new(1.5, ds), egui::StrokeKind::Middle);
        p.text(r.center_top() - vec2(0.0, 2.0), Align2::CENTER_BOTTOM, format!("DS {}", q.name), FontId::proportional(11.0), ds);
    }
}

/// The pad tool's fields in nanometres: its size, hole, shape, layer and the steps between the
/// pads and rows of a click.
struct PadTool {
    size: Point,
    hole: Option<Coord>,
    shape: pcb::PadShape,
    layer: pcb::Layer,
    count: usize,
    pitch: Point,
    rows: usize,
    row_pitch: Point,
}

/// A signed pitch, or two as "x, y", in millimetres. A single row pitch goes down the page.
fn pitch_of(label: &str, s: &str, row: bool) -> Result<Point, String> {
    let (x, y) = super::super::pad_array::pair(s);
    let len = |t: &str| {
        super::super::tools::len(&with_unit(t, true)).ok_or_else(|| format!("{label}: `{}` is not a length in mm (try 2.54mm or -1.27mm)", s.trim()))
    };
    let x = len(x)?;
    match y {
        Some(y) => Ok(pt(x, len(y)?)),
        None if row => Ok(pt(0, -x)),
        None => Ok(pt(x, 0)),
    }
}

impl PeState {
    /// Whether a pad tool is in hand.
    fn pad_tool_armed(&self) -> bool {
        matches!(self.tool, PeTool::Pad | PeTool::ThPad)
    }

    /// The settings of the pad tool in hand.
    fn pad_options(&self) -> &PadOptions {
        if self.tool == PeTool::ThPad { &self.th_pad } else { &self.pad }
    }

    /// The settings of the pad tool in hand, to edit.
    fn pad_options_mut(&mut self) -> &mut PadOptions {
        if self.tool == PeTool::ThPad { &mut self.th_pad } else { &mut self.pad }
    }

    /// The pad tool's fields as typed, or what to type when one cannot be read.
    fn pad_tool(&self) -> Result<PadTool, String> {
        let opts = self.pad_options();
        let len = |label: &str, s: &str| -> Result<Coord, String> {
            let t = s.trim();
            super::super::tools::len(&with_unit(t, true)).filter(|n| *n > 0).ok_or_else(|| format!("{label}: `{t}` is not a length above 0 in mm (try 1.5 or 0.8mm)"))
        };
        let (w, h) = (len("Width", &opts.w)?, len("Height", &opts.h)?);
        let hole = if self.tool == PeTool::ThPad { Some(len("Hole", &opts.hole)?) } else { None };
        let shape = pad::shape_of(&opts.shape).ok_or_else(|| format!("Shape: `{}` is not a pad shape (use round, rect, octagon or roundrect)", opts.shape))?;
        let layer = if self.tool == PeTool::ThPad {
            pcb::Layer::MultiLayer
        } else {
            match opts.layer.as_str() {
                "top" => pcb::Layer::Copper(0),
                "bottom" => pcb::Layer::Copper(1),
                other => return Err(format!("Layer: `{other}` is not a side (use top or bottom)")),
            }
        };
        let count = match opts.count.trim().parse::<usize>() {
            Ok(n) if (1..=1000).contains(&n) => n,
            _ => return Err(format!("Pads a click: `{}` is not a whole number from 1 to 1000 (try 4)", opts.count.trim())),
        };
        let rows = match opts.rows.trim().parse::<usize>() {
            Ok(n) if (1..=1000).contains(&n) => n,
            _ => return Err(format!("Rows: `{}` is not a whole number from 1 to 1000 (try 2)", opts.rows.trim())),
        };
        if count.checked_mul(rows).is_none_or(|n| n > 1000) {
            return Err(format!("Pads a click and Rows: {count} by {rows} is more than 1000 pads in all (try fewer)"));
        }
        let pitch = if count > 1 || rows > 1 { pitch_of("Pitch X", &opts.pitch, false)? } else { Point::ZERO };
        if count > 1 && pitch == Point::ZERO {
            return Err(format!("Pitch X: `{}` is 0, so the pads would lie on each other (try 2.54mm)", opts.pitch.trim()));
        }
        let row_pitch = if rows > 1 { pitch_of("Row pitch", &opts.row_pitch, true)? } else { Point::ZERO };
        if rows > 1 && row_pitch == Point::ZERO {
            return Err(format!("Row pitch: `{}` is 0, so the rows would lie on each other (try 2.54mm)", opts.row_pitch.trim()));
        }
        Ok(PadTool { size: pt(w, h), hole, shape, layer, count, pitch, rows, row_pitch })
    }
}

impl Shell {
    /// The open part and whether its symbol (not its footprint) is the active document.
    pub(in crate::shell) fn pe_active(&self) -> Option<(coppercraft_parts::Part, bool)> {
        let d = self.docs.get(self.active)?;
        Some((self.session.editing.get(d.page.part()?)?.clone(), d.kind == DocKind::Schematic))
    }

    /// The engine name of the footprint layer chosen on the layer tabs, and its colour.
    fn pe_layer(&self) -> String {
        self.layers.get(self.active_layer).map_or_else(|| "top_silk".into(), |l| fp_layer_arg(l.id))
    }

    /// A footprint opens on the top silkscreen, where its outline is drawn.
    pub(in crate::shell) fn fp_default_layer(&mut self) {
        self.fp_own_layer();
        if let Some(i) = self.layers.iter().position(|l| l.id == pcb::Layer::TopOverlay) {
            self.active_layer = i;
        }
    }

    /// Whether a part's symbol or footprint tab is the active document.
    pub(in crate::shell) fn in_part_tab(&self) -> bool {
        self.docs.get(self.active).is_some_and(|d| d.page.part().is_some())
    }

    /// A part's symbol tab is the active document (its chords replace the schematic's).
    pub(in crate::shell) fn pe_symbol_active(&self) -> bool {
        self.docs.get(self.active).is_some_and(|d| d.page.part().is_some() && d.kind == DocKind::Schematic)
    }

    /// What the status bar shows for a part tab: whether its fields are in mm, the grid it snaps
    /// to and the tool in hand.
    pub(in crate::shell) fn pe_status(&self) -> Option<(bool, Coord, &'static str)> {
        if !self.in_part_tab() {
            return None;
        }
        let symbol = self.pe_symbol_active();
        Some((!symbol, step(symbol), self.pn.pe.tool.name()))
    }

    /// Put down a part tool that the active part tab does not have.
    pub(in crate::shell) fn pe_keep_tool(&mut self) {
        let Some(symbol) = self.docs.get(self.active).filter(|d| d.page.part().is_some()).map(|d| d.kind == DocKind::Schematic) else { return };
        self.pn.pe.keep_tool(symbol);
    }

    /// `params` with the unit being drawn, for a multi-unit part.
    fn pe_unit(&self, part: &coppercraft_parts::Part, mut params: Value) -> Value {
        if !part.units.is_empty() {
            params["unit"] = json!(self.pn.pe.unit.min(part.unit_count()));
        }
        params
    }

    /// Document tabs for the parts open in the editor: symbol and footprint each, and one for a
    /// footprint open on its own.
    pub(in crate::shell) fn pe_docs(&self) -> Vec<(String, DocKind, Page)> {
        self.session.editing.iter().enumerate().flat_map(|(i, p)| {
            let alone = coppercraft_engine::commands::footprint::is_footprint(&p.id);
            [(DocKind::Schematic, "Symbol"), (DocKind::Pcb, "Footprint")].into_iter()
                .filter(move |(kind, _)| (!alone || *kind == DocKind::Pcb) && !self.closed_part_tabs.iter().any(|(id, k)| *id == p.key() && k == kind))
                .map(move |(kind, suffix)| (format!("{} {suffix}", if alone { &p.footprint.name } else { &p.id }), kind, Page::Part(i)))
        }).collect()
    }

    /// Open a part for editing (`part.open` params) and show its symbol.
    pub(in crate::shell) fn pe_open(&mut self, params: Value) {
        match self.session.run("part.open", params) {
            Ok(v) => {
                let Some(id) = v["part"].as_str() else { return };
                if let Some(key) = self.session.editing.iter().find(|p| p.id == id).map(|p| p.key()) {
                    self.closed_part_tabs.retain(|(hidden, _)| *hidden != key);
                }
                self.rebuild_docs();
                // Messages names the part and its tabs, not the command's raw result.
                let m = self.messages.note(super::super::msgs::Sev::Info, super::super::msgs::Kind::General, "", format!("opened {id} (its Symbol and Footprint tabs)"));
                m.source = "Edit Component".into();
                if let Some(note) = v["note"].as_str() {
                    self.messages.push(note.to_string());
                }
                self.pe_show(id, DocKind::Schematic);
            }
            Err(e) => {
                let m = self.messages.note(super::super::msgs::Sev::Error, super::super::msgs::Kind::General, "", e.to_string());
                m.source = "Edit Component".into();
            }
        }
    }

    fn pe_show(&mut self, id: &str, kind: DocKind) {
        let key = self.session.editing.iter().find(|p| p.id == id).map(|p| p.key());
        let was_hidden = key.is_some_and(|k| self.closed_part_tabs.iter().any(|(hidden, side)| *hidden == k && *side == kind));
        if was_hidden {
            self.closed_part_tabs.retain(|(hidden, k)| Some(*hidden) != key || *k != kind);
            self.rebuild_docs();
        }
        if let Some(i) = self.session.editing.iter().position(|p| p.id == id)
            && let Some(d) = self.docs.iter().position(|d| d.page == Page::Part(i) && d.kind == kind)
        {
            self.active = d;
            self.home.active = false;
            if kind == DocKind::Pcb {
                self.fp_default_layer();
            }
            self.tool = super::super::tools::Tool::Select;
            self.pn.pe = PeState::default();
            self.show_panel("view.panel.properties");
        }
    }

    /// Run a part command on the active part, adding its id.
    fn pe_run(&mut self, id: &str, mut params: Value) -> Option<Value> {
        let (part, _) = self.pe_active()?;
        params["part"] = json!(part.id);
        self.engine(id, params)
    }

    /// Commands while a part document is active: its tools, Esc, Delete, Space and Save.
    pub(in crate::shell) fn pe_command(&mut self, command: &str) -> bool {
        if self.lib_command(command) {
            return true;
        }
        if let Some(id) = command.strip_prefix("part.edit:") {
            self.pe_open(json!({"part": id}));
            return true;
        }
        // File > New > Library > Schematic Library: a new part in the project's .cclib, shown as
        // its symbol, named Component_1 (then _2...) as Altium names a new library component.
        if matches!(command, "app.new.library.schematic_library" | "project.add_new_to_project.schematic_library") {
            let taken = |id: &str| self.session.library.get(id).is_some() || self.session.editing.iter().any(|p| p.id.eq_ignore_ascii_case(id));
            let id = (1..).map(|n| format!("Component_{n}")).find(|id| !taken(id)).expect("a free name");
            if self.engine("part.new", json!({"id": id, "prefix": "U"})).is_some() {
                self.pe_show(&id, DocKind::Schematic);
                self.pn.pe.tool = PeTool::Pin;
                self.messages.push(format!("New component {id}: place pins (P,P), body (P,R), lines (P,L) and text (P,T), then Save to the project library"));
            }
            return true;
        }
        // Datasheet land pattern review: `part.compare_land_pattern` (the open part) or `:ID`.
        if command == "part.compare_land_pattern" || command.starts_with("part.compare_land_pattern:") {
            let Some(id) = command.split_once(':').map(|x| x.1.to_string()).or_else(|| self.pe_active().map(|a| a.0.id)) else { return false };
            if let Some(v) = self.engine("part.compare_land_pattern", json!({"part": id})) {
                let id = v["part"].as_str().unwrap_or(&id).to_string();
                self.pe_show(&id, DocKind::Pcb);
                self.pn.pe.land = true;
                self.messages.push(format!("{id} against {} ({}); worst difference {} mm, ours minus the datasheet's", v["document"].as_str().unwrap_or(""), v["revision"].as_str().unwrap_or(""), v["worst_delta_mm"]));
                for l in v["table"].as_str().unwrap_or("").lines() {
                    self.messages.push(l.to_string());
                }
            }
            return true;
        }
        let Some((part, symbol)) = self.pe_active() else { return false };
        // Dev hook for the Pads per click field: `part.tool.count:4`.
        if let Some(n) = command.strip_prefix("part.tool.count:") {
            self.pn.pe.pad_options_mut().count = n.into();
            return true;
        }
        // Symbol From Pins: `part.pins.text:1,OUT,out|2,IN,in` (| for a new line).
        if let Some(t) = command.strip_prefix("part.pins.text:") {
            self.pn.pe.pin_table = Some(t.replace('|', "\n"));
            return true;
        }
        // The Footprint Wizard: `part.wizard`, `part.wizard:qfn`, `part.wizard.set:pins=32`, `part.wizard.generate`.
        if let Some(k) = command.strip_prefix("part.wizard:") {
            self.pn.pe.wizard = Some(super::fp_wizard::Wizard::new(k));
            return true;
        }
        if let Some(kv) = command.strip_prefix("part.wizard.set:")
            && let (Some((k, v)), Some(w)) = (kv.split_once('='), self.pn.pe.wizard.as_mut())
        {
            w.set(k, v);
            return true;
        }
        if let Some(t) = PeTool::SYMBOL.iter().chain(&PeTool::FOOTPRINT).find(|t| t.command() == command) {
            let st = &mut self.pn.pe;
            st.tool = *t;
            st.paste = false;
            st.points.clear();
            return true;
        }
        // Part A, Part B: `part.unit:2` shows unit 2 of the symbol.
        if let Some(n) = command.strip_prefix("part.unit:").and_then(|n| n.parse::<u32>().ok()) {
            self.pn.pe.unit = n.clamp(1, part.unit_count());
            self.pn.pe.sel.clear();
            return true;
        }
        match command {
            "part.unit.add" => {
                if let Some(v) = self.pe_run("part.unit.add", json!({"copy": self.pn.pe.unit.min(part.unit_count())})) {
                    self.pn.pe.unit = v["unit"].as_u64().unwrap_or(1) as u32;
                    self.pn.pe.sel.clear();
                }
            }
            "part.unit.remove" => {
                if self.pe_run("part.unit.remove", json!({"unit": self.pn.pe.unit})).is_some() {
                    self.pn.pe.unit = self.pn.pe.unit.saturating_sub(1).max(1);
                    self.pn.pe.sel.clear();
                }
            }
            "app.cancel" => {
                let dragging = self.pn.pe.drop_drag();
                if self.pn.pe.points.is_empty() && !dragging {
                    let keep = self.pn.pe.pad_tool_armed();
                    self.pn.pe.tool = PeTool::Select;
                    if !keep {
                        self.pn.pe.sel.clear();
                    }
                }
                self.pn.pe.points.clear();
            }
            "edit.rotate" => self.pn.pe.pin_angle = (self.pn.pe.pin_angle + 90.0) % 360.0,
            "edit.delete" | "edit.clear" => self.pe_delete(&part),
            "app.save" | "app.save_as" | "part.save" => drop(self.pe_run("part.save", json!({}))),
            "part.courtyard.fit" => drop(self.pe_run("part.courtyard.fit", json!({}))),
            "part.wizard" => self.pn.pe.wizard = Some(super::fp_wizard::Wizard::pick()),
            // The wizard starts from the part's own pins, as a table to edit, or empty.
            "part.pins" => {
                let sym = self.pe_active().map(|(p, _)| p.symbol).unwrap_or_default();
                self.pn.pe.pin_table = Some(if sym.pins.is_empty() { String::new() } else { coppercraft_parts::pintable::table_of(&sym) });
            }
            "part.pin_editor" => self.pn.pe.pin_editor = true,
            "part.check" => self.pn.pe.check = Some(Default::default()),
            // Add in the Component Pin Editor: a passive pin on the shown unit, on the left
            // below its lowest left pin (or at the left of an empty symbol).
            "part.pin_editor.add" => {
                let unit = self.pn.pe.unit.min(part.unit_count());
                let left: Vec<Point> = unit_symbol(&part, unit).pins.iter().filter(|p| p.angle == 180.0).map(|p| p.hot()).collect();
                let at = left.iter().min_by_key(|p| p.y).map_or(pt(-400 * MIL, 0), |p| pt(p.x, p.y - 100 * MIL));
                let params = self.pe_unit(&part, json!({"at": [mils(at.x), mils(at.y)], "side": "left", "type": "passive", "increment": super::super::prefs::auto_increment().1}));
                if let Some(v) = self.pe_run("part.pin.add", params) {
                    self.pn.pe.sel = PeSel::added_pin(&part.id, &v).into_iter().collect();
                }
            }
            "part.pins.apply" => {
                if let Some(t) = self.pn.pe.pin_table.clone()
                    && self.pe_run("part.symbol.from_pins", json!({"table": t})).is_some()
                {
                    // The new symbol is there to edit: a Pin tool left on, as a new part starts with,
                    // would put another pin at every click. No old selection or unit is left.
                    let st = &mut self.pn.pe;
                    (st.pin_table, st.tool, st.unit) = (None, PeTool::Select, 1);
                    st.sel.clear();
                    st.points.clear();
                    if let Some(d) = self.docs.get_mut(self.active) {
                        d.fit = Some(super::super::Fit::Objects);
                    }
                }
            }
            "part.wizard.generate" => {
                if let Some(params) = self.pn.pe.wizard.as_ref().and_then(|w| w.params())
                    && self.pe_run("part.footprint.generate", params).is_some()
                {
                    self.pn.pe.wizard = None;
                    if let Some(d) = self.docs.get_mut(self.active) {
                        d.fit = Some(super::super::Fit::Objects);
                    }
                }
            }
            "view.zoom_fit" | "view.fit_document" | "view.fit_all" => {
                if let Some(d) = self.docs.get_mut(self.active) {
                    d.fit = Some(super::super::Fit::Objects);
                }
            }
            "part.close" => {
                self.closed_part_tabs.retain(|(key, _)| *key != part.key());
                self.pe_run("part.close", json!({}));
                self.active = self.docs.iter().position(|d| d.sheet().or(d.board()).is_some()).unwrap_or(0);
            }
            c => return self.pe_clip_command(c, &part, symbol),
        }
        true
    }

    /// A click on a part canvas at `raw` (document nm). False when no part document is active.
    pub(in crate::shell) fn pe_click(&mut self, raw: Point, left: bool, tol: Coord) -> bool {
        if self.lib_click(raw, left) {
            return true;
        }
        let Some((part, symbol)) = self.pe_active() else { return false };
        if self.pn.pe.paste {
            self.pe_paste_click(&part, symbol, raw, left);
            return true;
        }
        if !left {
            // Right click ends the shape being drawn (a polygon or bezier is made from its points), then the tool.
            if let Some(least) = self.pn.pe.tool.open_points()
                && self.pn.pe.points.len() >= least
            {
                let tool = self.pn.pe.tool;
                if !symbol {
                    // A footprint's solid region or keepout, as a polygon through the points.
                    let pts: Vec<Value> = self.pn.pe.points.iter().map(|q| json!([mms(q.x), mms(q.y)])).collect();
                    let shape = if tool == PeTool::Keepout { "keepout" } else { "region" };
                    let layer = self.pe_layer();
                    if let Some(v) = self.pe_run("part.graphic.add", json!({"shape": shape, "points": pts, "layer": layer})) {
                        self.pn.pe.sel = v["ids"][0].as_u64().map(PeSel::Item).into_iter().collect();
                    }
                    self.pn.pe.points.clear();
                    return true;
                }
                let pts: Vec<Value> = self.pn.pe.points.iter().map(|q| json!([mils(q.x), mils(q.y)])).collect();
                let kind = if tool == PeTool::Polygon { "polygon" } else { "bezier" };
                // A bezier keeps whole curves: 4, 7, 10... points.
                let keep = if kind == "bezier" { 1 + (pts.len() - 1) / 3 * 3 } else { pts.len() };
                let p = self.pe_unit(&part, json!({"shape": kind, "points": &pts[..keep], "filled": kind == "polygon"}));
                if let Some(v) = self.pe_run("part.shape.add", p) {
                    self.pn.pe.sel = v["index"].as_u64().map(|i| PeSel::Shape(i as usize)).into_iter().collect();
                }
                self.pn.pe.points.clear();
                return true;
            }
            if self.pn.pe.points.is_empty() {
                self.pn.pe.tool = PeTool::Select;
            }
            self.pn.pe.points.clear();
            return true;
        }
        let at = snap(raw, step(symbol));
        let layer = self.pe_layer();
        let st = &mut self.pn.pe;
        match st.tool {
            PeTool::Select => self.pe_select_click(&part, symbol, raw, tol),
            PeTool::Pin => {
                let p = json!({"at": [mils(at.x), mils(at.y)], "angle": st.pin_angle, "type": st.pin_type, "increment": super::super::prefs::auto_increment().1});
                let p = self.pe_unit(&part, p);
                if let Some(v) = self.pe_run("part.pin.add", p) {
                    self.pn.pe.sel = PeSel::added_pin(&part.id, &v).into_iter().collect();
                }
            }
            tool if tool.two_points() => self.pe_two_points(&part, symbol, at),
            PeTool::Polygon | PeTool::Bezier | PeTool::Region | PeTool::Keepout => st.points.push(at),
            PeTool::Arc => {
                st.points.push(at);
                if st.points.len() == 3 {
                    let (c, s, e) = (st.points[0], st.points[1], st.points[2]);
                    st.points.clear();
                    let r = ((s.x - c.x) as f64).hypot((s.y - c.y) as f64) as Coord;
                    let ang = |q: Point| ((q.y - c.y) as f64).atan2((q.x - c.x) as f64).to_degrees().rem_euclid(360.0).round();
                    if r > 0 {
                        let end = if s == e { ang(s) + 360.0 } else { ang(e) };
                        if !symbol {
                            self.pe_run("part.graphic.add", json!({"shape": "arc", "centre": [mms(c.x), mms(c.y)], "radius": mms(r), "start": ang(s), "end": end, "layer": layer}));
                        } else {
                            let p = self.pe_unit(&part, json!({"shape": "arc", "centre": [mils(c.x), mils(c.y)], "radius": mils(r), "start": ang(s), "end": end}));
                            self.pe_run("part.shape.add", p);
                        }
                    }
                }
            }
            PeTool::Text if !symbol => {
                // Footprint text is 1 mm high, on the active layer.
                let p = json!({"shape": "text", "at": [mms(at.x), mms(at.y)], "text": st.text, "angle": (st.pin_angle + 180.0) % 180.0, "layer": layer});
                if let Some(v) = self.pe_run("part.graphic.add", p) {
                    self.pn.pe.sel = v["ids"][0].as_u64().map(PeSel::Item).into_iter().collect();
                }
            }
            PeTool::Text => {
                // Space turns text between across and up the page.
                let p = json!({"shape": "text", "at": [mils(at.x), mils(at.y)], "text": st.text, "angle": (st.pin_angle + 180.0) % 180.0});
                let p = self.pe_unit(&part, p);
                if let Some(v) = self.pe_run("part.shape.add", p) {
                    self.pn.pe.sel = v["index"].as_u64().map(|i| PeSel::Shape(i as usize)).into_iter().collect();
                }
            }
            PeTool::Pad | PeTool::ThPad => match st.pad_tool() {
                Ok(t) => {
                    let mut p = json!({"at": [mms(at.x), mms(at.y)], "size": [t.size.x, t.size.y], "shape": pad::shape_key(t.shape)});
                    if let Some(h) = t.hole {
                        p["hole"] = json!(h);
                    } else {
                        p["layer"] = json!(if t.layer == pcb::Layer::Copper(1) { "bottom" } else { "top" });
                    }
                    if t.count > 1 || t.rows > 1 {
                        p["count"] = json!(t.count);
                        p["pitch"] = json!([t.pitch.x, t.pitch.y]);
                        if t.rows > 1 {
                            p["rows"] = json!(t.rows);
                            p["row_pitch"] = json!([t.row_pitch.x, t.row_pitch.y]);
                        }
                        self.pe_run("part.pad.array", p);
                    } else if let Some(v) = self.pe_run("part.pad.add", p) {
                        self.pn.pe.sel = v["id"].as_u64().map(PeSel::Pad).into_iter().collect();
                    }
                }
                Err(why) => self.messages.push(why),
            },
            _ => {}
        }
        true
    }

    /// How the footprint editor draws each layer: the current one strongest, the footprint's own
    /// as the editor shows them, and any other as the board does.
    fn fp_looks(&self, active: Option<pcb::Layer>) -> Vec<view::LayerLook> {
        let mut ids: Vec<pcb::Layer> = FP_LAYERS.iter().map(|(l, _)| *l).collect();
        for l in &self.layers {
            if !ids.contains(&l.id) {
                ids.push(l.id);
            }
        }
        ids.into_iter().map(|id| {
            if Some(id) == active {
                view::LayerLook::new(id, self.layers.get(self.active_layer).map_or_else(|| view::layer_color(id, 2), |l| l.color), true)
            } else if let Some((_, visible)) = FP_LAYERS.iter().find(|x| x.0 == id) {
                view::LayerLook::new(id, self.layers.iter().find(|l| l.id == id).map_or_else(|| view::layer_color(id, 2), |l| l.color), *visible)
            } else {
                let l = self.layers.iter().find(|l| l.id == id);
                view::LayerLook::new(id, l.map_or_else(|| view::layer_color(id, 2), |l| l.color), l.is_none_or(|l| l.visible))
            }
        }).collect()
    }

    /// The canvas of a part document. False when the active document is not a part.
    pub(in crate::shell) fn pe_canvas(&mut self, ui: &mut Ui, wheel_over_panel: bool) -> bool {
        self.fp_own_layer();
        if self.pe_canvas_3d(ui, wheel_over_panel) {
            return true;
        }
        let Some((part, symbol)) = self.pe_active() else { return false };
        self.pn.pe.enter(&part.id, symbol);
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        crate::shell::focus::take_keyboard(&resp);
        let doc = &mut self.docs[self.active];
        if doc.fit.take().is_some() {
            let sym = unit_symbol(&part, self.pn.pe.unit);
            let ext = if symbol { symbol_extent(sym) } else { footprint_extent(&part.footprint) };
            // An empty or tiny part still shows a useful area round the origin.
            let (w, h) = if symbol { (300 * MIL, 200 * MIL) } else { (3_000_000, 2_000_000) };
            let ext = ext.union(coppercraft_model::geom::Rect::new(pt(-w, -h), pt(w, h)));
            // A symbol's body fills about 60% of the free canvas, with its pins and text still in view.
            let body = if symbol { symbol_extent(&sch::Symbol { pins: vec![], ..sym.clone() }) } else { ext };
            let free = super::super::docking::uncovered().map(|f| f.intersect(rect)).filter(|f| f.width() > 100.0 && f.height() > 100.0).unwrap_or(rect);
            let mil = |c: i64| c as f32 / view::NM_PER_MIL;
            let fill = |r: coppercraft_model::geom::Rect, part: f32| (free.width() * part / mil(r.width()).max(1.0)).min(free.height() * part / mil(r.height()).max(1.0));
            doc.zoom = if symbol { fill(body, 0.6).min(fill(ext, 0.9)) } else { fill(ext, 1.0 / 1.3) };
            let off = (free.center() - rect.center()) / doc.zoom;
            doc.centre = pos2(mil(ext.centre().x) - off.x, mil(ext.centre().y) + off.y);
        }
        doc.navigate(&resp, !wheel_over_panel);
        let panning = resp.dragged_by(egui::PointerButton::Secondary);
        super::super::pointer::show(&resp, wheel_over_panel, if panning { super::super::pointer::Action::Panning } else { super::super::pointer::Action::Idle });
        let xf = doc.xf(rect);
        let p = ui.painter_at(rect);
        let colors = view::palette();
        let (bg, line) = if symbol { (Color32::from_rgb(0xFF, 0xFC, 0xF8), Color32::from_gray(0xE4)) } else { (colors.picture_ground(Color32::from_gray(0x1C)), colors.or_classic(colors.grid()[1], Color32::from_gray(0x30))) };
        p.rect_filled(rect, 0.0, bg);
        grid(&p, rect, doc, if symbol { 100.0 } else { 1000.0 / 25.4 }, line);
        // The origin, which becomes the part's handle when it is placed.
        let o = xf.p(Point::default());
        let oc = if symbol { Color32::from_rgb(0x80, 0x00, 0x00) } else { view::on_board(Color32::WHITE) };
        p.line_segment([o - vec2(10.0, 0.0), o + vec2(10.0, 0.0)], Stroke::new(1.0, oc));
        p.line_segment([o - vec2(0.0, 10.0), o + vec2(0.0, 10.0)], Stroke::new(1.0, oc));
        let hover = self.pointer(&resp, &xf);
        // While the selection is dragged or a copy pasted, the part is drawn as letting go would leave it.
        let whole = part.clone();
        let part = self.pe_pasting(self.pe_dragged(part, symbol, hover), symbol, hover);
        if symbol {
            let sym = unit_symbol(&part, self.pn.pe.unit);
            view::symbol_ghost(&p, &xf, sym, &Placement::default(), true);
            for s in &sym.shapes {
                if let sch::Shape::Text(t) = s {
                    sym_text(&p, &xf, t, Color32::from_rgb(0x00, 0x00, 0x80));
                }
            }
            for pin in &sym.pins {
                // Hidden pins are drawn faintly so they can still be picked and edited.
                if pin.hidden {
                    p.line_segment([xf.p(pin.at), xf.p(pin.hot())], Stroke::new(1.0, Color32::from_gray(0xB0)));
                }
                // The number as on a sheet: along the pin, so numbers on neighbouring pins stay apart.
                view::pin_number(&p, &xf, pin, pin.at, pin.hot(), &sch::Font::default());
                let h = xf.p(pin.hot());
                p.circle_stroke(h, 3.0, Stroke::new(1.0, Color32::from_rgb(0x00, 0x60, 0xC0)));
            }
        } else {
            let b = preview3d::one_part_board(format!("{}?", part.prefix), part.footprint.clone(), vec![]);
            let active = self.layers.get(self.active_layer).map(|l| l.id);
            let looks = self.fp_looks(active);
            view::board(&p, &xf, &b, &looks, active.unwrap_or(pcb::Layer::Copper(0)), None);
            // The datasheet's recommended pads as outlines over ours, to see the difference.
            if self.pn.pe.land {
                datasheet_pads(&p, &xf, &part);
            }
        }
        // Clicks, and a preview of what the next click makes.
        self.cursor_mils = hover.map(|h| pos2(h.x as f32 / view::NM_PER_MIL, h.y as f32 / view::NM_PER_MIL));
        let tol = (6.0 / xf.zoom * view::NM_PER_MIL) as Coord;
        self.read_modifiers(&resp);
        self.canvas_drag(&resp, &xf, hover, tol);
        let right = self.right_clicked(&resp);
        if let Some(h) = hover {
            self.pe_box_frame(&p, &xf, &part, symbol, h);
        }
        // The selection, and more faintly what a click here would select.
        let (st, hl) = (&self.pn.pe, if symbol { HL } else { view::on_board(HL) });
        if st.tool == PeTool::Select && !st.paste && st.boxsel.is_none() && st.grab.is_none()
            && let Some(h) = hover.filter(|_| !resp.is_pointer_button_down_on()).and_then(|h| hit(&part, symbol, h, tol, st.unit))
        {
            mark(&p, &xf, &part, symbol, st.unit, &h.sel, Stroke::new(2.0, hl.gamma_multiply(0.45)));
        }
        for sel in st.boxsel.as_ref().and_then(|b| b.shown()).unwrap_or(&st.sel) {
            mark(&p, &xf, &part, symbol, st.unit, sel, Stroke::new(2.0, hl));
        }
        if let Some(h) = resp.interact_pointer_pos().map(|s| xf.world(s)) {
            if resp.clicked() {
                self.pe_click(h, true, tol);
            } else if right {
                self.pe_click(h, false, tol);
            }
        }
        if let Some(h) = hover {
            self.pe_preview(&p, &xf, symbol, snap(h, step(symbol)));
        }
        self.pe_toolbar(ui, rect, symbol, &whole);
        self.pe_check(ui.ctx(), &whole);
        if symbol {
            self.pe_pin_table(ui.ctx());
            self.pe_pin_editor(ui.ctx(), &whole);
        } else {
            self.fp_wizard(ui.ctx());
        }
        self.lib_overlay(ui, rect, symbol);
        true
    }

    fn pe_select_pin_row(&mut self, part: &str, unit: u32, index: usize, number: String) {
        self.pn.pe.unit = unit;
        self.pn.pe.sel = vec![PeSel::Pin { part: part.into(), unit, index, number }];
    }

    /// The Symbol From Pins window: paste a datasheet pin table, see the box symbol, apply it.
    fn pe_pin_table(&mut self, ctx: &egui::Context) {
        use coppercraft_parts::pintable::{self as pt, side_of, side_word, type_word};
        let pe = &mut self.pn.pe;
        let Some(text) = pe.pin_table.as_mut() else { return };
        let (mut apply, mut cancel) = (false, false);
        let (rows, made) = pe.pin_symbol.get(text.clone(), || {
            let rows = pt::parse_table(text);
            let made = rows.clone().and_then(|rows| pt::symbol(&rows));
            (rows, made)
        });
        let shown = Popup { id: "symbol_from_pins", title: "Symbol From Pins", subtitle: "", size: Size::Large }.show(ctx, |ui, part| match part {
            Part::Body => {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(380.0);
                        ui.label("Paste the pin table as CSV or TSV, one pin a line:\nnumber, name, type, side. Type is in, out, bidir, power,\npassive, oc or hiz; side (left, right, top, bottom) is\noptional. A header row and quoted cells are fine.");
                        ui.add(egui::TextEdit::multiline(text).code_editor().desired_rows(12).desired_width(380.0).hint_text("number, name, type, side\n1,OUT,out\n2,V-,power\n3,IN+,in\n4,IN-,in\n5,V+,power"));
                        ui.add_space(4.0);
                        ui.strong("Pins");
                        egui::ScrollArea::vertical().max_height(190.0).auto_shrink([false, true]).show(ui, |ui| match (rows, made) {
                            (Ok(rows), Ok(sym)) => {
                                egui::Grid::new("pe_pin_rows").striped(true).num_columns(4).min_col_width(50.0).show(ui, |ui| {
                                    for h in ["Pin", "Name", "Type", "Side"] {
                                        ui.weak(h);
                                    }
                                    ui.end_row();
                                    for r in rows {
                                        // The side the layout chose, marked when the table gave none.
                                        let at = sym.pins.iter().find(|p| p.number == r.number).map(|p| side_word(side_of(p.angle))).unwrap_or("");
                                        ui.label(&r.number);
                                        ui.label(&r.name);
                                        ui.label(type_word(r.kind));
                                        if r.side.is_some() { ui.label(at) } else { ui.weak(format!("{at} (auto)")) };
                                        ui.end_row();
                                    }
                                });
                            }
                            _ => drop(ui.weak("The pins appear here as the table reads.")),
                        });
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        let (rect, _) = ui.allocate_exact_size(vec2(400.0, 460.0), Sense::hover());
                        let p = ui.painter_at(rect);
                        p.rect_filled(rect, 4.0, Color32::from_rgb(0xFF, 0xFC, 0xF8));
                        match made {
                            Ok(sym) => {
                                let ext = symbol_extent(sym);
                                let mil = |c: i64| c as f32 / view::NM_PER_MIL;
                                let zoom = (rect.width() / (mil(ext.width()) * 1.15)).min(rect.height() / (mil(ext.height()) * 1.15));
                                let xf = view::Xf { screen: rect.center(), centre: pos2(mil(ext.centre().x), mil(ext.centre().y)), zoom };
                                view::symbol_ghost(&p, &xf, sym, &Placement::default(), false);
                                let side = |a: f64| sym.pins.iter().filter(|x| x.angle == a).count();
                                ui.label(format!("{} pins: {} left, {} right, {} top, {} bottom", sym.pins.len(), side(180.0), side(0.0), side(90.0), side(270.0)));
                                ui.weak("200 mil pins on the 100 mil grid, grouped by type.");
                            }
                            Err(e) if text.trim().is_empty() => drop(ui.weak(e)),
                            Err(e) => drop(ui.colored_label(solidcraft_theme::Tokens::get().error, e)),
                        }
                    });
                });
            }
            Part::Buttons => {
                apply |= main_button(ui, "Replace Symbol", made.is_ok()).on_hover_text("Replace this part's symbol (part.symbol.from_pins)").clicked();
                cancel |= button(ui, "Cancel").clicked();
                if button(ui, "Clear").clicked() {
                    text.clear();
                }
            }
            Part::Status => {}
        });
        if shown.close || cancel {
            self.pn.pe.pin_table = None;
        } else if apply || shown.enter && made.is_ok() {
            self.pe_command("part.pins.apply");
        }
    }

    fn pe_preview(&self, p: &egui::Painter, xf: &view::Xf, symbol: bool, at: Point) {
        let st = &self.pn.pe;
        let ink = if symbol { Color32::from_rgb(0x00, 0x00, 0x80) } else { self.layers.get(self.active_layer).map_or_else(|| view::on_board(Color32::WHITE), |l| l.color) };
        let s = Stroke::new(1.0, ink);
        match st.tool {
            PeTool::Select => {}
            PeTool::Pin => {
                let body = Point::polar(at, 200 * MIL, st.pin_angle + 180.0);
                p.line_segment([xf.p(body), xf.p(at)], Stroke::new(2.0, ink));
                p.circle_stroke(xf.p(at), 3.0, s);
            }
            PeTool::Line | PeTool::Silk | PeTool::Courtyard => {
                if let Some(a) = st.points.first() {
                    p.line_segment([xf.p(*a), xf.p(at)], s);
                }
            }
            PeTool::Rect | PeTool::RoundRect | PeTool::Fill => {
                if let Some(a) = st.points.first() {
                    let round = if st.tool == PeTool::RoundRect { xf.len(20 * MIL) } else { 0.0 };
                    p.rect_stroke(egui::Rect::from_two_pos(xf.p(*a), xf.p(at)), round, s, egui::StrokeKind::Middle);
                }
            }
            PeTool::Ellipse => {
                if let Some(c) = st.points.first() {
                    p.add(egui::Shape::ellipse_stroke(xf.p(*c), vec2(xf.len((at.x - c.x).abs()), xf.len((at.y - c.y).abs())), s));
                }
            }
            PeTool::Polygon | PeTool::Bezier | PeTool::Region | PeTool::Keepout => {
                let mut pts: Vec<Pos2> = st.points.iter().chain([&at]).map(|q| xf.p(*q)).collect();
                if st.tool != PeTool::Bezier && pts.len() > 2 {
                    pts.push(pts[0]);
                }
                if pts.len() > 1 {
                    p.extend(egui::Shape::dashed_line(&pts, s, 6.0, 3.0));
                }
                for q in &st.points {
                    p.circle_stroke(xf.p(*q), 3.0, s);
                }
            }
            PeTool::Arc => match st.points.as_slice() {
                [c] => drop(p.circle_stroke(xf.p(*c), xf.p(*c).distance(xf.p(at)), s)),
                [c, a] => {
                    let r = ((a.x - c.x) as f64).hypot((a.y - c.y) as f64) as Coord;
                    let ang = |q: Point| ((q.y - c.y) as f64).atan2((q.x - c.x) as f64).to_degrees();
                    let arc = Arc::from_angles(*c, r, ang(*a), ang(at));
                    let pts: Vec<Pos2> = (0..=32).map(|k| xf.p(Point::polar(arc.centre, r, arc.start + arc.sweep * k as f64 / 32.0))).collect();
                    p.add(egui::Shape::line(pts, s));
                }
                _ => {}
            },
            PeTool::Text => {
                let t = sch::Text { at, text: st.text.clone(), size: if symbol { coppercraft_model::sch_look::TEXT_H } else { 1_000_000 }, angle: (st.pin_angle + 180.0) % 180.0, justify: sch::Justify::BottomLeft, font: Default::default() };
                sym_text(p, xf, &t, ink);
            }
            PeTool::Pad | PeTool::ThPad => {
                let Ok(t) = st.pad_tool() else { return };
                let line = Stroke::new(1.5, view::layer_color(t.layer, 2));
                for r in 0..t.rows {
                    for k in 0..t.count {
                        let c = at + t.pitch * k as i64 + t.row_pitch * r as i64;
                        let q = pcb::Pad { name: String::new(), at: c, angle: 0.0, layer: t.layer, shape: t.shape, size: t.size, bottom: None, mid: None, expansion: Default::default(), hole: t.hole.map(|d| pcb::Hole { diameter: d, slot: None, plated: true }), net: None };
                        for ring in view::kind_outline(&pcb::Kind::Pad(q), 0).unwrap_or_default() {
                            p.add(egui::Shape::closed_line(ring.iter().map(|q| xf.p(*q)).collect(), line));
                        }
                    }
                }
            }
        }
    }

    /// The editor's tool bar, hanging from the top of the canvas as on a sheet or board.
    fn pe_toolbar(&mut self, ui: &mut Ui, canvas: egui::Rect, symbol: bool, part: &coppercraft_parts::Part) {
        enum Act {
            Run(&'static str),
            Unit(u32),
            HideLand,
            Contribute,
        }
        let tools: &[PeTool] = if symbol { &PeTool::SYMBOL } else { &PeTool::FOOTPRINT };
        let units: Vec<(u32, String)> = (1..=part.unit_count()).map(|n| (n, unit_letter(n).to_string())).collect();
        let icon = |t: PeTool| Cell::new(Face::Icon(t.icon()), t.name(), format!("{}{}", t.name(), t.keys(symbol))).on(self.pn.pe.tool == t);
        let mut bar: Vec<(Cell, Act)> = tools.iter().map(|&t| (icon(t), Act::Run(t.command()))).collect();
        let split = || (Cell::split(), Act::Run(""));
        let text = |label: &'static str, tip: &str, command| (Cell::new(Face::Text(label), label, tip), Act::Run(command));
        bar.push(split());
        if symbol {
            bar.push(text("Pins", "Component Pin Editor: every pin in a table to edit", "part.pin_editor"));
            bar.push(text("From Pins", "Lay out a box symbol from a pasted pin table", "part.pins"));
            bar.push(split());
            // Part A, Part B: the units of a multi-unit part, each drawn on its own.
            let shown = self.pn.pe.unit.min(part.unit_count());
            bar.extend(units.iter().map(|(n, letter)| (Cell::new(Face::Text(letter), letter, format!("Part {letter}")).on(shown == *n), Act::Unit(*n))));
            bar.push(text("+", "Add a part (unit) drawn on its own, as one gate of a dual op-amp, starting from this one's body (part.unit.add)", "part.unit.add"));
            if units.len() > 1 {
                bar.push(text("-", "Remove this part (unit) with its pins (part.unit.remove)", "part.unit.remove"));
            }
        } else {
            bar.push(text("Wizard", "Work the footprint out from the datasheet's package numbers (IPC-7351B)", "part.wizard"));
            bar.push(text("Fit Courtyard", "A courtyard 0.25 mm around the pads and body outline (part.courtyard.fit)", "part.courtyard.fit"));
            if !coppercraft_parts::datasheet::recorded_pads(part).is_empty() {
                let (cell, run) = text("Datasheet", "Outline the manufacturer's recommended land pattern over the pads and list the differences in Messages (part.compare_land_pattern)", "part.compare_land_pattern");
                bar.push((cell.on(self.pn.pe.land), if self.pn.pe.land { Act::HideLand } else { run }));
            }
        }
        bar.push(split());
        let save_key = self.keys.shortcut_or("app.save", self.context(), "Ctrl+S");
        bar.push(text("Save", &format!("Write the part into its .cclib library; placing the part then uses this version ({save_key})"), "part.save"));
        if !coppercraft_engine::commands::footprint::is_footprint(&part.id) {
            bar.push((Cell::new(Face::Text("Contribute..."), "Contribute...", "Send this part to a shared library, with nothing of this project in it"), Act::Contribute));
        }
        let (cells, acts): (Vec<Cell>, Vec<Act>) = bar.into_iter().unzip();
        let mut chosen = None;
        tool_bar::strip(ui.ctx(), egui::Id::unique("part_tools"), canvas, &cells, |_, i, button, _, _| {
            if button.clicked() {
                chosen = acts.get(i);
            }
        });
        match chosen {
            Some(Act::Run(command)) => drop(self.pe_command(command)),
            Some(Act::Unit(n)) => drop(self.pe_command(&format!("part.unit:{n}"))),
            Some(Act::HideLand) => self.pn.pe.land = false,
            Some(Act::Contribute) => self.contribute_open(vec![part.id.clone()]),
            None => {}
        }
    }

    /// Open Check the Part on `id`, in its own tab.
    pub(in crate::shell) fn pe_check_open(&mut self, id: &str) {
        self.lib_open_part(id, DocKind::Schematic);
        if self.pe_active().is_some_and(|(p, _)| p.id == id) { self.pn.pe.check = Some(Default::default()) }
    }

    /// Whether Check the Part is on screen.
    pub(in crate::shell) fn pe_checking(&self) -> bool {
        self.pn.pe.check.is_some() && self.pe_active().is_some()
    }
}

/// The side a pin points to, by its angle.
fn side(angle: f64) -> &'static str {
    match angle.rem_euclid(360.0) as i64 {
        0 => "Right",
        90 => "Up",
        180 => "Left",
        _ => "Down",
    }
}

/// The pad that is footprint item `id`.
fn pad_item(part: &coppercraft_parts::Part, id: u64) -> Option<&pcb::Pad> {
    part.footprint.items.iter().find_map(|i| if let pcb::Kind::Pad(p) = &i.kind { (i.id.0 == id).then_some(p) } else { None })
}

fn pad<'a>(part: &'a coppercraft_parts::Part, name: &str) -> Option<&'a pcb::Pad> {
    part.footprint.items.iter().find_map(|i| if let pcb::Kind::Pad(p) = &i.kind { (p.name == name).then_some(p) } else { None })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picking_finds_pins_shapes_and_pads() {
        let lib = coppercraft_parts::Library::default();
        let r = lib.get("RES-0603").unwrap();
        let pin = &r.symbol.pins[0];
        assert_eq!(hit(r, true, pin.hot(), 10 * MIL, 1).map(|h| h.sel), Some(PeSel::Pin { part: r.id.clone(), unit: 1, index: 0, number: pin.number.clone() }));
        let p1 = pad(r, "1").unwrap();
        assert_eq!(hit(r, false, p1.at, 10_000, 1).map(|h| h.sel), Some(PeSel::Pad(r.footprint.items.iter().find(|i| matches!(&i.kind, pcb::Kind::Pad(p) if p.name == "1")).unwrap().id.0)));
        assert_eq!(hit(r, true, pt(5000 * MIL, 0), 10 * MIL, 1).map(|h| h.sel), None);
        // On a dual op-amp, unit B's output pin is picked only while unit B is shown.
        let amp = lib.get("OPAMP-DUAL-SOIC8").unwrap();
        let index = amp.units[1].pins.iter().position(|p| p.number == "7").unwrap();
        let out_b = amp.units[1].pins[index].hot();
        assert_eq!(hit(amp, true, out_b, 10 * MIL, 2).map(|h| h.sel), Some(PeSel::Pin { part: amp.id.clone(), unit: 2, index, number: "7".into() }));
        assert_ne!(hit(amp, true, out_b, 10 * MIL, 1).map(|h| h.sel), Some(PeSel::Pin { part: amp.id.clone(), unit: 2, index, number: "7".into() }));
        assert_eq!((unit_letter(1), unit_letter(2)), ('A', 'B'));
        assert_eq!(snap(pt(74 * MIL, -26 * MIL), 50 * MIL), pt(50 * MIL, -50 * MIL));
    }

    /// The part canvas drawn at 1000 x 800 with `events`, in `ctx`.
    pub(super) fn canvas(s: &mut Shell, ctx: &egui::Context, events: Vec<egui::Event>) -> Vec<egui::epaint::ClippedShape> {
        let screen = egui::Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0));
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ui| {
            s.pe_canvas(ui, false);
        });
        out.textures_delta.clear();
        std::mem::take(&mut out.shapes)
    }

    #[test]
    fn a_pin_shows_its_name_before_the_symbol_has_a_body() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.schematic_library");
        s.pe_run("part.pin.add", json!({"at": [0, 0], "side": "left", "name": "RESET"})).unwrap();
        let ctx = egui::Context::default();
        canvas(&mut s, &ctx, vec![]);
        let with = canvas(&mut s, &ctx, vec![]).len();
        s.session.editing.last_mut().unwrap().symbol.pins[0].hide_name = true;
        assert!(canvas(&mut s, &ctx, vec![]).len() < with, "a name that is not hidden is drawn");
    }

    #[test]
    fn a_symbol_made_from_pins_can_be_edited_at_once() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.schematic_library");
        s.dispatch("part.unit.add");
        s.dispatch("part.pins.text:1,OUT,out|2,IN,in");
        s.dispatch("part.pins.apply");
        let sym = |s: &Shell| s.pe_active().unwrap().0.symbol;
        let made = sym(&s);
        let hot = made.pins[0].hot();
        s.pe_click(hot, true, 10 * MIL);
        assert_eq!(sym(&s), made, "a click adds nothing");
        assert!(matches!(s.pn.pe.sel[..], [PeSel::Pin { unit: 1, index: 0, .. }]), "it selects the pin");
        s.dispatch("edit.delete");
        assert_eq!(sym(&s).pins, made.pins[1..]);
        s.dispatch("edit.undo");
        assert_eq!(sym(&s), made);
    }

    #[test]
    fn the_component_pin_editor_adds_pins_down_the_left_and_removes_them() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.schematic_library");
        s.dispatch("part.pin_editor");
        assert!(s.pn.pe.pin_editor);
        s.dispatch("part.pin_editor.add");
        s.dispatch("part.pin_editor.add");
        let pins = |s: &Shell| s.pe_active().unwrap().0.symbol.pins.iter().map(|p| (p.number.clone(), p.hot(), p.angle)).collect::<Vec<_>>();
        let got = pins(&s);
        assert_eq!(got.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), ["1", "2"]);
        assert_eq!((got[0].1, got[1].1), (pt(-400 * MIL, 0), pt(-400 * MIL, -100 * MIL)), "the second goes below the first");
        assert!(got.iter().all(|p| p.2 == 180.0), "both point left");
        assert_eq!(s.pn.pe.sel, [PeSel::Pin { part: s.pe_active().unwrap().0.id, unit: 1, index: 1, number: "2".into() }], "the new pin is selected");
        s.dispatch("edit.delete");
        assert_eq!(pins(&s).len(), 1);
    }

    #[test]
    fn selecting_a_duplicate_pin_row_deletes_only_that_pin() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.schematic_library");
        s.dispatch("part.pin_editor.add");
        let part = s.session.editing.last_mut().unwrap();
        let mut duplicate = part.symbol.pins[0].clone();
        duplicate.name = "Second row".into();
        part.symbol.pins.push(duplicate);

        let owner = part.id.clone();
        s.pe_select_pin_row(&owner, 1, 1, "1".into());
        s.dispatch("edit.delete");
        let pins = s.pe_active().unwrap().0.symbol.pins;
        assert_eq!(pins.len(), 1);
        assert_ne!(pins[0].name, "Second row");
    }

    #[test]
    fn undo_clears_pin_selection_and_deleting_on_another_part_ignores_it() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.schematic_library");
        s.dispatch("part.pin_editor.add");
        let first = s.pe_active().unwrap().0.id;
        s.pe_open(json!({"part": "RES-0603", "as": "OTHER"}));
        let second = s.pe_active().unwrap().0.id;
        assert_ne!(first, second);
        s.pe_select_pin_row(&first, 1, 0, "1".into());
        let before = s.pe_active().unwrap().0.symbol;
        s.dispatch("edit.delete");
        assert_eq!(s.pe_active().unwrap().0.symbol, before);
        s.pe_select_pin_row(&second, 1, 0, "1".into());
        s.dispatch("edit.undo");
        assert!(s.pn.pe.sel.is_empty());
    }

    #[test]
    fn pad_tool_fields_are_read_the_same_way_for_placement_and_errors() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.pcb_library");
        s.dispatch("part.tool.pad");
        let pads = |s: &Shell| s.pe_active().unwrap().0.footprint.items.iter().filter_map(|i| match &i.kind {
            pcb::Kind::Pad(p) => Some((p.at, p.size)),
            _ => None,
        }).collect::<Vec<_>>();
        s.pn.pe.pad.w = "1.2mm".into();
        s.pn.pe.pad.h = "0.8mm".into();
        s.pn.pe.pad.count = "2".into();
        s.pn.pe.pad.pitch = "1mm".into();
        s.pe_click(pt(0, 0), true, 1_000);
        assert_eq!(pads(&s), [(pt(0, 0), pt(1_200_000, 800_000)), (pt(1_000_000, 0), pt(1_200_000, 800_000))]);
        // A field that cannot be read says which one and places nothing.
        s.pn.pe.pad.pitch = "1,27".into();
        let before = pads(&s);
        s.pe_click(pt(0, 0), true, 1_000);
        assert_eq!(pads(&s), before);
        assert!(s.messages.items.last().is_some_and(|m| m.text.contains("Pitch X")), "{:?}", s.messages.last());
        s.pn.pe.pad.pitch = "1".into();
        s.pn.pe.pad.count = "4mm".into();
        s.pe_click(pt(0, 0), true, 1_000);
        assert_eq!(pads(&s), before);
        assert!(s.messages.items.last().is_some_and(|m| m.text.contains("Pads a click")), "{:?}", s.messages.last());
        s.pn.pe.pad.count = "1500".into();
        s.pe_click(pt(0, 0), true, 1_000);
        assert_eq!(pads(&s), before);
        assert!(s.messages.items.last().is_some_and(|m| m.text.contains("Pads a click")), "{:?}", s.messages.last());
        s.pn.pe.pad.count = "1".into();
        s.dispatch("part.tool.th_pad");
        s.pn.pe.th_pad.hole = "0".into();
        s.pe_click(pt(0, 0), true, 1_000);
        assert_eq!(pads(&s), before);
        assert!(s.messages.items.last().is_some_and(|m| m.text.contains("Hole")), "{:?}", s.messages.last());
    }

    #[test]
    fn pad_arrays_take_signed_and_pair_pitches_and_rows() {
        let placed = |count: &str, pitch: &str, rows: &str, row_pitch: &str| -> Vec<Point> {
            let mut s = Shell::new(&egui::Context::default(), None);
            s.dispatch("app.new.library.pcb_library");
            s.dispatch("part.tool.pad");
            let o = &mut s.pn.pe.pad;
            (o.w, o.h) = ("1mm".into(), "1mm".into());
            (o.count, o.pitch, o.rows, o.row_pitch) = (count.into(), pitch.into(), rows.into(), row_pitch.into());
            s.pe_click(pt(0, 0), true, 1_000);
            s.pe_active().unwrap().0.footprint.items.iter().filter_map(|i| match &i.kind {
                pcb::Kind::Pad(p) => Some(p.at),
                _ => None,
            }).collect()
        };
        assert_eq!(placed("2", "-1mm", "1", "2.54mm"), [pt(0, 0), pt(-1_000_000, 0)]);
        assert_eq!(placed("2", "1mm, 2mm", "1", "2.54mm"), [pt(0, 0), pt(1_000_000, 2_000_000)]);
        assert_eq!(placed("2", "2mm, 0mm", "2", "0mm, -3mm"), [pt(0, 0), pt(2_000_000, 0), pt(0, -3_000_000), pt(2_000_000, -3_000_000)]);
        assert_eq!(placed("1", "0mm", "2", "-1mm"), [pt(0, 0), pt(0, 1_000_000)], "one row pitch goes down; a minus turns it up");
    }

    #[test]
    fn the_pad_tool_previews_rows_and_a_negative_pitch_where_they_land() {
        let ctx = egui::Context::default();
        let mut s = Shell::new(&ctx, None);
        s.dispatch("app.new.library.pcb_library");
        s.dispatch("part.tool.pad");
        let o = &mut s.pn.pe.pad;
        (o.w, o.h) = ("1mm".into(), "1mm".into());
        o.shape = "rect".into();
        (o.count, o.pitch, o.rows, o.row_pitch) = ("2".into(), "-2mm".into(), "2".into(), "1mm".into());
        let xf = view::Xf { screen: pos2(600.0, 400.0), centre: pos2(0.0, 0.0), zoom: 10.0 };
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| s.pe_preview(ui.painter(), &xf, false, pt(0, 0)));
        out.textures_delta.clear();
        let mut got: Vec<Pos2> = out.shapes.iter().filter_map(|c| match &c.shape {
            egui::Shape::Path(p) => {
                let (mut lo, mut hi) = (p.points[0], p.points[0]);
                for q in &p.points {
                    lo.x = lo.x.min(q.x);
                    lo.y = lo.y.min(q.y);
                    hi.x = hi.x.max(q.x);
                    hi.y = hi.y.max(q.y);
                }
                Some(pos2((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0))
            }
            _ => None,
        }).collect();
        let mut want: Vec<Pos2> = [pt(0, 0), pt(-2_000_000, 0), pt(0, -1_000_000), pt(-2_000_000, -1_000_000)].into_iter().map(|q| xf.p(q)).collect();
        let key = |q: &Pos2| ((q.x * 10.0).round() as i32, (q.y * 10.0).round() as i32);
        got.sort_by(|a, b| key(a).cmp(&key(b)));
        want.sort_by(|a, b| key(a).cmp(&key(b)));
        assert_eq!(got.len(), 4);
        assert!(got.iter().zip(&want).all(|(a, b)| a.distance(*b) < 0.5), "{got:?} vs {want:?}");
    }

    #[test]
    fn the_pad_tool_previews_every_pad_it_places() {
        let ctx = egui::Context::default();
        let mut s = Shell::new(&ctx, None);
        s.dispatch("app.new.library.pcb_library");
        s.dispatch("part.tool.pad");
        s.pn.pe.pad.pitch = "1mm".into();
        let xf = view::Xf { screen: pos2(600.0, 400.0), centre: pos2(0.0, 0.0), zoom: 10.0 };
        let mut paths = |n: &str| {
            s.pn.pe.pad.count = n.into();
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| s.pe_preview(ui.painter(), &xf, false, pt(0, 0)));
            out.textures_delta.clear();
            out.shapes.iter().filter(|c| matches!(&c.shape, egui::Shape::Path(_))).count()
        };
        let one = paths("1");
        let many = paths("300");
        assert_eq!(many - one, 299);
    }

    #[test]
    fn the_footprint_preview_uses_the_colour_of_the_active_layer() {
        let ctx = egui::Context::default();
        let mut s = Shell::new(&ctx, None);
        s.dispatch("app.new.library.pcb_library");
        let i = s.layers.iter().position(|l| l.id == pcb::Layer::Mechanical(1)).unwrap();
        s.active_layer = i;
        let want = s.layers[i].color;
        s.dispatch("pcb.place.line");
        s.pe_click(pt(0, 0), true, 1_000);
        let xf = view::Xf { screen: pos2(600.0, 400.0), centre: pos2(0.0, 0.0), zoom: 10.0 };
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| s.pe_preview(ui.painter(), &xf, false, pt(1_000_000, 0)));
        out.textures_delta.clear();
        let strokes: Vec<_> = out.shapes.iter().filter_map(|c| match &c.shape {
            egui::Shape::LineSegment { stroke, .. } => Some(stroke.color),
            _ => None,
        }).collect();
        assert!(strokes.contains(&want), "{want:?} was not in {strokes:?}");
    }

    #[test]
    fn editing_the_armed_pad_tool_leaves_the_pad_placed_and_keeps_its_size_for_the_next() {
        let ctx = crate::shell::popout::fake::context();
        let mut s = Shell::new(&ctx, None);
        s.dispatch("app.new.library.pcb_library");
        s.dispatch("part.tool.pad");
        s.pe_click(pt(0, 0), true, 1_000);
        let pads = |s: &Shell| s.pe_active().unwrap().0.footprint.items.iter().filter_map(|i| match &i.kind {
            pcb::Kind::Pad(p) => Some((p.name.clone(), p.size)),
            _ => None,
        }).collect::<Vec<_>>();
        let before = pads(&s);
        assert_eq!(before, [("1".to_string(), pt(1_500_000, 600_000))]);
        let mut frame = |events: Vec<egui::Event>| crate::shell::popout::fake::pass(&ctx, events, |ui| {
            s.pe_props(ui);
        }).0;
        frame(vec![]);
        let texts = frame(vec![]);
        assert!(texts.iter().any(|t| t.0 == "Next SMD Pad"), "{:?}", texts.iter().map(|t| &t.0).collect::<Vec<_>>());
        assert!(!texts.iter().any(|t| t.0 == "Pad 1"), "the placed pad is not what Properties shows");
        let at = texts.iter().find(|t| t.0 == "1.5mm").expect("the width field").1.center();
        for events in crate::shell::popout::fake::click(at) {
            frame(events);
        }
        let all = egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND };
        frame(vec![all, egui::Event::Text("2.5mm".into())]);
        frame(vec![]);
        assert_eq!(s.pn.pe.pad.w, "2.5mm");
        assert_eq!(pads(&s), before, "editing the tool changes nothing already placed");
        // The next two pads take the new width.
        s.pe_click(pt(2_000_000, 0), true, 1_000);
        s.pe_click(pt(4_000_000, 0), true, 1_000);
        let now = pads(&s);
        assert_eq!(now.len(), 3);
        assert!(now[1..].iter().all(|p| p.1 == pt(2_500_000, 600_000)), "{now:?}");
    }

    #[test]
    fn each_pad_tool_keeps_its_own_settings_and_what_it_places() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.pcb_library");
        s.dispatch("part.tool.pad");
        let o = &mut s.pn.pe.pad;
        o.w = "2mm".into();
        o.h = "1mm".into();
        o.shape = "rect".into();
        o.layer = "bottom".into();
        o.count = "2".into();
        o.pitch = "1.5mm".into();
        s.dispatch("part.tool.th_pad");
        assert_eq!((s.pn.pe.th_pad.w.as_str(), s.pn.pe.th_pad.count.as_str(), s.pn.pe.th_pad.pitch.as_str()), ("1.7mm", "1", "2.54mm"));
        let o = &mut s.pn.pe.th_pad;
        o.w = "1.8mm".into();
        o.h = "1.8mm".into();
        o.hole = "0.9mm".into();
        o.count = "3".into();
        o.pitch = "2.5mm".into();
        s.dispatch("part.tool.pad");
        assert_eq!((s.pn.pe.pad.shape.as_str(), s.pn.pe.pad.layer.as_str(), s.pn.pe.pad.count.as_str(), s.pn.pe.pad.pitch.as_str()), ("rect", "bottom", "2", "1.5mm"));
        s.pe_click(pt(0, 0), true, 1_000);
        s.dispatch("part.tool.th_pad");
        s.pe_click(pt(0, 5_000_000), true, 1_000);
        let pads = |s: &Shell| s.pe_active().unwrap().0.footprint.items.iter().filter_map(|i| match &i.kind {
            pcb::Kind::Pad(p) => Some((p.name.clone(), p.at, p.size, p.shape, p.layer, p.hole.as_ref().map(|h| h.diameter))),
            _ => None,
        }).collect::<Vec<_>>();
        assert_eq!(pads(&s), [
            ("1".to_string(), pt(0, 0), pt(2_000_000, 1_000_000), pcb::PadShape::Rect, pcb::Layer::Copper(1), None),
            ("2".to_string(), pt(1_500_000, 0), pt(2_000_000, 1_000_000), pcb::PadShape::Rect, pcb::Layer::Copper(1), None),
            ("3".to_string(), pt(0, 5_000_000), pt(1_800_000, 1_800_000), pcb::PadShape::Round, pcb::Layer::MultiLayer, Some(900_000)),
            ("4".to_string(), pt(2_500_000, 5_000_000), pt(1_800_000, 1_800_000), pcb::PadShape::Round, pcb::Layer::MultiLayer, Some(900_000)),
            ("5".to_string(), pt(5_000_000, 5_000_000), pt(1_800_000, 1_800_000), pcb::PadShape::Round, pcb::Layer::MultiLayer, Some(900_000)),
        ]);
    }

    #[test]
    fn escape_puts_the_pad_tool_down_and_shows_the_selection_again() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.pcb_library");
        s.pe_run("part.pad.add", json!({"at": [0, 0], "size": ["1mm", "1mm"]})).unwrap();
        s.dispatch("part.tool.select");
        s.pe_click(pt(0, 0), true, 1_000);
        let picked = s.pn.pe.sel.clone();
        assert_eq!(picked.len(), 1);
        s.dispatch("part.tool.pad");
        let ctx = crate::shell::popout::fake::context();
        let shown = |s: &mut Shell| crate::shell::popout::fake::pass(&ctx, vec![], |ui| {
            s.pe_props(ui);
        }).0.into_iter().map(|t| t.0).collect::<Vec<_>>();
        let _ = shown(&mut s);
        let during = shown(&mut s);
        assert!(during.iter().any(|t| t == "Next SMD Pad"), "{during:?}");
        s.dispatch("app.cancel");
        assert_eq!(s.pn.pe.tool, PeTool::Select);
        assert_eq!(s.pn.pe.sel, picked, "the selection is still there");
        let _ = shown(&mut s);
        let after = shown(&mut s);
        assert!(after.iter().any(|t| t == "Pad 1"), "{after:?}");
        assert!(!after.iter().any(|t| t == "Next SMD Pad"));
    }

}
