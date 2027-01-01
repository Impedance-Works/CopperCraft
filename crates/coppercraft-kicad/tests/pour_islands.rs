//! Which copper a KiCad zone keeps when it is poured again here. The areas are those kicad-cli
//! 10.0.7 gives the same boards.

mod common;

use common::temp_dir;
use coppercraft_kicad::project::import_project;
use coppercraft_model::geom::{mm, pt};
use coppercraft_model::pcb::{Board, Kind, Layer};

fn board(test: &str, body: &str) -> Board {
    let dir = temp_dir(test);
    let file = dir.join("b.kicad_pcb");
    let head = "(kicad_pcb (version 20260206) (generator \"test\") (generator_version \"10.0\") (general (thickness 1.6)) (paper \"A4\")\n(layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))\n";
    std::fs::write(&file, format!("{head}{body})\n")).unwrap();
    let mut b = (*import_project(&file).unwrap().project.boards[0]).clone();
    std::fs::remove_dir_all(&dir).ok();
    coppercraft_pour::repour_all(&mut b).unwrap();
    b
}

fn uuid(n: usize) -> String {
    format!("(uuid \"00000000-0000-4000-8000-{n:012}\")")
}

fn zone(n: usize, name: &str, layers: &str, [x0, y0, x1, y1]: [f64; 4]) -> String {
    format!("(zone (net \"{name}\") (layers {layers}) {} (name \"{name}\") (hatch edge 0.5) (connect_pads yes (clearance 0.3)) (min_thickness 0.25) (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon (pts (xy {x0} {y0}) (xy {x1} {y0}) (xy {x1} {y1}) (xy {x0} {y1}))))\n", uuid(n))
}

fn pad(n: usize, x: f64, y: f64, net: &str) -> String {
    format!("(footprint \"p\" (layer \"F.Cu\") {} (at {x} {y}) (attr smd) (pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\") (net \"{net}\") {}))\n", uuid(n), uuid(n + 1))
}

/// The area of each piece of copper of the zone `name` on `layer`, in mm², smallest first.
fn pieces(b: &Board, name: &str, layer: Layer) -> Vec<f64> {
    let mut out: Vec<f64> = b.items.iter().filter_map(|i| match &i.kind {
        Kind::Pour(p) if p.name == name && p.layer == layer => Some(p.fill.iter().map(|f| (f.area().abs() / 1e11).round() / 10.0).collect::<Vec<_>>()),
        _ => None,
    }).flatten().collect();
    out.sort_by(f64::total_cmp);
    out
}

#[test]
fn a_zone_that_joins_nothing_keeps_its_copper() {
    // Each zone is cut in two by a track of another net.
    let mut body = format!("(gr_rect (start 0 0) (end 110 20) (stroke (width 0.1) (type default)) (fill no) (layer \"Edge.Cuts\") {})\n", uuid(1));
    for (k, (name, pad_at)) in [("NOPADS", None), ("AWAY", Some(20.0)), ("JOINED", Some(3.0)), ("TOPONLY", Some(3.0))].into_iter().enumerate() {
        let (x, n) = (5.0 + 25.0 * k as f64, 10 * (k + 1));
        body += &zone(n, name, if name == "TOPONLY" { "\"F.Cu\" \"B.Cu\"" } else { "\"F.Cu\"" }, [x, 5.0, x + 18.0, 13.0]);
        for (i, layer) in ["F.Cu", "B.Cu"].iter().enumerate() {
            body += &format!("(segment (start {} 4) (end {} 14) (width 0.5) (layer \"{layer}\") (net \"X\") {})\n", x + 6.0, x + 6.0, uuid(n + 1 + i));
        }
        body += &pad_at.map_or(String::new(), |at| pad(n + 3, x + at, 9.0, name));
    }
    let b = board("islands", &body);
    let near = |name: &str, layer: Layer, want: &[f64]| {
        let got = pieces(&b, name, layer);
        assert!(got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g - w).abs() < 0.2), "{name}: {got:?}, not {want:?}");
    };
    near("NOPADS", Layer::Copper(0), &[43.6, 91.6]);
    near("AWAY", Layer::Copper(0), &[43.6, 91.6]);
    near("JOINED", Layer::Copper(0), &[43.6]);
    near("TOPONLY", Layer::Copper(0), &[43.6]);
    // The pad is on the top, so on the bottom nothing joins.
    near("TOPONLY", Layer::Copper(1), &[43.6, 91.6]);
}

#[test]
fn rule_areas_keep_out_only_the_pours_they_forbid() {
    let area = |n: usize, [x0, y0, x1, y1]: [f64; 4], tracks: &str, vias: &str, pours: &str| {
        format!("(zone (net 0) (net_name \"\") (layer \"F.Cu\") {} (name \"R{n}\") (hatch edge 0.5) (keepout (tracks {tracks}) (vias {vias}) (pads allowed) (copperpour {pours}) (footprints allowed)) (polygon (pts (xy {x0} {y0}) (xy {x1} {y0}) (xy {x1} {y1}) (xy {x0} {y1}))))\n", uuid(n))
    };
    let mut body = format!("(gr_rect (start 0 0) (end 60 20) (stroke (width 0.1) (type default)) (fill no) (layer \"Edge.Cuts\") {})\n", uuid(1));
    body += &zone(2, "P", "\"F.Cu\"", [2.0, 2.0, 58.0, 18.0]);
    body += &pad(3, 4.0, 10.0, "P");
    body += &area(10, [10.0, 6.0, 20.0, 14.0], "allowed", "not_allowed", "allowed");
    body += &area(20, [25.0, 6.0, 35.0, 14.0], "allowed", "allowed", "not_allowed");
    body += &area(30, [40.0, 6.0, 50.0, 14.0], "not_allowed", "not_allowed", "not_allowed");
    let b = board("rule-areas", &body);
    let pour = b.items.iter().find_map(|i| if let Kind::Pour(p) = &i.kind && p.name == "P" { Some(p) } else { None }).expect("the pour");
    let has = |x: f64, y: f64| pour.fill.iter().any(|g| g.contains(pt(mm(x), -mm(y))));
    assert!(has(15.0, 10.0), "a rule area for vias only lets the pour in");
    assert!(!has(30.0, 10.0), "a rule area for pours keeps the pour out");
    assert!(!has(45.0, 10.0), "a rule area for everything keeps the pour out");
}

#[test]
fn zones_on_the_boards_in_a_frame_are_poured() {
    let rect = |n: usize, [x0, y0, x1, y1]: [f64; 4]| format!("(gr_rect (start {x0} {y0}) (end {x1} {y1}) (stroke (width 0.05) (type default)) (fill no) (layer \"Edge.Cuts\") {})\n", uuid(n));
    let mut body = rect(1, [0.0, 0.0, 60.0, 40.0]) + &rect(2, [5.0, 5.0, 55.0, 35.0]);
    body += &(rect(3, [6.0, 6.0, 29.0, 34.0]) + &rect(4, [31.0, 6.0, 54.0, 34.0]) + &rect(5, [10.0, 10.0, 14.0, 14.0]));
    body += &(zone(10, "LEFT", "\"F.Cu\"", [6.0, 6.0, 29.0, 34.0]) + &pad(11, 20.0, 20.0, "LEFT"));
    body += &(zone(20, "RIGHT", "\"F.Cu\"", [31.0, 6.0, 54.0, 34.0]) + &pad(21, 40.0, 20.0, "RIGHT"));
    let b = board("frame", &body);
    let (left, right) = (pieces(&b, "LEFT", Layer::Copper(0)), pieces(&b, "RIGHT", Layer::Copper(0)));
    // 22 by 27 mm, half a millimetre in from the edge, and the left one less a hole of 5 by 5.
    assert!(left.len() == 1 && (left[0] - 569.0).abs() < 1.0, "{left:?}");
    assert!(right.len() == 1 && (right[0] - 594.0).abs() < 1.0, "{right:?}");
}
