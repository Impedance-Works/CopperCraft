//! The generators behind each output kind.

use crate::{BomFormat, BomSettings, NetlistSettings, PnpSettings, Result, Units};
use coppercraft_geom::{Point, to_mil, to_mm};
use coppercraft_model::pcb::{Board, Kind};
use crate::rows::{Finding, Line, Rows, listed};
use coppercraft_model::order::custom_order_number;
use coppercraft_model::{Param, Project, param};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

/// One CSV cell, in quotes when it needs them.
pub fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() }
}

fn csv_line(fields: &[String]) -> String {
    let mut s = fields.iter().map(|f| csv_field(f)).collect::<Vec<_>>().join(",");
    s.push('\n');
    s
}

use coppercraft_model::designator_key;

/// Text safe inside XML or HTML: `& < > "` escaped and control characters other than newline and tab dropped.
/// The one escape every XML/HTML writer here uses.
pub fn xml_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            c if c.is_control() && !matches!(c, '\n' | '\t') => {}
            c => o.push(c),
        }
    }
    o
}

/// A column as `Header=Source`: the header written to the file, and the field it is filled from
/// (`LCSC Part #=LCSC`). A plain name is both.
fn split_column(c: &str) -> (&str, &str) {
    c.split_once('=').map_or((c.trim(), c.trim()), |(h, f)| (h.trim(), f.trim()))
}

/// Altium writes `*` for a parameter nobody filled in; the BOM leaves it empty.
fn shown(v: &str) -> &str {
    if v.trim() == "*" { "" } else { v }
}

fn cell(l: &[&Line], column: &str) -> String {
    let first = l[0];
    let p = |name: &str| param(&first.params, name).map(shown).unwrap_or("").to_string();
    // Where the parts of a line differ, all their values, in designator order.
    let each = |of: &dyn Fn(&Line) -> String| {
        let mut all: Vec<String> = vec![];
        for x in l {
            let v = of(x);
            if !all.contains(&v) {
                all.push(v);
            }
        }
        if all.len() == 1 { all.remove(0) } else { all.iter().map(|v| if v.is_empty() { "-" } else { v }).collect::<Vec<_>>().join("; ") }
    };
    match column.to_ascii_lowercase().as_str() {
        "fitted" => if first.fitted { "Yes" } else { "No" }.to_string(),
        "designator" => l.iter().map(|x| x.designator.as_str()).collect::<Vec<_>>().join(", "),
        "value" | "comment" => each(&|x| value_or_comment(&x.params, column).to_string()),
        "footprint" | "package" => first.footprint.clone(),
        "mpn" | "mfg part #" | "manufacturer part number" | "part number" => p("MPN"),
        // How many to buy: none of a part left off.
        "quantity" | "qty" => l.iter().filter(|x| x.fitted).count().to_string(),
        "description" => if shown(&first.description).is_empty() { p("Description") } else { first.description.clone() },
        "manufacturer" => p("Manufacturer"),
        // The supplier and its part number; an LCSC number stands in when none is named.
        "supplier" | "supplier 1" => if p("Supplier").is_empty() && !(p("LCSC").is_empty() && p("LCSC Part #").is_empty()) { "LCSC".to_string() } else { p("Supplier") },
        "supplier pn" | "supplier part number" | "supplier part number 1" | "supplier part #" => {
            let own = p("Supplier PN");
            if !own.is_empty() { own } else if !p("LCSC").is_empty() { p("LCSC") } else { p("LCSC Part #") }
        }
        // The LCSC distributor part number, read from an `LCSC` (or `LCSC Part #`) parameter.
        "lcsc part #" | "lcsc part" | "lcsc" => if p("LCSC").is_empty() { p("LCSC Part #") } else { p("LCSC") },
        // A column of your own.
        _ => each(&|x| param(&x.params, column).map(shown).unwrap_or("").to_string()),
    }
}

/// A part's Value or its Comment, whichever `column` is; the other stands in for one that is empty.
fn value_or_comment<'a>(params: &'a [Param], column: &str) -> &'a str {
    let own = |n| param(params, n).filter(|v| !v.trim().is_empty() && v.trim() != "*");
    let (first, other) = if column.eq_ignore_ascii_case("comment") { ("Comment", "Value") } else { ("Value", "Comment") };
    own(first).or_else(|| own(other)).unwrap_or("")
}

pub(crate) fn bom(project: &Project, board: Option<&Board>, variant: Option<&str>, s: &BomSettings, warnings: &mut Vec<String>) -> Result<Vec<u8>> {
    let table = Rows::build(project, board, variant)?.bom(s, warnings);
    bom_file(project, variant, table, s.format)
}

/// A BOM table as the bytes of a file of that format.
pub fn bom_file(project: &Project, variant: Option<&str>, (columns, rows): Table, format: BomFormat) -> Result<Vec<u8>> {
    match format {
        BomFormat::Xlsx => crate::xlsx::workbook("Bill of Materials", &columns, &rows, &["Quantity", "Qty", "Item #", "Item"]),
        BomFormat::Pdf => Ok(crate::pdfs::bom(project, variant, &columns, &rows, &coppercraft_model::date::today())),
        _ => Ok(bom_text(columns, rows, format)),
    }
}

/// A table: its columns, then its rows.
pub type Table = (Vec<String>, Vec<Vec<String>>);

/// What a row of a [`Bill`] is of.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct BillLine {
    /// Its number in the whole bill, the lines left off counted too.
    pub number: usize,
    pub parts: Vec<String>,
    pub fitted: bool,
    /// The columns the variant changes, by their place in the row.
    pub changed: Vec<usize>,
}

/// The bill of materials as a table, with what each row is of and what the rows lack.
pub struct Bill {
    pub table: Table,
    /// One for each row.
    pub lines: Vec<BillLine>,
    /// What the buyer would miss: no part number, or more than one on a line.
    pub findings: Vec<Finding>,
}

impl Rows {
    /// The bill of materials: the settings' columns, then one row per line (grouped as `s.group_by`
    /// says, and never across order numbers, when `s.group`). What does not agree and what is
    /// missing, such as an MPN, goes to `warnings`.
    pub fn bom(&self, s: &BomSettings, warnings: &mut Vec<String>) -> Table {
        self.bill(s, warnings).table
    }

    /// [`Rows::bom`] with what each row is of.
    pub fn bill(&self, s: &BomSettings, warnings: &mut Vec<String>) -> Bill {
        self.say(true, warnings);
        bill_from_lines(self.lines.iter().collect(), s, warnings)
    }

    /// The pick and place table of `board`, the one these rows are of.
    pub fn pnp(&self, board: &Board, s: &PnpSettings, warnings: &mut Vec<String>) -> Table {
        self.say(false, warnings);
        let left: Vec<String> = self.lines.iter().filter(|l| l.fitted && l.index.is_some_and(|i| !board.components[i].in_pick_and_place())).map(|l| l.designator.clone()).collect();
        if !left.is_empty() {
            let w = format!("Left out of the pick and place file, as set in the part: {}", listed(&left, ", "));
            if !warnings.contains(&w) {
                warnings.push(w);
            }
        }
        pnp_table_from_lines(self, board, s)
    }
}

/// A BOM table as tab-separated text, an HTML table or CSV (the other formats are binary: use [`bom_file`]).
pub fn bom_text(columns: Vec<String>, rows: Vec<Vec<String>>, format: BomFormat) -> Vec<u8> {
    match format {
        BomFormat::Tsv => std::iter::once(columns).chain(rows).map(|r| r.iter().map(|f| f.replace(['\t', '\n', '\r'], " ")).collect::<Vec<_>>().join("\t") + "\n").collect::<String>().into_bytes(),
        BomFormat::Html => {
            let row = |cells: &[String], tag: &str| format!("<tr>{}</tr>\n", cells.iter().map(|c| format!("<{tag}>{}</{tag}>", xml_escape(c))).collect::<String>());
            let mut out = format!("<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"><title>Bill of Materials</title></head>\n<body>\n<table border=\"1\" cellspacing=\"0\" cellpadding=\"4\">\n{}", row(&columns, "th"));
            for r in &rows {
                out.push_str(&row(r, "td"));
            }
            out.push_str("</table>\n</body></html>\n");
            out.into_bytes()
        }
        _ => std::iter::once(columns).chain(rows).map(|r| csv_line(&r)).collect::<String>().into_bytes(),
    }
}

/// The BOM as an .xlsx workbook (the table `bom_table` builds).
pub fn bom_xlsx(project: &Project, board: &Board, variant: Option<&str>, s: &BomSettings, warnings: &mut Vec<String>) -> Result<Vec<u8>> {
    bom(project, Some(board), variant, &BomSettings { format: BomFormat::Xlsx, ..s.clone() }, warnings)
}

/// The bill of materials as a table: the settings' columns, then one row per line (grouped as
/// `s.group_by` says, and never across order numbers, when `s.group`). Problems such as missing
/// MPNs go to `warnings`.
pub fn bom_table(project: &Project, board: &Board, variant: Option<&str>, s: &BomSettings, warnings: &mut Vec<String>) -> Result<Table> {
    Ok(Rows::build(project, Some(board), variant)?.bom(s, warnings))
}

/// The parts of each line of the bill, in its order.
fn grouped<'a>(all: Vec<&'a Line>, s: &BomSettings) -> Vec<Vec<&'a Line>> {
    let mut groups: Vec<Vec<&Line>> = vec![];
    if s.group {
        let by = if s.group_by.is_empty() { BomSettings::default_group_by() } else { s.group_by.clone() };
        let mut index: BTreeMap<Vec<String>, usize> = BTreeMap::new();
        // A line is of one value, whatever the Comment that groups it says.
        let comment = by.iter().any(|c| split_column(c).1.eq_ignore_ascii_case("comment"));
        for &l in &all {
            let mut key: Vec<String> = by.iter().map(|c| cell(&[l], split_column(c).1)).collect();
            // One line is one orderable part, whatever it is grouped by: never merge different order numbers.
            // That includes the order numbers in columns of your own, when the BOM lists them.
            let own = s.columns.iter().map(|c| split_column(c).1).filter(|c| custom_order_number(c));
            key.extend(["LCSC", "Supplier PN"].into_iter().chain(own).map(|c| cell(&[l], c).trim().to_string()));
            if comment {
                key.push(cell(&[l], "Value"));
            }
            key.push(l.fitted.to_string());
            let i = *index.entry(key).or_insert_with(|| {
                groups.push(vec![]);
                groups.len() - 1
            });
            groups[i].push(l);
        }
        groups.sort_by_key(|g| designator_key(&g[0].designator));
    } else {
        groups = all.into_iter().map(|l| vec![l]).collect();
    }
    // Altium sorts by any column, ascending or descending: `sort` lists `Column [asc|desc]`, first the most significant.
    let keys: Vec<(String, bool)> = s.sort.iter().map(|k| match k.trim().rsplit_once(' ') {
        Some((c, d)) if d.eq_ignore_ascii_case("desc") => (split_column(c).1.to_string(), true),
        Some((c, d)) if d.eq_ignore_ascii_case("asc") => (split_column(c).1.to_string(), false),
        _ => (split_column(k).1.to_string(), false),
    }).collect();
    if !keys.is_empty() {
        groups.sort_by(|a, b| {
            for (c, desc) in &keys {
                let (x, y) = (cell(a, c), cell(b, c));
                let o = match (x.trim().parse::<f64>(), y.trim().parse::<f64>()) {
                    (Ok(p), Ok(q)) => p.total_cmp(&q),
                    _ if c.eq_ignore_ascii_case("designator") => designator_key(&a[0].designator).cmp(&designator_key(&b[0].designator)),
                    _ => x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase()),
                };
                if o.is_ne() {
                    return if *desc { o.reverse() } else { o };
                }
            }
            std::cmp::Ordering::Equal
        });
    }
    groups
}

/// The columns of the table: not-fitted parts are listed with a Fitted column so they cannot be
/// mistaken for the build.
fn listed_columns(s: &BomSettings) -> Vec<String> {
    let mut columns = s.columns.clone();
    if s.include_not_fitted && !columns.iter().any(|c| split_column(c).1.eq_ignore_ascii_case("fitted")) {
        columns.push("Fitted".into());
    }
    columns
}

/// The buyer's to put right: only a bill of materials says it.
pub(crate) const NO_SUPPLIER: &str = "No supplier part number";

/// Whether a line of these parts shows something else in `column` than the base design has.
fn varied(g: &[&Line], column: &str) -> bool {
    g.iter().any(|l| l.base.as_ref().is_some_and(|b| cell(&[l], column) != cell(&[b], column)))
}

fn bill_from_lines(mut all: Vec<&Line>, s: &BomSettings, warnings: &mut Vec<String>) -> Bill {
    all.retain(|l| l.in_bom);
    let columns = listed_columns(s);
    let has = |names: &[&str]| columns.iter().any(|c| names.iter().any(|n| split_column(c).1.eq_ignore_ascii_case(n)));
    let supplied = has(&["Supplier PN", "Supplier Part Number", "Supplier Part Number 1", "Supplier Part #"]);
    let lcsc = columns.iter().any(|c| split_column(c).1.to_ascii_lowercase().starts_with("lcsc"));
    let (mut lines, mut rows) = (vec![], vec![]);
    let (mut no_lcsc, mut no_value) = (vec![], vec![]);
    let (mut no_number, mut no_supplier, mut several, mut mixed) = (vec![], vec![], vec![], vec![]);
    for (i, g) in grouped(all, s).iter().enumerate() {
        let parts = || g.iter().map(|l| l.designator.clone());
        // A part that is not fitted has nothing to warn about.
        if g[0].fitted {
            if cell(g, "Value").trim().is_empty() {
                no_value.push(cell(g, "Designator"));
            }
            let mpn = |l: &Line| param(&l.params, "MPN").map(shown).unwrap_or("").to_string();
            let mpns: BTreeSet<String> = g.iter().map(|l| mpn(l)).filter(|m| !m.is_empty()).collect();
            let none: Vec<String> = g.iter().filter(|l| mpn(l).is_empty()).map(|l| l.designator.clone()).collect();
            if !none.is_empty() {
                warnings.push(format!("no MPN: {}", none.join(", ")));
                no_number.extend(none);
            }
            if mpns.len() > 1 {
                warnings.push(format!("{} share a value and footprint but have different MPNs", cell(g, "Designator")));
                several.extend(parts());
                mixed.push(format!("{}: {}", cell(g, "Designator"), mpns.into_iter().collect::<Vec<_>>().join(", ")));
            }
            if supplied {
                no_supplier.extend(g.iter().filter(|l| cell(&[l], "Supplier PN").trim().is_empty()).map(|l| l.designator.clone()));
            }
            if lcsc && cell(g, "LCSC").is_empty() {
                no_lcsc.push(cell(g, "Designator"));
            }
        } else if !s.include_not_fitted {
            continue;
        }
        let n = rows.len() + 1;
        rows.push(columns.iter().map(|c| match split_column(c).1.to_ascii_lowercase().as_str() {
            "item #" | "item" | "line #" | "line#" | "#" => n.to_string(),
            f => cell(g, f),
        }).collect());
        let changed = (0..columns.len()).filter(|c| varied(g, split_column(&columns[*c]).1)).collect();
        lines.push(BillLine { number: i + 1, parts: parts().collect(), fitted: g[0].fitted, changed });
    }
    if !no_lcsc.is_empty() {
        warnings.push(format!(
            "no LCSC part for {}: JLC will query or skip these lines (set an LCSC parameter to the number checked on jlcpcb.com/parts for the part's MPN)",
            no_lcsc.join("; ")
        ));
    }
    if !no_value.is_empty() {
        warnings.push(format!(
            "no Comment for {}: the BOM line has no value, so the assembler cannot check the part (set a Value parameter, such as 10k or the part name)",
            no_value.join("; ")
        ));
    }
    let finding = |kind, severity: &'static str, title: &str, parts: Vec<String>, details, fix: &str| (!parts.is_empty()).then(|| Finding { kind, severity, title: title.into(), parts, details, fix: fix.into() });
    let no_supplier = finding("no_supplier_number", "warning", NO_SUPPLIER, no_supplier, vec![], "Set Supplier PN, or LCSC, on the schematic part (sch.set_param), or in the variant that changes it (project.variant.set_param)");
    warnings.extend(no_supplier.iter().map(Finding::text));
    let findings = [
        finding("no_part_number", crate::missing_mpn_level(), "No part number, so the buyer has to choose the part", no_number, vec![], "Set MPN on the schematic part (sch.set_param), or in the variant that changes it (project.variant.set_param)"),
        no_supplier,
        finding("several_part_numbers", "warning", "One line has two part numbers or more", several, mixed, "Give the parts of the line the same MPN, or add MPN to the columns the lines are grouped by (`group_by`)"),
    ].into_iter().flatten().collect();
    Bill { table: (columns.iter().map(|c| split_column(c).0.to_string()).collect(), rows), lines, findings }
}

/// The header block above Altium's pick and place table.
pub(crate) fn pnp_header(project: &Project, revision: &str, variant: Option<&str>, date: &str, time: &str, units: Units) -> String {
    let unit = match units {
        Units::Mm => "mm",
        Units::Mil => "mil",
    };
    let mut out = String::new();
    let _ = writeln!(out, "\"CopperCraft Pick and Place Locations\"\n\"{}\"\n\"{}\"\n\"File Design Information:\"\n", project.name, "=".repeat(121));
    let _ = writeln!(out, "\"Date:       {date}\"\n\"Time:       {time}\"\n\"Revision:   {revision}\"");
    let _ = writeln!(out, "\"Variant:    {}\"\n\"Units used: {unit}\"\n", variant.filter(|v| !v.is_empty()).unwrap_or("No variations"));
    out
}

pub(crate) fn pnp(project: &Project, board: &Board, variant: Option<&str>, s: &PnpSettings, warnings: &mut Vec<String>) -> Result<String> {
    let (columns, rows) = pnp_table(project, board, variant, s, warnings)?;
    if !s.is_altium() {
        return Ok(std::iter::once(columns).chain(rows).map(|r| csv_line(&r)).collect());
    }
    // Altium's Pick Place file: a header block, then every field in quotes.
    let (date, time) = crate::run::now_parts();
    let mut out = pnp_header(project, &crate::run::revision(project), variant, &date, &time, s.units);
    for r in std::iter::once(columns).chain(rows) {
        out.push_str(&r.iter().map(|f| format!("\"{}\"", f.replace('"', "\"\""))).collect::<Vec<_>>().join(","));
        out.push('\n');
    }
    Ok(out)
}

/// Where Altium says a part is (its Center-X, Center-Y): the middle of the box around its pads'
/// centres, square to the board. A part without pads is at its reference point.
fn pads_centre(c: &coppercraft_model::pcb::Component) -> Point {
    let at = || c.footprint.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some(c.placement.apply(p.at)) } else { None });
    let middle = |f: fn(Point) -> i64| Some((at().map(f).min()? + at().map(f).max()?) / 2);
    middle(|p| p.x).zip(middle(|p| p.y)).map_or(c.placement.at, |(x, y)| Point { x, y })
}

/// The pick-and-place (centroid) table: designator, value, package, centre X/Y in `s.units`,
/// (the middle of its pads, [`pads_centre`]), rotation and side, one row per fitted component.
pub fn pnp_table(project: &Project, board: &Board, variant: Option<&str>, s: &PnpSettings, warnings: &mut Vec<String>) -> Result<Table> {
    Ok(Rows::build(project, Some(board), variant)?.pnp(board, s, warnings))
}

fn pnp_table_from_lines(all: &Rows, board: &Board, s: &PnpSettings) -> Table {
    let unit = |c| match s.units {
        Units::Mm => to_mm(c),
        Units::Mil => to_mil(c),
    };
    let columns = if s.columns.is_empty() { PnpSettings::generic_columns() } else { s.columns.clone() };
    let altium = s.is_altium();
    let suffix = if altium { if s.units == Units::Mm { "mm" } else { "mil" } } else { "" };
    let origin = board.options.as_ref().map(|o| o.origin).filter(|_| !s.absolute).unwrap_or_default();
    let mut rows = vec![];
    for l in all.lines.iter().filter(|l| l.fitted && l.in_pos_files) {
        let Some(index) = l.index else { continue };
        let c = &board.components[index];
        if !c.in_pick_and_place() {
            continue;
        }
        let rot = if s.jlcpcb { crate::jlc::cpl_rotation(c) } else { c.placement.rotation.rem_euclid(360.0) };
        let rot = if rot.abs() < 1e-9 { 0.0 } else { rot };
        let at = if s.jlcpcb { crate::jlc::centroid(c) } else { pads_centre(c) };
        // From the board's user origin, as the Gerbers and drill files are, so the files line up.
        let at = Point { x: at.x - origin.x, y: at.y - origin.y };
        let p = |name: &str| param(&l.params, name).unwrap_or("").to_string();
        rows.push(columns.iter().map(|col| match split_column(col).1.to_ascii_lowercase().as_str() {
            "designator" | "ref" | "refdes" => l.designator.clone(),
            "value" | "val" => value_or_comment(&l.params, "Value").to_string(),
            "comment" => value_or_comment(&l.params, "Comment").to_string(),
            "footprint" | "package" => l.footprint.clone(),
            "x" | "mid x" | "posx" | "center-x(mm)" | "center-x(mil)" => format!("{:.4}{suffix}", unit(at.x)),
            "y" | "mid y" | "posy" | "center-y(mm)" | "center-y(mil)" => format!("{:.4}{suffix}", unit(at.y)),
            "rotation" | "rot" if altium => format!("{}", (rot * 1000.0).round() / 1000.0),
            "rotation" | "rot" => format!("{rot:.2}"),
            "layer" if altium => if c.bottom() { "BottomLayer" } else { "TopLayer" }.to_string(),
            "description" if altium => if l.description.is_empty() { p("Description") } else { l.description.clone() },
            "side" | "layer" => if c.bottom() { "Bottom" } else { "Top" }.to_string(),
            _ => p(split_column(col).1),
        }).collect());
    }
    let head = columns.iter().map(|c| { let h = split_column(c).0; if altium && s.units == Units::Mil { h.replace("(mm)", "(mil)") } else { h.to_string() } }).collect();
    (head, rows)
}

/// What a netlist says about each part: designator, footprint, value.
fn netlist_parts(project: &Project) -> Vec<(String, String, String)> {
    let mut seen = BTreeSet::new();
    let mut parts: Vec<(String, String, String)> = vec![];
    for (_, k) in coppercraft_connect::channels::expand(project).project.sch_components() {
        if !seen.insert(k.designator.clone()) {
            continue;
        }
        let value = param(&k.params, "Value").or_else(|| param(&k.params, "Comment")).map_or_else(|| k.lib_ref.clone(), str::to_string);
        parts.push((k.designator.clone(), k.footprints.first().cloned().unwrap_or_default(), value));
    }
    parts.sort_by_key(|p| designator_key(&p.0));
    parts
}

/// The names of the parts that have a dot (R1.2, a channel of a repeated sheet) for the formats
/// where the dot ends the designator: R1_2, or with more underscores when another part has that.
fn undotted(parts: &[(String, String, String)]) -> BTreeMap<String, String> {
    let mut taken: BTreeSet<String> = parts.iter().map(|p| p.0.clone()).collect();
    let mut out = BTreeMap::new();
    for (d, _, _) in parts.iter().filter(|p| p.0.contains('.')) {
        let mut name = d.replace('.', "_");
        while !taken.insert(name.clone()) {
            name.push('_');
        }
        out.insert(d.clone(), name);
    }
    out
}

pub(crate) fn netlist(project: &Project, s: &NetlistSettings, warnings: &mut Vec<String>) -> String {
    use crate::NetlistFormat;
    let nl = coppercraft_connect::netlist(project);
    warnings.extend(nl.warnings.iter().cloned());
    let parts = netlist_parts(project);
    let plain = if matches!(s.format, NetlistFormat::Pads | NetlistFormat::Telesis) { undotted(&parts) } else { BTreeMap::new() };
    let name = |d: &str| plain.get(d).cloned().unwrap_or_else(|| d.to_string());
    if !plain.is_empty() {
        let list = plain.iter().map(|(d, n)| format!("{d} is {n}")).collect::<Vec<_>>().join(", ");
        warnings.push(format!("this netlist format ends a designator at the dot, so parts of repeated sheets have other names in it than on the board: {list}"));
    }
    // Nets with at least one pin, in name order.
    let nets: Vec<&coppercraft_connect::Net> = nl.nets.iter().filter(|n| !n.pins.is_empty()).collect();
    let mut out = String::new();
    match s.format {
        NetlistFormat::Text => {
            for n in &nl.nets {
                let _ = writeln!(out, "{}", n.name);
                for p in &n.pins {
                    let _ = writeln!(out, "  {}-{}", p.designator, p.pin);
                }
            }
        }
        NetlistFormat::Protel2 => {
            for (d, fp, v) in &parts {
                let _ = write!(out, "[\n{d}\n{fp}\n{v}\n\n\n\n]\n");
            }
            for n in &nets {
                let _ = writeln!(out, "(\n{}", n.name);
                for p in &n.pins {
                    let _ = writeln!(out, "{}-{}", p.designator, p.pin);
                }
                out.push_str(")\n");
            }
        }
        NetlistFormat::Pads => {
            out.push_str("*PADS-PCB*\n*PART*\n");
            for (d, fp, _) in &parts {
                let _ = writeln!(out, "{} {}", name(d), if fp.is_empty() { "NONE" } else { fp });
            }
            out.push_str("\n*NET*\n");
            for n in &nets {
                let _ = write!(out, "*SIGNAL* {}", n.name.replace(' ', "_"));
                for (i, p) in n.pins.iter().enumerate() {
                    out.push_str(if i % 6 == 0 { "\n" } else { " " });
                    let _ = write!(out, "{}.{}", name(&p.designator), p.pin);
                }
                out.push('\n');
            }
            out.push_str("\n*END*\n");
        }
        NetlistFormat::Telesis => {
            out.push_str("$PACKAGES\n");
            for (d, fp, v) in &parts {
                let _ = writeln!(out, "'{}' ! '{}' ; {}", if fp.is_empty() { "NONE" } else { fp }, v.replace('\'', ""), name(d));
            }
            out.push_str("$NETS\n");
            for n in &nets {
                let _ = write!(out, "'{}' ; ", n.name);
                for (i, p) in n.pins.iter().enumerate() {
                    let _ = write!(out, "{}{}.{}", if i == 0 { "" } else { ", " }, name(&p.designator), p.pin);
                }
                out.push('\n');
            }
            out.push_str("$END\n");
        }
        NetlistFormat::KiCad => {
            let q = |t: &str| format!("\"{}\"", t.replace('\\', "\\\\").replace('"', "\\\""));
            let _ = writeln!(out, "(export (version D)\n  (design (source {}) (tool \"CopperCraft\"))\n  (components", q(&project.name));
            for (d, fp, v) in &parts {
                let _ = writeln!(out, "    (comp (ref {}) (value {}) (footprint {}))", q(d), q(v), q(fp));
            }
            out.push_str("  )\n  (nets\n");
            for (i, n) in nets.iter().enumerate() {
                let _ = write!(out, "    (net (code {}) (name {})", i + 1, q(&n.name));
                for p in &n.pins {
                    let _ = write!(out, "\n      (node (ref {}) (pin {}))", q(&p.designator), q(&p.pin));
                }
                out.push_str(")\n");
            }
            out.push_str("  )\n)\n");
        }
    }
    out
}

#[cfg(test)]
mod order_number_tests {
    use super::*;

    fn part(designator: &str, number: Option<(&str, &str)>) -> Line {
        let mut params = vec![Param { name: "Value".into(), value: "100n".into() }, Param { name: "MPN".into(), value: "X".into() }];
        params.extend(number.map(|(name, value)| Param { name: name.into(), value: value.into() }));
        Line { designator: designator.into(), params, footprint: "C_0603".into(), description: String::new(), fitted: true, in_bom: true, in_pos_files: true, index: Some(0), base: None }
    }

    fn designators(a: Option<(&str, &str)>, b: Option<(&str, &str)>) -> Vec<String> {
        let s = BomSettings { columns: vec!["Designator".into()], group_by: vec!["Comment".into()], group: true, ..Default::default() };
        bill_from_lines(vec![&part("C1", a), &part("C2", b)], &s, &mut vec![]).table.1.into_iter().map(|mut r| r.remove(0)).collect()
    }

    #[test]
    fn different_order_numbers_never_share_a_bom_line() {
        for name in ["LCSC", "LCSC Part #", "Supplier PN"] {
            assert_eq!(designators(Some((name, "C14663")), Some((name, "C1591"))), ["C1", "C2"], "{name}");
            assert_eq!(designators(Some((name, "C14663")), Some((name, "C14663"))), ["C1, C2"], "{name}");
            assert_eq!(designators(Some((name, "C14663")), None), ["C1", "C2"], "{name}");
        }
        assert_eq!(designators(Some(("LCSC", "C14663")), Some(("LCSC Part #", "C14663"))), ["C1, C2"]);
    }

    #[test]
    fn an_order_number_in_your_own_column_splits_lines_only_when_listed() {
        let bom = |columns: &[&str], a: Option<(&str, &str)>, b: Option<(&str, &str)>| {
            let s = BomSettings { columns: columns.iter().map(|c| c.to_string()).collect(), group_by: vec!["Comment".into()], group: true, ..Default::default() };
            bill_from_lines(vec![&part("C1", a), &part("C2", b)], &s, &mut vec![]).table.1
        };
        for name in ["Digikey PN", "DigikeyPN", "Mouser P/N", "Vendor Part Number", "RS Part #", "Farnell SKU", "Farnell order code", "Order Number", "StockCode"] {
            assert_eq!(bom(&["Designator", name], Some((name, "A")), Some((name, "B"))), [["C1", "A"], ["C2", "B"]], "{name}");
            assert_eq!(bom(&["Designator", name], Some((name, "A")), None), [["C1", "A"], ["C2", ""]], "{name}");
            assert_eq!(bom(&["Designator", name], Some((name, "A")), Some((name, "A"))), [["C1, C2", "A"]], "{name}");
            assert_eq!(bom(&["Designator"], Some((name, "A")), Some((name, "B"))), [["C1, C2"]], "{name}");
        }
        assert_eq!(bom(&["Designator", "Buy=Digikey PN"], Some(("Digikey PN", "A")), Some(("Digikey PN", "B"))).len(), 2);
    }

    #[test]
    fn a_column_of_your_own_lists_every_value_on_its_line() {
        let row = |a: Option<&str>, b: Option<&str>| {
            let s = BomSettings { columns: vec!["Designator".into(), "Note".into()], group_by: vec!["Comment".into()], group: true, ..Default::default() };
            let parts = vec![part("C1", a.map(|v| ("Note", v))), part("C2", b.map(|v| ("Note", v)))];
            bill_from_lines(parts.iter().collect(), &s, &mut vec![]).table.1.remove(0).remove(1)
        };
        assert_eq!(row(Some("X7R"), Some("C0G")), "X7R; C0G");
        assert_eq!(row(None, Some("C0G")), "-; C0G");
        assert_eq!(row(Some("X7R"), Some("X7R")), "X7R");
        assert_eq!(row(None, None), "");
    }

    #[test]
    fn pick_and_place_keeps_each_parts_own_position_when_designators_repeat() {
        let at = |x| coppercraft_model::pcb::Component {
            id: coppercraft_model::Id(1), origin: None, designator: "R1".into(),
            placement: coppercraft_geom::BoardPlacement::from_xf(coppercraft_geom::Placement { at: coppercraft_geom::pt(x, 0), rotation: 0.0, mirror: false }),
            footprint: Default::default(), params: vec![], unique_id: String::new(), locked: false, part: String::new(),
        };
        let board = Board { components: vec![at(1_000_000).into(), at(2_000_000).into()], ..Default::default() };
        let s = PnpSettings { columns: vec!["X".into()], ..Default::default() };
        assert_eq!(pnp_table(&Project::default(), &board, None, &s, &mut vec![]).unwrap().1, [["1.0000"], ["2.0000"]]);
    }

    #[test]
    fn a_part_set_to_no_pick_and_place_is_left_out_with_a_warning() {
        let at = |id, designator: &str, x, params: Vec<Param>| coppercraft_model::pcb::Component {
            id: coppercraft_model::Id(id), origin: None, designator: designator.into(),
            placement: coppercraft_geom::BoardPlacement::from_xf(coppercraft_geom::Placement { at: coppercraft_geom::pt(x, 0), rotation: 0.0, mirror: false }),
            footprint: Default::default(), params, unique_id: String::new(), locked: false, part: String::new(),
        };
        let mut fid = at(1, "FID1", 1_000_000, vec![]);
        fid.params.push(Param { name: coppercraft_model::pcb::PICK_AND_PLACE.into(), value: " no ".into() });
        let board = Board { components: vec![fid.into(), at(2, "R1", 2_000_000, vec![Param { name: "Value".into(), value: "10k".into() }]).into()], ..Default::default() };
        let project = Project::default();
        let pnp = PnpSettings { columns: vec!["Designator".into(), "X".into()], ..Default::default() };
        let mut warnings = vec![];
        let (_, rows) = pnp_table(&project, &board, None, &pnp, &mut warnings).unwrap();
        assert_eq!(rows, [["R1", "2.0000"]]);
        assert!(warnings.iter().any(|w| w == "Left out of the pick and place file, as set in the part: FID1"), "{warnings:?}");
        let bom = BomSettings { columns: vec!["Designator".into()], group: false, ..Default::default() };
        let (_, rows) = bom_table(&project, &board, None, &bom, &mut vec![]).unwrap();
        assert_eq!(rows, [["FID1"], ["R1"]]);
    }

    /// A connector whose footprint origin is pin 1, turned 30 degrees: Altium's Center-X/Y is the
    /// middle of the box, square to the board, around the pad centres. Pad sizes play no part.
    #[test]
    fn a_parts_centre_is_the_middle_of_its_pads_as_altium_writes_it() {
        use coppercraft_geom::{BoardPlacement, Placement, pt};
        use coppercraft_model::{Id, pcb};
        let pad = |x, y, w| pcb::Item { id: Id(9), origin: None, net: None, kind: pcb::Kind::Pad(pcb::Pad { name: "1".into(), at: pt(x, y), angle: 0.0, layer: pcb::Layer::Copper(0), shape: pcb::PadShape::Rect, size: pt(w, 1_000_000), bottom: None, mid: None, expansion: Default::default(), hole: None, net: None }) };
        let part = |mirror, items| pcb::Component {
            id: Id(1), origin: None, designator: "J1".into(),
            placement: BoardPlacement::from_xf(Placement { at: pt(10_000_000, 20_000_000), rotation: 30.0, mirror }),
            footprint: pcb::Footprint { items, ..Default::default() }, params: vec![], unique_id: String::new(), locked: false, part: String::new(),
        };
        let pads = || vec![pad(0, 0, 1_000_000), pad(4_000_000, 0, 5_000_000), pad(4_000_000, 2_000_000, 1_000_000)];
        let xy = |c: pcb::Component| {
            let board = Board { components: vec![c.into()], ..Default::default() };
            let s = PnpSettings { columns: vec!["Mid X".into(), "Mid Y".into()], ..Default::default() };
            pnp_table(&Project::default(), &board, None, &s, &mut vec![]).unwrap().1.remove(0)
        };
        // Turned: (0, 0), (3.4641, 2), (2.4641, 3.7321).
        assert_eq!(xy(part(false, pads())), ["11.7321", "21.8660"]);
        // On the bottom: (0, 0), (-3.4641, -2), (-4.4641, -0.2679).
        assert_eq!(xy(part(true, pads())), ["7.7679", "19.0000"]);
        assert_eq!(xy(part(false, vec![])), ["10.0000", "20.0000"], "no pads: the reference point");
    }
}
