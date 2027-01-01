//! Project Options: Error Reporting and Connection Matrix, through their commands (#392).

use coppercraft_engine::Session;
use coppercraft_model::sch::{self, PinType};
use serde_json::{Value, json};

/// Every violation of `kind`'s severity in the next check.
fn severities(s: &mut Session, kind: &str) -> Vec<String> {
    let v = s.run("sch.erc", json!({})).unwrap();
    v["violations"].as_array().unwrap().iter().filter(|x| x["kind"] == kind).map(|x| x["severity"].as_str().unwrap().to_string()).collect()
}

fn level(s: &mut Session, kind: &str) -> Value {
    let v = s.run("sch.erc.options", json!({})).unwrap();
    v["kinds"].as_array().unwrap().iter().find(|k| k["kind"] == kind).unwrap()["level"].clone()
}

#[test]
fn a_level_changes_the_next_check_is_saved_and_goes_back_to_its_default() {
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"]})).unwrap();
    assert_eq!(severities(&mut s, "unannotated"), ["warning"]);
    let plain = s.project.params.clone();

    s.run("sch.erc.set_level", json!({"kind": "unannotated", "level": "Error"})).unwrap();
    assert_eq!(severities(&mut s, "unannotated"), ["error"]);
    s.run("sch.erc.set_matrix", json!({"a": "Passive", "b": "Passive", "level": "Error"})).unwrap();
    let dir = std::env::temp_dir().join(format!("coppercraft-erc-options-{}", std::process::id()));
    s.run("project.save", json!({"path": dir.join("e.ccprj")})).unwrap();
    let mut again = coppercraft_engine::session();
    again.run("project.open", json!({"path": dir.join("e.ccprj")})).unwrap();
    assert_eq!(level(&mut again, "unannotated"), "Error");
    assert_eq!(again.run("sch.erc.options", json!({})).unwrap()["matrix"][4].as_str().unwrap().chars().nth(4), Some('E'));
    std::fs::remove_dir_all(dir).ok();

    // One section at a time, and each reset is one undo step.
    s.run("sch.erc.reset", json!({"section": "error_reporting"})).unwrap();
    assert_eq!(severities(&mut s, "unannotated"), ["warning"]);
    assert_eq!(s.run("sch.erc.options", json!({})).unwrap()["matrix"][4].as_str().unwrap().chars().nth(4), Some('E'));
    s.undo();
    assert_eq!(level(&mut s, "unannotated"), "Error");
    s.run("sch.erc.reset", json!({})).unwrap();
    assert_eq!(s.project.params, plain);

    // Default stores nothing.
    s.run("sch.erc.set_level", json!({"kind": "unannotated", "level": "No Report"})).unwrap();
    assert!(severities(&mut s, "unannotated").is_empty());
    s.run("sch.erc.set_level", json!({"kind": "unannotated", "level": "Default"})).unwrap();
    assert_eq!(s.project.params, plain);
}

#[test]
fn a_wrong_kind_or_section_is_refused_and_changes_nothing() {
    let mut s = coppercraft_engine::session();
    let e = s.run("sch.erc.set_level", json!({"kind": "loose_pin", "level": "Error"})).unwrap_err().to_string();
    assert!(e.contains("loose_pin") && e.contains("sch.erc.options"), "{e}");
    let e = s.run("sch.erc.reset", json!({"section": "all"})).unwrap_err().to_string();
    assert!(e.contains("connection_matrix"), "{e}");
    assert!(s.project.params.is_empty());
}

#[test]
fn several_options_are_one_undo_step_and_one_wrong_one_changes_none() {
    let mut s = coppercraft_engine::session();
    let e = s.run("sch.erc.set_options", json!({"levels": {"off_grid": "Error"}, "matrix": [{"a": "Input", "b": "Nothing", "level": "Error"}]})).unwrap_err().to_string();
    assert!(e.contains("Nothing") && e.contains("Unconnected"), "{e}");
    assert!(s.project.params.is_empty());
    s.run("sch.erc.set_options", json!({"levels": {"off_grid": "Error", "net_short": "Fatal"}, "matrix": [{"a": "Input Pin", "b": "Unconnected", "level": "Error"}]})).unwrap();
    assert_eq!((level(&mut s, "off_grid"), level(&mut s, "net_short")), (json!("Error"), json!("Fatal Error")));
    s.undo();
    assert!(s.project.params.is_empty());
}

#[test]
fn what_no_report_hides_is_listed_apart_and_changes_no_count() {
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
    let plain = s.run("sch.erc", json!({})).unwrap();
    assert!(plain.get("not_reported").is_none());
    let all = s.run("sch.erc", json!({"show_not_reported": true})).unwrap();
    assert_eq!((&all["count"], &all["violations"]), (&plain["count"], &plain["violations"]));
    let open: Vec<&Value> = all["not_reported"].as_array().unwrap().iter().filter(|v| v["kind"] == "unconnected_pin").collect();
    assert_eq!(open.len(), 2, "both ends of the resistor are open: {all}");
    assert_eq!((&open[0]["types"], &open[0]["severity"]), (&json!(["Passive Pin", "Unconnected"]), &json!("no_report")));

    // Turned on, the same two are reported, and turned off again they are listed apart.
    s.run("sch.erc.set_matrix", json!({"a": "Passive", "b": "Unconnected", "level": "Error"})).unwrap();
    assert_eq!(severities(&mut s, "unconnected_pin"), ["error", "error"]);
    s.run("sch.erc.set_level", json!({"kind": "unconnected_pin", "level": "No Report"})).unwrap();
    let all = s.run("sch.erc", json!({"show_not_reported": true})).unwrap();
    assert_eq!(all["not_reported"].as_array().unwrap().iter().filter(|v| v["kind"] == "unconnected_pin").count(), 2);
}

/// Adds R1.1 and R2.1 wired together and gives them the pin types `first` and `second`.
fn place_tied(s: &mut Session, first: PinType, second: PinType) {
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    for (designator, x) in [("R1", "1000mil"), ("R2", "3000mil")] {
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [x, "1000mil"], "designator": designator})).unwrap();
    }
    for (designator, kind) in [("R1", first), ("R2", second)] {
        let part = s.project.sheets[0].items.iter_mut().find_map(|item| match &mut item.kind {
            sch::Kind::Component(c) if c.designator == designator => Some(c),
            _ => None,
        }).unwrap();
        part.symbol.pins.iter_mut().find(|p| p.number == "1").unwrap().electrical = kind;
    }
    s.run("sch.connect", json!({"from": "R1.1", "to": "R2.1"})).unwrap();
}

/// A new project with R1.1 and R2.1 wired together and given the pin types `first` and `second`.
fn tied(first: PinType, second: PinType) -> Session {
    let mut s = coppercraft_engine::session();
    place_tied(&mut s, first, second);
    s
}

#[test]
fn an_io_pin_tied_to_a_supply_is_clean_in_a_new_project() {
    for supply in [PinType::Power, PinType::PowerOutput] {
        let mut s = tied(PinType::Io, supply);
        let erc = s.run("sch.erc", json!({})).unwrap();
        assert_eq!(erc["errors"], 0, "{supply:?}: {erc:#}");
        assert_eq!(erc["violations"].as_array().unwrap().len(), 0, "an IO pin on a supply is a mode or address setting: {supply:?}: {erc:#}");
    }
}

#[test]
fn outputs_on_outputs_or_a_supply_are_still_reported() {
    let mut s = tied(PinType::Output, PinType::Output);
    let erc = s.run("sch.erc", json!({})).unwrap();
    let row = erc["violations"].as_array().unwrap().iter().find(|v| v["kind"] == "output_conflict").unwrap_or_else(|| panic!("{erc:#}"));
    assert_eq!(row["severity"], "error", "{erc:#}");

    for supply in [PinType::Power, PinType::PowerOutput] {
        let mut s = tied(PinType::Output, supply);
        let erc = s.run("sch.erc", json!({})).unwrap();
        let row = erc["violations"].as_array().unwrap().iter().find(|v| v["kind"] == "pin_conflict").unwrap_or_else(|| panic!("{supply:?}: {erc:#}"));
        assert_eq!(row["severity"], "error", "{supply:?}: {erc:#}");
    }
}

/// One cell of the `L1=` to `L17=` rows of an Altium project file, changed to `c`.
fn set_matrix_cell(text: &str, row: usize, col: usize, c: char) -> String {
    text.split_inclusive('\n').map(|line| {
        let nl = line.len() - line.trim_end_matches(|x| x == '\r' || x == '\n').len();
        let (body, end) = line.split_at(line.len() - nl);
        let key = format!("L{row}=");
        if let Some(v) = body.strip_prefix(key.as_str()) {
            let mut chars: Vec<char> = v.chars().collect();
            if chars.len() > col && chars[col] != c {
                chars[col] = c;
                return format!("{key}{}{end}", chars.into_iter().collect::<String>());
            }
        }
        line.to_string()
    }).collect()
}

#[test]
fn an_imported_altium_projects_connection_matrix_is_honoured() {
    let dir = std::env::temp_dir().join(format!("coppercraft-erc-tied-supply-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut s = coppercraft_engine::session();
    s.run("project.new", json!({"name": "Tied"})).unwrap();
    place_tied(&mut s, PinType::Io, PinType::Power);
    s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
    s.run("export.altium", json!({"dir": &dir})).unwrap();
    let prj = dir.join("Tied.PrjPcb");
    let text = std::fs::read_to_string(&prj).unwrap();
    let text = set_matrix_cell(&text, 2, 7, 'W');
    let text = set_matrix_cell(&text, 8, 1, 'W');
    std::fs::write(&prj, text).unwrap();

    let mut imported = coppercraft_engine::session();
    imported.run("project.import_altium", json!({"path": &prj})).unwrap();
    let erc = imported.run("sch.erc", json!({})).unwrap();
    let row = erc["violations"].as_array().unwrap().iter().find(|v| v["kind"] == "pin_conflict").unwrap_or_else(|| panic!("{erc:#}"));
    assert_eq!(row["severity"], "warning", "{erc:#}");
    let types = row["types"].as_array().unwrap();
    assert!(types.iter().any(|t| t == "IO Pin") && types.iter().any(|t| t == "Power Pin"), "{row}");
    std::fs::remove_dir_all(&dir).ok();
}
