//! Barcodes, and dimensions in a part, against the Gerbers kicad-cli plots of the same board; and what
//! a save writes for them. KiCad keeps both where they are on the board, also inside a part.

mod common;

use common::*;
use coppercraft_kicad::project::import_project;
use coppercraft_model::Project;
use std::path::{Path, PathBuf};

const U: &str = "00000000-0000-4000-8000-";

fn board(items: &[String]) -> String {
    format!(r#"(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.0") (general (thickness 1.6))
 (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (7 "B.SilkS" user) (25 "Edge.Cuts" user) (35 "F.Fab" user))
 {}
 (gr_rect (start 0 0) (end 400 400) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts") (uuid "{U}000000000900"))
)"#, items.join("\n "))
}

fn barcode(n: usize, (x, y, a): (f64, f64, f64), side: &str, kind: &str, text: &str) -> String {
    format!(r#"(barcode (at {x} {y} {a}) (layer "{side}.SilkS") (size 20 8) (text "{text}") (text_height 2) (type {kind}) (hide no) (knockout no) (margins 1 1) (uuid "{U}{:012}"))"#, n * 10 + 1)
}

fn part(n: usize, (x, y, rot): (f64, f64, f64), side: &str, child: &str) -> String {
    format!(r#"(footprint "lib:P" (layer "{side}.Cu") (uuid "{U}{:012}") (at {x} {y} {rot})
  (property "Reference" "U{n}" (at 0 0 {rot}) (layer "{side}.Fab") (hide yes) (uuid "{U}{:012}"))
  {child})"#, n * 10 + 2, n * 10 + 3)
}

fn dimension(n: usize, (x, y): (f64, f64), side: &str, kind: &str, more: &str) -> String {
    let ends = format!("(xy {x} {y}) (xy {} {})", x + 10.0, y + 4.0);
    let ext = if matches!(kind, "aligned" | "orthogonal") { "(extension_height 0.5)" } else { "" };
    format!(r#"(dimension (type {kind}) (layer "{side}.SilkS") (uuid "{U}{:012}") (pts {ends}) {more}
   (format (prefix "") (suffix "") (units 3) (units_format 1) (precision 4))
   (style (thickness 0.1) (arrow_length 1.27) (text_position_mode 0) (arrow_direction outward) {ext} (extension_offset 0.5) (keep_text_aligned yes))
   (gr_text "D" (at {} {} 0) (layer "{side}.SilkS") (uuid "{U}{:012}") (effects (font (size 1 1) (thickness 0.15)))))"#, n * 10 + 4, x + 5.0, y - 4.0, n * 10 + 5)
}

/// A silk layer of a Gerber: its filled areas and its strokes' ends, in millimetres.
#[derive(Default)]
struct Plot {
    areas: Vec<Vec<(f64, f64)>>,
    strokes: Vec<[(f64, f64); 2]>,
}

fn plot(file: &Path) -> Plot {
    let text = std::fs::read_to_string(file).unwrap();
    assert!(text.contains("FSLAX46Y46") && text.contains("MOMM"), "{}", file.display());
    let (mut out, mut area, mut at) = (Plot::default(), None::<Vec<(f64, f64)>>, (0.0, 0.0));
    for line in text.lines().map(str::trim) {
        if line.starts_with("G36") {
            area = Some(vec![]);
        } else if line.starts_with("G37") {
            out.areas.extend(area.take());
        } else if line.starts_with(['X', 'Y', 'G']) && line.ends_with('*') && line.contains('D') {
            let word = |key: char| line.split_once(key).map(|(_, rest)| rest.chars().take_while(|c| *c == '-' || c.is_ascii_digit()).collect::<String>()).and_then(|v| v.parse::<f64>().ok()).map(|v| v / 1e6);
            let to = (word('X').unwrap_or(at.0), word('Y').unwrap_or(at.1));
            if let Some(a) = area.as_mut() {
                a.push(to);
            } else if line.ends_with("D01*") {
                out.strokes.push([at, to]);
            }
            at = to;
        }
    }
    out
}

/// KiCad's front and back silk of the board file.
fn kicads(cli: &Path, pcb: &Path) -> [Plot; 2] {
    let out = pcb.with_extension("plots");
    let o = run(cli, &["pcb", "export", "gerbers", "--layers", "F.SilkS,B.SilkS", "-o", &format!("{}/", out.display()), pcb.to_str().unwrap()]);
    assert!(o.status.success(), "{}", out_text(&o));
    silk(std::fs::read_dir(&out).unwrap().map(|f| f.unwrap().path()))
}

/// Our front and back silk of the project.
fn ours(project: Project, dir: &Path) -> [Plot; 2] {
    let mut s = coppercraft_engine::session();
    s.project = project;
    let made = s.run("export.gerbers", serde_json::json!({"dir": dir})).unwrap();
    let out = silk(made["files"].as_array().unwrap().iter().map(|f| dir.join(f.as_str().unwrap())));
    assert!(out.iter().any(|p| !p.areas.is_empty() || !p.strokes.is_empty()), "no silk of ours was read: {made}");
    out
}

fn silk(files: impl Iterator<Item = PathBuf>) -> [Plot; 2] {
    let mut out = [Plot::default(), Plot::default()];
    for f in files {
        // KiCad ends its silk files .gto and .gbo, and we name ours F_Silkscreen.gbr and B_Silkscreen.gbr.
        let name = f.file_name().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if let Some(i) = [[".gto", "f_silkscreen.gbr"], [".gbo", "b_silkscreen.gbr"]].iter().position(|ends| ends.iter().any(|e| name.ends_with(e))) {
            out[i] = plot(&f);
        }
    }
    out
}

fn written(dir: &str, items: &[String]) -> TempDir {
    let dir = temp_dir(dir);
    // The path keeps its folder from being removed.
    let pcb = dir.child("Demo.kicad_pcb");
    std::fs::write(&pcb, board(items)).unwrap();
    std::fs::write(dir.join("Demo.kicad_pro"), "{}").unwrap();
    pcb
}

/// Near enough to `centre` to belong to it.
fn near(p: (f64, f64), centre: (f64, f64)) -> bool {
    (p.0 - centre.0).abs() < 30.0 && (p.1 - centre.1).abs() < 30.0
}

/// The points seen from `centre` with the turn of `angle` taken off.
fn unturned(points: impl Iterator<Item = (f64, f64)>, centre: (f64, f64), angle: f64) -> Vec<(f64, f64)> {
    let (s, c) = (-angle).to_radians().sin_cos();
    points.map(|(x, y)| (x - centre.0, y - centre.1)).map(|(x, y)| (x * c - y * s, x * s + y * c)).collect()
}

/// Left, bottom, right, top.
fn bounds(points: &[(f64, f64)]) -> [f64; 4] {
    points.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)])
}

struct Case {
    what: String,
    /// Where the barcode is in the KiCad file.
    at: (f64, f64, f64),
    back: bool,
}

/// What is wrong with our barcode against KiCad's, if anything is.
fn differs(case: &Case, kicad: &Plot, mine: &Plot) -> Option<String> {
    let centre = (case.at.0, -case.at.1);
    let cell = |p: &Plot| p.areas.iter().filter(|a| near(a[0], centre)).cloned().collect::<Vec<_>>();
    // KiCad's bars are rectangles, and its letters are areas with many corners.
    let (bars, letters): (Vec<_>, Vec<_>) = cell(kicad).into_iter().partition(|a| a.len() <= 5);
    let made = cell(mine);
    let within = |a: &[(f64, f64)], b: &[(f64, f64)]| a.iter().all(|p| b.iter().any(|q| (p.0 - q.0).hypot(p.1 - q.1) < 0.003));
    let found = made.iter().filter(|a| bars.iter().any(|b| within(a, b) && within(b, a))).count();
    if bars.is_empty() || made.len() != bars.len() || found != bars.len() {
        return Some(format!("{}: {found} of KiCad's {} bars are ours, and we draw {}", case.what, bars.len(), made.len()));
    }
    let theirs = bounds(&unturned(letters.iter().flatten().copied(), centre, case.at.2));
    let ends: Vec<_> = mine.strokes.iter().filter(|s| near(s[0], centre)).flatten().copied().collect();
    let ends = unturned(ends.into_iter(), centre, case.at.2);
    if ends.is_empty() || letters.is_empty() {
        return Some(format!("{}: no text, KiCad has {} letters", case.what, letters.len()));
    }
    // Our strokes are 1/8 of the text height wide, so their ends are half of that inside the plot.
    let mut b = bounds(&ends);
    b = [b[0] - 0.125, b[1] - 0.125, b[2] + 0.125, b[3] + 0.125];
    if (b[1] - theirs[1]).abs() > 0.2 || (b[3] - theirs[3]).abs() > 0.2 || ((b[0] + b[2]) - (theirs[0] + theirs[2])).abs() > 0.6 {
        return Some(format!("{}: the text is at {b:.2?} from the bars' middle, KiCad's at {theirs:.2?}", case.what));
    }
    // The text ends in a full stop: which end of the baseline it is on says which way it reads.
    let low = bounds(&ends.iter().copied().filter(|p| p.1 < b[1] + 0.5).collect::<Vec<_>>());
    let all = bounds(&ends);
    let reads_back = (low[0] - all[0]).abs() < 0.1 && (low[2] - all[2]).abs() > 0.5;
    let reads_on = (low[2] - all[2]).abs() < 0.1 && (low[0] - all[0]).abs() > 0.5;
    let right = if case.back { reads_back } else { reads_on };
    (!right).then(|| format!("{}: the text reads the wrong way (baseline {low:.2?} of {all:.2?})", case.what))
}

#[test]
fn barcodes_are_where_kicad_plots_them() {
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip("barcodes_are_where_kicad_plots_them", "kicad-cli");
        return;
    };
    let (mut items, mut cases) = (vec![], vec![]);
    let cell = |n: usize| (40.0 + 70.0 * (n % 5) as f64, 40.0 + 70.0 * (n / 5) as f64);
    for kind in ["code39", "code128"] {
        for side in ["F", "B"] {
            for angle in [0.0, 30.0] {
                let n = cases.len();
                let (x, y) = cell(n);
                items.push(barcode(n, (x, y, angle), side, kind, "TT."));
                cases.push(Case { what: format!("{kind} on the board's {side} at {angle}"), at: (x, y, angle), back: side == "B" });
            }
        }
        for (side, turn, angle) in [("F", 0.0, 0.0), ("F", 90.0, 0.0), ("F", 90.0, 30.0), ("B", 0.0, 0.0), ("B", 90.0, 0.0), ("B", 90.0, 30.0)] {
            let n = cases.len();
            let (x, y) = cell(n);
            let at = (x + 4.0, y + 3.0, angle);
            items.push(part(n, (x, y, turn), side, &barcode(n, at, side, kind, "TT.")));
            cases.push(Case { what: format!("{kind} at {angle} in a part on {side} turned {turn}"), at, back: side == "B" });
        }
    }
    let pcb = written("barcode-plots", &items);
    // Both plot and read the file as KiCad itself writes it.
    let o = run(&cli, &["pcb", "upgrade", "--force", pcb.to_str().unwrap()]);
    assert!(o.status.success(), "{}", out_text(&o));
    let imported = import_project(&pcb).unwrap();
    let (theirs, mine) = (kicads(&cli, &pcb), ours(imported.project, &pcb.with_file_name("ours")));
    let wrong: Vec<String> = cases.iter().filter_map(|c| differs(c, &theirs[usize::from(c.back)], &mine[usize::from(c.back)])).collect();
    assert!(wrong.is_empty(), "{} of {}:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
    std::fs::remove_dir_all(pcb.parent().unwrap()).ok();
}

#[test]
fn barcode_bars_are_those_kicad_plots_for_the_same_text() {
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip("barcode_bars_are_those_kicad_plots_for_the_same_text", "kicad-cli");
        return;
    };
    let texts = ["1", "12", "123", "1234", "12345", "1234567", "A1", "A12", "A123", "A1234", "A12345", "A12B", "A1234B", "A12345B", "A1234567B", "AB12CD34", "1234AB56", "12 34", "(1234)", "12AB", "0000A00", "A00000000", "a1~", "{x}"];
    let all39 = ["0123456789", "ABCDEFGHIJKLM", "NOPQRSTUVWXYZ", "-. $/+%", "abc"];
    let cases: Vec<(&str, &str)> = texts.iter().map(|t| ("code128", *t)).chain(all39.iter().map(|t| ("code39", *t))).collect();
    let centre = |n: usize| (40.0 + 70.0 * (n % 5) as f64, 30.0 + 60.0 * (n / 5) as f64);
    let items: Vec<String> = cases.iter().enumerate().map(|(n, (kind, text))| barcode(n, (centre(n).0, centre(n).1, 0.0), "F", kind, text)).collect();
    let pcb = written("barcode-texts", &items);
    let imported = import_project(&pcb).unwrap();
    let (theirs, mine) = (kicads(&cli, &pcb), ours(imported.project, &pcb.with_file_name("ours")));
    let bars = |p: &Plot, n: usize| {
        let c = (centre(n).0, -centre(n).1);
        let mut out: Vec<(i64, i64)> = p.areas.iter().filter(|a| near(a[0], c) && a.len() <= 5).map(|a| bounds(a)).map(|b| (((b[0] - c.0) * 100.0).round() as i64, ((b[2] - c.0) * 100.0).round() as i64)).collect();
        out.sort_unstable();
        out
    };
    let wrong: Vec<String> = cases.iter().enumerate().filter_map(|(n, (kind, text))| {
        let (k, o) = (bars(&theirs[0], n), bars(&mine[0], n));
        assert!(!k.is_empty(), "KiCad draws {kind} {text:?}");
        (k != o).then(|| format!("{kind} {text:?}: {} bars, KiCad {}", o.len(), k.len()))
    }).collect();
    assert!(wrong.is_empty(), "{} of {}:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
    std::fs::remove_dir_all(pcb.parent().unwrap()).ok();
}

/// A part KiCad 10.0.7 wrote after it moved it 20 mm, turned it 90 degrees and flipped it to the
/// bottom: a barcode that was at (105, 110), 30 degrees, on the front silk went with it, and is kept
/// where it is on the board.
const KICAD_WRITTEN: &str = r#"	(footprint "L:P"
		(layer "B.Cu")
		(uuid "00000000-0000-4000-8000-0000000000f1")
		(at 120 100 -90)
		(property "Reference" "U1"
			(at 0 20 90)
			(layer "B.Fab")
			(hide yes)
			(uuid "00000000-0000-4000-8000-0000000000f2")
			(effects
				(font
					(size 1.27 1.27)
				)
				(justify mirror)
			)
		)
		(property "Value" ""
			(at 0 0 90)
			(layer "B.Fab")
			(uuid "78d8cf7c-ffce-4bc6-9749-ecfcb9477293")
			(effects
				(font
					(size 1.27 1.27)
				)
				(justify mirror)
			)
		)
		(property "Datasheet" ""
			(at 0 0 90)
			(layer "B.Fab")
			(hide yes)
			(uuid "f33cb137-7f41-4af6-8159-7f9a265d39bb")
			(effects
				(font
					(size 1.27 1.27)
				)
				(justify mirror)
			)
		)
		(property "Description" ""
			(at 0 0 90)
			(layer "B.Fab")
			(hide yes)
			(uuid "e1b32c0c-fcb4-46f6-b4a7-ea7a456c2e40")
			(effects
				(font
					(size 1.27 1.27)
				)
				(justify mirror)
			)
		)
		(duplicate_pad_numbers_are_jumpers no)
		(barcode
			(at 130 105 300)
			(layer "B.SilkS")
			(size 20 8)
			(text "TT.")
			(text_height 2)
			(type code39)
			(hide no)
			(knockout no)
			(margins 1 1)
			(uuid "00000000-0000-4000-8000-0000000000b1")
		)
		(embedded_fonts no)
	)"#;

#[test]
fn a_barcode_in_a_part_kicad_moved_turned_and_flipped_is_where_kicad_plots_it() {
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip("a_barcode_in_a_part_kicad_moved_turned_and_flipped_is_where_kicad_plots_it", "kicad-cli");
        return;
    };
    let pcb = written("barcode-kicad-written", &[KICAD_WRITTEN.to_string()]);
    let imported = import_project(&pcb).unwrap();
    let (theirs, mine) = (kicads(&cli, &pcb), ours(imported.project, &pcb.with_file_name("ours")));
    let case = Case { what: "as KiCad wrote it".into(), at: (130.0, 105.0, 300.0), back: true };
    assert_eq!(differs(&case, &theirs[1], &mine[1]), None);
    std::fs::remove_dir_all(pcb.parent().unwrap()).ok();
}

/// A dimension in a part is the same on the fab files as the same one on the board, which is how
/// KiCad plots them.
#[test]
fn a_dimension_in_a_turned_or_bottom_part_is_where_it_is_on_the_board() {
    let kinds = [("aligned", "(height 3)"), ("orthogonal", "(height 3) (orientation 0)"), ("orthogonal", "(height 3) (orientation 1)"), ("radial", "(leader_length 3)"), ("leader", ""), ("center", "")];
    let sides = [("F", 90.0), ("F", 180.0), ("B", 0.0), ("B", 90.0)];
    let mut wrong = vec![];
    for (kind, more) in kinds {
        for (side, turn) in sides {
            let d = dimension(1, (105.0, 110.0), side, kind, more);
            let plots = |name: &str, item: String| {
                let pcb = written(name, &[item]);
                let made = ours(import_project(&pcb).unwrap().project, &pcb.with_file_name("ours"));
                let kicad = kicad_cli().map(|cli| kicads(&cli, &pcb));
                std::fs::remove_dir_all(pcb.parent().unwrap()).ok();
                (made, kicad)
            };
            let lines = |p: &[Plot; 2]| {
                let mut out: Vec<[(i64, i64); 2]> = p[usize::from(side == "B")].strokes.iter().map(|s| {
                    let mut s = s.map(|p| ((p.0 * 100.0).round() as i64, (p.1 * 100.0).round() as i64));
                    s.sort_unstable();
                    s
                }).collect();
                out.sort_unstable();
                // KiCad plots some lines of a dimension in a part twice.
                out.dedup();
                out
            };
            let (on_board, board_kicad) = plots("dim-board", d.clone());
            let (in_part, part_kicad) = plots("dim-part", part(1, (100.0, 100.0, turn), side, &d));
            if let (Some(a), Some(b)) = (board_kicad, part_kicad) {
                assert_eq!(lines(&a), lines(&b), "KiCad: {kind} {more} in a part on {side} turned {turn}");
            }
            assert!(!lines(&on_board).is_empty());
            if lines(&on_board) != lines(&in_part) {
                wrong.push(format!("{kind} {more} in a part on {side} turned {turn}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A part with a barcode and two dimensions in it, a barcode on the board and a line.
fn to_save() -> [String; 3] {
    let mut child = barcode(1, (105.0, 110.0, 30.0), "F", "code39", "TT.");
    child.push_str(&dimension(2, (105.0, 120.0), "F", "orthogonal", "(height 3) (orientation 0)"));
    child.push_str(&dimension(3, (105.0, 130.0), "F", "aligned", "(height 3)"));
    [
        part(4, (100.0, 100.0, 0.0), "F", &child),
        barcode(5, (200.0, 100.0, 0.0), "F", "code128", "KEEP"),
        format!(r#"(gr_line (start 10 10) (end 20 10) (stroke (width 0.1) (type solid)) (layer "F.SilkS") (uuid "{U}000000000060"))"#),
    ]
}

/// The board file as it is after `change` to the imported project, written over the KiCad project.
fn saved(name: &str, change: impl FnOnce(&mut Project)) -> (String, String, Project, Project) {
    let pcb = written(name, &to_save());
    let before = std::fs::read_to_string(&pcb).unwrap();
    let pro = pcb.with_extension("kicad_pro");
    let imported = import_project(&pro).unwrap();
    let mut project = imported.project;
    change(&mut project);
    let out = temp_dir(&format!("{name}-out"));
    coppercraft_kicad::save::save_into(&project, &pro, &imported.read, &out).unwrap();
    let after = std::fs::read_to_string(out.join("Demo.kicad_pcb")).unwrap_or_else(|_| before.clone());
    let again = out.join("again.kicad_pcb");
    std::fs::write(&again, &after).unwrap();
    let reread = import_project(&again).unwrap().project;
    std::fs::remove_dir_all(pcb.parent().unwrap()).ok();
    std::fs::remove_dir_all(&out).ok();
    (before, after, project, reread)
}

/// Both silk layers' shapes, in an order that does not depend on the order of the objects.
fn silk_shapes(project: Project, name: &str) -> Vec<Vec<(i64, i64)>> {
    let dir = temp_dir(name);
    let round = |p: (f64, f64)| ((p.0 * 1000.0).round() as i64, (p.1 * 1000.0).round() as i64);
    let mut out = vec![];
    for (side, plot) in ours(project, &dir).into_iter().enumerate() {
        for shape in plot.areas.into_iter().chain(plot.strokes.into_iter().map(|s| s.to_vec())) {
            let mut points: Vec<_> = shape.into_iter().map(round).collect();
            points.sort_unstable();
            points.dedup();
            points.push((i64::MAX, side as i64));
            out.push(points);
        }
    }
    out.sort();
    std::fs::remove_dir_all(dir).ok();
    out
}

#[test]
fn a_moved_part_takes_its_barcode_and_dimensions_along_in_kicad() {
    type Move = fn(&mut coppercraft_model::geom::BoardPlacement);
    let moves: [(&str, Move); 3] = [
        ("moved", |p| p.at.x += 20_000_000),
        ("turned", |p| p.rotation = 90.0),
        ("flipped", |p| p.mirror = true),
    ];
    for (name, change) in moves {
        let (before, after, project, reread) = saved(&format!("save-{name}"), |p| change(&mut p.boards[0].components[0].placement));
        // The other records are as they were.
        let others = |text: &str| text.lines().filter(|l| l.contains("KEEP") || l.contains("gr_line") || l.contains("gr_rect")).map(str::to_string).collect::<Vec<_>>();
        assert_eq!(others(&before), others(&after), "{name}");
        let (want, got) = (silk_shapes(project, "want"), silk_shapes(reread, "got"));
        assert_eq!(want.len(), got.len(), "{name}");
        let far: Vec<_> = want.iter().filter(|w| !got.iter().any(|g| g.len() == w.len() && g.iter().zip(*w).all(|(a, b)| a.0.abs_diff(b.0) <= 5 && a.1.abs_diff(b.1) <= 5))).collect();
        assert!(far.is_empty(), "{name}: {} of {} shapes are elsewhere in KiCad's file, such as {:?}", far.len(), want.len(), far.first());
        // What KiCad itself writes for the same moves.
        match name {
            "moved" => assert!(after.contains("(at 125 110 30)") && after.contains("(xy 125 120)"), "{after}"),
            "turned" => assert!(after.contains("(at 110 95 120)"), "{after}"),
            _ => assert!(after.contains(r#"(layer "B.SilkS")"#), "{after}"),
        }
    }
}

#[test]
fn a_deleted_board_barcode_leaves_the_kicad_file_and_nothing_else_does() {
    let kept = format!("{U}000000000051");
    let (before, after, _, _) = saved("save-delete", |p| p.boards[0].items.retain(|i| i.origin.as_ref().is_none_or(|o| o.stream != kept)));
    assert!(!after.contains("KEEP"), "{after}");
    let rest: Vec<&str> = before.lines().filter(|l| !l.contains("KEEP")).collect();
    assert_eq!(after.lines().filter(|l| !l.trim().is_empty()).collect::<Vec<_>>(), rest.into_iter().filter(|l| !l.trim().is_empty()).collect::<Vec<_>>());
}
