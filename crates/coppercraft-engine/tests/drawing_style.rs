//! sch.style.check: drawing advice for agents, with good sheets staying silent and examples run.

use serde_json::{Value, json};

fn session() -> coppercraft_engine::Session {
    let mut s = coppercraft_engine::session();
    s.run("project.new", json!({"name": "T"})).unwrap();
    s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
    s
}

fn findings(s: &mut coppercraft_engine::Session, kind: &str) -> Vec<Value> {
    let r = s.run("sch.style.check", json!({})).unwrap();
    let all = r["findings"].as_array().unwrap();
    let count = &r["counts"][kind];
    let got: Vec<Value> = all.iter().filter(|f| f["kind"] == kind).cloned().collect();
    assert_eq!(count.as_u64().unwrap() as usize, got.len(), "counts for {kind} in {r}");
    for f in &got {
        assert!(f["message"].as_str().is_some_and(|m| !m.is_empty()), "{f}");
        assert!(f["fix"].as_str().is_some_and(|m| !m.is_empty()), "{f}");
        assert!(!f["at"].is_null(), "{f}");
    }
    got
}

#[test]
fn active_low_names_are_reported_on_every_kind_of_name_and_fixed_with_a_bar() {
    let mut s = session();
    s.run("sch.place.net_label", json!({"sheet": 0, "at": ["1000mil", "1000mil"], "text": "nRESET"})).unwrap();
    s.run("sch.place.power_port", json!({"sheet": 0, "at": ["2000mil", "1000mil"], "net": "RESET_N", "angle": 90})).unwrap();
    s.run("sch.place.port", json!({"sheet": 0, "at": ["3000mil", "1000mil"], "name": "RESETn"})).unwrap();
    s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "name": "Sub", "file": "Sub.SchDoc", "entries": [{"name": "RESET#", "side": "left", "offset": "200mil", "io": "input"}]})).unwrap();
    s.run("sch.harness.type", json!({"name": "SPI", "signals": ["nCS"]})).unwrap();
    s.run("sch.place.harness_connector", json!({"sheet": 0, "at": ["3000mil", "3000mil"], "type": "SPI"})).unwrap();
    let f = findings(&mut s, "active_low_name");
    assert_eq!(f.len(), 5, "{f:?}");
    let mut fixes: Vec<String> = f.iter().map(|x| x["fix"].as_str().unwrap().to_string()).collect();
    fixes.sort();
    let mut want = vec![rename_fix("nRESET", "~{RESET}"), rename_fix("RESET_N", "~{RESET}"), rename_fix("RESETn", "~{RESET}"), rename_fix("RESET#", "~{RESET}"), rename_fix("nCS", "~{CS}")];
    want.sort();
    assert_eq!(fixes, want);
    for x in &f {
        assert!(x["message"].as_str().unwrap().contains("Top"), "{x}");
    }
}

fn rename_fix(old: &str, new: &str) -> String {
    format!("rename every use of {old} to {new} (every port, sheet entry, net label, power port and harness signal with it)")
}

#[test]
fn good_names_and_differential_pairs_stay_silent() {
    let mut s = session();
    for (i, name) in ["~{RESET}", "/F/A/U/L/T", "F\\A\\U\\L\\T", "NC", "NET", "NMOS", "N1", "neg", "nand", "node", "USB_D_P", "USB_D_N", "USB_D+", "USB_D-", "RESET_P", "RESET_N", "TXp", "TXn"].iter().enumerate() {
        let at = format!("{}mil", 1000 + 200 * i);
        s.run("sch.place.net_label", json!({"sheet": 0, "at": [at, "1000mil"], "text": name})).unwrap();
    }
    assert!(findings(&mut s, "active_low_name").is_empty());
}

#[test]
fn part_like_names_and_prefixed_suffixes_get_the_right_advice() {
    let mut s = session();
    for (i, name) in ["nRF52_SWD", "SYNC_IN", "GPION", "n3V3", "1V8_EN", "12VIN", "5V_USB", "V3P3", "3V3A", "~{RESET}"].iter().enumerate() {
        let at = format!("{}mil", 1000 + 200 * i);
        s.run("sch.place.net_label", json!({"sheet": 0, "at": [at, "1000mil"], "text": name})).unwrap();
    }
    assert!(findings(&mut s, "active_low_name").is_empty());
    assert!(findings(&mut s, "supply_name").is_empty());

    let mut one = session();
    one.run("sch.place.net_label", json!({"sheet": 0, "at": ["1000mil", "1000mil"], "text": "SPI_CSn"})).unwrap();
    let f = findings(&mut one, "active_low_name");
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0]["fix"], json!(rename_fix("SPI_CSn", "SPI_~{CS}")));

    let mut numbered = session();
    numbered.run("sch.place.net_label", json!({"sheet": 0, "at": ["1000mil", "1000mil"], "text": "nCS1"})).unwrap();
    assert_eq!(findings(&mut numbered, "active_low_name")[0]["fix"], json!(rename_fix("nCS1", "~{CS1}")));
}

#[test]
fn a_sheet_entry_and_port_both_say_to_rename_every_use() {
    let mut s = session();
    s.run("sch.place.port", json!({"sheet": 0, "at": ["3000mil", "1000mil"], "name": "RESET_N"})).unwrap();
    s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "name": "Sub", "file": "Sub.SchDoc", "entries": [{"name": "RESET_N", "side": "left", "offset": "200mil", "io": "input"}]})).unwrap();
    let f = findings(&mut s, "active_low_name");
    assert_eq!(f.len(), 2, "{f:?}");
    for x in &f {
        assert_eq!(x["fix"], json!(rename_fix("RESET_N", "~{RESET}")), "{x}");
    }
}

#[test]
fn an_interface_already_in_a_harness_stays_silent() {
    let mut s = session();
    s.run("sch.place.harness_connector", json!({"sheet": 0, "at": ["1000mil", "1000mil"], "type": "USB", "entries": ["D_P", "D_N"]})).unwrap();
    for (i, name) in ["USB_VBUS", "USB_GND", "USB_CC1", "USB_CC2"].iter().enumerate() {
        let at = format!("{}mil", 1000 + 200 * i);
        s.run("sch.place.port", json!({"sheet": 0, "at": [at, "3000mil"], "name": name})).unwrap();
    }
    assert!(findings(&mut s, "interface_without_harness").is_empty());

    let mut b = session();
    for (i, name) in ["SPI_SCK", "SPI_MOSI", "SPI_MISO", "SPI_CS"].iter().enumerate() {
        let at = format!("{}mil", 1000 + 200 * i);
        b.run("sch.place.port", json!({"sheet": 0, "at": [at, "1000mil"], "name": name})).unwrap();
    }
    let f = findings(&mut b, "interface_without_harness");
    assert_eq!(f.len(), 1, "{f:?}");
    assert!(f[0]["fix"].as_str().unwrap().contains("sch.harness.types"), "{f:?}");
    b.run("sch.harness.types", json!({})).unwrap();
}

#[test]
fn library_pin_names_are_reported_once_per_part_type() {
    let mut s = session();
    let part = s.library.parts.iter_mut().rev().find(|p| p.id == "RES-0603").unwrap();
    part.symbol.pins[0].name = "nRESET".into();
    part.symbol.pins[1].name = "NC".into();
    for (i, d) in ["R1", "R2"].iter().enumerate() {
        let x = format!("{}mil", 1000 + 1000 * i);
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [x, "1000mil"], "designator": d})).unwrap();
    }
    let f = findings(&mut s, "active_low_pin_name");
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0]["fix"], "~{RESET}");
    let msg = f[0]["message"].as_str().unwrap();
    assert!(msg.contains("RES-0603") && msg.contains("nRESET") && msg.contains("Top"), "{msg}");
}

#[test]
fn library_pin_pairs_stay_silent() {
    let mut s = session();
    let part = s.library.parts.iter_mut().rev().find(|p| p.id == "RES-0603").unwrap();
    part.symbol.pins[0].name = "USB_D_P".into();
    part.symbol.pins[1].name = "USB_D_N".into();
    s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
    assert!(findings(&mut s, "active_low_pin_name").is_empty());
}

#[test]
fn portrait_sheets_are_reported() {
    let mut s = session();
    assert!(findings(&mut s, "portrait_sheet").is_empty());
    s.run("sch.sheet.add", json!({"name": "Tall", "orientation": "portrait"})).unwrap();
    let f = findings(&mut s, "portrait_sheet");
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0]["sheet"], 1);
    assert!(f[0]["message"].as_str().unwrap().contains("Tall"));
    let only_top = s.run("sch.style.check", json!({"sheet": 0})).unwrap();
    assert_eq!(only_top["findings"].as_array().unwrap().len(), 0, "{only_top}");
}

#[test]
fn supplies_point_up_and_grounds_down() {
    let mut s = session();
    s.run("sch.place.power_port", json!({"sheet": 0, "at": ["1000mil", "1000mil"], "net": "+5V0", "angle": 90})).unwrap();
    s.run("sch.place.power_port", json!({"sheet": 0, "at": ["2000mil", "1000mil"], "net": "GND", "style": "power_ground", "angle": 270})).unwrap();
    s.run("sch.place.power_port", json!({"sheet": 0, "at": ["3000mil", "1000mil"], "net": "GND", "style": "earth", "angle": 270})).unwrap();
    assert!(findings(&mut s, "supply_not_up").is_empty());
    assert!(findings(&mut s, "ground_not_down").is_empty());
    s.run("sch.place.power_port", json!({"sheet": 0, "at": ["4000mil", "1000mil"], "net": "+3V3", "angle": 0})).unwrap();
    s.run("sch.place.power_port", json!({"sheet": 0, "at": ["5000mil", "1000mil"], "net": "GND", "style": "power_ground", "angle": 90})).unwrap();
    let up = findings(&mut s, "supply_not_up");
    assert_eq!(up.len(), 1, "{up:?}");
    assert!(up[0]["message"].as_str().unwrap().contains("+3V3") && up[0]["message"].as_str().unwrap().contains("Top"), "{up:?}");
    let down = findings(&mut s, "ground_not_down");
    assert_eq!(down.len(), 1, "{down:?}");
    assert!(down[0]["message"].as_str().unwrap().contains("GND"), "{down:?}");
    assert!(down[0]["fix"].as_str().unwrap().contains("270"));
}

#[test]
fn voltage_supply_names_ask_for_a_plus() {
    let mut s = session();
    s.run("sch.place.net_label", json!({"sheet": 0, "at": ["1000mil", "1000mil"], "text": "5V"})).unwrap();
    s.run("sch.place.power_port", json!({"sheet": 0, "at": ["2000mil", "1000mil"], "net": "3V3", "angle": 90})).unwrap();
    s.run("sch.place.port", json!({"sheet": 0, "at": ["3000mil", "1000mil"], "name": "3.3V"})).unwrap();
    s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "name": "Sub", "file": "Sub.SchDoc", "entries": [{"name": "5V0", "side": "left", "offset": "200mil", "io": "unspecified"}]})).unwrap();
    let f = findings(&mut s, "supply_name");
    assert_eq!(f.len(), 4, "{f:?}");
    let mut fixes: Vec<String> = f.iter().map(|x| x["fix"].as_str().unwrap().to_string()).collect();
    fixes.sort();
    let mut want = vec![rename_fix("5V", "+5V0"), rename_fix("3V3", "+3V3"), rename_fix("3.3V", "+3V3"), rename_fix("5V0", "+5V0")];
    want.sort();
    assert_eq!(fixes, want);
    for (name, want) in [("1.25V", "+1V25"), ("1V05", "+1V05"), ("+12V", "+12V0"), ("3.30V", "+3V3")] {
        let mut one = session();
        one.run("sch.place.net_label", json!({"sheet": 0, "at": ["1000mil", "1000mil"], "text": name})).unwrap();
        assert_eq!(findings(&mut one, "supply_name")[0]["fix"], json!(rename_fix(name, want)));
    }
    let mut good = session();
    for (i, name) in ["+5V0", "+3V3", "+1V1", "+1V05", "+1V25", "VBUS", "VIN", "VBAT", "GND"].iter().enumerate() {
        let at = format!("{}mil", 1000 + 200 * i);
        good.run("sch.place.net_label", json!({"sheet": 0, "at": [at, "1000mil"], "text": name})).unwrap();
    }
    assert!(findings(&mut good, "supply_name").is_empty());
}

#[test]
fn off_grid_pin_ends_and_wire_corners_are_reported_once_each() {
    let mut s = session();
    s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1050mil", "1000mil"], "designator": "R1"})).unwrap();
    s.run("sch.place.wire", json!({"sheet": 0, "points": [["1000mil", "2000mil"], ["1100mil", "2001mil"]]})).unwrap();
    s.run("sch.place.wire", json!({"sheet": 0, "points": [["1001mil", "3000mil"], ["1001mil", "4000mil"]]})).unwrap();
    let f = findings(&mut s, "off_grid");
    assert_eq!(f.len(), 3, "{f:?}");
    let mut good = session();
    good.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
    good.run("sch.place.wire", json!({"sheet": 0, "points": [["1000mil", "2000mil"], ["1500mil", "2000mil"]]})).unwrap();
    assert!(findings(&mut good, "off_grid").is_empty());
}

#[test]
fn interface_groups_are_counted_once_per_group() {
    let mut good = session();
    for name in ["USB_VBUS", "USB_GND", "USB_CC1", "CLK_P", "CLK_N"] {
        good.run("sch.place.port", json!({"sheet": 0, "at": ["1000mil", "1000mil"], "name": name})).unwrap();
    }
    assert!(findings(&mut good, "interface_without_harness").is_empty());

    let mut s = session();
    for name in ["SPI_SCK", "SPI_MOSI", "SPI_MISO", "SPI_CS"] {
        s.run("sch.place.port", json!({"sheet": 0, "at": ["1000mil", "1000mil"], "name": name})).unwrap();
    }
    for name in ["USB_D+", "USB_D-", "USB_VBUS", "USB_GND"] {
        s.run("sch.place.port", json!({"sheet": 0, "at": ["2000mil", "1000mil"], "name": name})).unwrap();
    }
    let entries: Vec<Value> = ["QSPI_SS", "QSPI_SCLK", "QSPI_SD0", "QSPI_SD1"].iter().enumerate().map(|(i, n)| json!({"name": n, "side": "left", "offset": format!("{}mil", 200 + 200 * i), "io": "bidirectional"})).collect();
    s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "name": "Flash", "file": "Flash.SchDoc", "entries": entries})).unwrap();
    s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["3000mil", "3000mil"], "name": "Usb", "file": "Usb.SchDoc", "entries": [{"name": "USB_D+", "side": "left", "offset": "200mil", "io": "bidirectional"}, {"name": "USB_D-", "side": "left", "offset": "400mil", "io": "bidirectional"}]})).unwrap();
    let f = findings(&mut s, "interface_without_harness");
    assert_eq!(f.len(), 4, "{f:?}");
    for x in &f {
        let fix = x["fix"].as_str().unwrap();
        assert!(fix.contains("sch.harness.type") && fix.contains("sch.place.harness_connector"), "{fix}");
        assert!(x["message"].as_str().unwrap().contains("Top"), "{x}");
    }
}

#[test]
fn a_sheet_with_no_sheet_symbol_on_the_top_is_reported() {
    let mut s = session();
    for name in ["Child", "Battery"] {
        s.run("sch.sheet.add", json!({"name": name})).unwrap();
    }
    s.run("sch.place.port", json!({"sheet": 1, "at": ["1000mil", "1000mil"], "name": "IN", "io": "input"})).unwrap();
    s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "child_sheet": "Child"})).unwrap();
    s.run("sch.place.port", json!({"sheet": 2, "at": ["1000mil", "1000mil"], "name": "BAT"})).unwrap();
    // ERC already reports the extra top-level sheet with a circuit; the style check names it.
    let erc = s.run("sch.erc", json!({})).unwrap();
    assert!(erc["violations"].as_array().unwrap().iter().any(|v| v["kind"] == "multiple_top_level"), "{erc}");
    let f = findings(&mut s, "sheet_without_symbol");
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0]["sheet"], 2);
    assert_eq!(f[0]["message"], "Battery has no sheet symbol on Top: place one (Design > Create Sheet Symbol From Sheet), or it stands outside the hierarchy");

    let mut good = session();
    good.run("sch.sheet.add", json!({"name": "Child"})).unwrap();
    good.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "child_sheet": "Child"})).unwrap();
    assert!(findings(&mut good, "sheet_without_symbol").is_empty());

    let mut flat = session();
    flat.run("sch.sheet.add", json!({"name": "Other"})).unwrap();
    assert!(findings(&mut flat, "sheet_without_symbol").is_empty());
}

#[test]
fn input_ports_to_the_right_of_output_ports_are_reported() {
    let mut s = session();
    s.run("sch.place.port", json!({"sheet": 0, "at": ["3000mil", "1000mil"], "name": "IN", "io": "input"})).unwrap();
    s.run("sch.place.port", json!({"sheet": 0, "at": ["1000mil", "2000mil"], "name": "OUT", "io": "output"})).unwrap();
    let f = findings(&mut s, "ports_right_to_left");
    assert_eq!(f.len(), 1, "{f:?}");
    assert!(f[0]["message"].as_str().unwrap().contains("Top") && f[0]["message"].as_str().unwrap().contains("left to right"), "{f:?}");

    let mut good = session();
    good.run("sch.place.port", json!({"sheet": 0, "at": ["1000mil", "1000mil"], "name": "IN", "io": "input"})).unwrap();
    good.run("sch.place.port", json!({"sheet": 0, "at": ["3000mil", "2000mil"], "name": "OUT", "io": "output"})).unwrap();
    assert!(findings(&mut good, "ports_right_to_left").is_empty());
}

fn example_scripts(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            example_scripts(&path, out);
        } else if path.extension().is_some_and(|e| e == "json") {
            out.push(path);
        }
    }
}

#[test]
fn every_example_runs_through_the_style_check() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut scripts = vec![];
    example_scripts(&root, &mut scripts);
    scripts.sort();
    assert!(!scripts.is_empty(), "no example scripts in {}", root.display());
    let mut seen = vec![];
    for path in scripts {
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let script: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let Some(steps) = script.as_array() else { continue };
        if !steps.iter().all(|s| s["command"].is_string()) {
            continue;
        }
        let key = path.strip_prefix(&root).unwrap_or(path.as_path()).to_string_lossy().replace(['/', '\\', '.'], "_");
        let dir = std::env::temp_dir().join(format!("coppercraft-style-{key}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut steps: Vec<Value> = steps.iter().filter(|c| {
            let id = c["command"].as_str().unwrap_or_default();
            id.starts_with("sch.") || id.starts_with("part.") || id == "project.new" || id == "project.save"
        }).cloned().collect();
        for c in steps.iter_mut().filter(|c| c["command"] == "project.save") {
            if let Some(params) = c["params"].as_object_mut() {
                params.insert("path".into(), json!(dir.join("design.ccprj")));
            } else {
                c["params"] = json!({"path": dir.join("design.ccprj")});
            }
        }
        let mut s = coppercraft_engine::session();
        s.run_script(&Value::Array(steps)).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let r = s.run("sch.style.check", json!({})).unwrap();
        let list = r["findings"].as_array().unwrap();
        let counts = r["counts"].as_object().unwrap();
        let total: usize = counts.values().map(|v| v.as_u64().unwrap() as usize).sum();
        assert_eq!(total, list.len(), "{}: {r}", path.display());
        seen.push((key, total));
        std::fs::remove_dir_all(&dir).ok();
    }
    assert!(!seen.is_empty());
}
