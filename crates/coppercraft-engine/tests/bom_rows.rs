//! One bill of materials, taken from the schematic, whichever output asks for it; and what it
//! says when the board, a variant or a part number does not agree.

use coppercraft_engine::Session;
use coppercraft_model::sch;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// R1 and R2 (10k) and C1 (100n) on a sheet and a board that is up to date.
fn design() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    for (d, part, value, y) in [("R1", "RES-0603", "10k", "1000mil"), ("R2", "RES-0603", "10k", "2000mil"), ("C1", "CAP-0603", "100n", "3000mil")] {
        s.run("sch.place.part", json!({"sheet": 0, "part": part, "at": ["1000mil", y], "designator": d, "value": value})).unwrap();
    }
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "50mm"]})).unwrap();
    update(&mut s);
    s
}

fn update(s: &mut Session) {
    s.run("pcb.update_from_schematic", json!({})).unwrap();
}

fn set(s: &mut Session, designator: &str, name: &str, value: &str) {
    s.run("sch.set_param", json!({"designator": designator, "name": name, "value": value})).unwrap();
}

/// Change the schematic part `designator` by hand.
fn part(s: &mut Session, designator: &str, f: impl Fn(&mut sch::Component)) {
    for it in &mut s.project.sheets[0].items {
        if let sch::Kind::Component(c) = &mut it.kind && c.designator == designator {
            f(c);
        }
    }
}

fn delete(s: &mut Session, designator: &str) {
    s.project.sheets[0].items.retain(|i| !matches!(&i.kind, sch::Kind::Component(c) if c.designator == designator));
}

/// The bill, one row per part.
fn bom(s: &mut Session, columns: &[&str], more: Value) -> Value {
    let mut p = json!({"group": false, "columns": columns});
    p.as_object_mut().unwrap().extend(more.as_object().cloned().unwrap_or_default());
    s.run("reports.bill_of_materials", p).unwrap()
}

fn cells(t: &Value, designator: &str) -> Vec<String> {
    let row = t["rows"].as_array().unwrap().iter().find(|r| r[0] == designator).unwrap_or_else(|| panic!("no {designator} in {t}"));
    row.as_array().unwrap().iter().skip(1).map(|c| c.as_str().unwrap().to_string()).collect()
}

/// The problem of this kind, which must be there.
fn problem<'a>(t: &'a Value, kind: &str) -> &'a Value {
    t["problems"].as_array().unwrap_or(&vec![]).iter().position(|p| p["kind"] == kind).map(|i| &t["problems"][i]).unwrap_or_else(|| panic!("no {kind} in {t}"))
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("coppercraft-bomrows-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A job with a BOM of the designators and values only, for `variant` as the file has it.
fn job(dir: &Path, variant: Option<&str>) -> PathBuf {
    let mut j = json!({"format": "ccoutjob 1", "name": "J", "containers": [{"name": "A", "folder": "out", "outputs": [
        {"name": "BOM", "kind": "bom", "settings": {"columns": ["Designator", "Value"], "group": false, "file": "bom.csv"}}]}]});
    if let Some(v) = variant {
        j["variant"] = json!(v);
    }
    let path = dir.join("j.ccoutjob");
    std::fs::write(&path, j.to_string()).unwrap();
    path
}

fn lite_without_r2(s: &mut Session) {
    s.run("project.variant.add", json!({"name": "Lite", "active": true})).unwrap();
    s.run("project.variant.fit", json!({"variant": "Lite", "designators": ["R2"], "fitted": false})).unwrap();
}

#[test]
fn a_job_of_the_base_design_is_not_built_as_the_active_variant() {
    let mut s = design();
    lite_without_r2(&mut s);
    let dir = scratch("base");
    let mut run = |variant| {
        s.run("outjob.run", json!({"job": job(&dir, variant), "dir": dir})).unwrap();
        std::fs::read_to_string(dir.join("out/bom.csv")).unwrap().contains("R2")
    };
    assert!(run(Some("")), "No Variations builds every part");
    assert!(!run(Some("Lite")));
    assert!(!run(None), "a job from before builds the current variant");
    // An Altium job says so too.
    std::fs::write(dir.join("a.OutJob"), "[OutputJobFile]\nVersion=1.0\nVariantName=[No Variations]\n[OutputGroup1]\nName=G\nOutputType1=BOM_PartType\nOutputName1=BOM\nOutputEnabled1=1\nOutputType2=Pick Place\nOutputName2=PnP\nOutputEnabled2=1\n").unwrap();
    let r = s.run("outjob.run", json!({"job": dir.join("a.OutJob"), "dir": dir})).unwrap();
    let outputs = r["outputs"].as_array().unwrap();
    assert_eq!(outputs.len(), 2, "{r}");
    for o in outputs {
        let text = std::fs::read_to_string(Path::new(o["path"].as_str().unwrap()).join(o["files"][0].as_str().unwrap())).unwrap();
        assert!(text.contains("R2"), "{o}: {text}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The variant of an output is the one its files are of, whatever kind it is, and each has its file.
#[test]
fn every_output_of_a_job_builds_the_variant_its_row_names() {
    let mut s = design();
    lite_without_r2(&mut s);
    let dir = scratch("each");
    let kinds = [("bom", "BOM"), ("schematic_pdf", "Schematic"), ("assembly_pdf", "Assembly"), ("step", "STEP"), ("ipc2581", "IPC")];
    let outputs: Vec<Value> = kinds.iter().flat_map(|(kind, name)| [("Lite", "Lite"), ("", "Base")].map(|(v, tag)| {
        let mut o = json!({"name": format!("{name} {tag}"), "kind": kind, "variant": v});
        if *kind == "bom" { o["settings"] = json!({}); }
        o
    })).collect();
    let path = dir.join("j.ccoutjob");
    std::fs::write(&path, json!({"format": "ccoutjob 1", "name": "J", "containers": [{"name": "C", "folder": "out", "outputs": outputs}]}).to_string()).unwrap();
    let r = s.run("outjob.run", json!({"job": path, "dir": dir, "export_anyway": true})).unwrap();
    let mut seen = std::collections::BTreeSet::new();
    let file = |o: &Value| dir.join("out").join(o["files"][0].as_str().unwrap_or_else(|| panic!("{} wrote nothing: {r}", o["output"])));
    for pair in r["outputs"].as_array().unwrap().chunks(2) {
        let (lite, base) = (file(&pair[0]), file(&pair[1]));
        assert!(seen.insert(lite.clone()) && seen.insert(base.clone()), "{r}");
        assert_ne!(std::fs::read(&lite).unwrap(), std::fs::read(&base).unwrap(), "{}", pair[0]["output"]);
    }
    assert!(seen.iter().any(|f| f.to_string_lossy().contains("No_Variations")), "the second file of one name says which variant it is: {seen:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_design_check_looks_at_the_variant_it_is_asked_about() {
    let mut s = design();
    s.run("project.variant.add", json!({"name": "Lite"})).unwrap();
    for (d, v) in [("R1", "A-1"), ("R2", "A-2")] {
        set(&mut s, d, "MPN", v);
    }
    s.run("project.variant.alternate", json!({"variant": "Lite", "designator": "R1", "part": "RES-0603"})).unwrap();
    let mut mpn = |params: Value| {
        let c = s.run("design.check", params).unwrap();
        c["checks"].as_array().unwrap().iter().find(|c| c["name"] == "mpn").unwrap()["details"].to_string().contains("R1")
    };
    assert!(!mpn(json!({})) && !mpn(json!({"variant": ""})), "the base design has its number");
    assert!(mpn(json!({"variant": "Lite"})), "the alternate Lite fits has none");
    assert!(s.run("design.check", json!({"variant": "Gone"})).unwrap_err().to_string().contains("Lite"));
    assert!(s.project.active_variant().is_none(), "a check changes nothing");
}

#[test]
fn the_bill_takes_the_schematics_value_and_says_the_board_is_behind() {
    let mut s = design();
    assert_eq!(bom(&mut s, &["Designator"], json!({}))["problems"], json!([]));
    set(&mut s, "R1", "Value", "22k");
    set(&mut s, "R1", "MPN", "NEW-22K");
    let t = bom(&mut s, &["Designator", "Value", "MPN"], json!({}));
    assert_eq!(cells(&t, "R1"), ["22k", "NEW-22K"]);
    let p = problem(&t, "board_differs");
    assert_eq!((p["severity"].as_str(), &p["parts"]), (Some("warning"), &json!(["R1"])), "{p}");
    assert!(p["details"][0].as_str().unwrap().contains("`10k` on the board but `22k` in the schematic"), "{p}");
    assert!(p["fix"].as_str().unwrap().contains("pcb.update_from_schematic"), "{p}");
    // The number of 10k it still has at the supplier is found too.
    assert!(problem(&t, "value_part_number")["details"][0].as_str().unwrap().contains("C98220"), "{t}");
    set(&mut s, "R1", "LCSC", "");
    assert!(t["warnings"].to_string().contains("R1"), "{t}");
    update(&mut s);
    assert_eq!(bom(&mut s, &["Designator"], json!({}))["problems"], json!([]));
}

#[test]
fn a_part_deleted_from_the_schematic_stops_the_export() {
    let mut s = design();
    delete(&mut s, "R2");
    let t = bom(&mut s, &["Designator"], json!({}));
    let p = problem(&t, "not_in_schematic");
    assert_eq!((p["severity"].as_str(), &p["parts"], t["errors"].as_u64()), (Some("error"), &json!(["R2"]), Some(1)), "{p}");
    let dir = scratch("gone");
    let pnp = s.run("reports.pick_place", json!({})).unwrap();
    assert_eq!(problem(&pnp, "not_in_schematic")["parts"], json!(["R2"]));
    for (id, mut p) in [
        ("reports.export_csv", json!({"path": dir.join("b.csv")})),
        ("reports.export_csv", json!({"path": dir.join("p.csv"), "report": "pick_place"})),
        ("reports.export_xlsx", json!({"path": dir.join("b.xlsx")})),
        ("outjob.run", json!({"job": job(&dir, None), "dir": dir})),
    ] {
        let e = s.run(id, p.clone()).unwrap_err().to_string();
        assert!(e.contains("R2") && e.contains("pcb.update_from_schematic") && e.contains("export_anyway"), "{id}: {e}");
        assert_eq!(std::fs::read_dir(&dir).unwrap().filter(|f| !f.as_ref().unwrap().file_name().to_string_lossy().ends_with("ccoutjob")).count(), 0, "{id}");
        p["export_anyway"] = json!(true);
        let r = s.run(id, p).unwrap();
        assert!(r["warnings"].to_string().contains("R2"), "{id}: {r}");
        for f in std::fs::read_dir(&dir).unwrap().map(|f| f.unwrap().path()) {
            if f.is_dir() { std::fs::remove_dir_all(f).unwrap() } else if f.extension().is_none_or(|x| x != "ccoutjob") { std::fs::remove_file(f).unwrap() }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    // One that only ever was on the board is named, and does not stop anything.
    for c in &mut s.project.boards[0].components {
        c.part = String::new();
    }
    let t = bom(&mut s, &["Designator"], json!({}));
    assert_eq!((problem(&t, "not_in_schematic")["severity"].as_str(), t["errors"].as_u64()), (Some("warning"), Some(0)), "{t}");
}

#[test]
fn a_variant_that_is_gone_stops_every_output() {
    let mut s = design();
    lite_without_r2(&mut s);
    let dir = scratch("renamed");
    let j = job(&dir, Some("Lite"));
    s.path = Some(dir.clone());
    let r = s.run("project.variant.rename", json!({"variant": "Lite", "name": "Basic"})).unwrap();
    assert!(r["warning"].as_str().unwrap().contains("j.ccoutjob"), "{r}");
    let gone = json!({"variant": "Lite", "path": dir.join("x.csv"), "board": 0});
    let table = json!({"variant": "Lite", "board": 0});
    let run = json!({"job": j, "dir": dir, "export_anyway": true});
    let xml = json!({"variant": "Lite", "path": dir.join("x.xml")});
    let xlsx = json!({"variant": "Lite", "path": dir.join("x.xlsx"), "export_anyway": true});
    for (id, p) in [("outjob.run", &run), ("reports.export_csv", &gone), ("reports.export_xlsx", &xlsx), ("reports.bill_of_materials", &table), ("reports.pick_place", &table), ("export.ipc2581", &xml), ("export.step", &xml)] {
        let e = s.run(id, p.clone()).unwrap_err().to_string();
        assert!(e.contains("Lite") && e.contains("Basic"), "{id}: {e}");
    }
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "nothing was written");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_part_number_is_read_under_the_names_libraries_give_it() {
    let mut s = design();
    for name in ["Manufacturer Part Number", "Manufacturer Part Number 1", "Manufacturer1 Part Number", "Mfr. Part #", "Part Number"] {
        part(&mut s, "R1", |c| {
            c.params.retain(|p| p.name == "Value");
            for (n, v) in [(name, "ACME-10K"), ("Manufacturer 1", "Acme"), ("Supplier 1", "Shop"), ("Supplier Part Number 1", "S-77")] {
                c.params.push(coppercraft_model::Param { name: n.into(), value: v.into() });
            }
        });
        s.project.boards[0].components.iter_mut().for_each(|c| c.params.clear());
        update(&mut s);
        let t = bom(&mut s, &["Designator", "MPN", "Manufacturer", "Supplier", "Supplier PN"], json!({}));
        assert_eq!(cells(&t, "R1"), ["ACME-10K", "Acme", "Shop", "S-77"], "{name}");
        let check = s.run("design.check", json!({})).unwrap();
        let mpn = check["checks"].as_array().unwrap().iter().find(|c| c["name"] == "mpn").unwrap();
        assert!(!mpn["details"].to_string().contains("R1"), "{name}: {mpn}");
    }
    // The maker's number, not the library's own, when a part has both.
    part(&mut s, "R1", |c| c.params.push(coppercraft_model::Param { name: "Manufacturer Part Number".into(), value: "REAL".into() }));
    update(&mut s);
    assert_eq!(cells(&bom(&mut s, &["Designator", "MPN"], json!({})), "R1"), ["REAL"]);
    // An MPN emptied by hand is empty.
    set(&mut s, "R1", "MPN", "");
    assert_eq!(cells(&bom(&mut s, &["Designator", "MPN"], json!({})), "R1"), [""]);
}

#[test]
fn an_alternate_never_has_the_originals_number_under_another_name() {
    let mut s = design();
    part(&mut s, "R1", |c| {
        for (n, v) in [("Manufacturer Part Number 1", "OLD-A"), ("Manufacturer 1", "OldCo"), ("Supplier 1", "OldShop"), ("Supplier Part Number 1", "OLD-S1"), ("Supplier Part Number 2", "OLD-S2"), ("Digikey PN", "OLD-DK")] {
            c.params.push(coppercraft_model::Param { name: n.into(), value: v.into() });
        }
    });
    update(&mut s);
    s.run("project.variant.add", json!({"name": "Lite"})).unwrap();
    s.run("project.variant.alternate", json!({"variant": "Lite", "designator": "R1", "part": "CAP-0603", "confirm_footprint": true})).unwrap();
    let columns = ["Designator", "MPN", "Manufacturer", "Supplier", "Supplier PN", "Manufacturer Part Number 1", "Supplier Part Number 2", "Digikey PN"];
    let t = bom(&mut s, &columns, json!({"variant": "Lite"}));
    assert!(!t["rows"].to_string().contains("OLD") && !t["rows"].to_string().contains("Old"), "{t}");
    // What the variant gives under such a name is the number.
    s.run("project.variant.set_param", json!({"variant": "Lite", "designator": "R1", "name": "Manufacturer Part Number", "value": "NEW-A"})).unwrap();
    assert_eq!(cells(&bom(&mut s, &["Designator", "MPN"], json!({"variant": "Lite"})), "R1"), ["NEW-A"]);
}

#[test]
fn exports_return_the_warnings_the_table_has() {
    let mut s = design();
    part(&mut s, "C1", |c| c.params.retain(|p| p.name != "MPN"));
    s.project.boards[0].components.iter_mut().for_each(|c| c.params.clear());
    update(&mut s);
    let dir = scratch("warn");
    let want = s.run("reports.bill_of_materials", json!({})).unwrap();
    assert!(want["warnings"].to_string().contains("no MPN: C1"), "{want}");
    for (id, file) in [("reports.export_csv", "b.csv"), ("reports.export_xlsx", "b.xlsx")] {
        let r = s.run(id, json!({"path": dir.join(file)})).unwrap();
        assert_eq!((&r["warnings"], &r["problems"]), (&want["warnings"], &want["problems"]), "{id}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_value_that_is_not_the_part_numbers_is_an_error() {
    let mut s = design();
    // The starter resistor's number is that of 10k.
    let mpn = cells(&bom(&mut s, &["Designator", "MPN"], json!({})), "R1").remove(0);
    assert!(!mpn.is_empty());
    set(&mut s, "R1", "Value", "4.7k");
    update(&mut s);
    let t = bom(&mut s, &["Designator"], json!({}));
    let p = problem(&t, "value_part_number");
    assert_eq!((p["severity"].as_str(), &p["parts"]), (Some("error"), &json!(["R1"])));
    let said = p["details"][0].as_str().unwrap();
    assert!(said.contains("4.7k") && said.contains(&mpn) && said.contains("10k"), "{said}");
    let check = s.run("design.check", json!({})).unwrap();
    let c = check["checks"].as_array().unwrap().iter().find(|c| c["name"] == "value_part_number").unwrap();
    assert_eq!((c["ok"].as_bool(), c["blocking"].as_bool()), (Some(false), Some(false)), "{c}");
    // The same value written another way is no difference.
    set(&mut s, "R1", "Value", "10K 1%");
    update(&mut s);
    assert_eq!(bom(&mut s, &["Designator"], json!({}))["problems"], json!([]));
}

#[test]
fn an_alternate_with_another_footprint_stops_the_export_until_confirmed() {
    let mut s = design();
    s.run("project.variant.add", json!({"name": "Lite"})).unwrap();
    s.run("project.variant.alternate", json!({"variant": "Lite", "designator": "R1", "part": "RES-0805"})).unwrap();
    let t = bom(&mut s, &["Designator"], json!({"variant": "Lite"}));
    let p = problem(&t, "alternate_footprint");
    assert_eq!((p["severity"].as_str(), &p["parts"]), (Some("error"), &json!(["R1"])), "{p}");
    assert!(p["fix"].as_str().unwrap().contains("confirm_footprint"), "{p}");
    assert!(!bom(&mut s, &["Designator"], json!({"variant": ""}))["problems"].to_string().contains("alternate"), "the base design has no alternate");
    s.run("project.variant.alternate", json!({"variant": "Lite", "designator": "R1", "part": "RES-0805", "confirm_footprint": true})).unwrap();
    let t = bom(&mut s, &["Designator"], json!({"variant": "Lite"}));
    assert_eq!(t["errors"], 0, "{t}");
    // It was that part that was confirmed, not the next.
    s.run("project.variant.alternate", json!({"variant": "Lite", "designator": "R1", "part": "RES-1206"})).unwrap();
    assert_eq!(bom(&mut s, &["Designator"], json!({"variant": "Lite"}))["errors"], 1);
}

#[test]
fn value_and_comment_each_show_their_own() {
    let mut s = design();
    set(&mut s, "R1", "Comment", "pull-up");
    set(&mut s, "R2", "Comment", "=Value");
    let t = bom(&mut s, &["Designator", "Value", "Comment"], json!({}));
    assert_eq!(cells(&t, "R1"), ["10k", "pull-up"]);
    assert_eq!(cells(&t, "R2"), ["10k", "10k"]);
    assert_eq!(cells(&t, "C1"), ["100n", "100n"], "the value stands in for no comment");
    part(&mut s, "R1", |c| c.params.retain(|p| p.name != "Value"));
    assert_eq!(cells(&bom(&mut s, &["Designator", "Value", "Comment"], json!({})), "R1"), ["pull-up", "pull-up"]);
    // Two values never share a line because they share a comment.
    set(&mut s, "R1", "Value", "22k");
    set(&mut s, "R2", "Comment", "pull-up");
    set(&mut s, "R1", "MPN", "");
    set(&mut s, "R2", "MPN", "");
    let t = s.run("reports.bill_of_materials", json!({"columns": ["Designator", "Value"]})).unwrap();
    assert_eq!((cells(&t, "R1"), cells(&t, "R2")), (vec!["22k".to_string()], vec!["10k".to_string()]));
    // A variant that changes the value does not leave the old one in the comment.
    set(&mut s, "R2", "Comment", "10k");
    s.run("project.variant.add", json!({"name": "Lite"})).unwrap();
    s.run("project.variant.set_param", json!({"variant": "Lite", "designator": "R2", "name": "Value", "value": "47k"})).unwrap();
    assert_eq!(cells(&bom(&mut s, &["Designator", "Value", "Comment"], json!({"variant": "Lite"})), "R2"), ["47k", "47k"]);
}

#[test]
fn a_field_left_only_on_the_board_is_said_where_the_bill_is() {
    let mut s = design();
    set(&mut s, "R1", "DNP", "yes");
    set(&mut s, "R2", "LCSC", "C1234");
    update(&mut s);
    // Deleted, not emptied: the board keeps both.
    for (d, name) in [("R1", "DNP"), ("R2", "LCSC")] {
        part(&mut s, d, |c| c.params.retain(|p| p.name != name));
    }
    update(&mut s);
    let t = bom(&mut s, &["Designator", "LCSC"], json!({}));
    let p = problem(&t, "only_on_board");
    assert_eq!((p["severity"].as_str(), &p["parts"]), (Some("warning"), &json!(["R1", "R2"])), "{p}");
    assert!(p["details"].to_string().contains("DNP yes") && p["details"].to_string().contains("LCSC C1234") && p["fix"].as_str().unwrap().contains("sch.set_param"), "{p}");
    let check = s.run("design.check", json!({})).unwrap();
    let c = check["checks"].as_array().unwrap().iter().find(|c| c["name"] == "only_on_board").unwrap();
    assert_eq!((c["count"].as_u64(), c["blocking"].as_bool()), (Some(2), Some(false)), "{c}");
    set(&mut s, "R1", "DNP", "");
    set(&mut s, "R2", "LCSC", "");
    let t = bom(&mut s, &["Designator", "LCSC"], json!({}));
    assert_eq!(cells(&t, "R1").len() + cells(&t, "R2").len(), 2);
    assert_eq!(cells(&t, "R2"), [""]);
}

#[test]
fn a_renamed_part_is_the_same_part_before_the_board_is_updated() {
    let mut s = design();
    part(&mut s, "R1", |c| c.designator = "R9".into());
    set(&mut s, "R9", "Value", "33k");
    let t = bom(&mut s, &["Designator", "Value"], json!({}));
    assert_eq!(cells(&t, "R1"), ["33k"], "the board still calls it R1");
    let p = problem(&t, "board_differs");
    assert!(p["details"].to_string().contains("R1 is called R9 in the schematic"), "{p}");
    assert!(!t["warnings"].to_string().contains("not on the board: R9"), "{t}");
}

#[test]
fn every_output_has_the_same_rows() {
    let mut s = design();
    set(&mut s, "R1", "Value", "22k");
    let dir = scratch("same");
    let columns = json!(["Designator", "Comment", "Description", "Footprint", "Quantity", "Manufacturer", "MPN", "Supplier", "Supplier PN"]);
    let t = s.run("reports.bill_of_materials", json!({"export_anyway": true})).unwrap();
    assert_eq!(t["columns"], columns, "nine columns when none are named");
    let csv = std::iter::once(&t["columns"]).chain(t["rows"].as_array().unwrap()).map(|r| r.as_array().unwrap().iter().map(|c| { let c = c.as_str().unwrap(); if c.contains(',') { format!("\"{c}\"") } else { c.to_string() } }).collect::<Vec<_>>().join(",") + "\n").collect::<String>();
    s.run("reports.export_csv", json!({"path": dir.join("b.csv"), "export_anyway": true})).unwrap();
    assert_eq!(std::fs::read_to_string(dir.join("b.csv")).unwrap(), csv);
    std::fs::write(dir.join("j.ccoutjob"), json!({"format": "ccoutjob 1", "name": "J", "containers": [{"name": "A", "folder": "out", "outputs": [{"name": "BOM", "kind": "bom", "settings": {"file": "bom.csv"}}]}]}).to_string()).unwrap();
    s.run("outjob.run", json!({"job": dir.join("j.ccoutjob"), "dir": dir, "export_anyway": true})).unwrap();
    assert_eq!(std::fs::read_to_string(dir.join("out/bom.csv")).unwrap(), csv);
    // Pick and place names the same parts with the same values.
    let pnp = s.run("reports.pick_place", json!({})).unwrap();
    assert_eq!(cells(&pnp, "R1")[0], "22k", "{pnp}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The same parts on a sheet that is used twice.
fn repeated() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s.run("sch.sheet.add", json!({"name": "Channel"})).unwrap();
    for (d, part, value, y) in [("R1", "RES-0603", "10k", "1000mil"), ("R2", "RES-0603", "10k", "2000mil"), ("C1", "CAP-0603", "100n", "3000mil")] {
        s.run("sch.place.part", json!({"sheet": 1, "part": part, "at": ["1000mil", y], "designator": d, "value": value})).unwrap();
    }
    for y in ["5000mil", "3000mil"] {
        s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["4000mil", y], "child_sheet": "Channel"})).unwrap();
    }
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "50mm"]})).unwrap();
    update(&mut s);
    s
}

#[test]
fn every_file_has_the_rows_of_the_table_flat_repeated_and_on_a_panel() {
    for (name, mut s, r1, r2, c1, panel) in [("flat", design(), "R1", "R2", "C1", false), ("repeated", repeated(), "R1.1", "R2.2", "C1.1", false), ("panel", design(), "R1", "R2", "C1", true)] {
        s.run("project.variant.add", json!({"name": "Lite", "active": true})).unwrap();
        s.run("project.variant.fit", json!({"variant": "Lite", "designators": [r2], "fitted": false})).unwrap();
        s.run("project.variant.set_param", json!({"variant": "Lite", "designator": c1, "name": "Value", "value": "220n"})).unwrap();
        for (n, v) in [("MPN", "INVENTED-220N"), ("LCSC", "C1")] {
            s.run("project.variant.set_param", json!({"variant": "Lite", "designator": c1, "name": n, "value": v})).unwrap();
        }
        s.run("project.variant.alternate", json!({"variant": "Lite", "designator": r1, "part": "RES-0603"})).unwrap();
        s.run("project.variant.set_param", json!({"variant": "Lite", "designator": r1, "name": "MPN", "value": "INVENTED-ALT"})).unwrap();
        let board = if panel { s.run("pcb.panel.new", json!({"board": 0, "cols": 2})).unwrap()["board"].as_u64().unwrap() } else { 0 };
        let dir = scratch(&format!("files-{name}"));
        let t = s.run("reports.bill_of_materials", json!({"board": board})).unwrap();
        let text = |r: &Value| r.as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_string()).collect::<Vec<_>>();
        let rows: Vec<Vec<String>> = t["rows"].as_array().unwrap().iter().map(text).collect();
        let bought: usize = rows.iter().map(|r| r[4].parse::<usize>().unwrap()).sum();
        assert_eq!(bought, match name { "flat" => 2, "repeated" => 5, _ => 4 }, "{name}: {t}");
        let find = |mpn: &str| rows.iter().find(|r| r[6] == mpn).unwrap_or_else(|| panic!("{name}: no {mpn} in {t}"));
        assert_eq!(find("INVENTED-220N")[1], "220n", "{name}");
        assert_eq!(find("INVENTED-ALT")[4], if panel { "2" } else { "1" }, "{name}");
        // Text files hold exactly the table.
        let tsv: String = std::iter::once(&t["columns"]).chain(t["rows"].as_array().unwrap()).map(|r| text(r).join("\t") + "\n").collect();
        let read = |f: &str| std::fs::read(dir.join(f)).unwrap();
        for (id, f) in [("reports.export_xlsx", "b.tsv"), ("reports.export_xlsx", "b.xlsx"), ("reports.export_csv", "b.csv"), ("export.pdf.bom", "b.pdf"), ("reports.export_xlsx", "c.pdf")] {
            let r = s.run(id, json!({"board": board, "path": dir.join(f)})).unwrap();
            assert_eq!((&r["rows"], &r["variant"], &r["warnings"], &r["problems"]), (&json!(rows.len()), &json!("Lite"), &t["warnings"], &t["problems"]), "{name}: {f}");
        }
        assert_eq!(String::from_utf8(read("b.tsv")).unwrap(), tsv, "{name}");
        let job = |format: &str| json!({"name": format, "kind": "bom", "settings": {"file": format!("bom.{format}"), "format": format}});
        let outputs = ["csv", "xlsx", "tsv", "pdf"].map(job);
        std::fs::write(dir.join("j.ccoutjob"), json!({"format": "ccoutjob 1", "name": "J", "containers": [{"name": "A", "folder": "out{board}", "outputs": outputs}]}).to_string()).unwrap();
        let ran = s.run("outjob.run", json!({"board": board, "job": dir.join("j.ccoutjob"), "dir": dir})).unwrap();
        let out = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).find(|p| p.is_dir()).unwrap_or_else(|| panic!("{ran}"));
        for f in ["csv", "xlsx", "tsv"] {
            assert!(std::fs::read(out.join(format!("bom.{f}"))).unwrap() == read(&format!("b.{f}")), "{name}: the job's {f} is not the exported one");
        }
        for pdf in [read("b.pdf"), read("c.pdf"), std::fs::read(out.join("bom.pdf")).unwrap()] {
            let pdf = coppercraft_render::pdf::text(&pdf);
            assert!(pdf.contains("(Bill of Materials: Lite) Tj"), "{name}: the title block names the variant");
            for c in rows.iter().flatten().flat_map(|c| c.split(' ')).filter(|c| !c.is_empty()) {
                let c = c.replace('(', "\\(").replace(')', "\\)");
                assert!(pdf.contains(&c), "{name}: {c} is not in the PDF");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn every_line_has_a_status_and_says_what_the_variant_changed() {
    let mut s = design();
    for (d, n, v) in [("R1", "MPN", "INVENTED-1"), ("R1", "Supplier PN", "S-1"), ("R2", "MPN", "INVENTED-2"), ("R2", "Supplier PN", "S-2"), ("C1", "MPN", "INVENTED-3")] {
        set(&mut s, d, n, v);
    }
    set(&mut s, "C1", "LCSC", "");
    update(&mut s);
    lite_without_r2(&mut s);
    s.run("project.variant.set_param", json!({"variant": "Lite", "designator": "R1", "name": "MPN", "value": "INVENTED-4"})).unwrap();
    let t = s.run("reports.bill_of_materials", json!({"include_not_fitted": true})).unwrap();
    assert_eq!(t["lines"], json!([
        {"number": 1, "parts": ["C1"], "fitted": true, "status": "warning", "problems": ["no_supplier_number"], "changed": []},
        {"number": 2, "parts": ["R1"], "fitted": true, "status": "ok", "problems": [], "changed": ["MPN"]},
        {"number": 3, "parts": ["R2"], "fitted": false, "status": "not_fitted", "problems": [], "changed": []},
    ]), "{t}");
    assert_eq!(t["rows"][2][4], "0", "none of a part left off is bought: {t}");
    // The number of a line stays when the ones left off are not listed.
    s.run("project.variant.fit", json!({"variant": "Lite", "designators": ["R2"], "fitted": true})).unwrap();
    s.run("project.variant.fit", json!({"variant": "Lite", "designators": ["R1"], "fitted": false})).unwrap();
    let t = s.run("reports.bill_of_materials", json!({})).unwrap();
    assert_eq!(t["lines"].as_array().unwrap().iter().map(|l| l["number"].as_u64().unwrap()).collect::<Vec<_>>(), [1, 3], "{t}");
    // A value that is not the part number's is an error on its line, and one line of two numbers a warning.
    s.run("project.variant.set_active", json!({"variant": null})).unwrap();
    set(&mut s, "R1", "MPN", "RC0603FR-0710KL");
    set(&mut s, "R1", "Supplier PN", "S-2");
    set(&mut s, "R1", "Value", "4.7k");
    set(&mut s, "R2", "Value", "4.7k");
    let t = s.run("reports.bill_of_materials", json!({"group_by": ["Comment"], "columns": ["Designator", "MPN"]})).unwrap();
    let line = t["lines"].as_array().unwrap().iter().find(|l| l["parts"] == json!(["R1", "R2"])).unwrap_or_else(|| panic!("{t}"));
    assert_eq!(line["status"], "error", "{t}");
    assert!(line["problems"].to_string().contains("several_part_numbers") && line["problems"].to_string().contains("value_part_number"), "{line}");
    assert_eq!(problem(&t, "several_part_numbers")["details"], json!(["R1, R2: INVENTED-2, RC0603FR-0710KL"]), "{t}");
    assert!(!t["problems"].to_string().contains("no_supplier_number"), "a bill without the column does not ask for it: {t}");
}

#[test]
fn a_star_placeholder_is_an_empty_value_and_a_missing_part_number() {
    let mut s = design();
    set(&mut s, "R1", "Value", "*");
    set(&mut s, "R1", "MPN", "*");
    update(&mut s);
    let t = bom(&mut s, &["Designator", "Value", "MPN"], json!({}));
    assert_eq!(cells(&t, "R1"), ["", ""], "{t}");
    assert!(problem(&t, "no_part_number")["parts"].as_array().unwrap().contains(&json!("R1")), "{t}");
    assert!(t["warnings"].to_string().contains("no Comment for R1"), "{t}");
}

#[test]
fn a_part_left_off_is_no_error_when_deleted_from_the_schematic() {
    let mut s = design();
    lite_without_r2(&mut s);
    delete(&mut s, "R2");
    let t = bom(&mut s, &["Designator"], json!({"variant": "Lite"}));
    assert!(!t["problems"].to_string().contains("not_in_schematic") && t["errors"] == 0, "R2 is not bought by Lite: {t}");
    let base = bom(&mut s, &["Designator"], json!({"variant": ""}));
    assert_eq!(problem(&base, "not_in_schematic")["parts"], json!(["R2"]), "{base}");
}

#[test]
fn a_no_bom_part_with_an_alternate_footprint_does_not_stop_the_bill() {
    let mut s = design();
    part(&mut s, "R1", |c| c.attrs.kind = sch::PartType::StandardNoBom);
    s.run("project.variant.add", json!({"name": "Lite"})).unwrap();
    s.run("project.variant.alternate", json!({"variant": "Lite", "designator": "R1", "part": "RES-0805"})).unwrap();
    let t = bom(&mut s, &["Designator"], json!({"variant": "Lite"}));
    assert!(!t["problems"].to_string().contains("alternate_footprint") && t["errors"] == 0, "R1 is not in the BOM: {t}");
}

#[test]
fn a_mechanical_part_not_on_the_board_is_still_in_the_bom() {
    let mut s = design();
    let placement = |s: &mut Session| s.run("reports.pick_place", json!({})).unwrap()["rows"].clone();
    let before = placement(&mut s);
    s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "4000mil"], "designator": "H1", "value": "heatsink"})).unwrap();
    part(&mut s, "H1", |c| c.footprints.clear());
    s.run("sch.component.not_on_board", json!({"designators": ["H1"], "type": "Mechanical"})).unwrap();
    set(&mut s, "H1", "MPN", "HEAT-1");
    let t = bom(&mut s, &["Designator", "Quantity", "MPN"], json!({}));
    assert_eq!(cells(&t, "H1"), ["1", "HEAT-1"], "{t}");
    assert_eq!(t["problems"], json!([]), "{t}");
    assert_eq!(placement(&mut s), before, "the pick and place file is unchanged");
    // The variant leaves it off as it does any other part.
    s.run("project.variant.add", json!({"name": "Lite"})).unwrap();
    s.run("project.variant.fit", json!({"variant": "Lite", "designators": ["H1"], "fitted": false})).unwrap();
    let lite = bom(&mut s, &["Designator", "Quantity", "MPN", "Fitted"], json!({"variant": "Lite", "include_not_fitted": true}));
    assert_eq!(cells(&lite, "H1"), ["0", "HEAT-1", "No"], "{lite}");
    assert_eq!(lite["not_fitted"], json!(["H1"]), "{lite}");
    assert_eq!(lite["problems"], json!([]), "{lite}");
    // A Standard part with no footprint is still named as not on the board.
    s.run("sch.component.not_on_board", json!({"designators": ["H1"], "clear": true})).unwrap();
    let plain = bom(&mut s, &["Designator", "MPN"], json!({}));
    assert!(plain["rows"].as_array().unwrap().iter().all(|r| r[0] != "H1"), "{plain}");
    assert_eq!(problem(&plain, "not_on_board")["parts"], json!(["H1"]), "{plain}");
}

#[test]
fn a_mechanical_part_on_the_board_is_listed_once() {
    let mut s = design();
    part(&mut s, "R2", |c| c.attrs.kind = sch::PartType::Mechanical);
    let t = bom(&mut s, &["Designator", "Quantity"], json!({}));
    assert_eq!(t["rows"].as_array().unwrap().iter().filter(|r| r[0] == "R2").count(), 1, "{t}");
    assert_eq!(cells(&t, "R2"), ["1"], "{t}");
}
