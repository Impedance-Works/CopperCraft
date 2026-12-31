//! The BOM tab, the export window and the window that lists what does not match.

use super::bom_doc::{Fix, everything, read};
use super::bom_export::Format;
use super::reports::VariantPick;
use super::{DocKey, Page, Shell};
use serde_json::{Value, json};
use std::time::Duration;

/// Two boards' worth of trouble: R3 has the part number of another value, C2's was changed after the
/// board was updated, C1 has no supplier, and variant Lite leaves R2 off and swaps R1.
pub(super) fn shell(ctx: &egui::Context) -> Shell {
    let mut shell = Shell::new(ctx, None);
    let mut run = |id: &str, params: Value| shell.session.run(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
    for (i, (d, part, value)) in [("R1", "RES-0603", "330"), ("R2", "RES-0603", "10k"), ("R3", "RES-0603", "4.7k"), ("C1", "CAP-0603", "100n"), ("C2", "CAP-0603", "22p")].into_iter().enumerate() {
        run("sch.place.part", json!({"sheet": 0, "part": part, "at": ["1000mil", (i + 1) * 25_400_000], "designator": d, "value": value}));
    }
    let set = |d: &str, name: &str, value: &str| ("sch.set_param", json!({"designator": d, "name": name, "value": value}));
    let numbers = [("R1", "INVENTED-1"), ("R2", "INVENTED-2"), ("R3", "RC0603FR-0710KL"), ("C1", "INVENTED-3"), ("C2", "INVENTED-4-OLD")];
    for (d, mpn) in numbers {
        let supplier = if d == "C1" { String::new() } else { format!("S-{d}") };
        for (id, p) in [set(d, "MPN", mpn), set(d, "LCSC", ""), set(d, "Supplier PN", &supplier)] {
            run(id, p);
        }
    }
    run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["40mm", "30mm"]}));
    run("pcb.update_from_schematic", json!({}));
    run("sch.set_param", json!({"designator": "C2", "name": "MPN", "value": "INVENTED-4"}));
    run("project.variant.add", json!({"name": "Lite", "active": true}));
    run("project.variant.fit", json!({"variant": "Lite", "designators": ["R2"], "fitted": false}));
    run("project.variant.set_param", json!({"variant": "Lite", "designator": "R1", "name": "MPN", "value": "INVENTED-ALT"}));
    shell.rebuild_docs();
    shell
}

/// Frames until no command runs.
fn finish(ctx: &egui::Context, shell: &mut Shell) {
    let start = std::time::Instant::now();
    while shell.job_running() {
        assert!(start.elapsed().as_secs() < 60, "the command never finished");
        ctx.run_ui(egui::RawInput::default(), |ui| shell.jobs_frame(ui.ctx())).textures_delta.clear();
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The texts one frame of `show` paints in a window `size` large, each with where it is and what of it is seen.
pub(super) fn painted(ctx: &egui::Context, size: egui::Vec2, mut show: impl FnMut(&mut egui::Ui)) -> Vec<(String, egui::Rect, egui::Rect, u32)> {
    fn texts(clip: egui::Rect, s: &egui::Shape, out: &mut Vec<(String, egui::Rect, egui::Rect, u32)>) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| texts(clip, s, out)),
            egui::Shape::Text(t) => {
                let height = t.galley.job.sections.first().map_or(0.0, |s| s.format.font_id.size);
                // As painted: a text that did not fit ends in "...", and is not the whole text.
                let text = if t.galley.elided { t.galley.rows.iter().map(|r| r.text()).collect() } else { t.galley.text().to_string() };
                out.push((text, t.visual_bounding_rect(), clip, (height * 10.0) as u32));
            }
            _ => {}
        }
    }
    let mut out = vec![];
    // Windows and columns settle in the first frames.
    for _ in 0..4 {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)), ..Default::default() };
        let mut frame = ctx.run_ui(input, &mut show);
        frame.textures_delta.clear();
        out.clear();
        frame.shapes.iter().for_each(|s| texts(s.clip_rect, &s.shape, &mut out));
    }
    out
}

/// Every wanted text is there, whole; and there are at most two sizes of text.
pub(super) fn whole(texts: &[(String, egui::Rect, egui::Rect, u32)], wanted: &[&str]) {
    for w in wanted {
        let t = texts.iter().find(|t| t.0.replace('\n', " ").contains(w)).unwrap_or_else(|| panic!("no `{w}` in {:?}", texts.iter().map(|t| &t.0).collect::<Vec<_>>()));
        assert!(t.2.expand(1.0).contains_rect(t.1), "`{w}` is cut off: {:?} in {:?}", t.1, t.2);
    }
}

const SMALL: egui::Vec2 = egui::vec2(1280.0, 800.0);

#[test]
fn the_bom_is_a_tab_that_opens_once_and_goes_with_its_project() {
    let ctx = egui::Context::default();
    let mut s = shell(&ctx);
    let tabs = |s: &Shell| s.docs.iter().filter(|d| d.key == DocKey::Bom).count();
    s.dispatch("reports.bill_of_materials");
    assert!(s.bom_is(s.active) && s.docs[s.active].name.ends_with(" [BOM]") && s.docs[s.active].page == Page::Bom);
    s.active = 0;
    s.dispatch("reports.simple_bom");
    assert_eq!((tabs(&s), s.bom_is(s.active)), (1, true), "a second time shows the same tab");
    s.bom_close();
    assert_eq!(tabs(&s), 0);
    s.bom_open();
    s.new_project();
    assert_eq!(tabs(&s), 0, "another project has a BOM of its own");
}

#[test]
fn the_tab_shows_every_line_with_what_is_wrong_and_the_way_to_put_it_right() {
    let ctx = egui::Context::default();
    let mut s = shell(&ctx);
    s.bom_open();
    s.bom.line = Some("R3".into());
    let texts = painted(&ctx, SMALL, |ui| {
        s.bom_canvas(ui);
    });
    whole(&texts, &["Show Not Fitted", "Export...", "Status", "INVENTED-ALT", "Not Fitted", "None", "BOM Checks", "Value does not match the part number", "Part is not on the board", "The buyer would order that part.", "Choose Part...", "Go To R3", "5 lines     4 fitted     1 not fitted", "1 line with errors, 2 lines with warnings"]);
    let sizes: std::collections::BTreeSet<u32> = texts.iter().filter(|t| t.0 != "Soon" && !t.0.is_empty()).map(|t| t.3).collect();
    assert!(sizes.len() <= 2, "{sizes:?}");
    // A check shows the lines that fail it; the search looks in every column.
    let shown = |s: &mut Shell| {
        painted(&ctx, SMALL, |ui| {
            s.bom_canvas(ui);
        }).into_iter().filter(|t| ["R1", "R2", "R3", "C1", "C2"].contains(&t.0.as_str())).map(|t| t.0).collect::<Vec<_>>()
    };
    s.bom.line = None;
    s.bom.filter.check = Some("board_differs".into());
    assert_eq!(shown(&mut s), ["C2"]);
    s.bom.filter.check = None;
    s.bom.filter.search = "invented-a".into();
    assert_eq!(shown(&mut s), ["R1"]);
    s.bom.filter.search.clear();
    s.bom.filter.not_fitted = false;
    assert_eq!(shown(&mut s), ["C1", "C2", "R1", "R3"]);
    // The variant at the top is the project's.
    s.variant_picked(VariantPick::Named(None));
    assert_eq!(shown(&mut s), ["C1", "C2", "R1", "R2", "R3"]);
}

#[test]
fn narrow_the_table_keeps_headings_and_not_fitted_whole_and_cuts_descriptions() {
    let ctx = egui::Context::default();
    let mut s = shell(&ctx);
    s.bom_open();
    let texts = painted(&ctx, egui::vec2(640.0, 800.0), |ui| {
        s.bom_canvas(ui);
    });
    for whole in ["Not Fitted", "Supplier PN", "Description"] {
        assert!(texts.iter().any(|t| t.0 == whole), "no `{whole}` on one line in {:?}", texts.iter().map(|t| &t.0).collect::<Vec<_>>());
    }
    let said: Vec<&String> = texts.iter().map(|t| &t.0).filter(|t| t.starts_with("Resistor") || t.starts_with("Capacitor")).collect();
    assert_eq!(said.len(), 5, "{said:?}");
    assert!(said.iter().all(|c| c.ends_with('\u{2026}') && !c.contains('\n')), "{said:?}");
}

#[test]
fn the_status_line_counts_lines_and_parts_on_no_line_apart() {
    let mut s = shell(&egui::Context::default());
    let all = |s: &mut Shell| super::bom_doc::wrong(&read(&mut s.session, json!({"include_not_fitted": true})).unwrap());
    assert_eq!(all(&mut s), "1 line with errors, 2 lines with warnings");
    s.session.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["3000mil", "1000mil"], "designator": "R9"})).unwrap();
    assert!(all(&mut s).ends_with(", 1 part not on the board"), "{}", all(&mut s));
}

#[test]
fn properties_shows_the_selected_line_while_the_bom_is_in_front() {
    let ctx = egui::Context::default();
    let mut s = shell(&ctx);
    s.bom_open();
    let mut panel = |s: &mut Shell| painted(&ctx, egui::vec2(320.0, 800.0), |ui| s.properties(ui)).into_iter().map(|t| t.0).collect::<Vec<_>>().join("|");
    assert!(panel(&mut s).contains("Click a line"), "{}", panel(&mut s));
    s.bom.line = Some("R3".into());
    let said = panel(&mut s);
    assert!(said.contains("R3") && said.contains("RC0603FR-0710KL") && !said.contains("Click a line"), "{said}");
}

#[test]
fn every_problem_has_words_and_a_fix() {
    let mut s = shell(&egui::Context::default());
    let bill = read(&mut s.session, json!({"include_not_fitted": true})).unwrap();
    let said: Vec<_> = everything(&bill).into_iter().map(|p| (p.error, p.parts.join(","), p.kind, p.fix)).collect();
    let is = |error, parts: &str, kind: &str, fix| (error, parts.to_string(), kind.to_string(), fix);
    assert_eq!(said, [is(true, "R3", "value_part_number", Fix::Choose), is(false, "C1", "no_supplier_number", Fix::Edit), is(false, "C2", "board_differs", Fix::UpdatePcb)]);
    // A part that is not on the board is on no line, and is said all the same.
    s.session.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["3000mil", "1000mil"], "designator": "R9", "value": "10k"})).unwrap();
    let bill = read(&mut s.session, json!({})).unwrap();
    let said = everything(&bill);
    let r9 = said.iter().find(|p| p.parts == ["R9"]).unwrap();
    assert_eq!((r9.text.as_str(), r9.fix, bill.failing("not_on_board")), ("R9 is in the schematic but not on the board.", Fix::UpdatePcb, 1));
    // The fix opens the part where it is drawn, selected.
    s.bom_open();
    s.bom_fix(Fix::Edit, "R3");
    assert!(!s.bom_is(s.active) && s.session.selection.len() == 1, "{:?}", s.session.selection);
}

#[test]
fn the_window_writes_each_format_into_the_project_with_the_variants_name() {
    let ctx = egui::Context::default();
    let mut s = shell(&ctx);
    s.session.run("sch.set_param", json!({"designator": "R3", "name": "Value", "value": "10k"})).unwrap();
    let dir = std::env::temp_dir().join(format!("cc-bom-export-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    s.session.run("project.save", json!({"path": dir.join("usb.ccprj")})).unwrap();
    s.session.project.name = "USB/Hub".into();
    s.bom_export_open();
    let texts = painted(&ctx, SMALL, |ui| s.bom_export_window(ui.ctx()));
    whole(&texts, &["Bill of Materials", "Variant", "File Format", "MS-Excel", "Columns", "Add to Project", "Open Exported", "3 warnings", "Qty", "INVENTED-ALT", "4 lines, 4 parts. CSV, Excel and PDF all hold these rows. The file also has Description, Footprint, Manufacturer and Supplier.", "USB_Hub-Lite-BOM.xlsx", "Cancel"]);
    assert!(!texts.iter().any(|t| t.0 == "R2"), "a part left off is not listed");
    let out = super::prefs::output_dir(&dir.join("usb.ccprj"));
    for (format, name) in [(Format::Excel, "USB_Hub-Lite-BOM.xlsx"), (Format::Csv, "USB_Hub-Lite-BOM.csv"), (Format::Pdf, "USB_Hub-Lite-BOM.pdf")] {
        s.bom_export_open();
        s.bom.export.launch = false;
        s.bom.export.format = format;
        let (params, file) = (s.bom_export_params(), s.bom_export_name());
        assert_eq!(file, name);
        s.bom_export_write(params, &file);
        finish(&ctx, &mut s);
        assert!(out.join(name).exists() && !s.bom.export.open, "{name}: {:?}", s.messages.last());
    }
    assert!(std::fs::read_to_string(out.join("USB_Hub-Lite-BOM.csv")).unwrap().starts_with("Designator,Comment,Description,Footprint,Quantity,Manufacturer,MPN,Supplier,Supplier PN\n"));
    // As In the BOM Tab writes the tab's columns.
    s.bom_export_open();
    s.bom.export.as_tab = true;
    assert_eq!(s.bom_export_params()["columns"], json!(s.bom.columns));
    s.bom.export.variant = None;
    assert_eq!(s.bom_export_name(), "USB_Hub-BOM.pdf");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn an_export_with_an_error_lists_the_lines_first() {
    let ctx = egui::Context::default();
    let mut s = shell(&ctx);
    let path = std::env::temp_dir().join(format!("cc-bom-mismatch-{}.csv", std::process::id()));
    let stop = |s: &mut Shell| {
        s.bom_export_open();
        s.engine_job("reports.export_csv", json!({"path": path, "variant": "Lite"}), |_, _| {});
        finish(&ctx, s);
        assert!(s.stopped.is_some() && !path.exists());
    };
    stop(&mut s);
    let texts = painted(&ctx, SMALL, |ui| {
        s.bom_export_window(ui.ctx());
        s.export_anyway_window(ui.ctx());
    });
    whole(&texts, &["The BOM does not match", "Lite", "1 line would order the wrong part. 2 more need a look.", "R3", "Choose Part...", "C1 has no supplier part number.", "The buyer has to find a supplier.", "This BOM uses the schematic.", "Update PCB...", "Show In BOM", "Export Anyway", "Cancel"]);
    assert!(!texts.iter().any(|t| t.0 == "Open Exported"), "the export window waits behind it");
    // Show In BOM leaves the export for the tab, at the line that is wrong.
    s.mismatch_answer(super::export_anyway::Act::Show);
    assert!(s.stopped.is_none() && !path.exists() && !s.bom.export.open && s.bom_is(s.active));
    assert_eq!((s.bom.filter.check.as_deref(), s.bom.line.as_deref()), (Some("value_part_number"), Some("R3")));
    // A fix button goes to what puts it right.
    stop(&mut s);
    painted(&ctx, SMALL, |ui| s.export_anyway_window(ui.ctx()));
    s.mismatch_answer(super::export_anyway::Act::Fix(0));
    assert!(s.stopped.is_none() && !s.bom_is(s.active) && s.session.selection.len() == 1);
}

/// The window keeps its size, however wide the table is or long a warning.
#[test]
fn pick_and_place_keeps_its_size() {
    let ctx = crate::shell::popout::fake::context();
    let mut s = shell(&ctx);
    s.pn_pick_place();
    let size = egui::vec2(1280.0, 800.0);
    let mut at = vec![];
    for _ in 0..10 {
        let texts = painted(&ctx, size, |ui| s.pick_place_window(ui.ctx()));
        let of = |what: &str| texts.iter().find(|t| t.0 == what).unwrap_or_else(|| panic!("no {what}")).1;
        at.push(of("Close").right() - of("Pick and Place").left());
    }
    assert!(at.iter().all(|w| *w < 1000.0 && *w == at[0]), "{at:?}");
}

/// Every box and button of the Columns window stands out from what is painted under it.
#[test]
fn the_columns_window_hides_no_box_or_button() {
    fn rects(s: &egui::Shape, out: &mut Vec<egui::epaint::RectShape>) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| rects(s, out)),
            egui::Shape::Rect(r) if r.fill.a() > 0 => out.push(r.clone()),
            _ => {}
        }
    }
    let ctx = egui::Context::default();
    let _shell = Shell::new(&ctx, None);
    let mut cols: Vec<String> = ["Designator", "Comment", "Description", "Footprint"].map(String::from).to_vec();
    let mut by = vec!["Comment".to_string()];
    let mut all = vec![];
    for _ in 0..3 {
        let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| super::bom_doc::columns(ui, &mut cols, &mut by, &[]));
        frame.textures_delta.clear();
        all.clear();
        frame.shapes.iter().for_each(|s| rects(&s.shape, &mut all));
    }
    // The arrow buttons stand level with the words beside them.
    let texts = super::bom_tests::painted(&ctx, egui::vec2(700.0, 500.0), |ui| super::bom_doc::columns(ui, &mut cols, &mut by, &[]));
    let mut frame = ctx.run_ui(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 500.0))), ..Default::default() }, |ui| super::bom_doc::columns(ui, &mut cols, &mut by, &[]));
    frame.textures_delta.clear();
    let mut shown = vec![];
    frame.shapes.iter().for_each(|s| rects(&s.shape, &mut shown));
    let words: Vec<f32> = texts.iter().filter(|t| t.0 == "Group By").map(|t| t.1.center().y).collect();
    let arrows: Vec<_> = shown.iter().filter(|r| (r.rect.width() - 26.0).abs() < 2.0).collect();
    assert_eq!((words.len(), arrows.len()), (cols.len(), 2 * cols.len()));
    for a in arrows {
        assert!(words.iter().any(|y| (a.rect.center().y - y).abs() < 2.0), "{:?} beside {words:?}", a.rect);
    }
    // A tick box and three buttons on each row.
    assert!(all.len() >= 4 * cols.len(), "{}", all.len());
    for (i, r) in all.iter().enumerate() {
        let edge = r.stroke.width > 0.0 && r.stroke.color.a() > 0 && r.stroke.color != r.fill;
        let under = all[..i].iter().rev().find(|u| u.rect.contains_rect(r.rect));
        assert!(edge || under.is_none_or(|u| u.fill != r.fill), "{:?} is the colour of what is under it", r.rect);
    }
}
