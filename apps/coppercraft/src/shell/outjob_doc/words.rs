//! What the Output Job editor says: categories, output names and icons, the readiness strip and run results.

use super::*;

/// The editor's grouping of an output, as Altium's OutJob editor: what the output is for.
pub(in crate::shell) fn category(kind: &Kind) -> &'static str {
    kind.category()
}

pub(super) const CATEGORIES: [&str; 6] = ["Fabrication", "Assembly", "Documentation", "Report", "Validation", "Export"];

/// The outputs "Add New ... Output" offers in a category, as Altium's menu: the name, and the kind
/// id `outjob.output.add` takes, or None for one not built yet (shown with a Soon badge, or not at all in a release).
pub(super) fn add_choices(category: &str) -> impl Iterator<Item = &'static (&'static str, Option<&'static str>)> {
    let all: &[(&str, Option<&str>)] = match category {
        "Fabrication" => &[("Gerber Files", Some("gerber")), ("NC Drill Files", Some("nc_drill")), ("Gerber X2 Job File", Some("gerber_job")), ("Fabrication Notes", Some("fab_notes")), ("Fabrication Drawing", Some("fab_drawing_pdf")), ("IPC-2581 File", Some("ipc2581")), ("ODB++ Files", None)],
        "Assembly" => &[("Pick and Place Files", Some("pick_and_place")), ("Assembly Drawing", Some("assembly_pdf"))],
        "Documentation" => &[("Schematic Prints", Some("schematic_pdf")), ("PCB Prints", None), ("3D PDF", None)],
        "Report" => &[("Bill of Materials", Some("bom")), ("Netlist", Some("netlist")), ("Net Length Report", None)],
        "Validation" => &[("Design Rules Check", Some("drc_report")), ("Electrical Rules Check", Some("erc_report")), ("Design Check", Some("design_check"))],
        "Export" => &[("STEP 3D Model", Some("step")), ("Parasolid", None), ("Simulation Netlist", None)],
        _ => &[],
    };
    all.iter().filter(|c| c.1.is_some() || crate::shell::soon::shown())
}

/// What an output is, in words (the raw id stays in its tooltip).
pub(super) fn kind_title(kind: &Kind) -> String {
    match kind {
        Kind::Gerber(_) => "Gerber files".into(),
        Kind::NcDrill(_) => "NC drill files".into(),
        Kind::GerberJob(_) => "Gerber X2 job file".into(),
        Kind::FabNotes(_) => "Fabrication notes".into(),
        Kind::FabDrawingPdf => "Fabrication drawing (PDF)".into(),
        Kind::Ipc2581 => "IPC-2581 file".into(),
        Kind::OdbPlusPlus => "ODB++ files".into(),
        Kind::PickAndPlace(_) => "Pick and place file".into(),
        Kind::AssemblyPdf => "Assembly drawing (PDF)".into(),
        Kind::SchematicPdf(_) => "Schematic prints (PDF)".into(),
        Kind::Step => "3D model (STEP)".into(),
        Kind::Bom(_) => "Bill of materials".into(),
        Kind::Netlist(_) => "Netlist".into(),
        Kind::DrcReport => "Design rule check report (HTML)".into(),
        Kind::ErcReport => "Electrical rule check report (HTML)".into(),
        Kind::DesignCheck => "Design check report (HTML)".into(),
        Kind::Unsupported { type_name } => format!("{type_name} (CopperCraft cannot make this yet)"),
    }
}

/// The painted icon of an output.
pub(super) fn kind_icon(kind: &Kind) -> &'static str {
    match kind {
        Kind::Gerber(_) | Kind::Ipc2581 | Kind::OdbPlusPlus => "board",
        Kind::NcDrill(_) => "via",
        Kind::GerberJob(_) => "job",
        Kind::FabNotes(_) => "notes",
        Kind::FabDrawingPdf => "dimension",
        Kind::PickAndPlace(_) => "part",
        Kind::AssemblyPdf => "drawing",
        Kind::SchematicPdf(_) => "sheet",
        Kind::Step => "polygon",
        Kind::Bom(_) => "table",
        Kind::Netlist(_) => "net",
        Kind::DrcReport => "route",
        Kind::ErcReport => "wire",
        Kind::DesignCheck => "job",
        Kind::Unsupported { .. } => "select",
    }
}

/// The painted icon of a written file, by its extension.
pub(super) fn file_icon(p: &Path) -> &'static str {
    match p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).as_deref() {
        Some("zip") => "board",
        Some("pdf") => "drawing",
        Some("csv" | "xlsx" | "tsv") => "table",
        Some("drl" | "txt") if p.to_string_lossy().contains("drill") => "via",
        Some("step" | "stp") => "polygon",
        Some("xml" | "cvg") => "board",
        Some("html" | "htm") => "job",
        _ => "text",
    }
}

pub(super) fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// "J1, R3 and 2 more", for the first of `count` names.
fn names(list: &[String], count: usize) -> String {
    let shown: Vec<&str> = list.iter().take(4).map(String::as_str).collect();
    let more = count.saturating_sub(4);
    if more > 0 { format!("{} and {more} more", shown.join(", ")) } else { shown.join(", ") }
}

/// The readiness strip from `design.check`'s result; `lcsc` lists the parts without an LCSC number
/// when the job is for JLCPCB.
pub(super) fn readiness(check: &Value, lcsc: Option<&[String]>) -> Vec<Ready> {
    let by = |n: &str| check["checks"].as_array().into_iter().flatten().find(|c| c["name"] == n).cloned().unwrap_or(Value::Null);
    let count = |c: &Value| c["count"].as_u64().unwrap_or(0) as usize;
    let mut out = vec![];
    let drc = by("drc");
    out.push(Ready { label: if count(&drc) == 0 { "DRC clean".into() } else { plural(count(&drc), "DRC violation", "DRC violations") }, ok: count(&drc) == 0, go: Go::Drc });
    let erc = by("erc");
    out.push(Ready { label: if count(&erc) == 0 { "ERC clean".into() } else { plural(count(&erc), "ERC error", "ERC errors") }, ok: count(&erc) == 0, go: Go::Erc });
    let un = by("unrouted");
    out.push(Ready { label: if count(&un) == 0 { "All nets routed".into() } else { format!("{} unrouted", plural(count(&un), "connection", "connections")) }, ok: count(&un) == 0, go: Go::Drc });
    let mpn = by("mpn");
    let missing = count(&mpn);
    let mpn: Vec<String> = mpn["details"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
    out.push(Ready { label: if missing == 0 { "Every part has an MPN".into() } else { format!("{} without an MPN: {}", plural(missing, "part", "parts"), names(&mpn, missing)) }, ok: missing == 0, go: Go::Check });
    if let Some(l) = lcsc {
        out.push(Ready { label: if l.is_empty() { "Every part has an LCSC number".into() } else { format!("{} without an LCSC number: {}", plural(l.len(), "part", "parts"), names(l, l.len())) }, ok: l.is_empty(), go: Go::Check });
    }
    out
}

/// The files a run wrote (a zip once, with its file count) and its warnings, from `outjob.run`'s result.
pub(super) fn written(v: &Value) -> (Vec<(PathBuf, usize)>, Vec<String>) {
    let mut files: Vec<(PathBuf, usize)> = vec![];
    for o in v["outputs"].as_array().into_iter().flatten() {
        let path = PathBuf::from(o["path"].as_str().unwrap_or(""));
        let inside: Vec<&str> = o["files"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        if path.extension().is_some_and(|e| e == "zip") {
            match files.iter_mut().find(|f| f.0 == path) {
                Some(f) => f.1 += inside.len(),
                None => files.push((path, inside.len())),
            }
        } else {
            for f in inside {
                let p = path.join(f);
                if !files.iter().any(|x| x.0 == p) {
                    files.push((p, 0));
                }
            }
        }
    }
    let mut warnings: Vec<String> = vec![];
    for w in v["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if !warnings.iter().any(|x| x == w) {
            warnings.push(w.to_string());
        }
    }
    (files, warnings)
}

/// A file name template with the job's names filled in, as the run fills them.
fn expand(t: &str, project: &str, board: &str, variant: &str) -> String {
    let clean = |s: &str| -> String { s.chars().map(|c| if c.is_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect() };
    t.replace("{project}", &clean(project)).replace("{board}", &clean(board)).replace("{variant}", &clean(variant)).replace("{date}", &coppercraft_outjob::today())
}

/// Where a container's files go, in plain words: "Project Outputs/Fab/LED-2026-12-20.zip".
pub(super) fn destination(c: &Container, outputs: &str, project: &str, board: &str, variant: &str) -> String {
    format!("{outputs}/{}{}", expand(&c.folder, project, board, variant), if c.zip { ".zip" } else { "/" })
}

/// A setting's name in words: "mask_expansion_mm" is "Mask expansion (mm)".
pub(super) fn setting_label(key: &str) -> String {
    let named = match key {
        "include_hover_notes" => "Include component parameters and net information (hover notes)",
        "include_bookmarks" => "Include bookmarks (sheets, parts and nets)",
        "stem" => "File name stem",
        "file" => "File name",
        "layers" => "Layers",
        "exclude" => "Leave out layers",
        "mechanical" => "Mechanical layers",
        "jlcpcb" => "JLCPCB layout",
        "group" => "Group identical parts",
        "group_by" => "Group by",
        "include_not_fitted" => "List parts not fitted",
        "sort" => "Sort by (Column, Column desc)",
        "units" => "Units",
        "format" => "Format",
        "columns" => "Columns",
        _ => "",
    };
    if !named.is_empty() {
        return named.into();
    }
    let (base, unit) = key.strip_suffix("_mm").map_or((key, ""), |b| (b, " (mm)"));
    let mut s = base.replace('_', " ");
    if let Some(f) = s.get(..1) {
        s = f.to_uppercase() + &s[1..];
    }
    s + unit
}
