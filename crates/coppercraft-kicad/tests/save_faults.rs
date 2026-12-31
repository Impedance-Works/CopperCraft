//! What an independent review of the board save found, each as a test of what has to happen.

mod common;
#[path = "common/case.rs"]
mod case;
#[path = "common/plot.rs"]
mod plot;
#[path = "common/raster.rs"]
mod raster;
#[path = "common/small.rs"]
mod small;

use case::Case;
use common::*;
use coppercraft_kicad::project::import_project;
use coppercraft_kicad::save::{Saved, save_into};
use coppercraft_kicad::sexpr::Doc;
use coppercraft_model::Param;
use coppercraft_model::geom::{Polygon, pt};
use coppercraft_model::pcb::{Kind, Layer, RegionKind};
use small::uid;

const TEXT: u32 = 5;
const VIA: u32 = 8;
const ZONE: u32 = 9;
const TOP: u32 = 100;
const BOTTOM: u32 = 200;
/// The part that [`odd`] puts on the board.
const ODD: u32 = 401;

const MODEL: &str = "\t\t(model \"${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0805_2012Metric.step\"\n\t\t\t(offset (xyz 0 0 0))\n\t\t\t(scale (xyz 1 1 1))\n\t\t\t(rotate (xyz 0 0 0))\n\t\t)\n";

/// Save, and give what is said and the text of the board. KiCad has to open it.
fn told(c: &Case) -> (Saved, String) {
    let to = c.dir.join("told");
    let s = save_into(&c.p, &c.from, &c.read, &to).unwrap();
    let file = to.join("small.kicad_pcb");
    if let Some(cli) = kicad_cli() {
        let o = run(&cli, &["pcb", "export", "gerbers", "-o", &format!("{}/", c.dir.join("open").display()), file.to_str().unwrap()]);
        assert!(o.status.success(), "{}", out_text(&o));
    } else {
        coppercraft_skips::skip("save_faults: KiCad opens the saved board", "kicad-cli");
    }
    let t = std::fs::read_to_string(file).unwrap();
    std::fs::remove_dir_all(&c.dir).unwrap();
    (s, t)
}

/// The small board with a part whose only pad is `pad`.
fn odd(pad: &str) -> String {
    let part = format!("\t(footprint \"Odd:odd\"\n\t\t(layer \"F.Cu\")\n\t\t(uuid \"{}\")\n\t\t(at 113 112)\n\t\t(property \"Reference\" \"U1\" (at 0 2 0) (layer \"F.Fab\") (uuid \"{}\") (effects (font (size 1 1) (thickness 0.15))))\n\t\t(attr smd)\n\t\t(pad {pad} (uuid \"{}\"))\n\t\t(embedded_fonts no)\n\t)\n", uid(ODD), uid(402), uid(403));
    small::board().replacen("\t(footprint", &format!("{part}\t(footprint"), 1)
}

/// The text of the object `n` of the board.
fn object(text: &str, n: u32) -> String {
    Doc::parse(text).unwrap().root().lists().find(|o| o.value("uuid").as_deref() == Some(&*uid(n))).unwrap().raw().to_string()
}

/// Save, and compare KiCad's plot of the file with ours of the design. The layers that are not alike.
fn unlike(c: &Case) -> Vec<String> {
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip("save_faults: KiCad plots the saved board", "kicad-cli");
        return vec![];
    };
    let to = c.dir.join("plotted");
    save_into(&c.p, &c.from, &c.read, &to).unwrap();
    let all = plot::plotted_apart(&cli, &to.join("small.kicad_pcb"), Some(&c.p.boards[0]), &c.dir.join("plots"));
    assert!(all.len() > 6, "too little was compared");
    all.iter().filter(|a| a.n > 0).map(|a| format!("{} {}: {}", a.what, a.n, a.some)).collect()
}

/// A part on the other side: the pad is mirrored as KiCad does it, for any turn of the part.
fn turned_over(pad: &str, want: &str) {
    for angle in [0.0, 90.0, 137.5] {
        let mut c = Case::of(&odd(pad));
        let p = c.part(ODD);
        (p.placement.mirror, p.placement.rotation) = (true, angle);
        assert_eq!(unlike(&c), Vec::<String>::new(), "{pad} at {angle}");
        let (s, t) = told(&c);
        assert!(s.unwritten.is_empty(), "{:?}", s.unwritten);
        let flat = object(&t, ODD).split_whitespace().collect::<Vec<_>>().join(" ").replace(" )", ")");
        assert!(flat.contains(want), "{flat}");
    }
}

#[test]
fn a_trapezoid_pad_is_mirrored_the_right_way() {
    let rest = "(layers \"F.Cu\" \"F.Mask\" \"F.Paste\") (net \"GND\")";
    turned_over(&format!("\"1\" smd trapezoid (at -5 0) (size 1.6 1) (rect_delta 0.4 0) {rest}"), "(rect_delta 0.4 0)");
    turned_over(&format!("\"1\" smd trapezoid (at -5 0) (size 1.6 1) (rect_delta 0 0.4) {rest}"), "(rect_delta 0 -0.4)");
}

#[test]
fn the_front_and_back_of_a_pad_stack_are_swapped() {
    let pad = "\"5\" thru_hole circle (at 5 -3) (size 1.2 1.2) (drill 0.6) (layers \"*.Cu\" \"*.Mask\") (net \"GND\") (padstack (mode front_inner_back) (layer \"Inner\" (shape circle) (size 1 1)) (layer \"B.Cu\" (shape rect) (size 2.4 1.4)))";
    turned_over(pad, "(size 2.4 1.4)");
}

#[test]
fn a_library_part_does_not_make_other_parts_unwritten() {
    let mut c = Case::new();
    let mut s = coppercraft_engine::session();
    s.project = c.p.clone();
    s.run("pcb.place.footprint", serde_json::json!({ "part": "RES-0603", "at": ["115mm", "-115mm"] })).unwrap();
    c.p = s.project.clone();
    let (s, _) = told(&c);
    assert!(s.unwritten.is_empty(), "{:?}", s.unwritten);
}

#[test]
fn a_3d_model_is_taken_out_changed_and_copied() {
    let with = small::board().replacen("\t\t(embedded_fonts no)\n\t)\n", &format!("\t\t(embedded_fonts no)\n{MODEL}\t)\n"), 1);
    let mut c = Case::of(&with);
    assert!(!c.part(TOP).footprint.bodies.is_empty());
    c.part(TOP).footprint.bodies.clear();
    let (s, t) = told(&c);
    assert!(s.unwritten.is_empty() && !t.contains("(model "), "{:?}", s.unwritten);

    let mut c = Case::of(&with);
    let bodies = c.part(TOP).footprint.bodies.clone();
    c.part(BOTTOM).footprint.bodies = bodies;
    let (s, t) = told(&c);
    assert!(s.unwritten.is_empty(), "{:?}", s.unwritten);
    assert_eq!(t.matches("(model ").count(), 2);

    let mut c = Case::of(&with);
    let mut new = c.part(TOP).clone();
    (new.id, new.origin, new.designator) = (c.p.new_id(), None, "R3".into());
    new.placement.at.y -= 5_000_000;
    new.footprint.items.iter_mut().for_each(|i| (i.id, i.origin) = (c.p.new_id(), None));
    c.board().components.push(new.into());
    let (s, t) = told(&c);
    assert!(s.unwritten.is_empty(), "{:?}", s.unwritten);
    assert_eq!(t.matches("(model ").count(), 2);
}

#[test]
fn a_part_left_out_of_the_position_file() {
    let mut c = Case::new();
    c.part(TOP).params.push(Param { name: "Pick and Place".into(), value: "No".into() });
    let (s, t) = told(&c);
    assert!(s.unwritten.is_empty(), "{:?}", s.unwritten);
    assert!(object(&t, TOP).contains("(attr smd exclude_from_pos_files)") && !t.contains("Pick and Place"));
    // And put in again.
    let mut c = Case::with("(attr smd)", "(attr smd exclude_from_pos_files)");
    c.part(TOP).params.retain(|p| p.name != "Pick and Place");
    let (s, t) = told(&c);
    assert!(s.unwritten.is_empty() && !t.contains("exclude_from_pos_files"), "{:?}", s.unwritten);
}

#[test]
fn a_dimension_on_another_layer_is_named() {
    let dim = format!("\t(dimension\n\t\t(type aligned)\n\t\t(layer \"Dwgs.User\")\n\t\t(uuid \"{}\")\n\t\t(pts (xy 101 117) (xy 111 117))\n\t\t(height 1)\n\t\t(format (prefix \"\") (suffix \"\") (units 3) (units_format 1) (precision 4))\n\t\t(style (thickness 0.1) (arrow_length 1.27) (text_position_mode 0) (arrow_direction outward) (extension_height 0.58642) (extension_offset 0.5) (keep_text_aligned yes))\n\t\t(gr_text \"10 mm\" (at 106 116.5 0) (layer \"Dwgs.User\") (uuid \"{}\") (effects (font (size 1 1) (thickness 0.15))))\n\t)\n", uid(30), uid(31));
    let mut c = Case::of(&small::board().replacen("\t(group \"pair\"", &format!("{dim}\t(group \"pair\""), 1));
    let mut n = 0;
    for i in c.board().items.iter_mut() {
        if let Kind::Dimension(d) = &mut i.kind && let Layer::Mechanical(m) = &mut d.layer { (*m, n) = (*m + 1, n + 1) }
    }
    assert_eq!(n, 1);
    let (s, _) = told(&c);
    assert!(s.unwritten.iter().any(|u| u.object.contains("dimension") && u.what.contains("layer")), "{:?}", s.unwritten);
}

/// The keepout around a hole is not one in the hole too.
#[test]
fn a_hole_in_a_keepout_stays() {
    for kind in [RegionKind::KeepOut, RegionKind::Cutout] {
        let mut c = Case::new();
        let mut new = c.item(ZONE).clone();
        let square = |a: i64, b: i64| [(a, a), (b, a), (b, b), (a, b)].map(|(x, y)| pt(110_000_000 + x, -118_000_000 + y)).to_vec();
        let polygon = Polygon { outline: square(0, 5_000_000), holes: vec![square(1_000_000, 4_000_000)] };
        (new.id, new.origin, new.net) = (c.p.new_id(), None, None);
        new.kind = Kind::Region { layer: Layer::Copper(0), kind, polygon };
        c.board().items.push(new.into());
        let (s, _) = told(&c);
        assert!(s.unwritten.is_empty(), "{kind:?}: {:?}", s.unwritten);
    }
}

fn smoothed() -> String {
    let b = small::board();
    let i = b.find("\t(zone\n\t\t(net \"GND\")").unwrap();
    format!("{}{}", &b[..i], b[i..].replacen("(fill yes", "(fill yes\n\t\t\t(smoothing fillet)\n\t\t\t(radius 2)", 1))
}

/// KiCad does not round the corners again that are round in the outline we write.
#[test]
fn a_rounded_zone_is_not_rounded_twice() {
    let mut c = Case::of(&smoothed());
    let Kind::Pour(p) = &mut c.item(ZONE).kind else { panic!() };
    assert!(p.outline.len() > 8);
    p.outline[0].x += 1_000_000;
    let (s, t) = told(&c);
    assert!(s.unwritten.is_empty(), "{:?}", s.unwritten);
    assert!(object(&t, ZONE).contains("(smoothing none)") && !t.contains("(radius"));
    // The copper is that of the old outline, which is said.
    assert!(s.warnings.iter().any(|w| w.contains("polygon ground") && w.contains("refill")), "{:?}", s.warnings);
    // Any other edit leaves the corners to KiCad.
    let mut c = Case::of(&smoothed());
    let Kind::Pour(p) = &mut c.item(ZONE).kind else { panic!() };
    p.settings.clearance = Some(400_000);
    let (s, t) = told(&c);
    assert!(s.unwritten.is_empty() && s.warnings.is_empty(), "{:?} {:?}", s.unwritten, s.warnings);
    assert!(object(&t, ZONE).contains("(smoothing fillet)") && object(&t, ZONE).contains("(radius 2)"));
}

/// A copy that touches a rounded zone is no change of that zone.
#[test]
fn a_copied_zone_beside_its_original() {
    let mut c = Case::of(&smoothed());
    let mut n = c.item(ZONE).clone();
    (n.id, n.origin) = (c.p.new_id(), None);
    if let Kind::Pour(p) = &mut n.kind {
        p.outline.iter_mut().for_each(|q| q.x += 3_000_000);
        p.fill.clear();
    }
    c.board().items.push(n.into());
    let (s, t) = told(&c);
    assert_eq!(object(&t, ZONE), object(&smoothed(), ZONE));
    assert!(!s.unwritten.iter().any(|u| u.object == "polygon ground" && u.what.contains("outline")), "{:?}", s.unwritten);
}

#[test]
fn the_other_sizes_of_a_via_are_named() {
    let stack = "(size 0.6)\n\t\t(padstack (mode front_inner_back) (layer \"Inner\" (size 0.5)) (layer \"B.Cu\" (size 1.1)))";
    let bigger = |c: &mut Case| { let Kind::Via(v) = &mut c.item(VIA).kind else { panic!() }; v.diameter += 200_000 };
    let mut c = Case::with("(size 0.6)", stack);
    bigger(&mut c);
    let (s, _) = told(&c);
    assert!(s.warnings.iter().any(|w| w.contains("0.5 mm on the inner layers") && w.contains("1.1 mm on B.Cu")), "{:?}", s.warnings);
    let mut c = Case::new();
    bigger(&mut c);
    assert!(told(&c).0.warnings.is_empty());
}

/// 3D models that are named from the project's folder are in the copy, however that is written.
#[test]
fn models_beside_the_project_are_copied() {
    let model = |path: &str| MODEL.replace("${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0805_2012Metric.step", path);
    let all = [("${KIPRJMOD}/3d/a.step", "a"), ("$(KIPRJMOD)/3d/b.step", "b"), ("3d/c.step", "c"), ("3d\\\\d.step", "d")];
    let nodes: String = all.iter().map(|(p, _)| model(p)).collect();
    let c = Case::of(&small::board().replacen("\t\t(embedded_fonts no)\n\t)\n", &format!("\t\t(embedded_fonts no)\n{nodes}\t)\n"), 1));
    let home = c.from.parent().unwrap();
    std::fs::create_dir_all(home.join("3d")).unwrap();
    for (_, name) in all { std::fs::write(home.join(format!("3d/{name}.step")), name).unwrap() }
    let i = import_project(&c.from).unwrap();
    save_into(&i.project, &c.from, &i.read, &c.dir.join("out")).unwrap();
    for (path, name) in all { assert!(c.dir.join(format!("out/3d/{name}.step")).exists(), "{path}") }
    std::fs::remove_dir_all(&c.dir).unwrap();
}

/// A text that is moved is all that is done, with everything the check looks at in the file.
#[test]
fn one_edit_says_nothing_of_the_rest() {
    let mut c = Case::of(&odd("\"1\" smd custom (at 0 -3 45) (size 0.6 0.6) (layers \"F.Cu\" \"F.Mask\" \"F.Paste\") (net \"GND\") (zone_connect 0) (thermal_gap 0.3) (options (clearance outline) (anchor circle)) (primitives (gr_poly (pts (xy 0 0) (xy 1.5 0.2) (xy 1.2 1)) (width 0.1) (fill yes)))"));
    if let Kind::Text(t) = &mut c.item(TEXT).kind { t.at.x += 1_000_000 }
    let (s, _) = told(&c);
    assert!(s.unwritten.is_empty() && s.warnings.is_empty(), "{:?} {:?}", s.unwritten, s.warnings);
}
