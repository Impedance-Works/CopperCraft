//! examples/rp2040-min: a 2-layer RP2040 board built from real parts (USB-C, ESD, LDO, QSPI flash,
//! crystal, buttons, SWD header), routed with pcb commands and a GND pour on both layers. DRC is
//! clean, no check blocks the release and the fab zip opens. The crystal and its load caps are the
//! ones Raspberry Pi's "Hardware design with RP2040" uses (ABM8-272-T3 with 15 pF and 1k).

use coppercraft_model::pcb::Kind;
use coppercraft_outjob::PnpSettings;
use serde_json::{Value, json};

#[test]
fn rp2040_min_example_is_clean_and_exports() {
    let script: Value = serde_json::from_str(include_str!("../../../examples/rp2040-min/design.json")).unwrap();
    let dir = std::env::temp_dir().join(format!("coppercraft-rp2040-min-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut steps: Vec<Value> = script.as_array().unwrap().clone();
    for c in steps.iter_mut().filter(|c| c["command"] == "project.save") {
        c["params"]["path"] = json!(dir.join("rp2040-min.ccprj"));
    }
    let at = steps.iter().position(|c| c["command"] == "project.save").unwrap();
    let mut s = coppercraft_engine::session();
    s.run_script(&Value::Array(steps[..at].to_vec())).unwrap();

    let st = s.run("pcb.stackup", json!({"board": 0})).unwrap();
    assert_eq!(st["copper_layers"], 2, "{st:#}");
    let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
    assert_eq!(drc["violations"].as_array().map(|v| v.len()), Some(0), "{drc:#}");

    let erc = s.run("sch.erc", json!({})).unwrap();
    assert_eq!(erc["errors"], 0, "{erc:#}");
    assert!(!erc["violations"].as_array().unwrap().iter().any(|v| v["kind"] == "pin_conflict" || v["kind"] == "power_without_source"), "{erc:#}");

    let r = s.run("design.check", json!({"board": 0})).unwrap();
    let failing: Vec<(&str, bool)> = r["checks"].as_array().unwrap().iter().filter(|c| c["ok"] == false).map(|c| (c["name"].as_str().unwrap(), c["blocking"] == true)).collect();
    let blocking: Vec<&str> = failing.iter().filter(|f| f.1).map(|f| f.0).collect();
    assert_eq!(blocking, [""; 0], "{r:#}");
    let unrouted = r["checks"].as_array().unwrap().iter().find(|c| c["name"] == "unrouted").unwrap();
    assert_eq!(unrouted["count"], 0, "{unrouted:#}");
    let designators = r["checks"].as_array().unwrap().iter().find(|c| c["name"] == "designators").unwrap();
    assert_eq!(designators["ok"], true, "{designators:#}");

    // The measured 270 is for a footprint with pin 1 at the top of the left side, counter-clockwise.
    let b = &s.project.boards[0];
    let u1 = b.components.iter().find(|c| c.designator == "U1").unwrap();
    let pad = |n: &str| u1.footprint.items.iter().find_map(|i| match &i.kind { Kind::Pad(p) if p.name == n => Some((p.at.x, p.at.y)), _ => None }).unwrap();
    assert_eq!([pad("1"), pad("2"), pad("15")], [(-3_437_500, 2_600_000), (-3_437_500, 2_200_000), (-2_600_000, -3_437_500)]);
    let jlc = PnpSettings { jlcpcb: true, columns: vec!["Designator".into(), "Rotation".into()], ..Default::default() };
    let rows = coppercraft_outjob::pnp_table(&s.project, b, None, &jlc, &mut vec![]).unwrap().1;
    let turned = (u1.placement.rotation + 270.0).rem_euclid(360.0);
    assert_eq!(rows.iter().find(|r| r[0] == "U1").unwrap()[1], format!("{turned:.2}"));

    s.run_script(&Value::Array(steps[at..].to_vec())).unwrap();
    let zip = walk(&dir.join("Project Outputs")).into_iter().find(|f| f.extension().is_some_and(|e| e == "zip")).unwrap();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(std::fs::read(&zip).unwrap())).unwrap();
    let names: Vec<String> = (0..z.len()).map(|i| z.by_index(i).unwrap().name().unwrap().to_string()).collect();
    assert_eq!(names.iter().filter(|n| n.ends_with("_Cu.gbr")).count(), 2, "{names:?}");
    assert!(names.iter().any(|n| n.ends_with("-PTH.drl")), "{names:?}");

    // gerbonara (when this machine has it) must read every file in the zip without complaint.
    let unpack = dir.join("fab");
    std::fs::create_dir_all(&unpack).unwrap();
    for i in 0..z.len() {
        let mut f = z.by_index(i).unwrap();
        let full = f.name().unwrap().to_string();
        let name = std::path::Path::new(&full).file_name().unwrap().to_owned();
        let mut out = std::fs::File::create(unpack.join(name)).unwrap();
        std::io::copy(&mut f, &mut out).unwrap();
    }
    let py = "import sys\nfrom gerbonara import LayerStack\ns = LayerStack.open(sys.argv[1])\nassert len(s.copper_layers) == 2, len(s.copper_layers)\n";
    match std::process::Command::new("python3").args(["-c", py]).arg(&unpack).output() {
        Ok(o) if String::from_utf8_lossy(&o.stderr).contains("No module named 'gerbonara'") => coppercraft_skips::skip("rp2040_min_example_is_clean_and_exports", "gerbonara"),
        Ok(o) => assert!(o.status.success(), "gerbonara could not read the fab files: {}", String::from_utf8_lossy(&o.stderr)),
        Err(_) => coppercraft_skips::skip("rp2040_min_example_is_clean_and_exports", "python3"),
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// examples/rp2040-hierarchy is the same board drawn on six sheets. It has no save step, so the
/// whole script runs in memory: ERC and DRC are clean, nothing is unrouted and the design is ready.
#[test]
fn rp2040_hierarchy_example_is_clean_and_ready() {
    let script: Value = serde_json::from_str(include_str!("../../../examples/rp2040-hierarchy/design.json")).unwrap();
    let mut s = coppercraft_engine::session();
    s.run_script(&script).unwrap();
    let erc = s.run("sch.erc", json!({})).unwrap();
    assert_eq!(erc["violations"].as_array().map(|v| v.len()), Some(0), "{erc:#}");
    let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
    assert_eq!(drc["violations"].as_array().map(|v| v.len()), Some(0), "{drc:#}");
    let r = s.run("design.check", json!({"board": 0})).unwrap();
    assert_eq!(r["ready"], true, "{r:#}");
    let unrouted = r["checks"].as_array().unwrap().iter().find(|c| c["name"] == "unrouted").unwrap();
    assert_eq!(unrouted["count"], 0, "{unrouted:#}");
}

fn walk(d: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut v = vec![];
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() { v.extend(walk(&p)) } else { v.push(p) }
    }
    v
}
