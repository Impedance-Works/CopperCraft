//! Tools > Preferences, with a category tree on the left, the page on the right,
//! and OK / Cancel / Apply. Stored as prefs.json in the app data folder. Covers the default units,
//! the schematic and PCB snap grids, the autosave interval, the dark or light theme, the keyboard
//! preset (Altium, KiCad or the User preset, with a searchable, rebindable table), cross probing,
//! the output folder, new sheets' paper and template, and the board's color set and layer colors. The Schematic
//! branch has eight pages; settings not built yet show greyed with a Soon badge. Every setting
//! takes effect on OK or Apply. Dev: `COPPERCRAFT_PREFS=<page>` (general, autosave, keys,
//! navigation, outputs, device_sheets, schematic, schematic.grids and the other schematic pages, pcb, colors) opens the dialog on that page and
//! `COPPERCRAFT_THEME=light` starts in the light theme, `COPPERCRAFT_COLORS=daylight` in a board colour set; dev runs never write the file.

mod colors;
mod schematic;
mod updates;
pub use colors::{board_colors, install_user_colors, set_board_colors, set_layer_color};
pub use schematic::{Show, break_gap, break_show, reset_designators};
#[cfg(test)]
pub use schematic::{Cut, set_break_wire, set_reset_designators};

use super::accent;
use super::dialog::{Part, Popup, Size, button, button_when, main_button, problem};
use super::presets::{self, Preset};
use super::Shell;
use coppercraft_keymap::{Binding, Context, Keymap, Stroke, When};
use coppercraft_model::frame;
use coppercraft_model::geom::Coord;
use coppercraft_model::pcb::TextFont;
use egui::RichText;
use std::collections::BTreeMap;
use serde_json::json;
use std::sync::RwLock;
use std::time::Duration;

#[derive(Clone, PartialEq)]
pub struct Prefs {
    pub units_mm: bool,
    /// Snap grids in nanometres.
    pub sheet_grid: Coord,
    pub board_grid: Coord,
    /// Whether schematic sheets draw their grid lines (snapping works either way). Off for new users.
    pub sheet_grid_visible: bool,
    /// The layer tabs under a board say `TL`, not `Top Layer`.
    pub short_layer_names: bool,
    /// The frame timer over the canvas (View > Frame Times), in development and beta builds only.
    pub frame_times: bool,
    /// The electrical grid: schematic tools jump to a pin end, wire or port within `elec_range`.
    pub elec_grid: bool,
    pub elec_range: Coord,
    /// Object's Electrical Hot Spot (true): grabbing a schematic object by its body holds its nearest pin end, port end or wire vertex. Center Of Object (false): it holds the object's reference point.
    pub hot_spot: bool,
    pub autosave_secs: u64,
    pub keymap: Preset,
    /// The dark theme (else light).
    pub dark: bool,
    /// The paper new schematic sheets get (a `frame::PAPERS` name), its orientation and title block template.
    pub sheet_size: &'static str,
    pub sheet_portrait: bool,
    pub sheet_template: String,
    /// The font new projects start with.
    pub font: TextFont,
    /// Where fabrication outputs go: relative to the project folder, or an absolute path.
    pub output_dir: String,
    /// The color set boards are drawn in, and the layer colors changed by hand in each set.
    pub board_colors: crate::view::ColorSet,
    pub layer_colors: [colors::Changed; 4],
    /// Folders remembered for exports, by "<kind.id> <project path>".
    pub export_folders: BTreeMap<String, String>,
    /// Cross probing: parts selected in one editor are selected in the other, which shows them.
    pub cross_select: bool,
    /// A net highlighted with Ctrl+click lights up on the sheets and the board alike.
    pub cross_net: bool,
    /// A command run from a shortcut shows a brief pill on the canvas with its title and keys.
    pub key_feedback: bool,
    /// A finished route takes the place of the older routing it makes redundant. Off by default.
    pub remove_loops: bool,
    /// Auto-Increment During Placement: Primary steps net labels, ports and sheet entries, Secondary steps pin numbers in the part editor. Negative counts down.
    pub auto_primary: i64,
    pub auto_secondary: i64,
    /// File > Page Setup for schematic printing and Schematic PDF.
    pub page: coppercraft_outjob::SchematicPdfSettings,
    /// Folders Device Sheet Symbol looks in (Data Management > Device Sheets), besides the
    /// `Device Sheets` folder beside the project.
    pub device_sheets: Vec<String>,
    /// The saved queries of the PCB Filter and the SCH Filter.
    pub favorites: [Vec<String>; 2],
    /// What the Agents panel's agent may do without asking (a `coppercraft_agent::gate::Setting` id).
    pub agent_setting: String,
    /// The builds this copy updates to; None follows the channel it was built for.
    pub update_channel: Option<coppercraft_update::Channel>,
    /// The newest release whose notes were shown, or were there on the first start.
    pub notes_seen: String,
    /// The version that ran before the last update, empty when it is not known; None on a new install.
    pub notes_from: Option<String>,
    /// The first-start setup screen was shown and closed.
    pub set_up_done: bool,
    /// The name put on review comments written here, and whether their drawings show.
    pub review_name: String,
    pub review_drawings: bool,
    /// The last tools used, newest first, listed by the tool search.
    pub recent_tools: Vec<String>,
    /// Schematic editing: Reset Parts Designators On Paste and the Break Wire page.
    pub sch: schematic::SchEdit,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            units_mm: false,
            sheet_grid: 635_000,
            board_grid: 100_000,
            sheet_grid_visible: false,
            short_layer_names: false,
            frame_times: true,
            elec_grid: true,
            elec_range: 40 * 25_400,
            hot_spot: true,
            autosave_secs: 60,
            keymap: Preset::default(),
            dark: true,
            sheet_size: "A4",
            sheet_portrait: false,
            sheet_template: frame::NEW.into(),
            font: TextFont::Stroke,
            output_dir: OUTPUTS.into(),
            board_colors: Default::default(),
            layer_colors: Default::default(),
            export_folders: BTreeMap::new(),
            cross_select: true,
            cross_net: true,
            key_feedback: true,
            remove_loops: true,
            auto_primary: 1,
            auto_secondary: 1,
            page: Default::default(),
            device_sheets: vec![],
            favorites: Default::default(),
            agent_setting: "ask".into(),
            update_channel: None,
            notes_seen: String::new(),
            notes_from: None,
            set_up_done: false,
            review_name: REVIEWER.into(),
            review_drawings: true,
            recent_tools: vec![],
            sch: Default::default(),
        }
    }
}

/// The default output folder, beside the project.
pub const OUTPUTS: &str = "Project Outputs";

/// How far the electrical grid reaches.
/// What the sheet's snap grid and electrical range can be: 0.01 mm to an inch.
pub const SHEET_STEPS: std::ops::RangeInclusive<Coord> = 10_000..=25_400_000;
const ELEC_RANGES: [(Coord, &str); 5] = [(254_000, "10 mil"), (508_000, "20 mil"), (1_016_000, "40 mil"), (1_524_000, "60 mil"), (2_032_000, "80 mil")];
const SHEET_GRIDS: [(Coord, &str); 4] = [(254_000, "10 mil"), (635_000, "25 mil"), (1_270_000, "50 mil"), (2_540_000, "100 mil")];
pub(crate) const BOARD_GRIDS: [(Coord, &str); 9] = [
    (50_000, "0.05 mm"),
    (100_000, "0.1 mm"),
    (250_000, "0.25 mm"),
    (500_000, "0.5 mm"),
    (1_000_000, "1 mm"),
    (127_000, "5 mil"),
    (254_000, "10 mil"),
    (635_000, "25 mil"),
    (1_270_000, "50 mil"),
];
const AUTOSAVE: [(u64, &str); 5] = [(30, "30 seconds"), (60, "1 minute"), (120, "2 minutes"), (300, "5 minutes"), (600, "10 minutes")];

static PREFS: RwLock<Option<Prefs>> = RwLock::new(None);

// Each test thread has its own preferences, starting from the defaults: tests must not see the
// user's preferences file, nor a grid another test running at the same time has just cycled.
#[cfg(test)]
thread_local!(static TEST_PREFS: std::cell::RefCell<Option<Prefs>> = const { std::cell::RefCell::new(None) });

/// Put the theme's colours on the app. The theme shades every other row of a table in the colour of
/// a button, which hides the buttons and unticked boxes on those rows, so rows get a lighter shade.
/// It leaves links in egui's blue, so they get the accent's link colour.
pub fn apply_theme(ctx: &egui::Context) {
    solidcraft_theme::apply(ctx);
    let link = solidcraft_theme::Tokens::get().selected_ink;
    ctx.all_styles_mut(|s| {
        s.visuals.faint_bg_color = s.visuals.panel_fill.lerp_to_gamma(s.visuals.faint_bg_color, 0.4);
        s.visuals.hyperlink_color = link;
    });
}

/// The family of Home's titles.
const TITLE_FAMILY: &str = "title";

/// The app's faces: egui's own, with the kit's weights, and Archivo for titles.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = solidcraft_ui_kit::type_face::with_weight_families(egui::FontDefinitions::default());
    let archivo = egui::FontData::from_static(include_bytes!("../../assets/brand/Archivo-SemiBold.ttf"));
    fonts.font_data.insert(TITLE_FAMILY.into(), std::sync::Arc::new(archivo));
    let mut faces = fonts.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or_default();
    faces.insert(0, TITLE_FAMILY.into());
    fonts.families.insert(egui::FontFamily::Name(TITLE_FAMILY.into()), faces);
    ctx.set_fonts(fonts);
}

/// The face of titles, or the regular one until [`install_fonts`] has taken effect.
pub fn title_font(ctx: &egui::Context, size: f32) -> egui::FontId {
    super::eco::view::bound(ctx, egui::FontId::new(size, egui::FontFamily::Name(TITLE_FAMILY.into())))
}

/// The preferences in use (loaded from app data on first use).
pub fn get() -> Prefs {
    if cfg!(test) {
        return test_prefs();
    }
    if let Some(p) = PREFS.read().ok().and_then(|p| p.clone()) {
        return p;
    }
    let p = load();
    if let Ok(mut g) = PREFS.write() {
        *g = Some(p.clone());
    }
    p
}

#[cfg(test)]
fn test_prefs() -> Prefs {
    TEST_PREFS.with(|t| t.borrow_mut().get_or_insert_with(Prefs::default).clone())
}

#[cfg(not(test))]
fn test_prefs() -> Prefs {
    unreachable!("only tests have test preferences")
}

/// The Device Sheets folders, as paths.
pub fn device_sheet_folders() -> Vec<std::path::PathBuf> {
    get().device_sheets.iter().map(Into::into).collect()
}

pub fn sheet_grid() -> Coord {
    get().sheet_grid
}

/// The paper, orientation and template `sch.sheet.add` gets for a new sheet named `name`.
pub fn new_sheet(name: &str) -> serde_json::Value {
    let p = get();
    json!({"name": name, "size": p.sheet_size, "orientation": if p.sheet_portrait { "portrait" } else { "landscape" }, "template": p.sheet_template})
}

/// The `project.new` params for a new project named `name`, with the default font when set.
pub fn new_project(name: &str) -> serde_json::Value {
    let p = get();
    let mut v = json!({"name": name});
    if !p.font.is_default() && let Some(o) = v.as_object_mut() {
        o.extend(super::font_pick::params(&p.font, ""));
    }
    v
}

/// Remember the Page Setup.
pub fn set_page(page: coppercraft_outjob::SchematicPdfSettings) -> Result<(), String> {
    let mut p = get();
    p.page = page;
    store(&p)
}

/// Auto-Increment During Placement: (Primary, Secondary) steps.
pub fn auto_increment() -> (i64, i64) {
    let p = get();
    (p.auto_primary, p.auto_secondary)
}

/// The author of review comments until the person types a name: never the computer's user name.
pub const REVIEWER: &str = "Reviewer";

/// Remember the name on review comments and whether their drawings show.
pub fn set_review(name: &str, drawings: bool) -> Result<(), String> {
    let mut p = get();
    (p.review_name, p.review_drawings) = (name.into(), drawings);
    store(&p)
}

/// Remember what the Agents panel's agent may do without asking.
pub fn set_agent_setting(id: &str) -> Result<(), String> {
    let mut p = get();
    p.agent_setting = id.into();
    store(&p)
}

/// How far the schematic electrical grid reaches, or 0 when it is off.
pub fn elec_range() -> Coord {
    let p = get();
    if p.elec_grid { p.elec_range } else { 0 }
}

/// The electrical grid range kept in Preferences, whether the grid is on or not.
pub fn elec_range_setting() -> Coord {
    get().elec_range
}

/// Set how far the schematic electrical grid reaches, and remember it.
pub fn set_elec_range(range: Coord) -> Result<(), String> {
    let mut p = get();
    p.elec_range = range;
    store(&p)
}

/// Whether a body grab in the schematic holds the nearest electrical point (Object's Electrical Hot Spot).
pub fn hot_spot() -> bool {
    get().hot_spot
}

/// Turn the schematic electrical grid on or off, and remember it.
pub fn set_elec_grid(on: bool) -> Result<(), String> {
    let mut p = get();
    p.elec_grid = on;
    store(&p)
}

/// Whether schematic sheets draw their grid lines.
pub fn sheet_grid_visible() -> bool {
    get().sheet_grid_visible
}

/// Show or hide the schematic grid lines, and remember it.
pub fn set_sheet_grid_visible(on: bool) -> Result<(), String> {
    let mut p = get();
    p.sheet_grid_visible = on;
    store(&p)
}

/// Whether the layer tabs under a board have short names.
pub fn short_layer_names() -> bool {
    get().short_layer_names
}

/// Give the layer tabs short or long names, and remember it.
pub fn set_short_layer_names(on: bool) -> Result<(), String> {
    let mut p = get();
    p.short_layer_names = on;
    store(&p)
}

/// Switch lengths between millimetres and mils, and remember it.
pub fn set_units(mm: bool) -> Result<(), String> {
    let mut p = get();
    p.units_mm = mm;
    store(&p)
}

/// Whether the frame timer is turned on. When it is off nothing is timed or drawn.
pub fn frame_times() -> bool {
    #[cfg(test)]
    {
        test_prefs().frame_times
    }
    #[cfg(not(test))]
    {
        let cached = PREFS.read().ok().and_then(|p| p.as_ref().map(|p| p.frame_times));
        cached.unwrap_or_else(|| get().frame_times)
    }
}

/// Turn the frame timer off or on, and remember it.
pub fn set_frame_times(on: bool) -> Result<(), String> {
    let mut p = get();
    p.frame_times = on;
    store(&p)
}

pub fn board_grid() -> Coord {
    super::board_edit::grid().unwrap_or_else(|| get().board_grid)
}

pub fn autosave_every() -> Duration {
    Duration::from_secs(get().autosave_secs)
}

/// The output folder for a project saved at `project` (its file or folder).
pub fn output_dir(project: &std::path::Path) -> std::path::PathBuf {
    let dir = if project.is_dir() { project.to_path_buf() } else { project.parent().map(|d| d.to_path_buf()).unwrap_or_default() };
    dir.join(get().output_dir)
}

/// The grid steps the schematic (`sheet`) or the board offers, as (nm, label).
pub fn grid_steps(sheet: bool) -> &'static [(Coord, &'static str)] {
    if sheet { &SHEET_GRIDS } else { &BOARD_GRIDS }
}

/// Make `nm` the schematic (`sheet`) or board snap grid in the preferences, and save them.
pub fn set_grid(sheet: bool, nm: Coord) -> Result<(), String> {
    let mut p = get();
    if sheet {
        p.sheet_grid = nm;
    } else {
        p.board_grid = nm;
    }
    store(&p)
}

/// The folder remembered for an export key ("<kind.id> <project path>").
pub fn export_folder(key: &str) -> Option<std::path::PathBuf> {
    get().export_folders.get(key).map(std::path::PathBuf::from)
}

/// Remember the folder for an export key.
pub fn set_export_folder(key: &str, dir: &std::path::Path) -> Result<(), String> {
    let mut p = get();
    p.export_folders.insert(key.to_string(), dir.display().to_string());
    store(&p)
}

/// Keep that the notes of release `version` were shown.
pub fn set_notes_seen(version: &str) -> Result<(), String> {
    let mut p = get();
    p.notes_seen = version.into();
    store(&p)
}

/// Keep that this copy was updated from `version`.
pub fn set_notes_from(version: &str) -> Result<(), String> {
    let mut p = get();
    p.notes_from = Some(version.into());
    store(&p)
}

/// Keep that the first-start setup screen was seen.
pub fn set_set_up_done(done: bool) -> Result<(), String> {
    let mut p = get();
    p.set_up_done = done;
    store(&p)
}

/// Keep `queries` as the favorites of the PCB Filter (`side` 0) or the SCH Filter (1).
pub fn set_favorites(side: usize, queries: Vec<String>) -> Result<(), String> {
    let mut p = get();
    p.favorites[side] = queries;
    store(&p)
}

/// A grid as the status bar shows it.
pub fn grid_label(nm: Coord) -> String {
    SHEET_GRIDS.iter().chain(&BOARD_GRIDS).find(|g| g.0 == nm).map(|g| g.1.replace(' ', "")).unwrap_or_else(|| super::panels::len_text(nm, nm % 25_400 != 0))
}

fn file() -> Option<std::path::PathBuf> {
    eframe::storage_dir("Coppercraft").map(|d| d.join("prefs.json"))
}

fn load() -> Prefs {
    let mut p = file().map(|f| load_from(&f)).unwrap_or_default();
    // Dev hook: COPPERCRAFT_KEYMAP=altium|kicad|user picks the preset for this run.
    if let Some(k) = std::env::var("COPPERCRAFT_KEYMAP").ok().and_then(|k| Preset::from_id(&k)) {
        p.keymap = k;
    }
    // Dev hook: COPPERCRAFT_THEME=light|dark for this run.
    if let Ok(t) = std::env::var("COPPERCRAFT_THEME") {
        p.dark = t != "light";
    }
    // Dev hook: COPPERCRAFT_COLORS=<set id> for this run.
    if let Some(set) = std::env::var("COPPERCRAFT_COLORS").ok().and_then(|s| crate::view::ColorSet::from_id(&s)) {
        p.board_colors = set;
    }
    p
}

/// The preferences in the file `f`; anything missing or unknown is the default.
fn load_from(f: &std::path::Path) -> Prefs {
    std::fs::read_to_string(f).ok().and_then(|t| serde_json::from_str(&t).ok()).map(|v| from_json(&v)).unwrap_or_default()
}

fn from_json(v: &serde_json::Value) -> Prefs {
    let d = Prefs::default();
    let pick = |key: &str, allowed: &[Coord], default: Coord| v[key].as_i64().filter(|g| allowed.contains(g)).unwrap_or(default);
    let step = |key: &str, default: Coord| v[key].as_i64().filter(|g| SHEET_STEPS.contains(g)).unwrap_or(default);
    let text = |key: &str, default: String| v[key].as_str().map(str::trim).filter(|s| !s.is_empty()).map_or(default, str::to_string);
    let flag = |key: &str, default: bool| v[key].as_bool().unwrap_or(default);
    Prefs {
        units_mm: v["units"].as_str().map_or(d.units_mm, |u| u == "mm"),
        sheet_grid: step("sheet_grid_nm", d.sheet_grid),
        board_grid: pick("board_grid_nm", &BOARD_GRIDS.map(|g| g.0), d.board_grid),
        sheet_grid_visible: flag("sheet_grid_visible", d.sheet_grid_visible),
        short_layer_names: flag("short_layer_names", d.short_layer_names),
        frame_times: flag("frame_times", d.frame_times),
        elec_grid: flag("electrical_grid", d.elec_grid),
        elec_range: step("electrical_grid_range_nm", d.elec_range),
        hot_spot: flag("electrical_hot_spot", d.hot_spot),
        autosave_secs: v["autosave_seconds"].as_u64().filter(|s| AUTOSAVE.iter().any(|a| a.0 == *s)).unwrap_or(d.autosave_secs),
        keymap: v["keymap"].as_str().and_then(Preset::from_id).unwrap_or(d.keymap),
        dark: v["theme"].as_str().map_or(d.dark, |t| t != "light"),
        sheet_size: v["sheet_size"].as_str().and_then(|s| frame::PAPERS.iter().find(|o| o.name.eq_ignore_ascii_case(s))).map_or(d.sheet_size, |o| o.name),
        sheet_portrait: v["sheet_orientation"].as_str() == Some("portrait"),
        // The old key was saved with every other preference, so "Standard" there is as a rule only the default of the time.
        sheet_template: v["new_sheet_template"].as_str().or_else(|| v["sheet_template"].as_str().filter(|t| *t != "Standard")).map_or(d.sheet_template, str::to_string),
        font: serde_json::from_value(v["default_font"].clone()).unwrap_or(d.font),
        output_dir: text("output_dir", d.output_dir),
        board_colors: v["board_colors"].as_str().and_then(crate::view::ColorSet::from_id).unwrap_or_default(),
        layer_colors: colors::read(v),
        export_folders: v["export_folders"].as_object().map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect()).unwrap_or_default(),
        cross_select: flag("cross_select", d.cross_select),
        cross_net: flag("cross_highlight_nets", d.cross_net),
        key_feedback: flag("shortcut_feedback", d.key_feedback),
        // Not the old keys `remove_loops` and `auto_remove_loops`: those saved the default of the time for everyone.
        remove_loops: flag("new_route_replaces_old", d.remove_loops),
        auto_primary: v["auto_increment_primary"].as_i64().unwrap_or(d.auto_primary),
        auto_secondary: v["auto_increment_secondary"].as_i64().unwrap_or(d.auto_secondary),
        page: serde_json::from_value(v["page_setup"].clone()).unwrap_or_default(),
        favorites: ["pcb_favorite_queries", "sch_favorite_queries"].map(|k| v[k].as_array().map(|a| a.iter().filter_map(|q| q.as_str()).map(str::to_string).collect()).unwrap_or_default()),
        device_sheets: v["device_sheet_folders"].as_array().map(|a| a.iter().filter_map(|f| f.as_str()).map(str::trim).filter(|f| !f.is_empty()).map(str::to_string).collect()).unwrap_or_default(),
        agent_setting: text("agent_setting", d.agent_setting),
        notes_seen: text("release_notes_seen", d.notes_seen),
        notes_from: v["release_notes_from"].as_str().map(str::to_string),
        set_up_done: flag("set_up_done", d.set_up_done),
        review_name: text("review_name", d.review_name),
        review_drawings: flag("review_drawings", d.review_drawings),
        recent_tools: v["recent_tools"].as_array().map(|a| a.iter().filter_map(|c| c.as_str()).map(str::to_string).collect()).unwrap_or_default(),
        update_channel: v["update_channel"].as_str().and_then(coppercraft_update::Channel::from_id),
        sch: schematic::read(v),
    }
}

fn to_json(p: &Prefs) -> serde_json::Value {
    let folders: serde_json::Map<String, serde_json::Value> = p.export_folders.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
    let mut out = json!({
        "units": if p.units_mm { "mm" } else { "mil" },
        "agent_setting": p.agent_setting,
        "release_notes_seen": p.notes_seen,
        "release_notes_from": p.notes_from,
        "set_up_done": p.set_up_done,
        "review_name": p.review_name,
        "review_drawings": p.review_drawings,
        "recent_tools": p.recent_tools,
        "update_channel": p.update_channel.map(coppercraft_update::Channel::id),
        "sheet_grid_nm": p.sheet_grid,
        "board_grid_nm": p.board_grid,
        "sheet_grid_visible": p.sheet_grid_visible,
        "short_layer_names": p.short_layer_names,
        "frame_times": p.frame_times,
        "electrical_grid": p.elec_grid,
        "electrical_grid_range_nm": p.elec_range,
        "electrical_hot_spot": p.hot_spot,
        "autosave_seconds": p.autosave_secs,
        "keymap": p.keymap.id(),
        "theme": if p.dark { "dark" } else { "light" },
        "sheet_size": p.sheet_size,
        "sheet_orientation": if p.sheet_portrait { "portrait" } else { "landscape" },
        "new_sheet_template": p.sheet_template,
        "default_font": serde_json::to_value(&p.font).unwrap_or_default(),
        "output_dir": p.output_dir,
        "export_folders": folders,
        "cross_select": p.cross_select,
        "new_route_replaces_old": p.remove_loops,
        "cross_highlight_nets": p.cross_net,
        "shortcut_feedback": p.key_feedback,
        "auto_increment_primary": p.auto_primary,
        "auto_increment_secondary": p.auto_secondary,
        "page_setup": p.page,
        "device_sheet_folders": p.device_sheets,
        "pcb_favorite_queries": p.favorites[0],
        "sch_favorite_queries": p.favorites[1],
    });
    schematic::write(&p.sch, &mut out);
    colors::write(p, &mut out);
    out
}

fn save_to(f: &std::path::Path, p: &Prefs) -> Result<(), String> {
    std::fs::create_dir_all(f.parent().unwrap_or(std::path::Path::new("."))).and_then(|_| std::fs::write(f, format!("{}\n", serde_json::to_string_pretty(&to_json(p)).unwrap_or_default()))).map_err(|e| format!("could not save preferences: {e}"))
}

/// Use `p` from now on and write it to app data.
pub(super) fn store(p: &Prefs) -> Result<(), String> {
    #[cfg(test)]
    TEST_PREFS.with(|t| *t.borrow_mut() = Some(p.clone()));
    if let Ok(mut g) = PREFS.write() {
        *g = Some(p.clone());
    }
    // Tests that dispatch commands (grid toggles and cycles) must not rewrite the real preferences.
    if cfg!(test) || std::env::vars_os().any(|(k, _)| k.to_string_lossy().starts_with("COPPERCRAFT_SHOT")) {
        return Ok(());
    }
    let Some(f) = file() else { return Err("no app data folder to save preferences in".into()) };
    save_to(&f, p)
}

const PREFERENCES_WINDOW: &str = "coppercraft_preferences";

#[derive(Clone, Copy, PartialEq, Default)]
enum Page {
    #[default]
    General,
    Autosave,
    Keys,
    Navigation,
    Outputs,
    /// Data Management > Device Sheets.
    DeviceSheets,
    /// Schematic > one of its eight pages.
    Sch(SchPage),
    Pcb,
    Colors,
}

impl Page {
    fn named(name: &str) -> Self {
        match name {
            "autosave" => Page::Autosave,
            "keys" => Page::Keys,
            "schematic" => Page::Sch(SchPage::General),
            "pcb" => Page::Pcb,
            "colors" => Page::Colors,
            "navigation" => Page::Navigation,
            "outputs" => Page::Outputs,
            "device_sheets" => Page::DeviceSheets,
            n => match n.strip_prefix("schematic.").and_then(|n| SCH_PAGES.iter().find(|s| s.1 == n)) {
                Some(s) => Page::Sch(s.0),
                None => Page::General,
            },
        }
    }
}

/// The schematic preference pages, in the order shown: (page, dev name, title).
#[derive(Clone, Copy, PartialEq)]
pub(super) enum SchPage {
    General,
    Graphical,
    Compiler,
    AutoFocus,
    AutoZoom,
    Grids,
    BreakWire,
    Defaults,
}

const SCH_PAGES: [(SchPage, &str, &str); 8] = [
    (SchPage::General, "general", "General"),
    (SchPage::Graphical, "graphical_editing", "Graphical Editing"),
    (SchPage::Compiler, "compiler", "Compiler"),
    (SchPage::AutoFocus, "autofocus", "AutoFocus"),
    (SchPage::AutoZoom, "library_autozoom", "Library AutoZoom"),
    (SchPage::Grids, "grids", "Grids"),
    (SchPage::BreakWire, "break_wire", "Break Wire"),
    (SchPage::Defaults, "defaults", "Defaults"),
];

/// The Schematic branch of the tree, from [`SCH_PAGES`].
const SCH_TREE: [(Page, &str); 8] = {
    let mut out = [(Page::General, ""); 8];
    let mut i = 0;
    while i < 8 {
        out[i] = (Page::Sch(SCH_PAGES[i].0), SCH_PAGES[i].2);
        i += 1;
    }
    out
};

/// Whether the tree lists `page`: a release leaves out a page with nothing built on it.
fn listed(page: Page) -> bool {
    let Page::Sch(s) = page else { return true };
    SCH_PAGES.iter().find(|p| p.0 == s).and_then(|p| super::panel_fields::kind(&format!("prefs.schematic.{}", p.1))).is_some_and(|k| !k.sections.is_empty())
}

const TREE: [(&str, &[(Page, &str)]); 4] = [
    ("System", &[(Page::General, "General"), (Page::Autosave, "Autosave"), (Page::Keys, "Keyboard Shortcuts"), (Page::Navigation, "Cross Probing"), (Page::Outputs, "Outputs")]),
    ("Data Management", &[(Page::DeviceSheets, "Device Sheets")]),
    ("Schematic", &SCH_TREE),
    ("PCB Editor", &[(Page::Pcb, "Grids"), (Page::Colors, "Layer Colors")]),
];

#[derive(Default)]
pub struct Dialog {
    /// The edited copy while the dialog is open.
    draft: Option<Prefs>,
    page: Page,
    filter: String,
    error: Option<String>,
    /// The keymap being edited and the preset it stands for.
    map: Option<(Preset, Keymap)>,
    /// The keymap changed since the dialog opened or was last applied.
    map_dirty: bool,
    show_unbound: bool,
    cap: Option<Capture>,
}

/// A row being rebound: waiting for keys.
struct Capture {
    command: String,
    ctx: Context,
    /// The binding being replaced, if the row had one.
    index: Option<usize>,
    strokes: Vec<Stroke>,
}

impl Shell {
    pub(super) fn prefs_show(&mut self) {
        self.prefs_ui = Dialog { draft: Some(get()), ..Default::default() };
    }

    /// Open Preferences on a page by its dev name (general, schematic, colors, ...).
    pub(super) fn prefs_show_page(&mut self, page: &str) {
        self.prefs_show();
        self.prefs_ui.page = Page::named(page);
    }

    /// True while the rebinding box waits for keys, so they do not also run commands.
    pub(super) fn prefs_capturing(&self) -> bool {
        self.prefs_ui.draft.is_some() && self.prefs_ui.cap.is_some()
    }

    pub(super) fn prefs_apply(&mut self, p: &Prefs) {
        if p.keymap != get().keymap || self.prefs_ui.map_dirty {
            let map = match self.prefs_ui.map.take() {
                Some((pr, m)) if pr == p.keymap => m,
                _ => presets::load(p.keymap),
            };
            if p.keymap == Preset::User
                && let Err(e) = presets::save_user(&map)
            {
                self.prefs_ui.error = Some(e);
            }
            self.set_keymap(map.clone());
            self.prefs_ui.map = Some((p.keymap, map));
            self.prefs_ui.map_dirty = false;
        }
        self.units_mm = p.units_mm;
        let switched = p.update_channel != get().update_channel;
        accent::set_dark(p.dark);
        if let Err(e) = self.session.run("preferences.device_sheets", json!({"folders": p.device_sheets})) {
            self.messages.push(e.to_string());
        }
        self.prefs_ui.error = store(p).err();
        if switched {
            self.update_channel_changed();
        }
    }

    pub(super) fn prefs_dialog(&mut self, ctx: &egui::Context) {
        if let Ok(page) = std::env::var("COPPERCRAFT_PREFS")
            && self.dev.frame == 1
            && self.prefs_ui.draft.is_none()
        {
            self.prefs_show_page(&page);
        }
        let Some(mut p) = self.prefs_ui.draft.take() else { return };
        let t = solidcraft_theme::Tokens::get();
        let (mut ok, mut cancel, mut apply) = (false, false, false);
        let shown = Popup { id: PREFERENCES_WINDOW, title: "Preferences", subtitle: "", size: Size::Large }.show(ctx, |ui, part| match part {
            Part::Body => {
                let body_height = ui.available_height().max(1.0);
                let category_width = 200.0_f32.min(ui.available_width() * 0.32);
                ui.horizontal_top(|ui| {
                    egui::Frame::NONE.fill(t.file_surface).corner_radius(4.0).inner_margin(8.0).show(ui, |ui| {
                        ui.set_width((category_width - 16.0).max(1.0));
                        egui::ScrollArea::vertical()
                            .id_salt("prefs_categories")
                            .max_height((body_height - 16.0).max(1.0))
                            .min_scrolled_height(0.0)
                            .auto_shrink([false, false])
                            .show(ui, |ui| ui.vertical(|ui| {
                                for (group, pages) in TREE {
                                    egui::CollapsingHeader::new(RichText::new(group).strong()).default_open(true).show(ui, |ui| {
                                        for (page, label) in pages.iter().filter(|p| listed(p.0)) {
                                            if ui.selectable_label(self.prefs_ui.page == *page, *label).clicked() {
                                                self.prefs_ui.page = *page;
                                            }
                                        }
                                    });
                                }
                            }));
                    });
                    ui.separator();
                    egui::ScrollArea::both()
                        .id_salt("prefs_page")
                        .max_height(body_height)
                        .min_scrolled_height(0.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| ui.vertical(|ui| self.prefs_page(ui, &mut p)));
                });
            }
            Part::Buttons => {
                ok |= main_button(ui, "OK", true).clicked();
                cancel |= button(ui, "Cancel").clicked();
                apply |= button_when(ui, "Apply", p != get() || self.prefs_ui.map_dirty).clicked();
                if button(ui, "Set To Defaults").on_hover_text("Defaults for this dialog; nothing is used until OK or Apply").clicked() {
                    p = Prefs::default();
                }
            }
            Part::Status => {
                if let Some(e) = &self.prefs_ui.error {
                    problem(ui, e);
                }
            }
        });
        ok |= shown.enter;
        cancel |= shown.close;
        if ok || apply {
            self.prefs_apply(&p);
            apply_theme(ctx);
        }
        if !(cancel || (ok && self.prefs_ui.error.is_none())) {
            self.prefs_ui.draft = Some(p);
        }
    }

    fn prefs_page(&mut self, ui: &mut egui::Ui, p: &mut Prefs) {
        let t = solidcraft_theme::Tokens::get();
        let title = |ui: &mut egui::Ui, text: &str, help: &str| {
            ui.label(RichText::new(text).size(t.font_heading).strong());
            ui.label(RichText::new(help).color(t.form_dim));
            ui.add_space(10.0);
        };
        match self.prefs_ui.page {
            Page::General => {
                title(ui, "General", "How CopperCraft looks and which units it starts in.");
                egui::Grid::new("prefs-general").num_columns(2).min_col_width(updates::LABELS).spacing([16.0, 10.0]).show(ui, |ui| {
                    ui.label("Units");
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut p.units_mm, false, "Imperial (mil)");
                        ui.radio_value(&mut p.units_mm, true, "Metric (mm)");
                    });
                    ui.end_row();
                    ui.label("");
                    ui.label(RichText::new("New windows start in these units; Q switches while you work.").color(t.form_dim).small());
                    ui.end_row();
                    ui.label("Theme");
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut p.dark, true, "Dark");
                        ui.radio_value(&mut p.dark, false, "Light");
                    });
                    ui.end_row();
                    ui.label("");
                    ui.label(RichText::new("The panels and menus; sheets stay white paper and boards stay black.").color(t.form_dim).small());
                    ui.end_row();
                });
                self.updates_section(ui, p);
            }
            Page::Autosave => {
                title(ui, "Autosave", "Unsaved work is copied aside so it can be recovered if CopperCraft closes unexpectedly. Your files change only when you save.");
                egui::Grid::new("prefs-autosave").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                    ui.label("Autosave every");
                    let mut secs = p.autosave_secs as Coord;
                    choose(ui, "prefs-autosave-every", &mut secs, &AUTOSAVE.map(|a| (a.0 as Coord, a.1)));
                    p.autosave_secs = secs as u64;
                    ui.end_row();
                    ui.label("");
                    ui.label(RichText::new("It also autosaves after 20 changes, whichever comes first.").color(t.form_dim).small());
                    ui.end_row();
                });
            }
            Page::Sch(SchPage::General) => {
                title(ui, "Schematic - General", "New sheets get this paper and title block; change one sheet's in its Properties.");
                ui.label(RichText::new("Default Blank Sheet Template or Size").strong());
                egui::Grid::new("prefs-sch-general").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                    ui.label("Sheet Size");
                    let shown = frame::PAPERS.iter().find(|o| o.name == p.sheet_size).map_or("", |o| o.label);
                    egui::ComboBox::from_id_salt("prefs-sheet-size").selected_text(shown).width(220.0).show_ui(ui, |ui| {
                        for paper in &frame::PAPERS {
                            ui.selectable_value(&mut p.sheet_size, paper.name, paper.label);
                        }
                    });
                    ui.end_row();
                    ui.label("Orientation");
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut p.sheet_portrait, false, "Landscape");
                        ui.radio_value(&mut p.sheet_portrait, true, "Portrait");
                    });
                    ui.end_row();
                    ui.label("Template");
                    let mut names: Vec<String> = frame::templates(&self.session.project).into_iter().map(|t| t.name).collect();
                    if !names.contains(&p.sheet_template) {
                        names.push(p.sheet_template.clone());
                    }
                    egui::ComboBox::from_id_salt("prefs-sheet-template").selected_text(p.sheet_template.as_str()).width(220.0).show_ui(ui, |ui| {
                        for n in names {
                            let label = n.clone();
                            ui.selectable_value(&mut p.sheet_template, n, label);
                        }
                    });
                    ui.end_row();
                    ui.label("");
                    ui.label(RichText::new("Built in: Standard, Compact and Border. A project's templates/*.ccsheet files are listed too; a sheet whose template the project lacks gets Standard.").color(t.form_dim).small());
                    ui.end_row();
                    ui.label("Default Font");
                    ui.vertical(|ui| {
                        if let Some(f) = super::font_pick::picker_as(ui, "prefs-font", "", &p.font, "Default") {
                            p.font = f;
                        }
                        ui.label(RichText::new("New projects start with this font. Change an open project's in Project Options.").color(t.form_dim).small());
                    });
                    ui.end_row();
                });
            }
            Page::Sch(SchPage::Grids) => {
                title(ui, "Schematic - Grids", "Parts, wires and labels snap to this grid. Part pins sit on 100 mil, so finer grids are for drawing and text.");
                return schematic::controls(ui, p, "grids");
            }
            Page::Sch(SchPage::BreakWire) => {
                title(ui, "Schematic - Break Wire", "How much wire Edit > Break Wire cuts out, and what it shows while you aim.");
                return schematic::controls(ui, p, "break_wire");
            }
            Page::Sch(SchPage::Graphical) => {
                title(ui, "Schematic - Graphical Editing", "How objects are grabbed and edited on a sheet.");
                ui.label("Object grab reference");
                ui.radio_value(&mut p.hot_spot, false, "Center Of Object").on_hover_text("A drag holds the object's own reference point, wherever on it you grab.");
                ui.radio_value(&mut p.hot_spot, true, "Object's Electrical Hot Spot").on_hover_text("A drag holds the pin end, port end or wire vertex nearest where you grab.");
                ui.checkbox(&mut p.sch.reset_designators, "Reset Parts Designators On Paste").on_hover_text("Pasted parts get R? to annotate. Off, they keep R7, so the copies duplicate the originals until you annotate.");
            }
            Page::Sch(page) => {
                let name = SCH_PAGES.iter().find(|s| s.0 == page).map_or("", |s| s.2);
                title(ui, &format!("Schematic - {name}"), "Nothing on this page is built yet; these are the settings it will hold.");
            }
            Page::Pcb => {
                title(ui, "PCB Editor Grids", "Parts, tracks, shapes and text snap to this grid on the board. Routing also snaps to pads.");
                egui::Grid::new("prefs-pcb").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                    ui.label("Snap grid");
                    choose(ui, "prefs-board-grid", &mut p.board_grid, &BOARD_GRIDS);
                    ui.end_row();
                });
                ui.add_space(12.0);
                title(ui, "Interactive Routing", "What finishing a route does to the net's older tracks.");
                ui.checkbox(&mut p.remove_loops, "Replace old routes").on_hover_text("On by default. A new route between two places an older one already joined replaces it. Branches, connections by way of another pad, rings, meshes, stubs and vias in a pour or plane of the net stay, and a net that would lose a connection keeps all its routing. Off keeps both routes.");
            }
            Page::Keys => self.keys_page(ui, p),
            Page::Navigation => {
                title(ui, "Cross Probing", "How the schematic and the board follow each other.");
                ui.checkbox(&mut p.cross_select, "Cross probe: a selected part is selected and shown in the other editor");
                ui.label(RichText::new("Click R1 on a sheet and R1 is selected on the board too (and the other way). A board that is on screen, in its own window or tiled beside the sheet, moves so you see R1.").color(t.form_dim).small());
                ui.add_space(8.0);
                ui.checkbox(&mut p.cross_net, "Highlight nets in both editors");
                ui.label(RichText::new("A net you Ctrl+click on a sheet lights up on the board, and a net Ctrl+clicked on the board lights up on the sheets.").color(t.form_dim).small());
            }
            Page::Outputs => {
                title(ui, "Outputs", "Where Gerbers, drill files, the BOM, PDFs and the fab zip are written.");
                egui::Grid::new("prefs-outputs").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                    ui.label("Output folder");
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut p.output_dir).desired_width(300.0));
                        if ui.button("Browse...").clicked()
                            && let Some(d) = crate::shell::dialog::FileDialog::new().set_title("Output folder").pick_folder()
                        {
                            p.output_dir = d.display().to_string();
                        }
                    });
                    ui.end_row();
                    ui.label("");
                    ui.label(RichText::new(format!("A name is a folder beside the project (default \"{OUTPUTS}\"); a full path puts every project's outputs there.")).color(t.form_dim).small());
                    ui.end_row();
                });
                if p.output_dir.trim().is_empty() {
                    p.output_dir = OUTPUTS.into();
                }
            }
            Page::DeviceSheets => {
                title(ui, "Device Sheets", "Folders of ready-made sheets (.ccsch) that Place > Device Sheet Symbol offers. A Device Sheets folder beside the project is always searched too.");
                let mut gone = None;
                egui::Grid::new("prefs-device-sheets").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
                    for (i, f) in p.device_sheets.iter_mut().enumerate() {
                        ui.add(egui::TextEdit::singleline(f).desired_width(360.0));
                        if ui.button("Remove").clicked() {
                            gone = Some(i);
                        }
                        ui.end_row();
                    }
                });
                if let Some(i) = gone {
                    p.device_sheets.remove(i);
                }
                if ui.button("Add...").clicked()
                    && let Some(d) = crate::shell::dialog::FileDialog::new().set_title("Device sheet folder").pick_folder()
                {
                    p.device_sheets.push(d.display().to_string());
                }
            }
            Page::Colors => self.colors_page(ui, p),
        }
        super::panel_fields::draw(ui, match self.prefs_ui.page {
            Page::General => "prefs.general",
            Page::Autosave => "prefs.autosave",
            Page::Keys => "prefs.keys",
            Page::Sch(page) => return super::panel_fields::draw(ui, &format!("prefs.schematic.{}", SCH_PAGES.iter().find(|s| s.0 == page).map_or("", |s| s.1))),
            Page::Pcb | Page::Colors => "prefs.pcb",
            Page::Navigation | Page::Outputs | Page::DeviceSheets => "",
        });
    }

    /// The draft keymap, loaded for the preset `p` names.
    fn draft_map(&mut self, p: &Prefs) -> &mut Keymap {
        if self.prefs_ui.map.as_ref().map(|m| m.0) != Some(p.keymap) {
            let prev = self.prefs_ui.map.take();
            let km = match p.keymap {
                Preset::User if presets::user_exists() => presets::load(Preset::User),
                // The first User preset is a copy of what was showing.
                Preset::User => prev.map(|m| m.1).unwrap_or_else(|| presets::builtin(Preset::Altium)),
                other => presets::builtin(other),
            };
            self.prefs_ui.map = Some((p.keymap, km));
        }
        &mut self.prefs_ui.map.as_mut().expect("just set").1
    }

    fn keys_page(&mut self, ui: &mut egui::Ui, p: &mut Prefs) {
        let t = solidcraft_theme::Tokens::get();
        ui.label(RichText::new("Keyboard Shortcuts").size(t.font_heading).strong());
        ui.label(RichText::new("Pick a preset, or click a row and press new keys to rebind it. Changing a shortcut makes a User preset, a copy you can keep editing.").color(t.form_dim));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("Preset");
            egui::ComboBox::from_id_salt("prefs-keymap").selected_text(p.keymap.title()).width(150.0).show_ui(ui, |ui| {
                for pr in Preset::ALL {
                    if ui.selectable_value(&mut p.keymap, pr, pr.title()).clicked() {
                        self.prefs_ui.cap = None;
                    }
                }
            });
            if p.keymap == Preset::User {
                for from in [Preset::Altium, Preset::KiCad] {
                    if ui.button(format!("Copy from {}", from.id().replace("kicad", "KiCad").replace("altium", "Altium"))).on_hover_text("Replace the User preset with a fresh copy").clicked() {
                        self.prefs_ui.map = Some((Preset::User, presets::builtin(from)));
                        self.prefs_ui.map_dirty = true;
                        self.prefs_ui.cap = None;
                    }
                }
            }
        });
        let user_note = presets::user_file().map(|f| format!("User preset file: {}", f.display()));
        if let (Preset::User, Some(n)) = (p.keymap, user_note) {
            ui.label(RichText::new(n).color(t.form_dim).small());
        }
        ui.checkbox(&mut p.key_feedback, "Show shortcut feedback").on_hover_text("A command run from the keyboard shows its name and keys at the bottom of the canvas for a moment, and a chord shows its keys as you type them");
        self.draft_map(p);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.prefs_ui.filter).hint_text("Search by command, title or keys").desired_width(380.0));
            ui.checkbox(&mut self.prefs_ui.show_unbound, "Show commands with no shortcut");
        });
        self.capture_bar(ui, p);
        ui.add_space(4.0);

        // The rows: every binding, then (optionally) every menu command that has none.
        struct Row {
            index: Option<usize>,
            command: String,
            title: String,
            keys: String,
            ctx: Context,
        }
        let map = &self.prefs_ui.map.as_ref().expect("loaded above").1;
        let mut rows: Vec<Row> = map
            .bindings
            .iter()
            .enumerate()
            .filter(|(_, b)| !self.ui.leaves_out(&b.command, b.context))
            .map(|(i, b)| Row { index: Some(i), command: b.command.clone(), title: self.label_of(&b.command).unwrap_or_else(|| super::keys::humanize(&b.command)), keys: coppercraft_keymap::chord_text(&b.keys).replace(',', ", "), ctx: b.context })
            .collect();
        if self.prefs_ui.show_unbound {
            for (ctx, menus) in [(Context::Schematic, &self.ui.sch_menus), (Context::Pcb, &self.ui.pcb_menus)] {
                let mut cmds = Vec::new();
                menus.iter().for_each(|n| n.commands(&mut cmds));
                cmds.sort();
                cmds.dedup();
                for c in cmds.into_iter().filter(|c| !c.starts_with("view.panel.") && !c.starts_with("app.recent")) {
                    if !map.bindings.iter().any(|b| b.command == c && b.context.overlaps(ctx)) {
                        rows.push(Row { index: None, command: c.to_string(), title: self.label_of(c).unwrap_or_else(|| super::keys::humanize(c)), keys: String::new(), ctx });
                    }
                }
            }
        }
        let filter = self.prefs_ui.filter.to_lowercase();
        rows.retain(|r| filter.is_empty() || r.command.to_lowercase().contains(&filter) || r.title.to_lowercase().contains(&filter) || r.keys.to_lowercase().contains(&filter));
        let editor = |c: Context| match c {
            Context::Any => "All",
            Context::Schematic => "Schematic",
            Context::Pcb => "PCB",
        };
        rows.sort_by(|a, b| editor(a.ctx).cmp(editor(b.ctx)).then(a.title.cmp(&b.title)).then(a.keys.cmp(&b.keys)));
        let mut start: Option<Capture> = None;
        egui::ScrollArea::vertical().max_height(ui.available_height() - 8.0).auto_shrink([false, false]).show(ui, |ui| {
            egui::Grid::new("prefs-keys").num_columns(4).striped(true).spacing([18.0, 4.0]).show(ui, |ui| {
                for h in ["Title", "Shortcut", "Editor", "Command"] {
                    ui.label(RichText::new(h).strong());
                }
                ui.end_row();
                for r in &rows {
                    let active = self.prefs_ui.cap.as_ref().is_some_and(|c| c.command == r.command && c.ctx == r.ctx && c.index == r.index);
                    let resp = ui.selectable_label(active, &r.title);
                    if resp.clicked() {
                        // Keep keyboard focus off the row, or Space and Enter would click it again.
                        resp.surrender_focus();
                        start = Some(Capture { command: r.command.clone(), ctx: r.ctx, index: r.index, strokes: vec![] });
                    }
                    ui.monospace(if active { "press keys..." } else if r.keys.is_empty() { "-" } else { &r.keys });
                    ui.label(RichText::new(editor(r.ctx)).color(t.form_dim));
                    ui.label(RichText::new(&r.command).color(t.form_dim).small());
                    ui.end_row();
                }
            });
        });
        if start.is_some() {
            self.prefs_ui.cap = start;
        }
    }

    /// The box above the table while a row waits for keys: the keys typed, a conflict warning, and Set / Clear / Cancel.
    fn capture_bar(&mut self, ui: &mut egui::Ui, p: &mut Prefs) {
        let Some(mut cap) = self.prefs_ui.cap.take() else { return };
        for s in ui.ctx().input(|i| super::keys::strokes_in(&i.events)) {
            if cap.strokes.len() < 4 {
                cap.strokes.push(s);
            }
        }
        // They are being recorded: Enter and Esc must not also answer the window.
        ui.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { pressed: true, .. })));
        let t = solidcraft_theme::Tokens::get();
        let map = &self.prefs_ui.map.as_ref().expect("loaded").1;
        let title = self.label_of(&cap.command).unwrap_or_else(|| super::keys::humanize(&cap.command));
        // A replaced binding keeps its `when` (X while dragging stays X while dragging).
        let when = cap.index.and_then(|i| map.bindings.get(i)).map_or(When::Always, |b| b.when);
        let conflicts = if cap.strokes.is_empty() { vec![] } else { map.conflicts(&cap.strokes, cap.ctx, when, cap.index) };
        let typed = coppercraft_keymap::chord_text(&cap.strokes).replace(',', ", ");
        let (mut set, mut clear, mut cancel) = (false, false, false);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("Rebinding {title}:")).strong());
                ui.monospace(if typed.is_empty() { "press the keys now (several keys make a chord)".to_string() } else { typed.clone() });
            });
            for b in conflicts.iter().map(|&i| &map.bindings[i]).filter(|b| !self.ui.leaves_out(&b.command, b.context)) {
                let what = self.label_of(&b.command).unwrap_or_else(|| super::keys::humanize(&b.command));
                ui.label(RichText::new(format!("{} clashes with {what} ({}). Set will unbind it.", coppercraft_keymap::chord_text(&b.keys).replace(',', ", "), match b.context { Context::Any => "all editors", Context::Schematic => "Schematic", Context::Pcb => "PCB" })).color(solidcraft_theme::Tokens::get().warning));
            }
            ui.horizontal(|ui| {
                set = ui.add_enabled(!cap.strokes.is_empty(), egui::Button::new("Set")).clicked();
                if ui.add_enabled(!cap.strokes.is_empty(), egui::Button::new("Retype")).clicked() {
                    cap.strokes.clear();
                }
                clear = ui.add_enabled(cap.index.is_some(), egui::Button::new("Remove this shortcut")).clicked();
                cancel = ui.button("Cancel").clicked();
                let _ = t;
            });
        });
        if set || clear {
            // Editing always lands in the User preset: the draft is a copy of the shown one.
            p.keymap = Preset::User;
            let (_, km) = self.prefs_ui.map.as_mut().expect("loaded");
            let own = cap.index;
            let drop: Vec<usize> = if set { conflicts.iter().copied().chain(own).collect() } else { own.into_iter().collect() };
            let mut i = 0;
            km.bindings.retain(|_| {
                i += 1;
                !drop.contains(&(i - 1))
            });
            if set {
                km.bindings.push(Binding { keys: cap.strokes.clone(), command: cap.command.clone(), context: cap.ctx, when });
            }
            self.prefs_ui.map.as_mut().expect("loaded").0 = Preset::User;
            self.prefs_ui.map_dirty = true;
        } else if !cancel {
            self.prefs_ui.cap = Some(cap);
        }
    }
}

fn choose<T: PartialEq + Copy>(ui: &mut egui::Ui, id: &str, value: &mut T, options: &[(T, &str)]) {
    let shown = options.iter().find(|o| o.0 == *value).map_or("Custom", |o| o.1);
    egui::ComboBox::from_id_salt(id).selected_text(shown).width(160.0).show_ui(ui, |ui| {
        for (v, label) in options {
            ui.selectable_value(value, *v, *label);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_and_boxes_show_on_shaded_rows() {
        for dark in [false, true] {
            accent::set_dark(dark);
            let ctx = egui::Context::default();
            apply_theme(&ctx);
            let v = ctx.global_style().visuals.clone();
            let row = v.faint_bg_color;
            assert!(row != v.widgets.inactive.bg_fill && row != v.widgets.inactive.weak_bg_fill && row != v.panel_fill, "dark {dark}: {row:?}");
            assert_eq!(v.hyperlink_color, accent::tokens(dark).selected_ink, "dark {dark}");
        }
    }

    #[test]
    fn defaults_match_the_editor_grids() {
        let d = Prefs::default();
        assert_eq!((grid_label(d.sheet_grid), grid_label(d.board_grid)), ("25mil".to_string(), "0.1mm".to_string()));
        assert!(!d.units_mm, "units open in mil, as the 25 mil sheet grid reads, so Location X and Y land on the grid");
        assert!(SHEET_GRIDS.iter().any(|g| g.0 == d.sheet_grid) && BOARD_GRIDS.iter().any(|g| g.0 == d.board_grid) && AUTOSAVE.iter().any(|a| a.0 == d.autosave_secs));
    }

    #[test]
    fn keyboard_shortcuts_of_a_release_name_no_unbuilt_command() {
        use super::super::{popout::fake, soon::release_view};
        let listed = |what: &str| {
            let ctx = fake::context();
            let mut s = Shell::new(&ctx, None);
            s.prefs_show_page("keys");
            (s.prefs_ui.show_unbound, s.prefs_ui.filter) = (true, what.into());
            fake::pass(&ctx, vec![], |ui| s.prefs_dialog(ui.ctx()));
            let shown = fake::pass(&ctx, vec![], |ui| s.prefs_dialog(ui.ctx())).0;
            assert!(s.prefs_ui.map.as_ref().unwrap().1.bindings.iter().any(|b| b.command == "edit.select.board"), "the keymap itself keeps its line");
            shown.iter().filter(|t| t.0 == what).count()
        };
        // One with a shortcut, one with none, and a built one. The search box shows the text once.
        let of = || ["edit.select.board", "pcb.design.xsignals.create_xsignals", "edit.properties"].map(&listed);
        let dev = of();
        assert!(dev.iter().all(|n| *n > 1), "{dev:?}");
        let _view = release_view::set();
        assert_eq!(of(), [1, 1, dev[2]]);
    }

    #[test]
    fn long_preferences_pages_fit_after_the_viewport_shrinks() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        for height in [760.0, 340.0] {
            let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, height));
            for page in ["keys", "schematic.graphical_editing", "colors"] {
                shell.prefs_show_page(page);
                for _ in 0..2 {
                    let input = egui::RawInput { screen_rect: Some(bounds), ..Default::default() };
                    let mut output = ctx.run_ui(input, |ui| shell.prefs_dialog(ui.ctx()));
                    output.textures_delta.clear();
                }
                let rect = ctx.memory(|memory| memory.area_rect(egui::Id::unique(("popup", PREFERENCES_WINDOW)))).unwrap();
                assert!(bounds.expand(1.0).contains_rect(rect), "{page}: {rect:?} outside {bounds:?}");
            }
        }
    }

    #[test]
    fn changing_units_is_remembered_for_the_next_start() {
        let before = get().units_mm;
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.dispatch("view.toggle_units");
        assert_eq!(shell.units_mm, !before);
        assert_eq!(get().units_mm, !before, "the unit is a preference and is saved the moment it changes");
        assert_eq!(Shell::new(&ctx, None).units_mm, !before, "a new window starts in the unit last chosen");
        set_units(before).unwrap();
    }

    #[test]
    fn units_survive_a_save_and_load_back() {
        let dir = std::env::temp_dir().join(format!("cc-prefs-units-{}", std::process::id()));
        let f = dir.join("prefs.json");
        let mut p = Prefs::default();
        p.units_mm = true;
        save_to(&f, &p).unwrap();
        assert!(load_from(&f).units_mm);
        let _ = std::fs::remove_dir_all(&dir);
        p.units_mm = false;
        save_to(&f, &p).unwrap();
        assert!(!load_from(&f).units_mm);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prefs_save_and_load_back() {
        let dir = std::env::temp_dir().join(format!("cc-prefs-{}", std::process::id()));
        let f = dir.join("prefs.json");
        // A missing file is the defaults.
        assert!(load_from(&f) == Prefs::default());
        let p = Prefs {
            agent_setting: "allow".into(),
            update_channel: Some(coppercraft_update::Channel::Main),
            notes_seen: "0.2.0".into(),
            notes_from: Some("0.1.3".into()),
            set_up_done: true,
            review_name: "Sam".into(),
            review_drawings: false,
            recent_tools: vec!["pcb.place.via".into()],
            units_mm: false,
            sheet_grid: 1_270_000,
            board_grid: 127_000,
            sheet_grid_visible: true,
            short_layer_names: true,
            frame_times: false,
            elec_grid: false,
            elec_range: 1_524_000,
            hot_spot: false,
            autosave_secs: 300,
            keymap: Preset::KiCad,
            dark: false,
            sheet_size: "B",
            sheet_portrait: true,
            sheet_template: "Compact".into(),
            font: TextFont::TrueType { family: "Inter".into(), bold: true, italic: true },
            output_dir: "/tmp/fab".into(),
            board_colors: crate::view::ColorSet::Daylight,
            layer_colors: [[("Top Layer".to_string(), 0x12AB34), ("Mid-Layer 1".to_string(), 0xFFFFFF)].into(), Default::default(), Default::default(), [("Top Layer".to_string(), 0x00AB34)].into()],
            export_folders: BTreeMap::from([("kicad /tmp/board.ccprj".to_string(), "/tmp/kicad".to_string())]),
            cross_select: false,
            cross_net: false,
            key_feedback: false,
            remove_loops: false,
            auto_primary: -2,
            auto_secondary: 5,
            page: coppercraft_outjob::SchematicPdfSettings { paper: coppercraft_outjob::Paper::A3, margin_mm: 12.5, ..Default::default() },
            device_sheets: vec!["/tmp/Device Sheets".into()],
            favorites: [vec!["IsVia".into()], vec!["IsWire".into(), "IsPort".into()]],
            sch: schematic::SchEdit { reset_designators: true, break_length: Cut::Fixed, break_multiple: 7, break_fixed: 25, break_box: Show::Always, break_ends: Show::Never },
        };
        save_to(&f, &p).unwrap();
        let back = load_from(&f);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(back == p, "prefs did not survive a save and reload: {}", to_json(&back));
        // Properties takes any grid, not only the listed ones.
        let typed = from_json(&json!({"sheet_grid_nm": 762_000, "electrical_grid_range_nm": 762_000}));
        assert_eq!((typed.sheet_grid, typed.elec_range, grid_label(typed.sheet_grid)), (762_000, 762_000, "30mil".to_string()));
        // Unknown values fall back to the defaults instead of failing.
        let odd = from_json(&json!({"sheet_size": "Z9", "sheet_grid_nm": 3, "theme": 7, "layer_colors": {"Top Layer": "green"}}));
        assert!(odd == Prefs::default());
        // The template preference of before the Column default: kept unless it was that default.
        for (old, now) in [("Standard", frame::NEW), ("Compact", "Compact")] {
            assert_eq!(from_json(&json!({"sheet_template": old})).sheet_template, now);
        }
    }

    #[test]
    fn an_old_remember_pair_route_choice_still_loads() {
        let dir = std::env::temp_dir().join(format!("cc-prefs-old-{}", std::process::id()));
        let f = dir.join("prefs.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&f, r#"{"remember_pair_route_choice": false, "units": "mm", "board_grid_nm": 127000}"#).unwrap();
        let p = load_from(&f);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(p.units_mm && p.board_grid == 127_000, "an old file with the removed key keeps its other settings");
    }

    #[test]
    fn a_new_sheet_starts_with_the_grid_hidden() {
        assert!(!Prefs::default().sheet_grid_visible, "the schematic grid is off by default");
        assert_eq!(from_json(&json!({"update_channel": "https://example.com/feed.xml"})).update_channel, None, "only the two channels");
        assert!(!from_json(&json!({})).sheet_grid_visible);
        assert!(from_json(&json!({"sheet_grid_visible": true})).sheet_grid_visible, "turning it on is remembered");
    }

    #[test]
    fn loop_removal_is_on_until_turned_off() {
        assert!(Prefs::default().remove_loops);
        assert!(from_json(&json!({"auto_remove_loops": false})).remove_loops, "saved while off was the default, not chosen");
        assert!(!from_json(&json!({"new_route_replaces_old": false})).remove_loops, "turning it off is remembered");
    }

    #[test]
    fn schematic_pages_follow_altium() {
        let names: Vec<&str> = SCH_TREE.iter().map(|t| t.1).collect();
        assert_eq!(names, ["General", "Graphical Editing", "Compiler", "AutoFocus", "Library AutoZoom", "Grids", "Break Wire", "Defaults"]);
        for (page, dev, _) in SCH_PAGES {
            assert!(Page::named(&format!("schematic.{dev}")) == Page::Sch(page), "COPPERCRAFT_PREFS=schematic.{dev} opens its page");
            assert!(super::super::panel_fields::kind(&format!("prefs.schematic.{dev}")).is_some(), "panel_fields.txt has prefs.schematic.{dev}");
        }
        assert!(Page::named("schematic") == Page::Sch(SchPage::General), "Tools > Schematic Preferences opens General, as Altium does");
    }

    #[test]
    fn schematic_controls_show_current_settings_and_both_preset_groups() {
        let ctx = egui::Context::default();
        let mut prefs = Prefs::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| schematic::controls(ui, &mut prefs, "grids"));
        out.textures_delta.clear();
        let labels: Vec<_> = out.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.job.text.as_str()),
            _ => None,
        }).collect();
        let pos = |s| labels.iter().position(|&label| label == s).expect("grid heading or field rendered");
        assert!(pos("Grid Options") < pos("Visible Grid"));
        assert!(pos("Visible Grid") < pos("Active Snap and Electrical Grids"));
        assert!(pos("Active Snap and Electrical Grids") < pos("Snap Grid"));
        assert!(pos("Snap Grid") < pos("Imperial Grid Presets"));
        assert!(pos("Imperial Grid Presets") < pos("Metric Grid Presets"));
    }
}
