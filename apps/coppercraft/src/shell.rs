//! The window shell, with menus, document tabs, Projects on the
//! left, Properties on the right, Messages below, the Tool Bar over the canvas and, in a PCB
//! document, the layer tabs along the bottom. Drawn with our own glyphs.

mod accel;
pub(crate) use coppercraft_ui::accent;
mod agents;
mod altium_watch;
mod kicad_watch;
mod annotation;
mod project_options;
mod sheet_marks;
mod stages;
mod frame_times;
mod component_links;
mod component_mgmt;
mod bom_doc;
mod bom_export;
mod bom_table;
mod fill_mpns;
#[cfg(test)]
mod bom_tests;
#[cfg(test)]
mod fill_mpns_tests;
mod stack_doc;
mod back_annotate;
mod board_open;
mod clean_check;
mod kicad_saved;
mod closing;
mod board_panel;
mod project_open;
mod param_manager;
mod autopanel;
mod dev;
mod fps_modes;
pub mod fps_paint;
mod doc_tabs;
mod doc_windows;
mod docking;
mod icons;
mod kit_text;
mod key_toast;
mod leaving;
mod lining;
mod poly_grips;
mod tune_grips;
mod tune_select;
mod keys;
mod msgs;
mod msgs_panel;
mod native_menu;
mod outline;
mod panels;
mod part_wizard;
mod recovery;
mod ask_save;
mod compare;
mod convert;
mod export_anyway;
mod export_run;
mod export_window;
mod file_menu;
mod control;
mod glide;
mod guide;
mod storage;
mod jump;
mod sch_extra;
mod fp_manager;
mod update_symbols;
mod reports;
mod measure_snap;
mod rules_editor;
mod replace_part;
mod sch_menu;
mod sch_tools;
mod schlib_tools;
mod sch_snap;
mod wire_grips;
mod sheet_frame;
mod sheet_panel;
use coppercraft_ui::prop_rows;
mod props;
mod route_props;
mod tool_rows;
mod soon;
use coppercraft_ui::unbuilt;
use coppercraft_ui::fonts;
use coppercraft_ui::marks;
#[cfg(test)]
mod dead_buttons;
#[cfg(test)]
mod release_view;
pub(crate) mod dialog;
use coppercraft_ui::popout;
#[cfg(test)]
mod popout_tests;
pub(crate) use coppercraft_ui::popup;
mod net_pick;
mod panel_fields;
use coppercraft_ui::panel_parts;
use coppercraft_ui::panel_rows;
mod part_rows;
mod pause;
mod plane_note;
mod boardtools;
mod pair_tools;
mod live_pair;
mod route_draw;
mod pair_hud;
mod tiles;
mod layer_tabs;
mod flat;
mod pointer;
mod tune_target;
mod tune_tool;
mod tune_suggest;
mod tune_suggest_hand;
mod tune_suggest_report;
mod checks;
mod smart_pdf;
mod page_setup;
mod eco;
mod stackup_pick;
mod engine_run;
mod findbox;
mod focus;
mod font_pick;
mod footprint_tools;
mod areas;
mod board_edit;
mod board_props;
mod part_item;
mod boxsel;
mod pickable;
mod sch_filter;
mod sel_filter;
mod boardpaste;
mod stitching;
mod dimtool;
mod trackedit;
mod tool_search;
mod pad_array;
mod selmore;
mod aligndlg;
mod netdlg;
mod fp_choose;
mod contribute;
mod need_footprint;
mod via_pick;
mod size_pick;
mod pour_mgr;
mod stale_pours;
mod blocked_pours;
mod pick_list;
mod panelize;
mod outputs;
mod cover;
mod cross;
mod live_route;
mod route_keys;
mod help;
mod report;
mod home;
mod jobs;
mod release_notes;
mod whats_new;
mod set_up;
mod new_project;
pub(crate) mod prefs;
mod presets;
mod tool_bar;
mod tools;
mod turn;
mod two_points;
mod top_row;
mod summary;
mod text;
mod outjob_doc;
mod drc_doc;
mod gerber_doc;
mod libdoc;
mod viewcmds;
mod variant_marks;
mod variant_mgmt;
mod view3d;
mod planning;
mod updates;
mod documents;
mod canvas;

use crate::view;
use coppercraft_engine::Session;
use coppercraft_model::pcb;
use egui::{Color32, Pos2, Rect, Sense, Stroke, pos2, vec2};
use serde_json::json;
use canvas::{board_ground, grid, sheet_ground};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DocKind {
    Schematic,
    Pcb,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// The whole sheet or board.
    Document,
    /// Everything placed, as Altium's Fit All Objects.
    Objects,
    /// The board shape (the whole board when it has none), as Altium's Fit Board.
    Board,
    /// This part of it, with some of what is round it.
    Area(coppercraft_model::geom::Rect),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum DocKey {
    Design(DocKind, u64),
    Part(DocKind, u64),
    Erc,
    Drc(coppercraft_model::Id),
    Gerber(std::path::PathBuf),
    Stack(u64),
    Bom,
    OutputJob(std::path::PathBuf),
}

/// What a document tab shows, with its place in the list it comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    /// A sheet or board of the project, by `Doc::kind`.
    Design(usize),
    /// An open library part, in `Session::editing`: its symbol or footprint, by `Doc::kind`.
    Part(usize),
    Bom,
    Stack(usize),
    Report(usize),
    Gerber(usize),
    OutputJob(usize),
}

impl Page {
    /// The sheet or board index, when this is a project document.
    pub fn design(self) -> Option<usize> {
        if let Page::Design(i) = self { Some(i) } else { None }
    }

    /// The part's place in `Session::editing`, when this is a library part.
    pub fn part(self) -> Option<usize> {
        if let Page::Part(i) = self { Some(i) } else { None }
    }

    /// The Layer Stack Manager's place in the open stacks.
    pub fn stack(self) -> Option<usize> {
        if let Page::Stack(i) = self { Some(i) } else { None }
    }

    /// The check report's place in the open reports.
    pub fn report(self) -> Option<usize> {
        if let Page::Report(i) = self { Some(i) } else { None }
    }

    /// The Gerber preview's place in the open previews.
    pub fn gerber(self) -> Option<usize> {
        if let Page::Gerber(i) = self { Some(i) } else { None }
    }

    /// The Export Set's place in the open jobs.
    pub fn output_job(self) -> Option<usize> {
        if let Page::OutputJob(i) = self { Some(i) } else { None }
    }
}

pub struct Doc {
    key: DocKey,
    pub name: String,
    pub kind: DocKind,
    /// The page this tab shows.
    pub page: Page,
    /// Screen pixels per mil.
    zoom: f32,
    /// Fit the document to the canvas on the next frame.
    fit: Option<Fit>,
    /// World point (mils) at the canvas centre.
    centre: Pos2,
    /// The canvas it was last drawn in, and the part of that no panel covers.
    drawn: Option<(Rect, Rect)>,
}

/// How much a point of turning the wheel zooms: this is the natural logarithm of the factor.
const WHEEL: f32 = 0.002;

impl Doc {
    fn new(key: DocKey, name: String, kind: DocKind, page: Page) -> Self {
        let fit = if kind == DocKind::Pcb { Fit::Board } else { Fit::Objects };
        Self { key, name, kind, page, zoom: 0.12, fit: Some(fit), centre: pos2(5500.0, 4250.0), drawn: None }
    }

    /// The project sheet this tab shows; None for a board, a part, a report or any other page.
    pub fn sheet(&self) -> Option<usize> {
        if self.kind == DocKind::Schematic { self.page.design() } else { None }
    }

    /// The project board this tab shows; None for a sheet, a part, a report or any other page.
    pub fn board(&self) -> Option<usize> {
        if self.kind == DocKind::Pcb { self.page.design() } else { None }
    }

    /// Centre on `r` with some of what is round it.
    fn look_at(&mut self, r: coppercraft_model::geom::Rect) {
        let mil = |v: i64| v as f32 / view::NM_PER_MIL;
        let centre = r.centre();
        self.centre = pos2(mil(centre.x), mil(centre.y));
        self.zoom = (500.0 / mil(r.width().max(r.height())).max(100.0)).clamp(0.005, 50.0);
        self.fit = None;
    }

    fn xf(&self, canvas: Rect) -> view::Xf {
        view::Xf { screen: canvas.center(), centre: self.centre, zoom: self.zoom }
    }

    fn to_screen(&self, canvas: Rect, w: Pos2) -> Pos2 {
        canvas.center() + vec2(w.x - self.centre.x, self.centre.y - w.y) * self.zoom
    }

    fn to_world(&self, canvas: Rect, s: Pos2) -> Pos2 {
        self.centre + vec2(s.x - canvas.center().x, canvas.center().y - s.y) / self.zoom
    }

    /// Right-drag pans, the wheel zooms about the cursor (Altium's defaults).
    fn navigate(&mut self, resp: &egui::Response, wheel: bool) {
        if resp.dragged_by(egui::PointerButton::Secondary) {
            self.centre -= vec2(resp.drag_delta().x, -resp.drag_delta().y) / self.zoom;
        }
        let scroll = if wheel { resp.ctx.input(|i| i.smooth_scroll_delta.y) } else { 0.0 };
        if scroll != 0.0 && let Some(hover) = resp.hover_pos() {
            let before = self.to_world(resp.rect, hover);
            // By a factor for each point turned, so a slow frame that takes in many points at once zooms as
            // far as several quick ones, and turning back gives the same view.
            self.zoom = (self.zoom * (scroll * WHEEL).exp()).clamp(0.005, 50.0);
            let after = self.to_world(resp.rect, hover);
            self.centre += before - after;
        }
    }
}

pub struct Layer {
    pub name: &'static str,
    pub id: pcb::Layer,
    pub color: Color32,
    pub visible: bool,
}

/// The layer tabs before a board is shown: those of a new two-layer board.
fn default_layers() -> Vec<Layer> {
    let mut layers = vec![];
    sync_layers(&mut layers, &mut 0, view::board_layers(&pcb::Board::default(), &[]), 2);
    layers
}

/// Make the layer tabs `tabs`, keeping each layer's visibility and the current layer when it
/// is still there. Names are interned: a session sees a few dozen at most.
fn sync_layers(layers: &mut Vec<Layer>, active: &mut usize, tabs: Vec<(pcb::Layer, String)>, copper: usize) -> bool {
    static NAMES: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    let mut names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    let mut intern = |s: String| match names.iter().find(|n| **n == s) {
        Some(n) => *n,
        None => {
            let n: &'static str = Box::leak(s.into_boxed_str());
            names.push(n);
            n
        }
    };
    let current = layers.get(*active).map(|l| l.id);
    let new: Vec<Layer> = tabs
        .into_iter()
        .map(|(id, name)| Layer { name: intern(name), id, color: view::layer_color(id, copper), visible: layers.iter().find(|l| l.id == id).is_none_or(|l| l.visible) })
        .collect();
    let changed = new.iter().map(|l| (l.id, l.name, l.color)).ne(layers.iter().map(|l| (l.id, l.name, l.color)));
    if changed {
        *active = new.iter().position(|l| Some(l.id) == current).unwrap_or(0);
        *layers = new;
    }
    changed
}

/// Draw `layers` in the colours the preferences have now. A change is on screen in the next frame.
fn recolor_layers(ctx: &egui::Context, layers: &mut [Layer], copper: usize) {
    for l in layers {
        let color = view::layer_color(l.id, copper);
        if l.color != color {
            l.color = color;
            ctx.request_repaint();
        }
    }
}

/// Show each layer but those in `hidden`: how a board's layers are when it is opened.
fn hide_layers(layers: &mut [Layer], hidden: &[pcb::Layer]) {
    layers.iter_mut().for_each(|l| l.visible = !hidden.contains(&l.id));
}

/// The board whose layers the canvas shows, and the hidden layers of each board looked at, with
/// the stack that numbers them. This is the view: editing and undo leave it as it is.
#[derive(Default)]
struct LayerViews {
    board: Option<u64>,
    seen: std::collections::HashMap<u64, (Vec<pcb::Layer>, pcb::LayerStack)>,
}

impl LayerViews {
    /// Keep what `layers`, the canvas's board's, show now. A layer not listed is left as it was.
    fn note(&mut self, layers: &[Layer]) {
        let Some((hidden, _)) = self.board.and_then(|b| self.seen.get_mut(&b)) else { return };
        hidden.retain(|h| !layers.iter().any(|l| l.id == *h));
        hidden.extend(layers.iter().filter(|l| !l.visible).map(|l| l.id));
    }

    /// The layers of `board` to hide: as it was left, or as it opens.
    fn hidden(&self, board: &pcb::Board) -> Vec<pcb::Layer> {
        match self.seen.get(&board.id.0) {
            Some((hidden, stack)) => coppercraft_model::copper::carry_hidden(hidden, stack, &board.stack),
            None => board.options.as_ref().map(|o| o.hidden_layers.clone()).unwrap_or_default(),
        }
    }

    /// Turn `layers` (already `board`'s) to the board on the canvas.
    fn open(&mut self, layers: &mut [Layer], board: &pcb::Board) {
        let hidden = self.hidden(board);
        hide_layers(layers, &hidden);
        self.seen.insert(board.id.0, (hidden, board.stack.clone()));
        self.board = Some(board.id.0);
    }
}

pub struct Shell {
    session: Session,
    docs: Vec<Doc>,
    closed_part_tabs: Vec<(u64, DocKind)>,
    document_changes: coppercraft_engine::DocumentChanges,
    document_change_revision: Option<(u64, u64)>,
    active: usize,
    messages: msgs::Msgs,
    msg_view: msgs::View,
    msg_lists: msgs_panel::Lists,
    /// The status bar's line: the last import's or export's, an action's answer, or a tool's
    /// progress; empty when there is nothing to say.
    notice: String,
    /// What the notice is for: one-action notices go at the next successful action or time out.
    notice_kind: msgs::NoticeKind,
    notice_since: Option<std::time::Instant>,
    /// The action a failure notice came from, such as "Save".
    notice_error_of: Option<String>,
    log_view: msgs::LogView,
    /// What the panels that come forward by themselves saw last frame (shell/autopanel.rs).
    auto: autopanel::Auto,
    layers: Vec<Layer>,
    active_layer: usize,
    units_mm: bool,
    cursor_mils: Option<Pos2>,
    keys: keys::Keys,
    native: native_menu::Native,
    dev: dev::Dev,
    frame_times: frame_times::FrameTimes,
    ui: outline::Ui,
    /// The panels on screen, which the Panels list ticks.
    open_panels: Vec<String>,
    dock_tab: [Option<String>; 3],
    /// The dockable panel layout (shell/docking.rs), and layout changes waiting for the next frame.
    docking: Option<Box<docking::Docking>>,
    dock_requests: Vec<docking::Request>,
    tool: tools::Tool,
    opts: tools::Opts,
    /// Opt-in suggestions preview for the tuning tool (shell/tune_suggest.rs).
    tune_suggest: tune_suggest::State,
    /// The S box that finds and runs a tool, while it is open.
    tool_search: Option<tool_search::Search>,
    /// Where a select-tool drag began (nm).
    drag: Option<coppercraft_model::geom::Point>,
    /// The drag's snapped offset and the project as it would be after it, for the live view.
    drag_view: Option<(coppercraft_model::geom::Point, coppercraft_model::Project)>,
    /// The active board, ready to draw; rebuilt when the design or the view filters change.
    board_cache: view::BoardCache,
    /// Panels with their copies stamped in, for 2D, the tiles and 3D.
    flats: flat::Flats,
    board_pick_cache: std::cell::RefCell<view::BoardPickCache>,
    sheet_cache: view::SheetCache,
    tiles: tiles::Tiles,
    windows: doc_windows::Windows,
    /// The last board the ratsnest was worked out for, and its connections.
    rats: board_open::Rats,
    stale_pours: stale_pours::StalePours,
    blocked: blocked_pours::BlockedPours,
    plane_note: Option<plane_note::PlaneNote>,
    board_open: board_open::BoardOpen,
    layer_views: LayerViews,
    /// Violation markers from the last Design Rule Check, by board.
    drc: Option<(usize, Vec<checks::DrcMarker>)>,
    check_reports: Vec<drc_doc::Report>,
    /// The popup of a check that found nothing.
    clean: Option<clean_check::Clean>,
    /// The card that says what a save to KiCad files wrote.
    kicad_saved: Option<kicad_saved::Card>,
    /// Texts on their way to where Tidy Silkscreen put them.
    glide: Option<glide::Glide>,
    /// Messages that point at a place: (message index, board, location).
    /// State of the panels in shell/panels.rs.
    pn: panels::State,
    /// Net lengths worked out off the window's thread (shell/props/net_len.rs).
    net_len: props::net_len::NetLen,
    bom: bom_doc::State,
    fill_mpns: fill_mpns::State,
    oj: outjob_doc::State,
    rp: replace_part::State,
    plan: planning::State,
    ld: libdoc::State,
    jumps: jump::Jumps,
    sx: sch_extra::Sx,
    gv: gerber_doc::State,
    /// Schematic placing tools beyond the basic ones (ports, sheet symbols, buses, text).
    st: sch_tools::State,
    ssnap: sch_snap::State,
    bar: tool_bar::State,
    lining: lining::State,
    poly: poly_grips::State,
    tune: tune_grips::State,
    /// The press of a two-point tool's drag (shell/two_points.rs).
    two: two_points::State,
    /// The net highlighted with Ctrl+click: (board, net), until Esc or a click on nothing.
    net_hl: Option<(usize, pcb::NetId)>,
    /// The net of the copper under the cursor ("No Net" for copper on none).
    hover_net: Option<String>,
    /// Design > Rules, the PCB Rules and Constraints Editor.
    rules_ed: rules_editor::RulesEditor,
    /// Design > Make Part.
    wiz: part_wizard::Wizard,
    eco: eco::Eco,
    stackup_pick: stackup_pick::Picker,
    /// Edit > Find Text and Replace Text.
    findbox: findbox::FindBox,
    /// Cross-probing between the schematic and the board (shell/cross.rs).
    cross: cross::Cross,
    /// What the selected blanket covers (shell/cover.rs).
    cover: cover::Cover,
    /// What the electrical check finds, marked on the sheet as you edit (shell/sheet_marks.rs).
    sheet_marks: sheet_marks::State,
    /// Project > Project Options while it is open (shell/project_options.rs).
    project_options: Option<project_options::Draft>,
    /// Area tool settings and the Polygon Pour Manager (shell/areas.rs).
    areas: areas::Areas,
    /// Paste Special and Paste Array on boards (shell/boardpaste.rs).
    bpaste: boardpaste::BoardPaste,
    page: page_setup::PageSetup,
    /// Teardrops and via stitching dialogs (shell/stitching.rs).
    stitch: stitching::Stitching,
    pad_array: pad_array::PadArray,
    /// Linear Dimension settings (shell/dimtool.rs).
    dimtool: dimtool::DimTool,
    /// Align... and Position Component Text dialogs (shell/aligndlg.rs).
    align: aligndlg::AlignDlg,
    /// Place > Embedded Board Array/Panelize (shell/panelize.rs).
    panel_dlg: panelize::PanelDlg,
    /// The interactive route in progress.
    live: Option<live_route::Live>,
    /// The differential pair in progress.
    live_pair: Option<live_pair::LivePair>,
    pair_ahead: live_pair::ahead::Ahead,
    /// Autosave, crash recovery and the unsaved-changes prompt (shell/recovery.rs).
    rec: recovery::State,
    /// Compare mode: the design against a saved revision.
    cmp: compare::State,
    /// History: the project's history and its windows (shell/storage).
    store: storage::State,
    altium: altium_watch::State,
    kicad: kicad_watch::State,
    /// Open, Save As, Recent Projects, Close and the Undo History window (shell/file_menu.rs).
    fm: file_menu::State,
    /// The Home page tab (shell/home.rs) and File > New > Project (shell/new_project.rs).
    home: home::State,
    /// The one task the window waits for, and its progress popup.
    jobs: jobs::Jobs,
    /// An export that was stopped, while the window that asks about it is open.
    stopped: Option<export_anyway::Stopped>,
    /// The export window while it is open.
    export: Option<export_window::ExportWindow>,
    /// The Convert to CopperCraft window, where the imported files are, and whether its offer was hidden.
    convert: convert::State,
    /// The Save window that asks where a project from KiCad files goes.
    ask_save: ask_save::State,
    updates: updates::Updates,
    whats_new: whats_new::State,
    set_up: set_up::State,
    report: report::State,
    np: new_project::Dialog,
    /// Schematic annotation preview.
    annotation: Option<annotation::Annotation>,
    back_annotate: Option<back_annotate::BackAnnotate>,
    param_manager: Option<param_manager::ParamManager>,
    /// Tools > Preferences (shell/prefs.rs).
    prefs_ui: prefs::Dialog,
    /// Board editing tools and dialogs (shell/board_edit.rs).
    be: board_edit::State,
    /// The Reports menu dialogs, Project > Variants and Measure Distance (shell/reports.rs).
    rep: reports::State,
    /// Project > Variants.
    variants: variant_mgmt::State,
    /// The Agents panel (shell/agents.rs).
    agents: agents::State,
}

impl Shell {
    pub fn new(ctx: &egui::Context, open: Option<std::path::PathBuf>) -> Self {
        #[cfg(test)] prefs::install_user_colors();
        ctx.add_plugin(view::budget::Guard::default());
        accent::set_dark(prefs::get().dark);
        prefs::install_fonts(ctx);
        prefs::apply_theme(ctx);
        icons::install();
        kit_text::install();
        let mut ui = outline::Ui::load();
        let mut keys = keys::Keys::new(presets::load(prefs::get().keymap));
        keys::bind_menus(&mut ui, &mut keys);
        let mut shell = Self {
            session: { let mut s = coppercraft_engine::session(); s.refill_pours = false; s.watches_pours = true; s.device_sheet_folders = prefs::device_sheet_folders(); s.altium_originals = originals(); s },
            docs: vec![],
            closed_part_tabs: vec![],
            document_changes: Default::default(),
            document_change_revision: None,
            active: 0,
            messages: { let mut m = msgs::Msgs::default(); m.push("CopperCraft started".into()); m },
            msg_view: Default::default(),
            msg_lists: Default::default(),
            notice: String::new(),
            notice_kind: msgs::NoticeKind::Sticky,
            notice_since: None,
            notice_error_of: None,
            log_view: Default::default(),
            auto: Default::default(),
            layers: default_layers(),
            active_layer: 0,
            units_mm: prefs::get().units_mm,
            cursor_mils: None,
            keys,
            native: Default::default(),
            dev: dev::Dev::from_env(),
            frame_times: frame_times::FrameTimes::from_env(),
            ui,
            open_panels: ["projects", "navigator", "properties", "components", "messages"].iter().map(|p| format!("view.panel.{p}")).collect(),
            dock_tab: [None, None, None],
            docking: None,
            dock_requests: vec![],
            tool: tools::Tool::Select,
            opts: tools::Opts::default(),
            tune_suggest: Default::default(),
            tool_search: None,
            drag: None,
            drag_view: None,
            board_cache: view::BoardCache::default(),
            flats: Default::default(),
            board_pick_cache: Default::default(),
            sheet_cache: view::SheetCache::default(),
            tiles: tiles::Tiles::default(),
            windows: Default::default(),
            rats: Default::default(),
            stale_pours: Default::default(),
            blocked: Default::default(),
            plane_note: None,
            board_open: Default::default(),
            layer_views: Default::default(),
            drc: None,
            check_reports: vec![],
            clean: None,
            kicad_saved: None,
            glide: None,
            pn: panels::State::new(),
            net_len: Default::default(),
            bom: Default::default(),
            fill_mpns: Default::default(),
            oj: Default::default(),
            rp: Default::default(),
            plan: Default::default(),
            ld: Default::default(),
            jumps: Default::default(),
            sx: Default::default(),
            gv: Default::default(),
            st: Default::default(),
            ssnap: Default::default(),
            bar: Default::default(),
            lining: Default::default(),
            poly: Default::default(),
            tune: Default::default(),
            two: Default::default(),
            net_hl: None,
            hover_net: None,
            rules_ed: Default::default(),
            wiz: Default::default(),
            eco: Default::default(),
            stackup_pick: Default::default(),
            findbox: Default::default(),
            cross: Default::default(),
            cover: Default::default(),
            sheet_marks: Default::default(),
            project_options: None,
            areas: Default::default(),
            bpaste: Default::default(),
            page: page_setup::PageSetup::remembered(),
            stitch: Default::default(),
            pad_array: Default::default(),
            dimtool: Default::default(),
            align: Default::default(),
            panel_dlg: Default::default(),
            live: None,
            live_pair: None,
            pair_ahead: Default::default(),
            rec: Default::default(),
            cmp: Default::default(),
            store: Default::default(),
            altium: Default::default(),
            kicad: Default::default(),
            fm: Default::default(),
            home: home::State::new(home::at_start(open.is_some())),
            jobs: jobs::Jobs::new(ctx),
            stopped: None,
            export: None,
            convert: Default::default(),
            ask_save: Default::default(),
            updates: Default::default(),
            whats_new: Default::default(),
            set_up: Default::default(),
            report: Default::default(),
            np: Default::default(),
            annotation: None,
            back_annotate: None,
            param_manager: None,
            prefs_ui: Default::default(),
            be: Default::default(),
            rep: Default::default(),
            variants: Default::default(),
            agents: Default::default(),
        };
        match open {
            Some(path) => shell.open(&path),
            None => shell.new_project(),
        }
        shell.dev_wizard();
        shell
    }

    /// Whether a document tab is open. With none, the editor keeps a hidden sheet or board behind
    /// the empty page, so clicks and commands must leave it alone.
    pub(super) fn doc_open(&self) -> bool {
        !self.pn_none_open()
    }

    /// Every menu item, tool and shortcut ends here.
    pub fn dispatch(&mut self, command: &str) {
        let said = (self.notice.clone(), self.notice_since);
        let last = self.messages.items.last().map_or(0, |m| m.no);
        self.run_command(command);
        self.bar_started(command);
        let failed = self.messages.items.iter().skip_while(|m| m.no <= last).any(|m| m.sev == msgs::Sev::Error);
        if (self.notice.clone(), self.notice_since) == said && !failed {
            self.action_succeeded();
        }
    }

    /// Shell-level commands run now; the rest are logged until the engine (day 8) owns them.
    fn run_command(&mut self, command: &str) {
        // The project on screen is about to be replaced: a menu or shortcut must not change it.
        if self.job_running() && command != "app.exit" {
            return;
        }
        if command == "app.search_tools" {
            return self.search_open();
        }
        // Without a tab open the hidden document must not change: project commands still run.
        if !self.doc_open() && document_command(command) {
            return self.messages.push("No document is open; open one from the Projects panel".into());
        }
        self.note_recent(command);
        // Another command ends Align's wait for its reference point; zooming and changing layer do not.
        if command != "app.cancel" && !command.starts_with("view.") {
            self.align_reference_cancel();
        }
        self.opts.pick_list = None;
        self.messages.source = self.label_of(command).unwrap_or_else(|| keys::humanize(command));
        self.messages.doc = self.docs.get(self.active).map(|d| d.name.clone()).unwrap_or_default();
        // Esc while a Net box's eyedropper waits stops the picker and nothing else.
        if command == "app.cancel" && net_pick::active() {
            return net_pick::cancel();
        }
        // Esc while Zoom Area, Highlight Nets and the like wait for a click stops them and nothing else.
        if command == "app.cancel" && viewcmds::stop() {
            self.two = Default::default();
            return;
        }
        // Esc with the button down on a shape drops the shape and keeps the tool.
        if command == "app.cancel" && self.two_drop() {
            return;
        }
        // Altium's Explorer: the project's folder is in the Projects panel.
        if command == "view.panel.explorer" {
            self.pn.tree.show_files();
            return self.show_panel("view.panel.projects");
        }
        if command.starts_with("view.panel.") {
            // Where Soon is shown, a panel that is not built opens and says what it will be for.
            if soon::shown() || soon::is_built_in(command, self.context()) {
                self.dock_toggle(command);
            }
            return;
        }
        if command == "view.workspace_panels.reset_panel_layout" {
            return self.dock_reset();
        }
        if self.pe_command(command) || self.dt_command(command) || self.file_command(command) {
            return;
        }
        if self.plan_refuses(command) {
            self.plan_guard();
            self.messages.push(format!("{}: not available in Board Planning Mode (press 2 for 2D layout)", self.messages.source));
            return;
        }
        if self.turn_held(command) || self.hold_key(command) || self.snap_command(command) || self.tool_key(command) || self.board_clip_command(command) || self.clip_command(command) {
            return;
        }
        if self.jump_command(command) || self.reports_command(command) || self.sch_tool_command(command) || self.fpm_command(command) || self.usym_command(command) || self.sx_command(command) || self.component_command(command) || self.schlib_command(command) || self.help_command(command) || self.tiles_command(command) || self.pn_command(command) {
            return;
        }
        self.v3_fit(command);
        if self.plan_command(command) || self.tool_command(command) || self.view_cmd(command) || self.v3_command(command) {
            return;
        }
        let board = self.command_board().unwrap_or(0);
        match command {
            // An Export Set tab undoes its own file's changes, not the design's.
            "edit.undo" | "edit.redo" if self.oj_is(self.active) => return self.oj_undo(command == "edit.redo"),
            "edit.undo" | "edit.redo" => {
                self.engine(command, json!({}));
                return;
            }
            "sch.tools.annotate" => return self.show_annotation(annotation::Scope::Unnumbered),
            "sch.tools.annotation.force_annotate_all_schematics" => return self.show_annotation(annotation::Scope::All),
            "sch.tools.annotation.back_annotate_schematics" => return self.show_back_annotate(false),
            "sch.tools.annotation.import_component_designators" => return self.show_back_annotate(true),
            "sch.tools.annotate_schematic_quietly" => {
                self.engine_start("sch.tools.annotate", json!({}));
                return;
            }
            "sch.design.update_pcb" | "pcb.design.import_changes" => return self.update_pcb(),
            "pcb.design.update_schematics_in_project" => return self.open_eco_back(board),
            "project.show_differences" => return self.compare_choose(),
            "project.component_links" => {
                self.pn.links_board = Some(board);
                return;
            }
            "project.output_jobs" => return self.show_output_jobs(),
            "app.new.project" => return self.np_show(),
            "app.new.schematic" => return self.add_document(DocKind::Schematic),
            "app.new.pcb" => return self.add_document(DocKind::Pcb),
            "app.home" => return self.home_show(),
            "help.release_notes" => return self.whats_new_show(),
            "help.set_up" => return self.set_up_show(),
            "help.report_bug" => return self.report_show(report::Kind::Bug),
            "help.request_feature" => return self.report_show(report::Kind::Feature),
            "app.preferences" => return self.prefs_show(),
            "sch.tools.schematic_preferences" => return self.prefs_show_page("schematic"),
            "help.about" => return crate::splash::request_about(),
            "help.shortcut_keys" | "help.keyboard_shortcuts" => return self.prefs_show_page("keys"),
            "help.check_for_updates" => return self.check_for_updates(),
            "app.open" | "app.open_project" => {
                if let Some(path) = crate::shell::dialog::FileDialog::new().add_filter("CopperCraft project", &["ccprj", "ccsch", "ccpcb"]).add_filter("CopperCraft library", &["cclib"]).add_filter("Command script", &["json"]).pick_file() {
                    self.open_reporting(&path);
                }
                return;
            }
            "app.save" | "app.save_project" | "app.save_all" | "app.save_as" | "app.save_project_as" => {
                self.save_design(command.ends_with("_as"), |_, _| {});
                return;
            }
            "pcb.drc.run" if self.kind() == DocKind::Pcb => return self.run_drc(board),
            "reports.design_rule_check" if self.kind() == DocKind::Pcb => return self.run_drc_report(board),
            "sch.tools.erc" | "project.compile_pcb_project" => return self.run_erc(),
            "design.check" => return self.run_check(board),
            "design.make_part" => return self.open_part_wizard(),
            "app.new.output_job_file" | "project.add_new_to_project.output_job_file" => return self.new_outjob(),
            "pcb.rules" if self.kind() == DocKind::Pcb => return self.open_rules_editor(board),
            "pcb.layer_stack" if self.kind() == DocKind::Pcb => {
                self.st_open(board);
                return;
            }
            "pcb.design.classes" if self.kind() == DocKind::Pcb => {
                self.pn.classes_open = true;
                return;
            }
            // File > New > Export Set from Template, Design > Import Rules from Template.
            c if c.starts_with("template.") => {
                if let Some((kind, name)) = c["template.".len()..].split_once('.') {
                    if kind == "outjob" {
                        self.oj_template(kind, name, board);
                    } else {
                        self.engine("project.add_template", json!({"kind": kind, "name": name, "board": board}));
                    }
                }
                return;
            }
            "app.fabrication_outputs.gerber_files" => return self.fab_outputs(board),
            "app.fabrication_outputs.gerber_x2_files" => return self.gerber_x2_files(board),
            "app.fabrication_outputs.gerber_setup" => return self.output_setup("gerber"),
            "app.fabrication_outputs.nc_drill_setup" => return self.output_setup("nc_drill"),
            "app.smart_pdf" => return self.smart_pdf(board),
            "app.export.gerber_files" | "pcb.fabrication.gerber_files" => return self.export_open(&export_window::KINDS[1], json!({"board": board})),
            "app.export.altium" => {
                // A design that came from Altium is written from its originals, which the command
                // finds, or from the project's copies of them; one made here from scratch.
                let mut params = json!({});
                let there = self.session.project.altium.as_ref().is_some_and(|l| l.there());
                if !there && coppercraft_engine::altium_kept::has_copies(&self.session) {
                    params["from_copy"] = json!(true);
                } else if !there && self.session.came_from_altium() {
                    let source = crate::shell::dialog::FileDialog::new().set_title("The Altium project this design was imported from").add_filter("Altium design", &["PrjPcb", "PcbDoc", "SchDoc"]).pick_file();
                    if source.is_none() {
                        self.messages.push("Nothing was exported: this design came from Altium, so export needs its original project".into());
                        return;
                    }
                    params["source"] = json!(source);
                }
                if let Some(dir) = crate::shell::dialog::FileDialog::new().set_title("Folder for the Altium files (not the originals' folder)").pick_folder() {
                    params["dir"] = json!(dir);
                    self.engine_start("export.altium", params);
                }
                return;
            }
            _ => {}
        }
        if !soon::is_built_in(command, self.context()) {
            if soon::shown() {
                let label = self.label_of(command).unwrap_or_else(|| keys::humanize(command));
                self.messages.push(format!("{label} is coming soon"));
            }
            return;
        }
        match command {
            "view.toggle_units" => {
                self.units_mm = !self.units_mm;
                if let Err(e) = prefs::set_units(self.units_mm) {
                    self.messages.push(e);
                }
            }
            // A project can have no document open (a new project with no sheet or board yet).
            "view.fit_document" | "view.zoom_fit" | "view.fit_board" | "view.zoom_in" | "view.zoom_out" if !self.doc_open() => self.messages.push("No document is open; open one from the Projects panel".into()),
            "view.fit_document" => self.docs[self.active].fit = Some(Fit::Document),
            "view.zoom_fit" => self.docs[self.active].fit = Some(Fit::Objects),
            "view.fit_board" => self.docs[self.active].fit = Some(if self.kind() == DocKind::Pcb { Fit::Board } else { Fit::Document }),
            "view.zoom_in" => self.docs[self.active].zoom *= 1.25,
            "view.zoom_out" => self.docs[self.active].zoom /= 1.25,
            "pcb.layer.next_signal" if self.kind() == DocKind::Pcb => self.active_layer = (self.active_layer + 1) % self.layers.len(),
            "window.next_document" if self.doc_open() => self.activate_doc((self.active + 1) % self.docs.len()),
            "window.previous_document" if self.doc_open() => self.activate_doc((self.active + self.docs.len() - 1) % self.docs.len()),
            // Cmd+Q, File > Exit and the Dock's Quit close the window as its red button does.
            "app.exit" => self.guard(recovery::After::Window),
            // Shift+C, Clear Filter: lift the SCH Filter or Find Similar mask, the net highlight and the selection.
            "edit.clear_filter" => {
                self.pn.unmask();
                self.set_net_hl(None);
                let _ = self.session.run("edit.select", serde_json::json!({"items": []}));
            }
            // Outside a tool, Properties shows the selection's properties.
            "edit.properties" | "sch.tools.properties" => self.show_panel("view.panel.properties"),
            // Outside routing, the corner mode is set for the next track.
            "edit.cycle_corner_mode" if self.kind() == DocKind::Pcb => {
                self.opts.corner = (self.opts.corner + 1) % boardtools::CORNERS.len() as u8;
                self.messages.push(format!("Corner mode for the next track: {}", boardtools::CORNERS[self.opts.corner as usize]));
            }
            "pcb.layer.flip" if self.kind() == DocKind::Pcb => self.messages.push("Select parts and press L to move them to the other side, or press L while placing a part".into()),
            // A built command that reaches here has no handler: a dead button (see dead_buttons.rs).
            _ => self.messages.push(format!("command: {command}")),
        }
    }

    fn menus(&self) -> &[outline::Node] {
        self.menus_of(self.menu_set())
    }

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        let mut chosen = None;
        let (keys, context, open) = (&self.keys, self.menu_set().context(), &self.open_panels[..]);
        egui::MenuBar::new().ui(ui, |ui| {
            for menu in self.menus() {
                let title = accel::job(&menu.label, menu.accel, &egui::FontId::proportional(solidcraft_theme::Tokens::get().font_label), Color32::PLACEHOLDER);
                ui.menu_button(title, |ui| show_entries(ui, &menu.children, &mut chosen, keys, context, open));
            }
        });
        // Dev: COPPERCRAFT_MENU=Place (or a submenu, "View/Panels") pins that menu open for screenshots.
        let pinned = std::env::var("COPPERCRAFT_MENU").ok().and_then(|path| {
            let (top, rest) = path.split_once('/').map_or((path.as_str(), None), |(top, sub)| (top, Some(sub)));
            let top = self.menus().iter().find(|n| n.label == top)?;
            rest.map_or(Some(top), |sub| top.children.iter().find(|n| n.label == sub))
        });
        if let Some(menu) = pinned {
            egui::Area::new(egui::Id::unique("dev_menu")).fixed_pos(pos2(160.0, 26.0)).fade_in(false).order(egui::Order::Foreground).show(ui.ctx(), |ui| {
                egui::Frame::menu(ui.style()).show(ui, |ui| show_entries(ui, &menu.children, &mut chosen, keys, context, open));
            });
        }
        if let Some(c) = chosen {
            self.dispatch(&c);
        }
    }

    fn properties(&mut self, ui: &mut egui::Ui) {
        self.tune_keep_left();
        if !self.doc_open() {
            ui.weak("No document is open. Open a sheet or board from the Projects panel.");
            return;
        }
        if self.st_is(self.active) {
            self.st_props(ui);
            return;
        }
        // Board Planning Mode shows its regions, not the copper options.
        if self.plan_props(ui) {
            return;
        }
        if self.pe_props(ui) {
            return;
        }
        // Before the board's options: the BOM tab counts as a board with nothing selected.
        if self.bom_is(self.active) {
            self.bom_props(ui);
            return;
        }
        if self.bp_active() {
            self.bp_props(ui);
            return;
        }
        if self.oj_is(self.active) {
            self.oj_props(ui);
            return;
        }
        if self.opts.paused {
            ui.colored_label(ui.visuals().warn_fg_color, "Paused: Enter, Esc or the button on the drawing carries on");
        } else {
            // The fields below keep their ids without the line, so one being edited still sees its
            // edit end, and keeps it, when a key carries on.
            ui.skip_ahead_auto_ids(1);
        }
        let Some(doc) = self.docs.get(self.active) else {
            ui.weak("No document is open. Open a sheet or board from the Projects panel.");
            return;
        };
        // The sheet's options only with no tool in hand: they would push the tool's fields out of sight.
        if self.sheet_idle() {
            self.sheet_panel(ui);
            return;
        }
        let schematic = doc.kind == DocKind::Schematic;
        // Change stays in hand while what it picked is edited.
        let changing = self.st.tool.is_some() && self.change_picked();
        if self.tool == tools::Tool::Select && (self.st.tool.is_none() || changing) {
            if changing {
                self.sch_tool_props(ui);
            }
            if !self.tune_select_props(ui) && !self.selection_props(ui) && schematic {
                self.sheet_panel(ui);
            }
            return;
        }
        if !self.sch_tool_props(ui) && !self.pn_place_props(ui) {
            self.tool_properties(ui);
        }
    }
}

#[cfg(test)]
mod active_bar_tests {
    use super::tool_bar::hold as active_bar_hold;
    use super::*;

    #[test]
    fn a_delayed_repaint_still_opens_the_held_dropdown() {
        let ctx = egui::Context::default();
        let frame = |time, events| {
            let mut result = (false, false);
            let mut centre = Pos2::ZERO;
            ctx.run_ui(egui::RawInput { time: Some(time), events, ..Default::default() }, |ui| {
                let (rect, response) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
                centre = rect.center();
                let (held, opened) = active_bar_hold(ui, &response);
                result = (result.0 || held, result.1 || opened);
            }).drop_without_applying_deltas();
            (centre, result)
        };
        let (at, _) = frame(0.0, vec![]);
        let button = |pressed| egui::Event::PointerButton {
            pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
        };
        assert_eq!(frame(0.1, vec![egui::Event::PointerMoved(at), button(true)]).1, (false, false));
        assert_eq!(frame(1.2, vec![]).1, (true, true));
        assert_eq!(frame(1.3, vec![button(false)]).1, (true, false));
        assert_eq!(frame(1.4, vec![]).1, (false, false));
    }
}

/// Commands that edit the open sheet or board by hand. Checks, Update PCB, output files and the
/// rest of the project's commands need no open tab.
fn document_command(command: &str) -> bool {
    ["edit.", "sch.place.", "pcb.place.", "pcb.route."].iter().any(|p| command.starts_with(p))
}

/// What a board's drawing was made from: anything that changes when the drawing does.
fn board_key(edits: u64, index: usize, board: &pcb::Board, drag: Option<coppercraft_model::geom::Point>, show: &panels::Show) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (edits, index, board.id.0, board.items.len(), board.components.len()).hash(&mut h);
    (drag.map(|d| (d.x, d.y)), show.kinds, view::SHOW_SPECIAL.load(std::sync::atomic::Ordering::Relaxed)).hash(&mut h);
    h.finish()
}

/// Height a menu may take below the cursor without leaving the window, with room for its frame.
pub(super) fn menu_room(ui: &egui::Ui) -> f32 {
    let bottom = ui.ctx().content_rect().bottom() - egui::Frame::menu(ui.style()).total_margin().bottom;
    (bottom - ui.cursor().top()).max(0.0)
}

/// The rows of a menu, for the editor `context` stands for. The panels in `open` have a tick.
fn show_entries(ui: &mut egui::Ui, entries: &[outline::Node], chosen: &mut Option<String>, keys: &keys::Keys, context: coppercraft_keymap::Context, open: &[String]) {
    // Submenu rows are flat like item rows, with their label where item labels start.
    let w = &mut ui.style_mut().visuals.widgets.inactive;
    (w.weak_bg_fill, w.bg_stroke) = (egui::Color32::TRANSPARENT, egui::Stroke::NONE);
    ui.spacing_mut().item_spacing.y = 0.0;
    let shortcut = |c: &str, path: Option<&str>| keys.column(c, context, path);
    let built = |c: &str| soon::works(c, context);
    let width = entries
        .iter()
        .map(|e| match &e.command {
            Some(c) => soon::row_width(ui, &e.label, shortcut(c, e.attr("path")).as_deref(), built(c)),
            None => soon::row_width(ui, &e.label, None, true),
        })
        .fold(0.0, f32::max);
    let room = menu_room(ui);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.set_width(width);
        ui.set_max_height(room);
        egui::ScrollArea::vertical().id_salt("menu_entries").min_scrolled_height(0.0).max_height(room).show(ui, |ui| {
            ui.set_width(width);
            for e in entries {
                if e.separator {
                    ui.separator();
                } else if !e.children.is_empty() {
                    let row = soon::menu_row(ui, width, e.attr("icon"), &e.label, e.accel, None, true);
                    let (tip, cy) = (row.rect.right() - 8.0, row.rect.center().y);
                    ui.painter().line(vec![pos2(tip - 4.0, cy - 4.0), pos2(tip, cy), pos2(tip - 4.0, cy + 4.0)], Stroke::new(1.2, solidcraft_theme::Tokens::get().form_dim));
                    let _ = egui::containers::menu::SubMenu::new().show(ui, &row, |ui| show_entries(ui, &e.children, chosen, keys, context, open));
                } else if let Some(c) = &e.command {
                    let ticked = open.contains(c) || frame_times::ticked(c);
                    let row = soon::menu_row(ui, width, e.attr("icon"), &e.label, e.accel, shortcut(c, e.attr("path")).as_deref(), built(c));
                    if ticked {
                        row.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, built(c), true, &e.label));
                        let m = pos2(row.rect.left() + 14.0, row.rect.center().y);
                        ui.painter().line(vec![m + vec2(-5.0, 0.0), m + vec2(-1.5, 3.5), m + vec2(5.0, -4.0)], Stroke::new(1.8, solidcraft_theme::Tokens::get().accent));
                    }
                    if row.clicked() {
                        *chosen = Some(c.clone());
                        ui.close();
                    }
                }
            }
        });
    });
}

impl eframe::App for Shell {
    /// An automated run leaves nothing behind for the next one.
    fn persist_egui_memory(&self) -> bool {
        !crate::splash::headless()
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        native_menu::note_cmd_w(&raw.events);
        self.dock_raw_input(raw);
        self.dev_raw_input(raw);
        self.dock_intercept(raw);
        self.pcb_tab_events(ctx, &mut raw.events);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let timing = self.frame_times.begin();
        self.v3_frame(frame);
        if let Some(gpu) = frame.wgpu_render_state() {
            view::budget::set_largest(gpu.device.limits().max_buffer_size);
        }
        let ctx = ui.ctx().clone();
        if let Ok(i) = std::env::var("COPPERCRAFT_DOC").map(|d| d.parse::<usize>().unwrap_or(0))
            && self.dev.frame == 0 && i < self.docs.len()
        {
            self.active = i;
        }
        // Messages pushed outside a command belong to the active document.
        self.messages.source.clear();
        self.messages.doc = self.docs.get(self.active).map(|d| d.name.clone()).unwrap_or_default();
        self.cmd_w_guard(&ctx);
        self.dev_frame(&ctx);
        self.control_frame(&ctx);
        self.agents_frame(&ctx);
        self.cross_frame();
        self.cross_follow(&ctx);
        self.auto_panels();
        self.open_dropped(&ctx);
        self.jobs_frame(&ctx);
        self.windows_frame(&ctx);
        self.updates_frame(&ctx);
        self.whats_new_window(&ctx);
        self.set_up_window(&ctx);
        self.report_window(&ctx);
        self.clean_keys(&ctx);
        if !self.home.active && self.annotation.is_none() && !self.job_running() {
            self.handle_keys(&ctx);
        }
        self.sync_recent_menus();
        if !self.native_menu_frame(&ctx) {
            egui::Panel::top("menu").show(ui, |ui| self.menu_bar(ui));
        }
        if viewcmds::status_shown() {
            egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        }
        self.new_project_dialog(&ctx);
        self.prefs_dialog(&ctx);
        self.annotation_dialog(&ctx);
        self.back_annotate_dialog(&ctx);
        self.param_manager_dialog(&ctx);
        let mut work = ui.available_rect_before_wrap();
        if self.home_page(ui) {
            self.windows_show(&ctx);
            self.update_card(&ctx, work);
            self.finish_key_save(&ctx);
            self.frame_times.end(timing);
            return;
        }
        // The document tabs and layer tabs stay above and below the canvas; the panels float
        // over the canvas between them.
        self.doc_tab_strip(ui);
        let none = self.pn_none_open();
        if let Some(i) = self.main_doc().filter(|&i| !none && self.docs[i].kind == DocKind::Pcb && !self.dr_is(i) && !self.st_is(i) && !self.bom_is(i)) {
            self.layer_strip(ui, i);
        }
        self.docks(ui, |this, ui, documents, over_panel| {
            work = documents;
            ui.scope_builder(egui::UiBuilder::new().max_rect(documents), |ui| {
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
                    if none {
                        return this.dt_empty(ui);
                    }
                    let t = std::time::Instant::now();
                    this.documents(ui, over_panel);
                    if this.dev.frame > 5 && !this.v3_benchmark_waiting()
                        && let Some(f) = this.dev.fps.as_mut()
                    {
                        f.canvas.push(t.elapsed().as_secs_f32() * 1000.0);
                    }
                });
            });
        });
        self.rules_editor(&ctx);
        self.sheet_sync_window(&ctx);
        self.pn_similar_window(&ctx);
        self.part_wizard(&ctx);
        self.eco_window(&ctx);
        self.stackup_window(&ctx);
        self.pour_manager(&ctx);
        self.oj_config_window(&ctx);
        self.oj_name_window(&ctx);
        self.component_links(&ctx);
        self.component_table(&ctx);
        self.schlib_prompt(&ctx);
        self.fp_prompt(&ctx);
        self.close_documents_window(&ctx);
        self.pick_place_window(&ctx);
        self.bom_export_window(&ctx);
        self.fill_mpns_dialog(&ctx);
        self.export_window(&ctx);
        self.convert_window(&ctx);
        self.ask_save_window(&ctx);
        self.export_anyway_window(&ctx);
        self.class_window(&ctx);
        self.libs_window(&ctx);
        self.compare_chooser(&ctx);
        self.store_windows(&ctx);
        self.bpaste_window(&ctx);
        self.page_setup_window(&ctx);
        self.stitch_window(&ctx);
        self.pad_array_window(&ctx);
        self.align_window(&ctx);
        self.panelize_window(&ctx);
        self.find_window(&ctx);
        self.file_menu_ui(&ctx);
        self.recovery(&ctx);
        self.edit_windows(&ctx);
        self.reports_windows(&ctx);
        self.jump_window(&ctx);
        self.sx_windows(&ctx);
        self.replace_window(&ctx);
        self.fpm_window(&ctx);
        self.view_windows(&ctx);
        self.altium_window(&ctx);
        self.kicad_window(&ctx);
        self.kicad_saved_card(&ctx, docking::bar_area(work));
        self.project_options_window(&ctx);
        self.sheet_marks_poll();
        self.windows_show(&ctx);
        self.update_card(&ctx, docking::bar_area(work));
        self.clean_popup(&ctx, work);
        self.search_window(&ctx);
        self.finish_key_save(&ctx);
        self.frame_times.end(timing);
    }
}

/// Where the copies of imported Altium files go. Tests give their own place.
fn originals() -> Option<std::path::PathBuf> {
    (!cfg!(test)).then(coppercraft_engine::altium_originals)
}

/// Whether a start with no file shows only Home. Scripted runs get an empty project to draw in,
/// unless they ask for Home.
pub(crate) fn starts_at_home() -> bool {
    home::at_start(false) && (!recovery::automated() || std::env::var_os("COPPERCRAFT_HOME").is_some())
}

/// The line under the name on the Home page.
pub(crate) fn home_version_line() -> String {
    format!("Schematic capture and PCB design  ·  Version {}", crate::version::label())
}

/// One line for Messages from a command's JSON result.
fn short(v: &serde_json::Value) -> String {
    summary::line(v)
}

#[cfg(test)]
mod tab_kind_tests {
    use super::*;

    #[test]
    fn a_report_tab_shows_no_sheet_or_board() {
        for kind in [DocKind::Schematic, DocKind::Pcb] {
            let doc = Doc::new(DocKey::Erc, "Report".into(), kind, Page::Report(0));
            assert_eq!((doc.sheet(), doc.board()), (None, None), "{kind:?}");
        }
    }
}

#[cfg(test)]
mod sheet_cache_tests {
    use super::*;

    #[test]
    fn net_colours_use_the_replacement_project_with_equal_edit_counts() {
        fn project(name: &str) -> (Session, coppercraft_model::Id) {
            let mut session = coppercraft_engine::session();
            session.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
            session.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["200mil", 0], "designator": "R1"})).unwrap();
            let wire = session.run("sch.place.wire", json!({"sheet": 0, "points": [[0, 0], ["1000mil", 0]]})).unwrap();
            session.run("sch.place.net_label", json!({"sheet": 0, "at": [0, 0], "text": name})).unwrap();
            (session, coppercraft_model::Id(wire["id"].as_u64().unwrap()))
        }

        let (first, first_wire) = project("FIRST");
        let (second, second_wire) = project("SECOND");
        assert_eq!(first.edits, second.edits);
        assert_eq!(first_wire, second_wire);
        let mut shell = Shell::new(&egui::Context::default(), None);
        for (session, wire, name) in [(first, first_wire, "FIRST"), (second, second_wire, "SECOND")] {
            shell.replace_project_session(session);
            assert_eq!(shell.sheet_netlist().items.get(&(0, wire)).map(String::as_str), Some(name));
        }
    }

    #[test]
    fn an_unedited_project_does_not_show_the_last_ones_rows() {
        let project = |des: &str, net: &str| {
            let mut s = coppercraft_engine::session();
            s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [0, 0], "designator": des})).unwrap();
            s.run("pcb.board.add", json!({"name": "B"})).unwrap();
            s.run("pcb.pour.add", json!({"board": 0, "net": net, "layer": "top", "points": [[0, 0], ["5mm", 0], ["5mm", "5mm"]], "settings": {"remove_islands": false}})).unwrap();
            s.project
        };
        let (a, b) = (project("R1", "NETA"), project("C7", "NETB"));
        let mut shell = Shell::new(&egui::Context::default(), None);
        let check = |shell: &mut Shell, des: &str, net: &str, not: &str| {
            let (rows, nav) = (shell.variant_rows().to_string(), format!("{:?}", shell.pn_nav(0).unwrap()));
            assert!(rows.contains(des) && !rows.contains(not), "Variant Management: {rows}");
            assert!(nav.contains(des) && !nav.contains(not), "Navigator: {nav}");
            assert_eq!(shell.pour_rows(0)[0].net.as_deref(), Some(net));
        };
        // Another project opened: a new session, whose edit count starts at 0 again.
        for (p, des, net, not) in [(&a, "R1", "NETA", "C7"), (&b, "C7", "NETB", "R1")] {
            shell.replace_project_session(coppercraft_engine::session_with(p.clone()));
            assert_eq!(shell.session.edits, 0);
            check(&mut shell, des, net, not);
            shell.show_param_manager();
            // OK in a Rules window left open would write the old project's rules into the new one.
            assert!(!shell.rules_ed.open);
            shell.open_rules_editor(0);
        }
        // The same session with another project in it, as restoring a revision does.
        let (generation, replacement) = (shell.session.project_generation(), shell.session.project_replacement());
        shell.session.replace(a, None);
        shell.refresh_project_references(generation, replacement);
        assert_eq!(shell.session.edits, 0);
        check(&mut shell, "R1", "NETA", "C7");
        // Values typed for the old project's parts are not kept for the new one's.
        assert!(shell.param_manager.is_none());
        assert!(!shell.rules_ed.open);
    }

    #[test]
    fn rules_from_a_drc_report_tab_open_the_reported_board() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.session.run("pcb.board.add", json!({"name": "Second"})).unwrap();
        shell.session.run("pcb.outline.rect", json!({"board": 1, "a": [0, 0], "b": ["20mm", "20mm"]})).unwrap();
        shell.rebuild_docs();
        let drc = shell.session.run("pcb.drc", json!({"board": 1})).unwrap();
        let report = shell.drc_report(1, &drc);
        shell.add_check_report(report);
        assert!(shell.dr_is(shell.active) && shell.board_index().is_none(), "the report tab is in front");
        shell.dispatch("pcb.rules");
        assert!(shell.rules_ed.open, "Design > Rules opens on the board the report is about");
    }

    #[test]
    fn same_sheet_cache_key_rebuilds_after_session_replacement() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        let project = coppercraft_model::Project {
            sheets: vec![coppercraft_model::sch::Sheet::default().into()],
            ..Default::default()
        };
        assert!(shell.sheet_cache.update(42, &project, 0, None, None));
        assert!(!shell.sheet_cache.update(42, &project, 0, None, None));
        shell.replace_project_session(coppercraft_engine::session());
        assert!(shell.sheet_cache.update(42, &project, 0, None, None));
    }

    /// Ctrl+Z takes back edits, not what the user chose to look at.
    #[test]
    fn undo_leaves_the_layers_and_highlights_on_screen() {
        let ctx = egui::Context::default();
        let mut s = Shell::new(&ctx, None);
        s.session.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["20mm", "20mm"]})).unwrap();
        s.session.run("pcb.board.options", json!({"board": 0, "hidden_layers": ["multi_layer"]})).unwrap();
        s.rebuild_docs();
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("a board tab");
        let frames = |s: &mut Shell| {
            for _ in 0..3 {
                let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0)));
                ctx.run_ui(egui::RawInput { screen_rect, ..Default::default() }, |ui| s.canvas(ui, false)).textures_delta.clear();
            }
        };
        let shown = |s: &Shell, l| s.layers.iter().find(|x| x.id == l).map(|x| x.visible);
        frames(&mut s);
        assert_eq!(shown(&s, pcb::Layer::MultiLayer), Some(false), "the board opens as it was saved");
        s.layers.iter_mut().for_each(|l| l.visible = l.id != pcb::Layer::TopPaste);
        s.pn.lit = Some((0, Default::default()));
        s.session.run("pcb.place.line", json!({"board": 0, "layer": "top", "width": "0.2mm", "points": [["1mm", "1mm"], ["5mm", "1mm"]]})).unwrap();
        for command in ["edit.undo", "edit.undo", "edit.redo"] {
            s.dispatch(command);
            frames(&mut s);
            assert_eq!((shown(&s, pcb::Layer::MultiLayer), shown(&s, pcb::Layer::TopPaste)), (Some(true), Some(false)), "{command}");
            assert!(s.pn.lit.is_some(), "{command}");
        }
        // Another project opens as it was saved.
        s.replace_project_session(coppercraft_engine::session());
        assert!(s.pn.lit.is_none() && s.layer_views.board.is_none());
    }

    /// A board opens without the layers it hides, and comes back as it was left (#849).
    #[test]
    fn each_board_opens_with_its_own_layers() {
        let board = |id: u64, hidden: &[pcb::Layer]| pcb::Board { id: coppercraft_model::Id(id), options: Some(pcb::BoardOptions { hidden_layers: hidden.to_vec(), ..Default::default() }), ..Default::default() };
        let (a, b) = (board(1, &[pcb::Layer::TopPaste]), board(2, &[]));
        let mut layers = default_layers();
        let mut views = LayerViews::default();
        let hidden = |layers: &[Layer]| -> Vec<pcb::Layer> { layers.iter().filter(|l| !l.visible).map(|l| l.id).collect() };
        views.open(&mut layers, &a);
        assert_eq!(hidden(&layers), [pcb::Layer::TopPaste]);
        // Shown again by hand: an edit to the board leaves it so.
        hide_layers(&mut layers, &[pcb::Layer::KeepOut]);
        let left = hidden(&layers);
        views.note(&layers);
        views.open(&mut layers, &a);
        assert_eq!(hidden(&layers), left);
        views.note(&layers);
        views.open(&mut layers, &b);
        assert_eq!(hidden(&layers), []);
        views.note(&layers);
        views.open(&mut layers, &a);
        assert_eq!(hidden(&layers), left);
        // A layer that leaves the list and comes back is as it was.
        let mut fewer: Vec<Layer> = default_layers().into_iter().filter(|l| l.id != pcb::Layer::KeepOut).collect();
        views.note(&layers);
        views.open(&mut fewer, &a);
        views.note(&fewer);
        views.open(&mut layers, &a);
        assert_eq!(hidden(&layers), left);
    }

    /// Undo does not change which layers are shown: showing or hiding a layer is not an undo step (#307).
    #[test]
    fn undo_leaves_the_layers_shown_alone() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.session.run("pcb.board.add", json!({"name": "Board"})).unwrap();
        s.session.run("sch.sheet.add", json!({"name": "Sheet"})).unwrap();
        let hidden = |s: &Shell| -> Vec<pcb::Layer> { s.layers.iter().filter(|l| !l.visible).map(|l| l.id).collect() };
        // The board is on screen, and a layer is hidden by hand.
        let board = s.session.project.boards[0].clone();
        s.layer_views.open(&mut s.layers, &board);
        s.layers[0].visible = false;
        let before = hidden(&s);
        // As the canvas does each frame.
        s.layer_views.note(&s.layers);
        s.engine("edit.undo", json!({}));
        // The next frame draws the board again, as the canvas does.
        let board = s.session.project.boards[0].clone();
        s.layer_views.open(&mut s.layers, &board);
        assert_eq!(hidden(&s), before, "undo changed which layers are shown");
    }
}
