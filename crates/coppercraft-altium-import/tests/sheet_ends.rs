//! Where pins, ports and entries end in a written sheet, added up from the records as Altium does
//! (#1059): on the wire's own number, also on a sheet drawn in millimetres. Hand-made projects,
//! and public ones when `COPPERCRAFT_CORPUS` names their folder.

use coppercraft_altium::ole::Compound;
use coppercraft_altium::sch::{Record, RecordType as T, SchDoc};
use coppercraft_altium_import::import;
use coppercraft_altium_import::writeback::{export, export_new, render_new};
use coppercraft_model::contact::{entry_point, harness_entry_point, port_ends};
use coppercraft_model::geom::{Placement, Point, pt};
use coppercraft_model::sch::{Component, HarnessConnector, HarnessEntry, HarnessType, Item, Kind, Pin, PinType, Port, Sheet, SheetEntry, SheetSymbol, Side};
use coppercraft_model::{Id, Project};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

type At = (i64, i64);
const MM: i64 = 1_000_000;
const SIDES: [Side; 4] = [Side::Left, Side::Right, Side::Top, Side::Bottom];
const TURNS: [(f64, bool); 8] = [(0.0, false), (90.0, false), (180.0, false), (270.0, false), (0.0, true), (90.0, true), (180.0, true), (270.0, true)];

/// The ends of the entries among `recs`, and of the boxes that connect themselves.
fn entry_ends(recs: &[Record], of: T, entry: T, out: &mut Vec<At>) {
    let place = |b: &Record, side: i64, down: i64| {
        let (x, y) = b.location().unwrap();
        let far = (x + b.coord("XSIZE").unwrap(), y - b.coord("YSIZE").unwrap());
        [(x, y - down), (far.0, y - down), (x + down, y), (x + down, far.1)][side as usize]
    };
    for e in recs.iter().filter(|r| r.kind() == Some(entry)) {
        let b = &recs[e.get_i64("OWNERINDEX").unwrap_or(0) as usize];
        let int = |k: &str| e.get_i64(k).unwrap_or(0);
        out.push(place(b, int("SIDE"), int("DISTANCEFROMTOP") * 10_000_000 + int("DISTANCEFROMTOP_FRAC1") * 10));
    }
    for b in recs.iter().filter(|r| r.kind() == Some(of)) {
        out.extend(b.coord("PRIMARYCONNECTIONPOSITION").map(|down| place(b, b.get_i64("HARNESSCONNECTORSIDE").unwrap_or(0), down)));
    }
}

/// Whether `r` is a pin of the unit and display mode its part shows. The file also holds the pins of
/// the others, which Altium neither draws nor connects.
fn shown(d: &SchDoc, r: &Record) -> bool {
    let int = |r: &Record, k: &str| r.get_i64(k).unwrap_or(0);
    let Some(part) = r.owner_index().and_then(|o| d.objects().get(o)) else { return true };
    let unit = int(r, "OWNERPARTID");
    (unit <= 0 || unit == int(part, "CURRENTPARTID").max(1)) && int(r, "OWNERPARTDISPLAYMODE") == int(part, "DISPLAYMODE")
}

/// Where the pins, ports and entries of a sheet file end, and the corners of its lines.
fn ends(d: &SchDoc) -> (Vec<At>, HashSet<At>) {
    ends_of(d, true)
}

/// Those ends, with the pins that no part shows only if `hidden`.
fn ends_of(d: &SchDoc, hidden: bool) -> (Vec<At>, HashSet<At>) {
    let extra = d.additional.as_ref().map_or(&[][..], |a| a.records.get(1..).unwrap_or_default());
    let mut out = vec![];
    for r in d.objects() {
        let Some((x, y)) = r.location() else { continue };
        match r.kind() {
            Some(T::Pin) if hidden || shown(d, r) => {
                let (dx, dy) = [(1, 0), (0, 1), (-1, 0), (0, -1)][(r.get_i64("PINCONGLOMERATE").unwrap_or(0) & 3) as usize];
                let l = r.coord("PINLENGTH").unwrap_or(0);
                out.push((x + dx * l, y + dy * l));
            }
            Some(T::Port) => {
                let w = r.coord("WIDTH").unwrap_or(0);
                out.push((x, y));
                out.push(if (4..=7).contains(&r.get_i64("STYLE").unwrap_or(0)) { (x, y + w) } else { (x + w, y) });
            }
            _ => {}
        }
    }
    entry_ends(d.objects(), T::SheetSymbol, T::SheetEntry, &mut out);
    entry_ends(extra, T::HarnessConnector, T::HarnessEntry, &mut out);
    let lines = d.objects().iter().chain(extra).filter(|r| matches!(r.kind(), Some(T::Wire | T::Bus | T::SignalHarness)));
    (out, lines.flat_map(Record::vertices).collect())
}

/// A straight piece of a wire, bus or signal harness, its corners in order.
type Piece = (At, At);

/// What each end touches on the sheet: pieces of lines, by number, and how many ends are at its
/// place. Also those pieces, and where the ends are.
fn joints(d: &SchDoc, hidden: bool) -> (Vec<(Vec<usize>, usize)>, Vec<Piece>, Vec<At>) {
    let extra = d.additional.as_ref().map_or(&[][..], |a| a.records.get(1..).unwrap_or_default());
    let lines = d.objects().iter().chain(extra).filter(|r| matches!(r.kind(), Some(T::Wire | T::Bus | T::SignalHarness)));
    let pieces: Vec<Piece> = lines.flat_map(|r| r.vertices().windows(2).map(|w| (w[0].min(w[1]), w[0].max(w[1]))).collect::<Vec<_>>()).collect();
    let mut at = ends_of(d, hidden).0;
    at.extend(d.objects().iter().filter(|r| matches!(r.kind(), Some(T::NetLabel | T::PowerPort))).filter_map(Record::location));
    // Exactly on it: at a corner, or between them on one that is level or upright.
    let on = |p: &At, (a, b): &Piece| p == a || p == b || (a.0 == b.0 && p.0 == a.0 && (a.1..=b.1).contains(&p.1)) || (a.1 == b.1 && p.1 == a.1 && (a.0..=b.0).contains(&p.0));
    let mut here = std::collections::HashMap::<At, usize>::new();
    at.iter().for_each(|p| *here.entry(*p).or_default() += 1);
    (at.iter().map(|p| ((0..pieces.len()).filter(|&k| on(p, &pieces[k])).collect(), here[p])).collect(), pieces, at)
}

/// The ends of `new` that touch something else than they did in `old`. A file written new has its
/// objects in another order, so there an end is the nearest one, and a piece is where it is.
fn rejoined(old: &SchDoc, new: &SchDoc, same_order: bool, hidden: bool) -> Vec<String> {
    let ((a, la, pa), (b, lb, pb)) = (joints(old, hidden), joints(new, hidden));
    if hidden && a.len() != b.len() {
        return vec![format!("{} ends, was {}", b.len(), a.len())];
    }
    assert_eq!((a.len(), la.len()), (b.len(), lb.len()));
    let mut out = vec![];
    for (k, p) in pb.iter().enumerate() {
        let far = |q: &At| (q.0 - p.0).abs() + (q.1 - p.1).abs();
        let i = if same_order { k } else { (0..pa.len()).min_by_key(|&i| far(&pa[i])).unwrap() };
        let same = if same_order {
            a[i] == b[k]
        } else {
            let places = |x: &[usize], l: &[Piece]| x.iter().map(|&n| l[n]).collect::<HashSet<_>>();
            far(&pa[i]) < 100 && a[i].1 == b[k].1 && places(&a[i].0, &la) == places(&b[k].0, &lb)
        };
        if !same {
            out.push(format!("end {k}, {} mil/100000 from where it was: on {} lines and {} ends at its place, was {} and {}", far(&pa[i]), b[k].0.len(), b[k].1, a[i].0.len(), a[i].1));
        }
    }
    out
}

/// How many ends there are, and how many of them on the corner of a line.
fn count(d: &SchDoc) -> (usize, usize) {
    let (ends, lines) = ends(d);
    (ends.len(), ends.iter().filter(|p| lines.contains(p)).count())
}

/// Every end is where a line ends.
fn check(d: &SchDoc, what: &str) {
    let (ends, lines) = ends(d);
    assert!(ends.len() > 30, "{what}: only {} ends", ends.len());
    let off: Vec<_> = ends.iter().filter(|p| !lines.contains(p)).map(|p| (p, lines.iter().min_by_key(|q| (q.0 - p.0).abs() + (q.1 - p.1).abs()))).collect();
    assert!(off.is_empty(), "{what}: ends off their wire, and the nearest corner: {off:?}");
}

/// Where the things of a sheet connect, in the order of its items.
fn model_ends(s: &Sheet) -> Vec<Point> {
    let of = |i: &Item| match &i.kind {
        Kind::Component(c) => c.symbol.pins.iter().map(|p| c.placement.apply(p.hot())).collect(),
        Kind::Port(p) => port_ends(p).to_vec(),
        Kind::SheetSymbol(b) => b.entries.iter().map(|e| entry_point(b, e)).collect(),
        Kind::HarnessConnector(c) => c.entries.iter().map(|e| harness_entry_point(c, e)).collect(),
        _ => vec![],
    };
    s.items.iter().flat_map(|i| of(i)).collect()
}

fn put(s: &mut Sheet, kind: Kind) {
    let id = Id(s.id.0 * 1000 + s.items.len() as u64);
    s.items.push(Item { id, origin: None, style: Default::default(), kind }.into());
}

fn part(k: usize, at: Point, (rotation, mirror): (f64, bool)) -> Component {
    let pin = |n: i64| Pin { number: n.to_string(), name: format!("P{n}"), at: pt(n * 1_100_000, n * MM), length: 2_500_000 + n * 100_000, angle: n as f64 * 90.0, electrical: PinType::Passive, hidden: false, hide_number: false, hide_name: false, part: 0, number_size: 0, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None };
    let mut c = Component { designator: format!("U{}", k + 1), part: 1, part_count: 1, placement: Placement { at, rotation, mirror }, symbol: Default::default(), lib_ref: "Chip".into(), description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default() };
    c.symbol.pins = (0..4).map(pin).collect();
    c
}

/// A sheet drawn in millimetres, with parts in every turn, ports, a sheet symbol and a harness
/// connector to each side, and a wire from each of their ends.
fn drawn() -> Project {
    let mut s = Sheet { id: Id(1), name: "Top".into(), file: "Top.SchDoc".into(), size: pt(420 * MM, 297 * MM), ..Default::default() };
    for (k, turn) in TURNS.into_iter().enumerate() {
        put(&mut s, Kind::Component(part(k, pt(20 * MM + k as i64 * 21_300_000, 31 * MM + k as i64 * 700_000), turn)));
    }
    for k in 0..6 {
        put(&mut s, Kind::Port(Port { name: format!("N{k}"), at: pt(23 * MM + k * 17 * MM, 101_300_000 + k * MM), width: 7_300_000 + k * 100_000, height: 2 * MM, vertical: k % 2 == 1, ..Default::default() }));
    }
    let entries = (0..12).map(|k| SheetEntry { name: format!("E{k}"), side: SIDES[k % 4], offset: MM + k as i64 * 1_700_000, ..Default::default() }).collect();
    put(&mut s, Kind::SheetSymbol(SheetSymbol { name: "C".into(), file: "Child.SchDoc".into(), at: pt(31 * MM, 201_700_000), size: pt(33_100_000, 27_700_000), entries, ..Default::default() }));
    for (k, side) in SIDES.into_iter().enumerate() {
        let entries = ["SCK", "MOSI"].into_iter().zip([1_300_000, 3_900_000]).map(|(n, offset)| HarnessEntry { name: n.into(), offset }).collect();
        put(&mut s, Kind::HarnessConnector(HarnessConnector { at: pt(121 * MM + k as i64 * 23 * MM, 171_900_000), size: pt(11_300_000, 9_100_000), type_name: "SPI".into(), side, entries, exit: Some(2_900_000) }));
    }
    let mut from = model_ends(&s);
    from.extend(s.items.iter().filter_map(|i| if let Kind::HarnessConnector(c) = &i.kind { Some(c) } else { None }).map(|c| {
        let (x, y, e) = (c.at.x, c.at.y, 2_900_000);
        [pt(x, y - e), pt(x + c.size.x, y - e), pt(x + e, y), pt(x + e, y - c.size.y)][SIDES.iter().position(|s| *s == c.side).unwrap()]
    }));
    for p in from {
        put(&mut s, Kind::Wire { points: vec![p, p + pt(1_900_000, 1_100_000)], style: Default::default() });
    }
    let mut p = Project::new("mm");
    p.harness_types.push(HarnessType { name: "SPI".into(), signals: ["MOSI", "SCK"].map(String::from).to_vec() });
    let child = Sheet { id: Id(2), name: "Child".into(), file: "Child.SchDoc".into(), ..Default::default() };
    p.sheets = vec![s.into(), child.into()];
    p
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cc-sheet-ends-{}-{name}", std::process::id()));
    _ = std::fs::remove_dir_all(&dir);
    dir
}

/// Everything that connects, or carries a connection, moved by `d`.
fn move_all(s: &mut Sheet, d: Point) {
    for i in &mut s.items {
        match &mut i.kind {
            Kind::Component(c) => c.placement.at = c.placement.at + d,
            Kind::Port(p) => p.at = p.at + d,
            Kind::SheetSymbol(b) => b.at = b.at + d,
            Kind::Wire { points, .. } | Kind::Bus { points, .. } => points.iter_mut().for_each(|p| *p = *p + d),
            Kind::NetLabel(l) => l.at = l.at + d,
            Kind::PowerPort(p) => p.at = p.at + d,
            Kind::Junction { at } => *at = *at + d,
            _ => {}
        }
    }
}

#[test]
fn ends_on_a_new_sheet_drawn_in_mm_are_where_their_wires_are() {
    let (files, _) = render_new(&drawn()).unwrap();
    let top = &files.iter().find(|f| f.0 == "Top.SchDoc").unwrap().1;
    check(&SchDoc::from_compound(Compound::from_bytes(top).unwrap()).unwrap(), "new");
}

/// `drawn` as an Altium project in `dir`, without what an export over its files cannot change.
fn altium(dir: &Path) -> (Project, PathBuf) {
    let mut p = drawn();
    let s = &mut p.sheets[0];
    let boxes = s.items.iter().position(|i| matches!(i.kind, Kind::HarnessConnector(_))).unwrap();
    s.items.retain(|i| !matches!(i.kind, Kind::HarnessConnector(_) | Kind::Wire { .. }));
    assert_eq!(s.items.len(), boxes);
    for e in model_ends(s) {
        put(s, Kind::Wire { points: vec![e, e + pt(1_900_000, 1_100_000)], style: Default::default() });
    }
    export_new(&p, dir).unwrap();
    let src = dir.join("mm.PrjPcb");
    (import(&src).unwrap().project, src)
}

#[test]
fn ends_moved_over_the_originals_stay_on_their_wires() {
    let dir = folder("move");
    let (was, src) = altium(&dir.join("in"));
    check(&SchDoc::read(&dir.join("in/Top.SchDoc")).unwrap(), "before");
    for (k, d) in [pt(MM, 0), pt(-3 * MM, 7 * MM), pt(100_000, -300_000), pt(1, 2), pt(2_540_000, -1_270_000)].into_iter().enumerate() {
        let mut p = was.clone();
        move_all(&mut p.sheets[0], d);
        let to = dir.join(format!("out{k}"));
        let r = export(&p, &src, &to).unwrap();
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        check(&SchDoc::read(&to.join("Top.SchDoc")).unwrap(), &format!("moved by {d:?}"));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// Things that meet with no corner of a wire where they do: a pin on another part's pin, on a port,
/// and on the side of a level and of an upright wire. Moved together, they still meet.
#[test]
fn ends_that_meet_without_a_corner_still_meet_when_moved() {
    let dir = folder("meet");
    let mut p = Project::new("mm");
    let mut s = Sheet { id: Id(1), name: "Top".into(), file: "Top.SchDoc".into(), size: pt(420 * MM, 297 * MM), ..Default::default() };
    for k in 0..24 {
        let at = pt(20 * MM + (k % 6) * 31_300_000, 31 * MM + (k / 6) * 41_700_000 + k * 100_000);
        let one = part(2 * k as usize, at, TURNS[k as usize % 8]);
        let hot: Vec<Point> = one.symbol.pins.iter().map(|p| one.placement.apply(p.hot())).collect();
        let mut two = part(2 * k as usize + 1, pt(0, 0), TURNS[(k as usize + 3) % 8]);
        two.placement.at = hot[0] - two.placement.apply(two.symbol.pins[k as usize % 4].hot());
        put(&mut s, Kind::Component(one));
        put(&mut s, Kind::Component(two));
        put(&mut s, Kind::Port(Port { name: format!("N{k}"), at: hot[1] - pt(7_300_000, 0), width: 7_300_000, height: 2 * MM, ..Default::default() }));
        for (h, d) in [(hot[2], pt(1_300_000, 0)), (hot[3], pt(0, 1_700_000))] {
            put(&mut s, Kind::Wire { points: vec![h - d, h + d], style: Default::default() });
        }
    }
    p.sheets = vec![s.into()];
    export_new(&p, &dir.join("in")).unwrap();
    let src = dir.join("in/mm.PrjPcb");
    let old = SchDoc::read(&dir.join("in/Top.SchDoc")).unwrap();
    let meet = |d: &SchDoc| joints(d, false).0.iter().filter(|j| !j.0.is_empty() || j.1 > 1).count();
    assert!(meet(&old) >= 24 * 6, "only {} ends meet something", meet(&old));
    let was = import(&src).unwrap().project;
    let mut bad = vec![];
    for (k, d) in [pt(MM, 0), pt(-3 * MM, 7 * MM), pt(100_000, -300_000), pt(1, 2), pt(1_270_001, 3)].into_iter().enumerate() {
        let mut p = was.clone();
        move_all(&mut p.sheets[0], d);
        let to = dir.join(format!("out{k}"));
        export(&p, &src, &to).unwrap();
        let off = rejoined(&old, &SchDoc::read(&to.join("Top.SchDoc")).unwrap(), true, true);
        // And the same sheet written new.
        let (files, _) = render_new(&p).unwrap();
        let new = SchDoc::from_compound(Compound::from_bytes(&files.iter().find(|f| f.0 == "Top.SchDoc").unwrap().1).unwrap()).unwrap();
        println!("moved by {d:?}: {} ends meet something else, {} of {} meet something when written new", off.len(), meet(&new), meet(&old));
        if !off.is_empty() || meet(&new) != meet(&old) {
            bad.push((d, off.len(), meet(&new), off.first().cloned()));
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

/// Each wire that began on one of `from` begins on its fellow in `to`.
fn rewire(s: &mut Sheet, from: &[Point], to: &[Point]) {
    for i in &mut s.items {
        if let Kind::Wire { points, .. } = &mut i.kind {
            let k = from.iter().position(|p| p.distance(points[0]) < 3.0).unwrap();
            points[0] = to[k];
        }
    }
}

#[test]
fn parts_turned_mirrored_and_added_end_where_their_wires_are() {
    let dir = folder("turn");
    let (was, src) = altium(&dir.join("in"));
    for (k, turn) in TURNS.into_iter().enumerate() {
        let mut p = was.clone();
        let s = &mut p.sheets[0];
        let from = model_ends(s);
        for i in &mut s.items {
            if let Kind::Component(c) = &mut i.kind {
                (c.placement.rotation, c.placement.mirror) = turn;
                c.placement.at = c.placement.at + pt(300_000, 700_000);
            }
        }
        let to = model_ends(s);
        rewire(s, &from, &to);
        // And another part like them, a port and a sheet symbol grown by a little.
        let Some(Kind::Component(mut c)) = s.items.iter().map(|i| i.kind.clone()).find(|k| matches!(k, Kind::Component(_))) else { unreachable!() };
        c.designator = "U99".into();
        c.unique_id.clear();
        c.placement.at = pt(211_300_000, 77_700_000);
        let ends: Vec<Point> = c.symbol.pins.iter().map(|p| c.placement.apply(p.hot())).collect();
        put(s, Kind::Component(c));
        let port = Port { name: "NEW".into(), at: pt(211_300_000, 87_700_000), width: 7_700_000, height: 2 * MM, ..Default::default() };
        let ends = ends.into_iter().chain(port_ends(&port));
        for e in ends.collect::<Vec<_>>() {
            put(s, Kind::Wire { points: vec![e, e + pt(1_900_000, 1_100_000)], style: Default::default() });
        }
        put(s, Kind::Port(port));
        let from = model_ends(s);
        for i in &mut s.items {
            if let Kind::SheetSymbol(b) = &mut i.kind {
                b.size = b.size + pt(1_300_000, 1_100_000);
                b.entries[0].offset += 100_000;
            }
        }
        let to = model_ends(s);
        rewire(s, &from, &to);
        for (n, i) in s.items.iter_mut().enumerate().filter(|(_, i)| i.origin.is_none()) {
            i.id = Id(900_000 + n as u64);
        }
        let to = dir.join(format!("out{k}"));
        let r = export(&p, &src, &to).unwrap();
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        check(&SchDoc::read(&to.join("Top.SchDoc")).unwrap(), &format!("turned {turn:?}"));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// The projects of the corpus: in its folder, and in those directly in it, as public designs have
/// files of one name.
fn projects() -> Vec<PathBuf> {
    let mut all = coppercraft_altium::corpus_files(&["PrjPcb"]);
    for d in coppercraft_altium::corpus_dir().iter().flat_map(std::fs::read_dir).flatten().flatten().filter(|d| d.path().is_dir()) {
        let files = std::fs::read_dir(d.path()).into_iter().flatten().flatten().map(|f| f.path());
        all.extend(files.filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("PrjPcb"))));
    }
    all.sort();
    all
}

/// The sheets of a real project: written new, everything ends on the step it ends on in Altium's
/// own file; moved by a millimetre, as many ends are on their wires.
#[test]
fn real_sheets_keep_every_end_on_its_step() {
    let mut found = vec![];
    let files = projects();
    if files.is_empty() {
        coppercraft_skips::skip("real_sheets_keep_every_end_on_its_step", "COPPERCRAFT_CORPUS");
        return;
    }
    for (n, f) in files.into_iter().enumerate() {
        let was = import(&f).unwrap().project;
        let (files, _) = render_new(&was).unwrap();
        let mut moved = was.clone();
        moved.sheets.iter_mut().for_each(|s| move_all(s, pt(MM, 3 * MM)));
        let to = folder(&format!("corpus{n}"));
        let written = export(&moved, &f, &to).unwrap().files;
        let (mut all, mut on, mut on_moved, mut off, mut off_lines, mut lost) = (0, 0, 0, 0, 0, (0, 0));
        for (k, s) in was.sheets.iter().enumerate() {
            let name = |p: &str| p.rsplit(['/', '\\']).next().unwrap_or(p).to_ascii_lowercase();
            // With its folder, which the sheet's own name does not hold.
            let path = written.iter().find(|x| name(x) == name(&s.file)).unwrap().replace('\\', "/");
            let old = SchDoc::read(&f.parent().unwrap().join(&path)).unwrap();
            let new = files.iter().find(|x| name(&x.0) == name(&s.file)).unwrap();
            let new = SchDoc::from_compound(Compound::from_bytes(&new.1).unwrap()).unwrap();
            let ((a, la), (b, lb)) = (ends_of(&old, false), ends_of(&new, false));
            let a: HashSet<At> = a.into_iter().collect();
            off += b.iter().filter(|p| !a.contains(p)).count();
            off_lines += lb.difference(&la).count();
            all += b.len();
            // Harness objects are not moved here, as an export over the originals does not write
            // them, so what else is on the sheet is compared without them.
            let [bare, moved] = [f.parent().unwrap().join(&path), to.join(&path)].map(|p| {
                let mut d = SchDoc::read(&p).unwrap();
                d.additional = None;
                d
            });
            let (x, y) = (rejoined(&old, &new, false, false), rejoined(&bare, &moved, true, false));
            let with_hidden = (rejoined(&old, &new, false, true).len(), rejoined(&bare, &moved, true, true).len());
            let touching = joints(&old, false).0.iter().filter(|j| !j.0.is_empty() || j.1 > 1).count();
            println!("joints: project {n}, sheet {k}: {touching} touch something; other than in the original: {} new, {} moved; with the pins no part shows {with_hidden:?}", x.len(), y.len());
            (lost.0, lost.1) = (lost.0 + x.len(), lost.1 + y.len());
            x.iter().take(4).chain(y.iter().take(4)).for_each(|l| println!("joint:   {l}"));
            on += count(&bare).1;
            on_moved += count(&moved).1;
        }
        std::fs::remove_dir_all(to).unwrap();
        println!("ends: {all}, on a corner in the original {on}, moved {on_moved}; new and off their step: {off} ends, {off_lines} corners");
        found.push(((off, off_lines), lost, on_moved == on));
    }
    assert!(found.iter().all(|f| *f == ((0, 0), (0, 0), true)), "{found:?}");
}
