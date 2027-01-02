//! The rows of a bill of materials with everything found wrong with it: what the schematic, the
//! board and the variant do not agree on, and what only the library knows of a part number or an
//! alternate part.

use super::sch_audit::order_value;
use crate::{Error, Result, Session};
use coppercraft_connect::channels;
use coppercraft_connect::variants::Index;
use coppercraft_model::pcb::Board;
use coppercraft_model::{Param, Project, Variant, param};
use coppercraft_outjob::{Finding, Line, Parts, Rows};
use coppercraft_parts::{Library, mpn};
use std::collections::{BTreeMap, HashMap};

/// The variant parameter that says which alternate's other footprint was checked to fit.
pub(super) const CONFIRMED: &str = "_FootprintConfirmed";

const PROBLEM: &str = "- ";

/// The problems in the refusal of a file that `export_anyway: true` would write all the same.
pub fn export_problems(refusal: &str) -> Vec<&str> {
    if refusal.contains("export_anyway") { refusal.lines().filter_map(|l| l.strip_prefix(PROBLEM)).collect() } else { vec![] }
}

/// [`Rows::build`] with the library's findings too, errors first.
pub(super) fn rows(s: &Session, project: &Project, board: Option<&Board>, variant: Option<&str>) -> Result<Rows> {
    let mut rows = Rows::build(project, board, variant).map_err(|e| Error::Refused(e.to_string()))?;
    let more = library_findings(s, project, board, &rows);
    rows.findings.extend(more);
    rows.findings.sort_by_key(|f| !f.is_error());
    Ok(rows)
}

/// The findings a file made from these rows is stopped or warned by.
pub(super) fn findings(s: &Session, project: &Project, board: Option<&Board>, variant: Option<&str>) -> Result<Vec<Finding>> {
    Ok(rows(s, project, board, variant)?.findings)
}

/// Add what the library finds wrong to the `warnings` of a file that says the rest itself.
pub(super) fn warn(s: &Session, project: &Project, board: usize, variant: Option<&str>, warnings: &mut Vec<String>) -> Result<()> {
    for w in findings(s, project, project.boards.get(board).map(|b| &**b), variant)?.iter().map(Finding::text) {
        if !warnings.contains(&w) {
            warnings.push(w);
        }
    }
    Ok(())
}

/// Refuse to write a file whose bill has errors, unless it is wanted `anyway`.
pub(super) fn stop(findings: &[Finding], anyway: bool) -> Result<()> {
    stop_both(&[], findings, anyway)
}

/// Refuse to write copper or holes of a board with what its import could not hold (`not_held`), unless
/// it is wanted `anyway`. One from an import too old to know has none, and is only warned of.
pub(super) fn stop_copper(not_held: &[String], anyway: bool) -> Result<()> {
    stop_both(not_held, &[], anyway)
}

/// [`stop_copper`] and [`stop`] in one refusal. Each error is a line that starts with [`PROBLEM`],
/// which the app's list of them is read from.
pub(super) fn stop_both(not_held: &[String], findings: &[Finding], anyway: bool) -> Result<()> {
    let bill = findings.iter().filter(|f| f.is_error()).map(Finding::text);
    let errors: Vec<String> = not_held.iter().cloned().chain(bill).map(|e| format!("{PROBLEM}{e}")).collect();
    if anyway || errors.is_empty() {
        return Ok(());
    }
    let instead = if not_held.is_empty() { "" } else { "Make the files with copper or holes in Altium or KiCad, from the original project. " };
    Err(Error::Refused(format!("nothing was written, because it would build the wrong board:\n{}\n{instead}Or give `export_anyway: true` to write it as it is", errors.join("\n"))))
}

fn library_findings(s: &Session, project: &Project, board: Option<&Board>, rows: &Rows) -> Vec<Finding> {
    let finding = |kind, title: &str, found: Vec<(String, String)>, fix: &str| {
        let (parts, details): (Vec<_>, Vec<_>) = found.into_iter().unzip();
        (!parts.is_empty()).then(|| Finding { kind, severity: "error", title: title.into(), parts, details, fix: fix.into() })
    };
    [
        finding("value_part_number", "The value is not the part number's, so this BOM buys another part than it says", wrong_numbers(&s.library, &rows.lines),
            "Set the part number of that value, or the value of that part number, on the schematic part (sch.set_param), or in the variant that changes it (project.variant.set_param)"),
        finding("alternate_footprint", "The alternate part has another footprint than the board", other_footprints(s, project, board, rows),
            "Choose an alternate with the same footprint, or check that it fits and run project.variant.alternate again with `confirm_footprint: true`"),
    ].into_iter().flatten().collect()
}

/// The parts bought by a number that is known, from the library or the number itself, to be of
/// another value: each part and what is wrong.
fn wrong_numbers(library: &Library, lines: &[Line]) -> Vec<(String, String)> {
    const NUMBERS: [&str; 2] = ["MPN", "LCSC"];
    fn given<'a>(all: &'a [Param], name: &str) -> Option<&'a str> {
        param(all, name).map(str::trim).filter(|v| !v.is_empty())
    }
    let bought: Vec<&Line> = lines.iter().filter(|l| l.fitted && l.in_bom).collect();
    let mut known: HashMap<String, Vec<String>> = HashMap::new();
    for number in bought.iter().flat_map(|l| NUMBERS.iter().filter_map(|n| given(&l.params, n))) {
        known.entry(number.to_ascii_uppercase()).or_insert_with(|| mpn::value_of(number).into_iter().collect());
    }
    for part in &library.parts {
        let Some(value) = part.param("Value").filter(|v| !v.trim().is_empty()) else { continue };
        for number in NUMBERS.map(|n| order_value(part, n).trim()).into_iter().filter(|n| !n.is_empty()) {
            if let Some(values) = known.get_mut(&number.to_ascii_uppercase()) {
                values.push(value.to_string());
            }
        }
    }
    bought.into_iter().filter_map(|l| {
        let value = given(&l.params, "Value")?;
        NUMBERS.iter().find_map(|n| {
            let number = given(&l.params, n)?;
            let values = known.get(&number.to_ascii_uppercase())?;
            let differ: Vec<bool> = values.iter().filter_map(|v| mpn::same_value(value, v)).collect();
            (!differ.is_empty() && !differ.contains(&true)).then(|| (l.designator.clone(), format!("{} is {value}, but {number} is {}", l.designator, values.iter().find(|v| mpn::same_value(value, v) == Some(false)).map_or("", String::as_str))))
        })
    }).collect()
}

/// The alternate of `designator` when nobody confirmed that it fits its footprint.
fn unconfirmed<'a>(v: &'a Variant, designator: &str) -> Option<&'a str> {
    v.alternate(designator).filter(|id| v.value(designator, CONFIRMED) != Some(id))
}

/// The parts of the sheets whose alternate in `v` has another footprint that nobody confirmed, with
/// what is wrong. `v` is by the designators of the sheets.
pub fn unconfirmed_footprints(s: &Session, v: &Variant) -> BTreeMap<String, String> {
    if !v.overrides.iter().any(|(d, _)| unconfirmed(v, d).is_some()) {
        return BTreeMap::new();
    }
    channels::parts(&s.project).project.sch_components().filter_map(|(_, c)| {
        let alt = s.library.get(unconfirmed(v, &c.designator)?)?;
        let has = super::choosefp::another_land(s, c, alt)?;
        Some((c.designator.clone(), format!("{} has footprint {}, but {} has {has}", alt.id, alt.footprint.name, c.designator)))
    }).collect()
}

/// The parts whose alternate has a footprint the board does not have, unless it was confirmed.
fn other_footprints(s: &Session, project: &Project, board: Option<&Board>, rows: &Rows) -> Vec<(String, String)> {
    let Some(var) = rows.variant.as_ref() else { return vec![] };
    let swapped: Vec<_> = rows.lines.iter().filter(|l| l.fitted && l.in_bom).filter_map(|l| {
        let id = unconfirmed(var, &l.designator)?;
        Some((l, s.library.get(id)?))
    }).collect();
    if swapped.is_empty() {
        return vec![];
    }
    let design = channels::parts(project);
    let index = Index::new(&design);
    let parts = Parts::new(&design, &index, board);
    swapped.into_iter().filter_map(|(l, alt)| {
        let placed = board.and_then(|b| l.index.and_then(|i| b.components.get(i)));
        let sch = match placed {
            Some(c) => parts.of(c),
            None => design.project.sch_components().map(|(_, c)| c).find(|c| c.designator == l.designator),
        };
        let other = match (sch, placed) {
            (Some(c), _) => super::choosefp::another_land(s, c, alt)?,
            (None, Some(c)) if !super::choosefp::same_pads(&c.footprint, &alt.footprint) => format!("{} on the board", c.footprint.name),
            _ => return None,
        };
        Some((l.designator.clone(), format!("{} takes {}, which has footprint {}, not {other}", l.designator, alt.id, alt.footprint.name)))
    }).collect()
}
