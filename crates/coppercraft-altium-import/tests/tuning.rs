//! Length tuning patterns of an Altium board: read with the copper left alone, and gone from the
//! file when they were changed here. Hand-made files only.

use coppercraft_altium::ole::Compound;
use coppercraft_altium::pcb::{Data, PcbDoc, Primitive, PropRecord, Record, UnionNames, build};
use coppercraft_altium_import::writeback::{Report, render};
use coppercraft_altium_import::{TUNING_REV, import};
use coppercraft_model::geom::pt;
use coppercraft_model::pcb::{Board, Item, Kind, Layer, Net, NetId};
use coppercraft_model::tuning::{TargetFrom, TuningCorners, TuningStyle};
use coppercraft_model::{Id, Project};
use serde_json::json;
use std::path::PathBuf;

const MIL: i32 = 10_000;
/// The union index of the pattern on SIG, and of the one on the pair.
const SIG: u32 = 7;
const PAIR: u32 = 9;

struct Files(PathBuf);

impl Drop for Files {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
    }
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
    let dir = std::env::temp_dir().join(format!("coppercraft-tuning-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("Board.PcbDoc");
    c.write(&src).unwrap();
    Files(src)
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
    assert_eq!(e.undo().as_deref(), Some("Length Tuning Properties"));
    assert_eq!(e.project.boards[0], before);
    assert_eq!(e.redo().as_deref(), Some("Length Tuning Properties"));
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
