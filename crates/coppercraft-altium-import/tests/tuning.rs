//! Length tuning patterns of an Altium board: read with the copper left alone, and gone from the
//! file when they were changed here. Hand-made files only, and the public OAK-D board when it is
//! in the bench cache.

use coppercraft_altium::ole::Compound;
use coppercraft_altium::pcb::{Data, PcbDoc, Primitive, PropRecord, Record, UnionNames, build};
use coppercraft_altium_import::writeback::{Report, render};
use coppercraft_altium_import::{TUNING_REV, import};
use coppercraft_model::geom::pt;
use coppercraft_model::pcb::{Board, Item, Kind, Layer, Net, NetId};
use coppercraft_model::tuning::{TargetFrom, TuningCorners, TuningSize, TuningStyle};
use coppercraft_model::{Id, Project};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

const MIL: i32 = 10_000;
/// The union index of the pattern on SIG, and of the one on the pair.
const SIG: u32 = 7;
const PAIR: u32 = 9;

#[allow(dead_code)]
struct Files(PathBuf, tempfile::TempDir);

/// A fresh scratch folder.
fn scratch(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(name).tempdir().unwrap()
}

/// A run of 60 mil along y with one round bump of 5 mil, on `net`: its tracks and arc, and what the
/// record says of it. The dot in the keys is there in some versions of Altium and not in others.
fn lane(doc: &mut PcbDoc, net: u16, union: u32, y: i32, (line, list): (&str, &str), dot: &str) -> Vec<(String, String)> {
    let mil = |v: i32| format!("{v}mil");
    let mut out: Vec<(String, String)> = vec![];
    let mut say = |k: String, v: String| out.push((k, v));
    let straight = [("X1", 0), ("Y1", y), ("X2", 60), ("Y2", y), ("WIDTH", 4)];
    straight.iter().for_each(|(k, v)| say(format!("{line}0.{k}"), mil(*v)));
    for (n, (a, b)) in [(0, (0, 20)), (2, (30, 60))] {
        let mut t = build::track();
        t.set_layer_id(1);
        t.set_net(Some(net));
        t.set_x1(a * MIL);
        t.set_x2(b * MIL);
        t.set_y1(y * MIL);
        t.set_y2(y * MIL);
        t.set_width(4 * MIL);
        assert!(t.set_union_index(union));
        doc.tracks_mut().push(t);
        [("X1", a), ("Y1", y), ("X2", b), ("Y2", y), ("WIDTH", 4)].iter().for_each(|(k, v)| say(format!("{list}{n}{dot}{k}"), mil(*v)));
    }
    let mut arc = build::arc();
    arc.set_layer_id(1);
    arc.set_net(Some(net));
    arc.set_cx(25 * MIL);
    arc.set_cy(y * MIL);
    arc.set_radius(5 * MIL);
    arc.set_start_angle(0.0);
    arc.set_end_angle(180.0);
    arc.set_width(4 * MIL);
    assert!(arc.set_union_index(union));
    doc.arcs_mut().push(arc);
    [("X", 25), ("Y", y), ("R", 5), ("WIDTH", 4)].iter().for_each(|(k, v)| say(format!("{list}1{dot}{k}"), mil(*v)));
    say(format!("{list}1{dot}A1"), "0.000".into());
    say(format!("{list}1{dot}A2"), "180.000".into());
    out
}

/// A free track and arc as Altium writes copper outside any union: raw union `union`.
fn free_copper(doc: &mut PcbDoc, net: u16, y: i32, union: u32) {
    let mut t = build::track();
    t.set_layer_id(1);
    t.set_net(Some(net));
    t.set_x1(0);
    t.set_x2(10 * MIL);
    t.set_y1(y * MIL);
    t.set_y2(y * MIL);
    t.set_width(4 * MIL);
    assert!(t.set_union_index(union));
    doc.tracks_mut().push(t);
    let mut arc = build::arc();
    arc.set_layer_id(1);
    arc.set_net(Some(net));
    arc.set_cx(20 * MIL);
    arc.set_cy(y * MIL);
    arc.set_radius(5 * MIL);
    arc.set_start_angle(0.0);
    arc.set_end_angle(180.0);
    arc.set_width(4 * MIL);
    assert!(arc.set_union_index(union));
    doc.arcs_mut().push(arc);
}

fn record(union: u32, kind: &str, net: &str, lanes: Vec<(String, String)>) -> PropRecord {
    let own = [
        ("UNIONINDEX", union.to_string()), ("UNIONTYPE", kind.into()), ("GAP", "8mil".into()), ("STYLE", "2".into()), ("AMPLITUDE", "5mil".into()), ("TOLERANCE", "500mil".into()),
        ("TARGETLENGTHMODE", "2".into()), ("AMPLITUDEINCREMENT", "1mil".into()), ("GAPINCREMENT", "2mil".into()), ("CLIPTOTARGETLENGTH", "TRUE".into()), ("MITTERRADIUSRATIO", "0.400000".into()),
        ("TARGETLENGTH", "700000".into()), ("MODE", "0".into()), ("SINGLESIDE", "TRUE".into()), ("NETNAME", net.into()), ("TUNEDOBJECT", net.into()),
    ];
    let all: Vec<(&str, String)> = own.into_iter().chain(lanes.iter().map(|(k, v)| (k.as_str(), v.clone()))).collect();
    PropRecord::from_pairs(&all)
}

/// Patterns on SIG and on the pair P and N, and what `change` does to the file after.
fn board(name: &str, change: impl FnOnce(&mut PcbDoc)) -> Files {
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NAME", "Top Layer")]));
    for net in ["SIG", "P", "N"] {
        doc.nets_mut().push(PropRecord::from_pairs(&[("NAME", net)]));
    }
    let one = lane(&mut doc, 0, SIG, 0, ("LINE", "ACCLIST"), "");
    let mut two = lane(&mut doc, 1, PAIR, 100, ("LINE", "ACCLIST"), ".");
    two.extend(lane(&mut doc, 2, PAIR, 90, ("LINEOTHER", "ACCLISTOTHER"), "."));
    let records = [record(SIG, "4", "SIG", one), PropRecord::from_pairs(&[("UNIONINDEX", "8"), ("UNIONTYPE", "2")]), record(PAIR, "8", "P", two)];
    doc.smart_unions_mut().extend(records);
    let names = vec![(8, "Module".to_string()), (SIG, "Interactive Length Tunings 1".into()), (PAIR, "Interactive Diffpair Length Tunings 1".into())];
    doc.streams.insert("UnionNames".into(), Data::UnionNames(UnionNames(vec![])));
    *doc.union_names_mut().unwrap() = names;
    change(&mut doc);
    // Streams put in by hand are written only once the document has read them.
    let mut c = doc.to_compound();
    if !c.streams.iter().any(|s| s.path == "/UnionNames/Data") {
        c.storages.push("/UnionNames".into());
        c.streams.push(coppercraft_altium::ole::Stream { path: "/UnionNames/Data".into(), data: UnionNames(doc.union_names().to_vec()).encode() });
    }
    let dir = scratch(name);
    let src = dir.path().join("Board.PcbDoc");
    c.write(&src).unwrap();
    Files(src, dir)
}

fn read(f: &Files) -> (Project, Vec<String>) {
    let got = import(&f.0).unwrap();
    (got.project, got.warnings.into_iter().filter(|w| w.contains("length tuning")).collect())
}

fn write(p: &Project, f: &Files) -> (PcbDoc, Report) {
    let (files, report) = render(p, &f.0).unwrap();
    (PcbDoc::from_bytes(&files[0].1).unwrap(), report)
}

/// The union indexes of the records and of the names, and how many tracks and arcs are in each of
/// the two patterns.
fn left(d: &PcbDoc) -> (Vec<String>, Vec<u32>, [usize; 2]) {
    let of = |u: u32| d.tracks().iter().filter(|t| t.union_index() == u).count() + d.arcs().iter().filter(|t| t.union_index() == u).count();
    (d.smart_unions().iter().filter_map(|r| r.get("UNIONINDEX")).collect(), d.union_names().iter().map(|n| n.0).collect(), [of(SIG), of(PAIR)])
}

fn s<const N: usize>(names: [&str; N]) -> Vec<String> {
    names.map(String::from).to_vec()
}

fn copper(b: &Board) -> Vec<(Option<NetId>, Kind)> {
    b.items.iter().map(|i| (i.net, i.kind.clone())).collect()
}

fn shaped(b: &Board) -> Vec<(Option<String>, String)> {
    let mut out: Vec<_> = b.items.iter().map(|i| (i.net.and_then(|n| b.net_name(n)).map(str::to_owned), serde_json::to_string(&i.kind).unwrap())).collect();
    out.sort();
    out
}

/// Whether two item shapes are the same to Altium's stored unit.
fn same_shape(a: &Kind, b: &Kind) -> bool {
    let near = |x: i64, y: i64| (x - y).abs() <= 3;
    let at = |p: coppercraft_model::geom::Point, q: coppercraft_model::geom::Point| near(p.x, q.x) && near(p.y, q.y);
    let angle = |x: f64, y: f64| {
        let d = (x - y).rem_euclid(360.0);
        d.min(360.0 - d) < 1e-4
    };
    match (a, b) {
        (Kind::Track { layer: la, a: aa, b: ab, width: wa }, Kind::Track { layer: lb, a: ba, b: bb, width: wb }) => {
            la == lb && near(*wa, *wb) && (at(*aa, *ba) && at(*ab, *bb) || at(*aa, *bb) && at(*ab, *ba))
        }
        (Kind::Arc { layer: la, arc: aa, width: wa }, Kind::Arc { layer: lb, arc: ab, width: wb }) => {
            la == lb && near(*wa, *wb) && at(aa.centre, ab.centre) && near(aa.radius, ab.radius) && (angle(aa.start, ab.start) && angle(aa.start + aa.sweep, ab.start + ab.sweep) || angle(aa.start, ab.start + ab.sweep) && angle(aa.start + aa.sweep, ab.start))
        }
        _ => a == b,
    }
}

/// A clearance or short fault named without the item ids that change when copper is redrawn or a
/// file is reimported: each object's pad or part name, or its net and geometry. An edited lane's
/// own copper is named by its lane and net, as both its ids and geometry may change.
#[derive(Debug, Clone)]
struct Fault {
    kind: coppercraft_drc::Kind,
    sides: Vec<FaultSide>,
}

#[derive(Debug, Clone)]
enum FaultSide {
    Pad { designator: String, pad: String, net: Option<String> },
    Part { designator: String, net: Option<String>, shape: Kind },
    Item { net: Option<String>, shape: Kind },
    Lane { lane: usize, net: Option<String> },
}

fn net_name(b: &Board, net: Option<NetId>) -> Option<String> {
    net.and_then(|n| b.net_name(n)).map(str::to_owned)
}

fn item_net(b: &Board, i: &Item) -> Option<String> {
    let net = match &i.kind {
        Kind::Pad(p) => p.net.or(i.net),
        Kind::Pour(p) => p.net.or(i.net),
        _ => i.net,
    };
    net_name(b, net)
}

fn fault_side(b: &Board, r: &coppercraft_drc::ItemRef, lanes: &HashMap<Id, (usize, Option<String>)>) -> FaultSide {
    match r {
        coppercraft_drc::ItemRef::Pad { designator, pad } => {
            let net = b.components.iter().find(|c| c.designator == *designator).and_then(|c| c.footprint.items.iter().find(|i| matches!(&i.kind, Kind::Pad(p) if p.name == *pad))).and_then(|i| item_net(b, i));
            FaultSide::Pad { designator: designator.clone(), pad: pad.clone(), net }
        }
        coppercraft_drc::ItemRef::Part { designator, id } => {
            let (net, shape) = b.components.iter().find(|c| c.designator == *designator).and_then(|c| c.footprint.items.iter().find(|i| i.id == *id)).map(|i| (item_net(b, i), i.kind.clone())).expect("a violation names a part item the board does not have");
            FaultSide::Part { designator: designator.clone(), net, shape }
        }
        coppercraft_drc::ItemRef::Item(id) => {
            if let Some((lane, net)) = lanes.get(id) {
                return FaultSide::Lane { lane: *lane, net: net.clone() };
            }
            let i = b.items.iter().find(|i| i.id == *id).expect("a violation names an item the board does not have");
            FaultSide::Item { net: item_net(b, i), shape: i.kind.clone() }
        }
    }
}

/// Clearance and short faults that name copper of `tuning`'s lanes.
fn clearance_faults(b: &Board, tuning: &coppercraft_model::tuning::Tuning) -> Vec<Fault> {
    let mut lanes = HashMap::new();
    for (k, lane) in tuning.lanes.iter().enumerate() {
        let net = b.lane_on(lane).and_then(|(n, _)| net_name(b, n));
        for id in &lane.members {
            lanes.insert(*id, (k, net.clone()));
        }
    }
    coppercraft_drc::check(b)
        .into_iter()
        .filter(|v| matches!(v.kind, coppercraft_drc::Kind::Clearance | coppercraft_drc::Kind::Short))
        .filter(|v| v.items.iter().any(|r| matches!(r, coppercraft_drc::ItemRef::Item(id) if lanes.contains_key(id))))
        .map(|v| Fault { kind: v.kind, sides: v.items.iter().map(|r| fault_side(b, r, &lanes)).collect() })
        .collect()
}

fn same_side(a: &FaultSide, b: &FaultSide) -> bool {
    match (a, b) {
        (FaultSide::Pad { designator: d1, pad: p1, net: n1 }, FaultSide::Pad { designator: d2, pad: p2, net: n2 }) => d1 == d2 && p1 == p2 && n1 == n2,
        (FaultSide::Part { designator: d1, net: n1, shape: s1 }, FaultSide::Part { designator: d2, net: n2, shape: s2 }) => d1 == d2 && n1 == n2 && same_shape(s1, s2),
        (FaultSide::Item { net: n1, shape: s1 }, FaultSide::Item { net: n2, shape: s2 }) => n1 == n2 && same_shape(s1, s2),
        (FaultSide::Lane { lane: l1, net: n1 }, FaultSide::Lane { lane: l2, net: n2 }) => l1 == l2 && n1 == n2,
        _ => false,
    }
}

fn same_fault(a: &Fault, b: &Fault) -> bool {
    a.kind == b.kind && a.sides.len() == b.sides.len() && {
        let mut left = b.sides.clone();
        a.sides.iter().all(|s| {
            let Some(i) = left.iter().position(|t| same_side(s, t)) else { return false };
            left.remove(i);
            true
        })
    }
}

/// Faults in `after` with no match in `before`: a new fault is caught even when an old one went and
/// the total did not rise.
fn new_faults(before: &[Fault], after: &[Fault]) -> Vec<Fault> {
    let mut left = before.to_vec();
    let mut out = vec![];
    for f in after {
        match left.iter().position(|x| same_fault(x, f)) {
            Some(i) => {
                left.remove(i);
            }
            None => out.push((*f).clone()),
        }
    }
    out
}

/// Equal totals do not prove a new clearance fault stayed away: a swapped fault is caught, while
/// the same fault with different item ids is not new.
#[test]
fn new_faults_finds_a_new_clearance_fault_when_the_total_is_the_same() {
    use coppercraft_model::tuning::{Lane, Tuning};
    let track = |id: u64, net: u32, x0: i64, x1: i64, y: i64| Item { id: Id(id), origin: None, net: Some(NetId(net)), kind: Kind::Track { layer: Layer::Copper(0), a: pt(x0, y), b: pt(x1, y), width: 200_000 } };
    let board = |lane: Item, neighbour: Item| -> (Board, Tuning) {
        let mut b = Board { nets: vec![Net { name: "A".into() }, Net { name: "B".into() }, Net { name: "C".into() }], ..Default::default() };
        let id = lane.id;
        b.items = vec![lane.into(), neighbour.into()];
        (b, Tuning { id: Id(1), origin: None, settings: Default::default(), lanes: vec![Lane { base: vec![], members: vec![id] }] })
    };
    let one = board(track(10, 0, 0, 3_000_000, 0), track(20, 1, 0, 1_000_000, 350_000));
    let two = board(track(110, 0, 0, 3_000_000, 0), track(120, 2, 2_000_000, 3_000_000, 350_000));
    let old = clearance_faults(&one.0, &one.1);
    let new = clearance_faults(&two.0, &two.1);
    assert_eq!((old.len(), new.len()), (1, 1), "each board has one clearance fault");
    assert_eq!(new_faults(&old, &new).len(), 1, "a new clearance fault hid behind an unchanged total");
    let reimported = board(track(210, 0, 0, 3_000_000, 0), track(220, 2, 2_000_000, 3_000_000, 350_000));
    assert!(new_faults(&new, &clearance_faults(&reimported.0, &reimported.1)).is_empty(), "the same fault with different ids is new");
}

fn persisted(b: &Board) -> serde_json::Value {
    let mut v = serde_json::to_value(b).unwrap();
    for key in ["items", "shelved"] {
        if let Some(items) = v.get_mut(key).and_then(|x| x.as_array_mut()) {
            items.sort_by_key(|i| i["id"].as_u64().unwrap());
        }
    }
    v
}

/// Move the first track of the pattern on SIG up by 1 mil.
fn nudge(b: &mut Board) {
    let first = b.items.iter_mut().find(|i| i.net == Some(NetId(0))).unwrap();
    if let Kind::Track { a, b, .. } = &mut first.kind {
        (a.y, b.y) = (a.y + 25_400, b.y + 25_400);
    }
}

#[test]
fn patterns_are_read_and_an_untouched_board_comes_back_byte_for_byte() {
    let f = board("read", |_| {});
    let (p, said) = read(&f);
    let b = &p.boards[0];
    assert_eq!((said.len(), b.tunings.len()), (0, 2));
    let (one, two) = (&b.tunings[0], &b.tunings[1]);
    let set = &one.settings;
    assert_eq!((set.style, set.corners, set.target_from), (TuningStyle::Accordion, TuningCorners::Rounded, TargetFrom::Rules));
    assert_eq!((set.amplitude, set.space, set.miter, set.single_side, set.clip), (127_000, 203_200, 40.0, true, true));
    assert_eq!((set.target, set.tolerance, set.amplitude_step, set.space_step), (Some(1_778_000), 0, 25_400, 50_800));
    assert_eq!((one.lanes.len(), one.lanes[0].members.len(), two.lanes.len()), (1, 3, 2));
    let base = &one.lanes[0].base[..];
    assert_eq!((base.len(), base[0].a, base[0].b, base[0].width), (1, pt(0, 0), pt(1_524_000, 0), 101_600));
    assert_eq!(two.lanes.iter().map(|l| b.lane_on(l).unwrap().0.unwrap().0).collect::<Vec<_>>(), [1, 2]);
    // In order along the run: track, arc, track.
    let kinds: Vec<bool> = one.lanes[0].members.iter().map(|m| b.items.iter().any(|i| i.id == *m && matches!(i.kind, Kind::Arc { .. }))).collect();
    assert_eq!(kinds, [false, true, false]);
    let (files, report) = render(&p, &f.0).unwrap();
    assert_eq!(files[0].1, std::fs::read(&f.0).unwrap());
    assert_eq!(report.deleted.len(), 0);
    let mut edited = p.clone();
    nudge(&mut edited.boards[0]);
    assert!(render(&edited, &f.0).unwrap().0[0].1 != std::fs::read(&f.0).unwrap(), "a genuine mutation left the original bytes unchanged");
    // The pattern holds on to its tracks; those in another union say so themselves.
    assert_eq!(b.own_settings, []);
    let f = board("union", |d| assert!(d.tracks_mut()[0].set_union_index(8)));
    assert_eq!(read(&f).0.boards[0].own_settings.len(), 1);
}

/// Older Altium's u32::MAX means no union, as 0 does: a legacy track and arc stay plain copper,
/// and a SmartUnions record with that union index does not claim them or other union members.
#[test]
fn a_max_union_is_no_union_for_tuning_and_stays_untouched() {
    let f = board("legacy-max", |d| {
        free_copper(d, 0, 200, u32::MAX);
        free_copper(d, 0, 300, 0);
        d.smart_unions_mut().push(record(u32::MAX, "4", "SIG", vec![]));
    });
    let (p, said) = read(&f);
    let b = &p.boards[0];
    assert_eq!(b.tunings.len(), 2);
    assert_eq!(said.len(), 1);
    assert!(said[0].contains("1 length tuning pattern") && said[0].contains("SIG"), "{said:?}");
    assert_eq!(b.own_settings, []);
    assert_eq!(render(&p, &f.0).unwrap().0[0].1, std::fs::read(&f.0).unwrap());
    let (mut p, _) = read(&f);
    let b = &mut p.boards[0];
    nudge(b);
    b.tunings.remove(0);
    let (d, report) = write(&p, &f);
    assert_eq!(left(&d), (s(["8", "9", "4294967295"]), vec![8, PAIR], [0, 6]));
    assert_eq!(report.deleted.get("SmartUnions"), Some(&1));
    let raw = |y: i32| {
        let t = d.tracks().iter().find(|t| t.y1() == y * MIL && t.y2() == y * MIL).unwrap();
        let a = d.arcs().iter().find(|a| a.cy() == y * MIL).unwrap();
        (t.union_index(), a.union_index())
    };
    assert_eq!((raw(200), raw(300)), ((u32::MAX, u32::MAX), (0, 0)));
}

/// The single and paired patterns keep their ids and the records they came from when the native
/// project is saved and opened again; after that the paired one can be edited by a command and is
/// written back as plain tracks.
#[test]
fn imported_single_and_paired_patterns_keep_their_ids_and_origins_across_a_native_save() {
    let f = board("saved", |_| {});
    let (p, said) = read(&f);
    assert!(said.is_empty(), "{said:?}");
    let kept = |p: &Project| -> Vec<(Id, Option<(String, String, u32)>)> {
        p.boards[0].tunings.iter().map(|t| (t.id, t.origin.as_ref().map(|o| (o.file.clone(), o.stream.clone(), o.index)))).collect()
    };
    let before = kept(&p);
    assert_eq!(p.boards[0].tunings.iter().map(|t| t.lanes.len()).collect::<Vec<_>>(), [1, 2]);
    assert!(before.iter().all(|(id, _)| id.0 > 0) && before[0].0 != before[1].0);
    assert_eq!(
        before.iter().map(|(_, o)| o.as_ref().map(|(f, s, i)| (f.as_str(), s.as_str(), *i))).collect::<Vec<_>>(),
        [Some(("Board.PcbDoc", "SmartUnions", 0)), Some(("Board.PcbDoc", "SmartUnions", 2))]
    );
    let dir = f.0.parent().unwrap().join("native");
    std::fs::create_dir_all(&dir).unwrap();
    let path = coppercraft_model::file::save(&p, &dir.join("Main.ccprj")).unwrap();
    let back = coppercraft_model::file::open(&path).unwrap();
    assert_eq!(kept(&back), before);
    assert_eq!(back.boards[0].tunings, p.boards[0].tunings);
    let (files, report) = render(&back, &f.0).unwrap();
    assert_eq!(files[0].1, std::fs::read(&f.0).unwrap());
    assert_eq!(report.deleted.len(), 0);
    // Edit the reopened paired pattern through a command, then write the board back: its record
    // keeps the new tolerance, both lanes stay in the pattern, and the single pattern is left alone.
    let mut e = coppercraft_engine::session();
    e.project = back;
    let pair = e.project.boards[0].tunings[1].id.0;
    let r = e.run("pcb.tuning.set", json!({"id": pair, "tolerance": "5mil"})).unwrap();
    assert_eq!(r["redrawn"], json!(false));
    assert_eq!(e.project.boards[0].tunings[1].settings.tolerance, 127_000);
    let (d, report) = write(&e.project, &f);
    assert_eq!(left(&d), (s(["7", "8", "9"]), vec![8, SIG, PAIR], [3, 6]));
    assert_eq!(report.changed.get("SmartUnions"), Some(&1));
    assert_eq!(report.deleted.get("SmartUnions"), None);
    assert!(report.warnings.iter().all(|w| !w.contains("length tuning")), "{:?}", report.warnings);
    std::fs::write(&f.0, d.to_bytes().unwrap()).unwrap();
    let (again, said) = read(&f);
    assert!(said.is_empty(), "{said:?}");
    assert_eq!(again.boards[0].tunings.len(), 2);
    assert_eq!(again.boards[0].tunings[1].settings.tolerance, 127_000);
    assert_eq!(again.boards[0].tunings[0].settings, e.project.boards[0].tunings[0].settings);
    assert_eq!(again.boards[0].tunings[0].lanes[0].base, e.project.boards[0].tunings[0].lanes[0].base);
    assert_eq!(again.boards[0].tunings[1].lanes.iter().map(|l| l.base.clone()).collect::<Vec<_>>(), e.project.boards[0].tunings[1].lanes.iter().map(|l| l.base.clone()).collect::<Vec<_>>());
    assert_eq!(copper(&again.boards[0]), copper(&e.project.boards[0]));
}

#[test]
fn imported_paired_pattern_redraws_undoes_reopens_and_writes_back() {
    let f = board("redraw-pair", |d| {
        let mut t = build::track();
        t.set_layer_id(1);
        t.set_net(Some(0));
        t.set_x1(0);
        t.set_y1(200 * MIL);
        t.set_x2(30 * MIL);
        t.set_y2(200 * MIL);
        t.set_width(4 * MIL);
        assert!(t.set_union_index(0));
        d.tracks_mut().push(t);
    });
    let (p, said) = read(&f);
    assert!(said.is_empty(), "{said:?}");
    assert_eq!(p.boards[0].tunings.len(), 2);
    let mut e = coppercraft_engine::session();
    e.project = p;
    let before = e.project.boards[0].clone();
    let pair = before.tunings[1].id.0;
    let before_origin = before.tunings[1].origin.clone();
    let spare = before
        .items
        .iter()
        .map(|i| &**i)
        .find(|i| i.net == Some(NetId(0)) && matches!(&i.kind, Kind::Track { a, b, .. } if a.y == 200 * 25_400 && b.y == 200 * 25_400))
        .expect("the untouched track")
        .clone();
    let pair_items = |b: &Board| -> Vec<Kind> { b.tunings[1].lanes.iter().flat_map(|l| b.lane_items(l)).map(|i| i.kind.clone()).collect() };
    let old_pair = pair_items(&before);
    let r = e.run("pcb.tuning.set", json!({"id": pair, "amplitude": "24mil", "corners": "square", "clip": false})).unwrap();
    assert_eq!(r["redrawn"], json!(true), "{r}");
    assert!(r["bumps"].as_u64().unwrap() > 0, "{r}");
    let redrawn = e.project.boards[0].clone();
    assert_ne!(redrawn, before);
    let t = &redrawn.tunings[1];
    assert_eq!((t.id.0, t.origin.clone()), (pair, before_origin));
    assert_eq!((t.settings.amplitude, t.settings.corners, t.settings.clip), (609_600, TuningCorners::Square, false));
    assert_eq!(t.lanes.len(), 2);
    assert_eq!(t.lanes.iter().map(|l| redrawn.lane_on(l).unwrap().0.unwrap().0).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(redrawn.tunings[0], before.tunings[0]);
    let new_pair = pair_items(&redrawn);
    assert!(old_pair.iter().any(|k| matches!(k, Kind::Arc { .. })), "{old_pair:?}");
    assert!(new_pair.iter().all(|k| matches!(k, Kind::Track { .. })), "{new_pair:?}");
    assert_ne!(new_pair, old_pair);
    let kept = redrawn.items.iter().map(|i| &**i).find(|i| i.id == spare.id).expect("the untouched track stays");
    assert_eq!(kept, &spare);
    assert_eq!(e.undo().as_deref(), Some("Tuning Pattern Properties"));
    assert_eq!(e.project.boards[0], before);
    assert_eq!(e.redo().as_deref(), Some("Tuning Pattern Properties"));
    assert_eq!(e.project.boards[0], redrawn);
    let dir = f.0.parent().unwrap().join("native-redraw");
    std::fs::create_dir_all(&dir).unwrap();
    let path = coppercraft_model::file::save(&e.project, &dir.join("Main.ccprj")).unwrap();
    let back = coppercraft_model::file::open(&path).unwrap();
    assert_eq!(persisted(&back.boards[0]), persisted(&redrawn));
    assert_eq!(back.boards[0].tunings, redrawn.tunings);
    assert_eq!(back.boards[0].items.iter().map(|i| &**i).find(|i| i.id == spare.id), Some(&spare));
    let saved = |dir: &std::path::Path| -> Vec<(String, Vec<u8>)> {
        let mut all: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_file())
            .map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read(&p).unwrap()))
            .collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    };
    let bytes = saved(path.parent().unwrap());
    coppercraft_model::file::save(&back, &path).unwrap();
    assert_eq!(saved(path.parent().unwrap()), bytes);
    let (d, report) = write(&back, &f);
    assert_eq!(left(&d), (s(["7", "8"]), vec![8, SIG], [3, 0]));
    assert_eq!(report.deleted.get("SmartUnions"), Some(&1));
    assert_eq!(report.deleted.get("Tracks6"), Some(&4));
    assert_eq!(report.deleted.get("Arcs6"), Some(&2));
    assert!(!report.added.contains_key("Arcs6"));
    assert_eq!(report.added.get("Tracks6").copied().unwrap_or(0), new_pair.len());
    assert_eq!(report.warnings.iter().filter(|w| w.contains("length tuning")).count(), 1, "{:?}", report.warnings);
    assert_eq!(report.warnings.iter().filter(|w| w.contains("length tuning") && w.contains("P")).count(), 1, "{:?}", report.warnings);
    assert!(d.tracks().iter().all(|p| matches!(p.union_index(), 0 | SIG)));
    assert!(d.arcs().iter().all(|p| matches!(p.union_index(), 0 | SIG)));
    assert_eq!(d.arcs().len(), 1);
    assert_eq!(d.tracks().len(), 3 + new_pair.len());
    std::fs::write(&f.0, d.to_bytes().unwrap()).unwrap();
    let (again, said) = read(&f);
    assert!(said.is_empty(), "{said:?}");
    let again_b = &again.boards[0];
    assert_eq!(again_b.tunings.len(), 1);
    assert_eq!(again_b.tunings[0].origin, back.boards[0].tunings[0].origin);
    assert_eq!(again_b.tunings[0].settings, back.boards[0].tunings[0].settings);
    assert_eq!(again_b.tunings[0].lanes[0].base, back.boards[0].tunings[0].lanes[0].base);
    assert_eq!(again_b.items.iter().filter(|i| matches!(i.kind, Kind::Arc { .. })).count(), 1);
    assert_eq!(again_b.items.iter().map(|i| &**i).filter(|i| i.net == spare.net && i.kind == spare.kind).count(), 1);
    assert_eq!(shaped(again_b), shaped(&back.boards[0]));
}

/// A track that is not where the record has it, one too many, and one too few.
#[test]
fn a_record_that_does_not_fit_its_tracks_leaves_plain_tracks_and_says_so_once() {
    let moved = |d: &mut PcbDoc| d.tracks_mut()[0].set_x2(19 * MIL);
    let more = |d: &mut PcbDoc| {
        let t = d.tracks()[0].clone();
        d.tracks_mut().push(t);
    };
    let fewer = |d: &mut PcbDoc| _ = d.arcs_mut().remove(0);
    for (name, change) in [("moved", &moved as &dyn Fn(&mut PcbDoc)), ("more", &more), ("fewer", &fewer)] {
        let f = board(name, change);
        let (p, said) = read(&f);
        assert_eq!(p.boards[0].tunings.len(), 1, "{name}");
        assert!(said.len() == 1 && said[0].contains("1 length tuning pattern") && said[0].contains("SIG ("), "{name}: {said:?}");
        assert_eq!(render(&p, &f.0).unwrap().0[0].1, std::fs::read(&f.0).unwrap(), "{name}");
    }
}

#[test]
fn a_changed_pattern_takes_its_record_with_it_and_leaves_the_others() {
    let f = board("changed", |_| {});
    let (mut p, _) = read(&f);
    let b = &mut p.boards[0];
    nudge(b);
    b.tunings.remove(0);
    let (d, report) = write(&p, &f);
    assert_eq!(left(&d), (s(["8", "9"]), vec![8, PAIR], [0, 6]));
    assert_eq!(report.deleted.get("SmartUnions"), Some(&1));
    assert_eq!(report.warnings.iter().filter(|w| w.contains("length tuning") && w.contains("SIG")).count(), 1, "{:?}", report.warnings);
    std::fs::write(&f.0, d.to_bytes().unwrap()).unwrap();
    let (again, said) = read(&f);
    assert_eq!((said.len(), again.boards[0].tunings.len()), (0, 1));
    assert_eq!(copper(&again.boards[0]), copper(&p.boards[0]));
}

/// Made plain tracks, with other settings, and with a track deleted: no record is left behind.
#[test]
fn no_record_outlives_its_pattern() {
    let convert = |b: &mut Board| _ = b.tunings.remove(0);
    let settings = |b: &mut Board| b.tunings[0].settings.target = Some(2_000_000);
    let delete = |b: &mut Board| {
        let id = b.tunings.remove(0).lanes[0].members[1];
        b.items.retain(|i| i.id != id);
    };
    for (name, tracks, change) in [("convert", 9, &convert as &dyn Fn(&mut Board)), ("settings", 9, &settings), ("delete", 8, &delete)] {
        let f = board(name, |_| {});
        let (mut p, _) = read(&f);
        change(&mut p.boards[0]);
        let (d, _) = write(&p, &f);
        assert_eq!(left(&d), (s(["8", "9"]), vec![8, PAIR], [0, 6]), "{name}");
        assert_eq!(d.tracks().len() + d.arcs().len(), tracks, "{name}");
    }
}

/// New tracks are made like the first free one of the file, but are in no union.
#[test]
fn a_new_track_is_in_no_pattern() {
    let f = board("new", |_| {});
    let (mut p, _) = read(&f);
    let kind = Kind::Track { layer: Layer::Copper(0), a: pt(0, 5_000_000), b: pt(1_000_000, 5_000_000), width: 101_600 };
    p.boards[0].items.push(Item { id: Id(90_000), origin: None, net: Some(NetId(0)), kind }.into());
    let (d, _) = write(&p, &f);
    assert_eq!(d.tracks().len(), 7);
    assert_eq!(left(&d), (s(["7", "8", "9"]), vec![8, SIG, PAIR], [3, 6]));
}

/// An import from before patterns were read says nothing of them, and still leaves no record that
/// does not fit.
#[test]
fn a_board_imported_before_patterns_were_read() {
    let f = board("older", |_| {});
    let (mut p, _) = read(&f);
    p.boards[0].tunings.clear();
    p.boards[0].imported = TUNING_REV - 1;
    assert_eq!(render(&p, &f.0).unwrap().0[0].1, std::fs::read(&f.0).unwrap());
    nudge(&mut p.boards[0]);
    assert_eq!(left(&write(&p, &f).0), (s(["8", "9"]), vec![8, PAIR], [0, 6]));
}

#[test]
fn a_renamed_net_keeps_its_pattern() {
    let f = board("rename", |_| {});
    let (mut p, _) = read(&f);
    p.boards[0].nets[0] = Net { name: "CLK".into() };
    let (d, _) = write(&p, &f);
    assert_eq!(left(&d).2, [3, 6]);
    assert_eq!(d.smart_unions()[0].get("NETNAME").as_deref(), Some("CLK"));
}

/// The tolerance every pattern of Altium has is nobody's choice; another one is.
#[test]
fn a_tolerance_that_was_set_is_read() {
    let f = board("tolerance", |d| d.smart_unions_mut()[0].set("TOLERANCE", "5mil"));
    let got: Vec<_> = read(&f).0.boards[0].tunings.iter().map(|t| t.settings.tolerance).collect();
    assert_eq!(got, [127_000, 0]);
}

/// A tolerance and the steps changed here are metadata only: a single and a paired pattern keep
/// their record, target, tracks and editable origin, the other pattern stays byte for byte, and no
/// warning is raised.
#[test]
fn metadata_settings_changes_write_back_in_place_for_single_and_pair() {
    let setting_keys = ["MODE", "STYLE", "AMPLITUDE", "GAP", "MITTERRADIUSRATIO", "SINGLESIDE", "CLIPTOTARGETLENGTH", "TARGETLENGTH", "TARGETLENGTHMODE", "TOLERANCE", "AMPLITUDEINCREMENT", "GAPINCREMENT"];
    let tracks = |d: &PcbDoc| d.tracks().iter().map(|t| t.raw().to_vec()).collect::<Vec<_>>();
    let arcs = |d: &PcbDoc| d.arcs().iter().map(|a| a.raw().to_vec()).collect::<Vec<_>>();
    for (name, which, union) in [("single", 0usize, SIG), ("pair", 1usize, PAIR)] {
        let f = board(&format!("settings-{name}"), |_| {});
        let source = PcbDoc::from_bytes(&std::fs::read(&f.0).unwrap()).unwrap();
        let (p, _) = read(&f);
        let was = p.boards[0].clone();
        let mut e = coppercraft_engine::session();
        e.project = p;
        let id = was.tunings[which].id.0;
        let old = &was.tunings[which].settings;
        let r = e.run("pcb.tuning.set", json!({"id": id, "tolerance": "5mil", "amplitude_step": "2mil", "space_step": "3mil"})).unwrap();
        assert_eq!(r["redrawn"], json!(false), "{name}: {r}");
        let want = e.project.boards[0].tunings[which].settings.clone();
        assert_eq!(want.target, old.target, "{name}");
        assert_eq!((want.tolerance, want.amplitude_step, want.space_step), (127_000, 50_800, 76_200), "{name}");
        assert_ne!(want.tolerance, old.tolerance, "{name}");
        assert_ne!(want.amplitude_step, old.amplitude_step, "{name}");
        assert_ne!(want.space_step, old.space_step, "{name}");
        let (d, report) = write(&e.project, &f);
        assert_eq!(left(&d), (s(["7", "8", "9"]), vec![8, SIG, PAIR], [3, 6]), "{name}");
        assert_eq!(report.changed.len(), 1, "{name}: {report:?}");
        assert_eq!(report.changed.get("SmartUnions"), Some(&1), "{name}: {report:?}");
        assert_eq!(report.deleted.get("SmartUnions"), None, "{name}: {report:?}");
        assert!(report.warnings.is_empty(), "{name}: {:?}", report.warnings);
        assert_eq!(tracks(&d), tracks(&source), "{name}");
        assert_eq!(arcs(&d), arcs(&source), "{name}");
        assert_eq!(d.union_names(), source.union_names(), "{name}");
        // The other pattern's record is untouched.
        let other = 1 - which;
        let other_union = if which == 0 { PAIR } else { SIG };
        let record_of = |d: &PcbDoc, u: u32| d.smart_unions().iter().find(|r| r.get("UNIONINDEX").and_then(|v| v.parse::<u32>().ok()) == Some(u)).unwrap().clone();
        assert_eq!(record_of(&d, other_union).raw(), record_of(&source, other_union).raw(), "{name}");
        // The changed record only changes its settings, keeping every other field.
        let (before, after) = (record_of(&source, union), record_of(&d, union));
        let unrelated = |r: &PropRecord| r.pairs().into_iter().filter(|(k, _)| !setting_keys.contains(&k.as_str())).collect::<Vec<_>>();
        assert_eq!(unrelated(&after), unrelated(&before), "{name}");
        assert_eq!(after.get("TARGETLENGTH"), before.get("TARGETLENGTH"), "{name}");
        assert_ne!(after.get("TOLERANCE"), before.get("TOLERANCE"), "{name}");
        assert_ne!(after.get("AMPLITUDEINCREMENT"), before.get("AMPLITUDEINCREMENT"), "{name}");
        assert_ne!(after.get("GAPINCREMENT"), before.get("GAPINCREMENT"), "{name}");
        // Read back: both patterns are editable, with the same origin and copper as here.
        std::fs::write(&f.0, d.to_bytes().unwrap()).unwrap();
        let (again, said) = read(&f);
        assert!(said.is_empty(), "{name}: {said:?}");
        let b = &again.boards[0];
        assert_eq!(b.tunings.len(), 2, "{name}");
        assert_eq!(b.tunings[which].settings, want, "{name}");
        assert_eq!(b.tunings[which].origin, was.tunings[which].origin, "{name}");
        assert_eq!(b.tunings[which].lanes.iter().map(|l| l.base.clone()).collect::<Vec<_>>(), was.tunings[which].lanes.iter().map(|l| l.base.clone()).collect::<Vec<_>>(), "{name}");
        assert_eq!(b.tunings[other].settings, was.tunings[other].settings, "{name}");
        assert_eq!(copper(b), copper(&e.project.boards[0]), "{name}");
        let next = b.tunings[which].id.0;
        let mut e2 = coppercraft_engine::session();
        e2.project = again;
        let before_copper = copper(&e2.project.boards[0]);
        let r = e2.run("pcb.tuning.set", json!({"id": next, "tolerance": "6mil"})).unwrap();
        assert_eq!(r["redrawn"], json!(false), "{name}: {r}");
        let changed = &e2.project.boards[0].tunings[which].settings;
        assert_eq!((changed.tolerance, changed.target), (152_400, want.target), "{name}");
        assert_eq!(copper(&e2.project.boards[0]), before_copper, "{name}");
    }
}

/// Omitted defaults and noncanonical unchanged spellings stay absent or untouched: only the
/// settings that changed are written, and the other records and copper are byte for byte the same.
#[test]
fn metadata_settings_changes_preserve_omitted_defaults_spellings_and_sibling_records() {
    let rewritten = |d: &mut PcbDoc| {
        let omitted = ["TARGETLENGTHMODE", "TOLERANCE", "AMPLITUDEINCREMENT", "GAPINCREMENT", "CLIPTOTARGETLENGTH"];
        let pairs: Vec<(String, String)> = d.smart_unions()[0]
            .pairs()
            .into_iter()
            .filter_map(|(k, v)| {
                if omitted.contains(&k.as_str()) {
                    return None;
                }
                let v = match k.as_str() {
                    "MODE" => " 0".into(),
                    "STYLE" => " 2 ".into(),
                    "AMPLITUDE" => "0.005in".into(),
                    "GAP" => "0.008in".into(),
                    "MITTERRADIUSRATIO" => " 4.00000000000000E-0001".into(),
                    "SINGLESIDE" => "True".into(),
                    "TARGETLENGTH" => "000700000".into(),
                    _ => v,
                };
                Some((k, v))
            })
            .collect();
        let mut rec = PropRecord::from_pairs(&pairs);
        rec.set("UNKNOWN", " keep me ");
        d.smart_unions_mut()[0] = rec;
    };
    let f = board("omitted", rewritten);
    let source = PcbDoc::from_bytes(&std::fs::read(&f.0).unwrap()).unwrap();
    let (p, said) = read(&f);
    assert!(said.is_empty(), "{said:?}");
    let was = p.boards[0].clone();
    let target = was.tunings.iter().find(|t| t.lanes.len() == 1).expect("the single pattern");
    let old = target.settings.clone();
    assert_eq!((old.target, old.target_from, old.tolerance, old.amplitude_step, old.space_step), (Some(1_778_000), TargetFrom::Manual, 0, 25_400, 25_400));
    let mut e = coppercraft_engine::session();
    e.project = p;
    let r = e.run("pcb.tuning.set", json!({"id": target.id.0, "tolerance": "5mil", "amplitude_step": "2mil", "space_step": "2mil"})).unwrap();
    assert_eq!(r["redrawn"], json!(false), "{r}");
    let mut want = old;
    want.tolerance = 127_000;
    want.amplitude_step = 50_800;
    want.space_step = 50_800;
    let (d, report) = write(&e.project, &f);
    assert_eq!(report.changed.get("SmartUnions"), Some(&1), "{report:?}");
    assert_eq!(report.deleted.get("SmartUnions"), None, "{report:?}");
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert_eq!(raw_copper(&d), raw_copper(&source));
    assert_eq!(d.union_names(), source.union_names());
    let (before, after) = (source.smart_unions()[0].clone(), d.smart_unions()[0].clone());
    let changed_keys = ["TOLERANCE", "AMPLITUDEINCREMENT", "GAPINCREMENT"];
    let rest = |r: &PropRecord| r.pairs().into_iter().filter(|(k, _)| !changed_keys.contains(&k.as_str())).collect::<Vec<_>>();
    assert_eq!(rest(&after), rest(&before));
    assert_eq!((after.get("TARGETLENGTH").as_deref(), after.get("UNKNOWN").as_deref()), (Some("000700000"), Some(" keep me ")));
    assert_eq!((after.get("TOLERANCE").as_deref(), after.get("AMPLITUDEINCREMENT").as_deref(), after.get("GAPINCREMENT").as_deref()), (Some("5mil"), Some("2mil"), Some("2mil")));
    for key in ["TARGETLENGTHMODE", "CLIPTOTARGETLENGTH"] {
        assert!(!after.contains(key), "{key}");
    }
    assert_eq!(d.smart_unions()[1].raw(), source.smart_unions()[1].raw());
    assert_eq!(d.smart_unions()[2].raw(), source.smart_unions()[2].raw());
    std::fs::write(&f.0, d.to_bytes().unwrap()).unwrap();
    let (again, said) = read(&f);
    assert!(said.is_empty(), "{said:?}");
    let again_b = &again.boards[0];
    assert_eq!(again_b.tunings.len(), 2);
    let now = again_b.tunings.iter().find(|t| t.lanes.len() == 1).expect("the reimported single pattern");
    assert_eq!(now.settings, want);
    assert_eq!(now.settings, e.project.boards[0].tunings.iter().find(|t| t.lanes.len() == 1).unwrap().settings);
    assert_eq!(copper(again_b), copper(&e.project.boards[0]));
}

/// The same through the commands: one pattern changed, or deleted, and the other left alone.
#[test]
fn patterns_changed_by_command_are_written_as_their_copper() {
    let cases = [
        ("longer", "pcb.tuning.set", json!({"target": "90mil", "size": "auto"})),
        ("deleted", "pcb.tuning.delete", json!({})),
        ("converted", "pcb.tuning.convert", json!({})),
        ("untouched", "", json!({})),
    ];
    for (name, command, mut ask) in cases {
        let f = board(&format!("command-{name}"), |_| {});
        let mut e = coppercraft_engine::session();
        e.project = read(&f).0;
        let was = e.project.boards[0].clone();
        ask["id"] = json!(was.tunings[0].id.0);
        if !command.is_empty() {
            e.run(command, ask).unwrap_or_else(|why| panic!("{name}: {why}"));
        }
        let b = &e.project.boards[0];
        let (d, _) = write(&e.project, &f);
        if command.is_empty() {
            assert_eq!(render(&e.project, &f.0).unwrap().0[0].1, std::fs::read(&f.0).unwrap());
            assert_eq!(left(&d), (s(["7", "8", "9"]), vec![8, SIG, PAIR], [3, 6]));
            continue;
        }
        assert_eq!(left(&d), (s(["8", "9"]), vec![8, PAIR], [0, 6]), "{name}");
        std::fs::write(&f.0, d.to_bytes().unwrap()).unwrap();
        let (again, said) = read(&f);
        let again = &again.boards[0];
        assert_eq!((said.len(), again.tunings.len()), (0, 1), "{name}");
        // The pair's pattern and copper are as they were, SIG has the copper of the board here.
        assert_eq!(again.tunings[0].lanes[0].base, was.tunings[1].lanes[0].base);
        let of = |b: &Board, sig: bool| copper(b).into_iter().filter(|c| (c.0 == Some(NetId(0))) == sig).collect::<Vec<_>>();
        assert_eq!(of(again, false), of(&was, false), "{name}");
        let long = |b: &Board| coppercraft_drc::net_length(b, NetId(0));
        assert_eq!(of(again, true).len(), of(b, true).len(), "{name}");
        assert!((long(again) - long(b)).abs() < 1000, "{name}: {} and {}", long(again), long(b));
        let want = match name {
            "longer" => 90 * 25_400,
            "deleted" => 60 * 25_400,
            _ => long(&was),
        };
        assert!((long(again) - want).abs() < 1000, "{name}: {}", long(again));
    }
}

/// A redrawn single or paired imported pattern keeps its SmartUnions record, union index, name and
/// editable membership when its new drawing and copper have exact Altium forms.
#[test]
fn redrawn_single_and_paired_patterns_keep_their_records() {
    for (name, which, union, other_union, other_count) in [("single", 0usize, SIG, PAIR, 6usize), ("pair", 1usize, PAIR, SIG, 3usize)] {
        let f = board(&format!("retain-{name}"), |_| {});
        let source = PcbDoc::from_bytes(&std::fs::read(&f.0).unwrap()).unwrap();
        let (p, said) = read(&f);
        assert!(said.is_empty(), "{name}: {said:?}");
        let was = p.boards[0].clone();
        let mut e = coppercraft_engine::session();
        e.project = p;
        let id = was.tunings[which].id.0;
        let r = e.run("pcb.tuning.set", json!({"id": id, "amplitude": "24mil", "corners": "45", "miter": 0, "clip": false})).unwrap();
        assert_eq!(r["redrawn"], json!(true), "{name}: {r}");
        let now = e.project.boards[0].clone();
        let t = &now.tunings[which];
        assert_eq!((t.id.0, t.origin.clone()), (id, was.tunings[which].origin.clone()), "{name}");
        assert_eq!((t.settings.amplitude, t.settings.corners, t.settings.clip), (609_600, TuningCorners::MiteredLines, false), "{name}");
        assert_eq!(now.tunings[1 - which], was.tunings[1 - which], "{name}");
        let want: usize = t.lanes.iter().map(|l| l.members.len()).sum();
        let counts = if which == 0 { [want, other_count] } else { [other_count, want] };
        let (d, report) = write(&e.project, &f);
        assert_eq!(left(&d), (s(["7", "8", "9"]), vec![8, SIG, PAIR], counts), "{name}");
        assert_eq!(report.changed.get("SmartUnions"), Some(&1), "{name}: {report:?}");
        assert_eq!(report.deleted.get("SmartUnions"), None, "{name}: {report:?}");
        assert!(report.warnings.iter().all(|w| !w.contains("length tuning")), "{name}: {:?}", report.warnings);
        let record_of = |d: &PcbDoc, u: u32| d.smart_unions().iter().find(|r| r.get("UNIONINDEX").and_then(|v| v.parse::<u32>().ok()) == Some(u)).unwrap().clone();
        assert_eq!(record_of(&d, other_union).raw(), record_of(&source, other_union).raw(), "{name}");
        let (before, after) = (record_of(&source, union), record_of(&d, union));
        assert_eq!((after.get("STYLE").as_deref(), after.get("AMPLITUDE").as_deref()), (Some("0"), Some("24mil")), "{name}");
        for key in ["UNIONINDEX", "UNIONTYPE", "NETNAME", "TUNEDOBJECT"] {
            assert_eq!(after.get(key), before.get(key), "{name}: {key}");
        }
        assert_eq!(d.union_names(), source.union_names(), "{name}");
        assert_eq!(d.tracks().iter().filter(|p| p.union_index() == union).count() + d.arcs().iter().filter(|p| p.union_index() == union).count(), want, "{name}");
        std::fs::write(&f.0, d.to_bytes().unwrap()).unwrap();
        let (again, said) = read(&f);
        assert!(said.is_empty(), "{name}: {said:?}");
        let b = &again.boards[0];
        assert_eq!(b.tunings.len(), 2, "{name}");
        assert_eq!(b.tunings[which].settings, t.settings, "{name}");
        assert_eq!(b.tunings[which].origin, was.tunings[which].origin, "{name}");
        assert_eq!(b.tunings[which].lanes.iter().map(|l| l.base.clone()).collect::<Vec<_>>(), t.lanes.iter().map(|l| l.base.clone()).collect::<Vec<_>>(), "{name}");
        assert_eq!(b.tunings[which].lanes.iter().map(|l| l.members.len()).collect::<Vec<_>>(), t.lanes.iter().map(|l| l.members.len()).collect::<Vec<_>>(), "{name}");
        assert_eq!(b.tunings[1 - which].settings, was.tunings[1 - which].settings, "{name}");
        assert_eq!(shaped(b), shaped(&e.project.boards[0]), "{name}");
        let next = b.tunings[which].id.0;
        let mut e2 = coppercraft_engine::session();
        e2.project = again;
        let r = e2.run("pcb.tuning.set", json!({"id": next, "tolerance": "5mil"})).unwrap();
        assert_eq!(r["redrawn"], json!(false), "{name}: {r}");
        assert_eq!(e2.project.boards[0].tunings[which].settings.tolerance, 127_000, "{name}");
    }
}

/// A record whose copper lists this writer cannot rebuild is dropped and its copper stays plain,
/// with the same warning as other changed patterns.
#[test]
fn an_unsupported_record_falls_back_to_plain_tracks() {
    let f = board("unsupported-record", |_| {});
    let (p, _) = read(&f);
    let mut doc = PcbDoc::from_bytes(&std::fs::read(&f.0).unwrap()).unwrap();
    let pos = doc.smart_unions().iter().position(|r| r.get("UNIONINDEX").as_deref() == Some("7")).unwrap();
    let mut rec = doc.smart_unions()[pos].clone();
    assert!(rec.remove("ACCLIST1R"));
    doc.smart_unions_mut()[pos] = rec;
    std::fs::write(&f.0, doc.to_bytes().unwrap()).unwrap();
    let mut e = coppercraft_engine::session();
    e.project = p;
    let id = e.project.boards[0].tunings[0].id.0;
    let r = e.run("pcb.tuning.set", json!({"id": id, "amplitude": "24mil", "corners": "45", "miter": 0, "clip": false})).unwrap();
    assert_eq!(r["redrawn"], json!(true), "{r}");
    let (d, report) = write(&e.project, &f);
    assert_eq!(left(&d), (s(["8", "9"]), vec![8, PAIR], [0, 6]));
    assert_eq!(report.deleted.get("SmartUnions"), Some(&1));
    assert_eq!(report.warnings.iter().filter(|w| w.contains("length tuning") && w.contains("SIG")).count(), 1, "{:?}", report.warnings);
    std::fs::write(&f.0, d.to_bytes().unwrap()).unwrap();
    let (again, said) = read(&f);
    assert!(said.is_empty(), "{said:?}");
    assert_eq!(again.boards[0].tunings.len(), 1);
    assert_eq!(shaped(&again.boards[0]), shaped(&e.project.boards[0]));
}

fn public_fixture() -> Option<PathBuf> {
    let cache = std::env::var_os("COPPERCRAFT_BENCH").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache/coppercraft-bench")))?;
    let path = cache.join("oak-d/BW1098OAK.PcbDoc");
    path.is_file().then_some(path)
}

/// A pattern's source record after reimporting from another folder: its stream and index must
/// match and its file keeps the same base name, even if the path before it changed.
fn same_origin(a: &Option<coppercraft_model::Origin>, b: &Option<coppercraft_model::Origin>) -> bool {
    let base = |o: &coppercraft_model::Origin| coppercraft_model::altium_link::base_name(&o.file).to_string();
    match (a, b) {
        (Some(a), Some(b)) => a.stream == b.stream && a.index == b.index && base(a) == base(b),
        _ => false,
    }
}

fn raw_records<T: Record>(v: &[T]) -> Vec<Vec<u8>> {
    v.iter().map(|r| r.raw().to_vec()).collect()
}

fn raw_copper(d: &PcbDoc) -> Vec<Vec<u8>> {
    let mut out = raw_records(d.tracks());
    out.extend(raw_records(d.arcs()));
    out.extend(raw_records(d.vias()));
    out.extend(raw_records(d.pads()));
    out.extend(raw_records(d.fills()));
    out.extend(raw_records(d.regions()));
    out.extend(raw_records(d.shape_regions()));
    out.extend(raw_records(d.board_regions()));
    out
}

/// Counts only, so a failure never prints a private design: whether the bytes differ only in the
/// container or in streams and records, the before and after lengths, and the report totals.
fn mismatch_counts(want: &[u8], got: &[u8], report: &Report) -> String {
    let lengths = format!("before {} bytes, after {} bytes", want.len(), got.len());
    let changed: usize = report.changed.values().sum();
    let deleted: usize = report.deleted.values().sum();
    let counts = format!("report changed {changed}, deleted {deleted}");
    let (Ok(a), Ok(b)) = (Compound::from_bytes(want), Compound::from_bytes(got)) else {
        return format!("{lengths}; {counts}; container unreadable");
    };
    fn streams(c: &Compound) -> HashMap<&str, &[u8]> {
        c.streams.iter().map(|s| (s.path.as_str(), s.data.as_slice())).collect()
    }
    let (sa, sb) = (streams(&a), streams(&b));
    let missing = sa.keys().filter(|p| !sb.contains_key(*p)).count();
    let extra = sb.keys().filter(|p| !sa.contains_key(*p)).count();
    let (mut streams_changed, mut raw_streams) = (0usize, 0usize);
    let (mut before_records, mut after_records, mut records_changed, mut tails_changed) = (0usize, 0usize, 0usize, 0usize);
    for (path, before) in &sa {
        let Some(after) = sb.get(path) else { continue };
        if before == after {
            continue;
        }
        streams_changed += 1;
        let Some(name) = path.strip_prefix('/').and_then(|p| p.strip_suffix("/Data")).filter(|n| !n.contains('/')) else {
            raw_streams += 1;
            continue;
        };
        let (da, db) = (Data::decode(name, before), Data::decode(name, after));
        before_records += da.record_count();
        after_records += db.record_count();
        macro_rules! records {
            ($x:expr, $y:expr) => {{
                records_changed += $x.items.iter().zip(&$y.items).filter(|(l, r)| l.raw() != r.raw()).count() + $x.items.len().abs_diff($y.items.len());
                tails_changed += usize::from($x.tail != $y.tail);
            }};
        }
        match (&da, &db) {
            (Data::Tracks(x), Data::Tracks(y)) => records!(x, y),
            (Data::Arcs(x), Data::Arcs(y)) => records!(x, y),
            (Data::Vias(x), Data::Vias(y)) => records!(x, y),
            (Data::Pads(x), Data::Pads(y)) => records!(x, y),
            (Data::Fills(x), Data::Fills(y)) => records!(x, y),
            (Data::Texts(x), Data::Texts(y)) => records!(x, y),
            (Data::Regions(x), Data::Regions(y)) => records!(x, y),
            (Data::Bodies(x), Data::Bodies(y)) => records!(x, y),
            (Data::WideStrings(x), Data::WideStrings(y)) => records!(x, y),
            (Data::Models(x), Data::Models(y)) => records!(x, y),
            (Data::Rules(x), Data::Rules(y)) => records!(x, y),
            (Data::Props(x), Data::Props(y)) => records!(x, y),
            (Data::UnionNames(_), Data::UnionNames(_)) => records_changed += usize::from(da.encode() != db.encode()),
            _ => raw_streams += 1,
        }
    }
    let storages_same = a.storages.iter().collect::<HashSet<_>>() == b.storages.iter().collect::<HashSet<_>>();
    let kind = if missing == 0 && extra == 0 && streams_changed == 0 && storages_same { "container-only" } else { "stream/record differences" };
    let storages = format!("storages {} vs {}", a.storages.len(), b.storages.len());
    let stream_counts = format!("streams {} vs {} (missing {missing}, extra {extra}, changed {streams_changed}, raw-only {raw_streams})", sa.len(), sb.len());
    let record_counts = format!("records {before_records} vs {after_records} (changed {records_changed}, tails changed {tails_changed})");
    format!("{lengths}; {counts}; {kind}; {storages}; {stream_counts}; {record_counts}")
}

fn oak_patterns(b: &Board, d: &PcbDoc) -> (usize, usize) {
    let items: HashMap<Id, &Item> = b.items.iter().map(|i| (i.id, &**i)).collect();
    let mut seen = HashSet::new();
    let mut origins = HashSet::new();
    let mut counts = [0usize; 2];
    for t in &b.tunings {
        let o = t.origin.as_ref().expect("a pattern has no origin");
        assert_eq!(o.stream, "SmartUnions", "a pattern is not from SmartUnions");
        assert!(origins.insert((o.file.clone(), o.index)), "a pattern origin is repeated");
        let rec = d.smart_unions().get(o.index as usize).expect("a pattern has no union record");
        let union: u32 = rec.get("UNIONINDEX").and_then(|v| v.trim().parse().ok()).expect("a pattern record has no union");
        let lanes = match rec.get_i64("UNIONTYPE") {
            Some(4) => 1,
            Some(8) => 2,
            _ => panic!("a pattern record is not single or pair"),
        };
        assert_eq!(t.lanes.len(), lanes, "a pattern's lane count");
        counts[lanes - 1] += 1;
        assert!(t.lanes.iter().all(|l| !l.base.is_empty() && !l.members.is_empty()), "a pattern lane is empty");
        assert!(t.fits(&items), "a pattern does not fit its copper");
        let mut got = vec![];
        for m in t.members() {
            assert!(seen.insert(m), "a pattern member is in more than one place");
            let mo = items.get(&m).copied().and_then(|i| i.origin.as_ref()).expect("a pattern member has no origin");
            got.push((mo.stream.clone(), mo.index));
        }
        got.sort();
        let mut want: Vec<(String, u32)> = d.tracks().iter().enumerate().filter_map(|(i, r)| (r.component().is_none() && r.union_index() == union).then(|| ("Tracks6".to_string(), i as u32))).chain(d.arcs().iter().enumerate().filter_map(|(i, r)| (r.component().is_none() && r.union_index() == union).then(|| ("Arcs6".to_string(), i as u32)))).collect();
        want.sort();
        assert!(got == want, "a pattern has missing or extra members");
    }
    (counts[0], counts[1])
}

#[test]
fn public_oak_tuning() {
    let Some(src) = public_fixture() else {
        coppercraft_skips::skip("public_oak_tuning", "the public OAK-D board (oak-d/BW1098OAK.PcbDoc in COPPERCRAFT_BENCH or ~/.cache/coppercraft-bench)");
        return;
    };
    let original = std::fs::read(&src).unwrap();
    let source = PcbDoc::from_bytes(&original).unwrap();
    let temp = scratch("oak");
    let dir = temp.path().to_path_buf();
    let scratch_file = dir.join("BW1098OAK.PcbDoc");
    std::fs::write(&scratch_file, &original).unwrap();
    let f = Files(scratch_file, temp);
    let got = import(&f.0).unwrap();
    let said = got.warnings.iter().filter(|w| w.contains("length tuning")).count();
    assert_eq!(said, 0, "length tuning import warnings");
    let p = got.project;
    let b = &p.boards[0];
    let counts = oak_patterns(b, &source);
    assert_eq!(counts, (22, 8), "imported single and pair patterns");
    let raw_counts = |d: &PcbDoc| {
        let one = d.smart_unions().iter().filter(|r| r.get_i64("UNIONTYPE") == Some(4)).count();
        let two = d.smart_unions().iter().filter(|r| r.get_i64("UNIONTYPE") == Some(8)).count();
        (one, two)
    };
    assert_eq!(raw_counts(&source), counts, "pattern records");
    let (files, _) = render(&p, &f.0).unwrap();
    assert_eq!(files.len(), 1, "files written for one board");
    let untouched = &files[0].1;
    assert!(untouched == &original, "an untouched board is not written back byte for byte");
    let back_doc = PcbDoc::from_bytes(untouched).unwrap();
    assert!(raw_copper(&back_doc) == raw_copper(&source), "untouched raw copper changed");
    let u_dir = dir.join("untouched");
    std::fs::create_dir_all(&u_dir).unwrap();
    let u_file = u_dir.join("BW1098OAK.PcbDoc");
    std::fs::write(&u_file, untouched).unwrap();
    let u = import(&u_file).unwrap();
    assert_eq!(u.warnings.iter().filter(|w| w.contains("length tuning")).count(), 0, "untouched reimport tuning warnings");
    let ub = &u.project.boards[0];
    assert_eq!(oak_patterns(ub, &back_doc), counts, "untouched reimported patterns");
    assert!(copper(ub) == copper(b), "untouched reimport copper changed");
    for lanes in [1usize, 2usize] {
        let mut e = coppercraft_engine::session();
        e.project = p.clone();
        let was = e.project.boards[0].clone();
        let target = was.tunings.iter().find(|t| t.lanes.len() == lanes).expect("a pattern of each kind");
        let target_id = target.id;
        let target_origin = target.origin.clone();
        let old_tol = target.settings.tolerance;
        let new_tol = if old_tol == 127_000 { 152_400 } else { 127_000 };
        let ask = if new_tol == 127_000 { "5mil" } else { "6mil" };
        let r = e.run("pcb.tuning.set", json!({"id": target_id.0, "tolerance": ask})).unwrap();
        assert_eq!(r["redrawn"], json!(false), "a tolerance-only edit redrew");
        let mut want = target.settings.clone();
        want.tolerance = new_tol;
        let now = e.project.boards[0].tuning(target_id).expect("the edited pattern");
        assert!(now.settings == want, "a tolerance-only edit changed more settings");
        assert!(now.origin == target_origin && now.lanes == target.lanes, "a tolerance-only edit changed pattern links");
        let others = |b: &Board| b.tunings.iter().filter(|t| t.id != target_id).cloned().collect::<Vec<_>>();
        assert!(others(&e.project.boards[0]) == others(&was), "a tolerance-only edit changed other patterns");
        assert!(e.project.boards[0].items.iter().map(|i| &**i).collect::<Vec<_>>() == was.items.iter().map(|i| &**i).collect::<Vec<_>>(), "a tolerance-only edit changed copper");
        let (d, report) = write(&e.project, &f);
        assert_eq!(report.changed.get("SmartUnions"), Some(&1), "changed tuning records");
        assert_eq!(report.deleted.get("SmartUnions"), None, "deleted tuning records");
        assert_eq!(report.warnings.iter().filter(|w| w.contains("length tuning")).count(), 0, "writeback tuning warnings");
        assert!(raw_copper(&d) == raw_copper(&source), "writeback changed original copper");
        assert_eq!(d.smart_unions().len(), source.smart_unions().len(), "union record count");
        assert!(d.union_names() == source.union_names(), "union names changed");
        let target_index = target_origin.as_ref().expect("the target origin").index as usize;
        for (i, (before, after)) in source.smart_unions().iter().zip(d.smart_unions()).enumerate() {
            if i == target_index {
                let rest = |r: &PropRecord| r.pairs().into_iter().filter(|(k, _)| k != "TOLERANCE").collect::<Vec<_>>();
                assert!(rest(after) == rest(before), "the changed record differs outside its tolerance");
                assert!(after.get("TOLERANCE") != before.get("TOLERANCE"), "the tolerance was not written");
            } else {
                assert!(after.raw() == before.raw(), "another union record changed");
            }
        }
        let case_dir = dir.join(format!("case-{lanes}"));
        std::fs::create_dir_all(&case_dir).unwrap();
        let case_file = case_dir.join("BW1098OAK.PcbDoc");
        std::fs::write(&case_file, d.to_bytes().unwrap()).unwrap();
        let back = import(&case_file).unwrap();
        assert_eq!(back.warnings.iter().filter(|w| w.contains("length tuning")).count(), 0, "reimport tuning warnings");
        let again = back.project;
        let again_b = &again.boards[0];
        assert_eq!(oak_patterns(again_b, &d), counts, "reimported patterns");
        assert!(copper(again_b) == copper(&was), "reimport copper changed");
        for t in &was.tunings {
            let now = again_b.tunings.iter().find(|x| same_origin(&x.origin, &t.origin)).expect("a pattern after reimport");
            let mut want = t.settings.clone();
            if t.id == target_id {
                want.tolerance = new_tol;
            }
            assert!(now.settings == want, "reimported settings");
            assert!(now.lanes.len() == t.lanes.len() && now.lanes.iter().zip(&t.lanes).all(|(a, b)| a.base == b.base && a.members.len() == b.members.len()), "reimported pattern lanes");
        }
        let mut e2 = coppercraft_engine::session();
        e2.project = again;
        let before = e2.project.boards[0].clone();
        let t2 = before.tunings.iter().find(|t| same_origin(&t.origin, &target_origin)).expect("the reimported target");
        let target2 = t2.id;
        let next = if new_tol == 127_000 { 152_400 } else { 127_000 };
        let ask2 = if next == 127_000 { "5mil" } else { "6mil" };
        let r = e2.run("pcb.tuning.set", json!({"id": target2.0, "tolerance": ask2})).unwrap();
        assert_eq!(r["redrawn"], json!(false), "a reimported tolerance-only edit redrew");
        let mut want = t2.settings.clone();
        want.tolerance = next;
        let now = e2.project.boards[0].tuning(target2).expect("the reimported edited pattern");
        assert!(now.settings == want, "a reimported tolerance-only edit changed more settings");
        assert!(same_origin(&now.origin, &target_origin) && now.lanes == t2.lanes, "a reimported tolerance-only edit changed pattern links");
        let others = |b: &Board| b.tunings.iter().filter(|t| t.id != target2).cloned().collect::<Vec<_>>();
        assert!(others(&e2.project.boards[0]) == others(&before), "a reimported tolerance-only edit changed other patterns");
        assert!(e2.project.boards[0].items.iter().map(|i| &**i).collect::<Vec<_>>() == before.items.iter().map(|i| &**i).collect::<Vec<_>>(), "a reimported tolerance-only edit changed copper");
        assert_eq!(oak_patterns(&e2.project.boards[0], &d), counts, "reimported edited patterns");
    }
    // A pattern's old bumps show the room there is. Lowering its bump height redraws the copper
    // (the old bumps stay only when it rises), keeps the clearances, and its record lists have the
    // shape this writer rebuilds, so the record and every lane stay editable. Clip-free patterns
    // are tried first so no target has to be missed.
    let clearance = |b: &Board| coppercraft_drc::check(b).into_iter().filter(|v| matches!(v.kind, coppercraft_drc::Kind::Clearance | coppercraft_drc::Kind::Short)).count();
    let before_clearance = clearance(&p.boards[0]);
    for lanes in [1usize, 2usize] {
        let was = p.boards[0].clone();
        let candidates: Vec<&coppercraft_model::tuning::Tuning> = was.tunings.iter().filter(|t| t.lanes.len() == lanes && t.settings.amplitude > 25_400).collect();
        let mut picked = None;
        for clip in [false, true] {
            for t in candidates.iter().copied().filter(|t| t.settings.clip == clip) {
                let mut trial = coppercraft_engine::session();
                trial.project = p.clone();
                let new_amplitude = t.settings.amplitude - 25_400;
                if let Ok(r) = trial.run("pcb.tuning.set", json!({"id": t.id.0, "amplitude": format!("{new_amplitude}nm")})) {
                    if r["redrawn"] == json!(true) && r["bumps"].as_u64().unwrap_or(0) > 0 {
                        picked = Some((trial, t.id, new_amplitude, (*t).clone(), r));
                        break;
                    }
                }
            }
            if picked.is_some() {
                break;
            }
        }
        let Some((e, target_id, new_amplitude, target, r)) = picked else {
            panic!("no {lanes}-lane pattern with a bump height above 1 mil could have its height lowered");
        };
        let target_origin = target.origin.clone().expect("the target origin");
        let old = target.settings.clone();
        let before_faults = clearance_faults(&p.boards[0], &target);
        assert_eq!(r["redrawn"], json!(true), "{lanes}-lane: a bump-height change did not redraw: {r}");
        assert!(r["bumps"].as_u64().unwrap() > 0, "{lanes}-lane: a bump-height change drew no bumps: {r}");
        let mut want = old.clone();
        want.amplitude = new_amplitude;
        let edited_board = &e.project.boards[0];
        let now = edited_board.tuning(target_id).expect("the redrawn pattern");
        assert!(now.settings == want, "{lanes}-lane: a bump-height change changed more settings");
        assert!(now.origin.as_ref() == Some(&target_origin) && now.lanes.len() == target.lanes.len(), "{lanes}-lane: a bump-height change changed pattern links");
        let others = |b: &Board| b.tunings.iter().filter(|t| t.id != target_id).cloned().collect::<Vec<_>>();
        assert!(others(edited_board) == others(&was), "{lanes}-lane: a bump-height change changed other patterns");
        assert!(clearance(edited_board) <= before_clearance, "{lanes}-lane: a bump-height change added a clearance fault");
        let edit_faults = clearance_faults(edited_board, now);
        let added = new_faults(&before_faults, &edit_faults);
        assert!(added.is_empty(), "{lanes}-lane: a bump-height change added a clearance or short fault on its lanes: {added:?}");
        // Every lane of the pattern is drawn again, not just one of a pair.
        let differs = |a: &[Kind], b: &[Kind]| -> bool {
            if a.len() != b.len() {
                return true;
            }
            let mut left = a.to_vec();
            for k in b {
                let Some(i) = left.iter().position(|x| same_shape(x, k)) else { return true };
                left.remove(i);
            }
            false
        };
        let lane_shapes = |b: &Board, t: &coppercraft_model::tuning::Tuning, k: usize| -> Vec<Kind> { b.lane_items(&t.lanes[k]).map(|i| i.kind.clone()).collect() };
        for k in 0..lanes {
            assert!(differs(&lane_shapes(edited_board, now, k), &lane_shapes(&was, &target, k)), "{lanes}-lane: a bump-height change left lane {k} geometry the same");
        }
        let (d, report) = write(&e.project, &f);
        assert_eq!(report.changed.get("SmartUnions"), Some(&1), "{lanes}-lane: changed tuning records after bump-height change");
        assert_eq!(report.deleted.get("SmartUnions"), None, "{lanes}-lane: deleted tuning records after bump-height change");
        assert_eq!(report.warnings.iter().filter(|w| w.contains("length tuning")).count(), 0, "{lanes}-lane: writeback tuning warnings after bump-height change");
        let target_index = target_origin.index as usize;
        let target_union: u32 = source.smart_unions()[target_index].get("UNIONINDEX").and_then(|v| v.trim().parse().ok()).expect("the target union");
        let without = |d: &PcbDoc, union: u32| -> Vec<Vec<u8>> {
            let mut out: Vec<Vec<u8>> = d.tracks().iter().filter(|t| t.union_index() != union).map(|r| r.raw().to_vec()).collect();
            out.extend(d.arcs().iter().filter(|a| a.union_index() != union).map(|r| r.raw().to_vec()));
            out.extend(raw_records(d.vias()));
            out.extend(raw_records(d.pads()));
            out.extend(raw_records(d.fills()));
            out.extend(raw_records(d.regions()));
            out.extend(raw_records(d.shape_regions()));
            out.extend(raw_records(d.board_regions()));
            out
        };
        assert!(without(&d, target_union) == without(&source, target_union), "{lanes}-lane: writeback changed copper outside the edited pattern");
        assert_eq!(d.smart_unions().len(), source.smart_unions().len(), "{lanes}-lane: union record count after bump-height change");
        assert!(d.union_names() == source.union_names(), "{lanes}-lane: union names changed after bump-height change");
        for (i, (before, after)) in source.smart_unions().iter().zip(d.smart_unions()).enumerate() {
            if i == target_index {
                let geometry = |k: &str| k.starts_with("LINE") || k.starts_with("ACCLIST");
                let rest = |r: &PropRecord| r.pairs().into_iter().filter(|(k, _)| k != "AMPLITUDE" && !geometry(k)).collect::<Vec<_>>();
                assert!(rest(after) == rest(before), "{lanes}-lane: the redrawn record differs outside its amplitude and geometry");
                assert!(after.get("AMPLITUDE") != before.get("AMPLITUDE"), "{lanes}-lane: the amplitude was not written");
                for list in ["ACCLIST", "ACCLISTOTHER"].into_iter().take(lanes) {
                    let listed = |r: &PropRecord| -> Vec<(String, String)> {
                        r.pairs().into_iter().filter(|(k, _)| if list == "ACCLIST" { k.starts_with(list) && !k.starts_with("ACCLISTOTHER") } else { k.starts_with(list) }).collect()
                    };
                    assert!(listed(after) != listed(before), "{lanes}-lane: the {list} geometry was not written");
                }
            } else {
                assert!(after.raw() == before.raw(), "{lanes}-lane: another union record changed after bump-height change");
            }
        }
        let case_dir = dir.join(format!("case-geometry-{lanes}"));
        std::fs::create_dir_all(&case_dir).unwrap();
        let case_file = case_dir.join("BW1098OAK.PcbDoc");
        let emitted = d.to_bytes().unwrap();
        std::fs::write(&case_file, &emitted).unwrap();
        let back = import(&case_file).unwrap();
        assert_eq!(back.warnings.iter().filter(|w| w.contains("length tuning")).count(), 0, "{lanes}-lane: reimport tuning warnings after bump-height change");
        let again = back.project;
        // The file keeps the fill Altium poured, so a polygon the new bumps reach is named for a repour.
        // Every fault there is has to be with one of those, and none may be left once it is poured again.
        let again_b = &again.boards[0];
        let asked: String = report.warnings.iter().filter(|w| w.contains("repour in Altium")).map(String::as_str).collect();
        for v in coppercraft_drc::check(again_b).iter().filter(|v| matches!(v.kind, coppercraft_drc::Kind::Clearance | coppercraft_drc::Kind::Short)) {
            let poured = |r: &coppercraft_drc::ItemRef| matches!(r, coppercraft_drc::ItemRef::Item(id) if again_b.items.iter().any(|i| i.id == *id && matches!(&i.kind, Kind::Pour(p) if asked.contains(&p.name))));
            assert!(v.items.iter().any(poured), "{lanes}-lane: a fault that no repour was asked for: {}", v.message);
        }
        let mut poured = coppercraft_engine::session();
        poured.project = again;
        poured.run("pcb.pour.repour", json!({"board": 0})).unwrap();
        let again = poured.project;
        let again_b = &again.boards[0];
        assert!(clearance(again_b) <= before_clearance, "{lanes}-lane: reimport after a bump-height change added a clearance fault");
        assert_eq!(oak_patterns(again_b, &d), counts, "{lanes}-lane: reimported patterns after bump-height change");
        let edited = &e.project.boards[0];
        let edited_target = edited.tuning(target_id).expect("the edited target");
        let back_target = again_b.tunings.iter().find(|x| same_origin(&x.origin, &Some(target_origin.clone()))).expect("the reimported target");
        let reimport_faults = clearance_faults(again_b, back_target);
        let added = new_faults(&before_faults, &reimport_faults);
        assert!(added.is_empty(), "{lanes}-lane: reimport after a bump-height change added a clearance or short fault on its lanes: {added:?}");
        let added = new_faults(&edit_faults, &reimport_faults);
        assert!(added.is_empty(), "{lanes}-lane: reimport after a bump-height change added a clearance or short fault its edited lanes did not have: {added:?}");
        let lane_copper = |b: &Board, t: &coppercraft_model::tuning::Tuning, k: usize| -> Vec<(Option<NetId>, Kind)> { b.lane_items(&t.lanes[k]).map(|i| (i.net, i.kind.clone())).collect() };
        for k in 0..lanes {
            let mut want_copper = lane_copper(edited, edited_target, k);
            let got_copper = lane_copper(again_b, back_target, k);
            assert_eq!(want_copper.len(), got_copper.len(), "{lanes}-lane: reimported bump-height copper count for lane {k}");
            for (net, kind) in got_copper {
                let at = want_copper.iter().position(|(n, k)| *n == net && same_shape(k, &kind)).expect("reimported bump-height copper differs");
                want_copper.remove(at);
            }
            assert!(want_copper.is_empty(), "{lanes}-lane: reimported bump-height copper differs for lane {k}");
        }
        for t in &was.tunings {
            let was_now = edited.tunings.iter().find(|x| same_origin(&x.origin, &t.origin)).expect("the edited pattern");
            let now = again_b.tunings.iter().find(|x| same_origin(&x.origin, &t.origin)).expect("a pattern after reimport of a bump-height change");
            assert!(now.settings == was_now.settings, "{lanes}-lane: reimported settings after bump-height change");
            assert!(now.lanes.len() == was_now.lanes.len() && now.lanes.iter().zip(&was_now.lanes).all(|(a, b)| a.members.len() == b.members.len()), "{lanes}-lane: reimported pattern lanes after bump-height change");
        }
        let (again_files, again_report) = render(&again, &case_file).unwrap();
        assert_eq!(again_files.len(), 1, "{lanes}-lane: files written for one reimported board");
        assert!(again_files[0].1 == emitted, "{lanes}-lane: a reimported bump-height board is not written back byte for byte: {}", mismatch_counts(&emitted, &again_files[0].1, &again_report));
        assert_eq!(again_report.deleted.len(), 0, "{lanes}-lane: a reimported bump-height board deletes records");
        // The reimported pattern is still an editable pattern, not plain tracks.
        let mut e2 = coppercraft_engine::session();
        e2.project = again;
        let before_edit = e2.project.boards[0].clone();
        let reimported = before_edit.tunings.iter().find(|x| same_origin(&x.origin, &Some(target_origin.clone()))).expect("the reimported target pattern");
        let next_tol = if reimported.settings.tolerance == 127_000 { 152_400 } else { 127_000 };
        let ask = if next_tol == 127_000 { "5mil" } else { "6mil" };
        let r = e2.run("pcb.tuning.set", json!({"id": reimported.id.0, "tolerance": ask})).unwrap();
        assert_eq!(r["redrawn"], json!(false), "{lanes}-lane: a reimported bump-height pattern could not be edited: {r}");
        let mut want = reimported.settings.clone();
        want.tolerance = next_tol;
        let now = e2.project.boards[0].tuning(reimported.id).expect("the reimported edited pattern");
        assert!(now.settings == want, "{lanes}-lane: a reimported bump-height edit changed more settings");
        assert!(same_origin(&now.origin, &Some(target_origin.clone())) && now.lanes.len() == reimported.lanes.len(), "{lanes}-lane: a reimported bump-height edit changed pattern links");
        assert!(copper(&e2.project.boards[0]) == copper(&before_edit), "{lanes}-lane: a reimported bump-height edit changed copper");
        assert_eq!(oak_patterns(&e2.project.boards[0], &d), counts, "{lanes}-lane: reimported edited patterns after bump-height change");
    }
    eprintln!("public OAK-D tuning: {} single and {} pair patterns; untouched write/read copper unchanged; tolerance edits on one each kept copper and all {} patterns; single and pair patterns lowered their bump heights, kept their records, clearances and both lanes, and reimported as editable patterns", counts.0, counts.1, counts.0 + counts.1);
}

/// The tracks and arcs of `net`, and its length.
fn routed(b: &Board, net: &str) -> (Vec<Kind>, i64) {
    let n = NetId(b.nets.iter().position(|n| n.name == net).unwrap_or_else(|| panic!("no net {net}")) as u32);
    let kinds = b.items.iter().filter(|i| i.net == Some(n) && matches!(i.kind, Kind::Track { .. } | Kind::Arc { .. })).map(|i| i.kind.clone()).collect();
    (kinds, coppercraft_drc::net_length(b, n))
}

/// A new trombone, on one net and on a pair, reaches a new Altium file as the same copper.
#[test]
fn new_trombones_reach_a_new_altium_file_as_the_same_copper() {
    let mut e = coppercraft_engine::session();
    e.run("pcb.board.add", json!({"name": "B"})).unwrap();
    let mut line = |net: &str, y: f64| {
        for x in [0.0, 30.0] {
            e.run("pcb.place.pad", json!({"name": format!("{net}{x}"), "at": [format!("{x}mm"), format!("{y}mm")], "size": ["0.25mm", "0.25mm"], "shape": "round", "net": net})).unwrap();
        }
        e.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["0mm", format!("{y}mm")], ["30mm", format!("{y}mm")]], "width": "0.2mm", "net": net})).unwrap();
        e.project.boards[0].items.last().unwrap().id.0
    };
    let (one, two) = (line("SIG", 0.0), line("D_P", 10.0));
    line("D_N", 10.4);
    for ask in [json!({"item": one, "target": "45mm", "style": "trombone"}), json!({"item": two, "pair": "D", "target": "45mm", "style": "trombone"})] {
        e.run("pcb.route.tune_length", ask.clone()).unwrap_or_else(|why| panic!("{ask}: {why}"));
    }
    let b = e.project.boards[0].clone();
    assert_eq!(b.tunings.iter().map(|t| (t.settings.style, t.lanes.len())).collect::<Vec<_>>(), [(TuningStyle::Trombone, 1), (TuningStyle::Trombone, 2)]);
    let dir = scratch("new-trombone");
    coppercraft_altium_import::writeback::export_new(&e.project, dir.path()).unwrap();
    let (back, said) = read(&Files(dir.path().join("B.PcbDoc"), dir));
    assert!(said.is_empty(), "{said:?}");
    for net in ["SIG", "D_P", "D_N"] {
        let ((want, was), (got, is)) = (routed(&b, net), routed(&back.boards[0], net));
        assert!(want.iter().any(|k| matches!(k, Kind::Arc { .. })) && (was - 45_000_000).abs() < 100_000, "{net}: {was}");
        assert_eq!(got.len(), want.len(), "{net}");
        let mut left = got;
        for k in want {
            let at = left.iter().position(|g| same_shape(&k, g)).unwrap_or_else(|| panic!("{net}: {k:?} is not in the file"));
            left.swap_remove(at);
        }
        assert!((was - is).abs() < 1000, "{net}: {was} and {is}");
    }
}

/// The run of [`board`]'s SIG made 1000 mil long, with its record a trombone's.
fn long_trombone(name: &str) -> Files {
    board(name, |d| {
        let end = d.tracks_mut().iter_mut().find(|t| t.union_index() == SIG && t.x2() == 60 * MIL).unwrap();
        end.set_x2(1000 * MIL);
        let at = d.smart_unions().iter().position(|r| r.get("UNIONINDEX").as_deref() == Some("7")).unwrap();
        let mut rec = d.smart_unions()[at].clone();
        for (key, value) in [("MODE", "1"), ("LINE0.X2", "1000mil"), ("ACCLIST2X2", "1000mil")] {
            rec.set(key, value);
        }
        d.smart_unions_mut()[at] = rec;
    })
}

/// An imported trombone given a new size is written over its file as edited: with its record where
/// that holds the settings, and as plain tracks with a warning where it does not (size Auto).
#[test]
fn an_imported_trombone_given_a_new_size_is_written_back_as_edited() {
    for auto in [false, true] {
        let f = long_trombone(if auto { "trombone-auto" } else { "trombone-manual" });
        let (p, said) = read(&f);
        assert!(said.is_empty(), "{said:?}");
        let mut e = coppercraft_engine::session();
        e.project = p;
        let t = &e.project.boards[0].tunings[0];
        assert_eq!((t.settings.style, t.settings.size), (TuningStyle::Trombone, TuningSize::Manual));
        let id = t.id.0;
        let mut ask = json!({"id": id, "amplitude": "40mil", "space": "10mil", "target": "2000mil"});
        let r = e.run("pcb.tuning.set", ask.clone()).unwrap_or_else(|why| panic!("{why}"));
        assert_eq!(r["redrawn"], json!(true), "{r}");
        if auto {
            ask = json!({"id": id, "size": "auto"});
            e.run("pcb.tuning.set", ask).unwrap_or_else(|why| panic!("{why}"));
        }
        let now = e.project.boards[0].clone();
        assert!((routed(&now, "SIG").1 - 2000 * 25_400).abs() < 100_000, "{}", routed(&now, "SIG").1);
        let (d, report) = write(&e.project, &f);
        let warned = report.warnings.iter().filter(|w| w.contains("length tuning") && w.contains("SIG")).count();
        assert_eq!((warned, report.deleted.get("SmartUnions").copied()), if auto { (1, Some(1)) } else { (0, None) }, "{:?}", report.warnings);
        std::fs::write(&f.0, d.to_bytes().unwrap()).unwrap();
        let (again, said) = read(&f);
        assert!(said.is_empty(), "{said:?}");
        let b = &again.boards[0];
        let ((want, was), (got, is)) = (routed(&now, "SIG"), routed(b, "SIG"));
        assert_eq!(got.len(), want.len());
        assert!(want.iter().all(|k| got.iter().any(|g| same_shape(k, g))) && (was - is).abs() < 1000, "{was} and {is}");
        assert_eq!(b.tunings.len(), if auto { 1 } else { 2 });
        if !auto {
            assert_eq!(b.tunings[0].settings, now.tunings[0].settings);
        }
    }
}
