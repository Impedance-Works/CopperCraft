//! A pour with arc edges reshaped here is so in the Altium file it came from, and the arcs that
//! were not touched are still arcs (#621). A hand-made board, and public ones when
//! `COPPERCRAFT_CORPUS` names their folder.

use coppercraft_altium::pcb::{OutlineVertex, PcbDoc};
use coppercraft_altium_import::import;
use coppercraft_altium_import::writeback::{Report, export_new, render, render_new};
use coppercraft_model::geom::{Point, distance_to_segment, pt};
use coppercraft_model::pcb::{Board, Kind, Layer, Pour, PourConnect, PourSettings, Rule, RuleKind};
use coppercraft_model::Project;
use std::path::PathBuf;

const MM: i64 = 1_000_000;
/// A square of 1000 mil with two rounded corners on the right and the closing vertex, as Altium
/// writes it. The second arc ends a little off the vertex after it.
const CORNERS: [(&str, &str, Option<[&str; 5]>); 7] = [
    ("1000mil", "1000mil", None),
    ("1900mil", "1000mil", Some(["1900mil", "1100mil", " 2.70000000000000E+0002", " 3.60000000000000E+0002", "100mil"])),
    ("2000mil", "1100mil", None),
    ("2000mil", "1900mil", Some(["1900mil", "1900mil", " 0.00000000000000E+0000", " 9.00000000000000E+0001", "100mil"])),
    ("1900mil", "2000.002mil", None),
    ("1000mil", "2000mil", None),
    ("1000mil", "1000mil", None),
];

/// The board with that pour, as read from the Altium file at the path.
fn board(name: &str) -> (Project, PathBuf, tempfile::TempDir) {
    let dir = tempfile::Builder::new().prefix(name).tempdir().unwrap();
    let mut b = Board { name: "B".into(), file: "B.PcbDoc".into(), ..Default::default() };
    let outline = vec![pt(0, 0), pt(MM, 0), pt(MM, MM)];
    let new = Pour { name: "GND".into(), layer: Layer::Copper(0), outline, net: None, order: 0, remove_islands: true, settings: Default::default(), fill: Default::default(), poured: 0 };
    b.items.push(coppercraft_model::pcb::Item { id: coppercraft_model::Id(9000), origin: None, net: None, kind: Kind::Pour(new) }.into());
    let mut p = Project::new("P");
    p.boards.push(b.into());
    export_new(&p, dir.path()).unwrap();
    let src = dir.path().join("B.PcbDoc");
    let mut d = PcbDoc::read(&src).unwrap();
    let rec = &mut d.polygons_mut()[0];
    for (k, (x, y, arc)) in CORNERS.into_iter().enumerate() {
        let [cx, cy, sa, ea, r] = arc.unwrap_or(["0mil", "0mil", " 0.00000000000000E+0000", " 0.00000000000000E+0000", "0mil"]);
        let kind = if arc.is_some() { "1" } else { "0" };
        for (key, v) in [("KIND", kind), ("VX", x), ("VY", y), ("CX", cx), ("CY", cy), ("SA", sa), ("EA", ea), ("R", r)] {
            rec.set(&format!("{key}{k}"), v);
        }
    }
    d.to_compound().write(&src).unwrap();
    (import(&src).unwrap().project, src, dir)
}

fn pour(p: &mut Project) -> &mut Pour {
    p.boards[0].items.iter_mut().find_map(|i| if let Kind::Pour(p) = &mut i.kind { Some(p) } else { None }).unwrap()
}

/// The file with `edit` made to its pour, and the pour as it is read back from it.
fn edited(name: &str, edit: impl Fn(&mut Vec<Point>)) -> (Vec<Point>, Vec<OutlineVertex>, Vec<Point>, Report) {
    let (mut p, src, _dir) = board(name);
    edit(&mut pour(&mut p).outline);
    let want = pour(&mut p).outline.clone();
    let (files, r) = render(&p, &src).unwrap();
    let d = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
    d.to_compound().write(&src).unwrap();
    let got = pour(&mut import(&src).unwrap().project).outline.clone();
    assert_eq!(r.changed.get("Polygons6"), Some(&1), "{r:?}");
    assert!(!r.warnings.is_empty() && r.warnings.iter().all(|w| w.contains("repour")), "{:?}", r.warnings);
    (want, d.polygons()[0].outline(), got, r)
}

/// A pour of no net that keeps its copper here keeps it in Altium, and when it is read back. A
/// polygon that Altium drops the dead copper of, or has a smallest island, says so; a design from
/// before those were read is written back with nothing to say of them.
#[test]
fn the_islands_of_a_polygon_are_read_and_written() {
    let (mut p, src, _dir) = board("islands");
    let read = |p: &mut Project| { let q = pour(p); (q.remove_islands, q.settings.remove_dead, q.settings.min_island) };
    assert_eq!(read(&mut p), (false, false, None), "drawn here, with its copper kept");

    let mut d = PcbDoc::read(&src).unwrap();
    for (k, v) in [("REMOVEDEAD", "TRUE"), ("REMOVEISLANDSBYAREA", "TRUE"), ("AREATHRESHOLD", "250000000000.000000")] {
        d.polygons_mut()[0].set(k, v);
    }
    d.to_compound().write(&src).unwrap();
    let mut p = import(&src).unwrap().project;
    assert_eq!(read(&mut p), (true, true, Some(1_612_900_000_000)));
    let (files, now) = render(&p, &src).unwrap();
    assert!(files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1 == std::fs::read(&src).unwrap(), "an unchanged board is written byte for byte");
    let mut old = p.clone();
    old.boards[0].imported = coppercraft_altium_import::ISLANDS_REV - 1;
    pour(&mut old).settings = PourSettings { min_width: pour(&mut p).settings.min_width, ..Default::default() };
    let (_, then) = render(&old, &src).unwrap();
    assert_eq!(then.warnings, now.warnings);
    assert!(!now.warnings.iter().any(|w| w.contains("GND")), "{:?}", now.warnings);

    // Turning island removal off is written; a change to the per-pour settings is refused.
    let mut edited = p.clone();
    pour(&mut edited).remove_islands = false;
    let (files, _) = render(&edited, &src).unwrap();
    let written = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
    assert_eq!(written.polygons()[0].get_bool("REMOVEDEAD"), Some(false));
    pour(&mut edited).settings.clearance = Some(MM);
    let (_, r) = render(&edited, &src).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("pour settings") && w.contains("not written back")), "{:?}", r.warnings);
    // A new file has no place for them and names the pour they are on.
    let (_, new) = render_new(&edited).unwrap();
    assert!(new.warnings.iter().any(|w| w.contains("GND") && w.contains("settings of their own")), "{:?}", new.warnings);
}

/// A pour of no net that had no REMOVEDEAD in the file keeps its copper when written back: it does
/// not gain Altium's dead copper removal because CopperCraft's default flag for islands is set.
#[test]
fn a_no_net_pour_written_back_does_not_remove_dead_copper() {
    let (_, src, _dir) = board("no-net-dead");
    let mut d = PcbDoc::read(&src).unwrap();
    d.polygons_mut()[0].remove("REMOVEDEAD");
    d.to_compound().write(&src).unwrap();
    let mut p = import(&src).unwrap().project;
    let q = pour(&mut p);
    assert_eq!((q.remove_islands, q.settings.remove_dead), (true, false), "no dead copper for a pour of no net");
    pour(&mut p).name = "GND2".into();
    let (files, _) = render(&p, &src).unwrap();
    let d = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
    assert_eq!(d.polygons()[0].get_bool("REMOVEDEAD"), Some(false), "Altium keeps its copper");
}

/// A new pour keeps its smallest island in a new Altium file, and that file says nothing about it
/// being left out.
#[test]
fn a_new_pours_smallest_island_is_written_and_read_back() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = Board { name: "B".into(), file: "B.PcbDoc".into(), ..Default::default() };
    let outline = vec![pt(0, 0), pt(MM, 0), pt(MM, MM)];
    let new = Pour { name: "GND".into(), layer: Layer::Copper(0), outline, net: None, order: 0, remove_islands: true, settings: PourSettings { min_island: Some(5_000_000_000_000), ..Default::default() }, fill: Default::default(), poured: 0 };
    b.items.push(coppercraft_model::pcb::Item { id: coppercraft_model::Id(9000), origin: None, net: None, kind: Kind::Pour(new) }.into());
    let mut p = Project::new("P");
    p.boards.push(b.into());
    let r = export_new(&p, dir.path()).unwrap();
    let mut back = import(&dir.path().join("B.PcbDoc")).unwrap().project;
    assert_eq!(pour(&mut back).settings.min_island, Some(5_000_000_000_000));
    assert!(PcbDoc::read(&dir.path().join("B.PcbDoc")).unwrap().polygons()[0].contains("ISLANDAREATHRESHOLD"), "older Altium reads this key");
    assert!(!r.warnings.iter().any(|w| w.contains("settings of their own")), "{:?}", r.warnings);
}

/// An older Altium's `ISLANDAREATHRESHOLD` is read, and editing it updates both of its spellings.
#[test]
fn an_old_polygons_smallest_island_is_read_and_written() {
    let (_, src, _dir) = board("island-old");
    let mut d = PcbDoc::read(&src).unwrap();
    d.polygons_mut()[0].remove("AREATHRESHOLD");
    d.polygons_mut()[0].set("ISLANDAREATHRESHOLD", "2500000000");
    d.to_compound().write(&src).unwrap();
    let mut p = import(&src).unwrap().project;
    assert_eq!(pour(&mut p).settings.min_island, Some(1_612_900_000_000));
    pour(&mut p).settings.min_island = Some(6_451_600_000_000);
    let (files, r) = render(&p, &src).unwrap();
    let d = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
    assert_eq!(d.polygons()[0].get("AREATHRESHOLD").as_deref(), Some("1000000000000.000000"));
    assert_eq!(d.polygons()[0].get("ISLANDAREATHRESHOLD").as_deref(), Some("10000000000"));
    assert_eq!(r.changed.get("Polygons6"), Some(&1), "{r:?}");
    _ = std::fs::remove_dir_all(src.parent().unwrap());
}

/// An edited smallest island is written back, both set and cleared to keep every piece.
#[test]
fn an_edited_pours_smallest_island_is_written_and_read_back() {
    let (mut p, src, _dir) = board("island-edit");
    assert_eq!(pour(&mut p).settings.min_island, None);
    pour(&mut p).settings.min_island = Some(6_000_000_000_000);
    let (files, r) = render(&p, &src).unwrap();
    let d = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
    d.to_compound().write(&src).unwrap();
    let mut back = import(&src).unwrap().project;
    assert_eq!(pour(&mut back).settings.min_island, Some(6_000_000_000_000));
    assert_eq!(r.changed.get("Polygons6"), Some(&1), "{r:?}");
    assert!(!r.warnings.iter().any(|w| w.contains("pour settings")), "{:?}", r.warnings);

    pour(&mut back).settings.min_island = None;
    let (files, _) = render(&back, &src).unwrap();
    let d = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
    d.to_compound().write(&src).unwrap();
    let mut back = import(&src).unwrap().project;
    assert_eq!(pour(&mut back).settings.min_island, None);
}

/// How far a point of `a` is from the outline `b`, at most, in nm.
fn off(a: &[Point], b: &[Point]) -> f64 {
    a.iter().map(|&p| b.iter().zip(b.iter().cycle().skip(1)).map(|(&u, &v)| distance_to_segment(p, u, v)).fold(f64::MAX, f64::min)).fold(0.0, f64::max)
}

fn same(a: &[Point], b: &[Point]) {
    assert!(off(a, b) < 60.0 && off(b, a) < 60.0, "{} and {} nm off", off(a, b), off(b, a));
}

fn arcs(v: &[OutlineVertex]) -> Vec<(i32, i32, i32)> {
    v.iter().filter_map(|v| v.arc.as_ref().map(|a| (a.cx, a.cy, a.radius))).collect()
}

fn index(o: &[Point], at: (i64, i64)) -> usize {
    let at = pt(at.0 * 25_400, at.1 * 25_400);
    (0..o.len()).min_by_key(|&k| o[k].distance(at) as i64).unwrap()
}

const BOTH: [(i32, i32, i32); 2] = [(19_000_000, 11_000_000, 1_000_000), (19_000_000, 19_000_000, 1_000_000)];

#[test]
fn a_corner_moved_added_or_removed_leaves_the_arcs() {
    let (want, v, got, _) = edited("corner", |o| {
        let k = index(o, (1000, 2000));
        o[k] = o[k] + pt(-MM, MM);
    });
    same(&want, &got);
    assert_eq!((arcs(&v), v.len()), (BOTH.to_vec(), 7));
    assert_eq!((v[0].x, v[0].y), (v[6].x, v[6].y));

    let (want, v, got, _) = edited("added", |o| o.insert(1, pt(1500 * 25_400, 900 * 25_400)));
    same(&want, &got);
    assert_eq!((arcs(&v), v.len()), (BOTH.to_vec(), 8));

    let (want, v, got, _) = edited("removed", |o| _ = o.remove(0));
    same(&want, &got);
    assert_eq!((arcs(&v), v.len()), (BOTH.to_vec(), 6));

    // The same outline begun somewhere else, in the middle of an arc.
    let (want, v, got, _) = edited("turned", |o| {
        let k = index(o, (2000, 1100)) - 2;
        o.rotate_left(k);
        let k = index(o, (1000, 2000));
        o[k] = o[k] + pt(-MM, MM);
    });
    same(&want, &got);
    assert_eq!(arcs(&v).len(), 2);
}

#[test]
fn an_arc_moved_with_its_side_is_still_an_arc_and_one_that_was_bent_has_its_new_shape() {
    let right = |o: &mut Vec<Point>| o.iter_mut().filter(|p| p.x > 1899 * 25_400).for_each(|p| p.x += 254_000);
    let (want, v, got, _) = edited("side", right);
    same(&want, &got);
    assert_eq!(arcs(&v), BOTH.map(|(x, y, r)| (x + 100_000, y, r)));

    let (want, v, got, _) = edited("bent", |o| {
        let k = index(o, (2000, 1100)) - 2;
        o[k] = o[k] + pt(200_000, -200_000);
    });
    same(&want, &got);
    assert_eq!(arcs(&v), BOTH[1..]);
}

/// Pours with arcs on real boards: one straight corner moved, and everything else as it was.
#[test]
fn real_pours_keep_their_arcs() {
    let files = coppercraft_altium::corpus_files(&["PcbDoc"]);
    if files.is_empty() {
        coppercraft_skips::skip("real_pours_keep_their_arcs", "COPPERCRAFT_CORPUS");
        return;
    }
    for f in files {
        let d = PcbDoc::read(&f).unwrap();
        let was = import(&f).unwrap().project;
        let (mut n, mut kept, mut all, mut worst) = (0, 0, 0, 0.0f64);
        let mut p = was.clone();
        let mut picked = vec![];
        for i in p.boards[0].items.iter_mut() {
            let Some(k) = i.origin.as_ref().filter(|o| o.stream == "Polygons6").map(|o| o.index as usize) else { continue };
            let Kind::Pour(p) = &mut i.kind else { continue };
            let v = d.polygons()[k].outline();
            // A vertex with a straight edge on both sides.
            let plain = (1..v.len().saturating_sub(1)).find(|&j| v[j].arc.is_none() && v[j - 1].arc.is_none());
            let Some(j) = plain.filter(|_| !arcs(&v).is_empty()) else { continue };
            let at = pt((f64::from(v[j].x) * 2.54).round() as i64, (f64::from(v[j].y) * 2.54).round() as i64);
            let Some(q) = p.outline.iter_mut().find(|q| q.distance(at) < 5.0) else { continue };
            *q = *q + pt(12_700, 25_400);
            picked.push((k, p.outline.clone()));
        }
        if picked.is_empty() {
            continue;
        }
        let (files, r) = render(&p, &f).unwrap();
        assert_eq!(r.changed.get("Polygons6"), Some(&picked.len()));
        let name = f.file_name().unwrap().to_string_lossy();
        let out = PcbDoc::from_bytes(&files.iter().find(|x| x.0.rsplit('/').next() == Some(&*name)).unwrap().1).unwrap();
        let back = coppercraft_altium_import::board(&mut Project::new("back"), &out, &name, &mut vec![]);
        for (k, want) in &picked {
            let got = back.items.iter().find_map(|i| match &i.kind {
                Kind::Pour(p) if i.origin.as_ref().is_some_and(|o| o.stream == "Polygons6" && o.index as usize == *k) => Some(&p.outline),
                _ => None,
            });
            worst = worst.max(off(want, got.unwrap())).max(off(got.unwrap(), want));
            let (a, b) = (arcs(&d.polygons()[*k].outline()), arcs(&out.polygons()[*k].outline()));
            (n, all, kept) = (n + 1, all + a.len(), kept + b.len());
            assert_eq!(a, b, "polygon {k}");
        }
        for (k, rec) in out.polygons().iter().enumerate() {
            assert!(picked.iter().any(|x| x.0 == k) || rec.pairs() == d.polygons()[k].pairs(), "the other pours are untouched");
        }
        println!("reshaped: {n} pours, {kept} of {all} arcs still arcs, at most {worst:.0} nm off");
        assert!(worst < 60.0);
    }
}

/// A new file has no settings of a pour's own, so the export names the pours where that makes a difference: not
/// where the rules, or the values without a rule, give the same.
#[test]
fn a_new_file_names_the_pours_whose_own_settings_it_leaves_out() {
    let named = |name: &str, settings: PourSettings, rules: &[(RuleKind, &str, &str)]| {
        let (mut p, _src, _dir) = board("own-settings");
            pour(&mut p).settings = settings;
        pour(&mut p).name = name.into();
        p.boards[0].rules = rules.iter().map(|(kind, key, value)| {
            let mut r = Rule::new(kind.clone(), "R", 1);
            r.set(key, *value);
            r
        }).collect();
        let (_, r) = render_new(&p).unwrap();
        let said: Vec<String> = r.warnings.into_iter().filter(|w| w.contains("settings of their own")).collect();
        assert!(said.len() < 2, "{said:?}");
        said.into_iter().next()
    };
    let said = |settings, rules: &[_]| named("GND", settings, rules);
    let own = PourSettings::default();
    let gap = [(RuleKind::Clearance, "GAP", "0.3mm")];
    let direct = [(RuleKind::PolygonConnect, "CONNECTSTYLE", "Direct")];
    let base = coppercraft_pour::Settings::default();
    // What changes nothing is not said.
    assert_eq!(said(own, &gap), None);
    assert_eq!(said(PourSettings { clearance: Some(MM * 3 / 10), min_width: Some(base.min_width), edge_clearance: Some(base.edge_clearance), pads: Some(base.pads.to_model()), vias: Some(PourConnect::Direct), ..own }, &gap), None);
    assert_eq!(said(PourSettings { clearance: Some(MM / 5), ..own }, &gap), None, "a smaller one than the rule's does nothing");
    assert_eq!(said(PourSettings { pads: Some(PourConnect::Direct), ..own }, &direct), None);
    assert_eq!(said(PourSettings { min_width: Some(MM / 4), ..own }, &gap), None, "the smallest width is written");
    // What does is named, with its value.
    for (settings, rules, want) in [
        (PourSettings { clearance: Some(MM / 2), ..own }, &gap, "GND (clearance 0.5 mm)"),
        (PourSettings { pads: Some(PourConnect::Direct), ..own }, &gap, "GND (pad connection)"),
        (PourSettings { pads: Some(PourConnect::None), vias: Some(PourConnect::None), ..own }, &direct, "GND (pad connection, via connection)"),
    ] {
        let said = said(settings, rules).unwrap_or_default();
        assert!(said.starts_with("B.PcbDoc: 1 polygon with") && said.contains(want) && said.contains("before you repour"), "{want}: {said}");
    }
    assert_eq!(said(PourSettings { min_island: Some(5_000_000_000_000), ..own }, &gap), None, "the smallest island is written");
    let unnamed = named("", PourSettings { clearance: Some(MM / 2), ..own }, &gap).unwrap();
    assert!(unnamed.contains(": no net on ") && unnamed.contains(" (clearance 0.5 mm)"), "{unnamed}");
}

/// A pour's own smallest width is in a new Altium file and comes back.
#[test]
fn a_pours_smallest_width_comes_back_in_a_new_file() {
    for (name, remove_necks, want) in [("neck", "TRUE", 5 * 25_400), ("kept", "FALSE", 0)] {
        let (_, src, _dir) = board(name);
        let mut d = PcbDoc::read(&src).unwrap();
        d.polygons_mut()[0].set("REMOVENECKS", remove_necks);
        d.polygons_mut()[0].set("NECKWIDTHTHRESHOLD", "5mil");
        d.to_compound().write(&src).unwrap();
        let p = import(&src).unwrap().project;
        let mut have = p.clone();
        assert_eq!(pour(&mut have).settings.min_width, Some(want), "{name}");
        let out = tempfile::Builder::new().prefix(name).tempdir().unwrap();
        export_new(&p, out.path()).unwrap();
        let mut back = import(&out.path().join("B.PcbDoc")).unwrap().project;
        assert_eq!(pour(&mut back).settings.min_width, Some(want), "{name}");
    }
}
