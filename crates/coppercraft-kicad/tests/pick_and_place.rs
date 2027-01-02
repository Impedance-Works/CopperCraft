//! Our pick and place file against KiCad's position file for the same board.

mod common;

use common::*;
use coppercraft_kicad::project::import_project;
use coppercraft_model::pcb::Kind;
use std::collections::BTreeMap;

fn part(d: &str, side: &str, at: &str, attrs: &str, dimension: bool, n: u32) -> String {
    let u = |k: u32| format!("00000000-0000-4000-8000-{:012}", n * 10 + k);
    let dim = if dimension {
        format!(r#"
   (dimension (type aligned) (layer "Dwgs.User") (uuid "{}")
    (pts (xy -1 0) (xy 1 0)) (height 1)
    (format (prefix "") (suffix "") (units 3) (units_format 1) (precision 4))
    (style (thickness 0.1) (arrow_length 1.27) (text_position_mode 0) (arrow_direction outward) (extension_height 0.5) (extension_offset 0.5) (keep_text_aligned yes))
    (gr_text "2 mm" (at 0 1 0) (layer "Dwgs.User") (uuid "{}") (effects (font (size 1 1) (thickness 0.15)))))"#, u(5), u(6))
    } else {
        String::new()
    };
    format!(r#"(footprint "lib:R" (layer "{side}.Cu") (uuid "{}")
  (at {at})
  (property "Reference" "{d}" (at 0 0 0) (layer "{side}.SilkS") (uuid "{}") (effects (font (size 1 1) (thickness 0.15))))
  (property "Value" "{d}" (at 0 0 0) (layer "{side}.Fab") (uuid "{}") (effects (font (size 1 1) (thickness 0.15))))
  (attr {attrs})
  (pad "1" smd rect (at -1 0) (size 1 1) (layers "{side}.Cu" "{side}.Mask") (uuid "{}"))
  (pad "2" smd rect (at 1 0) (size 1 1) (layers "{side}.Cu" "{side}.Mask") (uuid "{}")){dim})"#, u(0), u(1), u(2), u(3), u(4))
}

fn board() -> String {
    format!(r#"(kicad_pcb
 (version 20260206)
 (generator "test")
 (generator_version "10.0")
 (general (thickness 1.6))
 (paper "A4")
 (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (7 "B.SilkS" user) (17 "Dwgs.User" user) (25 "Edge.Cuts" user))
 (setup (pad_to_mask_clearance 0))
 {}
 {}
 {}
 {}
 (gr_rect (start 0 0) (end 40 25) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts") (uuid "00000000-0000-4000-8000-000000000900"))
)"#, part("R1", "F", "10 10 0", "smd", true, 1), part("R2", "B", "20 12 90", "smd", false, 2), part("R3", "F", "30 18 30", "smd", false, 3), part("FID1", "F", "25 15 45", "smd exclude_from_pos_files", false, 4))
}

fn cells(line: &str) -> Vec<String> {
    line.split(',').map(|f| f.trim().trim_matches('"').to_string()).collect()
}

/// (x, y, rotation, side) by designator from a CSV with the named header columns.
fn table(text: &str, designator: &str, x: &str, y: &str, rotation: &str, side: &str, map_side: impl Fn(&str) -> String) -> BTreeMap<String, (f64, f64, f64, String)> {
    let mut lines = text.lines().skip_while(|l| cells(l).first().map(String::as_str) != Some(designator));
    let head = cells(lines.next().unwrap_or_else(|| panic!("no header with {designator}")));
    let at = |name: &str| head.iter().position(|h| h.eq_ignore_ascii_case(name)).unwrap_or_else(|| panic!("no column {name}: {head:?}"));
    let (dx, dy, dr, ds) = (at(x), at(y), at(rotation), at(side));
    lines.filter(|l| !l.trim().is_empty()).map(|l| {
        let c = cells(l);
        let num = |i: usize| c[i].trim_end_matches("mm").parse::<f64>().unwrap_or_else(|_| panic!("not a number: {:?}", c[i]));
        (c[0].clone(), (num(dx), num(dy), num(dr), map_side(&c[ds])))
    }).collect()
}

#[test]
fn pick_and_place_matches_kicads_position_file() {
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip("pick_and_place_matches_kicads_position_file", "kicad-cli");
        return;
    };
    let dir = temp_dir("pnp-kicad");
    let pcb = dir.join("pnp.kicad_pcb");
    std::fs::write(&pcb, board()).unwrap();
    let kicad = dir.join("kicad.csv");
    let o = run(&cli, &["pcb", "export", "pos", "--format", "csv", "--units", "mm", "-o", kicad.to_str().unwrap(), pcb.to_str().unwrap()]);
    assert!(o.status.success(), "{}", out_text(&o));

    let imported = import_project(&pcb).unwrap();
    assert!(!imported.warnings.iter().any(|w| w.contains("dimensions drawn in a part are left out")), "{:?}", imported.warnings);
    let r1 = imported.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap();
    assert!(r1.footprint.items.iter().any(|i| matches!(i.kind, Kind::Dimension(_))), "the dimension in R1 was not drawn");

    let mut s = coppercraft_engine::session();
    s.project = imported.project;
    let ours_path = dir.join("ours");
    let made = s.run("export.pick_and_place", serde_json::json!({"dir": ours_path})).unwrap();
    let ours = std::fs::read_to_string(made["files"][0].as_str().unwrap()).unwrap();
    let ours = table(&ours, "Designator", "Center-X(mm)", "Center-Y(mm)", "Rotation", "Layer", |s| match s {
        "TopLayer" => "top".into(),
        "BottomLayer" => "bottom".into(),
        other => other.to_ascii_lowercase(),
    });
    let theirs = table(&std::fs::read_to_string(&kicad).unwrap(), "Ref", "PosX", "PosY", "Rot", "Side", |s| s.to_ascii_lowercase());

    assert_eq!(ours.keys().collect::<Vec<_>>(), theirs.keys().collect::<Vec<_>>());
    assert!(!theirs.contains_key("FID1"), "KiCad leaves FID1 out of its position file: {:?}", theirs.keys().collect::<Vec<_>>());
    for (d, (ox, oy, orot, oside)) in &ours {
        let (kx, ky, krot, kside) = theirs.get(d).unwrap();
        assert!((*ox - *kx).abs() < 1e-4 && (*oy - *ky).abs() < 1e-4, "{d}: ours ({ox}, {oy}), KiCad ({kx}, {ky})");
        let turn = ((*orot - *krot + 180.0).rem_euclid(360.0) - 180.0).abs();
        assert!(turn < 0.01, "{d}: rotation {orot}, KiCad {krot}");
        assert_eq!(oside, kside, "{d}: side");
    }
    std::fs::remove_dir_all(&dir).ok();
}
