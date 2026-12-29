//! The Raspberry Pi Compute Module 5 placed from the generated standard library: its 200 numbered
//! pins map one-to-one to the pads, its four NPTH mounting holes and keepouts come with the
//! footprint, and ERC and DRC tell its deliberately open pins apart from a bad footprint or short.
//!
//! `COPPERCRAFT_CM5_RENDER_DIR=dir` keeps the synthetic symbol and carrier footprint PNGs for
//! visual review (otherwise they go to the test's scratch folder). The part stays unverified.

use coppercraft_engine::Session;
use coppercraft_model::geom::{mm, pt};
use coppercraft_model::pcb::{self, Layer};
use coppercraft_model::sch;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, v.clone()).unwrap_or_else(|e| panic!("{id} {v}: {e}"))
}

fn sheet_part<'a>(s: &'a Session, designator: &str) -> &'a sch::Component {
    s.project.sheets.iter().flat_map(|sh| &sh.items).find_map(|item| match &item.kind {
        sch::Kind::Component(c) if c.designator == designator => Some(c),
        _ => None,
    }).unwrap_or_else(|| panic!("no schematic part {designator}"))
}

fn board_part<'a>(s: &'a Session, designator: &str) -> &'a pcb::Component {
    s.project.boards[0].components.iter().find(|c| c.designator == designator).unwrap_or_else(|| panic!("no board part {designator}"))
}

fn check_cm5(s: &Session) {
    let sheet = sheet_part(s, "U1");
    assert_eq!(sheet.lib_ref, "RASPBERRY-PI-CM5");
    assert_eq!(sheet.symbol.pins.len(), 200);
    let mut pin_numbers = BTreeSet::new();
    for pin in &sheet.symbol.pins {
        let n: u16 = pin.number.parse().unwrap_or_else(|_| panic!("pin number `{}` is not numeric", pin.number));
        assert!((1..=200).contains(&n), "pin {n} is outside 1..=200");
        assert!(pin_numbers.insert(n), "pin {n} appears twice");
    }
    assert_eq!(pin_numbers.len(), 200);
    for (number, name) in [("1", "GND"), ("16", "Fan_Tacho"), ("19", "Fan_PWM"), ("200", "HDMI0_SCL")] {
        assert_eq!(sheet.symbol.pins.iter().find(|p| p.number == number).map(|p| p.name.as_str()), Some(name), "pin {number} name");
    }
    assert_eq!(coppercraft_model::param(&sheet.params, "Verified"), Some("no"));

    let component = board_part(s, "U1");
    assert_eq!(component.footprint.name, "RaspberryPi_CM5");
    assert_eq!(coppercraft_model::param(&component.params, "Verified"), Some("no"));
    let mut numbered: BTreeMap<u16, &pcb::Pad> = BTreeMap::new();
    let mut holes: Vec<&pcb::Pad> = Vec::new();
    let mut pads = 0usize;
    for item in &component.footprint.items {
        let pcb::Kind::Pad(pad) = &item.kind else { continue };
        pads += 1;
        if pad.name.is_empty() {
            holes.push(pad);
        } else {
            let n: u16 = pad.name.parse().unwrap_or_else(|_| panic!("pad name `{}` is not numeric", pad.name));
            assert!((1..=200).contains(&n), "pad {n} is outside 1..=200");
            assert!(numbered.insert(n, pad).is_none(), "pad {n} appears twice");
            assert_eq!(pad.layer, Layer::Copper(0), "numbered pad {n} is on top copper");
            assert!(pad.hole.is_none(), "numbered pad {n} is SMD");
        }
    }
    assert_eq!(pads, 204, "200 numbered SMD pads and 4 NPTH mounting holes");
    let pad_numbers: BTreeSet<u16> = numbered.keys().copied().collect();
    assert_eq!(pad_numbers, pin_numbers, "every numbered pin has its own pad and no pad is extra");

    assert_eq!(holes.len(), 4, "four NPTH mounting holes");
    let mut hole_at: Vec<(i64, i64)> = holes.iter().map(|p| (p.at.x, p.at.y)).collect();
    hole_at.sort_unstable();
    let mut want_at = Vec::new();
    for x in [0.0, 33.0] {
        for y in [0.0, 48.0] {
            want_at.push((mm(x), mm(y)));
        }
    }
    want_at.sort_unstable();
    assert_eq!(hole_at, want_at, "mounting holes at the four footprint corners");
    for hole in &holes {
        assert_eq!(hole.layer, Layer::MultiLayer);
        assert_eq!(hole.size, pt(mm(2.7), mm(2.7)));
        let drill = hole.hole.as_ref().unwrap_or_else(|| panic!("mounting hole has no drill"));
        assert!(!drill.plated, "mounting hole is NPTH");
        assert_eq!(drill.diameter, mm(2.7));
        assert!(drill.slot.is_none());
    }
    let keepouts = component.footprint.items.iter().filter(|i| matches!(&i.kind, pcb::Kind::Region { layer: Layer::KeepOut, kind: pcb::RegionKind::KeepOut, .. })).count();
    assert_eq!(keepouts, 4, "one all-copper keepout round each mounting hole");
}

fn check_erc(s: &mut Session) {
    let erc = run(s, "sch.erc", json!({}));
    let violations = erc["violations"].as_array().unwrap_or_else(|| panic!("sch.erc returned no violations array: {erc:#}"));
    assert_eq!(erc["errors"], 0, "open pins are warnings, not errors: {erc:#}");
    assert_eq!(violations.len(), 77, "the default matrix reports the 59 supply pins and 18 input pins: {erc:#}");
    assert!(violations.iter().all(|v| v["kind"] == "unconnected_pin"), "only deliberately open pins are reported: {erc:#}");
    assert!(violations.iter().all(|v| v["severity"] == "warning"), "{erc:#}");
    let pin_id = |n: &str| format!("U1.{n}");
    let reported: BTreeSet<String> = violations.iter().filter_map(|v| v["items"][0]["pin"].as_str().map(String::from)).collect();
    assert!(reported.iter().all(|p| p.starts_with("U1.")), "reported pin identities are qualified by U1: {erc:#}");
    let expected: BTreeSet<String> = sheet_part(s, "U1").symbol.pins.iter().filter(|p| matches!(p.electrical, sch::PinType::Power | sch::PinType::Input)).map(|p| pin_id(&p.number)).collect();
    assert_eq!(expected.len(), 77, "59 Power pins and 18 Input pins");
    assert_eq!(reported, expected, "every supply and input pin is open; no other pin is reported by the default matrix");
    for quiet_pin in ["19", "24", "84"] {
        assert!(!reported.contains(&pin_id(quiet_pin)), "pin {quiet_pin} is open on purpose and its type is quiet by default");
    }

    // All 200 pins are intentionally open: the default matrix reports 77 and keeps 123 quiet.
    let all = run(s, "sch.erc", json!({"show_not_reported": true}));
    let pins_of = |list: &Value| -> BTreeSet<String> {
        list.as_array().into_iter().flatten().filter(|v| v["kind"] == "unconnected_pin").filter_map(|v| v["items"][0]["pin"].as_str().map(String::from)).collect()
    };
    let loud = pins_of(&all["violations"]);
    let quiet = pins_of(&all["not_reported"]);
    assert_eq!(loud, expected);
    assert_eq!(quiet.len(), 123, "passive, IO, output, open-collector and power-output pins are open and quiet by default");
    assert!(loud.is_disjoint(&quiet));
    let every: BTreeSet<String> = loud.union(&quiet).cloned().collect();
    assert_eq!(every, (1..=200u16).map(|n| pin_id(&n.to_string())).collect(), "all 200 pins are deliberately unconnected");
    let invalid = all["violations"].as_array().unwrap().iter().chain(all["not_reported"].as_array().unwrap()).filter(|v| v["kind"] == "invalid_pin_mapping").count();
    assert_eq!(invalid, 0, "no pin is missing a pad: {all:#}");
}

fn check_drc(s: &mut Session) {
    let drc = run(s, "pcb.drc", json!({"board": 0, "limit": 0}));
    assert_eq!(drc["count"], 0, "the synthetic carrier is DRC-clean; open pins are an ERC matter, not shorts: {drc:#}");
    assert_eq!(drc["errors"], 0, "{drc:#}");
    for kind in ["short", "clearance", "unrouted", "edge_clearance", "keep_out", "no_net", "component_off_board", "silk_to_solder_mask", "silk_to_silk", "mask_sliver", "hole_to_hole", "component_clearance"] {
        assert_eq!(drc["kinds"][kind].as_u64().unwrap_or(0), 0, "unexpected {kind} violation: {drc:#}");
    }
}

#[test]
fn cm5_placement_from_the_generated_library_maps_200_pins_and_4_npth() {
    let scratch = tempfile::Builder::new().prefix("coppercraft-cm5-placement-").tempdir().unwrap();
    let render_dir = std::env::var_os("COPPERCRAFT_CM5_RENDER_DIR").filter(|v| !v.is_empty()).map(std::path::PathBuf::from).unwrap_or_else(|| scratch.path().to_path_buf());
    std::fs::create_dir_all(&render_dir).unwrap();

    let mut s = coppercraft_engine::session();
    let std_dir = scratch.path().join("standard-library");
    let generated = run(&mut s, "library.generate.standard", json!({"out": &std_dir, "only": ["modules/"]}));
    assert_eq!(generated["manifest"]["files"][0]["path"].as_str(), Some("modules/raspberry_pi.cclib"));
    assert_eq!(generated["parts"], 1, "{generated:#}");
    let library_file = std_dir.join("modules/raspberry_pi.cclib");
    assert!(library_file.is_file());
    let added = run(&mut s, "library.add", json!({"path": &library_file}));
    assert_eq!(added["name"].as_str(), Some("raspberry_pi"));
    assert_eq!(added["parts"], 1, "{added:#}");
    assert_eq!(s.part_source("RASPBERRY-PI-CM5"), "raspberry_pi");

    let hits = run(&mut s, "library.search", json!({"query": "CM5", "trust": "unverified", "pins": true, "limit": 10}));
    let hits = hits.as_array().unwrap_or_else(|| panic!("library.search did not return a list: {hits:#}"));
    let found = hits.iter().find(|p| p["id"] == "RASPBERRY-PI-CM5").unwrap_or_else(|| panic!("CM5 is not in the generated library: {hits:?}"));
    assert_eq!(found["manufacturer"].as_str(), Some("Raspberry Pi"));
    assert_eq!(found["mpn"].as_str(), Some(""));
    assert_eq!(found["trust"].as_str(), Some("no"));
    assert_eq!(found["footprint"].as_str(), Some("RaspberryPi_CM5"));
    assert_eq!(found["source"].as_str(), Some("raspberry_pi"));
    assert_eq!(found["pins"].as_array().map(|p| p.len()), Some(200));
    let part = s.library.get("RASPBERRY-PI-CM5").expect("CM5 in the loaded library");
    assert_eq!(part.trust(), coppercraft_parts::Trust::Unverified);
    assert!(part.verified.is_none() && part.checked_against.is_empty());
    assert_eq!(part.footprint_source.as_ref().and_then(|src| src["verified"].as_bool()), Some(false));

    run(&mut s, "sch.sheet.add", json!({"name": "CM5"}));
    let sheet = run(&mut s, "sch.sheet.set", json!({"sheet": 0, "size": "A2", "orientation": "landscape"}));
    assert_eq!((sheet["paper"].as_str(), sheet["orientation"].as_str()), (Some("A2"), Some("landscape")));
    let placed = run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RASPBERRY-PI-CM5", "at": ["270mm", "210mm"], "designator": "U1"}));
    assert_eq!(placed["designator"].as_str(), Some("U1"));
    assert_eq!(placed["pins"].as_array().map(|p| p.len()), Some(200));

    run(&mut s, "pcb.board.add", json!({"name": "CM5 Carrier"}));
    run(&mut s, "pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["60mm", "70mm"]}));
    let updated = run(&mut s, "pcb.update_from_schematic", json!({"board": 0}));
    assert_eq!(updated["added"], json!(["U1"]));
    assert_eq!(updated["no_footprint"], json!([]));
    assert!(!updated["warnings"].to_string().contains("no pad"), "{updated:#}");
    run(&mut s, "pcb.component.place", json!({"board": 0, "designator": "U1", "at": ["10mm", "10mm"]}));
    assert_eq!(board_part(&s, "U1").placement.at, pt(mm(10.0), mm(10.0)));

    check_cm5(&s);
    check_erc(&mut s);
    check_drc(&mut s);

    // The same PNG renderers the screenshot command draws with: a sheet and a board.
    let symbol_png = coppercraft_render::sheet_png(&s.project, 0, 2000).unwrap();
    assert!(symbol_png.starts_with(b"\x89PNG\r\n\x1a\n"), "symbol screenshot is a PNG");
    let symbol_path = render_dir.join("cm5-symbol.png");
    std::fs::write(&symbol_path, &symbol_png).unwrap();
    let footprint_png = coppercraft_render::board_png(&s.project.boards[0], None, 2000).unwrap();
    assert!(footprint_png.starts_with(b"\x89PNG\r\n\x1a\n"), "carrier footprint screenshot is a PNG");
    let footprint_path = render_dir.join("cm5-carrier-footprint.png");
    std::fs::write(&footprint_path, &footprint_png).unwrap();
    assert!(symbol_path.is_file() && footprint_path.is_file());

    let project_path = scratch.path().join("cm5-placement.ccprj");
    run(&mut s, "project.save", json!({"path": &project_path}));
    let saved: Vec<String> = std::fs::read_dir(scratch.path()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(saved.iter().any(|f| f.ends_with(".ccsch")), "schematic file saved: {saved:?}");
    assert!(saved.iter().any(|f| f.ends_with(".ccpcb")), "PCB file saved: {saved:?}");
    let own_lib = scratch.path().join("cm5-placement.cclib");
    let saved_part = coppercraft_parts::cclib::load(&own_lib).unwrap().into_iter().find(|p| p.id == "RASPBERRY-PI-CM5").expect("CM5 in the saved project library");
    assert_eq!(saved_part.trust(), coppercraft_parts::Trust::Unverified);
    assert!(saved_part.verified.is_none() && saved_part.checked_against.is_empty());

    let mut reopened = coppercraft_engine::session();
    let opened = run(&mut reopened, "project.open", json!({"path": &project_path}));
    assert!(opened.get("warnings").is_none_or(|w| w.as_array().is_some_and(|a| a.is_empty())), "{opened:#}");
    assert_eq!(sheet_part(&reopened, "U1").placement, sheet_part(&s, "U1").placement);
    assert_eq!(board_part(&reopened, "U1").placement, board_part(&s, "U1").placement);
    check_cm5(&reopened);
    check_erc(&mut reopened);
    check_drc(&mut reopened);
    let reopen_part = reopened.library.get("RASPBERRY-PI-CM5").expect("CM5 after reopening");
    assert_eq!(reopen_part.trust(), coppercraft_parts::Trust::Unverified);
    assert!(reopen_part.verified.is_none());
}
