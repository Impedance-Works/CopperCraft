//! The View menu's zooms, picks and toggles (50% to 400%, Area, Around Point, Selected Objects,
//! Pan, Refresh, Full Screen, Status Bar, Grids, Connections, Highlight Nets, Show Pad Numbers,
//! Net Names and Origin Marker), the Project menu's document items (Compile Document, Add New,
//! Remove from Project, Project Options, Version Control Diff and Revert) and the File menu's
//! Save Copy As, Close All Documents, Clear Recent Documents, Import Altium and Export KiCad.
//! Views never change the design; the project items go through engine commands.

use super::dialog::{Part, Popup, Size, button, take_enter};
use super::part_wizard::mils;
use super::recovery::After;
use super::{DocKind, Shell, prefs};
use crate::view;
use coppercraft_model::geom::{Coord, Point};
use egui::{Color32, Pos2, Stroke, pos2, vec2};
use serde_json::json;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{LazyLock, Mutex, MutexGuard};

/// View > Grids > Toggle Snap Grid on a schematic: off, objects follow the cursor freely.
static SHEET_SNAP: AtomicBool = AtomicBool::new(true);
/// View > Show Origin Marker: the board's user origin cross.
pub(super) static ORIGIN_MARKER: AtomicBool = AtomicBool::new(true);

/// The step schematic tools snap to: the sheet grid, or 1 nm with Toggle Snap Grid off.
pub(super) fn sheet_step() -> Coord {
    if SHEET_SNAP.load(Relaxed) { prefs::sheet_grid() } else { 1 }
}

/// Whether schematic tools snap to the sheet grid.
pub(super) fn sheet_snap_on() -> bool {
    SHEET_SNAP.load(Relaxed)
}

pub(super) fn set_sheet_snap(on: bool) {
    SHEET_SNAP.store(on, Relaxed);
}

/// A view command waiting for clicks on the canvas.
#[derive(Clone, Copy, PartialEq)]
enum Pick {
    /// Two corners.
    Area,
    /// The centre, then a corner.
    AroundPoint,
    /// The point to centre on.
    Pan,
    /// Nets to highlight, until Esc or a right click.
    Highlight,
    /// Nets whose connection lines show (true) or hide, until Esc or a right click.
    Net(bool),
    /// Components whose nets' connection lines show (true) or hide, until Esc or a right click.
    Component(bool),
}

#[derive(Default)]
struct View {
    pick: Option<Pick>,
    first: Option<Point>,
    /// The canvas rectangle of the last frame, for zooms worked out away from it.
    canvas: Option<egui::Rect>,
    no_status: bool,
    full_screen: bool,
    /// Connection lines: all hidden (`conn_off`) or all shown, except the nets in `conn_except`.
    conn_off: bool,
    conn_except: BTreeSet<String>,
    grid_win: bool,
    snap_win: bool,
    grid_text: String,
}

#[cfg(not(test))]
static VIEW: LazyLock<Mutex<View>> = LazyLock::new(Default::default);

// Tests running side by side keep their own.
#[cfg(test)]
thread_local!(static VIEW: &'static Mutex<View> = Box::leak(Box::default()));

fn vw() -> MutexGuard<'static, View> {
    #[cfg(test)]
    let view = VIEW.with(|v| *v);
    #[cfg(not(test))]
    let view = &VIEW;
    view.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether the waiting command, if it takes two points, has its first.
pub fn two_point() -> Option<bool> {
    let v = vw();
    matches!(v.pick, Some(Pick::Area | Pick::AroundPoint)).then_some(v.first.is_some())
}

/// Back to waiting for the first point.
pub fn drop_first() {
    vw().first = None;
}

/// Whether Zoom Area, Pan, Highlight Nets and the like wait for a click on the canvas.
pub fn picking() -> bool {
    vw().pick.is_some()
}

/// Stop waiting for clicks. False when nothing waited.
pub fn stop() -> bool {
    let mut v = vw();
    v.first = None;
    v.pick.take().is_some()
}

/// Whether the connection lines of net `name` show (View > Connections).
fn conn_shown(v: &View, name: Option<&str>) -> bool {
    // A net in `conn_except` goes against the default, which `conn_off` flips.
    v.conn_off == name.is_some_and(|n| v.conn_except.contains(n))
}

/// The status bar shows (View > Status Bar).
pub(super) fn status_shown() -> bool {
    !vw().no_status
}

/// Draw the ratsnest of `b`, leaving out the nets View > Connections hid.
pub(super) fn draw_rats(p: &egui::Painter, xf: &view::Xf, b: &coppercraft_model::pcb::Board, rats: &[coppercraft_drc::Rat]) {
    let v = vw();
    if !v.conn_off && v.conn_except.is_empty() {
        return super::checks::draw_rats(p, xf, rats);
    }
    let shown: Vec<coppercraft_drc::Rat> = rats.iter().filter(|r| conn_shown(&v, b.net_name(r.net))).copied().collect();
    drop(v);
    super::checks::draw_rats(p, xf, &shown);
}

impl Shell {
    /// Commands this file owns; false for anything else.
    pub(super) fn view_cmd(&mut self, command: &str) -> bool {
        let pcb = self.kind() == DocKind::Pcb;
        let start = |pick: Pick, msgs: &mut super::msgs::Msgs, hint: &str| {
            let mut v = vw();
            (v.pick, v.first) = (Some(pick), None);
            msgs.push(format!("{hint} (Esc or right-click to stop)"));
        };
        match command {
            "view.50" | "view.100" | "view.200" | "view.400" => {
                let pct: f32 = command["view.".len()..].parse().unwrap_or(100.0);
                if let Some(d) = self.docs.get_mut(self.active) {
                    // 100% is true size on a 96 dpi screen: a mil is 0.096 points.
                    (d.zoom, d.fit) = (0.096 * pct / 100.0, None);
                }
            }
            "view.area" => start(Pick::Area, &mut self.messages, "Zoom Area: click two corners, or drag from one to the other"),
            "view.around_point" => start(Pick::AroundPoint, &mut self.messages, "Zoom Around Point: click the center, then a corner"),
            "view.pan" => match self.cursor_mils {
                // From a shortcut over the canvas, centre on the cursor at once, as Altium does.
                Some(at) => self.vw_centre(at),
                None => start(Pick::Pan, &mut self.messages, "Pan: click the point to centre"),
            },
            "view.selected_objects" => match coppercraft_engine::commands::selection_extent(&self.session) {
                Some(r) => {
                    let r = r.inflate(1_270_000);
                    self.vw_zoom_to(mils(r.min), mils(r.max));
                }
                None => self.messages.push("Zoom Selected: select something first".into()),
            },
            "view.refresh" => {
                self.board_cache = Default::default();
                self.sheet_cache = Default::default();
                self.rats = Default::default();
            }
            "view.full_screen" => vw().full_screen = true,
            "view.status_bar" => {
                let mut v = vw();
                v.no_status = !v.no_status;
            }
            "view.frame_times" => {
                let on = !prefs::frame_times();
                match prefs::set_frame_times(on) {
                    Ok(()) => self.messages.push(format!("Frame times {}", if on { "on" } else { "off" })),
                    Err(e) => self.messages.push(e),
                }
            }
            "view.grids.cycle_snap_grid" => {
                let sheet = !pcb;
                let steps = prefs::grid_steps(sheet);
                let now = if sheet { prefs::sheet_grid() } else { prefs::board_grid() };
                let next = steps.iter().position(|g| g.0 == now).map_or(steps[0].0, |i| steps[(i + 1) % steps.len()].0);
                self.vw_set_grid(next);
            }
            "view.grids.toggle_visible_grid" => {
                let on = if pcb { super::board_props::toggle_visible() } else { { let on = !super::prefs::sheet_grid_visible(); let _ = super::prefs::set_sheet_grid_visible(on); on} };
                self.messages.push(format!("Visible grid {}", if on { "on" } else { "off" }));
            }
            // Shift+E on a board, as Altium's electrical grid key: Snap To Objects.
            "view.grids.toggle_electrical_grid" if pcb => {
                let on = super::board_props::toggle_snap_objects();
                self.messages.push(format!("Snap to objects {}", if on { "on" } else { "off" }));
            }
            "view.grids.toggle_snap_grid" => {
                let on = if pcb { super::board_props::toggle_snap_grids() } else { !SHEET_SNAP.fetch_xor(true, Relaxed) };
                self.messages.push(format!("Snap to grid {}", if on { "on" } else { "off" }));
            }
            "view.grid_menu" | "view.grids.set_snap_grid" | "view.grids.set_global_snap_grid" => {
                let mut v = vw();
                v.grid_win = true;
                v.grid_text.clear();
            }
            "view.grids.grid_manager" => self.show_panel("view.panel.properties"),
            "view.snap.options" => {
                let mut v = vw();
                v.snap_win = !v.snap_win;
            }
            "view.snap.toggle_axes" => {
                let on = super::board_props::toggle_snap_axes();
                self.messages.push(format!("Snap to axes {}", if on { "on" } else { "off" }));
            }
            "view.view_configuration" => self.show_panel("view.panel.view_configuration"),
            "view.highlight_nets" => start(Pick::Highlight, &mut self.messages, "Highlight Nets: click copper or a wire of the net"),
            "view.clear_highlights" => self.set_net_hl(None),
            "view.show_net_names" => {
                let flags = [&view::SHOW_PAD_NETS, &view::SHOW_VIA_NETS, &view::SHOW_TRACK_NETS];
                let on = !flags.iter().any(|f| f.load(Relaxed));
                flags.iter().for_each(|f| f.store(on, Relaxed));
                self.messages.push(format!("Net names {}", if on { "shown" } else { "hidden" }));
            }
            "view.show_pad_numbers" | "view.show_origin_marker" => {
                let (flag, what) = match command {
                    "view.show_pad_numbers" => (&view::SHOW_PAD_NUMBERS, "Pad numbers"),
                    _ => (&ORIGIN_MARKER, "Origin marker"),
                };
                let on = !flag.fetch_xor(true, Relaxed);
                self.messages.push(format!("{what} {}", if on { "shown" } else { "hidden" }));
            }
            "view.connections.show_all" | "view.connections.hide_all" => {
                let mut v = vw();
                (v.conn_off, v.conn_except) = (command.ends_with("hide_all"), BTreeSet::new());
            }
            "view.connections.show_net" | "view.connections.hide_net" => {
                let show = command.ends_with("show_net");
                start(Pick::Net(show), &mut self.messages, if show { "Show Net: click copper of the net" } else { "Hide Net: click copper of the net" });
            }
            "view.connections.show_component_nets" | "view.connections.hide_component_nets" => {
                let show = command.contains("show");
                start(Pick::Component(show), &mut self.messages, if show { "Show Component Nets: click a component" } else { "Hide Component Nets: click a component" });
            }
            "project.compile_document" => self.run_erc(),
            "project.add_new_to_project.schematic" => self.add_document(DocKind::Schematic),
            "project.add_new_to_project.pcb" => self.add_document(DocKind::Pcb),
            "project.remove_from_project" => self.vw_remove_document(),
            "project.delete_file" => self.vw_delete_file(),
            "project.add_existing_to_project" => {
                let mut dlg = crate::shell::dialog::FileDialog::new().set_title("Sheet, board, project or library to add to this one").add_filter("CopperCraft document or library", &["ccsch", "ccpcb", "ccprj", "cclib"]);
                if let Some(dir) = self.session.path.as_deref().and_then(|p| p.parent()) {
                    dlg = dlg.set_directory(dir);
                }
                if let Some(path) = dlg.pick_file() {
                    self.engine_start("project.add_existing_to_project", json!({"path": path}));
                }
            }
            "project.project_options" | "sch.tools.net_identifier_scope" => self.project_options_open(None),
            "project.version_control.diff" => self.compare_start("HEAD"),
            "project.version_control.revert" => {
                if self.session.path.is_none() {
                    self.messages.push("Revert: save the project first; an unsaved project has no revision to go back to".into());
                } else {
                    self.confirm(super::recovery::Confirm {
                        title: "Revert",
                        text: "Throw away every change since the last saved revision? Changed and deleted files are put back, in the project's folder; other files in the same git repository are left alone. This cannot be undone.".into(),
                        yes: "Revert",
                        run: ("vcs.discard", json!({})),
                        reload: None,
                        other: None,
                        then: None,
                    });
                }
            }
            "app.save_copy_as" => {
                let name = format!("{} copy.ccprj", self.session.project.name);
                if let Some(path) = crate::shell::dialog::FileDialog::new().set_title("Save a copy of the project (you keep working on this one)").add_filter("CopperCraft project", &["ccprj"]).set_file_name(name).save_file() {
                    let path = copy_destination(self.session.path.as_deref(), path);
                    self.engine_start("project.save_copy", json!({"path": path, "overwrite": super::file_menu::confirmed(&path)}));
                }
            }
            "app.recent_documents.clear_recent_documents" => self.home.clear_recent(),
            "app.import.altium" => {
                if let Some(path) = crate::shell::dialog::FileDialog::new().set_title("Altium project or document to import").add_filter("Altium design", &["PrjPcb", "SchDoc", "PcbDoc"]).pick_file() {
                    self.guard(After::Open(path));
                }
            }
            "app.import.kicad_project" => {
                if let Some(path) = crate::shell::dialog::FileDialog::new().set_title("KiCad project, board or top sheet to import").add_filter("KiCad project", &super::project_open::KICAD).pick_file() {
                    self.guard(After::Open(path));
                }
            }
            "app.export.kicad" => self.export_open(&super::export_window::KINDS[0], json!({})),
            _ => return false,
        }
        true
    }

    fn vw_centre(&mut self, at: Pos2) {
        if let Some(d) = self.docs.get_mut(self.active) {
            (d.centre, d.fit) = (at, None);
        }
    }

    /// Zoom so the box from `min` to `max` (mils) fills the canvas.
    fn vw_zoom_to(&mut self, min: Pos2, max: Pos2) {
        let size = vw().canvas.map_or(vec2(1200.0, 800.0), |r| r.size());
        let Some(d) = self.docs.get_mut(self.active) else { return };
        let e = vec2((max.x - min.x).abs().max(1.0), (max.y - min.y).abs().max(1.0));
        d.zoom = ((size.x / e.x).min(size.y / e.y) * 0.96).clamp(0.005, 50.0);
        (d.centre, d.fit) = (pos2((min.x + max.x) / 2.0, (min.y + max.y) / 2.0), None);
    }

    /// The snap grid of the active editor: a board with its own grid (Board Options) keeps it
    /// there, otherwise the preferences hold it.
    pub(super) fn vw_set_grid(&mut self, nm: Coord) {
        let pcb = self.kind() == DocKind::Pcb;
        match self.board_index().filter(|_| pcb && super::board_edit::grid().is_some()) {
            Some(b) => {
                self.engine("pcb.board.options", json!({"board": b, "grid": nm}));
            }
            None => {
                if let Err(e) = prefs::set_grid(!pcb, nm) {
                    self.messages.push(e);
                }
            }
        }
        self.messages.push(format!("Snap grid {}", prefs::grid_label(nm)));
    }

    /// While a view pick is running, it takes the canvas clicks. False when none is.
    pub(super) fn view_frame(&mut self, resp: &egui::Response, p: &egui::Painter, xf: view::Xf) -> bool {
        vw().canvas = Some(resp.rect);
        if !picking() {
            return false;
        }
        let raw = self.dev.cursor.or_else(|| resp.hover_pos().map(|s| xf.world(s)));
        let tol = (6.0 / xf.zoom * view::NM_PER_MIL) as Coord;
        if self.two_points() {
            self.canvas_drag(resp, &xf, raw, tol);
        }
        if self.right_clicked(resp) {
            stop();
            return true;
        }
        let (pick, first) = {
            let v = vw();
            (v.pick, v.first)
        };
        // A drag just ended the command.
        let Some(pick) = pick else { return true };
        let ink = self.canvas_ink(Color32::from_rgb(0xFF, 0xE0, 0x40));
        if let (Some(a), Some(b)) = (first, raw) {
            let (lo, hi) = match pick {
                Pick::AroundPoint => {
                    let (dx, dy) = ((b.x - a.x).abs(), (b.y - a.y).abs());
                    (Point { x: a.x - dx, y: a.y - dy }, Point { x: a.x + dx, y: a.y + dy })
                }
                _ => (a, b),
            };
            p.rect_stroke(egui::Rect::from_two_pos(xf.p(lo), xf.p(hi)), 0.0, Stroke::new(1.0, ink), egui::StrokeKind::Middle);
        }
        if let Some(q) = raw {
            let c = xf.p(q);
            p.line_segment([c - vec2(8.0, 0.0), c + vec2(8.0, 0.0)], Stroke::new(1.0, ink));
            p.line_segment([c - vec2(0.0, 8.0), c + vec2(0.0, 8.0)], Stroke::new(1.0, ink));
        }
        if let Some(q) = raw.filter(|_| resp.clicked()) {
            self.view_click(q, tol);
        }
        true
    }

    /// A click for the view command that waits for one.
    pub(super) fn view_click(&mut self, q: Point, tol: Coord) {
        let (pick, first) = {
            let v = vw();
            (v.pick, v.first)
        };
        let Some(pick) = pick else { return };
        let done = |first: Option<Point>| {
            let mut v = vw();
            (v.pick, v.first) = (None, first);
        };
        match (pick, first) {
            (Pick::Area | Pick::AroundPoint, None) => vw().first = Some(q),
            (Pick::Area, Some(a)) => {
                done(None);
                self.vw_zoom_to(mils(a), mils(q));
            }
            (Pick::AroundPoint, Some(a)) => {
                done(None);
                let (dx, dy) = ((q.x - a.x).abs().max(1), (q.y - a.y).abs().max(1));
                self.vw_zoom_to(mils(Point { x: a.x - dx, y: a.y - dy }), mils(Point { x: a.x + dx, y: a.y + dy }));
            }
            (Pick::Pan, _) => {
                done(None);
                self.vw_centre(mils(q));
            }
            (Pick::Highlight, _) => match self.net_at(q, tol) {
                Some(net) => self.set_net_hl(Some(net)),
                None => self.messages.push("Highlight Nets: no net there".into()),
            },
            (Pick::Net(show), _) => match self.net_at(q, tol) {
                Some(net) => self.vw_show_nets([net], show),
                None => self.messages.push("no net there".into()),
            },
            (Pick::Component(show), _) => {
                let Some(b) = self.board_index().and_then(|i| self.session.project.boards.get(i)) else { return };
                match b.components.iter().rev().find(|c| coppercraft_model::outline::component_near(c, q, tol)) {
                    Some(c) => {
                        let nets: BTreeSet<String> = c.footprint.items.iter().filter_map(|i| i.net.and_then(|n| b.net_name(n))).map(str::to_string).collect();
                        self.vw_show_nets(nets, show);
                    }
                    None => self.messages.push("no component there".into()),
                }
            }
        }
    }

    fn vw_show_nets(&mut self, nets: impl IntoIterator<Item = String>, show: bool) {
        let mut v = vw();
        let mut names = vec![];
        for n in nets {
            // A net is listed as an exception when its state differs from the default.
            if show == v.conn_off {
                v.conn_except.insert(n.clone());
            } else {
                v.conn_except.remove(&n);
            }
            names.push(n);
        }
        drop(v);
        self.messages.push(format!("Connections {}: {}", if show { "shown" } else { "hidden" }, if names.is_empty() { "no nets".into() } else { names.join(", ") }));
    }

    /// Full Screen, the snap grid dialog and Project Options, once a frame.
    pub(super) fn view_windows(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut vw().full_screen) {
            let on = ctx.input(|i| i.viewport().fullscreen).unwrap_or(false);
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!on));
        }
        if vw().grid_win {
            self.vw_grid_window(ctx);
        }
        if vw().snap_win {
            let mut close = false;
            let shown = Popup { id: "snap_options", title: "Snap Options", subtitle: "", size: Size::Small }.show(ctx, |ui, part| match part {
                Part::Body => super::board_props::snap_options(ui),
                Part::Buttons => close = button(ui, "Close").clicked(),
                Part::Status => {}
            });
            vw().snap_win &= !shown.close && !close;
        }
        self.confirm_window(ctx);
    }

    fn vw_grid_window(&mut self, ctx: &egui::Context) {
        let sheet = self.kind() == DocKind::Schematic;
        let now = if sheet { prefs::sheet_grid() } else { prefs::board_grid() };
        let (mut close, mut text) = (false, vw().grid_text.clone());
        let mut chosen = None;
        let shown = Popup { id: "snap_grid", title: "Snap Grid", subtitle: "", size: Size::Small }.show(ctx, |ui, part| match part {
            Part::Body => {
                ui.label(format!("{} snap grid: {}", if sheet { "Schematic" } else { "Board" }, prefs::grid_label(now)));
                ui.horizontal_wrapped(|ui| {
                    for &(nm, label) in prefs::grid_steps(sheet) {
                        if ui.selectable_label(nm == now, label).clicked() {
                            chosen = Some(nm);
                        }
                    }
                });
                if !sheet {
                    ui.horizontal(|ui| {
                        ui.label("Other");
                        let r = ui.add(egui::TextEdit::singleline(&mut text).hint_text("0.2mm or 4mil").desired_width(90.0));
                        if ui.button("Set").clicked() || take_enter(ui, &r) {
                            match serde_json::from_value::<coppercraft_engine::commands::Len>(json!(text.trim())).ok().map(|l| l.0).filter(|g| *g > 0) {
                                Some(g) => chosen = Some(g),
                                None => self.messages.push(format!("Snap grid: {:?} is not a length (try 0.2mm or 4mil)", text.trim())),
                            }
                        }
                    });
                    ui.label(egui::RichText::new("Grid Manager in Properties has the visible grids and snapping options.").small());
                }
            }
            Part::Buttons => {
                close = button(ui, "Close").clicked();
            }
            Part::Status => {}
        });
        if let Some(nm) = chosen {
            // A size off the list is kept with the board, as Board Options keeps it.
            match self.board_index().filter(|_| !sheet && !prefs::grid_steps(false).iter().any(|g| g.0 == nm)) {
                Some(b) => {
                    self.engine("pcb.board.options", json!({"board": b, "grid": nm}));
                }
                None => self.vw_set_grid(nm),
            }
        }
        let mut v = vw();
        (v.grid_win, v.grid_text) = (!shown.close && !close, text);
    }
}

/// Where Save Copy As writes. A folder holds one project, so a copy picked beside the open one
/// gets a folder of its own: the first of `<stem>`, `<stem>-2`, ... that does not exist, since
/// the file dialog never asked about anything inside it.
fn copy_destination(current: Option<&std::path::Path>, picked: std::path::PathBuf) -> std::path::PathBuf {
    let here = current.and_then(|p| coppercraft_model::file::locate(p).ok()).and_then(|p| p.parent()?.canonicalize().ok());
    let (Some(dir), Some(stem)) = (picked.parent(), picked.file_stem()) else { return picked };
    if here.is_none() || dir.canonicalize().ok() != here {
        return picked;
    }
    let stem = stem.to_string_lossy();
    let mut own = dir.join(&*stem);
    let mut n = 1;
    while own.exists() {
        n += 1;
        own = dir.join(format!("{stem}-{n}"));
    }
    own.join(format!("{stem}.ccprj"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_beside_the_project_never_lands_on_an_earlier_copy() {
        let dir = std::env::temp_dir().join(format!("coppercraft-copy-destination-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let current = dir.join("a.ccprj");
        std::fs::write(&current, "").unwrap();
        let pick = || super::copy_destination(Some(&current), dir.join("a copy.ccprj"));
        assert_eq!(pick(), dir.join("a copy/a copy.ccprj"));
        std::fs::create_dir_all(dir.join("a copy")).unwrap();
        assert_eq!(pick(), dir.join("a copy-2/a copy.ccprj"));
        let elsewhere = dir.join("a copy/other.ccprj");
        assert_eq!(super::copy_destination(Some(&current), elsewhere.clone()), elsewhere);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn escape_stops_a_view_command_and_nothing_else() {
        let mut s = Shell::new(&egui::Context::default(), None);
        for kind in [DocKind::Schematic, DocKind::Pcb] {
            s.active = s.docs.iter().position(|d| d.kind == kind).unwrap();
            for (command, clicked) in [("view.area", false), ("view.area", true), ("view.around_point", true)] {
                s.dispatch(command);
                assert!(picking(), "{command}");
                if clicked {
                    s.view_click(Point { x: 1_000_000, y: 1_000_000 }, 1);
                    assert_eq!(two_point(), Some(true));
                }
                s.tool = super::super::tools::Tool::Route { points: vec![], net: None, layer: 0 };
                s.dispatch("app.cancel");
                assert!(!picking() && vw().first.is_none(), "{command}");
                assert_ne!(s.tool, super::super::tools::Tool::Select, "the tool in hand stays");
                s.tool = super::super::tools::Tool::Select;
            }
        }
    }

    #[test]
    fn sheet_snap_toggle_frees_the_cursor() {
        assert_eq!(sheet_step(), prefs::sheet_grid());
        SHEET_SNAP.store(false, Relaxed);
        assert_eq!(sheet_step(), 1);
        SHEET_SNAP.store(true, Relaxed);
    }

    #[test]
    fn connection_commands_show_and_hide_the_right_nets() {
        let mut s = Shell::new(&egui::Context::default(), None);
        let shown = |name: &str| {
            let v = vw();
            conn_shown(&v, Some(name))
        };
        s.dispatch("view.connections.hide_all");
        assert!(!shown("A"), "hide all hides every net");
        s.dispatch("view.connections.show_all");
        assert!(shown("A"), "show all shows every net");
        s.vw_show_nets(["A".to_string()], false);
        assert!(!shown("A") && shown("B"), "hide net hides only A");
        s.vw_show_nets(["A".to_string()], true);
        assert!(shown("A") && shown("B"), "show net brings A back");
        s.dispatch("view.connections.hide_all");
        s.vw_show_nets(["A".to_string()], true);
        assert!(shown("A") && !shown("B"), "show net after hide all shows only A");
        s.dispatch("view.connections.show_all");
    }
}
