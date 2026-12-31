//! Bill of Materials export to an Excel workbook or, by its extension, another file; the table itself is `reports.bill_of_materials`.

use coppercraft_engine_core::{Command, Error, params_part};
use serde::Deserialize;
use serde_json::json;

pub fn all() -> Vec<&'static Command> {
    vec![&EXPORT_XLSX]
}

cmd!(EXPORT_XLSX, "reports.export_xlsx", "Export Bill of Materials to Excel", "Write the bill of materials of board `board` to an Excel workbook (.xlsx) that Excel, Numbers and LibreOffice open, or by the extension of `path` to tab-separated text (.tsv or .txt), an HTML table (.html) or a PDF (.pdf, as export.pdf.bom does): the same table as reports.bill_of_materials, with the same `variant`, `columns`, `group` and `group_by` params. A relative `path` is taken from the project's folder (or the working folder when unsaved). Returns the path, the row count and the table's `warnings` and `problems`. A table with errors in `problems` is refused; `export_anyway: true` writes it as it is.", edits: false, effect: Files,
    example: json!({"path": "bom.xlsx", "board": 0, "columns": ["Designator", "Comment", "Description", "Footprint", "Quantity", "Manufacturer", "MPN", "Supplier", "Supplier PN"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { path: std::path::PathBuf }
        let a: A = params_part("reports.export_xlsx", &v)?;
        let ext = a.path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        let format = match ext.as_str() {
            "xlsx" => coppercraft_outjob::BomFormat::Xlsx,
            "tsv" | "txt" => coppercraft_outjob::BomFormat::Tsv,
            "html" | "htm" => coppercraft_outjob::BomFormat::Html,
            "pdf" => return s.run("export.pdf.bom", v),
            _ => return Err(Error::Refused(format!("`path` {} should end in .xlsx, .pdf, .tsv or .html (use reports.export_csv for a CSV file)", a.path.display()))),
        };
        let mut sub = v;
        if let Some(o) = sub.as_object_mut() {
            o.remove("path");
            o.entry("export_anyway").or_insert(json!(false));
        }
        let t = s.run("reports.bill_of_materials", sub)?;
        let text = |x: &serde_json::Value| x.as_str().unwrap_or_default().to_string();
        let columns: Vec<String> = t["columns"].as_array().into_iter().flatten().map(text).collect();
        let rows: Vec<Vec<String>> = t["rows"].as_array().into_iter().flatten().map(|r| r.as_array().into_iter().flatten().map(text).collect()).collect();
        let bytes = if format == coppercraft_outjob::BomFormat::Xlsx {
            coppercraft_outjob::xlsx_workbook("Bill of Materials", &columns, &rows).map_err(|e| Error::Refused(format!("could not build the workbook: {e}")))?
        } else {
            coppercraft_outjob::bom_text(columns.clone(), rows.clone(), format)
        };
        let path = match (&s.path, a.path.is_relative()) {
            (Some(p), true) => (if p.is_dir() { p.clone() } else { p.parent().map(|d| d.to_path_buf()).unwrap_or_default() }).join(&a.path),
            _ => a.path.clone(),
        };
        path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, bytes)).map_err(|e| Error::Refused(format!("could not write {}: {e} (pick a folder you can write to)", path.display())))?;
        Ok(json!({"path": path, "rows": rows.len(), "variant": t["variant"], "warnings": t["warnings"], "problems": t["problems"]}))
    });

#[cfg(test)]
mod tests {
    use coppercraft_engine_core::Session;
    use serde_json::json;

    fn board(dnp: bool) -> Session {
        let mut s = coppercraft_engine::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        for (d, v, mpn) in [("R1", "10k", "RC0603FR-0710KL"), ("R2", "10k", "RC0603FR-0710KL"), ("R3", "10k", "ERJ-3EKF1002V"), ("R4", "1k", "")] {
            let r = s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": d, "value": v})).unwrap();
            let id = r["id"].as_u64().unwrap();
            if !mpn.is_empty() {
                s.run("sch.set_param", json!({"sheet": 0, "id": id, "name": "MPN", "value": mpn})).unwrap();
            }
            if dnp && d == "R2" {
                s.run("sch.set_param", json!({"sheet": 0, "id": id, "name": "DNP", "value": "yes"})).unwrap();
            }
        }
        s.run("pcb.board.add", json!({"name": "PCB1"})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        s
    }

    #[test]
    fn lines_group_by_comment_footprint_and_mpn_with_altium_columns() {
        let mut s = board(false);
        let cols = json!(["Designator", "Comment", "Description", "Footprint", "Quantity", "Manufacturer", "MPN", "Supplier", "Supplier PN"]);
        let b = s.run("reports.bill_of_materials", json!({"columns": cols})).unwrap();
        let rows = b["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 3, "10k with two MPNs is two lines, 1k a third: {b}");
        assert_eq!((rows[0][0].as_str(), rows[0][4].as_str(), rows[0][6].as_str()), (Some("R1, R2"), Some("2"), Some("RC0603FR-0710KL")), "{b}");
        assert_eq!(rows[1][0], "R3");
        // Grouping by Comment and Footprint alone merges the two 10k lines.
        let b = s.run("reports.bill_of_materials", json!({"columns": cols, "group_by": ["Comment", "Footprint"]})).unwrap();
        assert_eq!(b["rows"].as_array().unwrap().len(), 2, "{b}");
        assert_eq!(b["rows"][0][4], "3");
        assert!(b["available"].as_array().unwrap().iter().any(|c| c == "Supplier PN"), "{b}");
        // Show and reorder: the columns are exactly the ones asked for, in that order.
        let b = s.run("reports.bill_of_materials", json!({"columns": ["MPN", "Quantity"]})).unwrap();
        assert_eq!(b["columns"], json!(["MPN", "Quantity"]));
    }

    #[test]
    fn a_dnp_part_is_left_out_and_lcsc_stands_in_as_supplier() {
        let mut s = board(true);
        let b = s.run("reports.bill_of_materials", json!({"columns": ["Designator", "Quantity"]})).unwrap();
        assert_eq!(b["rows"][0][0], "R1", "R2 is DNP: {b}");
        s.run("sch.set_param", json!({"designator": "R3", "name": "LCSC", "value": "C25804"})).unwrap();
        let b = s.run("reports.bill_of_materials", json!({"columns": ["Designator", "Supplier", "Supplier PN"]})).unwrap();
        let r3 = b["rows"].as_array().unwrap().iter().find(|r| r[0] == "R3").unwrap();
        assert_eq!((r3[1].as_str(), r3[2].as_str()), (Some("LCSC"), Some("C25804")), "{b}");
    }

    #[test]
    fn the_workbook_is_written_and_a_wrong_extension_is_refused() {
        let mut s = board(false);
        let dir = std::env::temp_dir().join(format!("coppercraft-bom-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let e = s.run("reports.export_xlsx", json!({"path": dir.join("bom.csv")})).unwrap_err().to_string();
        assert!(e.contains(".xlsx"), "{e}");
        let r = s.run("reports.export_xlsx", json!({"path": dir.join("bom.xlsx"), "columns": ["Designator", "Quantity"]})).unwrap();
        assert_eq!(r["rows"], 3);
        let bytes = std::fs::read(dir.join("bom.xlsx")).unwrap();
        assert_eq!(&bytes[..2], b"PK");
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn rows_sort_by_any_column_and_not_fitted_parts_can_be_listed() {
        let mut s = board(true);
        let col = |t: &serde_json::Value, name: &str| t["columns"].as_array().unwrap().iter().position(|c| c == name).unwrap();
        // Two 10k lines (R1, R3 once R2 is DNP) and one 1k: quantity descending puts the larger group first.
        let t = s.run("reports.bill_of_materials", json!({"columns": ["Designator", "Comment", "Quantity"], "group_by": ["Comment"], "sort": ["Quantity desc"]})).unwrap();
        let q = col(&t, "Quantity");
        let qs: Vec<String> = t["rows"].as_array().unwrap().iter().map(|r| r[q].as_str().unwrap().to_string()).collect();
        assert_eq!(qs, ["2", "1"]);
        let t = s.run("reports.bill_of_materials", json!({"columns": ["Designator", "Comment", "Quantity"], "group_by": ["Comment"], "sort": ["Comment"]})).unwrap();
        assert_eq!(t["rows"][0][1], "10k");
        // Not-fitted parts come back with a Fitted column and are never merged with fitted ones.
        let t = s.run("reports.bill_of_materials", json!({"columns": ["Designator", "Comment", "Quantity"], "group_by": ["Comment"], "include_not_fitted": true})).unwrap();
        let f = col(&t, "Fitted");
        let rows: Vec<(String, String)> = t["rows"].as_array().unwrap().iter().map(|r| (r[0].as_str().unwrap().to_string(), r[f].as_str().unwrap().to_string())).collect();
        assert!(rows.contains(&("R2".into(), "No".into())), "{rows:?}");
        assert!(rows.contains(&("R1, R3".into(), "Yes".into())), "{rows:?}");
    }

    #[test]
    fn tsv_and_html_files_are_written_and_not_fitted_follows_the_listed_parts() {
        let mut s = board(true);
        let dir = std::env::temp_dir().join(format!("coppercraft-bom-text-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        s.run("reports.export_xlsx", json!({"path": dir.join("bom.tsv"), "columns": ["Designator", "Comment"], "group": false})).unwrap();
        assert!(std::fs::read_to_string(dir.join("bom.tsv")).unwrap().contains("R1\t10k"));
        s.run("reports.export_xlsx", json!({"path": dir.join("bom.html"), "columns": ["Designator", "Comment"], "group": false})).unwrap();
        assert!(std::fs::read_to_string(dir.join("bom.html")).unwrap().contains("<td>R1</td><td>10k</td>"));
        let _ = std::fs::remove_dir_all(&dir);
        // R2 is DNP: the not_fitted list names it too, and listing it adds no MPN or value warning for it.
        let t = s.run("reports.bill_of_materials", json!({"include_not_fitted": true})).unwrap();
        assert_eq!(t["not_fitted"], json!(["R2"]), "{t}");
        assert!(!t["warnings"].to_string().contains("R2"), "{t}");
    }
}
