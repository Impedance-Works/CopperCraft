//! Board editing from the Edit, Place, Route and Design menus: Select All and Select Net, Move
//! Selection by X, Y, Jump to Component, Origin Set and Reset, Unroute, free pads and arcs,
//! Board Options, Edit Board Shape and the Differential Pairs Editor. Every change is an engine
//! command (`pcb.select.*`, `pcb.route.unroute`, `pcb.place.pad`/`arc`, `pcb.board.options`,
//! `pcb.outline.vertex`, `pcb.diff_pair.*`, `edit.move`).
//! Dev (COPPERCRAFT_PANELS): `be:jump=U1` jumps, `be:dx=1mm` / `be:dy=2mm` fill Move by X, Y.

use super::dialog::{Kept, Part, Popup, Size, button, keep_focus, main_button, problem};
use super::prop_rows as rows;
use super::tool_rows;
use super::Shell;
use super::tools::{Click, Tool, len};
use crate::view::{self, on_board};
use coppercraft_engine::Sel;
use coppercraft_model::geom::{Coord, Point, pt};
use coppercraft_model::{pcb, sch};
use egui::{Color32, Stroke};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicI64, Ordering};

/// The active board's own snap grid (Board Options), 0 for none: read by `prefs::board_grid`.
static GRID: AtomicI64 = AtomicI64::new(0);

/// The board grid Board Options set for the board being edited, if any.
pub fn grid() -> Option<Coord> {
    Some(GRID.load(Ordering::Relaxed)).filter(|g| *g > 0)
}

const HANDLE: Color32 = Color32::from_rgb(0xFF, 0xD0, 0x40);
const ORIGIN: Color32 = Color32::from_rgb(0xFF, 0x60, 0x60);

#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Pad,
    /// Arc (Center): the centre, then the start point (radius and start angle), then the end.
    Arc { centre: Option<Point>, start: Option<Point> },
    /// Place > Arc (Edge, Any Angle), Full Circle, Slot, Keepout Arc and Circle, Text Frame and
    /// Room: the points clicked so far.
    Draw { kind: Draw, pts: Vec<Point> },
    Origin,
    SelectNet,
    UnrouteNet,
    UnrouteConnection,
    UnrouteComponent,
    /// Edit Board Shape: the corner picked up (or the edge to split, `true`), until the next click.
    Shape { held: Option<(usize, bool)> },
    /// Tools > Place Hidden Origin.
    HiddenOrigin,
    /// Tools > Select Net By Layer: the net clicked, on the current layer.
    SelectNetByLayer,
    /// Route > Fanout > Pad and Connection.
    FanPad,
    FanConnection,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Draw {
    ArcEdge,
    ArcAnyAngle,
    FullCircle,
    KeepoutArc,
    KeepoutCircle,
    Slot,
    TextFrame,
    Room,
}

impl Draw {
    fn from_command(c: &str) -> Option<Draw> {
        Some(match c {
            "pcb.place.arc.arc_edge" => Draw::ArcEdge,
            "pcb.place.arc.arc_any_angle" => Draw::ArcAnyAngle,
            "pcb.place.arc.full_circle" => Draw::FullCircle,
            "pcb.place.keepout.arc" => Draw::KeepoutArc,
            "pcb.place.keepout.full_circle" => Draw::KeepoutCircle,
            "pcb.place.slot" => Draw::Slot,
            "pcb.place.text_frame" => Draw::TextFrame,
            "pcb.place.room" => Draw::Room,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Draw::ArcEdge => "Arc (Edge)",
            Draw::ArcAnyAngle => "Arc (Any Angle)",
            Draw::FullCircle => "Full Circle",
            Draw::KeepoutArc => "Keepout Arc",
            Draw::KeepoutCircle => "Keepout Full Circle",
            Draw::Slot => "Slot",
            Draw::TextFrame => "Text Frame",
            Draw::Room => "Room",
        }
    }

    /// Clicks needed.
    pub(super) fn clicks(self) -> usize {
        match self {
            Draw::ArcAnyAngle | Draw::KeepoutArc => 3,
            _ => 2,
        }
    }

    fn hint(self, n: usize) -> &'static str {
        match (self, n) {
            (Draw::ArcEdge, 0) => "Click the start of the quarter arc",
            (Draw::ArcEdge, _) => "Click the end (right click cancels)",
            (Draw::ArcAnyAngle | Draw::KeepoutArc, 0) => "Click the center",
            (Draw::ArcAnyAngle | Draw::KeepoutArc, 1) => "Click the start (sets the radius)",
            (Draw::ArcAnyAngle | Draw::KeepoutArc, _) => "Click the end; the arc runs counter-clockwise",
            (Draw::FullCircle | Draw::KeepoutCircle, 0) => "Click the center",
            (Draw::FullCircle | Draw::KeepoutCircle, _) => "Click a point on the circle",
            (Draw::Slot, 0) => "Click one end of the slot",
            (Draw::Slot, _) => "Click the other end",
            (Draw::TextFrame | Draw::Room, 0) => "Click the first corner",
            (Draw::TextFrame | Draw::Room, _) => "Click the opposite corner",
        }
    }
}

impl Edit {
    pub fn name(&self) -> &'static str {
        match self {
            Edit::Pad => "Pad",
            Edit::Arc { .. } => "Arc (Center)",
            Edit::Draw { kind, .. } => kind.name(),
            Edit::Origin => "Set Origin",
            Edit::SelectNet => "Select Net",
            Edit::UnrouteNet => "Unroute Net",
            Edit::UnrouteConnection => "Unroute Connection",
            Edit::UnrouteComponent => "Unroute Component",
            Edit::Shape { .. } => "Edit Board Shape",
            Edit::HiddenOrigin => "Place Hidden Origin",
            Edit::SelectNetByLayer => "Select Net By Layer",
            Edit::FanPad => "Fanout Pad",
            Edit::FanConnection => "Fanout Connection",
        }
    }

    fn hint(&self) -> &'static str {
        match self {
            Edit::Pad => "Click to place a pad",
            Edit::Arc { centre: None, .. } => "Click the center",
            Edit::Arc { start: None, .. } => "Click the start (sets the radius)",
            Edit::Arc { .. } => "Click the end; the arc runs counter-clockwise",
            Edit::Draw { kind, pts } => kind.hint(pts.len()),
            Edit::Origin => "Click where the origin goes",
            Edit::SelectNet => "Click copper on the net",
            Edit::UnrouteNet => "Click copper on the net to unroute",
            Edit::UnrouteConnection => "Click a track or via: its connection, pad to pad, is removed",
            Edit::UnrouteComponent => "Click a component: tracks joined to its pads are removed",
            Edit::Shape { held: None } => "Click a corner to move it, or an edge's middle to add a corner; right click ends",
            Edit::Shape { .. } => "Click where it goes (Delete removes a held corner)",
            Edit::HiddenOrigin => "Click where the origin goes (no marker is drawn)",
            Edit::SelectNetByLayer => "Click copper on the net: its objects on the current layer are selected",
            Edit::FanPad => "Click an SMD pad: a via and a short track fan it out",
            Edit::FanConnection => "Click a connection line: the SMD pads at its ends are fanned out",
        }
    }
}

pub struct State {
    pub pad_size: String,
    pub pad_hole: String,
    pub pad_shape: &'static str,
    pub pad_net: Option<String>,
    pub arc_width: String,
    /// The Slot tool's cutter diameter.
    slot_width: String,
    pub move_open: bool,
    /// Set as the move dialog opens: the next frame puts the cursor in X.
    move_focus: bool,
    pub dx: String,
    pub dy: String,
    pub jump_open: bool,
    pub jump: String,
    pub jump_go: bool,
    pub opts_open: bool,
    pub grid: String,
    pub ox: String,
    pub oy: String,
    /// Exact grid and origin behind the Board Options fields, in nanometres.
    opts_nm: Option<[Coord; 3]>,
    /// Stop when this many violations are found (Design Rule Check).
    pub stop: String,
    pub pairs_open: bool,
    /// The pairs its window lists, by edits, project and board.
    pairs: Kept<(u64, u64, usize), Vec<Value>>,
    pub pair: [String; 3],
    pub msg: String,
    /// The board (and its units option) last seen, to follow a board's units when it is opened.
    seen: Option<(usize, Option<bool>)>,
}

impl Default for State {
    fn default() -> Self {
        Self { pad_size: "1.6mm".into(), pad_hole: "0.8mm".into(), pad_shape: "round", pad_net: None, arc_width: "0.25mm".into(), slot_width: "1mm".into(), move_open: false, move_focus: false, dx: "0".into(), dy: "0".into(), jump_open: false, jump: String::new(), jump_go: false, opts_open: false, grid: String::new(), ox: String::new(), oy: String::new(), opts_nm: None, stop: String::new(), pairs_open: false, pairs: Kept::default(), pair: Default::default(), msg: String::new(), seen: None }
    }
}

const SHAPES: [(&str, &str); 4] = [("round", "Round"), ("rect", "Rectangle"), ("octagon", "Octagon"), ("roundrect", "Rounded Rectangle")];

fn angle(c: Point, p: Point) -> f64 {
    ((p.y - c.y) as f64).atan2((p.x - c.x) as f64).to_degrees().rem_euclid(360.0)
}

/// A length from a Board Options field: the exact value while its text still shows it, else the
/// length typed in `mm` (bare numbers take that unit).
fn opts_len(text: &str, exact: Option<Coord>, mm: bool) -> Coord {
    let t = text.trim();
    match exact {
        Some(c) if super::panels::len_text(c, mm) == t => c,
        _ => len(&super::panels::with_unit(t, mm)).unwrap_or(0),
    }
}

/// A Board Options field for the command: the exact value while its text still shows it, else
/// the typed text with its unit, so a mistyped one is refused instead of rounded.
fn opts_value(text: &str, exact: Option<Coord>, mm: bool) -> Value {
    let t = text.trim();
    match exact {
        Some(c) if super::panels::len_text(c, mm) == t => json!(c),
        _ => json!(super::panels::with_unit(t, mm)),
    }
}

impl Shell {
    pub(super) fn be_board(&self) -> Option<&pcb::Board> {
        self.board_index().and_then(|i| self.session.project.boards.get(i).map(|x| &**x))
    }

    /// The active board's user origin.
    pub(super) fn be_origin(&self) -> Point {
        self.be_board().and_then(|b| b.options.as_ref()).map_or(Point::default(), |o| o.origin)
    }

    fn be_set_tool(&mut self, e: Edit) {
        self.show_panel("view.panel.properties");
        self.tool = Tool::Edit(e);
    }

    /// Menu commands this module owns. False for anything else.
    pub(super) fn edit_tool(&mut self, command: &str) -> bool {
        let board = self.board_index();
        let b = board.unwrap_or(0);
        match command {
            "edit.delete" if self.edit_tool_delete() => {}
            "edit.select.all" => match (board, self.sheet_index()) {
                (Some(_), _) => {
                    let _ = self.engine("pcb.select.all", json!({"board": b}));
                    self.keep_pickable();
                }
                (_, Some(si)) => {
                    let items: Vec<Sel> = self.session.project.sheets.get(si).map(|s| s.items.iter().filter(|i| view::sch_shown(&i.kind)).map(|i| Sel::Sheet { sheet: si, id: i.id.0 }).collect()).unwrap_or_default();
                    let _ = self.session.run("edit.select", json!({"items": items}));
                }
                _ => {}
            },
            "edit.move.move_selection_by_x_y" => (self.be.move_open, self.be.move_focus) = (true, true),
            "edit.jump.jump_to_component" => self.be.jump_open = true,
            _ if board.is_none() => return false,
            "edit.select.net" => match self.net_hl.filter(|h| h.0 == b).and_then(|h| self.be_board()?.net_name(h.1).map(str::to_string)) {
                Some(net) => {
                    self.engine("pcb.select.net", json!({"board": b, "net": net}));
                }
                None => self.be_set_tool(Edit::SelectNet),
            },
            "edit.origin.set" | "pcb.design.move_origin" => self.be_set_tool(Edit::Origin),
            "pcb.tools.place_hidden_origin" => self.be_set_tool(Edit::HiddenOrigin),
            "pcb.tools.select_net_by_layer" => self.be_set_tool(Edit::SelectNetByLayer),
            "pcb.route.fanout.fan_out_pad" => self.be_set_tool(Edit::FanPad),
            "pcb.route.fanout.fan_out_connection" => self.be_set_tool(Edit::FanConnection),
            "pcb.tools.convert.convert_selected_lines_to_tracks" | "pcb.tools.convert.convert_selected_tracks_to_lines" => {
                let l = self.layers.get(self.active_layer).map(|l| l.id);
                let to_tracks = command.ends_with("to_tracks");
                let mut p = json!({"board": b});
                if let Some(l) = l.filter(|l| matches!(l, pcb::Layer::Copper(_)) == to_tracks) {
                    p["layer"] = json!(l);
                }
                self.engine_start(command, p);
            }
            "pcb.tools.convert.convert_selected_arcs_to_tracks" | "pcb.tools.convert.explode_component_to_free_primitives" | "pcb.tools.convert.create_union_from_selected_objects" | "pcb.tools.convert.break_union" | "pcb.tools.equalize_net_lengths" => {
                self.engine_start(command, json!({"board": b}));
            }
            "pcb.tools.outline_selected_objects" => {
                let l = self.layers.get(self.active_layer).map_or(pcb::Layer::Mechanical(1), |l| l.id);
                self.engine_start(command, json!({"board": b, "layer": l}));
            }
            "pcb.tools.remove_unused_pad_shapes" | "pcb.tools.legacy_tools.convert_to_standard_via" => {
                let none = !self.session.selection.iter().any(|x| matches!(x, Sel::Board { board: sb, .. } if *sb == b));
                self.engine_start(command, json!({"board": b, "all": none}));
            }
            "pcb.tools.convert_via_style" => {
                self.via_sync_board(b);
                let (diameter, hole) = self.via_size_params(b, None);
                self.engine_start(command, json!({"board": b, "diameter": diameter, "hole": hole}));
            }
            "edit.origin.reset" => {
                self.engine("pcb.board.options", json!({"board": b, "origin": null}));
            }
            "pcb.route.unroute.all" => {
                self.engine_start("pcb.route.unroute", json!({"board": b}));
            }
            "pcb.route.unroute.net" => self.be_set_tool(Edit::UnrouteNet),
            "pcb.route.unroute.connection" => self.be_set_tool(Edit::UnrouteConnection),
            "pcb.route.unroute.component" => self.be_set_tool(Edit::UnrouteComponent),
            "pcb.place.pad" => self.be_set_tool(Edit::Pad),
            _ if let Some(kind) = Draw::from_command(command) => self.be_set_tool(Edit::Draw { kind, pts: vec![] }),
            "pcb.place.arc" => self.be_set_tool(Edit::Arc { centre: None, start: None }),
            "pcb.design.board_options" => {
                let o = self.be_board().and_then(|x| x.options.clone()).unwrap_or_default();
                let mm = o.mm.unwrap_or(self.units_mm);
                let grid = o.grid.unwrap_or_else(super::prefs::board_grid);
                let f = |c: Coord| super::panels::len_text(c, mm);
                (self.be.ox, self.be.oy) = (f(o.origin.x), f(o.origin.y));
                self.be.grid = f(grid);
                self.be.opts_nm = Some([grid, o.origin.x, o.origin.y]);
                self.be.stop = o.max_violations.unwrap_or(coppercraft_model::pcb::DEFAULT_MAX_VIOLATIONS).to_string();
                self.be.opts_open = true;
            }
            "pcb.design.board_shape.edit_board_shape" => self.be_set_tool(Edit::Shape { held: None }),
            "pcb.design.differential_pair.differential_pairs_editor" | "pcb.design.differential_pair.add_differential_pair" => self.be.pairs_open = true,
            _ => return false,
        }
        true
    }

    /// The net name of copper under `raw`.
    fn be_net_at(&self, raw: Point, tol: Coord) -> Option<String> {
        self.copper_net(raw, tol).flatten()
    }

    /// The SMD pad under `raw`, as "R1.2".
    fn be_pad_at(&self, raw: Point, tol: Coord) -> Option<String> {
        let b = self.be_board()?;
        let flip = b.flip();
        b.components.iter().flat_map(|c| c.footprint.items.iter().map(move |i| (c, view::placed_kind(c, &i.kind, flip, false)))).filter_map(|(c, k)| match k {
            pcb::Kind::Pad(p) if p.hole.is_none() && self.can_pick(p.layer) => {
                let d = p.at.distance(raw);
                (d <= (tol + p.size.x.max(p.size.y) / 2) as f64).then(|| (d, format!("{}.{}", c.designator, p.name)))
            }
            _ => None,
        }).min_by(|x, y| x.0.total_cmp(&y.0)).map(|x| x.1)
    }

    /// The last click of a Draw tool: run its engine command.
    fn draw_place(&mut self, b: usize, kind: Draw, pts: &[Point], layer: pcb::Layer, tol: Coord) {
        let l = self.layer_arg(layer);
        let w = self.be.arc_width.clone();
        let net = if layer.is_copper() { self.be_net_at(pts[0], tol) } else { None };
        let pt2 = |q: Point| json!([q.x, q.y]);
        let (id, p) = match (kind, pts) {
            (Draw::ArcEdge, [a, e]) => ("pcb.place.arc.arc_edge", json!({"board": b, "layer": l, "start": pt2(*a), "end": pt2(*e), "width": w, "net": net})),
            (Draw::ArcAnyAngle, [c, s, e]) => ("pcb.place.arc.arc_any_angle", json!({"board": b, "layer": l, "centre": pt2(*c), "start": pt2(*s), "end": pt2(*e), "width": w, "net": net})),
            (Draw::FullCircle, [c, e]) => ("pcb.place.arc.full_circle", json!({"board": b, "layer": l, "centre": pt2(*c), "edge": pt2(*e), "width": w, "net": net})),
            (Draw::KeepoutArc, [c, s, e]) => ("pcb.place.keepout.arc", json!({"board": b, "centre": pt2(*c), "radius": s.distance(*c).round() as Coord, "start": angle(*c, *s), "end": angle(*c, *e), "width": w})),
            (Draw::KeepoutCircle, [c, e]) => ("pcb.place.keepout.full_circle", json!({"board": b, "centre": pt2(*c), "radius": e.distance(*c).round() as Coord, "width": w})),
            (Draw::Slot, [a, e]) => {
                let mid = pt((a.x + e.x) / 2, (a.y + e.y) / 2);
                ("pcb.place.slot", json!({"board": b, "at": pt2(mid), "length": a.distance(*e).round() as Coord, "width": self.be.slot_width, "angle": angle(*a, *e), "plated": false}))
            }
            (Draw::TextFrame, [a, e]) => ("pcb.place.text_frame", json!({"board": b, "a": pt2(*a), "b": pt2(*e), "text": self.opts.text, "height": self.opts.text_height, "layer": l})),
            (Draw::Room, [a, e]) => ("pcb.place.room", json!({"board": b, "a": pt2(*a), "b": pt2(*e)})),
            _ => return,
        };
        self.engine_start(id, p);
    }

    /// A click with one of these tools. False when the tool is not one.
    pub(super) fn edit_tool_click(&mut self, raw: Point, at: Point, click: Click, tol: Coord) -> bool {
        let Tool::Edit(e) = self.tool.clone() else { return false };
        let Some(b) = self.board_index() else { return false };
        if click == Click::Right {
            self.tool = Tool::Select;
            return true;
        }
        if click != Click::Left {
            return true;
        }
        let layer = self.layers.get(self.active_layer).map_or(pcb::Layer::Copper(0), |l| l.id);
        match e {
            Edit::Pad => {
                let net = self.be.pad_net.clone().or_else(|| self.be_net_at(raw, tol));
                let hole = len(&self.be.pad_hole).filter(|h| *h > 0);
                let mut p = json!({"board": b, "at": [at.x, at.y], "size": [self.be.pad_size, self.be.pad_size], "shape": self.be.pad_shape, "net": net});
                match hole {
                    Some(h) => p["hole"] = json!(h),
                    None => p["layer"] = self.layer_arg(if layer.is_copper() { layer } else { pcb::Layer::Copper(0) }),
                }
                self.engine_start("pcb.place.pad", p);
            }
            Edit::Arc { centre: None, .. } => self.tool = Tool::Edit(Edit::Arc { centre: Some(at), start: None }),
            Edit::Arc { centre: Some(c), start: None } if at != c => self.tool = Tool::Edit(Edit::Arc { centre: Some(c), start: Some(at) }),
            Edit::Arc { centre: Some(c), start: Some(s) } => {
                let r = s.distance(c).round() as Coord;
                let net = if layer.is_copper() { self.be_net_at(s, tol) } else { None };
                let p = json!({"board": b, "layer": self.layer_arg(layer), "centre": [c.x, c.y], "radius": r, "start": angle(c, s), "end": angle(c, at), "width": self.be.arc_width, "net": net});
                self.engine_start("pcb.place.arc", p);
                self.tool = Tool::Edit(Edit::Arc { centre: None, start: None });
            }
            Edit::Arc { .. } => {}
            Edit::Draw { kind, mut pts } => {
                pts.push(at);
                if pts.len() < kind.clicks() {
                    self.tool = Tool::Edit(Edit::Draw { kind, pts });
                    return true;
                }
                self.draw_place(b, kind, &pts, layer, tol);
                self.tool = Tool::Edit(Edit::Draw { kind, pts: vec![] });
            }
            Edit::Origin => {
                self.engine("pcb.board.options", json!({"board": b, "origin": [at.x, at.y]}));
                self.tool = Tool::Select;
            }
            Edit::HiddenOrigin => {
                self.engine("pcb.tools.place_hidden_origin", json!({"board": b, "at": [at.x, at.y]}));
                self.tool = Tool::Select;
            }
            Edit::SelectNetByLayer => match self.be_net_at(raw, tol) {
                Some(net) => {
                    let l = if layer.is_copper() { layer } else { pcb::Layer::Copper(0) };
                    self.engine("pcb.tools.select_net_by_layer", json!({"board": b, "net": net, "layer": l}));
                    self.tool = Tool::Select;
                }
                None => self.messages.push(format!("{}: no copper on a net here", e.name())),
            },
            Edit::FanPad => match self.be_pad_at(raw, tol) {
                Some(pad) => {
                    self.engine_start("pcb.route.fanout.fan_out_pad", json!({"board": b, "pad": pad}));
                }
                None => self.messages.push("Fanout Pad: click an SMD pad".into()),
            },
            Edit::FanConnection => {
                self.engine_start("pcb.route.fanout.fan_out_connection", json!({"board": b, "at": [raw.x, raw.y]}));
            }
            Edit::SelectNet | Edit::UnrouteNet => match self.be_net_at(raw, tol) {
                Some(net) if e == Edit::SelectNet => {
                    self.engine("pcb.select.net", json!({"board": b, "net": net}));
                    self.tool = Tool::Select;
                }
                Some(net) => {
                    self.engine_start("pcb.route.unroute", json!({"board": b, "net": net}));
                }
                None => self.messages.push(format!("{}: no copper on a net here", e.name())),
            },
            Edit::UnrouteConnection => {
                let hit = self.board_find(raw, tol, |b, id| b.items.iter().any(|i| i.id.0 == id && matches!(i.kind, pcb::Kind::Track { .. } | pcb::Kind::Arc { .. } | pcb::Kind::Via(_))).then_some(id));
                match hit {
                    Some(id) => {
                        self.engine_start("pcb.route.unroute", json!({"board": b, "item": id}));
                    }
                    None => self.messages.push("Unroute Connection: click a track or via".into()),
                }
            }
            Edit::UnrouteComponent => {
                let des = self.board_find(raw, tol, |b, id| b.components.iter().find(|c| c.id.0 == id).map(|c| c.designator.clone()));
                match des {
                    Some(d) => {
                        self.engine_start("pcb.route.unroute", json!({"board": b, "component": d}));
                    }
                    None => self.messages.push("Unroute Component: click a component".into()),
                }
            }
            Edit::Shape { held: None } => {
                if let Some(held) = self.shape_handle(raw, tol) {
                    self.tool = Tool::Edit(Edit::Shape { held: Some(held) });
                }
            }
            Edit::Shape { held: Some((i, split)) } => {
                self.engine_start("pcb.outline.vertex", json!({"board": b, "index": i, "to": [at.x, at.y], "split": split}));
                self.tool = Tool::Edit(Edit::Shape { held: None });
            }
        }
        true
    }

    /// Delete while holding a corner of the board shape or of a polygon removes it. False when not holding one.
    pub(super) fn edit_tool_delete(&mut self) -> bool {
        if self.poly_delete() {
            return true;
        }
        let (Tool::Edit(Edit::Shape { held: Some((i, false)) }), Some(b)) = (&self.tool, self.board_index()) else { return false };
        let i = *i;
        self.engine_start("pcb.outline.vertex", json!({"board": b, "index": i, "delete": true}));
        self.tool = Tool::Edit(Edit::Shape { held: None });
        true
    }

    /// The live preview at the snapped cursor.
    pub(super) fn edit_tool_draw(&self, p: &egui::Painter, xf: &view::Xf, at: Point) {
        let Tool::Edit(e) = &self.tool else { return };
        let c = xf.p(at);
        let col = self.layers.get(self.active_layer).map_or(Color32::WHITE, |l| l.color);
        let cross = |col: Color32| {
            p.line_segment([c - egui::vec2(6.0, 0.0), c + egui::vec2(6.0, 0.0)], Stroke::new(1.0, col));
            p.line_segment([c - egui::vec2(0.0, 6.0), c + egui::vec2(0.0, 6.0)], Stroke::new(1.0, col));
        };
        match e {
            Edit::Pad => {
                let s = len(&self.be.pad_size).unwrap_or(1_600_000);
                let r = xf.len(s / 2).max(2.0);
                if self.be.pad_shape == "round" {
                    p.circle_filled(c, r, on_board(Color32::from_rgb(0xC0, 0xA0, 0x40)));
                } else {
                    p.rect_filled(egui::Rect::from_center_size(c, egui::vec2(2.0 * r, 2.0 * r)), 0.0, on_board(Color32::from_rgb(0xC0, 0xA0, 0x40)));
                }
                if let Some(h) = len(&self.be.pad_hole).filter(|h| *h > 0) {
                    p.circle_filled(c, xf.len(h / 2).max(1.0), view::palette().or_classic(view::palette().hole(), Color32::from_gray(0x30)));
                }
            }
            Edit::Arc { centre, start } => {
                cross(col);
                let w = xf.len(len(&self.be.arc_width).unwrap_or(250_000)).max(1.0);
                match (centre, start) {
                    (Some(ce), None) => {
                        p.line_segment([xf.p(*ce), c], Stroke::new(1.0, col));
                        p.circle_stroke(xf.p(*ce), xf.len(at.distance(*ce) as Coord), Stroke::new(1.0, col.gamma_multiply(0.5)));
                    }
                    (Some(ce), Some(s)) => {
                        let r = s.distance(*ce) as Coord;
                        let arc = coppercraft_model::geom::Arc::from_angles(*ce, r, angle(*ce, *s), angle(*ce, at));
                        let pts: Vec<egui::Pos2> = arc.flatten(r / 200 + 1).into_iter().map(|q| xf.p(q)).collect();
                        p.add(egui::Shape::line(pts, Stroke::new(w, col)));
                    }
                    _ => {}
                }
            }
            Edit::Draw { kind, pts } => {
                cross(col);
                let w = xf.len(len(&self.be.arc_width).unwrap_or(250_000)).max(1.0);
                let st = Stroke::new(w.min(6.0), col);
                match (kind, pts.as_slice()) {
                    (Draw::ArcEdge, [a]) => {
                        p.line_segment([xf.p(*a), c], Stroke::new(1.0, col));
                    }
                    (Draw::FullCircle | Draw::KeepoutCircle, [ce]) => { p.circle_stroke(xf.p(*ce), xf.len(at.distance(*ce) as Coord), st); }
                    (Draw::ArcAnyAngle | Draw::KeepoutArc, [ce]) => {
                        p.line_segment([xf.p(*ce), c], Stroke::new(1.0, col));
                        p.circle_stroke(xf.p(*ce), xf.len(at.distance(*ce) as Coord), Stroke::new(1.0, col.gamma_multiply(0.5)));
                    }
                    (Draw::ArcAnyAngle | Draw::KeepoutArc, [ce, s]) => {
                        let r = s.distance(*ce) as Coord;
                        let arc = coppercraft_model::geom::Arc::from_angles(*ce, r, angle(*ce, *s), angle(*ce, at));
                        let q: Vec<egui::Pos2> = arc.flatten(r / 200 + 1).into_iter().map(|q| xf.p(q)).collect();
                        p.add(egui::Shape::line(q, st));
                    }
                    (Draw::Slot, [a]) => {
                        p.line_segment([xf.p(*a), c], Stroke::new(xf.len(len(&self.be.slot_width).unwrap_or(1_000_000)).max(1.0), col.gamma_multiply(0.6)));
                    }
                    (Draw::TextFrame | Draw::Room, [a]) => {
                        p.rect_stroke(egui::Rect::from_two_pos(xf.p(*a), c), 0.0, Stroke::new(1.0, col), egui::StrokeKind::Middle);
                    }
                    _ => {}
                }
            }
            Edit::Origin => {
                cross(on_board(ORIGIN));
                p.circle_stroke(c, 7.0, Stroke::new(1.5, on_board(ORIGIN)));
            }
            Edit::Shape { held: Some((i, split)) } => {
                if let Some(b) = self.be_board() {
                    let n = b.outline.len();
                    let (before, after) = match (b.outline.get(*i), split) {
                        (Some(pcb::Edge::Line { a, b: q }), true) => (*a, *q),
                        (Some(pcb::Edge::Line { b: q, .. }), false) => match b.outline.get((i + n - 1) % n) {
                            Some(pcb::Edge::Line { a, .. }) => (*a, *q),
                            _ => (at, at),
                        },
                        _ => (at, at),
                    };
                    p.add(egui::Shape::line(vec![xf.p(before), c, xf.p(after)], Stroke::new(1.5, on_board(HANDLE))));
                }
                cross(on_board(HANDLE));
            }
            _ => cross(on_board(Color32::WHITE)),
        }
    }

    /// Edit Board Shape's handle at `raw`: the outline edge that starts at a corner, or the edge
    /// whose middle it is (true).
    pub(super) fn shape_handle(&self, raw: Point, tol: Coord) -> Option<(usize, bool)> {
        let near = |q: Point| q.distance(raw) <= (tol * 2) as f64;
        let outline = &self.be_board()?.outline;
        let corner = outline.iter().position(|e| matches!(e, pcb::Edge::Line { a, .. } if near(*a)));
        let edge = || outline.iter().position(|e| matches!(e, pcb::Edge::Line { a, b } if near(pt((a.x + b.x) / 2, (a.y + b.y) / 2))));
        corner.map(|i| (i, false)).or_else(|| Some((edge()?, true)))
    }

    /// Always on a board: the user origin marker, and the outline's handles while editing it.
    pub(super) fn edit_overlay(&self, p: &egui::Painter, xf: &view::Xf) {
        let Some(b) = self.be_board() else { return };
        if let Some(o) = b.options.as_ref().filter(|o| o.origin != Point::default() && !o.hidden && super::viewcmds::ORIGIN_MARKER.load(std::sync::atomic::Ordering::Relaxed)) {
            let c = xf.p(o.origin);
            p.circle_stroke(c, 7.0, Stroke::new(1.5, on_board(ORIGIN)));
            p.line_segment([c - egui::vec2(11.0, 0.0), c + egui::vec2(11.0, 0.0)], Stroke::new(1.5, on_board(ORIGIN)));
            p.line_segment([c - egui::vec2(0.0, 11.0), c + egui::vec2(0.0, 11.0)], Stroke::new(1.5, on_board(ORIGIN)));
        }
        if let Tool::Edit(Edit::Shape { held }) = &self.tool {
            for (i, e) in b.outline.iter().enumerate() {
                if let pcb::Edge::Line { a, b: q } = e {
                    let lit = held.is_some_and(|h| h.0 == i && !h.1);
                    let r = egui::Rect::from_center_size(xf.p(*a), egui::vec2(9.0, 9.0));
                    p.rect_filled(r, 0.0, if lit { Color32::WHITE } else { on_board(HANDLE) });
                    p.rect_stroke(r, 0.0, Stroke::new(1.0, Color32::BLACK), egui::StrokeKind::Outside);
                    p.circle_filled(xf.p(pt((a.x + q.x) / 2, (a.y + q.y) / 2)), 4.0, on_board(HANDLE).gamma_multiply(0.6));
                }
            }
        }
    }

    /// Properties for these tools. False when the tool is not one.
    pub(super) fn edit_tool_props(&mut self, ui: &mut egui::Ui) -> bool {
        let Tool::Edit(e) = self.tool.clone() else { return false };
        let mm = self.units_mm;
        let nets: Vec<String> = self.be_board().map(|b| b.nets.iter().map(|n| n.name.clone()).collect()).unwrap_or_default();
        let (title, next) = (e.name(), e.hint());
        let (s, opts) = (&mut self.be, &mut self.opts);
        tool_rows::panel(ui, title, next, |ui| match e {
            Edit::Pad => rows::section(ui, |ui| {
                tool_rows::length(ui, "Size", "The width and height of the pad", &mut s.pad_size, "", mm);
                tool_rows::length(ui, "Hole", "0 or empty makes a surface pad on the active layer", &mut s.pad_hole, "Surface", mm);
                rows::row(ui, "Shape", "The shape of the pad", |ui| {
                    let shown = SHAPES.iter().find(|x| x.0 == s.pad_shape).map_or("Round", |x| x.1);
                    rows::dropdown(ui, ui.available_width(), shown, |ui| {
                        for (k, label) in SHAPES {
                            if ui.selectable_label(s.pad_shape == k, label).clicked() {
                                s.pad_shape = k;
                            }
                        }
                    });
                });
                super::areas::net_row(ui, "be_pad_net", "The net the pad joins", "From copper under it", &mut s.pad_net, &nets);
            }),
            Edit::Draw { kind: Draw::TextFrame, .. } => rows::section(ui, |ui| {
                tool_rows::text(ui, "Text", "The text to place inside the frame", &mut opts.text, "", false);
                tool_rows::length(ui, "Height", "Height of the characters", &mut opts.text_height, "", mm);
            }),
            Edit::Draw { kind: Draw::Slot, .. } => rows::section(ui, |ui| {
                tool_rows::length(ui, "Width", "The width of the slot: the diameter of the cutter", &mut s.slot_width, "", mm);
            }),
            Edit::Draw { .. } | Edit::Arc { .. } => rows::section(ui, |ui| {
                tool_rows::length(ui, "Width", "The width of the line drawn", &mut s.arc_width, "", mm);
            }),
            _ => {}
        });
        true
    }

    /// Close Move Selection by X, Y. False when it was not open.
    pub(super) fn close_move_dialog(&mut self) -> bool {
        std::mem::take(&mut self.be.move_open)
    }

    /// The dialogs, and the board's grid and units, once a frame.
    pub(super) fn edit_windows(&mut self, ctx: &egui::Context) {
        let bi = self.board_index();
        if let Some(b) = bi {
            self.via_sync_board(b);
        }
        let opts = self.be_board().and_then(|b| b.options.clone());
        GRID.store(opts.as_ref().and_then(|o| o.grid).unwrap_or(0), Ordering::Relaxed);
        let now = bi.map(|i| (i, opts.as_ref().and_then(|o| o.mm)));
        if now != self.be.seen {
            if let Some((_, Some(mm))) = now {
                self.units_mm = mm;
            }
            self.be.seen = now;
        }
        if self.be.jump_go {
            self.be.jump_go = false;
            self.be_jump();
        }
        self.be_move_window(ctx);
        self.be_jump_window(ctx);
        self.be_options_window(ctx);
        self.be_pairs_window(ctx);
    }

    /// Move Selection by X, Y, driven from the keyboard: it opens in X with the value selected,
    /// Tab goes to Y, Enter moves and Esc closes (`handle_keys`, so Esc does not also deselect).
    fn be_move_window(&mut self, ctx: &egui::Context) {
        if !self.be.move_open {
            return;
        }
        let (mut go, mut cancel) = (false, false);
        let n = self.session.selection.len();
        let s = &mut self.be;
        let focus = std::mem::take(&mut s.move_focus);
        let shown = Popup { id: "move_selection", title: "Move Selection by X, Y", subtitle: "", size: Size::Small }.show(ctx, |ui, part| match part {
            Part::Body => {
                if n == 0 {
                    ui.label("Nothing is selected. Select the objects to move, then open this again.");
                } else {
                    ui.weak(format!("{n} selected object{}; a bare number is in the current units", if n == 1 { "" } else { "s" }));
                }
                egui::Grid::new("be_move_grid").num_columns(2).show(ui, |ui| {
                    for (label, value, first) in [("X offset", &mut s.dx, true), ("Y offset", &mut s.dy, false)] {
                        ui.label(label);
                        let mut field = egui::TextEdit::singleline(value).desired_width(120.0).show(ui);
                        if focus && first {
                            field.response.request_focus();
                        }
                        if focus && first || field.response.gained_focus() {
                            let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(value.chars().count()));
                            field.state.cursor.set_char_range(Some(all));
                            field.state.store(ui.ctx(), field.response.id);
                        }
                        ui.end_row();
                    }
                });
            }
            Part::Buttons => {
                go |= main_button(ui, "Move", n > 0).clicked();
                cancel |= button(ui, "Cancel").clicked();
            }
            Part::Status => {}
        });
        self.be.move_open = !shown.close && !cancel;
        if go || shown.enter && n > 0 {
            let unit = |t: &str| super::panels::with_unit(t, self.units_mm);
            let (dx, dy) = (unit(&self.be.dx), unit(&self.be.dy));
            self.engine_job("edit.move", json!({"dx": dx, "dy": dy}), |shell, moved| shell.be.move_open &= moved.is_none());
        }
    }

    /// Find the designator in the jump field on the board (or a sheet), select it and go there.
    pub(super) fn be_jump(&mut self) {
        let want = self.be.jump.trim().to_string();
        if let Some(b) = self.board_index() {
            match self.session.run("pcb.jump.component", json!({"board": b, "designator": want})) {
                Ok(v) => {
                    let r = self.session.project.boards.get(b).and_then(|x| x.components.iter().find(|c| Some(c.id.0) == v["id"].as_u64())).map(|c| view::footprint_box(c));
                    if let Some(r) = r {
                        self.pn_zoom_to(r.inflate(2_000_000));
                    }
                    (self.be.msg, self.be.jump_open) = (String::new(), false);
                }
                Err(e) => self.be.msg = e.to_string(),
            }
            return;
        }
        let hit = self.session.project.sheets.iter().enumerate().find_map(|(si, s)| {
            s.items.iter().find_map(|i| match &i.kind {
                sch::Kind::Component(c) if c.designator.eq_ignore_ascii_case(&want) => Some((si, i.id.0, view::component_box(c))),
                _ => None,
            })
        });
        match hit {
            Some((si, id, r)) => {
                if let Some(d) = self.docs.iter().position(|d| d.sheet() == Some(si)) {
                    self.active = d;
                }
                let _ = self.session.run("edit.select", json!({"items": [Sel::Sheet { sheet: si, id }]}));
                self.pn_zoom_to(r.inflate(5_000_000));
                (self.be.msg, self.be.jump_open) = (String::new(), false);
            }
            None => self.be.msg = format!("no component {want} on any sheet"),
        }
    }

    fn be_jump_window(&mut self, ctx: &egui::Context) {
        if !self.be.jump_open {
            return;
        }
        let (mut go, mut cancel) = (false, false);
        let s = &mut self.be;
        let shown = Popup { id: "jump_component", title: "Jump to Component", subtitle: "", size: Size::Small }.show(ctx, |ui, part| match part {
            Part::Body => {
                ui.horizontal(|ui| {
                    ui.label("Designator");
                    let r = ui.add(egui::TextEdit::singleline(&mut s.jump).desired_width(140.0).hint_text("U1"));
                    keep_focus(ui, &r);
                });
            }
            Part::Buttons => {
                go |= main_button(ui, "Jump", true).clicked();
                cancel |= button(ui, "Cancel").clicked();
            }
            Part::Status => {
                problem(ui, &s.msg);
            }
        });
        self.be.jump_open &= !shown.close && !cancel;
        if go || shown.enter {
            self.be_jump();
        }
    }

    fn be_options_window(&mut self, ctx: &egui::Context) {
        if !self.be.opts_open {
            return;
        }
        let Some(b) = self.board_index() else { return };
        let (mut apply, mut reset, mut cancel) = (false, false, false);
        let mut mm = self.units_mm;
        let s = &mut self.be;
        let shown = Popup { id: "board_options", title: "Board Options", subtitle: "", size: Size::Small }.show(ctx, |ui, part| match part {
            Part::Body => {
                egui::Grid::new("be_opts_grid").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                    ui.label("Units");
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut mm, true, "Metric (mm)");
                        ui.radio_value(&mut mm, false, "Imperial (mil)");
                    });
                    ui.end_row();
                    ui.label("Snap grid");
                    ui.add(egui::TextEdit::singleline(&mut s.grid).desired_width(120.0));
                    ui.end_row();
                    ui.label("Origin X");
                    ui.add(egui::TextEdit::singleline(&mut s.ox).desired_width(120.0));
                    ui.end_row();
                    ui.label("Origin Y");
                    ui.add(egui::TextEdit::singleline(&mut s.oy).desired_width(120.0));
                    ui.end_row();
                    ui.label("DRC: stop when violations found");
                    ui.add(egui::TextEdit::singleline(&mut s.stop).desired_width(120.0)).on_hover_text("How many violations Design Rule Check lists (0 lists all). Totals are always counted.");
                    ui.end_row();
                });
                ui.weak("Coordinates in the status bar are measured from the origin (Edit > Origin > Set).");
            }
            Part::Buttons => {
                apply |= main_button(ui, "OK", true).clicked();
                cancel |= button(ui, "Cancel").clicked();
                reset |= button(ui, "Reset Origin").clicked();
            }
            Part::Status => {
                problem(ui, &s.msg);
            }
        });
        if mm != self.units_mm {
            // Re-show the fields in the new units, keeping untouched values exact.
            let old = self.units_mm;
            let (g, x, y) = (
                opts_len(&self.be.grid, self.be.opts_nm.map(|e| e[0]), old),
                opts_len(&self.be.ox, self.be.opts_nm.map(|e| e[1]), old),
                opts_len(&self.be.oy, self.be.opts_nm.map(|e| e[2]), old),
            );
            self.be.opts_nm = Some([g, x, y]);
            let f = |c: Coord| super::panels::len_text(c, mm);
            (self.be.grid, self.be.ox, self.be.oy) = (f(g), f(x), f(y));
            self.units_mm = mm;
            if let Err(e) = super::prefs::set_units(mm) {
                self.messages.push(e);
            }
        }
        self.be.opts_open = !shown.close && !cancel;
        if reset {
            self.engine("pcb.board.options", json!({"board": b, "origin": null}));
            (self.be.ox, self.be.oy) = ("0".into(), "0".into());
            if let Some(n) = self.be.opts_nm.as_mut() {
                (n[1], n[2]) = (0, 0);
            }
        }
        if apply || shown.enter {
            let p = json!({
                "board": b,
                "units": if mm { "mm" } else { "mil" },
                "grid": opts_value(&self.be.grid, self.be.opts_nm.map(|e| e[0]), mm),
                "origin": [
                    opts_value(&self.be.ox, self.be.opts_nm.map(|e| e[1]), mm),
                    opts_value(&self.be.oy, self.be.opts_nm.map(|e| e[2]), mm),
                ],
            });
            let Ok(stop) = self.be.stop.trim().parse::<usize>() else {
                self.be.msg = "Stop when violations found: a whole number, 0 for all".into();
                return;
            };
            let mut p = p;
            p["max_violations"] = json!(stop);
            match self.session.run("pcb.board.options", p) {
                Ok(_) => {
                    self.rebuild_docs();
                    self.messages.push("Board Options saved".into());
                    (self.be.msg, self.be.opts_open) = (String::new(), false);
                }
                Err(e) => self.be.msg = e.to_string(),
            }
        }
    }

    fn be_pairs_window(&mut self, ctx: &egui::Context) {
        if !self.be.pairs_open {
            return;
        }
        let Some(bi) = self.board_index() else { return };
        let key = (self.session.edits, self.session.project_generation(), bi);
        let nets: Vec<String> = self.be_board().map(|b| b.nets.iter().map(|n| n.name.clone()).collect()).unwrap_or_default();
        let mut close = false;
        let mut run: Option<(&str, Value)> = None;
        let s = &mut self.be;
        let list = s.pairs.get(key, || self.session.run("pcb.diff_pair.set", json!({"board": bi})).ok().and_then(|v| v["pairs"].as_array().cloned()).unwrap_or_default());
        let shown = Popup { id: "differential_pairs", title: "Differential Pairs Editor", subtitle: "", size: Size::Large }.show(ctx, |ui, part| match part {
            Part::Body => {
                egui::Grid::new("be_pairs_grid").num_columns(5).striped(true).spacing([14.0, 4.0]).show(ui, |ui| {
                    for h in ["Name", "Positive", "Negative", "Source", ""] {
                        ui.strong(h);
                    }
                    ui.end_row();
                    for p in list {
                        let name = p["name"].as_str().unwrap_or("").to_string();
                        ui.label(&name);
                        ui.label(p["positive"].as_str().unwrap_or(""));
                        ui.label(p["negative"].as_str().unwrap_or(""));
                        let defined = p["defined"].as_bool().unwrap_or(false);
                        ui.weak(if defined { "Editor" } else { "Net names" });
                        if defined {
                            if ui.small_button("Delete").clicked() {
                                run = Some(("pcb.diff_pair.delete", json!({"board": bi, "name": name})));
                            }
                        } else if ui.small_button("Add").clicked() {
                            run = Some(("pcb.diff_pair.set", json!({"board": bi, "name": name, "positive": p["positive"], "negative": p["negative"]})));
                        }
                        ui.end_row();
                    }
                });
                if list.is_empty() {
                    ui.weak("No pairs yet. Nets named D+/D-, USB_P/USB_N or DP/DN are found by name.");
                }
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label("Name");
                    ui.add(egui::TextEdit::singleline(&mut s.pair[0]).desired_width(80.0));
                    for (k, salt) in [(1usize, "be_pos"), (2, "be_neg")] {
                        egui::ComboBox::from_id_salt(salt).width(110.0).selected_text(if s.pair[k].is_empty() { if k == 1 { "Positive net" } else { "Negative net" } } else { s.pair[k].as_str() }).show_ui(ui, |ui| {
                            for n in &nets {
                                ui.selectable_value(&mut s.pair[k], n.clone(), n);
                            }
                        });
                        if let Some(n) = super::net_pick::button(ui, salt) {
                            s.pair[k] = n;
                        }
                    }
                    if ui.add_enabled(!s.pair[1].is_empty() && !s.pair[2].is_empty(), egui::Button::new("Add Pair")).clicked() {
                        run = Some(("pcb.diff_pair.set", json!({"board": bi, "name": s.pair[0], "positive": s.pair[1], "negative": s.pair[2]})));
                    }
                });
                if ui.button("Create From Net Names").on_hover_text("Adds every pair whose nets are named like one").clicked() {
                    run = Some(("pcb.diff_pair.set", json!({"board": bi, "auto": true})));
                }
            }
            Part::Buttons => {
                close = button(ui, "Close").clicked();
            }
            Part::Status => {
                problem(ui, &s.msg);
            }
        });
        self.be.pairs_open = !shown.close && !close;
        if let Some((id, p)) = run {
            match self.engine(id, p) {
                Some(_) => (self.be.msg, self.be.pair) = (String::new(), Default::default()),
                None => self.be.msg = self.messages.last().cloned().unwrap_or_default(),
            }
        }
    }

    /// Dev hook from COPPERCRAFT_PANELS: `be:jump=U1`, `be:dx=1mm`, `be:dy=2mm`.
    pub(super) fn be_dev(&mut self, arg: &str) {
        match arg.split_once('=') {
            Some(("jump", d)) => {
                (self.be.jump, self.be.jump_open, self.be.jump_go) = (d.to_string(), true, true);
            }
            Some(("dx", v)) => self.be.dx = v.to_string(),
            Some(("dy", v)) => self.be.dy = v.to_string(),
            _ => self.messages.push(format!("be: unknown dev hook {arg}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn angles_run_counter_clockwise_from_x() {
        use coppercraft_model::geom::pt;
        assert_eq!(super::angle(pt(0, 0), pt(10, 0)), 0.0);
        assert_eq!(super::angle(pt(0, 0), pt(0, 10)), 90.0);
        assert_eq!(super::angle(pt(0, 0), pt(0, -10)), 270.0);
    }

    /// E, M, X (or M, X) typed on a sheet and on a board opens the dialog in X; typed offsets, Tab and Enter
    /// move the selection exactly, as one undo step; Esc changes nothing.
    #[test]
    fn e_m_x_moves_the_selection_from_the_keyboard() {
        use super::super::keys::Keys;
        use super::super::{DocKind, Shell};
        use coppercraft_engine::Sel;
        use egui::{Event, Key, Modifiers};
        use serde_json::json;
        const ID: &str = "edit.move.move_selection_by_x_y";
        let ctx = egui::Context::default();
        let mut s = Shell::new(&ctx, None);
        s.set_keymap(Keys::altium().base);
        s.home.active = false;
        for c in [("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "3000mil"], "designator": "R1"})), ("pcb.outline.rect", json!({"a": [0, 0], "b": ["60mm", "30mm"]})), ("pcb.place.footprint", json!({"part": "RES-0603", "at": ["10mm", "10mm"], "designator": "R7"}))] {
            s.session.run(c.0, c.1).unwrap();
        }
        let key = |k: Key| Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        let frame = |s: &mut Shell, events: Vec<Event>| {
            // Each key is let go again, or egui takes its next press for auto-repeat.
            let mut events = events;
            let up: Vec<Event> = events.iter().filter_map(|e| match e {
                Event::Key { key, .. } => Some(Event::Key { key: *key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE }),
                _ => None,
            }).collect();
            events.extend(up);
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                s.handle_keys(ui.ctx());
                s.edit_windows(ui.ctx());
            });
            out.textures_delta.clear();
        };
        // A letter arrives as its key and its text in one frame.
        let typed = |k: Key, t: &str| vec![key(k), Event::Text(t.into())];
        for kind in [DocKind::Schematic, DocKind::Pcb] {
            s.active = s.docs.iter().position(|d| d.kind == kind).expect("a document of each kind");
            let sel = match kind {
                DocKind::Schematic => Sel::Sheet { sheet: 0, id: s.session.project.sheets[0].items.last().unwrap().id.0 },
                _ => Sel::Board { board: 0, id: s.session.project.boards[0].components[0].id.0 },
            };
            s.session.run("edit.select", json!({"items": [sel]})).unwrap();
            frame(&mut s, vec![]);
            let at = |s: &Shell| match kind {
                DocKind::Schematic => match &s.session.project.sheets[0].items.last().unwrap().kind {
                    coppercraft_model::sch::Kind::Component(c) => c.placement.at,
                    _ => unreachable!(),
                },
                _ => s.session.project.boards[0].components[0].placement.at,
            };
            let start = at(&s);
            let open = |s: &mut Shell| {
                for (k, t) in [(Key::E, "e"), (Key::M, "m"), (Key::X, "x")] {
                    frame(s, typed(k, t));
                }
                frame(s, vec![]);
                assert!(s.be.move_open, "{kind:?}: E,M,X opens the dialog");
                assert!(ctx.egui_wants_keyboard_input(), "{kind:?}: the cursor is in X");
            };

            open(&mut s);
            frame(&mut s, vec![Event::Text("7mm".into())]);
            frame(&mut s, vec![key(Key::Escape)]);
            frame(&mut s, vec![]);
            assert!(!s.be.move_open, "{kind:?}: Esc closes");
            assert_eq!(at(&s), start, "{kind:?}: Esc moves nothing");
            assert_eq!(s.session.selection, vec![sel], "{kind:?}: Esc keeps the selection");

            // The last values are selected, so typing replaces them.
            open(&mut s);
            frame(&mut s, vec![Event::Text("2mm".into())]);
            frame(&mut s, vec![key(Key::Tab)]);
            frame(&mut s, vec![]);
            frame(&mut s, vec![Event::Text("-100mil".into())]);
            frame(&mut s, vec![key(Key::Enter)]);
            assert!(!s.be.move_open, "{kind:?}: Enter moves and closes");
            assert_eq!(at(&s), coppercraft_model::geom::pt(start.x + 2_000_000, start.y - 2_540_000), "{kind:?}");
            s.session.run("edit.undo", json!({})).unwrap();
            assert_eq!(at(&s), start, "{kind:?}: one undo takes the move back");
            // Enter in a field elsewhere is not the dialog's.
            open(&mut s);
            let mut other = String::new();
            for (grab, events) in [(true, vec![]), (false, vec![]), (false, vec![key(Key::Enter)])] {
                let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                    let field = ui.text_edit_singleline(&mut other);
                    if grab {
                        field.request_focus();
                    }
                    s.handle_keys(ui.ctx());
                    s.edit_windows(ui.ctx());
                });
                out.textures_delta.clear();
            }
            assert!(s.be.move_open, "{kind:?}: Enter elsewhere leaves the dialog open");
            assert_eq!(at(&s), start, "{kind:?}: Enter elsewhere moves nothing");
            frame(&mut s, vec![key(Key::Escape)]);
            frame(&mut s, vec![]);
            // Enter straight after opening moves by the last values, and so does Enter on Move.
            for tabs in [0, 2] {
                open(&mut s);
                for _ in 0..tabs {
                    frame(&mut s, vec![key(Key::Tab)]);
                    frame(&mut s, vec![]);
                }
                frame(&mut s, vec![key(Key::Enter)]);
                assert!(!s.be.move_open, "{kind:?}: Enter after {tabs} tabs closes");
                assert_eq!(at(&s), coppercraft_model::geom::pt(start.x + 2_000_000, start.y - 2_540_000), "{kind:?} after {tabs} tabs");
                s.session.run("edit.undo", json!({})).unwrap();
                frame(&mut s, vec![]);
            }
            // M,X is the short chord for the same dialog.
            for (k, t) in [(Key::M, "m"), (Key::X, "x")] {
                frame(&mut s, typed(k, t));
            }
            assert!(s.be.move_open, "{kind:?}: M,X opens the dialog");
            frame(&mut s, vec![]);
            frame(&mut s, vec![key(Key::Escape)]);
            assert!(!s.be.move_open, "{kind:?}");
        }
        // The menu underlines the same letters.
        for menus in [&s.ui.sch_menus, &s.ui.pcb_menus] {
            fn path<'a>(ns: &'a [super::super::outline::Node]) -> Option<&'a str> {
                ns.iter().find_map(|n| if n.command.as_deref() == Some(ID) { n.attr("path") } else { path(&n.children) })
            }
            assert_eq!(path(menus), Some("E,M,X"));
        }
    }

    /// Text Frame's Properties take the text and height it places, not the line Width.
    #[test]
    fn text_frame_properties_show_its_text_and_height() {
        use super::super::popout::fake;
        use super::super::{DocKind, Shell};
        let ctx = fake::context();
        let mut s = Shell::new(&ctx, None);
        s.home.active = false;
        s.units_mm = true;
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).unwrap();
        s.dispatch("pcb.place.text_frame");
        let seen = fake::pass(&ctx, vec![], |ui| { s.edit_tool_props(ui); }).0;
        let shown: Vec<&str> = seen.iter().map(|t| t.0.as_str()).collect();
        assert!(shown.contains(&"Text") && shown.contains(&"Height"), "Text and Height are shown: {shown:?}");
        assert!(!shown.contains(&"Width"), "the unused Width is gone: {shown:?}");
        assert!(shown.contains(&"TEXT") && shown.contains(&"1mm"), "the frame's text and height are shown: {shown:?}");
    }

    /// Board Options OK keeps an untouched metric grid and origin exact when shown in mil.
    #[test]
    fn board_options_ok_keeps_untouched_grid_and_origin_exact() {
        use super::super::popout::fake;
        use super::super::{DocKind, Shell};
        use coppercraft_model::geom::pt;
        let ctx = fake::context();
        let mut s = Shell::new(&ctx, None);
        s.home.active = false;
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).unwrap();
        s.units_mm = true;
        s.session.run("pcb.board.options", json!({"board": 0, "grid": "0.1mm", "origin": ["0.1mm", "2.5mm"], "units": "mm"})).unwrap();
        let frame = |s: &mut Shell, events: Vec<egui::Event>| fake::pass(&ctx, events, |ui| s.edit_windows(ui.ctx())).0;
        let center = |seen: &[(String, egui::Rect)], what: &str| seen.iter().find(|t| t.0 == what).unwrap_or_else(|| panic!("no {what} in {seen:?}")).1.center();
        let click = |s: &mut Shell, what: &str| {
            frame(s, vec![]);
            let seen = frame(s, vec![]);
            let at = center(&seen, what);
            for events in fake::click(at) {
                frame(s, events);
            }
        };
        s.dispatch("pcb.design.board_options");
        assert!(s.be.opts_open);
        click(&mut s, "Imperial (mil)");
        click(&mut s, "OK");
        assert!(!s.be.opts_open, "OK closes: {}", s.be.msg);
        let o = s.session.project.boards[0].options.as_ref().expect("options saved");
        assert_eq!(o.grid, Some(100_000), "the untouched grid stays 0.1 mm");
        assert_eq!(o.origin, pt(100_000, 2_500_000), "the untouched origin stays exact");
        assert_eq!(o.mm, Some(false), "the units changed to mil");
        // Opened in mil and accepted without edits, the grid and origin stay exact too.
        s.dispatch("pcb.design.board_options");
        click(&mut s, "OK");
        assert!(!s.be.opts_open);
        let o = s.session.project.boards[0].options.as_ref().expect("options saved");
        assert_eq!(o.grid, Some(100_000));
        assert_eq!(o.origin, pt(100_000, 2_500_000));
    }

    /// Slot places at the Width in its Properties, not the Hole tool's diameter.
    #[test]
    fn slot_takes_its_width_from_properties() {
        use super::super::tools::Click;
        use super::super::{DocKind, Shell};
        use coppercraft_model::geom::pt;
        use coppercraft_model::pcb;
        let mut s = Shell::new(&egui::Context::default(), None);
        s.home.active = false;
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).unwrap();
        s.dispatch("pcb.place.slot");
        s.be.slot_width = "1.5mm".into();
        s.tool_click(pt(10_000_000, 10_000_000), Click::Left, 1_000);
        s.tool_click(pt(14_000_000, 10_000_000), Click::Left, 1_000);
        let pad = s.session.project.boards[0].items.iter().find_map(|i| match &i.kind {
            pcb::Kind::Pad(p) if p.hole.as_ref().is_some_and(|h| h.slot.is_some()) => Some(p),
            _ => None,
        }).expect("a slot was placed");
        let hole = pad.hole.as_ref().expect("a slot has a hole");
        assert_eq!(hole.diameter, 1_500_000, "the slot width is the one in Properties");
        assert_eq!(hole.slot, Some(4_000_000));
    }

    /// J,C: a designator in the jump field selects the part (any case), zooms to it and closes the prompt.
    #[test]
    fn jump_to_component_selects_the_part_on_a_sheet_and_on_the_board() {
        use super::super::{DocKind, Shell};
        use serde_json::json;
        let mut s = Shell::new(&egui::Context::default(), None);
        for c in [("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "3000mil"], "designator": "R1"})), ("pcb.update_from_schematic", json!({}))] {
            let _ = s.session.run(c.0, c.1);
        }
        for kind in [DocKind::Schematic, DocKind::Pcb] {
            s.active = s.docs.iter().position(|d| d.kind == kind).expect("a document of each kind");
            s.dispatch("edit.jump.jump_to_component");
            assert!(s.be.jump_open);
            s.be.jump = " r1 ".into();
            s.be_jump();
            assert!(!s.be.jump_open && s.be.msg.is_empty(), "{kind:?}: {}", s.be.msg);
            assert!(!s.session.selection.is_empty(), "{kind:?}: R1 is selected");
            s.be.jump = "NOPE9".into();
            s.be.jump_open = true;
            s.be_jump();
            assert!(s.be.jump_open && !s.be.msg.is_empty(), "an unknown designator keeps the prompt open and says why");
        }
    }
}
