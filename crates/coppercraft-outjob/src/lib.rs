//! Export sets: `.ccoutjob` files, Coppercraft's equivalent of Altium OutJob files. A set lists
//! output containers (a folder, optionally zipped) and the outputs each one produces: Gerber,
//! drill, BOM, pick and place, netlist, and PDF schematic, assembly and fabrication drawings. [`run`] writes them from a project; [`import_altium`]
//! reads an Altium `.OutJob`.

mod altium;
pub mod compare;
mod fabnotes;
pub mod jlc;
pub mod ipc2581;
pub mod step;
mod outputs;
mod rows;
mod pdf_table;
pub mod pdfs;
mod run;
mod xlsx;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod preview_tests;
#[cfg(test)]
mod step_tests;

pub use altium::import_altium;
pub use outputs::{Bill, BillLine, Table, bom_file, bom_table, bom_text, bom_xlsx, csv_field, pnp_table, xml_escape};
pub use pdf_table::{share, wrap};
pub use rows::{Finding, Line, ONLY_ON_BOARD, Parts, Rows, behind, built_params, is_dnp, only_on_board};

/// A one-sheet Excel workbook of a table (header row in bold, Quantity and Item # as numbers).
pub fn xlsx_workbook(sheet: &str, header: &[String], rows: &[Vec<String>]) -> Result<Vec<u8>> {
    xlsx::workbook(sheet, header, rows, &["Quantity", "Qty", "Item #", "Item"])
}
pub use run::{bills, board_suffix, container_folder, expand, not_held, variants_exist, Made, OpenNets, OutputReport, Report, date_from_epoch_days, run, run_with, today};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const FORMAT: &str = "ccoutjob 1";

/// How serious a missing manufacturer part number is, for the BOM and the design check alike:
/// a warning, because the bare board can still be made without one.
pub fn missing_mpn_level() -> &'static str {
    "warning"
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("zip: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("gerber: {0}")]
    Gerber(#[from] coppercraft_gerber::Error),
    #[error("not a ccoutjob file (format `{0}`)")]
    Format(String),
    #[error("the project has no board {0}")]
    NoBoard(usize),
    /// A copper output of a board with an out-of-date pour; the message names it and the fix.
    #[error("{0}")]
    StalePours(String),
    /// A via on a layer the board's stack does not have; the message names it and the fix.
    #[error("{0}")]
    Vias(String),
    /// The output kind is modelled but not implemented yet.
    #[error("output `{0}` is not implemented yet")]
    Soon(String),
    /// A PDF could not be drawn; the message says what to fix.
    #[error("{0}")]
    Pdf(String),
    /// The IPC-2581 file could not be written; the message says what to fix.
    #[error("{0}")]
    Ipc2581(String),
    /// The STEP file could not be written; the message says what to fix.
    #[error("{0}")]
    Step(String),
    /// A Gerber output's settings name a layer no Gerber has; the message lists the names.
    #[error("{0}")]
    Layers(String),
    /// A panel's embedded boards could not be flattened; the message says what to fix.
    #[error("{0}")]
    Panel(String),
    /// An output reads a board the project does not have.
    #[error("output `{0}` is made from board `{1}`, which the project does not have: choose another data source")]
    NoSource(String, String),
    /// A variant the project does not have, and those it has.
    #[error("there is no variant `{0}` in the project ({1}), and the base design is not built in its place: choose the variant again (outjob.set_variant for an export set)")]
    NoVariant(String, String),
    /// `only` named no container or output of the job, and the names there are.
    #[error("the job has no container or output `{0}`: {1}")]
    NoOutput(String, String),
}

pub type Result<T> = std::result::Result<T, Error>;

type Extra = BTreeMap<String, Value>;

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutJob {
    pub format: String,
    pub name: String,
    /// The project variant to build for; none means the one that is active, empty the base design.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    /// Run the validation outputs (design rules, electrical rules, design check) first, and stop
    /// before any other output when one fails.
    #[serde(default, skip_serializing_if = "is_false")]
    pub stop_on_validation_errors: bool,
    pub containers: Vec<Container>,
    /// Fields this version does not know, kept so a save does not lose them.
    #[serde(flatten)]
    pub extra: Extra,
}

impl OutJob {
    /// The variant `output` builds (with none, the variant of the job itself): its own, else the
    /// job's, else `active`, the project's current one. `None` is the base design.
    pub fn builds<'a>(&'a self, output: Option<&'a Output>, active: Option<&'a str>) -> Option<&'a str> {
        output.and_then(|o| o.variant.as_deref()).or(self.variant.as_deref()).or(active).filter(|v| !v.is_empty())
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Altium's "Output Container": a folder (or zip) that outputs are written into.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Container {
    pub name: String,
    /// Folder under the output root; `{project}`, `{date}`, `{variant}` and `{board}` expand.
    pub folder: String,
    #[serde(default)]
    pub zip: bool,
    pub outputs: Vec<Output>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Output {
    #[serde(default = "yes")]
    pub enabled: bool,
    pub name: String,
    /// The variant this output builds, over the job's; none means the job's variant, empty the base design.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    /// The board this output is made from (its Data Source), by name; none means the board the job runs for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(flatten)]
    pub kind: Kind,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Units {
    Mm,
    Mil,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BomFormat {
    Csv,
    Xlsx,
    /// Tab-separated text, one line per BOM row (opens in any spreadsheet).
    Tsv,
    Html,
    /// Pages with a title block, as the drawings have.
    Pdf,
}

impl BomFormat {
    pub fn extension(self) -> &'static str {
        match self {
            BomFormat::Csv => "csv",
            BomFormat::Xlsx => "xlsx",
            BomFormat::Tsv => "tsv",
            BomFormat::Html => "html",
            BomFormat::Pdf => "pdf",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GerberSettings {
    /// File name stem; empty means the board name.
    pub stem: String,
    /// Layers to write, by file suffix (`F_Cu`, `Edge_Cuts`, `Mechanical_1`); empty means all.
    pub layers: Vec<String>,
    /// Layers to leave out, by file suffix, after `layers` (`Mechanical_1` drops the dimensions).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
    /// Mechanical layers to plot, by number; None (the default) plots every one in use, as
    /// Altium's "Used On", but for the assembly (13), board-edge (14) and courtyard (15, 16) layers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mechanical: Option<Vec<u8>>,
    /// Coordinates from the board's absolute zero instead of its user origin (Altium's default).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub absolute: bool,
    pub mask_expansion_mm: f64,
    pub paste_expansion_mm: f64,
    pub profile_width_mm: f64,
}

impl GerberSettings {
    /// Refuse a layer name that no Gerber file has, on any board: it would be passed over.
    pub fn check_layers(&self) -> std::result::Result<(), String> {
        const NAMES: [&str; 10] = ["F_Cu", "B_Cu", "F_Mask", "B_Mask", "F_Paste", "B_Paste", "F_Silkscreen", "B_Silkscreen", "Edge_Cuts", "V_Score"];
        let numbered = |l: &str, before: &str, after: &str| {
            let n = l.get(..before.len()).filter(|b| b.eq_ignore_ascii_case(before)).and_then(|_| l.get(before.len()..l.len().checked_sub(after.len())?))?;
            l.get(l.len() - after.len()..)?.eq_ignore_ascii_case(after).then(|| n.parse::<u8>().ok())?
        };
        // Mechanical 9 is written as V_Score, and 10 is part of the board profile.
        let known = |l: &str| NAMES.iter().any(|n| n.eq_ignore_ascii_case(l)) || numbered(l, "In", "_Cu").is_some_and(|n| n > 0) || numbered(l, "Mechanical_", "").is_some_and(|n| n > 0 && n != 9 && n != 10);
        match self.layers.iter().chain(&self.exclude).find(|l| !known(l)) {
            Some(l) => Err(format!("there is no Gerber layer `{l}`: use {}, In1_Cu (the first inner layer, and so on) or Mechanical_1 (and so on; Mechanical 9 is V_Score, and 10 is part of Edge_Cuts)", NAMES.join(", "))),
            None => Ok(()),
        }
    }

    /// Whether `layers` and `exclude` keep the Gerber file `name`.
    fn keeps(&self, name: &str) -> bool {
        let is = |l: &String| l.eq_ignore_ascii_case(layer_of(name));
        (self.layers.is_empty() || self.layers.iter().any(is)) && !self.exclude.iter().any(is)
    }
}

/// The layer a Gerber file is of: the part of its name after the last `-` (`F_Cu`).
pub fn layer_of(name: &str) -> &str {
    let base = name.rsplit_once('.').map_or(name, |x| x.0);
    base.rsplit_once('-').map_or(base, |x| x.1)
}

impl Default for GerberSettings {
    fn default() -> Self {
        GerberSettings { stem: String::new(), layers: vec![], exclude: vec![], mechanical: None, absolute: false, mask_expansion_mm: 0.05, paste_expansion_mm: 0.0, profile_width_mm: 0.1 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BomSettings {
    /// Column names, by default [`BomSettings::altium_columns`]: Designator, Value, Comment (each stands in
    /// for the other when that is empty), Footprint (or Package), Quantity (or Qty), MPN (or Mfg Part #),
    /// Manufacturer, Verified (yes, reference-checked,
    /// no), Description, Item # (the line number), LCSC Part # (from an `LCSC` parameter), or any component parameter
    /// name. `Header=Source` writes the header `Header` filled from `Source` (`LCSC Part #=LCSC`).
    pub columns: Vec<String>,
    /// One line per distinct `group_by` combination, with the designators joined.
    pub group: bool,
    /// What makes two parts one BOM line when `group` is on: column names, as in Altium's Grouped
    /// Columns. Default Comment, Footprint, MPN.
    #[serde(skip_serializing_if = "is_default_group_by")]
    pub group_by: Vec<String>,
    /// Row order: column names, each optionally followed by `asc` or `desc`; the first is the most significant.
    /// Empty keeps the designator order.
    pub sort: Vec<String>,
    /// List the parts the variant or a DNP parameter leaves off too, marked in a `Fitted` column.
    pub include_not_fitted: bool,
    pub format: BomFormat,
    /// File name template; empty means `{project}-BOM.csv`.
    pub file: String,
}

impl Default for BomSettings {
    fn default() -> Self {
        BomSettings {
            columns: BomSettings::altium_columns(),
            group: true,
            group_by: BomSettings::default_group_by(),
            sort: vec![],
            include_not_fitted: false,
            format: BomFormat::Csv,
            file: String::new(),
        }
    }
}

fn is_default_group_by(g: &[String]) -> bool {
    g == BomSettings::default_group_by()
}

impl BomSettings {
    pub fn default_group_by() -> Vec<String> {
        ["Comment", "Footprint", "MPN"].map(String::from).to_vec()
    }

    /// The columns Altium's Bill of Materials starts with.
    pub fn altium_columns() -> Vec<String> {
        ["Designator", "Comment", "Description", "Footprint", "Quantity", "Manufacturer", "MPN", "Supplier", "Supplier PN"].map(String::from).to_vec()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PnpSettings {
    pub units: Units,
    /// Column names, each written as given: Designator, Value (or Comment, Val), Footprint (or Package), X (or Mid X,
    /// PosX), Y (or Mid Y, PosY; both the middle of the part's pad centres, as Altium's Center-X/Y), Rotation (or Rot), Side (or Layer, written Top/Bottom), or any component parameter name;
    /// `Header=Source` as for the BOM.
    pub columns: Vec<String>,
    /// File name template; empty means `{project}-PnP.csv`.
    pub file: String,
    /// JLCPCB conventions: positions are the middle of the box around each part's named pads (their copper, not their
    /// centres), rotations carry the
    /// per-package offsets in [`jlc`] and bottom-side parts are turned the way JLCPCB reads them.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub jlcpcb: bool,
    /// Positions from the board's absolute zero instead of its user origin. A job whose Gerbers
    /// are all absolute does this by itself.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub absolute: bool,
}

impl Default for PnpSettings {
    fn default() -> Self {
        PnpSettings { units: Units::Mm, columns: Self::generic_columns(), file: String::new(), jlcpcb: false, absolute: false }
    }
}

impl PnpSettings {
    /// Altium's Pick and Place Setup columns: Designator, Comment, Layer, Footprint, Center-X(mm),
    /// Center-Y(mm), Rotation, Description.
    pub fn generic_columns() -> Vec<String> {
        ["Designator", "Comment", "Layer", "Footprint", "Center-X(mm)", "Center-Y(mm)", "Rotation", "Description"].map(String::from).to_vec()
    }

    /// Whether the columns are Altium's: the file then carries Altium's header block, quotes every
    /// field, writes layers as TopLayer/BottomLayer and positions with their unit (`12.7000mm`).
    pub fn is_altium(&self) -> bool {
        self.columns.is_empty() || self.columns == Self::generic_columns()
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NetlistSettings {
    /// File name template; empty means `{project}-netlist` with the format's extension.
    pub file: String,
    #[serde(skip_serializing_if = "is_default_netlist_format")]
    pub format: NetlistFormat,
}

fn is_default_netlist_format(f: &NetlistFormat) -> bool {
    *f == NetlistFormat::Text
}

/// The netlist file formats, as Altium's Netlist output offers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetlistFormat {
    /// Each net with its pins, as plain text.
    #[default]
    Text,
    /// Altium's Protel 2 netlist: a block per component, then a block per net.
    Protel2,
    /// PADS-PCB ASCII (`*PADS-PCB*`, `*PART*`, `*NET*`).
    Pads,
    /// Telesis (`$PACKAGES`, `$NETS`).
    Telesis,
    /// A KiCad netlist (`.net`, s-expression).
    KiCad,
}

impl NetlistFormat {
    pub const ALL: [NetlistFormat; 5] = [NetlistFormat::Text, NetlistFormat::Protel2, NetlistFormat::Pads, NetlistFormat::Telesis, NetlistFormat::KiCad];

    pub fn extension(self) -> &'static str {
        match self {
            NetlistFormat::Text => "txt",
            NetlistFormat::Protel2 => "NET",
            NetlistFormat::Pads => "asc",
            NetlistFormat::Telesis => "tel",
            NetlistFormat::KiCad => "net",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FabNotesSettings {
    /// Gerber file name stem the notes list; empty means the board name.
    pub stem: String,
    /// File name template; empty means `readme.txt`.
    pub file: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SchematicPdfSettings {
    /// Embed component parameters and net connections as PDF hover notes.
    pub include_hover_notes: bool,
    /// Write the bookmark tree (sheets, parts, nets) in the reader's side panel.
    pub include_bookmarks: bool,
    /// The paper every page is printed on; `as_sheet` keeps each sheet's own size.
    pub paper: Paper,
    pub orientation: Orientation,
    /// `fit` scales each sheet as large as the margins allow; `percent` uses `scale_percent`.
    pub scale_mode: ScaleMode,
    pub scale_percent: f32,
    /// Blank border on every side, in millimetres.
    pub margin_mm: f32,
    pub colour_set: ColourSet,
}

impl Default for SchematicPdfSettings {
    fn default() -> Self {
        Self { include_hover_notes: false, include_bookmarks: true, paper: Paper::default(), orientation: Orientation::default(), scale_mode: ScaleMode::default(), scale_percent: 100.0, margin_mm: 0.0, colour_set: ColourSet::default() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Paper {
    #[default]
    AsSheet,
    A4,
    A3,
    A2,
    A1,
    A0,
    Letter,
    Legal,
    Tabloid,
}

impl Paper {
    pub const ALL: [Paper; 9] = [Paper::AsSheet, Paper::A4, Paper::A3, Paper::A2, Paper::A1, Paper::A0, Paper::Letter, Paper::Legal, Paper::Tabloid];

    pub fn label(self) -> &'static str {
        match self {
            Paper::AsSheet => "As the sheet",
            Paper::A4 => "A4",
            Paper::A3 => "A3",
            Paper::A2 => "A2",
            Paper::A1 => "A1",
            Paper::A0 => "A0",
            Paper::Letter => "Letter",
            Paper::Legal => "Legal",
            Paper::Tabloid => "Tabloid",
        }
    }

    /// Width and height in millimetres, portrait; `None` for `as_sheet`.
    pub fn mm(self) -> Option<(f32, f32)> {
        Some(match self {
            Paper::AsSheet => return None,
            Paper::A4 => (210.0, 297.0),
            Paper::A3 => (297.0, 420.0),
            Paper::A2 => (420.0, 594.0),
            Paper::A1 => (594.0, 841.0),
            Paper::A0 => (841.0, 1189.0),
            Paper::Letter => (215.9, 279.4),
            Paper::Legal => (215.9, 355.6),
            Paper::Tabloid => (279.4, 431.8),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Orientation {
    /// Each sheet keeps the way round it is drawn.
    #[default]
    Auto,
    Landscape,
    Portrait,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScaleMode {
    #[default]
    Fit,
    Percent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColourSet {
    #[default]
    Colour,
    Gray,
    Mono,
}

impl SchematicPdfSettings {
    /// Whether the pages need re-laying out or recolouring after they are drawn.
    pub fn changes_pages(&self) -> bool {
        self.paper != Paper::AsSheet || self.orientation != Orientation::Auto || self.scale_mode != ScaleMode::Fit || self.margin_mm > 0.0 || self.colour_set != ColourSet::Colour
    }

    /// The page size in points for a drawing of `own` points, or `own` if the paper is the sheet's.
    pub fn page_pt(&self, own: (f32, f32)) -> (f32, f32) {
        const PT: f32 = 72.0 / 25.4;
        let (w, h) = match self.paper.mm() {
            Some((w, h)) => (w * PT, h * PT),
            None => (own.0.min(own.1), own.0.max(own.1)),
        };
        let landscape = match self.orientation {
            Orientation::Auto => own.0 >= own.1,
            Orientation::Landscape => true,
            Orientation::Portrait => false,
        };
        if landscape { (h, w) } else { (w, h) }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "settings", rename_all = "snake_case")]
pub enum Kind {
    Gerber(GerberSettings),
    NcDrill(GerberSettings),
    GerberJob(GerberSettings),
    Bom(BomSettings),
    PickAndPlace(PnpSettings),
    Netlist(NetlistSettings),
    /// A readme for the fab: stackup, finish, colours, drill table and file list.
    FabNotes(FabNotesSettings),
    /// Every schematic sheet with a title block, one A4 page each (vector).
    SchematicPdf(Option<SchematicPdfSettings>),
    /// Top and bottom assembly views (courtyards, designators, pin-1 marks) and the BOM.
    AssemblyPdf,
    /// The outline with dimensions, drill symbols and table, stackup and fab notes.
    FabDrawingPdf,
    Step,
    Ipc2581,
    OdbPlusPlus,
    /// The design rule check report (HTML), as Altium's Design Rules Check output.
    DrcReport,
    /// The electrical rules check report (HTML), as Altium's Electrical Rules Check output.
    ErcReport,
    /// The verdict of `design.check` on whether the board can be ordered (HTML).
    DesignCheck,
    /// An Altium output with no equivalent here, kept by its type name.
    Unsupported { type_name: String },
}

impl Kind {
    /// The kind's name as written in the file.
    pub fn id(&self) -> &'static str {
        match self {
            Kind::Gerber(_) => "gerber",
            Kind::NcDrill(_) => "nc_drill",
            Kind::GerberJob(_) => "gerber_job",
            Kind::Bom(_) => "bom",
            Kind::PickAndPlace(_) => "pick_and_place",
            Kind::Netlist(_) => "netlist",
            Kind::FabNotes(_) => "fab_notes",
            Kind::SchematicPdf(_) => "schematic_pdf",
            Kind::AssemblyPdf => "assembly_pdf",
            Kind::FabDrawingPdf => "fab_drawing_pdf",
            Kind::Step => "step",
            Kind::Ipc2581 => "ipc2581",
            Kind::OdbPlusPlus => "odb_plus_plus",
            Kind::DrcReport => "drc_report",
            Kind::ErcReport => "erc_report",
            Kind::DesignCheck => "design_check",
            Kind::Unsupported { .. } => "unsupported",
        }
    }

    /// The ids of every kind an output can be made with (`outjob.output.add`).
    pub const IDS: [&'static str; 16] = [
        "gerber", "nc_drill", "gerber_job", "fab_notes", "fab_drawing_pdf", "ipc2581", "odb_plus_plus", "pick_and_place", "assembly_pdf",
        "schematic_pdf", "step", "bom", "netlist", "drc_report", "erc_report", "design_check",
    ];

    /// A kind with its default settings, from its id (`gerber`, `drc_report`).
    pub fn from_id(id: &str) -> Option<Kind> {
        Some(match id {
            "gerber" => Kind::Gerber(GerberSettings::default()),
            "nc_drill" => Kind::NcDrill(GerberSettings::default()),
            "gerber_job" => Kind::GerberJob(GerberSettings::default()),
            "fab_notes" => Kind::FabNotes(FabNotesSettings::default()),
            "fab_drawing_pdf" => Kind::FabDrawingPdf,
            "ipc2581" => Kind::Ipc2581,
            "odb_plus_plus" => Kind::OdbPlusPlus,
            "pick_and_place" => Kind::PickAndPlace(PnpSettings::default()),
            "assembly_pdf" => Kind::AssemblyPdf,
            "schematic_pdf" => Kind::SchematicPdf(Some(SchematicPdfSettings::default())),
            "step" => Kind::Step,
            "bom" => Kind::Bom(BomSettings::default()),
            "netlist" => Kind::Netlist(NetlistSettings::default()),
            "drc_report" => Kind::DrcReport,
            "erc_report" => Kind::ErcReport,
            "design_check" => Kind::DesignCheck,
            _ => return None,
        })
    }

    /// Whether [`run`] can write this kind; the others fail with [`Error::Soon`].
    pub fn is_made(&self) -> bool {
        !matches!(self, Kind::OdbPlusPlus | Kind::Unsupported { .. })
    }

    /// Whether the output is not the same in every variant, so it has one to choose.
    pub fn follows_variant(&self) -> bool {
        matches!(self, Kind::Bom(_) | Kind::PickAndPlace(_) | Kind::SchematicPdf(_) | Kind::AssemblyPdf | Kind::Ipc2581 | Kind::Step | Kind::DesignCheck)
    }

    /// Whether the output is made from one board, so it has a board to choose as its data source.
    /// The check reports run on the board the job runs for; the others read the whole project.
    pub fn from_board(&self) -> bool {
        !matches!(self, Kind::SchematicPdf(_) | Kind::Netlist(_) | Kind::DrcReport | Kind::ErcReport | Kind::DesignCheck | Kind::Unsupported { .. })
    }

    /// What the output is for, as Altium's OutJob editor groups outputs: Fabrication, Assembly,
    /// Documentation, Report, Validation or Export.
    pub fn category(&self) -> &'static str {
        match self {
            Kind::Gerber(_) | Kind::NcDrill(_) | Kind::GerberJob(_) | Kind::FabNotes(_) | Kind::FabDrawingPdf | Kind::Ipc2581 | Kind::OdbPlusPlus => "Fabrication",
            Kind::PickAndPlace(_) | Kind::AssemblyPdf => "Assembly",
            Kind::SchematicPdf(_) => "Documentation",
            Kind::Step => "Export",
            Kind::Bom(_) | Kind::Netlist(_) | Kind::Unsupported { .. } => "Report",
            Kind::DrcReport | Kind::ErcReport | Kind::DesignCheck => "Validation",
        }
    }

    /// The name a new output of this kind gets, as Altium names them.
    pub fn default_name(&self) -> &str {
        match self {
            Kind::Gerber(_) => "Gerber",
            Kind::NcDrill(_) => "Drill",
            Kind::GerberJob(_) => "Gerber Job",
            Kind::FabNotes(_) => "Fab Notes",
            Kind::FabDrawingPdf => "Fab Drawing",
            Kind::Ipc2581 => "IPC-2581",
            Kind::OdbPlusPlus => "ODB++",
            Kind::PickAndPlace(_) => "Pick and Place",
            Kind::AssemblyPdf => "Assembly Drawing",
            Kind::SchematicPdf(_) => "Schematic",
            Kind::Step => "STEP",
            Kind::Bom(_) => "Bill of Materials",
            Kind::Netlist(_) => "Netlist",
            Kind::DrcReport => "Design Rules Check",
            Kind::ErcReport => "Electrical Rules Check",
            Kind::DesignCheck => "Design Check",
            Kind::Unsupported { type_name } => type_name,
        }
    }

    /// Every setting name this kind takes, including those a file leaves out at their default.
    pub fn setting_names(&self) -> &'static [&'static str] {
        match self {
            Kind::Gerber(_) | Kind::NcDrill(_) | Kind::GerberJob(_) => &["stem", "layers", "exclude", "mechanical", "absolute", "mask_expansion_mm", "paste_expansion_mm", "profile_width_mm"],
            Kind::Bom(_) => &["columns", "group", "group_by", "sort", "include_not_fitted", "format", "file"],
            Kind::PickAndPlace(_) => &["units", "columns", "file", "jlcpcb", "absolute"],
            Kind::Netlist(_) => &["file", "format"],
            Kind::FabNotes(_) => &["stem", "file"],
            Kind::SchematicPdf(_) => &["include_hover_notes", "include_bookmarks", "paper", "orientation", "scale_mode", "scale_percent", "margin_mm", "colour_set"],
            Kind::Unsupported { .. } => &["type_name"],
            _ => &[],
        }
    }
}

impl Output {
    pub fn new(name: &str, kind: Kind) -> Output {
        Output { enabled: true, name: name.into(), variant: None, source: None, kind, extra: Extra::new() }
    }
}

impl OutJob {
    pub fn new(name: &str) -> OutJob {
        OutJob { format: FORMAT.into(), name: name.into(), variant: None, stop_on_validation_errors: false, containers: vec![], extra: Extra::new() }
    }

    /// The .ccoutjob files in `dir`, sorted by name.
    pub fn files_in(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "ccoutjob")).collect();
        files.sort();
        files
    }

    /// Writes the default job as `<project>.ccoutjob` in `dir` (`<project>-1`, `-2`... if that name
    /// is taken) and returns its path.
    pub fn create_default_in(dir: &std::path::Path, project_name: &str) -> std::io::Result<std::path::PathBuf> {
        let stem: String = project_name.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
        let stem = if stem.is_empty() { "Outputs".to_string() } else { stem };
        let path = (0..).map(|n| dir.join(if n == 0 { format!("{stem}.ccoutjob") } else { format!("{stem}-{n}.ccoutjob") })).find(|p| !p.exists()).unwrap_or_default();
        std::fs::write(&path, Self::default_fab(project_name).to_text())?;
        Ok(path)
    }

    /// Fabrication (zipped Gerber, drill, job file, readme and fab drawing), assembly (a generic BOM, pick and
    /// place and assembly drawing) and documentation (the schematic PDF). Fab
    /// specific layouts come from templates (`project.add_template`).
    pub fn default_fab(project_name: &str) -> OutJob {
        let mut job = OutJob::new(project_name);
        job.containers.push(Container {
            name: "Fabrication".into(),
            folder: "Fab/{project}-{date}".into(),
            zip: true,
            outputs: vec![
                Output::new("Gerber", Kind::Gerber(GerberSettings::default())),
                Output::new("Drill", Kind::NcDrill(GerberSettings::default())),
                Output::new("Gerber Job", Kind::GerberJob(GerberSettings::default())),
                Output::new("Fab Notes", Kind::FabNotes(FabNotesSettings::default())),
                Output::new("Fab Drawing", Kind::FabDrawingPdf),
            ],
            extra: Extra::new(),
        });
        job.containers.push(Container {
            name: "Assembly".into(),
            folder: "Assembly/{project}-{date}".into(),
            zip: false,
            outputs: vec![
                Output::new("Bill of Materials", Kind::Bom(BomSettings::default())),
                Output::new("Pick and Place", Kind::PickAndPlace(PnpSettings::default())),
                Output::new("Assembly Drawing", Kind::AssemblyPdf),
            ],
            extra: Extra::new(),
        });
        job.containers.push(Container {
            name: "Documentation".into(),
            folder: "Documentation/{project}-{date}".into(),
            zip: false,
            outputs: vec![Output::new("Schematic", Kind::SchematicPdf(Some(SchematicPdfSettings::default())))],
            extra: Extra::new(),
        });
        job
    }

    /// Pretty JSON with a stable key order.
    pub fn to_text(&self) -> String {
        // Going through Value sorts keys (serde_json's map is a BTreeMap).
        let mut v = serde_json::to_value(self).unwrap_or(Value::Null);
        // Default PDF settings are left out, so existing records and templates stay as they were.
        let defaults = serde_json::to_value(SchematicPdfSettings::default()).unwrap_or(Value::Null);
        if let Some(containers) = v.get_mut("containers").and_then(Value::as_array_mut) {
            for output in containers.iter_mut().filter_map(|container| {
                container.get_mut("outputs").and_then(Value::as_array_mut)
            }).flatten() {
                if output["kind"] == "schematic_pdf"
                    && (output["settings"].is_null() || output["settings"] == defaults)
                    && let Some(output) = output.as_object_mut()
                {
                    output.remove("settings");
                }
            }
        }
        let mut s = serde_json::to_string_pretty(&v).unwrap_or_default();
        s.push('\n');
        s
    }

    /// The job in `path`, a .ccoutjob or an Altium .OutJob, with what the import left out.
    pub fn read(path: &std::path::Path) -> std::result::Result<(OutJob, Vec<String>), String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("could not read {}: {e} (check the path, or add one with project.add_template)", path.display()))?;
        if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("outjob")) {
            return Ok(import_altium(&text));
        }
        OutJob::parse(&text).map(|j| (j, vec![])).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn parse(text: &str) -> Result<OutJob> {
        let mut job: OutJob = serde_json::from_str(text)?;
        if job.format != FORMAT {
            return Err(Error::Format(job.format));
        }
        for output in job.containers.iter_mut().flat_map(|container| &mut container.outputs) {
            if let Kind::SchematicPdf(settings) = &mut output.kind {
                settings.get_or_insert_default();
            }
        }
        Ok(job)
    }
}
