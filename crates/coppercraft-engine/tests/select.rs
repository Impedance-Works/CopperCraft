//! Edit > Select and Deselect by area, line, connection and toggle.

use coppercraft_engine::{Sel, Session};
use serde_json::{Value, json};

struct Fx {
    s: Session,
    /// An L shaped wire, a wire ending on its side, a junction on that spot, and a far wire.
    l: u64,
    branch: u64,
    junction: u64,
    far: u64,
    label: u64,
}

fn id(v: Value) -> u64 {
    v["id"].as_u64().unwrap()
}

fn fixture() -> Fx {
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    let l = id(s.run("sch.place.wire", json!({"sheet": 0, "points": [["1000mil", "1000mil"], ["2000mil", "1000mil"], ["2000mil", "2000mil"]]})).unwrap());
    let branch = id(s.run("sch.place.wire", json!({"sheet": 0, "points": [["2000mil", "1500mil"], ["3000mil", "1500mil"]]})).unwrap());
    let junction = id(s.run("sch.place.manual_junction", json!({"sheet": 0, "at": ["2000mil", "1500mil"]})).unwrap());
    let label = id(s.run("sch.place.net_label", json!({"sheet": 0, "at": ["3000mil", "1500mil"], "text": "SIG"})).unwrap());
    let far = id(s.run("sch.place.wire", json!({"sheet": 0, "points": [["5000mil", "5000mil"], ["6000mil", "5000mil"]]})).unwrap());
    Fx { s, l, branch, junction, far, label }
}

fn sel(id: u64) -> Sel {
    Sel::Sheet { sheet: 0, id }
}

fn selected(s: &Session) -> Vec<u64> {
    let mut v: Vec<u64> = s.selection.iter().map(|x| if let Sel::Sheet { id, .. } = x { *id } else { 0 }).collect();
    v.sort();
    v
}

fn sorted(mut v: Vec<u64>) -> Vec<u64> {
    v.sort();
    v
}

#[test]
fn inside_area_takes_only_what_is_wholly_in_it() {
    let mut f = fixture();
    // Holds the branch wire and the junction, but only part of the L.
    f.s.run("edit.select.inside_area", json!({"sheet": 0, "a": ["1900mil", "1400mil"], "b": ["3100mil", "1600mil"]})).unwrap();
    assert_eq!(selected(&f.s), sorted(vec![f.branch, f.junction]));
}

#[test]
fn lasso_on_a_sheet_takes_what_is_wholly_in_it() {
    let mut f = fixture();
    // A pentagon round the branch wire and its junction; the L and the label poke out of it.
    let pts = json!([["1900mil", "1400mil"], ["3050mil", "1400mil"], ["3050mil", "1600mil"], ["2500mil", "1700mil"], ["1900mil", "1600mil"]]);
    let r = f.s.run("edit.select.lasso_select", json!({"sheet": 0, "points": pts, "replace": true})).unwrap();
    assert_eq!(selected(&f.s), sorted(vec![f.branch, f.junction]), "{r}");
    assert!(f.s.run("edit.select.lasso_select", json!({"sheet": 0, "points": [["0mil", "0mil"], ["1mil", "1mil"]]})).is_err());
}

#[test]
fn touching_rectangle_takes_what_crosses_it() {
    let mut f = fixture();
    f.s.run("edit.select.touching_rectangle", json!({"sheet": 0, "a": ["1900mil", "1400mil"], "b": ["3100mil", "1600mil"]})).unwrap();
    let got = selected(&f.s);
    assert!(got.contains(&f.l) && got.contains(&f.branch) && got.contains(&f.junction) && got.contains(&f.label), "{got:?}");
    assert!(!got.contains(&f.far));
}

#[test]
fn touching_rectangle_takes_a_polyline_along_its_path_not_its_box() {
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    let l = id(s.run("sch.place.drawing_tools.line", json!({"sheet": 0, "points": [["1000mil", "1000mil"], ["2000mil", "1000mil"], ["2000mil", "2000mil"]]})).unwrap());
    // The empty corner of the polyline's box holds none of it.
    s.run("edit.select.touching_rectangle", json!({"sheet": 0, "a": ["1100mil", "1500mil"], "b": ["1300mil", "1700mil"], "replace": true})).unwrap();
    assert!(s.selection.is_empty(), "{:?}", s.selection);
    // A rectangle across a leg takes it.
    s.run("edit.select.touching_rectangle", json!({"sheet": 0, "a": ["1400mil", "900mil"], "b": ["1600mil", "1100mil"], "replace": true})).unwrap();
    assert_eq!(s.selection, vec![sel(l)]);
}

#[test]
fn outside_area_takes_the_rest_and_selects_add_up() {
    let mut f = fixture();
    f.s.run("edit.select.outside_area", json!({"sheet": 0, "a": ["500mil", "500mil"], "b": ["3500mil", "2500mil"]})).unwrap();
    assert_eq!(selected(&f.s), vec![f.far]);
    // A second select adds; `replace` starts over.
    f.s.run("edit.select.inside_area", json!({"sheet": 0, "a": ["1900mil", "1400mil"], "b": ["3100mil", "1600mil"]})).unwrap();
    assert!(selected(&f.s).contains(&f.far) && selected(&f.s).contains(&f.branch));
    f.s.run("edit.select.inside_area", json!({"sheet": 0, "a": ["4000mil", "4000mil"], "b": ["7000mil", "6000mil"], "replace": true})).unwrap();
    assert_eq!(selected(&f.s), vec![f.far]);
}

#[test]
fn touching_line_takes_what_the_line_crosses() {
    let mut f = fixture();
    // A vertical line at x = 1500 mil crosses the L's bottom run and nothing else.
    let r = f.s.run("edit.select.touching_line", json!({"sheet": 0, "a": ["1500mil", "500mil"], "b": ["1500mil", "1200mil"]})).unwrap();
    assert_eq!(r["matched"], 1);
    assert_eq!(selected(&f.s), vec![f.l]);
    // A line along the branch's height crosses the branch and the L's right side (and the junction).
    f.s.run("edit.select.touching_line", json!({"sheet": 0, "a": ["1500mil", "1500mil"], "b": ["2500mil", "1500mil"], "replace": true})).unwrap();
    let got = selected(&f.s);
    assert!(got.contains(&f.l) && got.contains(&f.branch) && got.contains(&f.junction) && !got.contains(&f.far), "{got:?}");
}

#[test]
fn connection_selects_the_whole_run_and_what_sits_on_it() {
    let mut f = fixture();
    // Picking the L by a point on it gets the branch (ends on its side), the junction and the label too.
    f.s.run("edit.select.connection", json!({"sheet": 0, "at": ["1500mil", "1000mil"]})).unwrap();
    assert_eq!(selected(&f.s), sorted(vec![f.l, f.branch, f.junction, f.label]));
    // From the label, the same connection.
    f.s.run("edit.select", json!({"items": []})).unwrap();
    f.s.run("edit.select.connection", json!({"item": sel(f.label)})).unwrap();
    assert_eq!(selected(&f.s), sorted(vec![f.l, f.branch, f.junction, f.label]));
    // The far wire is a connection of its own.
    f.s.run("edit.select.connection", json!({"sheet": 0, "at": ["5500mil", "5000mil"], "replace": true})).unwrap();
    assert_eq!(selected(&f.s), vec![f.far]);
    let e = f.s.run("edit.select.connection", json!({"sheet": 0, "at": ["9000mil", "9000mil"]})).unwrap_err().to_string();
    assert!(e.contains("nothing at that point"), "{e}");
}

#[test]
fn toggle_flips_one_object() {
    let mut f = fixture();
    f.s.run("edit.select.toggle_selection", json!({"sheet": 0, "at": ["5500mil", "5000mil"]})).unwrap();
    assert_eq!(selected(&f.s), vec![f.far]);
    f.s.run("edit.select.toggle_selection", json!({"item": sel(f.l)})).unwrap();
    assert_eq!(selected(&f.s), sorted(vec![f.far, f.l]));
    f.s.run("edit.deselect.toggle_selection", json!({"item": sel(f.far)})).unwrap();
    assert_eq!(selected(&f.s), vec![f.l]);
}

#[test]
fn deselect_takes_objects_out() {
    let mut f = fixture();
    f.s.run("edit.select.touching_rectangle", json!({"sheet": 0, "a": ["0mil", "0mil"], "b": ["7000mil", "7000mil"]})).unwrap();
    assert_eq!(selected(&f.s).len(), 5);
    f.s.run("edit.deselect.inside_area", json!({"sheet": 0, "a": ["4000mil", "4000mil"], "b": ["7000mil", "6000mil"]})).unwrap();
    assert!(!selected(&f.s).contains(&f.far));
    assert_eq!(selected(&f.s).len(), 4);
    f.s.run("edit.deselect.outside_area", json!({"sheet": 0, "a": ["1900mil", "1400mil"], "b": ["3100mil", "1600mil"]})).unwrap();
    // The L crosses the box and the label sits in it, so nothing else is outside it.
    assert_eq!(selected(&f.s), sorted(vec![f.l, f.branch, f.junction, f.label]));
    f.s.run("edit.deselect.touching_line", json!({"sheet": 0, "a": ["2500mil", "1000mil"], "b": ["2500mil", "2000mil"]})).unwrap();
    assert_eq!(selected(&f.s), sorted(vec![f.l, f.junction, f.label]));
    f.s.run("edit.deselect.touching_rectangle", json!({"sheet": 0, "a": ["1900mil", "1400mil"], "b": ["2100mil", "1600mil"]})).unwrap();
    assert_eq!(selected(&f.s), vec![f.label]);
}

#[test]
fn a_differential_pair_directive_is_selected_on_its_mark_at_every_angle() {
    let mil = 25_400;
    let at = coppercraft_model::geom::pt(1000 * mil, 1000 * mil);
    for angle in [0.0, 90.0, 180.0, 270.0] {
        let mut s = coppercraft_engine::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[at.x, at.y], [at.x + 1000 * mil, at.y]]})).unwrap();
        let id = id(s.run("sch.place.directives.parameter_set", json!({"sheet": 0, "at": [at.x, at.y], "name": "DIFFPAIR", "params": {"DifferentialPair": "USB"}, "angle": angle})).unwrap());
        let [lower, upper] = coppercraft_model::sch_look::diff_pair(at, angle);
        let boxed: coppercraft_model::geom::Rect = lower.iter().chain(upper.iter()).copied().collect();
        let mid = boxed.centre();
        s.run("edit.select.toggle_selection", json!({"sheet": 0, "at": [mid.x, mid.y]})).unwrap();
        assert_eq!(s.selection, vec![sel(id)], "the mark at {angle} degrees");
    }
    // A wire above the mark still wins on the wire itself.
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    let w = id(s.run("sch.place.wire", json!({"sheet": 0, "points": [[at.x + 20 * mil, at.y + 70 * mil], [at.x + 300 * mil, at.y + 70 * mil]]})).unwrap());
    s.run("sch.place.directives.parameter_set", json!({"sheet": 0, "at": [at.x, at.y], "name": "DIFFPAIR", "params": {"DifferentialPair": "USB"}})).unwrap();
    s.run("edit.select.toggle_selection", json!({"sheet": 0, "at": [at.x + 120 * mil, at.y + 70 * mil]})).unwrap();
    assert_eq!(s.selection, vec![sel(w)]);
}

#[test]
fn a_differential_pair_marks_click_box_covers_its_longer_mark_with_a_value() {
    let mil = 25_400;
    let at = coppercraft_model::geom::pt(1000 * mil, 1000 * mil);
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s.run("sch.place.wire", json!({"sheet": 0, "points": [[at.x, at.y], [at.x + 1000 * mil, at.y]]})).unwrap();
    let id = id(s.run("sch.place.directives.parameter_set", json!({"sheet": 0, "at": [at.x, at.y], "name": "DIFFPAIR", "params": {"DifferentialPair": "USB", "Impedance": "100R diff"}})).unwrap());
    // This point lies on the longer mark only: past the plain mark's 224 mil end by more than the
    // tolerance.
    let loner = coppercraft_model::geom::pt(at.x + 240 * mil, at.y + 39 * mil);
    s.run("edit.select.toggle_selection", json!({"sheet": 0, "at": [loner.x, loner.y], "tolerance": "1mil"})).unwrap();
    assert_eq!(s.selection, vec![sel(id)]);
}

/// The directive as its command places it, which has no name.
#[test]
fn a_placed_differential_pair_directive_is_selected_on_its_mark() {
    for polarity in ["positive", "negative"] {
        let mut s = coppercraft_engine::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.wire", json!({"sheet": 0, "points": [["1000mil", "1000mil"], ["2000mil", "1000mil"]]})).unwrap();
        let id = id(s.run("sch.place.directives.differential_pair", json!({"sheet": 0, "at": ["1000mil", "1000mil"], "name": "USB", "polarity": polarity})).unwrap());
        // Over the ring of other directives.
        s.run("edit.select.toggle_selection", json!({"sheet": 0, "at": ["1127mil", "1076mil"], "tolerance": "1mil"})).unwrap();
        assert_eq!(s.selection, vec![sel(id)], "{polarity}");
    }
}

#[test]
fn boards_select_by_area_too() {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    let track = |s: &mut Session, y: &str| s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["1mm", y], ["5mm", y]], "width": "0.25mm"})).unwrap()["ids"][0].as_u64().unwrap();
    let t1 = track(&mut s, "1mm");
    let t2 = track(&mut s, "9mm");
    s.run("edit.select.inside_area", json!({"board": 0, "a": ["0mm", "0mm"], "b": ["6mm", "2mm"]})).unwrap();
    assert_eq!(s.selection, vec![Sel::Board { board: 0, id: t1 }]);
    s.run("edit.select.touching_line", json!({"board": 0, "a": ["3mm", "8mm"], "b": ["3mm", "10mm"]})).unwrap();
    assert!(s.selection.contains(&Sel::Board { board: 0, id: t2 }));
}

#[test]
fn touching_a_rotated_part_means_touching_its_pads_not_its_box() {
    use coppercraft_model::geom::{BoardPlacement, pt};
    use coppercraft_model::{Id, pcb};
    let mm = 1_000_000;
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    let pad = |x: i64| pcb::Item { id: Id(0), origin: None, net: None, kind: pcb::Kind::Pad(pcb::Pad { name: "1".into(), at: pt(x, 0), angle: 0.0, layer: pcb::Layer::Copper(0), shape: pcb::PadShape::Rect, size: pt(mm * 8 / 10, mm * 6 / 10), bottom: None, mid: None, expansion: Default::default(), hole: None, net: None }) };
    let fp = pcb::Footprint { name: "0603".into(), items: vec![pad(-mm), pad(mm)], ..Default::default() };
    let placement = BoardPlacement { at: pt(10 * mm, 10 * mm), rotation: 23.0, mirror: false };
    s.project.boards[0].components.push(pcb::Component { part: Default::default(), id: Id(900), origin: None, designator: "R1".into(), placement, footprint: fp, params: vec![], unique_id: "u".into(), locked: false }.into());
    // The upper left corner of the part's old box holds no copper.
    s.run("edit.select.touching_rectangle", json!({"board": 0, "a": ["8.6mm", "10.9mm"], "b": ["9.0mm", "11.4mm"]})).unwrap();
    assert!(s.selection.is_empty(), "{:?}", s.selection);
    // A rectangle on one pad takes the part.
    s.run("edit.select.touching_rectangle", json!({"board": 0, "a": ["10.7mm", "10.2mm"], "b": ["11.2mm", "10.7mm"]})).unwrap();
    assert_eq!(s.selection, vec![Sel::Board { board: 0, id: 900 }]);
}

#[test]
fn a_pour_is_touched_by_its_outline_or_when_wholly_inside_not_by_a_rectangle_in_its_area() {
    use coppercraft_model::geom::pt;
    use coppercraft_model::{Id, pcb};
    let mm = 1_000_000;
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    let outline = vec![pt(0, 0), pt(20 * mm, 0), pt(20 * mm, 20 * mm), pt(0, 20 * mm)];
    let pour = pcb::Pour { name: "GND".into(), layer: pcb::Layer::Copper(0), outline, net: None, order: 0, remove_islands: false, settings: Default::default(), fill: Default::default(), poured: 0 };
    s.project.boards[0].items.push(pcb::Item { id: Id(901), origin: None, net: None, kind: pcb::Kind::Pour(pour) }.into());
    let pick = |s: &mut Session, a: [&str; 2], b: [&str; 2]| {
        s.run("edit.select.touching_rectangle", json!({"board": 0, "a": a, "b": b, "replace": true})).unwrap();
        s.selection.clone()
    };
    assert!(pick(&mut s, ["5mm", "5mm"], ["8mm", "8mm"]).is_empty(), "a rectangle inside the area misses it");
    assert_eq!(pick(&mut s, ["-1mm", "5mm"], ["2mm", "8mm"]), vec![Sel::Board { board: 0, id: 901 }], "crossing the outline selects it");
    assert_eq!(pick(&mut s, ["-5mm", "-5mm"], ["30mm", "30mm"]), vec![Sel::Board { board: 0, id: 901 }], "wholly inside the rectangle selects it");
    // A click inside takes it when nothing else is there.
    s.selection.clear();
    s.run("edit.select.toggle_selection", json!({"board": 0, "at": ["10mm", "10mm"]})).unwrap();
    assert_eq!(s.selection, vec![Sel::Board { board: 0, id: 901 }]);
}
