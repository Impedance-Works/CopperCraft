//! Ratsnest lines, from-tos, length tuning and violations stay on their own nets when nets are
//! deleted, renamed or reordered. Hand-made files only.

use coppercraft_altium::ole::{Compound, Stream};
use coppercraft_altium::pcb::{Data, PcbDoc, PropRecord, Primitive, Record, build};
use coppercraft_altium_import::import;
use coppercraft_altium_import::writeback::{render, render_new};
use coppercraft_model::pcb::{Net, NetId};
use std::path::PathBuf;

fn framed(payload: &[u8]) -> Vec<u8> {
    [&(payload.len() as u32).to_le_bytes()[..], payload].concat()
}

/// UTF-16 with its end, as Altium keeps names in these streams.
fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

/// A ratsnest line on net `net`.
fn line(net: u16) -> Vec<u8> {
    let mut d = vec![75, 0x0C, 0];
    d.extend(net.to_le_bytes());
    d.extend([0xFF; 8]);
    [0, 0, i32::from(net) * 1000, 5000].iter().for_each(|v: &i32| d.extend(v.to_le_bytes()));
    framed(&d)
}

/// GND, VCC and SIG with a track each, and `extra` streams beside the ones that refer to them.
fn board(name: &str, extra: &[(&str, Vec<u8>)]) -> PathBuf {
    const NETS: [&str; 3] = ["GND", "VCC", "SIG"];
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NAME", "Top Layer")]));
    for (k, net) in NETS.into_iter().enumerate() {
        doc.nets_mut().push(PropRecord::from_pairs(&[("NAME", net)]));
        let mut t = build::track();
        t.set_net(Some(k as u16));
        t.set_y1(k as i32 * 1_000_000);
        t.set_y2(k as i32 * 1_000_000);
        t.set_x2(500_000);
        t.set_width(100_000);
        doc.tracks_mut().push(t);
    }
    let each = |f: &dyn Fn(&str) -> PropRecord| NETS.iter().flat_map(|n| f(n).raw().to_vec()).collect::<Vec<u8>>();
    let marks = [["0", "1"], ["1", "2"], ["2", "1"]].iter().flat_map(|[a, b]| PropRecord::from_pairs(&[("RULEINDEX", "0"), ("PRIM1ID", "Net"), ("PRIM1INDEX", a), ("PRIM2ID", "Net"), ("PRIM2INDEX", b)]).raw().to_vec()).collect();
    let mut c = doc.to_compound();
    let own = [
        ("Connections6", [0, 1, 2, 1].into_iter().flat_map(line).collect()),
        ("FromTos6", each(&|n| PropRecord::from_pairs(&[("FROM", "R1-1"), ("TO", "R2-1"), ("NET", n)]))),
        ("SmartUnions", each(&|n| PropRecord::from_pairs(&[("UNIONTYPE", "4"), ("NETNAME", n), ("TUNEDOBJECT", n)]))),
        ("TMatchedNetLengthsViolation", marks),
        ("LayerKindMapping", [framed(&wide("1.0")), vec![1, 0, 0, 0, 72, 0, 0, 0, 12, 0, 0, 0]].concat()),
        ("UnionNames", [vec![1, 0, 0, 0, 3, 0, 0, 0], framed(&wide("Unions"))].concat()),
        ("PadViaLibraryCache", [framed(b"|PADVIALIBRARY.LIBRARYNAME=<Local>\0"), vec![3], framed(b"|TEMPLATE.TEMPLATENAME=v40h20\0")].concat()),
        ("ConstraintManager", framed(&wide("eNoDAAAAAAE="))),
    ];
    for (name, data) in own.into_iter().filter(|(n, _)| !extra.iter().any(|x| x.0 == *n)).chain(extra.iter().cloned()) {
        c.storages.push(format!("/{name}"));
        c.streams.push(Stream { path: format!("/{name}/Data"), data });
    }
    let dir = std::env::temp_dir().join(format!("coppercraft-net-references-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("Board.PcbDoc");
    c.write(&src).unwrap();
    src
}

/// The board with this net table, as (old net, name), written back.
fn edited(src: &PathBuf, table: &[(u32, &str)]) -> Result<PcbDoc, String> {
    let mut p = import(src).unwrap().project;
    let b = &mut *p.boards[0];
    for i in &mut b.items {
        i.net = i.net.and_then(|n| table.iter().position(|t| t.0 == n.0)).map(|k| NetId(k as u32));
    }
    b.nets = table.iter().map(|t| Net { name: t.1.into() }).collect();
    let done = render(&p, src).map(|(files, _)| PcbDoc::from_bytes(&files[0].1).unwrap()).map_err(|e| e.to_string());
    std::fs::remove_dir_all(src.parent().unwrap()).unwrap();
    done
}

fn records<'a>(d: &'a PcbDoc, stream: &str) -> &'a [PropRecord] {
    let Some(Data::Props(r)) = d.streams.get(stream) else { panic!("no {stream}") };
    &r.items
}

/// (net, far end) of each ratsnest line, the net of each from-to and tuning, and the nets of each violation.
type Named = (Vec<(String, i32)>, Vec<String>, Vec<String>, Vec<[String; 2]>);

fn named(d: &PcbDoc) -> Named {
    let net = |k: usize| d.nets()[k].get("NAME").unwrap();
    let lines = records(d, "Connections6").iter().map(|r| (net(usize::from(u16::from_le_bytes([r.raw()[7], r.raw()[8]]))), i32::from_le_bytes(r.raw()[25..29].try_into().unwrap()) / 1000)).collect();
    let text = |s: &str, k: &str| records(d, s).iter().map(|r| r.get(k).unwrap()).collect::<Vec<_>>();
    assert_eq!(text("SmartUnions", "NETNAME"), text("SmartUnions", "TUNEDOBJECT"));
    let marks = records(d, "TMatchedNetLengthsViolation").iter().map(|r| ["PRIM1INDEX", "PRIM2INDEX"].map(|k| net(r.get_i64(k).unwrap() as usize))).collect();
    (lines, text("FromTos6", "NET"), text("SmartUnions", "NETNAME"), marks)
}

fn s<const N: usize>(names: [&str; N]) -> [String; N] {
    names.map(String::from)
}

#[test]
fn everything_on_a_net_follows_it() {
    let d = edited(&board("delete", &[]), &[(2, "SIG"), (1, "3V3")]).unwrap();
    let (lines, from_tos, tuned, marks) = named(&d);
    assert_eq!(lines, [("3V3".to_string(), 1), ("SIG".into(), 2), ("3V3".into(), 1)], "the lines of the deleted net are gone");
    assert_eq!(from_tos, s(["3V3", "SIG"]));
    assert_eq!(tuned[1..], s(["3V3", "SIG"]));
    assert_eq!(marks, [s(["3V3", "SIG"]), s(["SIG", "3V3"])], "a violation of the deleted net is gone");
}

/// A rename alone moves no net number, but the names must follow.
#[test]
fn names_follow_a_rename_in_place() {
    let d = edited(&board("rename", &[]), &[(0, "GND"), (1, "3V3"), (2, "SIG")]).unwrap();
    let (lines, from_tos, tuned, marks) = named(&d);
    assert_eq!((lines.len(), marks.len()), (4, 3));
    assert_eq!((from_tos, tuned), (s(["GND", "3V3", "SIG"]).to_vec(), s(["GND", "3V3", "SIG"]).to_vec()));
}

/// Constraints can name nets, and are not read: with any in the file the export still refuses.
#[test]
fn constraints_that_are_not_read_still_refuse() {
    let src = board("constraints", &[("ConstraintManager", framed(&wide("eJwDAAAAAAE=")))]);
    let e = edited(&src, &[(1, "VCC"), (2, "SIG")]).map(|_| ()).expect_err("refused");
    assert!(e.contains("ConstraintManager"), "{e}");
    assert!(e.contains("net GND was deleted here") && e.contains("project.reload_altium") && e.contains("\"new_files\": true"), "{e}");
}

/// Nets in another order, with no name changed, are named too.
#[test]
fn a_refusal_names_nets_that_only_moved() {
    let src = board("order", &[("ConstraintManager", framed(&wide("eJwDAAAAAAE=")))]);
    let e = edited(&src, &[(0, "GND"), (2, "SIG"), (1, "VCC")]).map(|_| ()).expect_err("refused");
    assert!(e.contains("net VCC has another place") && e.contains("net SIG has another place") && !e.contains("GND"), "{e}");
}

/// A class of xSignals that names a changed net: a delete is refused by the class's name, and a
/// rename is written with a warning, as only the class keeps the old name.
#[test]
fn an_xsignal_class_that_names_a_changed_net_is_named() {
    let class = |board_name: &str| board(board_name, &[("SignalClasses", PropRecord::from_pairs(&[("NAME", "FAST"), ("M0", "VCC")]).raw().to_vec())]);
    let e = edited(&class("xsignal-delete"), &[(0, "GND"), (2, "SIG")]).map(|_| ()).expect_err("refused");
    assert!(e.contains("net VCC was deleted here") && e.contains("xSignal classes FAST"), "{e}");
    // Both ways out that the refusal names work: undo the change, or write new files.
    let src = class("xsignal-ways-out");
    let p = import(&src).unwrap().project;
    let mut without = p.clone();
    without.boards[0].nets.remove(1);
    for i in &mut without.boards[0].items {
        i.net = i.net.filter(|n| n.0 != 1).map(|n| NetId(n.0.min(1)));
    }
    assert!(render(&without, &src).is_err() && render(&p, &src).is_ok() && render_new(&without).is_ok());
    std::fs::remove_dir_all(src.parent().unwrap()).unwrap();
    let src = class("xsignal-rename");
    let mut p = import(&src).unwrap().project;
    p.boards[0].nets[1].name = "3V3".into();
    let (_, report) = render(&p, &src).unwrap();
    std::fs::remove_dir_all(src.parent().unwrap()).unwrap();
    assert!(report.warnings.iter().any(|w| w.contains("net VCC was renamed 3V3 here") && w.contains("xSignal class FAST")), "{:?}", report.warnings);
}
