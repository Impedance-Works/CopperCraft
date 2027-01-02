//! The Altium-style panels beyond Projects, Properties, Messages and Components; View > Panels turns
//! them on and off. Panels read the session's project; anything that changes the design runs an
//! engine command.

pub(super) mod arrays;
mod board;
pub(super) mod dimprops;
pub(super) use board::layer_looks;
mod found;
mod fp_wizard;
pub(super) mod generic_props;
pub(super) use fp_wizard::{Wizard, draw_land};
mod impedance;
mod components;
mod generics;
mod libfilter;
mod libs_window;
mod library;
mod navigator;
mod netprops;
pub(in crate::shell) mod mpn_row;
pub(super) use library::{PartDrag, footprint_preview, symbol_preview};
mod objects;
mod params;
mod pcb_panel;
pub(in crate::shell) mod part_text;
mod query;
mod rules_panel;
mod schprops;
pub(super) use params::eye;
pub(super) use project::trust_badge;
pub(super) use schprops::{fields_in as sch_fields_in, harness_types, justify_pick, value_text, waived};
pub(in crate::shell) mod stack;
pub(in crate::shell) mod stack_draw;
mod partedit;
pub(super) use partedit::{PeTool, footprint_source};
mod project;
mod project_find;
mod project_libs;
pub(in crate::shell) mod project_marks;
pub(super) use project_marks::Seen;
mod project_nodes;
mod project_tree;
mod supplier;
pub(super) use supplier::SupplierJob;
mod tables;
#[cfg(test)]
mod timing;
mod view_config;

use super::{DocKind, Shell, panel_parts};
use crate::view;
use coppercraft_engine::Sel;
use coppercraft_model::geom::{Coord, Rect as GRect};
use coppercraft_model::pcb;
use egui::{Color32, Modifiers, Sense, Ui, pos2, vec2};
use serde_json::json;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

/// What was worked out last, or why it could not be, with the key it was worked out for.
type Kept<K, T> = Option<(K, Result<T, String>)>;

/// A table of parts and the notes that go with it.
type BillAndNotes = (Rc<super::bom_table::Bill>, Vec<String>);

/// A click on row `i` of `n` rows, keyed by `key`: Cmd/Ctrl adds or takes it out, Shift takes the
/// run from the row picked last without Shift (or Cmd/Ctrl), and a plain click picks it alone.
pub(in crate::shell) fn pick_rows<K: Ord + Clone>(sel: &mut BTreeSet<K>, anchor: &mut Option<K>, n: usize, key: impl Fn(usize) -> K, i: usize, held: Modifiers) {
    let k = key(i);
    let at = |k: &K| (0..n).find(|&j| key(j) == k.clone());
    if held.shift && let Some(a) = anchor.as_ref().and_then(|a| at(a)) {
        let (lo, hi) = (a.min(i), a.max(i));
        *sel = (lo..=hi).map(&key).collect();
    } else if held.command || held.ctrl {
        if !sel.remove(&k) {
            sel.insert(k.clone());
        }
        *anchor = Some(k);
    } else {
        *sel = [k.clone()].into();
        *anchor = Some(k);
    }
}

/// What Layers and Display shows: object kinds (by [`view::OBJECT_KINDS`]), the ratsnest, and
/// how layers other than the current one are drawn.
pub struct Show {
    pub kinds: [bool; 9],
    pub rats: bool,
    /// Draw layers other than the current one at [`DIM`] strength.
    pub dim: bool,
    /// Single layer mode (Shift+S): the current layer and the multi-layer pads stand alone.
    pub single: bool,
    /// How single layer mode treats the other layers.
    pub single_style: SingleStyle,
    /// Layers and Display's tab: Layers & Colors or View Options.
    pub tab: u8,
    /// List only the layers that have something on them.
    pub used_only: bool,
}

/// Altium's single layer modes: other layers hidden, drawn in grey by brightness, or all in one grey.
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum SingleStyle {
    #[default]
    Hide,
    GrayScale,
    Monochrome,
}

/// How strongly inactive layers are drawn while "Dim inactive layers" is on.
pub const DIM: f32 = 0.4;

impl Default for Show {
    fn default() -> Self {
        Self { kinds: [true; 9], rats: true, dim: true, single: false, single_style: SingleStyle::Hide, tab: 0, used_only: false }
    }
}

/// The single layer modes in the order Shift+S goes through them. The first is off.
pub const SINGLE_MODES: [&str; 4] = ["Off", "Hide Other Layers", "Gray Scale Other Layers", "Monochrome Other Layers"];

impl Show {
    /// The current mode, as an index into `SINGLE_MODES`.
    pub fn single_mode(&self) -> usize {
        if self.single { 1 + self.single_style as usize } else { 0 }
    }

    pub fn set_single_mode(&mut self, mode: usize) {
        self.single = mode > 0;
        self.single_style = [SingleStyle::Hide, SingleStyle::Hide, SingleStyle::GrayScale, SingleStyle::Monochrome][mode];
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum PcbMode {
    #[default]
    Nets,
    Components,
}

#[derive(Default)]
pub struct State {
    /// What Properties shows of the selection, kept while nothing changes.
    pub(super) props: Option<Box<super::props::view::View>>,
    /// The package picked for a generic part while its pinout is chosen.
    pub(super) generic_pick: Option<String>,
    /// The same for a board with nothing selected.
    pub(super) board_facts: Option<super::board_panel::Facts>,
    pcb_mode: PcbMode,
    pcb: pcb_panel::PcbPanel,
    /// The PCB List and the SCH List.
    lists: [tables::List; 2],
    /// Schematic Navigator: the documents view (index into `navigator::VIEWS`), Interactive Navigation and the Zooming highlight method.
    nav_view: usize,
    nav_interactive: bool,
    nav: navigator::Panel,
    /// Compiled once per edit: the Navigator's rows for (edit count, view), and Interactive Navigation's net for (edit count, sheet, item).
    nav_cache: Kept<(u64, usize), Rc<navigator::Nav>>,
    net_cache: Kept<(u64, usize, u64), Rc<navigator::Net>>,
    /// What picking in the PCB panel or applying a filter does, on a board and on a sheet.
    picks: query::Choices,
    /// What the PCB panel or the PCB Filter lit up on a board, besides the highlighted net.
    pub(in crate::shell) lit: Option<(usize, HashSet<view::Owner>)>,
    pub show: Show,
    /// What the last design rule check found, whoever ran it, and the panel that lists it.
    pub(in crate::shell) checked: Option<Rc<found::Checked>>,
    pub(in crate::shell) rules: rules_panel::RulesPanel,
    /// Text of the table cell being edited, by cell key.
    pub(super) cells: HashMap<String, String>,
    /// Sheets and boards (by Id) whose tabs the user closed.
    pub(super) closed: std::collections::HashSet<u64>,
    /// The project file the tabs are of.
    pub(super) path: Option<std::path::PathBuf>,
    /// The document being renamed in the Projects tree, and the name typed so far.
    renaming: Option<(DocKind, usize, String)>,
    /// The Projects panel: its tree, the libraries in it, the results of the last checks and of
    /// git, the search text and what it found, and each sheet's place in the hierarchy (per edit
    /// count).
    pub(in crate::shell) tree: project_tree::Panel,
    libs: Option<(project_libs::Made, std::rc::Rc<Vec<project_libs::Lib>>)>,
    pub(in crate::shell) marks: project_marks::Marks,
    find: String,
    found: Option<((u64, String), Vec<project_find::Hit>)>,
    sheet_tree: Option<(u64, Vec<(usize, usize)>)>,
    /// The question about a footprint that is being asked.
    pub(in crate::shell) fp_ask: Option<super::footprint_tools::Ask>,
    /// Open footprints (by id) that were opened from a part, and which.
    pub(in crate::shell) fp_from: HashMap<String, String>,
    /// The question before a save that changes several parts, and what it was answered for since it was opened.
    pub(in crate::shell) fp_save: Option<super::footprint_tools::save::Question>,
    pub(in crate::shell) fp_asked: std::collections::HashSet<String>,
    /// File names, keyed by the save path and each document's id and name.
    names: Option<NamesKey>,
    /// The Find Similar Objects window.
    similar: Option<objects::Similar>,
    /// The Pick and Place window is open.
    pnp_open: bool,
    /// Its table, keyed by the edit count, the project and the request that made it.
    pnp_table: Kept<(u64, u64, String), BillAndNotes>,
    pnp_drawn: super::bom_table::Table,
    /// Dev hook commands to run after the clicks.
    later: Vec<String>,
    /// The panel at the front of the bottom dock last frame, to size the dock when it changes.
    bottom_last: Option<String>,
    /// The part highlighted in the Components panel.
    lib_pick: Option<String>,
    /// The library the Components list is scoped to (empty: all of them).
    lib_scope: String,
    /// Add/Remove Library: the form for a git library and the last result.
    lib_form: [String; 3],
    lib_out: Option<Result<String, String>>,
    /// The command that waits there for a yes to the library's address, its parameters and the address.
    lib_asked: Option<(&'static str, serde_json::Value, String)>,
    /// The Find Parts panel: the text typed, the running background search (its
    /// answer arrives here) and the rest of it.
    pub(super) sup_query: String,
    pub(super) sup_job: Option<supplier::SupplierJob>,
    sup: supplier::Panel,
    /// Tools > Footprint Manager, while it is open.
    pub fpm: Option<super::fp_manager::FpManager>,
    /// What the Components panel worked out, and which of its folds are open.
    comps: components::Panel,
    /// The Generic parts view: what is picked there and the packages and pinouts chosen so far.
    generic: generics::State,
    lib_filter: coppercraft_parts::Filter,
    /// The parameter names the library's parts have, for the parameter filter (with that size too).
    lib_params: Option<(usize, Vec<String>)>,
    /// Components panel: list parts under Source / Kind folders; `lib_closed` holds the folded ones.
    lib_tree: bool,
    lib_closed: std::collections::HashSet<String>,
    /// The part being placed and the value it is placed with.
    place_value: (String, String),
    /// The designator typed for the part being placed (empty: the prefix and `?`); it counts up.
    place_des: String,
    /// The symbol and footprint editor.
    pub(in crate::shell) pe: partedit::PeState,
    /// The PCB Filter and the SCH Filter.
    finds: [query::Find; 2],
    /// The SCH Filter's Mask: the sheet and the objects left clear (the rest fades).
    pub(in crate::shell) sch_mask: Option<(usize, Vec<u64>)>,
    /// Net Classes: the name typed for a new class.
    class_new: String,
    /// The Add/Remove Library window is open.
    pub(in crate::shell) libs_open: bool,
    /// The Object Class Explorer window is open, and the class kind it shows.
    pub(in crate::shell) classes_open: bool,
    class_kind: usize,
    /// Component Links: the board it shows while open, and the schematic part picked for each unlinked part.
    pub(in crate::shell) links_board: Option<usize>,
    /// Component Management, while it is open.
    pub(in crate::shell) part_prompt: Option<super::schlib_tools::Prompt>,
    pub components: Option<super::component_mgmt::ComponentTable>,
    /// What the Component Links window lists, by edits, project and board.
    pub(in crate::shell) links: crate::shell::dialog::Kept<(u64, u64, usize), Result<serde_json::Value, String>>,
    pub(in crate::shell) links_pick: std::collections::HashMap<String, String>,
    /// The boards (by id) whose Layer Stack Manager tab is open.
    pub(in crate::shell) stacks: Vec<u64>,
    /// The stack row clicked in the Layer Stack Manager's table or drawing, and the one the
    /// pointer was on last frame; `stack_reveal` scrolls the table to a row picked in the drawing.
    pub(in crate::shell) stack_pick: Option<usize>,
    pub(in crate::shell) stack_hover: Option<usize>,
    stack_reveal: bool,
}

type NamesKey = ((Option<std::path::PathBuf>, Vec<(u64, String)>), coppercraft_model::file::DocNames);

impl State {
    /// A new panels state: the Components panel opens on the generic parts.
    pub(super) fn new() -> Self {
        Self { lib_scope: generics::SCOPE.to_string(), lib_closed: generics::default_closed(), ..Self::default() }
    }

    /// Show `id` in the Components panel: its generic in the Generic parts view, or the part itself.
    fn pick_part(&mut self, id: &str) {
        self.lib_pick = Some(id.to_string());
        self.generic.picked = coppercraft_parts::generics::of_part(id).map(|(g, _)| g.name.clone());
    }

    /// Drop what was worked out from the project as it was.
    pub(super) fn forget(&mut self) {
        (self.nav_cache, self.net_cache, self.pnp_table, self.checked) = (None, None, None, None);
        self.rules = Default::default();
        self.nav.forget();
        self.pcb.forget();
        self.lists.iter_mut().for_each(tables::List::forget);
        self.finds.iter_mut().for_each(|f| f.out = None);
        (self.found, self.sheet_tree) = (None, None);
        self.generic_pick = None;
        self.find.clear();
        (self.libs, self.fp_ask) = Default::default();
        self.fp_from.clear();
        self.fp_save = None;
        self.fp_asked.clear();
    }

    /// Drop what is picked to stand out on a board: another project is open.
    pub(super) fn forget_view(&mut self) {
        (self.lit, self.pcb) = Default::default();
    }

    /// Drop the Projects panel's folds and marks: another project is open.
    pub(super) fn forget_tree(&mut self) {
        (self.tree, self.renaming) = (Default::default(), None);
        self.marks.forget();
    }

    /// What stands out on `board`: `net` and what a panel lit up there.
    pub(in crate::shell) fn lit(&self, board: usize, net: Option<pcb::NetId>) -> view::Lit<'_> {
        let ids = self.lit.as_ref().filter(|l| l.0 == board).map(|l| &l.1);
        view::Lit { net, ids, rest: self.picks.0[query::BOARD].others.rest() }
    }

    /// The objects of `sheet` that stand out, and how opaque the veil over the others is.
    pub(in crate::shell) fn sch_masked(&self, sheet: usize) -> Option<(&[u64], u8)> {
        let veil = self.picks.0[query::SHEET].others.veil()?;
        self.sch_mask.as_ref().filter(|m| m.0 == sheet).map(|m| (m.1.as_slice(), veil))
    }

    /// Show only `ids` of `sheet` clearly, whatever Others was set to.
    fn mask_sheet(&mut self, sheet: usize, ids: Vec<u64>) {
        self.picks.0[query::SHEET].stand_out();
        self.sch_mask = Some((sheet, ids));
    }

    /// Show the others as before on both boards and sheets.
    pub(in crate::shell) fn unmask(&mut self) {
        (self.sch_mask, self.lit) = (None, None);
    }

    /// The board as the canvas should draw it, without the object kinds hidden in Layers and Display.
    pub fn board_view<'a>(&self, b: &'a pcb::Board) -> std::borrow::Cow<'a, pcb::Board> {
        let s = &self.show;
        if s.kinds.iter().all(|on| *on) {
            return std::borrow::Cow::Borrowed(b);
        }
        let keep = |k: &pcb::Kind| s.kinds[crate::view::object_kind(k)];
        let mut b = b.clone();
        b.items.retain(|i| keep(&i.kind));
        for c in &mut b.components {
            c.footprint.items.retain(|i| keep(&i.kind));
        }
        std::borrow::Cow::Owned(b)
    }
}

/// The part and value of a `value:` dev hook: `value:RES-0603=4k7`.
fn dev_value(p: &str) -> (&str, &str) {
    let rest = p.strip_prefix("value:").unwrap_or(p);
    rest.split_once('=').unwrap_or((rest, ""))
}

/// One line saying what a panel that is not built yet will do.
fn about(id: &str) -> &'static str {
    match id {
        "view.panel.snippets" => "Save a selection as a reusable snippet and place it into any sheet or board.",
        "view.panel.todo" => "Notes and tasks pinned to the project, ticked off as the design moves along.",
        _ => "This panel is on the way.",
    }
}

impl Shell {
    /// The content of a docked panel the shell itself does not draw.
    pub(super) fn panel_body(&mut self, ui: &mut Ui, id: &str, label: &str) {
        match id {
            "view.panel.navigator" => self.pn_navigator(ui),
            "view.panel.pcb" => self.pn_pcb(ui),
            "view.panel.pcb_list" => self.pn_pcb_list(ui),
            "view.panel.sch_list" => self.pn_sch_list(ui),
            "view.panel.view_configuration" => self.pn_view_config(ui),
            "view.panel.pcb_filter" => self.pn_filter(ui),
            "view.panel.sch_filter" => self.pn_sch_filter(ui),
            "view.panel.pcb_rules_and_violations" => self.pn_rules(ui),
            "view.panel.storage_manager" => self.store_panel(ui),
            "view.panel.differences" => self.compare_panel(ui),
            _ => panel_parts::unbuilt(ui, label, about(id)),
        }
    }

    /// Dev hook: `COPPERCRAFT_PANELS="view.panel.pcb,view.panel.log"` opens panels;
    /// `cmd:<id>` runs a menu command, such as `cmd:sch.place.port`; `after:<id>` runs one after
    /// the COPPERCRAFT_CLICKS, such as `after:edit.find_similar` on the clicked object; `query:<q>`
    /// applies a PCB Filter query (`+` for spaces), `schquery:<q>` an SCH Filter one, `hl:<net>` highlights a net and `be:` drives
    /// the board editing dialogs (shell/board_edit.rs), `bp:` the board's Properties (shell/board_props.rs).
    pub(super) fn pn_dev(&mut self) {
        let Ok(list) = std::env::var("COPPERCRAFT_PANELS") else { return };
        for p in list.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            match p {
                "pm:ok" => self.pm_dev_ok(),
                "components" => self.pn.pcb_mode = PcbMode::Components,
                "classes" => self.pn.pcb_mode = PcbMode::Nets,
                p if p.starts_with("schquery:") => self.pn.finds[query::SHEET].set(&p[9..].replace('+', " "), true),
                p if p.starts_with("query:") => self.pn.finds[query::BOARD].set(&p[6..].replace('+', " "), true),
                p if p.starts_with("supplier:") => {
                    self.pn.sup_query = p[9..].replace('+', " ");
                    let q = self.pn.sup_query.clone();
                    let found = self.session.run("part.search.supplier", serde_json::json!({"query": q, "limit": 25})).map_err(|e| e.to_string());
                    self.supplier_show(&q, found);
                    self.show_panel("view.panel.manufacturer_part_search");
                }
                p if p.starts_with("hl:") => self.set_net_hl(Some(p[3..].to_string())),
                p if p.starts_with("be:") => self.be_dev(&p[3..]),
                p if p.starts_with("bp:") => self.bp_dev(&p[3..]),
                p if p.starts_with("sf:") => self.sf_dev(&p[3..]),
                "drc" => {
                    if let Some(b) = self.board_index() {
                        self.run_drc_then(b, false, |_, _| {});
                    }
                }
                p if p.starts_with("cmd:") => self.dispatch(&p[4..]),
                p if p.starts_with("search:") => self.opts.search = p[7..].replace('+', " "),
                p if p.starts_with("place:") => self.pn_place(p[6..].to_string()),
                p if p.starts_with("pick:") => self.pn.pick_part(&p[5..]),
                p if p.starts_with("value:") => {
                    // value:RES-0603=4k7, the value that part is placed with.
                    let (part, v) = dev_value(p);
                    self.pn.place_value = (part.to_string(), v.to_string());
                }
                p if p.starts_with("after:") => self.pn.later.push(p[6..].to_string()),
                p => self.show_panel(p),
            }
        }
    }

    /// The height to open the bottom dock at, for the one frame a panel comes to its front: enough
    /// for the panel's content (BOM lines, messages), within limits. None keeps the size the user set.
    pub(in crate::shell) fn pn_bottom_size(&mut self) -> Option<f32> {
        let shown = self.dock_tab[2].clone();
        if shown == self.pn.bottom_last {
            return None;
        }
        self.pn.bottom_last = shown.clone();
        // Dock tab strip, panel header and a margin, then about 20 points per line.
        let lines = |n: usize, extra: usize, max: f32| Some((((n + extra) as f32) * 20.0 + 48.0).clamp(160.0, max));
        match shown.as_deref()? {
            "view.panel.messages" => lines(self.messages.design_len(), 1, 320.0),
            // The class list, or it is not worth docking at the bottom.
            "view.panel.pcb_rules_and_violations" => Some(300.0),
            "view.panel.log" => lines(self.messages.len() - self.messages.design_len(), 1, 320.0),
            "view.panel.storage_manager" | "view.panel.differences" => Some(320.0),
            // Nothing but what it is for, until it is built.
            "view.panel.todo" => Some(160.0),
            _ => None,
        }
    }

    // ---- helpers shared by the panels

    /// A typed length: a bare number is in the current units.
    pub(super) fn pn_parse(&self, s: &str) -> Option<Coord> {
        let s = with_unit(s, self.units_mm);
        serde_json::from_value::<coppercraft_engine::commands::Len>(json!(s)).ok().map(|l| l.0)
    }

    pub(super) fn pn_select(&mut self, items: Vec<Sel>) {
        // Selecting changes nothing in the design, so it is not logged in Messages.
        let _ = self.session.run("edit.select", json!({"items": items}));
    }

    /// Centre the view on `r` and zoom so it fills a good part of the canvas.
    pub(super) fn pn_zoom_to(&mut self, r: GRect) {
        let Some(doc) = self.docs.get_mut(self.active) else { return };
        let mil = |c: Coord| c as f32 / view::NM_PER_MIL;
        let c = r.centre();
        doc.centre = pos2(mil(c.x), mil(c.y));
        let size = mil(r.width().max(r.height())).max(100.0);
        doc.zoom = (500.0 / size).clamp(0.005, 50.0);
    }
}

/// An editable table cell. Returns the new text when the user commits a change (Enter or
/// clicking away, not Esc); while not being edited it always shows the model's value.
fn cell(ui: &mut Ui, cells: &mut HashMap<String, String>, key: String, now: &str, width: f32) -> Option<String> {
    let size = vec2(width, ui.spacing().interact_size.y);
    cell_as(ui, cells, key, now, |buf| egui::TextEdit::singleline(buf).min_size(size).desired_width(width))
}

fn cell_as(ui: &mut Ui, cells: &mut HashMap<String, String>, key: String, now: &str, edit: impl Fn(&mut String) -> egui::TextEdit<'_>) -> Option<String> {
    let key = super::prop_rows::window_key(ui, key);
    let buf = cells.entry(key.clone()).or_insert_with(|| now.to_string());
    let mut r = ui.add(edit(buf));
    if now.chars().count() as f32 * 6.0 > r.rect.width() {
        r = r.on_hover_text(now);
    }
    if r.lost_focus() {
        let out = (!super::prop_rows::dropped(ui) && buf.as_str() != now).then(|| buf.clone());
        cells.remove(&key);
        return out;
    }
    if !r.has_focus() {
        cells.remove(&key);
    }
    None
}

/// [`cell`] for text of several lines: Enter starts a new line, and clicking away commits.
pub(super) fn cell_lines(ui: &mut Ui, cells: &mut HashMap<String, String>, key: String, now: &str) -> Option<String> {
    // Only a cell being typed in keeps its text from one frame to the next.
    let focused = cells.contains_key(&super::prop_rows::window_key(ui, key.clone()));
    let (size, width) = (super::prop_rows::text_size(ui), ui.available_width());
    cell_as(ui, cells, key, now, |buf| super::prop_rows::lines_box(buf, "", focused, size, width))
}

/// A small coloured square, as the layer swatches.
fn swatch(ui: &mut Ui, color: Color32) {
    let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
    ui.painter().rect_filled(r, 1.0, color);
}

/// A length as a plain number in mm or mil, rounded to the grid's precision (1 um, 0.01 mil) with
/// trailing zeros trimmed: 150000 nm is "0.15" in mm. Used by every panel and the rules editor.
pub(in crate::shell) fn len_number(nm: Coord, mm: bool) -> String {
    let s = if mm { format!("{:.3}", nm as f64 / 1e6) } else { format!("{:.2}", nm as f64 / view::NM_PER_MIL as f64) };
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { &s };
    if s == "-0" { "0".into() } else { s.to_string() }
}

/// A typed length: a bare number takes the given unit, anything else goes to the engine as typed.
pub(in crate::shell) fn with_unit(t: &str, mm: bool) -> String {
    let t = t.trim();
    if t.parse::<f64>().is_ok() { format!("{t}{}", if mm { "mm" } else { "mil" }) } else { t.to_string() }
}

/// A length with its unit: "0.15mm" or "5.91mil".
pub(in crate::shell) fn len_text(nm: Coord, mm: bool) -> String {
    format!("{}{}", len_number(nm, mm), if mm { "mm" } else { "mil" })
}

/// A grid for a command: the text of [`len_text`] where that is exact, so a message can name it as
/// the person knows it, else nanometres.
pub(in crate::shell) fn grid_param(nm: Coord, mm: bool) -> serde_json::Value {
    let exact = len_number(nm, mm).parse::<f64>().is_ok_and(|n| (n * if mm { 1e6 } else { 25_400.0 }).round() as Coord == nm);
    if exact { len_text(nm, mm).into() } else { nm.into() }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_value_hook_without_an_equals_sign_still_names_the_part() {
        assert_eq!(super::dev_value("value:RES-0603"), ("RES-0603", ""));
        assert_eq!(super::dev_value("value:RES-0603=4k7"), ("RES-0603", "4k7"));
    }

    #[test]
    fn a_grid_is_never_rounded() {
        assert_eq!(super::grid_param(150_000, true), "0.15mm");
        assert_eq!(super::grid_param(635_000, false), "25mil");
        assert_eq!(super::grid_param(150_000, false), 150_000, "5.91mil is another grid");
    }

    #[test]
    fn lengths_are_rounded_and_trimmed() {
        assert_eq!(super::len_text(150_000, true), "0.15mm");
        assert_eq!(super::len_text(150_000, false), "5.91mil");
        assert_eq!(super::len_text(254_000, false), "10mil");
        assert_eq!(super::len_text(-1, true), "0mm");
        assert_eq!(super::len_number(2_540_000, true), "2.54");
        assert_eq!(super::with_unit("2.5", true), "2.5mm");
        assert_eq!(super::with_unit(" 100mil", true), "100mil");
    }

    /// A table cell (parameters, pins, net classes): Enter keeps what was typed, Esc drops it.
    #[test]
    fn esc_drops_what_was_typed_in_a_cell() {
        use egui::{Event, Key, Modifiers};
        for (key, kept) in [(Key::Enter, Some("10k4".to_string())), (Key::Escape, None)] {
            let (ctx, mut cells) = (egui::Context::default(), std::collections::HashMap::new());
            let mut frame = |events: Vec<Event>, focus: bool| {
                let mut out = None;
                let input = egui::RawInput { events, focused: true, ..Default::default() };
                ctx.run_ui(input, |ui| {
                    let id = egui::Id::new("test-cell");
                    out = super::cell_as(ui, &mut cells, "k".into(), "10k", |buf| egui::TextEdit::singleline(buf).id(id));
                    if focus {
                        ui.memory_mut(|m| m.request_focus(id));
                    }
                })
                .textures_delta
                .clear();
                out
            };
            frame(vec![], true);
            frame(vec![], false);
            frame(vec![Event::Key { key: Key::End, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }, Event::Text("4".into())], false);
            let press = Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
            assert_eq!(frame(vec![press], false), kept, "{}", key.name());
        }
    }
}
