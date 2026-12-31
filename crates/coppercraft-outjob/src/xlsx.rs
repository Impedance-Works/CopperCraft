//! A one-sheet Excel workbook (.xlsx) written by hand: a zip of a few small XML parts, text as
//! inline strings and whole numbers in the `numeric` columns stored as numbers. Excel, Numbers,
//! LibreOffice and Google Sheets all open it.

use crate::Result;
use std::io::Write;

use crate::outputs::xml_escape as esc;

/// Column letters for a zero-based index: A, B, ... Z, AA.
pub(crate) fn column_name(mut i: usize) -> String {
    let mut s = String::new();
    loop {
        s.insert(0, (b'A' + (i % 26) as u8) as char);
        if i < 26 {
            return s;
        }
        i = i / 26 - 1;
    }
}

/// The workbook bytes: `header` in bold on row 1, then `rows`. Columns whose header is in `numeric`
/// (case-insensitive) hold numbers where the text parses as one.
pub(crate) fn workbook(sheet: &str, header: &[String], rows: &[Vec<String>], numeric: &[&str]) -> Result<Vec<u8>> {
    let mut sheet_xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetViews><sheetView workbookViewId=\"0\"><pane ySplit=\"1\" topLeftCell=\"A2\" activePane=\"bottomLeft\" state=\"frozen\"/></sheetView></sheetViews><cols>");
    for (i, h) in header.iter().enumerate() {
        let longest = rows.iter().map(|r| r.get(i).map_or(0, |c| c.chars().count())).chain([h.chars().count()]).max().unwrap_or(8);
        sheet_xml.push_str(&format!("<col min=\"{0}\" max=\"{0}\" width=\"{1}\" customWidth=\"1\"/>", i + 1, (longest + 2).clamp(8, 60)));
    }
    sheet_xml.push_str("</cols><sheetData>");
    let num: Vec<bool> = header.iter().map(|h| numeric.iter().any(|n| n.eq_ignore_ascii_case(h))).collect();
    let mut row = |n: usize, cells: &[String], bold: bool| {
        sheet_xml.push_str(&format!("<row r=\"{n}\">"));
        for (i, c) in cells.iter().enumerate() {
            if c.is_empty() {
                continue;
            }
            let at = format!("{}{n}", column_name(i));
            if !bold && num.get(i).copied().unwrap_or(false) && c.parse::<i64>().is_ok() {
                sheet_xml.push_str(&format!("<c r=\"{at}\"><v>{c}</v></c>"));
            } else {
                sheet_xml.push_str(&format!("<c r=\"{at}\" t=\"inlineStr\"{}><is><t xml:space=\"preserve\">{}</t></is></c>", if bold { " s=\"1\"" } else { "" }, esc(c)));
            }
        }
        sheet_xml.push_str("</row>");
    };
    row(1, header, true);
    for (i, r) in rows.iter().enumerate() {
        row(i + 2, r, false);
    }
    sheet_xml.push_str("</sheetData></worksheet>");
    let name: String = sheet.chars().filter(|c| !"[]:*?/\\".contains(*c)).take(31).collect();
    let parts: [(&str, String); 5] = [
        ("[Content_Types].xml", "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/></Types>".into()),
        ("_rels/.rels", "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>".into()),
        ("xl/workbook.xml", format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets><sheet name=\"{}\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>", esc(&name))),
        ("xl/_rels/workbook.xml.rels", "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/><Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/></Relationships>".into()),
        ("xl/styles.xml", "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><fonts count=\"2\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font><font><b/><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs><cellXfs count=\"2\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/><xf numFmtId=\"0\" fontId=\"1\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyFont=\"1\"/></cellXfs><cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles></styleSheet>".into()),
    ];
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (n, body) in &parts {
        z.start_file(*n, opts)?;
        z.write_all(body.as_bytes())?;
    }
    z.start_file("xl/worksheets/sheet1.xml", opts)?;
    z.write_all(sheet_xml.as_bytes())?;
    Ok(z.finish()?.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_are_lettered_and_a_workbook_is_a_zip_with_the_cells() {
        assert_eq!((column_name(0), column_name(25), column_name(26), column_name(27)), ("A".into(), "Z".into(), "AA".into(), "AB".into()));
        let bytes = workbook("BOM", &["Designator".into(), "Quantity".into()], &[vec!["R1, R2 & <x>".into(), "2".into()]], &["Quantity"]).unwrap();
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut s = String::new();
        std::io::Read::read_to_string(&mut z.by_name("xl/worksheets/sheet1.xml").unwrap(), &mut s).unwrap();
        assert!(s.contains("R1, R2 &amp; &lt;x&gt;") && s.contains("<c r=\"B2\"><v>2</v></c>") && s.contains("<c r=\"A1\" t=\"inlineStr\" s=\"1\">"), "{s}");
        assert!(z.by_name("xl/workbook.xml").is_ok() && z.by_name("[Content_Types].xml").is_ok());
    }

    /// Excel is strict about the package, so a real reader (python openpyxl, when installed) must read the cells back.
    #[test]
    fn a_real_reader_opens_the_workbook_with_numbers_numeric_and_text_intact() {
        let ok = std::process::Command::new("python3").args(["-c", "import openpyxl"]).output().is_ok_and(|o| o.status.success());
        if !ok {
            coppercraft_skips::skip("a_real_reader_opens_the_workbook_with_numbers_numeric_and_text_intact", "openpyxl");
            return;
        }
        let rows = vec![vec!["R1, R2".into(), "2".into(), "10k & <1%>".into()], vec!["C1".into(), "1".into(), String::new()]];
        let bytes = workbook("Bill of Materials", &["Designator".into(), "Quantity".into(), "Comment".into()], &rows, &["Quantity"]).unwrap();
        let path = std::env::temp_dir().join(format!("coppercraft-xlsx-{}.xlsx", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        let script = "import sys, openpyxl\nws = openpyxl.load_workbook(sys.argv[1]).active\nprint(ws.title)\nfor r in ws.iter_rows():\n    print('|'.join(type(c.value).__name__ + ':' + str(c.value) for c in r))";
        let out = std::process::Command::new("python3").args(["-c", script]).arg(&path).output().unwrap();
        let _ = std::fs::remove_file(&path);
        let s = String::from_utf8_lossy(&out.stdout).to_string();
        assert!(out.status.success(), "{s}{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(s.lines().collect::<Vec<_>>(), ["Bill of Materials", "str:Designator|str:Quantity|str:Comment", "str:R1, R2|int:2|str:10k & <1%>", "str:C1|int:1|NoneType:None"], "{s}");
    }
}
