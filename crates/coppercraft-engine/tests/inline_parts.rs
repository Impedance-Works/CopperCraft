//! A two-pin part put on a wire sits in line with it: with `inline` the piece of wire between its
//! pins is taken out, by the command that placed, moved or pasted the part, or drew the wire.

use coppercraft_engine::Session;
use coppercraft_model::sch;
use serde_json::{Value, json};

const MIL: i64 = 25_400;

fn sheet() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s
}

fn at(p: &[(i64, i64)]) -> Value {
    json!(p.iter().map(|(x, y)| [x * MIL, y * MIL]).collect::<Vec<_>>())
}

fn wire(s: &mut Session, p: &[(i64, i64)]) -> u64 {
    s.run("sch.place.wire", json!({"sheet": 0, "points": at(p)})).unwrap()["id"].as_u64().unwrap()
}

/// A resistor in the middle of (x, y): its pins are 200 mil each way along the wire.
fn resistor(s: &mut Session, d: &str, (x, y): (i64, i64), rotation: i64, inline: bool) -> Value {
    s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [x * MIL, y * MIL], "rotation": rotation, "designator": d, "inline": inline})).unwrap()
}

/// Every wire on the sheet, in mils.
fn wires(s: &Session) -> Vec<Vec<(i64, i64)>> {
    s.project.sheets[0].items.iter().filter_map(|i| if let sch::Kind::Wire { points, .. } = &i.kind { Some(points.iter().map(|p| (p.x / MIL, p.y / MIL)).collect()) } else { None }).collect()
}

fn net(s: &Session, pin: &str) -> Option<String> {
    let (d, n) = pin.split_once('.').unwrap();
    coppercraft_connect::netlist(&s.project).net_of(d, n).map(String::from)
}

/// The two pins of `d` are on nets of their own.
fn apart(s: &Session, d: &str) -> bool {
    let nets = ["1", "2"].map(|n| net(s, &format!("{d}.{n}")));
    nets[0].is_some() && nets[1].is_some() && nets[0] != nets[1]
}

fn moved(id: &Value, dx: i64, dy: i64) -> Value {
    json!({"items": [{"in": "sheet", "sheet": 0, "id": id}], "dx": dx * MIL, "dy": dy * MIL, "inline": true})
}

/// Resistors R8 and R9 on the ends of the test wire, so that each half of it is a net.
fn ends(s: &mut Session, [a, b]: [(i64, i64); 2]) {
    resistor(s, "R8", (a.0 - 200, a.1), 0, false);
    resistor(s, "R9", (b.0 + 200, b.1), 0, false);
}

/// Name the wire at both ends, A and B, so that each half of it is a net.
fn name(s: &mut Session, ends: [(i64, i64); 2]) {
    for (text, (x, y)) in ["A", "B"].into_iter().zip(ends) {
        s.run("sch.place.net_label", json!({"sheet": 0, "at": [x * MIL, y * MIL], "text": text})).unwrap();
    }
}

#[test]
fn a_part_on_a_level_wire_splits_it_and_undo_puts_both_back() {
    let mut s = sheet();
    ends(&mut s, [(1000, 1000), (3000, 1000)]);
    let id = wire(&mut s, &[(1000, 1000), (3000, 1000)]);
    let (before, steps) = (s.project.clone(), s.undo.len());
    let out = resistor(&mut s, "R1", (2000, 1000), 0, true);
    assert_eq!(wires(&s), [vec![(1000, 1000), (1800, 1000)], vec![(2200, 1000), (3000, 1000)]]);
    let split = &out["wires_split"][0];
    assert_eq!((&split["wire"], &split["designator"], &split["part"]), (&json!(id), &json!("R1"), &out["id"]));
    assert_eq!(split["wires"].as_array().unwrap().len(), 2);
    assert_eq!(split["wires"][0], json!(id), "the first piece keeps the wire's id");
    assert!(out["message"].as_str().unwrap().contains("in line"), "{out}");
    assert!(apart(&s, "R1"));
    let joined = |a, b| net(&s, a).is_some() && net(&s, a) == net(&s, b);
    assert!(joined("R8.2", "R1.1") && joined("R1.2", "R9.1"), "each half reaches its own pin");
    assert_eq!(s.undo.len(), steps + 1);
    s.run("edit.undo", json!({})).unwrap();
    assert_eq!(s.project.sheets, before.sheets);
}

#[test]
fn an_upright_part_splits_an_upright_wire_drawn_either_way() {
    for up in [true, false] {
        let mut s = sheet();
        let mut p = [(1000, 1000), (1000, 3000)];
        if !up { p.reverse() }
        wire(&mut s, &p);
        name(&mut s, p);
        resistor(&mut s, "R1", (1000, 2000), 90, true);
        let mut left = wires(&s);
        left.iter_mut().for_each(|w| w.sort_unstable());
        left.sort_unstable();
        assert_eq!(left, [vec![(1000, 1000), (1000, 1800)], vec![(1000, 2200), (1000, 3000)]]);
        assert!(apart(&s, "R1"));
    }
}

#[test]
fn a_wire_with_corners_keeps_them_and_one_round_a_corner_is_left() {
    let path = [(1000, 1000), (1000, 2000), (3000, 2000), (3000, 1000)];
    let mut s = sheet();
    wire(&mut s, &path);
    name(&mut s, [path[0], path[3]]);
    resistor(&mut s, "R1", (2000, 2000), 0, true);
    assert_eq!(wires(&s), [vec![(1000, 1000), (1000, 2000), (1800, 2000)], vec![(2200, 2000), (3000, 2000), (3000, 1000)]]);
    assert!(apart(&s, "R1"));

    // A wire that goes round from one pin to the other is not one straight piece.
    let mut s = sheet();
    let round = [(1800, 1000), (1800, 1500), (2200, 1500), (2200, 1000)];
    wire(&mut s, &round);
    let out = resistor(&mut s, "R1", (2000, 1000), 0, true);
    assert!(out.get("wires_split").is_none());
    assert_eq!(wires(&s), [round.to_vec()]);
}

#[test]
fn points_along_a_straight_wire_do_not_matter_and_stay_elsewhere() {
    let mut s = sheet();
    wire(&mut s, &[(1000, 1000), (1500, 1000), (1800, 1000), (2000, 1000), (3000, 1000)]);
    resistor(&mut s, "R1", (2000, 1000), 0, true);
    assert_eq!(wires(&s), [vec![(1000, 1000), (1500, 1000), (1800, 1000)], vec![(2200, 1000), (3000, 1000)]]);
}

#[test]
fn a_part_at_the_end_of_a_wire_leaves_one_piece() {
    let mut s = sheet();
    let id = wire(&mut s, &[(1000, 1000), (2200, 1000)]);
    let out = resistor(&mut s, "R1", (2000, 1000), 0, true);
    assert_eq!(wires(&s), [vec![(1000, 1000), (1800, 1000)]]);
    assert_eq!(out["wires_split"][0]["wires"], json!([id]));
}

#[test]
fn something_else_joined_between_the_pins_leaves_the_wire() {
    let p = json!([2000 * MIL, 1000 * MIL]);
    type Put<'a> = Box<dyn Fn(&mut Session) + 'a>;
    let run = |id: &'static str, v: Value| -> Put { Box::new(move |s| { s.run(id, v.clone()).unwrap(); }) };
    let cases: Vec<(&str, Put)> = vec![
        ("junction", run("sch.place.manual_junction", json!({"sheet": 0, "at": p}))),
        ("net label", run("sch.place.net_label", json!({"sheet": 0, "at": p, "text": "SDA"}))),
        ("power port", run("sch.place.power_port", json!({"sheet": 0, "at": p, "net": "GND"}))),
        ("port", run("sch.place.port", json!({"sheet": 0, "at": p, "name": "OUT"}))),
        ("another pin", Box::new(|s| { resistor(s, "R2", (2000, 1200), 90, false); })),
        ("a wire that ends there", Box::new(|s| { wire(s, &[(2000, 1000), (2000, 2000)]); })),
        ("a second wire over it", Box::new(|s| { wire(s, &[(1500, 1000), (2500, 1000)]); })),
    ];
    for (what, put) in cases {
        let mut s = sheet();
        wire(&mut s, &[(1000, 1000), (3000, 1000)]);
        put(&mut s);
        let before = wires(&s);
        let out = resistor(&mut s, "R1", (2000, 1000), 0, true);
        assert_eq!(wires(&s), before, "{what}");
        assert!(out.get("wires_split").is_none(), "{what}");
        let erc = s.run("sch.erc", json!({})).unwrap().to_string();
        assert!(erc.contains("wire_through_pin"), "{what}: ERC says it is shorted");
    }
}

#[test]
fn a_wire_that_only_crosses_does_not_stop_the_cut() {
    let mut s = sheet();
    wire(&mut s, &[(1000, 1000), (3000, 1000)]);
    wire(&mut s, &[(2000, 500), (2000, 1500)]);
    name(&mut s, [(1000, 1000), (3000, 1000)]);
    resistor(&mut s, "R1", (2000, 1000), 0, true);
    assert_eq!(wires(&s).len(), 3);
    assert!(apart(&s, "R1"));
}

#[test]
fn bigger_parts_and_parts_off_the_wire_leave_it() {
    let mut s = sheet();
    let long = vec![(0, 1000), (6000, 1000)];
    wire(&mut s, &long);
    // Square to the wire with only its middle on it, and with one pin on it.
    resistor(&mut s, "R1", (1000, 1000), 90, true);
    resistor(&mut s, "R2", (2000, 1200), 90, true);
    let u = s.run("sch.place.part", json!({"sheet": 0, "part": "HDR-1x04-2.54", "at": [4000 * MIL, 3000 * MIL], "designator": "J1", "inline": true})).unwrap();
    let pins = u["pins"].as_array().unwrap();
    let pin = |k: usize| (pins[k]["at"]["x"].as_i64().or(pins[k]["at"][0].as_i64()).unwrap() / MIL, pins[k]["at"]["y"].as_i64().or(pins[k]["at"][1].as_i64()).unwrap() / MIL);
    assert_eq!(wires(&s), [long]);
    // A wire straight down the header, over all of its pins.
    let (x, y) = pin(0);
    let side = vec![(x, y + 1000), (x, y - 1000)];
    wire(&mut s, &side);
    let out = s.run("edit.move", moved(&u["id"], 0, 100)).unwrap();
    assert!(out.get("wires_split").is_none());
    assert_eq!(wires(&s)[1], side);
}

#[test]
fn a_part_dropped_on_a_wire_splits_it_in_the_same_step() {
    for cmd in ["edit.move", "sch.drag"] {
        let mut s = sheet();
        let id = resistor(&mut s, "R1", (2000, 2000), 0, false)["id"].clone();
        wire(&mut s, &[(1000, 1000), (3000, 1000)]);
        name(&mut s, [(1000, 1000), (3000, 1000)]);
        let before = s.project.clone();
        let shown = s.preview(cmd, moved(&id, 0, -1000)).unwrap();
        assert_eq!(s.project, before, "{cmd}: a preview leaves the wire");
        let out = s.run(cmd, moved(&id, 0, -1000)).unwrap();
        assert_eq!(out["wires_split"].as_array().map(Vec::len), Some(1), "{cmd}");
        assert_eq!(wires(&s).len(), 2, "{cmd}");
        assert!(apart(&s, "R1"), "{cmd}");
        assert_eq!(shown.sheets[0].items.len(), s.project.sheets[0].items.len(), "{cmd}: the preview shows the cut");
        s.run("edit.undo", json!({})).unwrap();
        assert_eq!(s.project.sheets, before.sheets, "{cmd}");
    }
}

#[test]
fn a_wire_that_moves_or_stretches_with_the_part_is_left() {
    // A resistor with a wire over it, moved together, stays as it was drawn.
    let mut s = sheet();
    let id = resistor(&mut s, "R1", (2000, 1000), 0, false)["id"].clone();
    let w = wire(&mut s, &[(1000, 1000), (3000, 1000)]);
    let both = json!({"items": [{"in": "sheet", "sheet": 0, "id": id}, {"in": "sheet", "sheet": 0, "id": w}], "dx": 0, "dy": 100 * MIL, "inline": true});
    s.run("edit.move", both).unwrap();
    assert_eq!(wires(&s), [vec![(1000, 1100), (3000, 1100)]]);
    // Dragged back past where its own wire comes from, the wire on pin 1 is not cut off it.
    let mut s = sheet();
    let id = resistor(&mut s, "R1", (2000, 1000), 0, false)["id"].clone();
    wire(&mut s, &[(1500, 1000), (1800, 1000)]);
    let out = s.run("sch.drag", moved(&id, -1000, 0)).unwrap();
    assert!(out.get("wires_split").is_none(), "{out}");
}

#[test]
fn pasted_and_duplicated_parts_split_the_wire_they_land_on() {
    let mut s = sheet();
    let id = resistor(&mut s, "R1", (2000, 3000), 0, false)["id"].clone();
    wire(&mut s, &[(1000, 1000), (5000, 1000)]);
    let items = json!([{"in": "sheet", "sheet": 0, "id": id}]);
    let clip = s.run("edit.copy", json!({"items": items})).unwrap()["clipboard"].clone();
    let split = |out: Value| out["wires_split"].as_array().map_or(0, Vec::len);
    let start = s.project.clone();
    for cmd in ["edit.paste", "edit.paste_special"] {
        assert_eq!(split(s.run(cmd, json!({"clipboard": clip, "at": [2000 * MIL, 1000 * MIL], "sheet": 0, "inline": true})).unwrap()), 1, "{cmd}");
        assert_eq!(wires(&s), [vec![(1000, 1000), (1800, 1000)], vec![(2200, 1000), (5000, 1000)]], "{cmd}");
        s.run("edit.undo", json!({})).unwrap();
        assert_eq!(s.project.sheets, start.sheets, "{cmd}");
    }
    assert_eq!(split(s.run("edit.duplicate", json!({"items": items, "offset": [0, -2000 * MIL], "inline": true})).unwrap()), 1);
    s.run("edit.undo", json!({})).unwrap();
    // Three in a row on the one wire: every copy gets its own gap.
    let row = json!({"clipboard": clip, "at": [2000 * MIL, 1000 * MIL], "count": 3, "step": [1000 * MIL, 0], "sheet": 0, "inline": true});
    assert_eq!(split(s.run("edit.paste_array", row).unwrap()), 3);
    assert_eq!(wires(&s), [vec![(1000, 1000), (1800, 1000)], vec![(2200, 1000), (2800, 1000)], vec![(3200, 1000), (3800, 1000)], vec![(4200, 1000), (5000, 1000)]]);
}

#[test]
fn a_wire_drawn_through_parts_stops_at_their_pins() {
    let mut s = sheet();
    ends(&mut s, [(1000, 1000), (5000, 1000)]);
    resistor(&mut s, "R1", (2000, 1000), 0, false);
    resistor(&mut s, "R2", (3500, 1000), 0, false);
    // Off the wire's line: nothing of it changes.
    resistor(&mut s, "R3", (3000, 1000), 90, false);
    let steps = s.undo.len();
    let out = s.run("sch.place.wire", json!({"sheet": 0, "points": at(&[(1000, 1000), (5000, 1000)]), "color": "#FF0000", "inline": true})).unwrap();
    assert_eq!(wires(&s), [vec![(1000, 1000), (1800, 1000)], vec![(2200, 1000), (3300, 1000)], vec![(3700, 1000), (5000, 1000)]]);
    assert_eq!(out["wires_split"].as_array().unwrap().len(), 2);
    assert!(apart(&s, "R1") && apart(&s, "R2"));
    assert_eq!(net(&s, "R1.2"), net(&s, "R2.1"));
    let styles: Vec<_> = s.project.sheets[0].items.iter().filter_map(|i| if let sch::Kind::Wire { style, .. } = &i.kind { Some(*style) } else { None }).collect();
    assert!(styles.windows(2).all(|w| w[0] == w[1]) && styles[0] != Default::default(), "every piece keeps the colour");
    assert_eq!(s.undo.len(), steps + 1);
}

#[test]
fn a_wire_drawn_from_or_to_a_pin_is_what_was_asked_for() {
    for p in [[(1800, 1000), (2200, 1000)], [(1800, 1000), (3000, 1000)], [(1000, 1000), (2200, 1000)]] {
        let mut s = sheet();
        resistor(&mut s, "R1", (2000, 1000), 0, false);
        let out = s.run("sch.place.wire", json!({"sheet": 0, "points": at(&p), "inline": true})).unwrap();
        assert!(out.get("wires_split").is_none());
        assert_eq!(wires(&s), [p.to_vec()], "the wire starts or ends on the part itself, so it is left for ERC");
    }
}

#[test]
fn without_inline_nothing_is_cut_and_the_result_says_so() {
    let mut s = sheet();
    wire(&mut s, &[(1000, 1000), (3000, 1000)]);
    let out = resistor(&mut s, "R1", (2000, 1000), 0, false);
    assert_eq!(wires(&s), [vec![(1000, 1000), (3000, 1000)]], "an old script draws what it drew before");
    let warning = out["warnings"][0].as_str().unwrap();
    assert!(warning.contains("R1") && warning.contains("inline"), "{warning}");
    let clear = resistor(&mut s, "R2", (2000, 3000), 0, false);
    assert!(clear.get("warnings").is_none());
    // Saving and opening leaves the wire too.
    let dir = std::env::temp_dir().join(format!("coppercraft-inline-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.ccprj");
    s.run("project.save_as", json!({"path": file})).unwrap();
    let mut opened = coppercraft_engine::session();
    opened.run("project.open", json!({"path": file})).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(wires(&opened), wires(&s));
}

#[test]
fn a_wire_down_the_pins_of_a_connector_is_not_cut() {
    for part in ["HDR-1x02-2.54", "JST-PH-2", "TERM-2-5.08"] {
        let mut s = sheet();
        let j = s.run("sch.place.part", json!({"sheet": 0, "part": part, "at": [4000 * MIL, 3000 * MIL], "designator": "J1"})).unwrap();
        let sch::Kind::Component(c) = &s.project.sheets[0].items[0].kind else { panic!() };
        let pins: Vec<_> = c.symbol.pins.iter().map(|p| c.placement.apply(p.hot())).collect();
        let x = pins[0].x / MIL;
        assert_eq!((pins.len(), pins[1].x / MIL), (2, x), "{part}");
        let line = vec![(x, 5000), (x, 1000)];
        let out = s.run("sch.place.wire", json!({"sheet": 0, "points": at(&line), "inline": true})).unwrap();
        assert!(out.get("wires_split").is_none(), "{part}");
        for dy in [100, -100] {
            let out = s.run("edit.move", moved(&j["id"], 0, dy)).unwrap();
            assert!(out.get("wires_split").is_none(), "{part}");
        }
        assert_eq!(wires(&s), [line], "{part}");
    }
}

#[test]
fn moving_a_part_away_and_back_leaves_wires_drawn_to_its_pins() {
    for p in [[(1800, 1000), (2200, 1000)], [(1800, 1000), (3000, 1000)], [(1000, 1000), (2200, 1000)]] {
        let mut s = sheet();
        let id = resistor(&mut s, "R1", (2000, 1000), 0, false)["id"].clone();
        wire(&mut s, &p);
        s.run("edit.move", moved(&id, 0, 1000)).unwrap();
        let out = s.run("edit.move", moved(&id, 0, -1000)).unwrap();
        assert_eq!(wires(&s), [p.to_vec()]);
        assert_eq!(out["shorted"], json!(["R1"]), "{out}");
    }
}

#[test]
fn parts_side_by_side_moved_onto_a_wire_all_go_in_line() {
    let mut s = sheet();
    let items: Vec<Value> = [1600, 2000, 2400].iter().enumerate().map(|(k, x)| {
        let id = resistor(&mut s, &format!("R{}", k + 1), (*x, 3000), 0, false)["id"].clone();
        json!({"in": "sheet", "sheet": 0, "id": id})
    }).collect();
    wire(&mut s, &[(1000, 1000), (3000, 1000)]);
    let out = s.run("edit.move", json!({"items": items, "dx": 0, "dy": -2000 * MIL, "inline": true})).unwrap();
    assert_eq!(out["wires_split"].as_array().map(Vec::len), Some(3), "{out}");
    assert_eq!(wires(&s), [vec![(1000, 1000), (1400, 1000)], vec![(2600, 1000), (3000, 1000)]]);
}

#[test]
fn a_no_erc_mark_between_the_pins_keeps_the_wire() {
    let mut s = sheet();
    let line = vec![(1000, 1000), (3000, 1000)];
    wire(&mut s, &line);
    s.project.sheets[0].items.push(sch::Item { id: coppercraft_model::Id(900_000), origin: None, style: Default::default(), kind: sch::Kind::NoErc { at: coppercraft_model::geom::pt(2000 * MIL, 1000 * MIL), violation: None } }.into());
    let out = resistor(&mut s, "R1", (2000, 1000), 0, true);
    assert_eq!(wires(&s), [line]);
    assert!(out.get("wires_split").is_none() && out.get("warnings").is_none(), "{out}");
}

#[test]
fn two_wires_that_meet_between_the_pins_stay_and_the_result_says_shorted() {
    let halves = [vec![(1000, 1000), (2000, 1000)], vec![(2000, 1000), (3000, 1000)]];
    for inline in [true, false] {
        let mut s = sheet();
        halves.iter().for_each(|w| { wire(&mut s, w); });
        let out = resistor(&mut s, "R1", (2000, 1000), 0, inline);
        assert_eq!(wires(&s), halves);
        assert_eq!(out["shorted"], json!(["R1"]), "{out}");
        assert!(out["warnings"][0].as_str().unwrap().contains("both pins of R1"));
        assert!(out["message"].as_str().unwrap().contains("R1 shorted out"), "{out}");
    }
    // With a gap between them nothing is shorted.
    let mut s = sheet();
    wire(&mut s, &[(1000, 1000), (1900, 1000)]);
    wire(&mut s, &[(2100, 1000), (3000, 1000)]);
    let out = resistor(&mut s, "R1", (2000, 1000), 0, true);
    assert!(out.get("shorted").is_none(), "{out}");
}

#[test]
fn a_harness_line_under_a_part_is_not_cut() {
    let mut s = sheet();
    let line = [coppercraft_model::geom::pt(1000 * MIL, 1000 * MIL), coppercraft_model::geom::pt(3000 * MIL, 1000 * MIL)];
    let kind = sch::Kind::SignalHarness { points: line.to_vec(), name: "H".into(), width: None };
    s.project.sheets[0].items.push(sch::Item { id: coppercraft_model::Id(900_000), origin: None, style: Default::default(), kind: kind.clone() }.into());
    let out = resistor(&mut s, "R1", (2000, 1000), 0, true);
    assert!(out.get("wires_split").is_none() && out.get("shorted").is_none(), "{out}");
    assert_eq!(s.project.sheets[0].items[0].kind, kind);
}

fn mask(s: &mut Session, a: (i64, i64), b: (i64, i64)) {
    let [a, b] = [a, b].map(|(x, y)| [x * MIL, y * MIL]);
    s.run("sch.place.directives.compile_mask", json!({"sheet": 0, "a": a, "b": b})).unwrap();
}

fn mark(s: &mut Session, (x, y): (i64, i64)) -> Value {
    s.run("sch.place.no_erc", json!({"sheet": 0, "at": [x * MIL, y * MIL]})).unwrap()["id"].clone()
}

#[test]
fn nothing_under_a_compile_mask_is_cut_for_or_cut_off() {
    let line = vec![(1000, 1000), (3000, 1000)];
    // Over the part; and over the end of the wire, where a piece of it would be all under the mask.
    for (a, b) in [((1400, 700), (2600, 1300)), ((1900, 700), (3100, 1300))] {
        let mut s = sheet();
        ends(&mut s, [line[0], line[1]]);
        wire(&mut s, &line);
        mask(&mut s, a, b);
        let out = resistor(&mut s, "R1", (2000, 1000), 0, true);
        assert_eq!(wires(&s), [line.clone()], "{out}");
        assert_eq!(net(&s, "R8.2"), net(&s, "R9.1"));
        assert!(net(&s, "R8.2").is_some());
        let out = s.run("edit.move", moved(&out["id"], 100, 0)).unwrap();
        assert_eq!(wires(&s), [line.clone()], "{out}");
    }
    // The wire itself is under one, and not the part.
    let mut s = sheet();
    wire(&mut s, &[(1700, 1000), (2300, 1000)]);
    mask(&mut s, (1650, 900), (2350, 1100));
    wire(&mut s, &[(1000, 2000), (3000, 2000)]);
    let out = resistor(&mut s, "R1", (2000, 1000), 0, true);
    assert_eq!(wires(&s)[0], [(1700, 1000), (2300, 1000)], "{out}");
    assert!(out.get("shorted").is_none(), "a masked wire joins nothing: {out}");
}

#[test]
fn a_no_erc_mark_on_a_pin_stops_the_cut_before_and_after_a_move() {
    let line = vec![(1000, 1000), (3000, 1000)];
    let sel = |id: &Value| json!({"in": "sheet", "sheet": 0, "id": id});
    for cmd in ["edit.move", "sch.drag"] {
        // Moved along the wire with its mark; and onto the wire from beside it, the mark with it or not.
        for (y, with_mark) in [(1000, true), (2000, true), (2000, false)] {
            let mut s = sheet();
            wire(&mut s, &line);
            let r = resistor(&mut s, "R1", (2000, y), 0, false)["id"].clone();
            let m = mark(&mut s, (1800, y));
            let items = if with_mark { json!([sel(&r), sel(&m)]) } else { json!([sel(&r)]) };
            let out = s.run(cmd, json!({"items": items, "dx": 100 * MIL, "dy": (1000 - y) * MIL, "inline": true})).unwrap();
            assert!(out.get("wires_split").is_none(), "{cmd} {y} {with_mark}: {out}");
            assert_eq!(wires(&s)[0], line, "{cmd} {y} {with_mark}");
            assert_eq!(out["shorted"], json!(["R1"]), "{cmd} {y} {with_mark}: {out}");
        }
    }
    let mut s = sheet();
    wire(&mut s, &line);
    mark(&mut s, (2200, 1000));
    assert!(resistor(&mut s, "R1", (2000, 1000), 0, true).get("wires_split").is_none());
}

#[test]
fn a_part_that_was_on_the_wire_already_is_not_cut_in_until_it_arrives() {
    let one = vec![vec![(1000, 1000), (5000, 1000)]];
    let halves = vec![vec![(1000, 1000), (2000, 1000)], vec![(2000, 1000), (5000, 1000)]];
    let bent = vec![vec![(1000, 1000), (5000, 1000), (5000, 3000), (1000, 3000)]];
    for (line, by) in [(&one, (100, 0)), (&one, (0, 0)), (&one, (1500, 0)), (&halves, (500, 0)), (&halves, (2000, 0)), (&bent, (0, 2000))] {
        for cmd in ["edit.move", "sch.drag"] {
            let mut s = sheet();
            line.iter().for_each(|w| { wire(&mut s, w); });
            let id = resistor(&mut s, "R1", (2000, 1000), 0, false)["id"].clone();
            let out = s.run(cmd, moved(&id, by.0, by.1)).unwrap();
            assert!(out.get("wires_split").is_none(), "{cmd} {by:?}: {out}");
            assert_eq!(&wires(&s), line, "{cmd} {by:?}");
            assert_eq!(out["shorted"], json!(["R1"]), "{cmd} {by:?}: {out}");
        }
    }
    // Off and back on is arriving, and so is going from one wire to another, also in line with it.
    let mut s = sheet();
    wire(&mut s, &one[0]);
    let id = resistor(&mut s, "R1", (2000, 1000), 0, false)["id"].clone();
    s.run("edit.move", moved(&id, 0, 1000)).unwrap();
    assert_eq!(s.run("edit.move", moved(&id, 0, -1000)).unwrap()["wires_split"].as_array().map(Vec::len), Some(1));
    for (second, by) in [([(1000, 2000), (3000, 2000)], (0, 1000)), ([(6000, 1000), (8000, 1000)], (5000, 0))] {
        let mut s = sheet();
        wire(&mut s, &[(1000, 1000), (3000, 1000)]);
        wire(&mut s, &second);
        let id = resistor(&mut s, "R1", (2000, 1000), 0, false)["id"].clone();
        let out = s.run("edit.move", moved(&id, by.0, by.1)).unwrap();
        assert_eq!(out["wires_split"].as_array().map(Vec::len), Some(1), "{out}");
    }
}

#[test]
fn a_part_dragged_back_over_its_own_wire_is_named_as_shorted() {
    let mut s = sheet();
    let id = resistor(&mut s, "R1", (2000, 1000), 0, false)["id"].clone();
    wire(&mut s, &[(1500, 1000), (1800, 1000)]);
    let out = s.run("sch.drag", moved(&id, -1000, 0)).unwrap();
    assert!(out.get("wires_split").is_none(), "{out}");
    assert_eq!(net(&s, "R1.1"), net(&s, "R1.2"));
    assert_eq!(out["shorted"], json!(["R1"]), "{out}");
}

#[test]
fn a_part_cut_in_but_still_joined_another_way_is_named_as_shorted() {
    // A loop round the part, and one name on both sides. Two parts to number yet are told apart.
    let mut round = sheet();
    wire(&mut round, &[(1000, 1000), (3000, 1000)]);
    wire(&mut round, &[(1000, 1000), (1000, 2000), (3000, 2000), (3000, 1000)]);
    let mut named = sheet();
    wire(&mut named, &[(1000, 1000), (3000, 1000)]);
    for x in [1000, 3000] {
        named.run("sch.place.net_label", json!({"sheet": 0, "at": [x * MIL, 1000 * MIL], "text": "A"})).unwrap();
    }
    for (s, d) in [(&mut round, "R1"), (&mut named, "R?")] {
        wire(s, &[(1000, 5000), (3000, 5000)]);
        let clear = resistor(s, d.replace('1', "2").as_str(), (2000, 5000), 0, true);
        assert!(clear.get("shorted").is_none(), "{clear}");
        let out = resistor(s, d, (2000, 1000), 0, true);
        assert_eq!(out["wires_split"].as_array().map(Vec::len), Some(1), "{out}");
        assert_eq!(out["shorted"], json!([d]), "{out}");
        assert!(out["message"].as_str().unwrap().contains(&format!("{d} shorted out")), "{out}");
    }
}

/// The sets of two or more pins that are on one net, with the two pins of each of `joined` as one.
fn groups(s: &Session, joined: &[String]) -> std::collections::BTreeSet<std::collections::BTreeSet<String>> {
    let mut all: Vec<std::collections::BTreeSet<String>> = coppercraft_connect::netlist(&s.project).nets.iter().map(|n| n.pins.iter().map(|p| format!("{}.{}", p.designator, p.pin)).collect()).collect();
    for d in joined {
        let pins = [format!("{d}.1"), format!("{d}.2")];
        let (with, mut rest): (Vec<_>, Vec<_>) = all.into_iter().partition(|g| pins.iter().any(|p| g.contains(p)));
        rest.push(with.into_iter().flatten().chain(pins).collect());
        all = rest;
    }
    all.into_iter().filter(|g| g.len() > 1).collect()
}

/// A cut may take the pins of its part from each other, and no other pin from any net.
#[test]
fn random_sheets_lose_no_other_connection_to_a_cut() {
    const ROUNDS: usize = 500;
    let mut r = super::variant_identity::Rng(0x128_c0de);
    let (mut cuts, mut beside_masks, mut still) = (0, 0, 0);
    for round in 0..ROUNDS {
        let mut s = sheet();
        let spot = |r: &mut super::variant_identity::Rng| (1000 + 200 * r.below(12) as i64, 1000 + 200 * r.below(4) as i64);
        let xy = |(x, y): (i64, i64)| json!([x * MIL, y * MIL]);
        // A long wire, which half the parts are sent to.
        let row = spot(&mut r).1;
        wire(&mut s, &[(800, row), (3600, row)]);
        for _ in 0..r.below(4) {
            let (a, mut b) = (spot(&mut r), spot(&mut r));
            if r.below(2) == 0 { b.1 = a.1 }
            if a == b { continue }
            let id = r.pick(&["sch.place.wire", "sch.place.wire", "sch.place.wire", "sch.place.wire", "sch.place.bus", "sch.place.signal_harness"]);
            let corner = (b.0, a.1);
            let line = if corner == a || corner == b { vec![a, b] } else { vec![a, corner, b] };
            s.run(id, json!({"sheet": 0, "points": at(&line)})).unwrap();
        }
        for k in 0..1 + r.below(4) {
            let upright = [0, 0, 90][r.below(3)];
            resistor(&mut s, &format!("R{}", k + 10), spot(&mut r), upright, false);
        }
        for _ in 0..r.below(3) {
            let p = spot(&mut r);
            match r.below(3) {
                0 => { s.run("sch.place.manual_junction", json!({"sheet": 0, "at": xy(p)})).unwrap(); }
                1 => { mark(&mut s, p); }
                _ => { s.run("sch.place.net_label", json!({"sheet": 0, "at": xy(p), "text": r.pick(&["A", "B"])})).unwrap(); }
            }
        }
        let masks = r.below(3);
        for _ in 0..masks {
            let p = spot(&mut r);
            mask(&mut s, (p.0 - 100, p.1 - 100), (p.0 + 300 + 200 * r.below(6) as i64, p.1 + 100 + 200 * r.below(3) as i64));
        }
        let (id, y) = s.project.sheets[0].items.iter().find_map(|i| if let sch::Kind::Component(c) = &i.kind { (c.designator == "R10").then_some((i.id.0, c.placement.at.y / MIL)) } else { None }).unwrap();
        let mut to = spot(&mut r);
        if r.below(2) == 0 { to.1 = row }
        let (cmd, mut p) = match r.below(3) {
            0 => ("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": xy(to), "designator": "R1"})),
            n => (["edit.move", "sch.drag"][n - 1], moved(&json!(id), 200 * (r.below(9) as i64 - 4), to.1 - y)),
        };
        let what = format!("round {round}: {cmd} {p}");
        p["inline"] = json!(false);
        let (start, steps) = (s.project.sheets.clone(), s.undo.len());
        if s.run(cmd, p.clone()).is_err() {
            // A drag that would leave a wire with no length is refused either way.
            p["inline"] = json!(true);
            assert!(s.run(cmd, p).is_err(), "{what}");
            continue;
        }
        let whole = groups(&s, &[]);
        // A move by nothing is no step to undo.
        if s.undo.len() > steps { s.run("edit.undo", json!({})).unwrap(); }
        p["inline"] = json!(true);
        let out = s.run(cmd, p).unwrap();
        let split: Vec<String> = out["wires_split"].as_array().into_iter().flatten().map(|c| c["designator"].as_str().unwrap().to_string()).collect();
        assert_eq!(groups(&s, &split), whole, "{what}: {out}");
        for d in &split {
            let one = net(&s, &format!("{d}.1"));
            let joined = one.is_some() && one == net(&s, &format!("{d}.2"));
            assert_eq!(out["shorted"].as_array().is_some_and(|l| l.contains(&json!(d))), joined, "{what}: {out}");
            still += usize::from(joined);
        }
        cuts += split.len();
        beside_masks += if masks > 0 { split.len() } else { 0 };
        if s.undo.len() > steps { s.run("edit.undo", json!({})).unwrap(); }
        assert_eq!(s.project.sheets, start, "{what}");
    }
    assert!(cuts > 60 && beside_masks > 30, "{cuts} cuts, {beside_masks} on sheets with masks, {still} still joined");
}

/// A hidden pin named only digits joins no net on a sheet made here, so it is not a terminal there
/// either: a part whose other pin is shown is not in line with a wire through both. An imported
/// sheet keeps Altium's rule and still cuts.
#[test]
fn a_hidden_pin_named_only_digits_is_no_terminal_on_a_sheet_made_here() {
    for imported in [false, true] {
        let mut s = sheet();
        s.project.sheets[0].imported = u32::from(imported);
        ends(&mut s, [(1000, 1000), (3000, 1000)]);
        wire(&mut s, &[(1000, 1000), (3000, 1000)]);
        let id = resistor(&mut s, "R1", (2000, 4000), 0, false)["id"].clone();
        s.run("sch.component.set_pin", json!({"designator": "R1", "pin": "2", "hidden": true})).unwrap();
        assert_eq!(net(&s, "R1.2").is_some(), imported, "imported {imported}");
        let out = s.run("edit.move", moved(&id, 0, -3000)).unwrap();
        assert_eq!(out.get("wires_split").is_some(), imported, "imported {imported}: {out}");
        assert_eq!(wires(&s).len(), if imported { 2 } else { 1 }, "imported {imported}");
    }
}
