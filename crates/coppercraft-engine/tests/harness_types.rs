//! Built-in signal harness types: the standard table, listing them, defining one by name, adding
//! one with a connector, notes for entries outside a type, overbars, pairs and exports.

use coppercraft_engine::Session;
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, v).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn sheet() -> Session {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    s
}

fn temp(name: &str) -> std::path::PathBuf {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("coppercraft-harness-types-{name}-{}-{t}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const STANDARD: &[(&str, &[&str])] = &[
    ("I2C", &["SCL", "SDA"]),
    ("SPI", &["SCK", "MOSI", "MISO", "~{CS}"]),
    ("QSPI", &["SCK", "~{CS}", "IO0", "IO1", "IO2", "IO3"]),
    ("I2S", &["MCLK", "BCLK", "LRCLK", "DIN", "DOUT"]),
    ("UART", &["TX", "RX"]),
    ("UART with flow control", &["TX", "RX", "~{RTS}", "~{CTS}"]),
    ("SWD", &["SWDIO", "SWCLK", "SWO", "~{RESET}"]),
    ("JTAG", &["TCK", "TMS", "TDI", "TDO", "~{TRST}"]),
    ("CAN", &["CANH", "CANL"]),
    ("RS-485", &["A", "B"]),
    ("USB 2", &["D_P", "D_N"]),
    ("USB-C", &["VBUS", "D_P", "D_N", "CC1", "CC2"]),
    ("USB 3", &["D_P", "D_N", "SSTX_P", "SSTX_N", "SSRX_P", "SSRX_N"]),
    ("HDMI", &["D0_P", "D0_N", "D1_P", "D1_N", "D2_P", "D2_N", "CLK_P", "CLK_N", "SCL", "SDA", "CEC", "HPD"]),
    ("DisplayPort", &["ML0_P", "ML0_N", "ML1_P", "ML1_N", "ML2_P", "ML2_N", "ML3_P", "ML3_N", "AUX_P", "AUX_N", "HPD"]),
    ("MIPI 2 lanes", &["CLK_P", "CLK_N", "D0_P", "D0_N", "D1_P", "D1_N"]),
    ("MIPI 4 lanes", &["CLK_P", "CLK_N", "D0_P", "D0_N", "D1_P", "D1_N", "D2_P", "D2_N", "D3_P", "D3_N"]),
    ("SD card", &["CLK", "CMD", "D0", "D1", "D2", "D3", "CD"]),
    ("RMII", &["REF_CLK", "TX_EN", "TXD0", "TXD1", "CRS_DV", "RXD0", "RXD1", "MDC", "MDIO"]),
    ("Gigabit Ethernet pairs", &["TRD0_P", "TRD0_N", "TRD1_P", "TRD1_N", "TRD2_P", "TRD2_N", "TRD3_P", "TRD3_N"]),
    ("PCIe x1", &["TX_P", "TX_N", "RX_P", "RX_N", "REFCLK_P", "REFCLK_N", "~{PERST}", "~{CLKREQ}", "~{WAKE}"]),
];

fn built_in_types(s: &mut Session) -> Vec<(String, Vec<String>)> {
    let r = run(s, "sch.harness.types", json!({}));
    r["types"].as_array().unwrap().iter().filter(|t| t["built_in"] == json!(true)).map(|t| (t["name"].as_str().unwrap().to_string(), t["signals"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect())).collect()
}

#[test]
fn the_standard_harness_types_are_listed_with_their_signals() {
    let mut s = sheet();
    let got = built_in_types(&mut s);
    let expected: Vec<(String, Vec<String>)> = STANDARD.iter().map(|(n, sig)| ((*n).to_string(), sig.iter().map(|x| (*x).to_string()).collect())).collect();
    assert_eq!(got, expected);
}

#[test]
fn harness_types_lists_built_in_and_own_types_and_what_the_project_uses() {
    let mut s = sheet();
    run(&mut s, "sch.harness.type", json!({"name": "MYBUS", "signals": ["A", "B"]}));
    run(&mut s, "sch.place.harness_connector", json!({"sheet": 0, "at": ["1000mil", "2000mil"], "type": "MYBUS"}));
    run(&mut s, "sch.place.harness_connector", json!({"sheet": 0, "at": ["3000mil", "4000mil"], "type": "HDMI"}));
    let before = serde_json::to_value(&s.project).unwrap();
    let r = run(&mut s, "sch.harness.types", json!({}));
    assert_eq!(serde_json::to_value(&s.project).unwrap(), before, "listing changes nothing");
    assert_eq!(r["used"], json!(["HDMI", "MYBUS"]));
    let types = r["types"].as_array().unwrap();
    let mine = types.iter().find(|t| t["name"] == "MYBUS").unwrap();
    assert_eq!((mine["built_in"].clone(), mine["used"].clone(), mine["signals"].clone()), (json!(false), json!(true), json!(["A", "B"])));
    let hdmi = types.iter().find(|t| t["name"] == "HDMI" && t["built_in"] == json!(true)).unwrap();
    assert_eq!((hdmi["used"].clone(), hdmi["signals"][0].clone()), (json!(true), json!("D0_P")));
}

#[test]
fn harness_type_without_signals_takes_a_built_in_by_name_in_any_case() {
    let mut s = sheet();
    run(&mut s, "sch.harness.type", json!({"name": "spi"}));
    let t = s.project.harness_types.iter().find(|t| t.name == "SPI").expect("defined under its usual name");
    assert_eq!(t.signals, ["SCK", "MOSI", "MISO", "~{CS}"]);
    // With signals it is the command it was.
    run(&mut s, "sch.harness.type", json!({"name": "SPI", "signals": ["A", "B"]}));
    assert_eq!(s.project.harness_types.iter().find(|t| t.name == "SPI").unwrap().signals, ["A", "B"]);
    let before = s.project.clone();
    let e = s.run("sch.harness.type", json!({"name": "HDM"})).unwrap_err().to_string();
    assert!(e.contains("HDMI") && e.contains("sch.harness.type") && e.contains("sch.harness.types"), "{e}");
    assert_eq!(s.project, before, "a refused name changes nothing");
}

#[test]
fn placing_a_built_in_connector_adds_its_type_and_undo_takes_both_away() {
    let mut s = sheet();
    let r = run(&mut s, "sch.place.harness_connector", json!({"sheet": 0, "at": ["1000mil", "2000mil"], "type": "HDMI"}));
    assert_eq!(r["entries"], json!(12));
    assert!(s.project.harness_types.iter().any(|t| t.name == "HDMI" && t.signals.len() == 12));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.project.harness_types.is_empty() && s.project.sheets[0].items.is_empty(), "one undo takes both away");
    // A project type of that name is kept, and entries may be part of a built-in's signals.
    run(&mut s, "sch.harness.type", json!({"name": "HDMI", "signals": ["MINE"]}));
    let r = run(&mut s, "sch.place.harness_connector", json!({"sheet": 0, "at": ["1000mil", "2000mil"], "type": "HDMI"}));
    assert_eq!(r["entries"], json!(1));
    assert_eq!(s.project.harness_types.iter().find(|t| t.name == "HDMI").unwrap().signals, ["MINE"]);
    let mut fresh = sheet();
    let r = run(&mut fresh, "sch.place.harness_connector", json!({"sheet": 0, "at": ["1000mil", "2000mil"], "type": "HDMI", "entries": ["D0_P", "D0_N"]}));
    assert_eq!(r["entries"], json!(2));
    assert_eq!(fresh.project.harness_types.iter().find(|t| t.name == "HDMI").unwrap().signals.len(), 12, "built-in signals are added");
}

#[test]
fn a_type_name_in_other_capitals_is_the_same_type_and_own_names_make_an_own_type() {
    let mut s = sheet();
    for (y, name) in [("2000mil", "hdmi"), ("6000mil", "Hdmi")] {
        run(&mut s, "sch.place.harness_connector", json!({"sheet": 0, "at": ["1000mil", y], "type": name}));
    }
    assert_eq!(s.project.harness_types.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["HDMI"]);
    assert_eq!(run(&mut s, "sch.harness.types", json!({}))["used"], json!(["HDMI"]));
    // CS without a bar is not the built-in's ~{CS}: these entries are the type, as before.
    run(&mut s, "sch.place.harness_connector", json!({"sheet": 0, "at": ["5000mil", "2000mil"], "type": "SPI", "entries": ["SCK", "CS"]}));
    assert_eq!(s.project.harness_types.iter().find(|t| t.name == "SPI").unwrap().signals, ["SCK", "CS"]);
    let listed = run(&mut s, "sch.harness.types", json!({}));
    let spi: Vec<&Value> = listed["types"].as_array().unwrap().iter().filter(|t| t["name"] == "SPI").collect();
    assert_eq!((spi.len(), &spi[0]["built_in"]), (1, &json!(false)), "{listed}");
}

#[test]
fn no_built_in_type_name_breaks_the_rules_for_type_names() {
    assert!(STANDARD.iter().all(|(n, _)| !n.contains(['[', ']', '{', '}', '.', ':'])));
}

#[test]
fn an_entry_outside_the_type_is_added_with_a_note_of_unused_signals() {
    let mut s = sheet();
    run(&mut s, "sch.harness.type", json!({"name": "SPI"}));
    let a = run(&mut s, "sch.place.harness_connector", json!({"sheet": 0, "at": ["1000mil", "2000mil"], "type": "SPI", "entries": ["SCK", "MOSI"]}));
    let r = run(&mut s, "sch.place.harness_entry", json!({"sheet": 0, "id": a["id"], "name": "IRQ"}));
    let note = r["note"].as_str().unwrap_or_default();
    assert!(note.contains("IRQ") && note.contains("MISO") && note.contains("~{CS}") && !note.contains("MOSI"), "{r}");
    let ok = run(&mut s, "sch.place.harness_entry", json!({"sheet": 0, "id": a["id"], "name": "MISO"}));
    assert!(ok.get("note").is_none(), "{ok}");
    let b = run(&mut s, "sch.place.harness_connector", json!({"sheet": 0, "at": ["3000mil", "2000mil"], "type": "SPI", "side": "left", "entries": ["SCK"]}));
    let r = run(&mut s, "sch.set_property", json!({"sheet": 0, "id": b["id"], "name": "rename_entry", "value": ["SCK", "FOO"]}));
    let note = r["note"].as_str().unwrap_or_default();
    assert!(note.contains("FOO") && note.contains("MOSI") && note.contains("MISO") && note.contains("~{CS}"), "{r}");
    let r = run(&mut s, "sch.set_property", json!({"sheet": 0, "id": b["id"], "name": "rename_entry", "value": ["FOO", "SCK"]}));
    assert!(r.get("note").is_none(), "{r}");
}

#[test]
fn a_barred_harness_signal_draws_its_bar_and_its_address_label_joins_it() {
    // The bar over ~{CS} is drawn in the sheet picture, the PDF and the screenshot.
    let project = |name: &str| {
        let mut s = sheet();
        run(&mut s, "sch.place.harness_connector", json!({"sheet": 0, "at": ["1000mil", "2000mil"], "type": "SPI", "entries": [name]}));
        s
    };
    let (barred, plain) = (project("~{CS}"), project("CS"));
    let png = |s: &Session| coppercraft_render::sheet_png(&s.project, 0, 1200).unwrap();
    let (bp, pp) = (png(&barred), png(&plain));
    assert!(bp.starts_with(b"\x89PNG\r\n\x1a\n") && bp != pp, "the bar changes the screenshot");
    let dir = temp("bar");
    let pdf = |s: &mut Session, file: &str| {
        let path = dir.join(file);
        run(s, "export.pdf.schematic", json!({"path": path}));
        coppercraft_render::pdf::text(&std::fs::read(path).unwrap())
    };
    let (mut barred, mut plain) = (barred, plain);
    let (bpdf, ppdf) = (pdf(&mut barred, "barred.pdf"), pdf(&mut plain, "plain.pdf"));
    assert!(bpdf.contains("(CS)") && !bpdf.contains("~{CS}"), "the words are CS, without markup");
    assert_eq!(bpdf.matches(" S Q\n").count(), ppdf.matches(" S Q\n").count() + 1, "one more stroke: the bar");
    // SPI0.~{CS} as a net label joins the ~{CS} entry of the harness SPI0.
    let mut s = sheet();
    let c = run(&mut s, "sch.place.harness_connector", json!({"sheet": 0, "at": ["1000mil", "4000mil"], "type": "SPI", "entries": ["~{CS}"]}));
    let xy = |p: &Value, right: i64| json!([p["x"].as_i64().unwrap() + right, p["y"]]);
    let at = xy(&c["entry_points"][0]["at"], 0);
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "2000mil"], "designator": "R1"}));
    run(&mut s, "sch.connect", json!({"from": "R1.1", "to": at}));
    let (exit, exit2) = (xy(&c["exit"], 0), xy(&c["exit"], 500 * 25_400));
    run(&mut s, "sch.place.signal_harness", json!({"sheet": 0, "points": [exit, exit2], "name": "SPI0"}));
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["5000mil", "2000mil"], "designator": "R2"}));
    run(&mut s, "sch.place.wire", json!({"sheet": 0, "points": [["5200mil", "2000mil"], ["5600mil", "2000mil"]]}));
    run(&mut s, "sch.place.net_label", json!({"sheet": 0, "at": ["5400mil", "2000mil"], "text": "SPI0.~{CS}"}));
    let n = coppercraft_connect::netlist(&s.project);
    assert!(n.net_of("R1", "1").is_some());
    assert_eq!(n.net_of("R1", "1"), n.net_of("R2", "2"), "{n:#?}");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn p_n_pairs_inside_a_harness_are_found_as_differential_pairs() {
    let mut s = sheet();
    run(&mut s, "sch.place.harness_connector", json!({"sheet": 0, "at": ["1000mil", "4000mil"], "type": "HDMI", "entries": ["D0_P", "D0_N"]}));
    for (des, y, sig) in [("R1", "3800mil", "D0_P"), ("R2", "3600mil", "D0_N")] {
        run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["4000mil", y], "designator": des}));
        let p = if y == "3800mil" { ["1000mil", "3800mil"] } else { ["1000mil", "3600mil"] };
        let to = if y == "3800mil" { ["3800mil", "3800mil"] } else { ["3800mil", "3600mil"] };
        run(&mut s, "sch.place.wire", json!({"sheet": 0, "points": [p, to]}));
        run(&mut s, "sch.place.net_label", json!({"sheet": 0, "at": ["2000mil", y], "text": format!("HDMI0.{sig}")}));
    }
    run(&mut s, "sch.place.signal_harness", json!({"sheet": 0, "points": [["2000mil", "3700mil"], ["2600mil", "3700mil"]], "name": "HDMI0"}));
    run(&mut s, "pcb.board.add", json!({"name": "B"}));
    run(&mut s, "pcb.outline.rect", json!({"board": 0, "a": ["0mm", "0mm"], "b": ["60mm", "20mm"]}));
    run(&mut s, "pcb.update_from_schematic", json!({"board": 0}));
    let b = &s.project.boards[0];
    let net = |id: coppercraft_model::pcb::NetId| b.nets[id.0 as usize].name.as_str();
    let pairs = coppercraft_model::pairs::diff_pairs(b);
    assert!(pairs.iter().any(|p| p.name == "HDMI0.D0" && net(p.pos) == "HDMI0.D0_P" && net(p.neg) == "HDMI0.D0_N"), "{pairs:?}");
}

#[test]
fn every_built_in_type_exports_to_altium_and_kicad() {
    let dir = temp("exports");
    for (k, (name, signals)) in STANDARD.iter().enumerate() {
        let mut s = sheet();
        let r = run(&mut s, "sch.place.harness_connector", json!({"sheet": 0, "at": ["1000mil", "2000mil"], "type": name}));
        assert_eq!(r["entries"], json!(signals.len()), "{name}");
        let altium = dir.join(format!("{k}/altium"));
        let out = run(&mut s, "export.altium", json!({"dir": &altium, "new_files": true}));
        let prj = out["files"].as_array().unwrap().iter().find_map(Value::as_str).filter(|f| f.ends_with(".PrjPcb")).expect("project file").to_string();
        let mut back = coppercraft_engine::session();
        run(&mut back, "project.import_altium", json!({"path": altium.join(prj)}));
        let got: Vec<String> = back.project.sheets[0].items.iter().find_map(|i| match &i.kind {
            coppercraft_model::sch::Kind::HarnessConnector(c) if c.type_name == *name => Some(c.entries.iter().map(|e| e.name.clone()).collect()),
            _ => None,
        }).unwrap_or_else(|| panic!("{name}: no connector came back"));
        assert_eq!(got, signals.iter().map(|s| (*s).to_string()).collect::<Vec<_>>(), "{name}: Altium");
        let kicad = dir.join(format!("{k}/kicad"));
        let r = run(&mut s, "export.kicad", json!({"dir": &kicad, "name": "T"}));
        assert!(kicad.join(r["project"].as_str().unwrap()).is_file(), "{name}: KiCad");
    }
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_new_type_keeps_the_harness_line_joined_and_straight() {
    use coppercraft_model::sch::Kind;
    let mut s = sheet();
    let c = run(&mut s, "sch.place.harness_connector", json!({"sheet": 0, "at": ["1000mil", "6000mil"], "type": "SPI"}));
    let (x, y) = (c["exit"]["x"].as_i64().unwrap(), c["exit"]["y"].as_i64().unwrap());
    run(&mut s, "sch.place.signal_harness", json!({"sheet": 0, "points": [[x, y], [x + 1000 * 25_400, y]], "name": "BUS0"}));
    let id = c["id"].as_u64().unwrap();
    run(&mut s, "sch.set_property", json!({"sheet": 0, "id": id, "name": "type", "value": "HDMI"}));
    let items = &s.project.sheets[0].items;
    let exit = items.iter().find_map(|i| if let Kind::HarnessConnector(c) = &i.kind { Some(coppercraft_connect::harness::exit_point(c)) } else { None }).unwrap();
    let line = items.iter().find_map(|i| if let Kind::SignalHarness { points, .. } = &i.kind { Some(points.clone()) } else { None }).unwrap();
    assert_ne!(exit.y, y, "the connector grew");
    assert_eq!(line[0], exit, "the line still meets the connector");
    assert_eq!((line[line.len() - 1].x, line[line.len() - 1].y), (x + 1000 * 25_400, y), "its far end stays");
    assert!(line.windows(2).all(|w| (w[0].x == w[1].x) != (w[0].y == w[1].y)), "no slanted or empty piece: {line:?}");
}

#[test]
fn picking_the_same_type_again_adds_nothing() {
    let mut s = sheet();
    let id = run(&mut s, "sch.place.harness_connector", json!({"sheet": 0, "at": ["1000mil", "4000mil"], "type": "SPI", "entries": ["SCK"]}))["id"].as_u64().unwrap();
    let before = s.project.sheets[0].items.clone();
    run(&mut s, "sch.set_property", json!({"sheet": 0, "id": id, "name": "type", "value": "spi"}));
    assert_eq!(s.project.sheets[0].items, before);
}
