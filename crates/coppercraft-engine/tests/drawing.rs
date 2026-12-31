//! Schematic drawing tools, text frames and notes, parameter sets, compile masks, Smart Paste and
//! Paste Array, on the LED board from the benchmark.

use coppercraft_engine::Session;
use coppercraft_model::sch;
use serde_json::{Value, json};

const MIL: i64 = 25_400;

/// The LED board's schematic, not yet on a board.
fn led() -> Session {
    let golden: Value = serde_json::from_str(include_str!("../../../bench/specs/led/golden.json")).unwrap();
    let steps: Vec<&Value> = golden.as_array().unwrap().iter().take_while(|st| !st["command"].as_str().unwrap().starts_with("pcb.")).collect();
    let mut s = coppercraft_engine::session();
    s.run_script(&json!(steps)).unwrap();
    s
}

fn item(s: &Session, id: &Value) -> sch::Kind {
    s.project.sheets[0].items.iter().find(|i| i.id.0 == id.as_u64().unwrap()).unwrap().kind.clone()
}

#[test]
fn drawing_shapes_place_move_turn_and_undo() {
    let mut s = led();
    let n = s.project.sheets[0].items.len();
    let ids: Vec<Value> = [
        ("line", json!({"points": [["3000mil", "500mil"], ["3500mil", "500mil"]]})),
        ("line", json!({"points": [[0, 0], ["100mil", 0], ["100mil", "100mil"]]})),
        ("rectangle", json!({"a": ["3000mil", "1000mil"], "b": ["3600mil", "1400mil"]})),
        ("rounded_rectangle", json!({"a": ["3000mil", "1500mil"], "b": ["3600mil", "1900mil"], "filled": true})),
        ("arc", json!({"centre": ["3300mil", "2200mil"], "radius": "200mil", "start": 0, "end": 180})),
        ("full_circle", json!({"centre": ["3800mil", "2200mil"], "radius": "150mil"})),
        ("ellipse", json!({"centre": ["3800mil", "1200mil"], "radius": ["300mil", "100mil"]})),
        ("polygon", json!({"points": [["4200mil", "500mil"], ["4600mil", "500mil"], ["4400mil", "800mil"]]})),
        ("bezier", json!({"points": [["4200mil", "1000mil"], ["4300mil", "1300mil"], ["4500mil", "700mil"], ["4600mil", "1000mil"]]})),
    ]
    .into_iter()
    .map(|(tool, mut p)| {
        p["sheet"] = json!(0);
        s.run(&format!("sch.place.drawing_tools.{tool}"), p).unwrap()["id"].clone()
    })
    .collect();
    assert_eq!(s.project.sheets[0].items.len(), n + 9);
    assert!(matches!(item(&s, &ids[1]), sch::Kind::Shape(sch::Shape::Polyline { .. })), "three points make a polyline");

    // Refusals say what to give instead, and change nothing.
    for (tool, p, want) in [
        ("polygon", json!({"points": [[0, 0], [1, 1]]}), "three or more"),
        ("bezier", json!({"points": [[0, 0], [1, 1], [2, 2]]}), "4, 7, 10"),
        ("rectangle", json!({"a": [0, 0], "b": [0, "100mil"]}), "differ in both"),
        ("arc", json!({"centre": [0, 0], "radius": 0, "start": 0, "end": 90}), "more than 0"),
    ] {
        let mut p = p;
        p["sheet"] = json!(0);
        let e = s.run(&format!("sch.place.drawing_tools.{tool}"), p).unwrap_err().to_string();
        assert!(e.contains(want), "{tool}: {e}");
    }
    assert_eq!(s.project.sheets[0].items.len(), n + 9);

    // Shapes move and turn like everything else now.
    let rect = ids[2].as_u64().unwrap();
    s.run("edit.move", json!({"items": [{"in": "sheet", "sheet": 0, "id": rect}], "dx": "100mil", "dy": "-100mil"})).unwrap();
    let sch::Kind::Shape(sch::Shape::Rect { a, b, .. }) = item(&s, &ids[2]) else { panic!() };
    assert_eq!((a.x, a.y, b.x, b.y), (3100 * MIL, 900 * MIL, 3700 * MIL, 1300 * MIL));
    let ell = ids[6].as_u64().unwrap();
    s.run("edit.rotate", json!({"items": [{"in": "sheet", "sheet": 0, "id": ell}], "angle": 90})).unwrap();
    let sch::Kind::Shape(sch::Shape::Ellipse { radius, .. }) = item(&s, &ids[6]) else { panic!() };
    assert_eq!((radius.x, radius.y), (100 * MIL, 300 * MIL), "a quarter turn swaps the radii");
    s.run("sch.set_property", json!({"sheet": 0, "id": rect, "name": "filled", "value": true})).unwrap();
    s.run("sch.set_property", json!({"sheet": 0, "id": rect, "name": "width", "value": "20mil"})).unwrap();
    let sch::Kind::Shape(sch::Shape::Rect { width, filled, .. }) = item(&s, &ids[2]) else { panic!() };
    assert!(filled && width == 20 * MIL);

    // Undo takes them away one at a time.
    s.run("edit.undo", json!({})).unwrap();
    s.run("edit.undo", json!({})).unwrap();
    s.run("edit.undo", json!({})).unwrap();
    s.run("edit.undo", json!({})).unwrap();
    s.run("edit.undo", json!({})).unwrap();
    assert_eq!(s.project.sheets[0].items.len(), n + 8, "five undos: width, filled, rotate, move, the Bezier");
}

#[test]
fn text_frames_wrap_and_say_when_they_overflow() {
    let mut s = led();
    let r = s.run("sch.place.drawing_tools.text_frame", json!({"sheet": 0, "a": ["3000mil", "3000mil"], "b": ["4500mil", "2000mil"], "text": "Keep the crystal traces short and well away from the switching regulator."})).unwrap();
    assert!(r["lines"].as_u64().unwrap() >= 2 && r.get("warning").is_none(), "{r}");
    let r = s.run("sch.place.drawing_tools.note", json!({"sheet": 0, "a": ["3000mil", "1900mil"], "b": ["3600mil", "1700mil"], "text": "one two three four five six seven eight nine ten", "author": "TH"})).unwrap();
    assert!(r["warning"].as_str().unwrap().contains("make the box taller"), "{r}");
    let sch::Kind::TextFrame(f) = item(&s, &r["id"]) else { panic!() };
    assert!(f.note && f.author == "TH");
    s.run("sch.set_property", json!({"sheet": 0, "id": r["id"], "name": "text", "value": "short"})).unwrap();
}

#[test]
fn a_parameter_set_puts_its_net_in_a_class() {
    let mut s = led();
    let r = s.run("sch.place.directives.parameter_set", json!({"sheet": 0, "at": ["1000mil", "1200mil"], "params": {"ClassName": "Power"}})).unwrap();
    assert_eq!(r["net"], "VIN", "{r}");
    let loose = s.run("sch.place.directives.parameter_set", json!({"sheet": 0, "at": ["5000mil", "5000mil"], "params": {"ClassName": "X"}})).unwrap();
    assert!(loose["warning"].as_str().unwrap().contains("touches no net"));
    let e = s.run("sch.place.directives.parameter_set", json!({"sheet": 0, "at": [0, 0]})).unwrap_err().to_string();
    assert!(e.contains("at least one parameter"), "{e}");
    s.run("pcb.board.add", json!({"name": "LED Board"})).unwrap();
    s.run("pcb.update_from_schematic", json!({})).unwrap();
    let power = s.project.boards[0].classes.iter().find(|c| c.name == "Power").expect("a Power class");
    assert_eq!(power.nets, vec!["VIN".to_string()]);
    assert!(!s.project.boards[0].classes.iter().any(|c| c.name == "X"), "a loose parameter set gives no class");
}

#[test]
fn a_parameter_set_on_a_bus_puts_every_net_of_the_bus_in_a_class() {
    let mut s = coppercraft_engine::session();
    s.run("project.new", json!({"name": "T"})).unwrap();
    s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
    for (i, net) in ["D0", "D1", "D2", "SLOW"].iter().enumerate() {
        let y = 1000 + 500 * i;
        for (x, r) in [(1300, 2 * i + 1), (2000, 2 * i + 2)] {
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [format!("{x}mil"), format!("{y}mil")], "designator": format!("R{r}")})).unwrap();
        }
        s.run("sch.place.wire", json!({"sheet": 0, "points": [["1500mil", format!("{y}mil")], ["1800mil", format!("{y}mil")]]})).unwrap();
        s.run("sch.place.net_label", json!({"sheet": 0, "at": ["1500mil", format!("{y}mil")], "text": net})).unwrap();
    }
    s.run("sch.place.bus", json!({"sheet": 0, "points": [["4000mil", "1000mil"], ["4000mil", "3000mil"]]})).unwrap();
    let set = |s: &mut Session, y: &str, params: Value| s.run("sch.place.directives.parameter_set", json!({"sheet": 0, "at": ["4000mil", y], "params": params})).unwrap();
    let r = set(&mut s, "2000mil", json!({"ClassName": "DATA"}));
    assert!(r["warning"].as_str().unwrap().contains("D[0..7]"), "a bus with no range name: {r}");
    let floating = |s: &mut Session| -> Vec<String> {
        s.run("sch.erc", json!({})).unwrap()["violations"].as_array().unwrap().iter().filter(|v| ["floating_directive", "parameter_value_conflict"].contains(&v["kind"].as_str().unwrap())).map(|v| v["message"].as_str().unwrap().to_string()).collect()
    };
    let said = floating(&mut s);
    assert!(said.len() == 1 && said[0].contains("a bus that names no nets"), "{said:?}");

    s.run("sch.place.net_label", json!({"sheet": 0, "at": ["4000mil", "1200mil"], "text": "D[0..2]"})).unwrap();
    assert!(floating(&mut s).is_empty());
    let r = set(&mut s, "2200mil", json!({"MaxCurrent": "1"}));
    assert_eq!(r["nets"], json!(["D0", "D1", "D2"]), "{r}");
    // A second value for all three nets is one mistake, not three.
    s.run("sch.erc.set_level", json!({"kind": "parameter_value_conflict", "level": "Warning"})).unwrap();
    set(&mut s, "2400mil", json!({"MaxCurrent": "2"}));
    assert_eq!(floating(&mut s).len(), 1);
    // A net's own directive wins over its bus's, and changing it leaves the bus alone.
    s.run("sch.tools.set_net_parameter", json!({"net": "D1", "name": "MaxCurrent", "value": "5"})).unwrap();
    let nl = coppercraft_connect::netlist(&s.project);
    let current = |n: &str| coppercraft_model::param(&nl.params[n], "MaxCurrent").map(str::to_string);
    assert_eq!((current("D0").as_deref(), current("D1").as_deref()), (Some("1"), Some("5")));

    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.update_from_schematic", json!({})).unwrap();
    let class = s.project.boards[0].classes.iter().find(|c| c.name == "DATA").expect("a DATA class");
    assert_eq!(class.nets, ["D0", "D1", "D2"]);
}

#[test]
fn a_compile_mask_leaves_its_parts_out() {
    let mut s = led();
    let before = coppercraft_connect::netlist(&s.project);
    assert!(before.nets.iter().any(|n| n.pins.iter().any(|p| p.designator == "D1")));
    let r = s.run("sch.place.directives.compile_mask", json!({"sheet": 0, "a": ["2000mil", "900mil"], "b": ["2600mil", "1500mil"]})).unwrap();
    assert_eq!(r["parts"], json!(["D1"]), "{r}");
    let after = coppercraft_connect::netlist(&s.project);
    assert!(!after.nets.iter().any(|n| n.pins.iter().any(|p| p.designator == "D1")));
    let erc = s.run("sch.erc", json!({})).unwrap().to_string();
    assert!(!erc.contains("D1."), "ERC skips masked parts: {erc}");
    s.run("pcb.board.add", json!({"name": "LED Board"})).unwrap();
    s.run("pcb.update_from_schematic", json!({})).unwrap();
    assert!(!s.project.boards[0].components.iter().any(|c| c.designator == "D1"));
    assert!(s.project.boards[0].components.iter().any(|c| c.designator == "R1"));
}

#[test]
fn smart_paste_turns_names_into_labels_and_ports() {
    let mut s = led();
    let r = s.run("edit.smart_paste", json!({"sheet": 0, "at": ["4000mil", "3000mil"], "text": "SDA\nSCL\tINT, RST"})).unwrap();
    assert_eq!(r["names"], json!(["SDA", "SCL", "INT", "RST"]));
    assert_eq!(r["as"], "net_labels");
    let ids: Vec<Value> = r["ids"].as_array().unwrap().clone();
    let sch::Kind::NetLabel(l) = item(&s, &ids[1]) else { panic!() };
    assert_eq!((l.text.as_str(), l.at.y), ("SCL", 2900 * MIL));

    // A clipboard of net labels pastes as ports by default, in the same top-to-bottom order.
    let items: Vec<Value> = ids.iter().map(|id| json!({"in": "sheet", "sheet": 0, "id": id})).collect();
    let clip = s.run("edit.copy", json!({"items": items})).unwrap();
    let r = s.run("edit.smart_paste", json!({"sheet": 0, "at": ["5000mil", "3000mil"], "clipboard": clip, "io": "input"})).unwrap();
    assert_eq!((r["as"].as_str(), r["names"].clone()), (Some("ports"), json!(["SDA", "SCL", "INT", "RST"])));
    // A part gives its named pins: the LED's anode and cathode.
    let d1 = s.project.sheets[0].items.iter().find(|i| matches!(&i.kind, sch::Kind::Component(c) if c.designator == "D1")).unwrap().id.0;
    let clip = s.run("edit.copy", json!({"items": [{"in": "sheet", "sheet": 0, "id": d1}]})).unwrap();
    let r = s.run("edit.smart_paste", json!({"sheet": 0, "at": [0, 0], "clipboard": clip})).unwrap();
    assert_eq!((r["as"].as_str(), r["names"].clone()), (Some("net_labels"), json!(["A", "K"])));
    let e = s.run("edit.smart_paste", json!({"sheet": 0, "at": [0, 0], "text": " , \n"})).unwrap_err().to_string();
    assert!(e.contains("nothing to paste"), "{e}");
    assert!(s.run("edit.smart_paste", json!({"sheet": 0, "at": [0, 0], "text": "A", "as": "wires"})).unwrap_err().to_string().contains("`as` is"));
}

#[test]
fn smart_paste_repeats_the_list_in_rows_and_columns() {
    let mut s = led();
    let labels = |s: &coppercraft_engine::Session, r: &Value| -> Vec<(String, i64, i64)> {
        r["ids"].as_array().unwrap().iter().map(|id| { let sch::Kind::NetLabel(l) = item(s, id) else { panic!() }; (l.text.clone(), l.at.x / MIL, l.at.y / MIL) }).collect()
    };
    let r = s.run("edit.smart_paste", json!({"sheet": 0, "at": ["4000mil", "3000mil"], "text": "A0,B", "rows": 2, "columns": 2, "row_step": "500mil", "column_step": "1000mil", "increment_direction": "horizontal_first"})).unwrap();
    let want = [("A0", 4000, 3000), ("B", 4000, 2900), ("A2", 4000, 2500), ("B", 4000, 2400), ("A1", 5000, 3000), ("B", 5000, 2900), ("A3", 5000, 2500), ("B", 5000, 2400)];
    assert_eq!(labels(&s, &r), want.map(|(n, x, y)| (n.to_string(), x, y)));
    // With no steps the copies clear each other, and count down each column first.
    let r = s.run("edit.smart_paste", json!({"sheet": 0, "at": [0, 0], "text": "A0,B0", "rows": 2, "columns": 2, "increment": 10})).unwrap();
    let got = labels(&s, &r);
    assert_eq!(got.iter().map(|l| l.0.as_str()).collect::<Vec<_>>(), ["A0", "B0", "A10", "B10", "A20", "B20", "A30", "B30"]);
    assert!(got[2].2 < got[1].2 && got[4].1 > got[0].1, "{got:?}");
    let count = s.project.sheets[0].items.len();
    for p in [json!({"rows": 0}), json!({"rows": 20, "columns": 20}), json!({"increment_direction": "up"})] {
        let mut q = json!({"sheet": 0, "at": [0, 0], "text": "A0,B0"});
        q.as_object_mut().unwrap().extend(p.as_object().unwrap().clone());
        assert!(s.run("edit.smart_paste", q).is_err());
    }
    assert_eq!(s.project.sheets[0].items.len(), count);
}

#[test]
fn paste_array_counts_names_up() {
    let mut s = led();
    let id = s.run("sch.place.net_label", json!({"sheet": 0, "at": ["4000mil", "3000mil"], "text": "D0"})).unwrap()["id"].clone();
    let clip = s.run("edit.copy", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}]})).unwrap();
    let n = s.project.sheets[0].items.len();
    let r = s.run("edit.paste_array", json!({"clipboard": clip, "at": ["5000mil", "3000mil"], "count": 4, "sheet": 0})).unwrap();
    assert_eq!(r["pasted"], 4);
    let labels: Vec<(String, i64)> = s.project.sheets[0].items[n..].iter().filter_map(|i| if let sch::Kind::NetLabel(l) = &i.kind { Some((l.text.clone(), l.at.y / MIL)) } else { None }).collect();
    assert_eq!(labels, vec![("D0".into(), 3000), ("D1".into(), 2900), ("D2".into(), 2800), ("D3".into(), 2700)]);
    // Parts come out unannotated; one undo takes the whole array away.
    let r1 = s.project.sheets[0].items.iter().find(|i| matches!(&i.kind, sch::Kind::Component(c) if c.designator == "R1")).unwrap().id.0;
    let clip = s.run("edit.copy", json!({"items": [{"in": "sheet", "sheet": 0, "id": r1}]})).unwrap();
    s.run("edit.paste_array", json!({"clipboard": clip, "at": ["5000mil", "2000mil"], "count": 3, "step": ["400mil", 0], "sheet": 0})).unwrap();
    assert_eq!(s.project.sch_components().filter(|(_, c)| c.designator == "R?").count(), 3);
    s.run("edit.undo", json!({})).unwrap();
    assert_eq!(s.project.sch_components().filter(|(_, c)| c.designator == "R?").count(), 0);
    assert!(s.run("edit.paste_array", json!({"clipboard": {"kind": "sheet", "at": [0, 0]}, "at": [0, 0], "count": 0})).unwrap_err().to_string().contains("from 1 to 500"));
}

#[test]
fn paste_array_columns_count_down_each_column_first() {
    let mut s = led();
    let id = s.run("sch.place.net_label", json!({"sheet": 0, "at": ["4000mil", "3000mil"], "text": "D0"})).unwrap()["id"].clone();
    let clip = s.run("edit.copy", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}]})).unwrap();
    let n = s.project.sheets[0].items.len();
    let r = s.run("edit.paste_array", json!({"clipboard": clip, "at": ["5000mil", "3000mil"], "count": 2, "columns": 2, "column_step": ["500mil", 0], "sheet": 0})).unwrap();
    assert_eq!(r["copies"], 4);
    let labels: Vec<(String, i64, i64)> = s.project.sheets[0].items[n..].iter().filter_map(|i| if let sch::Kind::NetLabel(l) = &i.kind { Some((l.text.clone(), l.at.x / MIL, l.at.y / MIL)) } else { None }).collect();
    assert_eq!(labels, vec![("D0".into(), 5000, 3000), ("D1".into(), 5000, 2900), ("D2".into(), 5500, 3000), ("D3".into(), 5500, 2900)]);
    assert!(s.run("edit.paste_array", json!({"clipboard": clip, "at": [0, 0], "count": 300, "columns": 2})).unwrap_err().to_string().contains("from 1 to 500"));
}

#[test]
fn pictures_are_stored_once_and_sized_from_the_png() {
    // A 2x1 pixel PNG.
    let png: Vec<u8> = [
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0x0D, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 2, 0, 0, 0, 1, 8, 2, 0, 0, 0, 0x7B, 0x40, 0xE8, 0xDD, 0, 0, 0, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xC0, 0, 0, 0x03, 0x01, 0x01, 0, 0xC9, 0xFE, 0x92, 0xEF, 0, 0, 0, 0, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ]
    .to_vec();
    let path = std::env::temp_dir().join(format!("cc-picture-{}.png", std::process::id()));
    std::fs::write(&path, &png).unwrap();
    let mut s = led();
    let p = path.to_str().unwrap();
    let r = s.run("sch.place.drawing_tools.graphic", json!({"sheet": 0, "path": p, "a": ["1000mil", "1000mil"], "width": "40mm"})).unwrap();
    assert_eq!(r["pixels"], json!([2, 1]));
    let sch::Kind::Image(m) = item(&s, &r["id"]) else { panic!() };
    assert_eq!((m.b.x - m.a.x, m.b.y - m.a.y), (40_000_000, 20_000_000), "the height follows the picture's proportions");
    s.run("sch.place.drawing_tools.graphic", json!({"sheet": 0, "path": p, "a": ["3000mil", "1000mil"], "b": ["4000mil", "1500mil"], "keep_aspect": false})).unwrap();
    assert_eq!(s.project.images.len(), 1, "the same picture is stored once");
    let e = s.run("sch.place.drawing_tools.graphic", json!({"sheet": 0, "path": "/nonexistent.png", "a": ["0", "0"]})).unwrap_err().to_string();
    assert!(e.contains("could not read"), "{e}");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn paste_array_direction_picks_which_way_names_count() {
    let mut s = led();
    let id = s.run("sch.place.net_label", json!({"sheet": 0, "at": ["4000mil", "3000mil"], "text": "D0"})).unwrap()["id"].clone();
    let clip = s.run("edit.copy", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}]})).unwrap();
    for (direction, want) in [("horizontal_first", ["D0", "D2", "D1", "D3"]), ("none", ["D0"; 4]), ("vertical_first", ["D0", "D1", "D2", "D3"])] {
        let n = s.project.sheets[0].items.len();
        s.run("edit.paste_array", json!({"clipboard": clip, "at": ["5000mil", "3000mil"], "count": 2, "columns": 2, "column_step": ["500mil", 0], "direction": direction, "sheet": 0})).unwrap();
        let names: Vec<String> = s.project.sheets[0].items[n..].iter().filter_map(|i| if let sch::Kind::NetLabel(l) = &i.kind { Some(l.text.clone()) } else { None }).collect();
        assert_eq!(names, want, "{direction}");
    }
    assert!(s.run("edit.paste_array", json!({"clipboard": clip, "at": [0, 0], "count": 1, "direction": "up"})).unwrap_err().to_string().contains("direction"));
}

#[test]
fn a_line_needs_two_points_and_bad_input_changes_nothing() {
    let mut s = led();
    let before = s.project.clone();
    for points in [json!([]), json!([["3000mil", "500mil"]])] {
        let e = s.run("sch.place.drawing_tools.line", json!({"sheet": 0, "points": points})).unwrap_err().to_string();
        assert!(e.contains("two or more"), "{e}");
    }
    let e = s.run("sch.place.power_port", json!({"sheet": 0, "at": ["3000mil", "3000mil"], "net": "VCC", "style": "star"})).unwrap_err().to_string();
    assert!(e.contains("star"), "{e}");
    assert_eq!(s.project, before, "a refused line or power port changes nothing");
    let r = s.run("sch.place.power_port", json!({"sheet": 0, "at": ["3000mil", "3000mil"], "net": "VCC", "style": "arrow", "angle": 90})).unwrap();
    let id = r["id"].as_u64().unwrap();
    let sch::Kind::PowerPort(port) = item(&s, &r["id"]) else { panic!() };
    assert_eq!((port.style, port.angle), (sch::PowerStyle::Arrow, 90.0));
    s.run("edit.undo", json!({})).unwrap();
    assert!(!s.project.sheets[0].items.iter().any(|i| i.id.0 == id));
    assert_eq!(s.project, before, "undo puts the arrow power port back as it was");
}
