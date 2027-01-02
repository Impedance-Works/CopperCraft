//! The M4 exit check: examples/usb-4layer builds a 4-layer board (Sig/GND/PWR/Sig) with a USB-C
//! to MCU pair routed by pcb.route.diff_pair and tuned, and it is ready to order.

use super::support::walk;
use serde_json::{Value, json};

#[test]
fn usb_4layer_example_is_ready_and_matched() {
    let script: Value = serde_json::from_str(include_str!("../../../examples/usb-4layer/design.json")).unwrap();
    let dir = std::env::temp_dir().join(format!("coppercraft-usb-4layer-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut steps: Vec<Value> = script.as_array().unwrap().clone();
    for c in steps.iter_mut().filter(|c| c["command"] == "project.save") {
        c["params"]["path"] = json!(dir.join("usb-4layer.ccprj"));
    }
    let at = steps.iter().position(|c| c["command"] == "project.save").unwrap();
    let mut s = coppercraft_engine::session();
    s.run_script(&Value::Array(steps[..at].to_vec())).unwrap();

    let st = s.run("pcb.stackup", json!({"board": 0})).unwrap();
    assert_eq!(st["copper_layers"], 4, "{st:#}");
    let kinds: Vec<&str> = st["layers"].as_array().unwrap().iter().filter(|l| l["kind"] != "dielectric").map(|l| l["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["signal", "plane", "plane", "signal"]);

    let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
    assert_eq!(drc["violations"].as_array().map(|v| v.len()), Some(0), "{drc:#}");
    let r = s.run("design.check", json!({"board": 0})).unwrap();
    assert_eq!(r["ready"], true, "{r:#}");
    let pairs = r["diff_pairs"].as_array().unwrap();
    assert!(pairs.iter().any(|p| p["matched"] == true), "{r:#}");
    assert_eq!(r["board"]["copper_layers"], 4, "{r:#}");
    let g = r["checks"].as_array().unwrap().iter().find(|c| c["name"] == "diff_pair_geometry").unwrap();
    assert_eq!(g["count"], 0, "{g:#}");

    s.run_script(&Value::Array(steps[at..].to_vec())).unwrap();
    let zip = walk(&dir.join("Project Outputs")).into_iter().find(|f| f.extension().is_some_and(|e| e == "zip")).unwrap();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(std::fs::read(&zip).unwrap())).unwrap();
    let names: Vec<String> = (0..z.len()).map(|i| z.by_index(i).unwrap().name().unwrap().to_string()).collect();
    // Four copper layers: top, two inner, bottom.
    let copper: Vec<&String> = names.iter().filter(|n| n.ends_with("_Cu.gbr")).collect();
    assert_eq!(copper.len(), 4, "{names:?}");
    assert!(names.iter().any(|n| n.ends_with("In1_Cu.gbr")) && names.iter().any(|n| n.ends_with("In2_Cu.gbr")), "{names:?}");
    // The drill files and the job file say the holes go through all four layers.
    let mut text = |suffix: &str| { let i = names.iter().position(|n| n.ends_with(suffix)).unwrap(); let mut t = String::new(); std::io::Read::read_to_string(&mut z.by_index(i).unwrap(), &mut t).unwrap(); t };
    assert!(text("-PTH.drl").contains("TF.FileFunction,Plated,1,4,PTH"));
    assert!(text("-job.gbrjob").contains("Plated,1,4,PTH,Drill"));
    std::fs::remove_dir_all(&dir).ok();
}
