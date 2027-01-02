//! PDF documents (File > Schematic PDF): the schematic, the assembly drawing, the fabrication
//! drawing and the bill of materials, each with a title block whose revision comes from version control.

use super::design::output_name;
use super::{target, write_file};
use crate::{Command, Error, Result, Session, params, params_part};
use coppercraft_model::{Param, Project};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub fn all() -> Vec<&'static Command> {
    vec![&EXPORT_PDF_SCHEMATIC, &EXPORT_PDF_ASSEMBLY, &EXPORT_PDF_FAB_DRAWING, &EXPORT_PDF_BOM]
}

/// The revision a title block shows: the project's `Revision` parameter if set, else the
/// short id of the last commit, with "+" when the saved files have changed since.
fn revision(s: &Session) -> Option<String> {
    if let Some(r) = coppercraft_model::param(&s.project.params, "Revision").filter(|r| !r.trim().is_empty()) {
        return Some(r.to_string());
    }
    let file = coppercraft_model::file::locate(s.path.as_deref()?).ok()?;
    let repo = coppercraft_vcs::open(&file).ok()?;
    let head = repo.log(1).ok()?.into_iter().next()?;
    let dirty = repo.status().is_ok_and(|c| !c.is_empty());
    Some(format!("{}{}", head.short, if dirty { "+" } else { "" }))
}

/// The project as documents show it: named for its files when untitled, with its revision.
pub(super) fn document_project(s: &Session) -> Project {
    let mut p = s.project.clone();
    p.name = output_name(s);
    if let Some(r) = revision(s) {
        p.params.retain(|q| !q.name.eq_ignore_ascii_case("Revision"));
        p.params.push(Param { name: "Revision".into(), value: r });
    }
    p
}

fn write(path: &Path, bytes: &[u8], warnings: Vec<String>) -> Result<Value> {
    write_file(path, bytes, "is it open in a PDF viewer?")?;
    let pages = String::from_utf8_lossy(bytes).matches("/Type /Page ").count();
    Ok(json!({"path": path, "pages": pages, "bytes": bytes.len(), "warnings": warnings}))
}

#[derive(Deserialize)]
struct A {
    #[serde(default)]
    board: usize,
    path: Option<PathBuf>,
    variant: Option<String>,
}

cmd!(EXPORT_PDF_SCHEMATIC, "export.pdf.schematic", "Schematic PDF", "Write every schematic sheet to one vector PDF, a page per sheet, each with a title block (project, sheet, page, revision, date). The revision is the project's Revision parameter, else the last commit's short id (with + when there are unsaved-to-git changes). `path` is a .pdf file or a folder, relative to the project's folder; default `Project Outputs/<project>-Schematic.pdf`. Options: `include_hover_notes` embeds component parameters and net connections; `include_bookmarks` (default true) writes the sheet, part and net bookmarks; `variant` crosses out the parts that variant leaves off (default the active variant). Every kind of object is its own PDF layer a reader can hide. Page Setup: `paper` (as_sheet, the default, keeps each sheet's size; or a4, a3, a2, a1, a0, letter, legal, tabloid), `orientation` (auto, landscape or portrait), `scale_mode` (fit, the default, or percent with `scale_percent`, default 100), `margin_mm` (blank border on every side, default 0) and `colour_set` (colour, gray or mono, which prints everything but near-white black).", edits: false, effect: Files,
    example: json!({"path": "Project Outputs"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct SchematicArgs {
            path: Option<PathBuf>,
            variant: Option<String>,
            #[serde(flatten)]
            settings: coppercraft_outjob::SchematicPdfSettings,
        }
        let a: SchematicArgs = params("export.pdf.schematic", v)?;
        let p = document_project(s);
        let bytes = coppercraft_outjob::pdfs::schematic_variant(&p, &coppercraft_outjob::today(), a.settings, a.variant.as_deref()).map_err(Error::Refused)?;
        write(&target(s, a.path, &format!("{}-Schematic.pdf", p.name), &["pdf"]), &bytes, vec![])
    });

cmd!(EXPORT_PDF_ASSEMBLY, "export.pdf.assembly", "Assembly Drawing PDF", "Write the assembly drawing of board `board` to a PDF: the top side, the bottom side seen from below (when parts are on it), each with courtyards, pads, designators and a red pin-1 dot, then the bill of materials (for `variant`, default the active variant; not-fitted parts are marked DNP). `path` is a .pdf file or a folder, relative to the project's folder; default `Project Outputs/<project>-Assembly.pdf`.", edits: false, effect: Files,
    example: json!({"board": 0, "path": "Project Outputs"}),
    run: |s, v| {
        let a: A = params("export.pdf.assembly", v)?;
        super::needs::ready(s)?;
        let p = document_project(s);
        let variant = super::objects::variant_or_active(&p, a.variant);
        let mut warnings = vec![];
        let bytes = coppercraft_outjob::pdfs::assembly(&p, a.board, variant.as_deref(), &coppercraft_outjob::today(), &mut warnings).map_err(Error::Refused)?;
        let flat = coppercraft_model::panel::flatten_project(&p, a.board).map_err(Error::Refused)?;
        super::bom_checks::warn(s, &flat, a.board, variant.as_deref(), &mut warnings)?;
        write(&target(s, a.path, &format!("{}-Assembly.pdf", p.name), &["pdf"]), &bytes, warnings)
    });

cmd!(EXPORT_PDF_FAB_DRAWING, "export.pdf.fab_drawing", "Fabrication Drawing PDF", "Write the fabrication drawing of board `board` to a PDF: the outline with its overall dimensions and a symbol on every hole, the drill table, the layer stackup, and notes (material, finish, mask and silk colours, the fab rules template in force and its minimums). `path` is a .pdf file or a folder, relative to the project's folder; default `Project Outputs/<project>-Fab-Drawing.pdf`. `variant`, if given, must be one the project has; the drawing is the same for all of them.", edits: false, effect: Files,
    example: json!({"board": 0, "path": "Project Outputs"}),
    run: |s, v| {
        let a: A = params("export.pdf.fab_drawing", v)?;
        super::needs::ready(s)?;
        let p = document_project(s);
        coppercraft_outjob::Rows::build(&p, None, a.variant.as_deref()).map_err(|e| Error::Refused(e.to_string()))?;
        let bytes = coppercraft_outjob::pdfs::fab_drawing(&p, a.board, &coppercraft_outjob::today()).map_err(Error::Refused)?;
        write(&target(s, a.path, &format!("{}-Fab-Drawing.pdf", p.name), &["pdf"]), &bytes, vec![])
    });

cmd!(EXPORT_PDF_BOM, "export.pdf.bom", "Bill of Materials PDF", "Write the bill of materials of board `board` to a PDF on its own: the same table as reports.bill_of_materials, with the same `variant`, `columns`, `group`, `group_by`, `sort` and `include_not_fitted` params, on numbered pages whose title block names the project, the variant, the revision and the date. `path` is a .pdf file or a folder, relative to the project's folder; default `Project Outputs/<project>-BOM.pdf`. Returns the path, the page and row counts and the table's `warnings` and `problems`. A table with errors in `problems` is refused; `export_anyway: true` writes it as it is.", edits: false, effect: Files,
    example: json!({"board": 0, "path": "Project Outputs"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct BomArgs { path: Option<PathBuf> }
        let a: BomArgs = params_part("export.pdf.bom", &v)?;
        let mut sub = v;
        if let Some(o) = sub.as_object_mut() {
            o.remove("path");
            o.entry("export_anyway").or_insert(json!(false));
        }
        // The table's own options are refused by it, so say the command that was run.
        let mut t = s.run("reports.bill_of_materials", sub).map_err(|e| match e {
            Error::Refused(m) => Error::Refused(m.replace("for reports.bill_of_materials", "for export.pdf.bom")),
            e => e,
        })?;
        let bad = |e: serde_json::Error| Error::Refused(format!("could not read the table: {e}"));
        let table = (serde_json::from_value(t["columns"].take()).map_err(bad)?, serde_json::from_value::<Vec<Vec<String>>>(t["rows"].take()).map_err(bad)?);
        let (p, rows) = (document_project(s), table.1.len());
        let bytes = coppercraft_outjob::bom_file(&p, t["variant"].as_str(), table, coppercraft_outjob::BomFormat::Pdf).map_err(|e| Error::Refused(e.to_string()))?;
        let mut out = write(&target(s, a.path, &format!("{}-BOM.pdf", p.name), &["pdf"]), &bytes, vec![])?;
        for (k, v) in [("rows", json!(rows)), ("variant", t["variant"].take()), ("warnings", t["warnings"].take()), ("problems", t["problems"].take())] {
            out[k] = v;
        }
        Ok(out)
    });

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn pdfs_of_the_led_board() {
        let dir = std::env::temp_dir().join(format!("coppercraft-pdf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = crate::session();
        s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
        s.run("project.save", json!({"path": dir.join("led.ccprj")})).unwrap();
        s.run("vcs.commit", json!({"message": "first"})).unwrap();
        let short = s.run("vcs.log", json!({})).unwrap()["commits"][0]["short"].as_str().unwrap().to_string();
        for (cmd, file, pages) in [("export.pdf.schematic", "Schematic", 1), ("export.pdf.assembly", "Assembly", 2), ("export.pdf.fab_drawing", "Fab-Drawing", 1), ("export.pdf.bom", "BOM", 1)] {
            let r = s.run(cmd, if cmd.ends_with("schematic") { json!({}) } else { json!({"board": 0}) }).unwrap();
            let path = std::path::PathBuf::from(r["path"].as_str().unwrap());
            assert!(path.ends_with(format!("Project Outputs/{}-{file}.pdf", s.project.name)), "{path:?}");
            assert_eq!(r["pages"], pages, "{cmd}");
            let text = coppercraft_render::pdf::text(&std::fs::read(&path).unwrap());
            assert!(text.starts_with("%PDF-") && text.contains(&format!("({short})")), "{cmd}: revision {short}");
        }
        // A Revision parameter wins over the commit, and a path names the file.
        s.project.params.push(coppercraft_model::Param { name: "Revision".into(), value: "B".into() });
        let r = s.run("export.pdf.fab_drawing", json!({"path": "docs/fab.pdf"})).unwrap();
        assert!(r["path"].as_str().unwrap().ends_with("docs/fab.pdf"));
        assert!(coppercraft_render::pdf::text(&std::fs::read(dir.join("docs/fab.pdf")).unwrap()).contains("(B) Tj"));
        assert!(s.run("export.pdf.assembly", json!({"board": 4})).unwrap_err().to_string().contains("no board 4"));
        let e = s.run("export.pdf.fab_drawing", json!({"board": 0, "variant": "Nope"})).unwrap_err().to_string();
        assert!(e.contains("Nope") && e.contains("no variants"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The assembly PDF builds the active variant when none is named, as the BOM and pick and
    /// place do; naming "" still asks for the base design.
    #[test]
    fn assembly_pdf_follows_the_active_variant() {
        let dir = std::env::temp_dir().join(format!("coppercraft-pdf-variant-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = crate::session();
        s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
        s.run("project.variant.add", json!({"name": "Lite", "active": true})).unwrap();
        s.run("project.variant.fit", json!({"variant": "Lite", "designators": ["D1"], "fitted": false})).unwrap();
        let make = |s: &mut crate::Session, params: serde_json::Value| {
            let r = s.run("export.pdf.assembly", params).unwrap();
            std::fs::read(r["path"].as_str().unwrap()).unwrap()
        };
        let active = make(&mut s, json!({"board": 0, "path": dir.join("active.pdf")}));
        let lite = make(&mut s, json!({"board": 0, "path": dir.join("lite.pdf"), "variant": "Lite"}));
        let base = make(&mut s, json!({"board": 0, "path": dir.join("base.pdf"), "variant": ""}));
        assert_eq!(active, lite, "the active variant is not the one drawn");
        assert_ne!(active, base, "the variant made no difference");
        let text = coppercraft_render::pdf::text;
        assert!(text(&base).contains("(D1)") && !text(&active).contains("(D1)"), "the active variant still bills D1");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
