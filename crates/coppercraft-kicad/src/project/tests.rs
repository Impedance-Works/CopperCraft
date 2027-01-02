//! Files that are damaged, odd or not what they say, each made here.

use super::{Imported, import_project};
use coppercraft_model::pcb::{Kind, Layer};
use coppercraft_model::geom::{mm, pt};
use coppercraft_model::rules::RuleKind;

const LAYERS: &str = "(layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (1 \"F.Mask\" user) (3 \"B.Mask\" user) (5 \"F.SilkS\" user) (7 \"B.SilkS\" user) (25 \"Edge.Cuts\" user))";
const OUTLINE: &str = "(gr_rect (start 0 0) (end 30 20) (stroke (width 0.1) (type solid)) (fill no) (layer \"Edge.Cuts\") (uuid \"00000000-0000-4000-8000-00000000000e\"))";

fn board(version: u32, body: &str) -> String {
    format!("(kicad_pcb\n (version {version})\n (generator \"test\")\n (general (thickness 1.6))\n {LAYERS}\n {OUTLINE}\n {body}\n)\n")
}

fn dir() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

/// What opening `files` gives, asked for by the first one's name.
fn open(files: &[(&str, &str)]) -> Result<Imported, String> {
    let d = dir();
    for (name, text) in files {
        std::fs::write(d.path().join(name), text).unwrap();
    }
    let r = import_project(&d.path().join(files[0].0));
    r
}

fn one(body: &str) -> Imported {
    open(&[("b.kicad_pcb", &board(20_260_206, body))]).unwrap()
}

fn warned(r: &Imported, what: &str) -> bool {
    r.warnings.iter().any(|w| w.contains(what))
}

fn refused(files: &[(&str, &str)], what: &[&str]) {
    let e = open(files).unwrap_err();
    assert!(what.iter().all(|w| e.contains(w)), "{e}");
}

fn sparse(path: &std::path::Path) {
    let file = std::fs::File::create(path).unwrap();
    file.set_len(crate::util::MAX_FILE_BYTES + 1).unwrap();
}

#[test]
fn files_over_the_size_limit_are_refused_before_reading() {
    let d = dir();
    let board = d.path().join("b.kicad_pcb");
    sparse(&board);
    let e = import_project(&board).unwrap_err();
    assert!(e.contains("b.kicad_pcb") && e.contains(&(crate::util::MAX_FILE_BYTES + 1).to_string()) && e.contains("limit") && e.contains("import again"), "{e}");
    let board = d.path().join("p.kicad_pcb");
    sparse(&board);
    sparse(&d.path().join("p.kicad_pro"));
    let e = import_project(&board).unwrap_err();
    assert!(e.contains("p.kicad_pro") && e.contains("too large") && e.contains(&format!("{} bytes", crate::util::MAX_FILE_BYTES)), "{e}");
    let sheet = d.path().join("s.kicad_sch");
    sparse(&sheet);
    let e = import_project(&sheet).unwrap_err();
    assert!(e.contains("s.kicad_sch") && e.contains("too large"), "{e}");
}

#[test]
fn rules_nested_sheets_and_project_folders_respect_the_size_limit() {
    let tmp = dir();
    let d = tmp.path().to_path_buf();
    let pcb = d.join("b.kicad_pcb");
    std::fs::write(&pcb, board(20_260_206, "")).unwrap();
    sparse(&d.join("b.kicad_dru"));
    let e = import_project(&pcb).unwrap_err();
    assert!(e.contains("b.kicad_dru") && e.contains("limit") && e.contains("import again"), "{e}");
    std::fs::remove_file(d.join("b.kicad_dru")).unwrap();
    let sub = d.join("sub");
    std::fs::create_dir(&sub).unwrap();
    sparse(&sub.join("child.kicad_sch"));
    let top = r#"(kicad_sch (version 20260306) (generator "test") (uuid "00000000-0000-4000-8000-000000000001") (paper "A4")
      (sheet (at 10 10) (size 5 5) (uuid "00000000-0000-4000-8000-000000000002")
        (property "Sheetname" "Child")
        (property "Sheetfile" "sub/child.kicad_sch")))"#;
    std::fs::write(d.join("b.kicad_sch"), top).unwrap();
    let e = import_project(&pcb).unwrap_err();
    assert!(e.contains("child.kicad_sch") && e.contains("limit") && e.contains("import again"), "{e}");
    std::fs::remove_file(&pcb).unwrap();
    sparse(&pcb);
    std::fs::write(d.join("b.kicad_pro"), "{}").unwrap();
    let e = import_project(&d).unwrap_err();
    assert!(e.contains("b.kicad_pcb") && e.contains("limit"), "{e}");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn versions_are_told_apart() {
    refused(&[("b.kicad_pcb", &board(20_221_018, ""))], &["b.kicad_pcb", "KiCad 7 or older", "open it in KiCad 10, save it"]);
    for (version, says) in [(20_240_108, "KiCad 8"), (20_241_229, "KiCad 9")] {
        let r = open(&[("b.kicad_pcb", &board(version, ""))]).unwrap();
        assert!(r.info.iter().any(|i| i.contains(says)), "{:?}", r.info);
    }
    assert!(warned(&open(&[("b.kicad_pcb", &board(20_991_231, ""))]).unwrap(), "newer KiCad"));
}

/// Each number of a board in turn made absurd: refused by its file and line, or read, never a crash.
#[test]
fn absurd_numbers_are_refused() {
    let whole = board(20_260_206, r#"(net 1 INF)
 (footprint "L:R" (layer "F.Cu") (uuid "5E300123") (at 10 10 90) (property "Reference" "R1" (at 0 0) (layer "F.SilkS") (uuid "b") (effects (font (size 1 1) (thickness 0.15))))
  (fp_arc (start 0 0) (mid 1 1) (end 2 0) (stroke (width 0.1) (type solid)) (layer "F.SilkS") (uuid "c"))
  (pad "1" thru_hole roundrect (at 1 2 30) (size 1 2) (drill oval 0.5 1 (offset 0.1 0.1)) (layers "*.Cu" "*.Mask") (roundrect_rratio 0.25) (solder_mask_margin 0.1) (net "A") (uuid "d"))
  (model "x.step" (offset (xyz 1 2 3)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 90))))
 (segment (start 1 1) (end 5 1) (width 0.2) (layer "F.Cu") (net "A") (uuid "e"))
 (arc (start 1 1) (mid 2 2) (end 3 1) (width 0.2) (layer "F.Cu") (net "A") (uuid "f"))
 (via (at 5 5) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "A") (uuid "g"))
 (gr_circle (center 5 5) (end 6 5) (stroke (width 0.1) (type solid)) (fill no) (layer "F.SilkS") (uuid "h"))
 (gr_text "T" (at 3 3 45) (layer "F.SilkS") (uuid "i") (effects (font (size 1 1) (thickness 0.15))))
 (zone (net "A") (layer "F.Cu") (uuid "j") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.25) (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon (pts (xy 1 1) (xy 9 1) (xy 9 9))))"#);
    assert!(open(&[("b.kicad_pcb", &whole)]).is_ok(), "a net INF and an id 5E300123 are names");
    let number = |w: &str| w.parse::<f64>().is_ok_and(f64::is_finite);
    let (mut at, mut tried) = (0, 0);
    for word in whole.split_inclusive([' ', '(', ')', '\n']) {
        let text = word.trim_end_matches([' ', '(', ')', '\n']);
        if number(text) {
            for bad in ["1e300", "-9e18", "inf", "NaN", "9999", "-9999"] {
                let odd = format!("{}{bad}{}", &whole[..at], &whole[at + text.len()..]);
                if let Err(e) = open(&[("b.kicad_pcb", &odd)]) {
                    assert!(e.starts_with("b.kicad_pcb "), "{e}");
                }
                tried += 1;
            }
        }
        at += word.len();
    }
    assert!(tried > 300, "{tried}");
    let far = whole.replace("(at 5 5)", "(at 1e300 5)");
    refused(&[("b.kicad_pcb", &far)], &["b.kicad_pcb is damaged", "line 14", "1e300", "at most 10 m"]);
}

#[test]
fn a_file_cut_short_is_refused() {
    let whole = board(20_260_206, "(segment\n (start 1 1)\n (end 5 1)\n (width 0.2)\n (layer \"F.Cu\")\n (net \"A\")\n (uuid \"00000000-0000-4000-8000-000000000001\")\n)");
    let ends: Vec<usize> = whole.match_indices('\n').map(|(i, _)| i + 1).collect();
    // The last line end is the whole file.
    for end in &ends[..ends.len() - 1] {
        refused(&[("b.kicad_pcb", &whole[..*end])], &["b.kicad_pcb is damaged", "backup"]);
    }
    refused(&[("b.kicad_pcb", "")], &["damaged"]);
    refused(&[("b.kicad_pcb", "(footprint \"x\")")], &["is not a KiCad board"]);
    refused(&[("b.kicad_pcb", "(kicad_pcb (version 20260206))")], &["no copper layers"]);
    let good = board(20_260_206, "");
    refused(&[("b.kicad_pcb", &good), ("b.kicad_pro", "{\"board\": {")], &["b.kicad_pro is damaged"]);
    refused(&[("b.kicad_pcb", &good), ("b.kicad_dru", "(version 1)\n(rule \"a\" (constraint clearance (min 1mm))")], &["b.kicad_dru is damaged", "Custom Rules"]);
}

#[test]
fn what_is_not_a_project_is_refused_with_what_to_give() {
    refused(&[("old.pro", "")], &["KiCad 5 or older"]);
    refused(&[("a.txt", "")], &["give its .kicad_pro, .kicad_pcb or top .kicad_sch file"]);
    refused(&[("a.kicad_pro", "{}")], &["neither a board (a.kicad_pcb) nor a schematic (a.kicad_sch)", "put them back"]);
    let d = dir();
    assert!(import_project(d.path()).unwrap_err().contains("holds no .kicad_pro"));
    for n in ["a", "b"] {
        std::fs::write(d.path().join(n).with_extension("kicad_pro"), "{}").unwrap();
    }
    assert!(import_project(d.path()).unwrap_err().contains("holds 2 KiCad projects"));
    std::fs::remove_file(d.path().join("b.kicad_pro")).unwrap();
    std::fs::write(d.path().join("a.kicad_pcb"), board(20_260_206, "")).unwrap();
    assert_eq!(import_project(d.path()).unwrap().project.boards.len(), 1);
}

#[test]
fn objects_with_one_id_are_told_apart() {
    let track = |y: i32| format!("(segment (start 1 {y}) (end 5 {y}) (width 0.2) (layer \"F.Cu\") (net \"A\") (uuid \"00000000-0000-4000-8000-000000000001\"))");
    let r = one(&format!("{}{}", track(1), track(2)));
    assert!(warned(&r, "same KiCad id"), "{:?}", r.warnings);
    let mut of: Vec<_> = r.project.boards[0].items.iter().map(|i| i.origin.clone().unwrap()).collect();
    assert_eq!(of.len(), 2);
    assert!(of.iter().all(|o| o.file == "b.kicad_pcb"));
    of.dedup();
    assert_eq!(of.len(), 2, "two tracks have the same origin");
}

#[test]
fn arcs_that_are_nearly_lines_or_points_keep_their_ends() {
    let arc = |mid: &str, end: &str, n: u32| format!("(arc (start 5 5) (mid {mid}) (end {end}) (width 0.2) (layer \"F.Cu\") (net \"A\") (uuid \"00000000-0000-4000-8000-00000000000{n}\"))");
    let r = one(&[arc("7 5", "9 5", 1), arc("7 5.000001", "9 5", 2), arc("5 5", "5 5", 3), arc("5 5", "9 5", 4)].concat());
    let b = &r.project.boards[0];
    assert_eq!(b.items.len(), 4, "{:?}", r.warnings);
    for i in &b.items {
        let (a, z) = match &i.kind {
            Kind::Track { a, b, .. } => (*a, *b),
            Kind::Arc { arc, .. } => (arc.start_point(), arc.end_point()),
            _ => panic!("not a track"),
        };
        let near = |p: coppercraft_model::geom::Point, q: coppercraft_model::geom::Point| (p - q).length() < 1_000.0;
        let ends = [pt(5_000_000, -5_000_000), pt(9_000_000, -5_000_000)];
        assert!(ends.iter().any(|e| near(a, *e)) && ends.iter().any(|e| near(z, *e)), "{:?}", i.kind);
    }
}

#[test]
fn net_names_lose_their_escapes() {
    let r = one("(segment (start 1 1) (end 5 1) (width 0.2) (layer \"F.Cu\") (net \"/IO{slash}SDA\") (uuid \"00000000-0000-4000-8000-000000000001\"))");
    assert_eq!(r.project.boards[0].nets[0].name, "/IO/SDA");
}

#[test]
fn a_mask_kicad_would_thin_out_is_told_to_the_fab() {
    let r = one("(setup (pad_to_mask_clearance 0) (solder_mask_min_width 0.25))");
    let b = &r.project.boards[0];
    let rule = b.rules.iter().find(|r| r.kind() == RuleKind::MinimumSolderMaskSliver).unwrap();
    assert_eq!(rule.length("MINSOLDERMASKWIDTH").unwrap().0, 250_000);
    assert!(b.not_held.iter().any(|n| n.contains("narrower than 0.25 mm")), "{:?}", b.not_held);
}

#[test]
fn a_board_is_not_held_to_limits_kicad_does_not_set() {
    let pro = |hole: f64| format!("{{\"net_settings\": {{\"classes\": [{{\"name\": \"Default\", \"clearance\": 0.2}}]}}, \"board\": {{\"design_settings\": {{\"rules\": {{\"min_hole_clearance\": {hole}}}}}}}}}");
    let r = open(&[("b.kicad_pcb", &board(20_260_206, "")), ("b.kicad_pro", &pro(0.25))]).unwrap();
    let length = |kind: RuleKind, key: &str| r.project.boards[0].rules.iter().find(|r| r.kind() == kind).and_then(|r| r.length(key)).map(|l| l.0);
    assert_eq!((length(RuleKind::ComponentClearance, "GAP"), length(RuleKind::MinimumSolderMaskSliver, "MINSOLDERMASKWIDTH")), (Some(0), Some(0)));
    assert!(warned(&r, "from copper to holes"));
    assert!(!warned(&open(&[("b.kicad_pcb", &board(20_260_206, "")), ("b.kicad_pro", &pro(0.2))]).unwrap(), "from copper to holes"));
}

#[test]
fn parts_keep_their_side_and_text_keeps_its_direction() {
    let part = "(footprint \"lib:X\" (layer \"B.Cu\") (uuid \"00000000-0000-4000-9000-000000000001\") (at 10 5 90) (property \"Reference\" \"R1\" (at 0 0 90) (layer \"B.SilkS\") (uuid \"00000000-0000-4000-9000-000000000002\") (effects (font (size 1 1)) (justify mirror))) (attr smd dnp) (pad \"1\" smd rect (at 2 0 90) (size 1 2) (layers \"B.Cu\" \"B.Mask\") (net \"A\") (uuid \"00000000-0000-4000-9000-000000000003\")))";
    let text = "(gr_text \"UP\" (at 5 5 180) (layer \"F.SilkS\") (uuid \"00000000-0000-4000-8000-000000000009\") (effects (font (size 1 1) (thickness 0.15))))";
    let r = one(&format!("{part}{text}"));
    let b = &r.project.boards[0];
    let c = &b.components[0];
    assert!(c.placement.mirror && c.designator == "R1");
    let place = coppercraft_shapes::Place::of(c);
    let pad = c.footprint.items.iter().find_map(|i| if let Kind::Pad(p) = &i.kind { Some(p) } else { None }).unwrap();
    // Two along the part's X, turned a quarter: up the page.
    assert_eq!((place.p(pad.at), pad.layer), (pt(10_000_000, -3_000_000), Layer::Copper(0)));
    let texts: Vec<_> = b.items.iter().filter_map(|i| if let Kind::Text(t) = &i.kind { Some(t.clone()) } else { None }).collect();
    assert!(texts.len() == 1 && texts[0].text == "UP" && texts[0].angle == 180.0, "{texts:?}");
    assert!(warned(&r, "upside down"), "{:?}", r.warnings);
    assert_eq!(r.project.variants.iter().map(|v| v.not_fitted.len()).sum::<usize>(), 1);
}

#[test]
fn a_part_text_keeps_its_direction() {
    let part = r#"(footprint "lib:X" (layer "F.Cu") (uuid "00000000-0000-4000-9000-000000000001") (at 10 5) (fp_text user "SIDE" (at 0 1 180) (layer "F.SilkS") (uuid "00000000-0000-4000-9000-000000000002") (effects (font (size 1 1) (thickness 0.15)) (justify left))) (pad "1" smd rect (at 0 0) (size 1 2) (layers "F.Cu" "F.Mask") (net "A") (uuid "00000000-0000-4000-9000-000000000003")))"#;
    let r = one(part);
    let t = r.project.boards[0].components[0].footprint.items.iter().find_map(|i| if let Kind::Text(t) = &i.kind { Some(t.clone()) } else { None }).unwrap();
    assert_eq!((t.text.as_str(), t.angle), ("SIDE", 180.0));
    assert!(!warned(&r, "upside down"), "{:?}", r.warnings);
}

#[test]
fn a_part_left_out_of_kicads_position_files_is_left_out_here() {
    let part = |d: &str, attrs: &str, n: u32| {
        let uuid = |k: u32| format!("00000000-0000-4000-9000-{:012}", n * 10 + k);
        format!("(footprint \"lib:X\" (layer \"F.Cu\") (uuid \"{}\") (at 10 5) (property \"Reference\" \"{d}\" (at 0 0) (layer \"F.SilkS\") (uuid \"{}\")) (attr {attrs}) (pad \"1\" smd rect (at 2 0) (size 1 2) (layers \"F.Cu\" \"F.Mask\") (net \"A\") (uuid \"{}\")))", uuid(0), uuid(1), uuid(2))
    };
    let r = one(&format!("{}{}{}", part("FID1", "smd exclude_from_pos_files", 1), part("FID2", "smd exclude_from_pos_files exclude_from_bom", 2), part("R1", "smd", 3)));
    let b = &r.project.boards[0];
    let of = |d: &str| b.components.iter().find(|c| c.designator == d).unwrap();
    for d in ["FID1", "FID2"] {
        assert_eq!(coppercraft_model::param(&of(d).params, coppercraft_model::pcb::PICK_AND_PLACE), Some("No"), "{d}");
        assert!(!of(d).in_pick_and_place(), "{d}");
    }
    assert!(of("R1").in_pick_and_place());
    assert!(!warned(&r, "position files"), "{:?}", r.warnings);
}

#[test]
fn dimensions_in_a_part_are_drawn() {
    // KiCad keeps a dimension where it is on the board, also in a part.
    let part = |d: &str, side: &str, at: &str, layer: &str, n: u32, ends: &str| {
        let u = |k: u32| format!("00000000-0000-4000-9000-{:012}", n * 10 + k);
        format!(r#"(footprint "lib:X" (layer "{side}.Cu") (uuid "{}") (at {at}) (property "Reference" "{d}" (at 0 0 0) (layer "{side}.SilkS") (uuid "{}") (effects (font (size 1 1) (thickness 0.15))))
         (dimension (type aligned) (layer "{layer}") (uuid "{}") (pts {ends}) (height 1)
          (format (prefix "") (suffix "") (units 3) (units_format 1) (precision 4))
          (style (thickness 0.1) (arrow_length 1.27) (text_position_mode 0) (arrow_direction outward) (extension_height 0.58642) (extension_offset 0.5) (keep_text_aligned yes))
          (gr_text "4 mm" (at 1 1 0) (layer "{layer}") (uuid "{}") (effects (font (size 1 1) (thickness 0.15)))))
         (pad "1" smd rect (at -1 0) (size 1 1) (layers "{side}.Cu" "{side}.Mask") (uuid "{}")))"#, u(0), u(1), u(2), u(3), u(4))
    };
    let r = one(&format!("{}{}", part("U1", "F", "20 10 90", "Dwgs.User", 1, "(xy 20 11) (xy 20 7)"), part("U2", "B", "30 10", "B.SilkS", 2, "(xy 29 10) (xy 33 10)")));
    assert!(!warned(&r, "dimensions drawn in a part are left out"), "{:?}", r.warnings);
    let b = &r.project.boards[0];
    let dims = |d: &str| {
        let c = b.components.iter().find(|c| c.designator == d).unwrap();
        let d = c.footprint.items.iter().find_map(|i| if let Kind::Dimension(d) = &i.kind { Some(d.clone()) } else { None }).unwrap();
        let place = coppercraft_shapes::Place::of(c);
        (d, c, place)
    };
    let (d, _, place) = dims("U1");
    assert_eq!((d.kind, d.layer, d.offset, d.precision), (coppercraft_model::dimension::DimKind::Aligned, Layer::Mechanical(17), -mm(1.0), 4));
    assert_eq!(d.points, vec![pt(mm(-1.0), 0), pt(mm(3.0), 0)]);
    // Laid on the board, the ends turn and move with the part: 90 degrees from (20, 10).
    assert_eq!((place.p(d.points[0]), place.p(d.points[1])), (pt(mm(20.0), mm(-11.0)), pt(mm(20.0), mm(-7.0))));
    let (d, c, _) = dims("U2");
    assert!(c.placement.mirror && d.layer == Layer::TopOverlay, "on a bottom part the drawing layer is kept opposite, as its shapes are");
    assert_eq!(d.points, vec![pt(mm(-1.0), 0), pt(mm(3.0), 0)]);
    assert_eq!(d.offset, mm(1.0), "on a bottom part the height is on the other side of the points");
    let mut drawn = d.clone();
    drawn.transform(&c.placement.xf());
    // Laid on the board, the line is below the ends, as KiCad draws it.
    assert_eq!((drawn.offset, drawn.points[0], drawn.points[1]), (-mm(1.0), pt(mm(29.0), mm(-10.0)), pt(mm(33.0), mm(-10.0))));
}

/// The texts of a footprint stay where the board shows them when its KiCad files are written:
/// its own texts and the text its dimension draws, on a part turned a quarter, turned at random
/// and on the other side.
#[test]
fn footprint_texts_keep_their_place_when_the_board_is_written() {
    let part = |n: u32, side: &str, (x, y): (f64, f64), turn: f64, len: f64| {
        let (cu, mask, silk) = if side == "B" { ("B.Cu", "B.Mask", "B.SilkS") } else { ("F.Cu", "F.Mask", "F.SilkS") };
        let u = |k: u32| format!("00000000-0000-4000-9000-{:012}", n * 10 + k);
        format!(r#"(footprint "t:P" (layer "{cu}") (uuid "{}") (at {x} {y} {turn})
         (property "Reference" "U{n}" (at 0 -3 0) (layer "{silk}") (hide yes) (uuid "{}") (effects (font (size 1 1) (thickness 0.15))))
         (fp_text user "T{n}" (at 1 2 30) (layer "{silk}") (uuid "{}") (effects (font (size 1 1) (thickness 0.15)) (justify left)))
         (fp_text user "S{n}" (at -2 1 180) (layer "{silk}") (uuid "{}") (effects (font (size 1 1) (thickness 0.15)) (justify right top)))
         (dimension (type aligned) (layer "{silk}") (uuid "{}") (pts (xy {} {}) (xy {} {})) (height 1)
          (format (prefix "") (suffix "") (units 3) (units_format 1) (precision 4))
          (style (thickness 0.1) (arrow_length 1.27) (text_position_mode 0) (arrow_direction outward) (extension_height 0.5) (extension_offset 0.5) (keep_text_aligned yes))
          (gr_text "D" (at {} {} 0) (layer "{silk}") (uuid "{}") (effects (font (size 1 1) (thickness 0.15)))))
         (attr smd) (pad "1" smd rect (at 0 0) (size 1 1) (layers "{cu}" "{mask}") (uuid "{}")))"#,
            u(0), u(1), u(2), u(3), u(4), x + 2.0, y, x + 2.0 + len, y, x + 2.0 + len / 2.0, y - 1.0, u(5), u(6))
    };
    let body = [part(1, "F", (6.0, 5.0), 90.0, 4.0), part(2, "F", (17.0, 5.0), 37.0, 5.0), part(3, "B", (6.0, 13.0), 0.0, 6.0)].concat();
    let r = one(&body);
    let places = |r: &Imported| {
        let b = &r.project.boards[0];
        let flip = b.flip();
        let mut out = std::collections::BTreeMap::new();
        {
            let mut add = |t: &coppercraft_model::pcb::Text| {
                let (mut min, mut max) = (pt(i64::MAX, i64::MAX), pt(i64::MIN, i64::MIN));
                for (a, z) in coppercraft_shapes::font::board_text(t) {
                    for p in [a, z] {
                        min = pt(min.x.min(p.x), min.y.min(p.y));
                        max = pt(max.x.max(p.x), max.y.max(p.y));
                    }
                }
                if min.x <= max.x {
                    out.insert(t.text.clone(), pt((min.x + max.x) / 2, (min.y + max.y) / 2));
                }
            };
            for c in &b.components {
                let place = coppercraft_shapes::Place::of(c);
                for it in &c.footprint.items {
                    match &it.kind {
                        Kind::Text(t) => {
                            let placed = place.text(t);
                            add(&placed);
                        }
                        Kind::Dimension(d) => {
                            for kind in d.placed(&c.placement.xf(), flip).shapes() {
                                if let Kind::Text(t) = kind {
                                    add(&t);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        out
    };
    let before = places(&r);
    let d = dir();
    let files = crate::write_project(&r.project, d.path(), "out").unwrap();
    let back = import_project(&files.project).unwrap();
    let after = places(&back);
    assert_eq!(before.keys().collect::<Vec<_>>(), after.keys().collect::<Vec<_>>(), "texts: {before:?} vs {after:?}");
    for (text, p) in &before {
        let q = after[text];
        assert!(p.distance(q) <= 150_000.0, "{text} was at {p:?} and is written at {q:?}");
    }
}

#[test]
fn holes_drilled_again_stop_the_files_for_a_fab() {
    let again = |how: &str| format!("(via (at 5 5) (size 0.8) (drill 0.4) {how} (layers \"F.Cu\" \"B.Cu\") (uuid \"00000000-0000-4000-8000-000000000001\"))
        (footprint \"t:t\" (layer \"F.Cu\") (uuid \"00000000-0000-4000-8000-000000000002\") (at 15 15) (pad \"1\" thru_hole circle (at 0 0) (size 1.6 1.6) (drill 0.9) {how} (layers \"*.Cu\" \"*.Mask\") (uuid \"00000000-0000-4000-8000-000000000003\")))");
    let held = |how: &str| one(&again(how)).project.boards[0].not_held.clone();
    assert!(held("").is_empty());
    for (how, says) in [("(backdrill (size 1.2) (layers \"B.Cu\" \"F.Cu\"))", "backdrill"), ("(tertiary_drill (size 1.2) (layers \"F.Cu\" \"B.Cu\"))", "backdrill"),
        ("(front_post_machining counterbore (size 1.4) (depth 0.2))", "counterbore"), ("(back_post_machining countersink (size 1.4) (angle 90))", "countersink")] {
        let h = held(how);
        // The via and the pad are both named.
        assert!(h.len() == 1 && h[0].contains(says) && h[0].contains("no net at 5, 5") && h[0].contains(".1"), "{how}: {h:?}");
    }
}

#[test]
fn a_zone_keeps_its_corners_and_island_limit() {
    let pour = |fill: &str, pts: &str| {
        let r = one(&format!("(zone (net \"A\") (layer \"F.Cu\") (uuid \"00000000-0000-4000-8000-000000000001\") (min_thickness 0.2) (fill yes {fill}) (polygon (pts {pts})) (filled_polygon (layer \"F.Cu\") (pts (xy 1 1) (xy 2 1) (xy 2 2))))"));
        r.project.boards[0].items.iter().find_map(|i| if let Kind::Pour(p) = &i.kind { Some(p.clone()) } else { None }).unwrap()
    };
    let square = "(xy 0 0) (xy 10 0) (xy 10 10) (xy 0 10)";
    let um = |p: &coppercraft_model::geom::Point| (p.x / 1000, -p.y / 1000);
    let cut = pour("(smoothing chamfer) (radius 1.5) (island_removal_mode 2) (island_area_min 5)", square);
    let mut corners: Vec<_> = cut.outline.iter().map(um).collect();
    corners.sort_unstable();
    assert_eq!(corners, [(0, 1500), (0, 8500), (1500, 0), (1500, 10_000), (8500, 0), (8500, 10_000), (10_000, 1500), (10_000, 8500)]);
    assert_eq!((cut.remove_islands, cut.settings.min_island), (false, Some(5_000_000_000_000)));
    // The fill stays as it was stored.
    assert_eq!(cut.fill.iter().map(|f| f.outline.len()).collect::<Vec<_>>(), [3]);
    // Where KiCad's own fill of this triangle has the ends of its arcs, half an edge back at most.
    let round = pour("(smoothing fillet) (radius 1.5) (island_removal_mode 1) (island_area_min 5)", "(xy 0 0) (xy 10 0) (xy 2 3)");
    for (x, y) in [(6000, 1500), (3114, 2582), (1340, 2010), (1000, 1500), (1803, 0), (5728, 0)] {
        assert!(round.outline.iter().map(um).any(|p| (p.0 - x).abs() <= 2 && (p.1 - y).abs() <= 2), "{x},{y}: {:?}", round.outline);
    }
    assert_eq!(round.settings.min_island, None);
    assert_eq!(pour("(island_removal_mode 1)", square).outline.len(), 4);
    // Whichever way it is drawn, a hole runs against the outline: it is empty when poured again.
    for hole in ["(xy 4 4) (xy 6 4) (xy 6 6) (xy 4 6)", "(xy 4 6) (xy 6 6) (xy 6 4) (xy 4 4)"] {
        let p = pour("", &format!("{square})) (polygon (pts {hole}"));
        assert_eq!((coppercraft_model::geom::ring_area(&p.outline).abs() / 1e12).round() as i64, 96);
    }
}

#[test]
fn letters_of_an_outline_font_are_exact_on_the_mask() {
    let text = |layer: &str, stored: &str| format!("(gr_text \"O\" (at 5 5) (layer \"{layer}\") (uuid \"00000000-0000-4000-8000-000000000001\") (effects (font (face \"No Such Font\") (size 1 1) (thickness 0.15)))
        (render_cache \"{stored}\" 0 (polygon (pts (xy 4 4) (xy 6 4) (xy 6 6) (xy 4 6) (xy 4 5) (xy 4.5 5) (xy 4.5 5.5) (xy 5.5 5.5) (xy 5.5 4.5) (xy 4.5 4.5) (xy 4.5 5) (xy 4 5)))))");
    let kinds = |t: String| one(&t).project.boards[0].items.iter().map(|i| i.kind.clone()).collect::<Vec<_>>();
    let mask = kinds(text("B.Mask", "O"));
    let [Kind::Region { layer: Layer::BottomSolder, polygon, .. }] = &mask[..] else { panic!("{mask:?}") };
    assert_eq!(((polygon.area().abs() / 1e10).round() as i64, polygon.holes.len()), (300, 1));
    // Shapes of another text, and silkscreen, stay a text.
    assert!(matches!(kinds(text("B.Mask", "Q"))[..], [Kind::Text(_)]));
    assert!(matches!(kinds(text("F.SilkS", "O"))[..], [Kind::Text(_)]));
}

#[test]
fn text_boxes_are_drawn_with_their_border() {
    let r = one(r#"(gr_text_box "HAND SOLDER" (start 5 5) (end 20 12) (margins 0.5 0.5 0.5 0.5) (angle 0) (layer "F.SilkS") (uuid "00000000-0000-4000-8000-000000000011") (effects (font (size 1 1) (thickness 0.15)) (justify left top)) (border yes) (stroke (width 0.12) (type solid)))"#);
    let b = &r.project.boards[0];
    let tracks: Vec<_> = b.items.iter().filter_map(|i| if let Kind::Track { layer, a, b, width } = &i.kind { Some((*layer, *a, *b, *width)) } else { None }).collect();
    assert_eq!(tracks.len(), 4, "{:?}", r.warnings);
    assert!(tracks.iter().all(|(l, _, _, w)| *l == Layer::TopOverlay && *w == 120_000));
    let texts: Vec<_> = b.items.iter().filter_map(|i| if let Kind::Text(t) = &i.kind { Some(t) } else { None }).collect();
    assert_eq!(texts.len(), 1);
    let t = texts[0];
    assert_eq!((t.text.as_str(), t.layer), ("HAND SOLDER", Layer::TopOverlay));
    assert!(t.at.x >= mm(5.0) && t.at.x <= mm(20.0) && t.at.y >= mm(-12.0) && t.at.y <= mm(-5.0), "{:?}", t.at);
}

#[test]
fn text_boxes_on_the_back_keep_their_layer() {
    let r = one(r#"(gr_text_box "REV B" (start 5 5) (end 15 9) (margins 0 0 0 0) (angle 0) (layer "B.SilkS") (uuid "00000000-0000-4000-8000-000000000012") (effects (font (size 1 1) (thickness 0.15)) (justify left top)) (border yes) (stroke (width 0.1) (type solid)))"#);
    let b = &r.project.boards[0];
    let tracks: Vec<_> = b.items.iter().filter_map(|i| if let Kind::Track { layer, .. } = &i.kind { Some(*layer) } else { None }).collect();
    assert!(tracks.len() == 4 && tracks.iter().all(|l| *l == Layer::BottomOverlay));
    let t = b.items.iter().find_map(|i| if let Kind::Text(t) = &i.kind { Some(t) } else { None }).unwrap();
    assert_eq!((t.text.as_str(), t.layer), ("REV B", Layer::BottomOverlay));
    assert!(t.at.x >= mm(5.0) && t.at.x <= mm(15.0) && t.at.y >= mm(-9.0) && t.at.y <= mm(-5.0), "{:?}", t.at);
}

#[test]
fn text_boxes_in_parts_turn_with_the_part() {
    let r = one(r#"(footprint "lib:T" (layer "F.Cu") (uuid "00000000-0000-4000-9000-000000000001") (at 20 10 90) (attr smd) (fp_text_box "TURNED" (start -2 -1) (end 2 1) (margins 0.2 0.2 0.2 0.2) (angle 0) (layer "F.SilkS") (uuid "00000000-0000-4000-9000-000000000002") (effects (font (size 1 1) (thickness 0.15)) (justify left top)) (border yes) (stroke (width 0.1) (type solid))))"#);
    let b = &r.project.boards[0];
    let c = &b.components[0];
    let place = coppercraft_shapes::Place::of(c);
    let tracks: Vec<_> = c.footprint.items.iter().filter_map(|i| if let Kind::Track { layer, a, b, .. } = &i.kind { Some((*layer, place.p(*a), place.p(*b))) } else { None }).collect();
    assert_eq!(tracks.len(), 4);
    assert!(tracks.iter().all(|(l, ..)| *l == Layer::TopOverlay));
    let corners: Vec<_> = tracks.iter().flat_map(|(_, a, b)| [*a, *b]).collect();
    let xs: Vec<i64> = corners.iter().map(|p| p.x).collect();
    let ys: Vec<i64> = corners.iter().map(|p| p.y).collect();
    assert_eq!((xs.iter().min().copied(), xs.iter().max().copied(), ys.iter().min().copied(), ys.iter().max().copied()), (Some(mm(19.0)), Some(mm(21.0)), Some(mm(-12.0)), Some(mm(-8.0))));
    let t = c.footprint.items.iter().find_map(|i| if let Kind::Text(t) = &i.kind { Some(t) } else { None }).unwrap();
    assert_eq!((t.text.as_str(), t.layer), ("TURNED", Layer::TopOverlay));
    let at = place.p(t.at);
    assert!(at.x >= mm(19.0) && at.x <= mm(21.0) && at.y >= mm(-12.0) && at.y <= mm(-8.0), "{at:?}");
}

#[test]
fn tables_are_drawn_cell_by_cell_and_rule_by_rule() {
    let cell = |text: &str, start: (f64, f64), end: (f64, f64), span: &str, n: u32| {
        format!(r#"(table_cell "{text}" (start {} {}) (end {} {}) (margins 0.5 0.5 0.5 0.5) (span {span}) (layer "F.SilkS") (uuid "00000000-0000-4000-8000-0000000000{n:02}") (effects (font (size 1 1) (thickness 0.15)) (justify left top)))"#, start.0, start.1, end.0, end.1)
    };
    let cells = [
        cell("HEAD", (5.0, 5.0), (25.0, 9.0), "2 1", 21),
        cell("", (15.0, 5.0), (25.0, 9.0), "0 0", 22),
        cell("A", (5.0, 9.0), (15.0, 13.0), "1 1", 23),
        cell("B", (15.0, 9.0), (25.0, 13.0), "1 1", 24),
    ].concat();
    let table = format!(r#"(table (column_count 2) (layer "F.SilkS") (border (external yes) (header yes) (stroke (width 0.1) (type solid))) (separators (rows yes) (cols yes) (stroke (width 0.1) (type solid))) (column_widths 10 10) (row_heights 4 4) (cells {cells}))"#);
    let r = one(&table);
    let b = &r.project.boards[0];
    let tracks: Vec<_> = b.items.iter().filter_map(|i| if let Kind::Track { a, b, .. } = &i.kind { Some((*a, *b)) } else { None }).collect();
    let texts: Vec<_> = b.items.iter().filter_map(|i| if let Kind::Text(t) = &i.kind { Some(t.text.as_str()) } else { None }).collect();
    assert_eq!(texts, ["HEAD", "A", "B"]);
    assert_eq!(tracks.len(), 6, "{tracks:?}");
    let vertical = tracks.iter().find(|t| t.0.x == mm(15.0) && t.1.x == mm(15.0)).unwrap();
    assert_eq!((vertical.0.y.max(vertical.1.y), vertical.0.y.min(vertical.1.y)), (mm(-9.0), mm(-13.0)));
}

/// A box's angle turns its text, mirrored text starts at the other side, and in a part the angle is
/// from the part's own direction.
#[test]
fn text_in_a_box_turns_with_it_and_is_mirrored_in_it() {
    let text = |body: &str| {
        one(body).project.boards[0].items.iter().find_map(|i| if let Kind::Text(t) = &i.kind { Some(t.clone()) } else { None }).unwrap()
    };
    let make = |angle: i32, layer: &str, justify: &str| text(&format!(r#"(gr_text_box "AB" (start 10 10) (end 30 20) (margins 0.5 0.5 0.5 0.5) (angle {angle}) (layer "{layer}") (uuid "00000000-0000-4000-8000-000000000031") (effects (font (size 1 1) (thickness 0.15)) (justify {justify})))"#));
    let t = make(0, "F.SilkS", "left top");
    assert!(t.at.x < mm(12.0) && t.at.y > mm(-12.5) && t.angle == 0.0, "{t:?}");
    // It reads upward from the bottom left.
    let t = make(90, "F.SilkS", "left top");
    assert!(t.at.x < mm(12.5) && t.at.y < mm(-18.0) && t.angle == 90.0, "{t:?}");
    // It reads leftward from the top right.
    let t = make(0, "B.SilkS", "left top mirror");
    assert!(t.at.x > mm(28.0) && t.at.y > mm(-12.5) && t.mirror, "{t:?}");
}

#[test]
fn a_reference_picture_adds_nothing_to_the_board_and_is_said() {
    let data = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAEUlEQVR4nGNgYGD4z4AE/gMADwMB/5OV1yAAAAAASUVORK5CYII=";
    let image = format!(r#"(image (at 10 20) (scale 10) (layer "F.Cu") (uuid "00000000-0000-4000-8000-000000000001") (data "{data}"))"#);
    let part = format!(r#"(footprint "L:P" (layer "F.Cu") (uuid "f1") (at 5 5) (property "Reference" "U1" (at 0 0) (layer "F.SilkS") (hide yes) (uuid "r1")) {image})"#);
    for body in [image.clone(), part] {
        let r = one(&body);
        assert!(!r.project.boards[0].items.iter().any(|i| matches!(i.kind, Kind::Region { .. })), "{body}");
        assert!(r.info.iter().any(|i| i.starts_with("Reference pictures on the board are not drawn (1)")), "{:?}", r.info);
        assert!(!warned(&r, "picture"), "{:?}", r.warnings);
    }
}

#[test]
fn barcodes_are_drawn_where_they_are_on_their_layer() {
    for kind in ["code39", "code128"] {
        let body = format!(r#"(barcode (at 20 10 0) (layer "F.SilkS") (size 10 4) (text "ABC") (text_height 1.27) (type {kind}) (hide no) (knockout no) (margins 1 1) (uuid "00000000-0000-4000-8000-000000000002"))"#);
        let r = one(&body);
        assert!(!warned(&r, "barcode"), "{kind}: {:?}", r.warnings);
        let b = &r.project.boards[0];
        let found: Vec<_> = b.items.iter().filter_map(|i| if let Kind::Region { layer, polygon, .. } = &i.kind { Some((*layer, polygon.bbox())) } else { None }).collect();
        assert!(found.len() > 2, "{kind}: {:?}", found.len());
        assert!(found.iter().all(|(l, _)| *l == Layer::TopOverlay), "{kind}");
        let bb = found.iter().map(|(_, r)| *r).reduce(|a, b| a.union(b)).unwrap();
        assert_eq!((bb.min, bb.max), (pt(mm(15.0), mm(-12.0)), pt(mm(25.0), mm(-8.0))), "{kind}: {bb:?}");
        let t = b.items.iter().find_map(|i| if let Kind::Text(t) = &i.kind { Some(t) } else { None }).unwrap();
        assert_eq!((t.text.as_str(), t.layer, t.height), ("ABC", Layer::TopOverlay, mm(1.27)), "{kind}");
    }
}

fn coded(kind: &str, text: &str) -> String {
    format!(r#"(barcode (at 20 10 0) (layer "F.SilkS") (size 10 4) (text "{text}") (text_height 1.27) (type {kind}) (hide no) (knockout no) (margins 1 1) (uuid "00000000-0000-4000-8000-000000000002"))"#)
}

#[test]
fn a_barcode_that_would_not_scan_is_left_out_and_said() {
    for (kind, text, why) in [("qr", "ABC", "QR"), ("microqr", "ABC", "QR"), ("datamatrix", "ABC", "QR"), ("code39", "A_B", "cannot hold"), ("code128", "5 \u{b5}F", "cannot hold")] {
        let r = one(&coded(kind, text));
        assert!(warned(&r, why) && warned(&r, &format!("the {kind} barcode at 20, 10 mm is left out")), "{kind}: {:?}", r.warnings);
        assert!(r.project.boards[0].items.iter().all(|i| !matches!(i.kind, Kind::Region { .. } | Kind::Text(_))), "{kind}");
    }
}

/// The widths in modules along a line through the middle of the bars [`coded`] draws, from the
/// first bar to the last. Ten modules of nothing have to lie on each side.
fn scanned(r: &Imported) -> Vec<i64> {
    let bars: Vec<_> = r.project.boards[0].items.iter().filter_map(|i| if let Kind::Region { polygon, .. } = &i.kind { Some(polygon.bbox()) } else { None }).collect();
    let mut bars: Vec<(i64, i64)> = bars.iter().inspect(|b| assert!(b.min.y < mm(-10.0) && b.max.y > mm(-10.0), "{b:?}")).map(|b| (b.min.x, b.max.x)).collect();
    bars.sort_unstable();
    let module = bars.iter().map(|(a, b)| b - a).min().unwrap() as f64;
    let in_modules = |nm: i64| {
        let n = (nm as f64 / module).round();
        assert!((nm as f64 / module - n).abs() < 0.001 && n > 0.0, "{nm} of {module}");
        n as i64
    };
    // The text the import adds lies below the bars, so the line meets nothing but them.
    let text_top = r.project.boards[0].items.iter().filter_map(|i| if let Kind::Text(t) = &i.kind { Some(t.at.y + t.height) } else { None });
    assert!(text_top.into_iter().all(|y| y < mm(-10.0)));
    let mut widths = vec![];
    for (i, &(a, b)) in bars.iter().enumerate() {
        if i > 0 {
            widths.push(in_modules(a - bars[i - 1].1));
        }
        widths.push(in_modules(b - a));
    }
    widths
}

/// Code 39 read by its own rule, not by a table of patterns: in each character the two wide bars
/// add up, with weights 1 2 4 7 0, to a place in the row of ten that the wide space picks.
fn read_code39(widths: &[i64]) -> String {
    assert_eq!(widths.len() % 10, 9);
    let mut out = String::new();
    for c in widths.chunks(10) {
        assert!(c.iter().all(|&w| w == 1 || w == 2), "{c:?}");
        assert!(c.len() == 9 || c[9] == 1, "a narrow gap: {c:?}");
        let bars: Vec<usize> = (0..5).filter(|i| c[2 * i] == 2).collect();
        let spaces: Vec<usize> = (0..4).filter(|i| c[2 * i + 1] == 2).collect();
        out.push(match (bars.len(), spaces.as_slice()) {
            (2, &[space]) => {
                let n = bars.iter().map(|&i| [1, 2, 4, 7, 0][i]).sum::<usize>();
                let row = ["UVWXYZ-. *", "1234567890", "ABCDEFGHIJ", "KLMNOPQRST"][space];
                row.chars().nth(if n == 11 { 9 } else { n - 1 }).unwrap()
            }
            (0, &[0, 1, 2]) => '$',
            (0, &[0, 1, 3]) => '/',
            (0, &[0, 2, 3]) => '+',
            (0, &[1, 2, 3]) => '%',
            _ => panic!("no Code 39 character: {c:?}"),
        });
    }
    out.strip_prefix('*').and_then(|t| t.strip_suffix('*')).expect("start and stop").into()
}

/// The widths of the Code 128 symbols 0 to 105, as ISO/IEC 15417 lists them.
const WIDTHS128: &str = "212222 222122 222221 121223 121322 131222 122213 122312 132212 221213 221312 231212 112232 122132 122231 113222 123122 123221 223211 221132 221231 213212 223112 312131 311222 321122 321221 312212 322112 322211 212123 212321 232121 111323 131123 131321 112313 132113 132311 211313 231113 231311 112133 112331 132131 113123 113321 133121 313121 211331 231131 213113 213311 213131 311123 311321 331121 312113 312311 332111 314111 221411 431111 111224 111422 121124 121421 141122 141221 112214 112412 122114 122411 142112 142211 241211 221114 413111 241112 134111 111242 121142 121241 114212 124112 124211 411212 421112 421211 212141 214121 412121 111143 111341 131141 114113 114311 411113 411311 113141 114131 311141 411131 211412 211214 211232";

/// Code 128 in set B, with its check symbol and stop.
fn read_code128(widths: &[i64]) -> String {
    let (body, stop) = widths.split_at(widths.len() - 7);
    assert_eq!(stop, [2, 3, 3, 1, 1, 1, 2], "stop");
    let values: Vec<usize> = body.chunks(6).map(|c| {
        let w: String = c.iter().map(ToString::to_string).collect();
        WIDTHS128.split(' ').position(|p| p == w).unwrap_or_else(|| panic!("no Code 128 symbol: {w}"))
    }).collect();
    let (&check, data) = values.split_last().unwrap();
    assert_eq!(check, (data[0] + data.iter().enumerate().map(|(i, v)| i * v).sum::<usize>()) % 103, "check symbol");
    // Set C holds two digits a symbol; 99 and 100 change the set.
    let mut pairs = data[0] == 105;
    assert!(pairs || data[0] == 104, "start B or C");
    data[1..].iter().map(|&v| match (pairs, v) {
        (false, 99) | (true, 100) => {
            pairs = !pairs;
            String::new()
        }
        (true, v) => format!("{v:02}"),
        (false, v) => {
            assert!(v < 95, "{v}");
            char::from(32 + u8::try_from(v).unwrap()).to_string()
        }
    }).collect()
}

#[test]
fn the_drawn_bars_read_back_as_the_text() {
    for text in ["0123456789", "ABCDEFGHIJ", "KLMNOPQRST", "UVWXYZ-. ", "$/+%", "a1 b2"] {
        let r = one(&coded("code39", text));
        assert_eq!(read_code39(&scanned(&r)), text.to_uppercase());
    }
    let all: Vec<char> = (32u8..127).map(char::from).filter(|c| !matches!(c, '"' | '\\' | '$')).collect();
    for text in all.chunks(12).map(String::from_iter).chain(["$".into()]) {
        let r = one(&coded("code128", &text));
        assert_eq!(read_code128(&scanned(&r)), text);
    }
}

#[test]
fn what_is_still_left_out_is_said_once() {
    let body = "(target plus (at 1 1) (size 1))".repeat(3) + &"(gr_bbox (start 0 0) (end 1 1) (layer \"F.SilkS\"))".repeat(2);
    let r = one(&body);
    let count = |what: &str| r.warnings.iter().filter(|w| w.contains(what)).count();
    assert_eq!((count("alignment target"), count("drawn frame")), (1, 1), "{:?}", r.warnings);
    assert!(r.warnings.iter().any(|w| w.contains("(3 of them)")), "{:?}", r.warnings);
}

const MINI_BOARD: &str = "(kicad_pcb (version 20260206)\n (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal))\n (segment (start 1 1) (end 2 2) (width 0.2) (layer \"F.Cu\"))\n)\n";
const MINI_SHEET: &str = "(kicad_sch (version 20260306) (generator \"test\") (uuid \"00000000-0000-4000-8000-000000000001\") (paper \"A4\"))\n";

#[test]
fn cut_off_files_never_panic() {
    let d = dir();
    let pcb = d.path().join("b.kicad_pcb");
    for n in 0..=MINI_BOARD.len() {
        std::fs::write(&pcb, &MINI_BOARD[..n]).unwrap();
        let _ = import_project(&pcb);
    }
    let sch = d.path().join("s.kicad_sch");
    for n in 0..=MINI_SHEET.len() {
        std::fs::write(&sch, &MINI_SHEET[..n]).unwrap();
        let _ = import_project(&sch);
    }
}

#[test]
fn byte_mutated_files_never_panic() {
    let d = dir();
    let pattern = b"()\\\"\xff9";
    for (name, text) in [("b.kicad_pcb", MINI_BOARD), ("s.kicad_sch", MINI_SHEET)] {
        let path = d.path().join(name);
        let original = text.as_bytes();
        for i in 0..original.len() {
            let mut bytes = original.to_vec();
            bytes[i] = pattern[i % pattern.len()];
            std::fs::write(&path, &bytes).unwrap();
            let _ = import_project(&path);
        }
    }
}

#[test]
fn folders_and_non_utf8_files_are_refused_in_plain_words() {
    let d = dir();
    let pcb = d.path().join("b.kicad_pcb");
    std::fs::write(&pcb, board(20_260_206, "")).unwrap();
    std::fs::create_dir(d.path().join("b.kicad_pro")).unwrap();
    let e = import_project(&pcb).unwrap_err();
    assert!(e.contains("b.kicad_pro") && e.contains("folder") && e.contains("move"), "{e}");
    std::fs::remove_dir(d.path().join("b.kicad_pro")).unwrap();
    std::fs::write(&pcb, [0xffu8, 0xfe, 0x00]).unwrap();
    let e = import_project(&pcb).unwrap_err();
    assert!(e.contains("b.kicad_pcb") && e.contains("UTF-8") && e.contains("backup"), "{e}");
    std::fs::write(&pcb, board(20_260_206, "")).unwrap();
    std::fs::create_dir(d.path().join("b.kicad_dru")).unwrap();
    let e = import_project(&pcb).unwrap_err();
    assert!(e.contains("b.kicad_dru") && e.contains("folder"), "{e}");
    std::fs::remove_dir(d.path().join("b.kicad_dru")).unwrap();
    std::fs::create_dir(d.path().join("b.kicad_sch")).unwrap();
    let r = import_project(&pcb).unwrap();
    assert!(warned(&r, "b.kicad_sch") && warned(&r, "folder"), "{:?}", r.warnings);
}

#[test]
fn absurd_text_box_margins_are_refused_not_overflowed() {
    let body = r#"(gr_text_box "T" (start 5 5) (end 20 12) (margins 1e300 0 0 0) (angle 0) (layer "F.SilkS") (uuid "00000000-0000-4000-8000-000000000011") (effects (font (size 1 1) (thickness 0.15)) (justify left top)) (border yes) (stroke (width 0.12) (type solid)))"#;
    let e = open(&[("b.kicad_pcb", &board(20_260_206, body))]).unwrap_err();
    assert!(e.contains("b.kicad_pcb is damaged") && e.contains("margins") && e.contains("1e300"), "{e}");
}

#[test]
fn absurd_project_numbers_are_refused() {
    let pro = r#"{"net_settings":{"classes":[{"name":"Default","clearance":1e300}]}}"#;
    let e = open(&[("b.kicad_pcb", &board(20_260_206, "")), ("b.kicad_pro", pro)]).unwrap_err();
    assert!(e.contains("b.kicad_pro") && e.contains("number") && e.contains("too large"), "{e}");
}

#[test]
fn an_absurd_drawing_sheet_is_told() {
    let pro = r#"{"schematic":{"page_layout_descr_file":"b.kicad_wks"}}"#;
    let huge = "(kicad_wks (version 20231118) (setup (left_margin 1e300) (right_margin 10) (top_margin 10) (bottom_margin 10)) (line (start 0 0) (end 10 0)))\n";
    let r = open(&[("b.kicad_pcb", &board(20_260_206, "")), ("b.kicad_sch", MINI_SHEET), ("b.kicad_pro", pro), ("b.kicad_wks", huge)]).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("b.kicad_wks") && w.contains("1e300") && w.contains("damaged")), "{:?}", r.warnings);
}

#[test]
fn a_missing_top_sheet_is_told() {
    let pro = r#"{"schematic": {"top_level_sheets": [{"filename": "b.kicad_sch", "name": "One"}, {"filename": "two.kicad_sch", "name": "Two"}]}}"#;
    let r = open(&[("b.kicad_pro", pro), ("b.kicad_sch", MINI_SHEET)]).unwrap();
    assert_eq!(r.project.sheets.len(), 1);
    assert!(warned(&r, "the top sheet two.kicad_sch is not there, so its parts and nets are not imported") && !warned(&r, "sheet b.kicad_sch"), "{:?}", r.warnings);
}

#[test]
fn damaged_custom_rules_files_are_told() {
    let good = board(20_260_206, "");
    assert!(open(&[("b.kicad_pcb", &good), ("b.kicad_dru", "")]).is_ok(), "an empty file has no rules");
    let r = open(&[("b.kicad_pcb", &good), ("b.kicad_dru", "(kicad_pcb (version 20260206))\n")]).unwrap();
    assert!(warned(&r, "b.kicad_dru") && warned(&r, "(kicad_pcb)") && warned(&r, "Custom Rules"), "{:?}", r.warnings);
    let r = open(&[("b.kicad_pcb", &good), ("b.kicad_dru", "(version 1)\n(nonsense x)\n(rule a (constraint clearance (min 1mm)))\n")]).unwrap();
    assert!(warned(&r, "(nonsense)") && r.project.boards[0].rules.iter().any(|r| r.name() == "a"), "{:?}", r.warnings);
    let r = open(&[("b.kicad_pcb", &good), ("b.kicad_dru", "(rule a (constraint clearance (min 1mm)))\n")]).unwrap();
    assert!(warned(&r, "b.kicad_dru has no (version ...)") && !r.project.boards[0].rules.iter().any(|r| r.name() == "a"), "{:?}", r.warnings);
    let huge = "(version 1)\n(rule \"a\" (constraint clearance (min 100001mm)))\n";
    let r = open(&[("b.kicad_pcb", &good), ("b.kicad_dru", huge)]).unwrap();
    assert!(warned(&r, "b.kicad_dru") && warned(&r, "100001mm") && warned(&r, "Custom Rules"), "{:?}", r.warnings);
}

/// Whoever waits hears each step, and Cancel at any of them ends the import.
#[test]
fn an_import_says_its_steps_and_stops_when_cancelled() {
    use coppercraft_model::progress;
    use std::sync::{Arc, Mutex};
    let run = |stop_at: Option<usize>| {
        let steps = Arc::new(Mutex::new(vec![]));
        let heard = steps.clone();
        let to: progress::Sink = Arc::new(move |step: &str, _, _| {
            let mut all = heard.lock().unwrap();
            all.push(step.to_string());
            stop_at.is_none_or(|n| all.len() <= n)
        });
        let got = progress::watch(to, || open(&[("b.kicad_pcb", &board(20_260_206, ""))]));
        (got, steps.lock().unwrap().clone())
    };
    let (got, steps) = run(None);
    assert_eq!((got.is_ok(), steps), (true, ["Reading b.kicad_pcb", "Placing the board's objects", "Reading the 3D models"].map(String::from).to_vec()));
    for n in 0..3 {
        assert_eq!(run(Some(n)).0.err().as_deref(), Some("cancelled"), "stopped after {n}");
    }
}

/// A file from before KiCad listed a pad's zone layers says nothing of them, and KiCad works them
/// out when it fills the zones again: copper that a stored fill joins is kept.
#[test]
fn a_fill_joins_a_pad_that_lists_no_zone_layers() {
    let layers = "(layers (0 \"F.Cu\" signal) (4 \"In1.Cu\" signal) (6 \"In2.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))";
    let pad = |x: i32, net: &str, listed: &str| format!("(footprint \"T:P\" (layer \"F.Cu\") (at {x} 5) (property \"Reference\" \"J{x}\" (at 0 -2 0) (layer \"F.Fab\")) (pad \"1\" thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers \"*.Cu\") (remove_unused_layers yes) (keep_end_layers yes) {listed} (net \"{net}\")))");
    let square = |x0: f64, x1: f64| format!("(pts (xy {x0} 2) (xy {x1} 2) (xy {x1} 8) (xy {x0} 8))");
    // A fill over the first pad and the second, one that spokes into the third, and none at the fourth.
    let zone = |net: &str, pts: String| format!("(zone (net \"{net}\") (layer \"In1.Cu\") (hatch edge 0.5) (fill yes) (polygon {pts}) (filled_polygon (layer \"In1.Cu\") {pts}))");
    let body = [
        pad(5, "A", ""), pad(10, "A", "(zone_layer_connections)"), pad(15, "B", ""), pad(25, "C", ""),
        zone("A", square(2.0, 12.0)), zone("B", square(15.8, 20.0)), zone("A", square(23.0, 27.0)),
    ];
    let text = format!("(kicad_pcb (version 20260206) (generator \"test\") (general (thickness 1.6)) {layers} {OUTLINE} {})", body.join(" "));
    let r = open(&[("b.kicad_pcb", &text)]).unwrap();
    let b = &r.project.boards[0];
    let off = |x: i32, inner: u8| {
        let part = b.components.iter().find(|c| c.designator == format!("J{x}")).unwrap();
        b.stripped_layers(part.id, Some("1")).contains(&Layer::Copper(inner))
    };
    // KiCad's empty list says that no zone joins it.
    assert_eq!([off(5, 1), off(10, 1), off(15, 1), off(25, 1)], [false, true, false, true]);
    assert!(off(5, 2), "no fill on the other layer");
}

/// KiCad puts such a text in the outline's Gerber without cutting along it.
#[test]
fn a_text_on_edge_cuts_is_a_mark_in_the_profile() {
    let text = "(gr_text \"ROUTE OUT\" (at 5 5) (layer \"Edge.Cuts\") (uuid \"00000000-0000-4000-8000-000000000021\") (effects (font (size 1 1) (thickness 0.15))))";
    let r = one(text);
    let b = &r.project.boards[0];
    assert_eq!(b.outline.len(), 4);
    let layers: Vec<Layer> = b.items.iter().filter_map(|i| if let Kind::Text(t) = &i.kind { Some(t.layer) } else { None }).collect();
    assert_eq!(layers, [Layer::OUTLINE_MARKS]);
    let d = dir();
    let files = crate::write_project(&r.project, d.path(), "out").unwrap();
    let written = std::fs::read_to_string(&files.boards[0]).unwrap();
    let at = written.find("\"ROUTE OUT\"").unwrap();
    assert!(written[at..].split("(uuid").next().unwrap().contains("(layer \"Edge.Cuts\")"), "{written}");
}
