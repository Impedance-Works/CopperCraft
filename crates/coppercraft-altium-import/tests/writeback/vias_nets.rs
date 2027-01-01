//! Refused copper, removed via pads, and edited nets and net classes.

use super::*;

/// An internal plane's position in the stack has no Altium signal layer, and the plane itself is
/// negative: new copper on either was written to an unused Mid-Layer, or would cut the plane.
#[test]
fn copper_on_an_internal_plane_is_not_written() {
    use coppercraft_altium::pcb::Primitive;
    use coppercraft_model::pcb::{Layer, Pour, Via};
    let dir = scratch("plane");
    let src = dir.join("Board.PcbDoc");
    synthetic(&src);
    // Top, Internal Plane 1, Internal Plane 2, Bottom.
    let mut doc = PcbDoc::read(&src).unwrap();
    doc.board_records_mut()[0] = PropRecord::from_pairs(&[("LAYER1NEXT", "39"), ("LAYER39NEXT", "40"), ("LAYER40NEXT", "32"), ("LAYER32NEXT", "0")]);
    doc.to_compound().write(&src).unwrap();
    let orig = PcbDoc::read(&src).unwrap();
    let mut p = coppercraft_altium_import::import(&src).unwrap().project;
    coppercraft_altium_import::writeback::export(&p, &src, &dir.join("same")).unwrap();
    assert!(std::fs::read(dir.join("same/Board.PcbDoc")).unwrap() == std::fs::read(&src).unwrap());

    let b = &mut p.boards[0];
    // Two of the file's tracks moved: to a plane's position, and onto a plane itself.
    for (index, to) in [(0, Layer::Copper(1)), (1, Layer::Plane(0))] {
        let it = b.items.iter_mut().find(|i| i.origin.as_ref().is_some_and(|o| o.stream == "Tracks6" && o.index == index)).unwrap();
        let Kind::Track { layer, .. } = &mut it.kind else { panic!("not a track") };
        *layer = to;
    }
    let track = |layer| Kind::Track { layer, a: pt(0, 0), b: pt(DX, DX), width: DX };
    let outline = vec![pt(0, 0), pt(DX * 10, 0), pt(DX * 10, DX * 10)];
    let pour = Pour { name: "Fill".into(), layer: Layer::Copper(2), outline, net: None, order: 0, remove_islands: false, settings: Default::default(), fill: Default::default(), poured: 0 };
    let via = Via { at: pt(0, 0), diameter: DX * 2, hole: DX, from: Layer::Copper(0), to: Layer::Copper(2), mask: Default::default() };
    for (k, kind) in [track(Layer::Copper(3)), track(Layer::Copper(2)), track(Layer::Plane(1)), Kind::Via(via), Kind::Pour(pour)].into_iter().enumerate() {
        b.items.push(Item { id: coppercraft_model::Id(9_999_000 + k as u64), origin: None, net: None, kind }.into());
    }
    let r = coppercraft_altium_import::writeback::export(&p, &src, &dir.join("add")).unwrap();
    let back = PcbDoc::read(&dir.join("add/Board.PcbDoc")).unwrap();
    // Only the bottom track is new, and the moved ones are as the file had them.
    assert_eq!((back.tracks().len(), back.vias().len(), back.polygons().len()), (4, 0, 0), "{:?}", r.warnings);
    assert_eq!(back.tracks()[3].layer().id(), Some(32));
    for i in 0..3 {
        assert_eq!(back.tracks()[i].raw(), orig.tracks()[i].raw(), "track {i}");
    }
    for (what, layer) in [("Tracks6 record 0", "Copper(1)"), ("Tracks6 record 1", "Plane(0)"), ("new track", "Copper(2)"), ("new track", "Plane(1)"), ("new via", "Copper(2)"), ("new polygon Fill", "Copper(2)")] {
        assert!(r.warnings.iter().any(|w| w.contains(what) && w.contains(layer)), "{what} {layer}: {:?}", r.warnings);
    }
}

#[test]
fn exports_that_would_damage_files_are_refused() {
    use coppercraft_altium_import::writeback::{export, export_new};
    let dir = scratch("refusals");
    let src = dir.join("in").join("Board.PcbDoc");
    std::fs::create_dir_all(src.parent().unwrap()).unwrap();
    synthetic(&src);
    let orig = std::fs::read(&src).unwrap();
    let p = coppercraft_altium_import::import(&src).unwrap().project;
    let out = dir.join("out");

    // From scratch never writes over a file that is there.
    let e = export_new(&p, src.parent().unwrap()).expect_err("refused").to_string();
    assert!(e.contains("Board.PcbDoc") && e.contains("already exists"), "{e}");
    assert!(std::fs::read(&src).unwrap() == orig);
    assert_eq!(std::fs::read_dir(src.parent().unwrap()).unwrap().count(), 1, "nothing was written");

    // A document outside the project's folder.
    let prj = src.parent().unwrap().join("P.PrjPcb");
    std::fs::write(&prj, "[Document1]\r\nDocumentPath=..\\in\\Board.PcbDoc\r\n").unwrap();
    let e = export(&p, &prj, &out).expect_err("refused").to_string();
    assert!(e.contains("..\\in\\Board.PcbDoc"), "{e}");
    assert!(!out.exists() && std::fs::read(&src).unwrap() == orig);

    // A library outside the folder is left where it is, and said so.
    let lib = dir.join("Libs").join("x.PcbLib");
    std::fs::create_dir_all(lib.parent().unwrap()).unwrap();
    std::fs::write(&lib, b"library").unwrap();
    std::fs::write(&prj, "[Document1]\r\nDocumentPath=Board.PcbDoc\r\n[Document2]\r\nDocumentPath=..\\Libs\\x.PcbLib\r\n[Document3]\r\nDocumentPath=..\\gone.OutJob\r\n").unwrap();
    let r = export(&p, &prj, &dir.join("lib-out")).unwrap();
    let warned: Vec<_> = r.warnings.iter().filter(|w| w.contains("outside the project's folder")).collect();
    assert!(warned.len() == 1 && warned[0].starts_with("..\\Libs\\x.PcbLib"), "{warned:?}");
    assert_eq!(std::fs::read(&lib).unwrap(), b"library");

    // A bare file name is in the current folder.
    let cwd = std::env::current_dir().unwrap();
    let e = export(&p, Path::new("Cargo.toml.PcbDoc"), Path::new(".")).expect_err("refused").to_string();
    assert!(e.contains("originals are in"), "{e}");
    assert_eq!(std::env::current_dir().unwrap(), cwd);
}

/// Each via's removed inner pads, as model layers, in board order.
fn removed(b: &coppercraft_model::pcb::Board) -> Vec<Vec<coppercraft_model::pcb::Layer>> {
    b.items.iter().filter(|i| matches!(i.kind, Kind::Via(_))).map(|i| b.stripped_layers(i.id, None).to_vec()).collect()
}

#[test]
fn removed_via_pads_are_written_into_the_via_records() {
    use coppercraft_altium::pcb::{Primitive, build};
    use coppercraft_model::pcb::{Component, Layer, Pad, Stripped};
    let dir = scratch("pad-flags");
    let src = dir.join("Board.PcbDoc");
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NEXT", "2"), ("LAYER2NEXT", "3"), ("LAYER3NEXT", "32"), ("LAYER32NEXT", "0")]));
    // The first via came with its layer 2 pad removed, the others with all pads and no flag
    // header. The fourth holds something else where the flags go. The last is a short record.
    for k in 0..5 {
        let mut v = build::via();
        v.set_x(10_000_000 * (k + 1));
        v.set_diameter(500_000);
        v.set_hole(250_000);
        v.set_layers(1, 1);
        if k == 0 {
            v.patch(203, &[0x0f, 0, 3, 1]);
            v.patch(210, &[1]);
        }
        if k == 3 {
            v.patch(203, &[9]);
        }
        if k < 4 {
            // The long form: the builder's record with nine more bytes.
            let mut m = v.main().to_vec();
            m.resize(308, 0);
            v.prim_mut().replace_sub(0, &m);
        }
        doc.vias_mut().push(v);
    }
    doc.to_compound().write(&src).unwrap();
    let original = std::fs::read(&src).unwrap();
    let p = coppercraft_altium_import::import(&src).unwrap().project;
    let (l1, l2) = (Layer::Copper(1), Layer::Copper(2));
    assert_eq!(removed(&p.boards[0]), [vec![l1], vec![], vec![], vec![], vec![]]);
    let render = |q: &coppercraft_model::Project| {
        let (files, report) = coppercraft_altium_import::writeback::render(q, &src).unwrap();
        (files.into_iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1, report)
    };
    let pads = |w: &[String]| w.iter().filter(|w| w.contains("inner pads")).cloned().collect::<Vec<_>>();
    let (bytes, report) = render(&p);
    assert!(bytes == original && pads(&report.warnings).is_empty(), "{report:?}");

    // Restore the first via's pad, remove two from the second, leave the third alone, and add one.
    let ids: Vec<_> = p.boards[0].items.iter().map(|i| i.id).collect();
    let mut q = p.clone();
    q.boards[0].stripped.clear();
    q.boards[0].stripped.push(Stripped { id: ids[1], pad: None, layers: vec![l1, l2] });
    let mut new = (*q.boards[0].items[0]).clone();
    new.id = q.new_id();
    new.origin = None;
    q.boards[0].stripped.push(Stripped { id: new.id, pad: None, layers: vec![l2] });
    q.boards[0].items.push(new.into());
    let (bytes, report) = render(&q);
    let w = pads(&report.warnings);
    assert!(w.len() == 1 && w[0].contains("inner pads of 1 via may come back in Altium"), "{w:?}");
    assert_eq!((report.changed.get("Vias6"), report.added.get("Vias6")), (Some(&2), Some(&1)), "{report:?}");
    let out = dir.join("out.PcbDoc");
    std::fs::write(&out, &bytes).unwrap();
    let (was, now) = (PcbDoc::read(&src).unwrap(), PcbDoc::read(&out).unwrap());
    let flags: Vec<Vec<u8>> = now.vias().iter().map(|v| v.unused_layer_ids()).collect();
    assert_eq!(flags, [vec![], vec![2, 3], vec![], vec![], vec![], vec![3]]);
    assert!(was.vias()[2..] == now.vias()[2..5], "untouched via records changed");
    let back = coppercraft_altium_import::import(&out).unwrap().project;
    assert_eq!(removed(&back.boards[0]), removed(&q.boards[0]));

    // A record that cannot hold flags (something else there, or the short form) keeps its bytes
    // and is named; a new part's through-hole pad gets its flags.
    let mut q = p.clone();
    q.boards[0].stripped.push(Stripped { id: ids[4], pad: None, layers: vec![l1] });
    let (bytes, report) = render(&q);
    assert!(bytes == original && pads(&report.warnings).len() == 1, "{report:?}");
    let mut q = p.clone();
    q.boards[0].stripped.push(Stripped { id: ids[3], pad: None, layers: vec![l1] });
    let (bytes, report) = render(&q);
    assert!(bytes == original, "{report:?}");
    let w = pads(&report.warnings);
    assert!(w.len() == 1 && w[0].contains("1 vias or through-hole pads"), "{w:?}");
    let (cid, iid) = (q.new_id(), q.new_id());
    let pad: Pad = serde_json::from_value(serde_json::json!({"name": "1", "at": {"x": 0, "y": 0}, "angle": 0.0, "layer": "multi_layer", "shape": "round", "size": {"x": 1000000, "y": 1000000}, "hole": {"diameter": 500000, "plated": true}})).unwrap();
    let mut c: Component = serde_json::from_value(serde_json::json!({"id": cid.0, "designator": "J1", "placement": {"at": {"x": 0, "y": 0}, "rotation": 0.0, "mirror": false}, "footprint": {"name": "J", "description": "", "items": []}, "params": [], "unique_id": "J1", "locked": false})).unwrap();
    c.footprint.items.push(Item { id: iid, origin: None, net: None, kind: Kind::Pad(pad) });
    q.boards[0].components.push(c.into());
    q.boards[0].stripped.push(Stripped { id: cid, pad: Some("1".into()), layers: vec![l1] });
    let w = pads(&render(&q).1.warnings);
    assert!(w.len() == 1 && w[0].contains("1 vias or through-hole pads"), "{w:?}");

    // A new file has no place for them in a via that does not go from top to bottom (no Altium file
    // seen has one): both vias are named, none flagged.
    let mut q = p.clone();
    q.boards[0].stripped.push(Stripped { id: ids[1], pad: None, layers: vec![l2] });
    let fresh = dir.join("new");
    let report = coppercraft_altium_import::writeback::export_new(&q, &fresh).unwrap();
    let w = pads(&report.warnings);
    assert!(w.len() == 1 && w[0].contains("2 vias or through-hole pads"), "{w:?}");
    let pcb = report.files.iter().map(PathBuf::from).find(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("PcbDoc"))).unwrap();
    let pcb = if pcb.is_absolute() { pcb } else { fresh.join(pcb).to_path_buf() };
    let back = coppercraft_altium_import::import(&pcb).unwrap().project;
    assert_eq!(removed(&back.boards[0]), vec![Vec::<Layer>::new(); 5]);
}

/// Deleted, renamed and reordered nets are written back by name: every reference follows.
#[test]
fn edited_nets_round_trip_by_name() {
    use coppercraft_altium::pcb::{Primitive, build};
    use coppercraft_model::pcb::{Net, NetId};
    let dir = scratch("nets");
    let src = dir.join("in").join("Board.PcbDoc");
    std::fs::create_dir_all(src.parent().unwrap()).unwrap();
    synthetic(&src);
    let mut doc = PcbDoc::read(&src).unwrap();
    doc.nets_mut().push(PropRecord::from_pairs(&[("NAME", "SIG")]));
    doc.tracks_mut().push(track(2, 3_000_000, 2_000_000));
    doc.classes_mut().push(PropRecord::from_pairs(&[("NAME", "Power"), ("KIND", "0"), ("M0", "GND"), ("M1", "VCC")]));
    doc.diff_pairs_mut().push(PropRecord::from_pairs(&[("NAME", "D"), ("POSITIVENETNAME", "VCC"), ("NEGATIVENETNAME", "SIG")]));
    for net in 0..3u16 {
        let mut v = build::via();
        v.set_net(Some(net));
        v.set_layers(1, 1);
        v.set_x(1_000_000 * i32::from(net));
        doc.vias_mut().push(v);
    }
    let mut odd = build::fill();
    odd.set_net(Some(1));
    odd.set_layer_id(1);
    doc.fills_mut().push(odd);
    doc.polygons_mut().push(PropRecord::from_pairs(&[("NET", "1"), ("LAYER", "TOP"), ("NAME", "P1")]));
    doc.write(&src).unwrap();
    let p = coppercraft_altium_import::import(&src).unwrap().project;
    // Each track's net by name, in file order.
    let by_name = |p: &coppercraft_model::Project| {
        let b = &p.boards[0];
        b.items.iter().filter(|i| matches!(i.kind, Kind::Track { .. } | Kind::Via(_) | Kind::Fill { .. } | Kind::Pour(_))).map(|i| i.net.map(|n| b.nets[n.0 as usize].name.clone())).collect::<Vec<_>>()
    };
    // The new table, as (old net, name): delete, rename, reorder, swap two names.
    let cases: [&[(u32, &str)]; 4] = [&[(1, "VCC"), (2, "SIG")], &[(0, "AGND"), (1, "VCC"), (2, "SIG")], &[(2, "SIG"), (0, "GND"), (1, "VCC")], &[(0, "VCC"), (1, "GND"), (2, "SIG")]];
    for (n, table) in cases.into_iter().enumerate() {
        let mut q = p.clone();
        let b = &mut q.boards[0];
        for item in &mut b.items {
            item.net = item.net.and_then(|o| table.iter().position(|t| t.0 == o.0)).map(|k| NetId(k as u32));
        }
        let renamed: Vec<(String, Option<String>)> = b.nets.iter().enumerate().map(|(o, net)| (net.name.clone(), table.iter().find(|t| t.0 as usize == o).map(|t| t.1.to_string()))).collect();
        b.nets = table.iter().map(|t| Net { name: t.1.into() }).collect();
        let now = |m: &str| renamed.iter().find(|r| r.0 == m).and_then(|r| r.1.clone());
        for d in &mut b.pairs {
            (d.positive, d.negative) = (now(&d.positive).unwrap_or_default(), now(&d.negative).unwrap_or_default());
        }
        for c in &mut b.classes {
            c.nets = c.nets.iter().filter_map(|m| renamed.iter().find(|r| &r.0 == m).and_then(|r| r.1.clone())).collect();
        }
        let out = dir.join(format!("out{n}"));
        coppercraft_altium_import::writeback::export(&q, &src, &out).unwrap();
        let back = coppercraft_altium_import::import(&out.join("Board.PcbDoc")).unwrap().project;
        let (w, g) = (&q.boards[0], &back.boards[0]);
        assert_eq!(g.nets.iter().map(|n| &n.name).collect::<Vec<_>>(), w.nets.iter().map(|n| &n.name).collect::<Vec<_>>(), "case {n}");
        assert_eq!(by_name(&back), by_name(&q), "case {n}");
        assert_eq!(g.classes, w.classes, "case {n}");
        assert_eq!(g.pairs, w.pairs, "case {n}");
    }
    // Data that may hold net numbers and cannot be rewritten refuses, but only for such an edit.
    let mut c = PcbDoc::read(&src).unwrap().to_compound();
    c.storages.push("/Connections6".into());
    c.streams.push(coppercraft_altium::ole::Stream { path: "/Connections6/Data".into(), data: vec![1, 2, 3] });
    c.write(&src).unwrap();
    let mut q = coppercraft_altium_import::import(&src).unwrap().project;
    coppercraft_altium_import::writeback::export(&q, &src, &dir.join("untouched")).unwrap();
    assert!(std::fs::read(dir.join("untouched/Board.PcbDoc")).unwrap() == std::fs::read(&src).unwrap());
    q.boards[0].nets.remove(0);
    for item in &mut q.boards[0].items {
        item.net = item.net.and_then(|n| n.0.checked_sub(1)).map(NetId);
    }
    let e = coppercraft_altium_import::writeback::export(&q, &src, &dir.join("refused")).unwrap_err().to_string();
    assert!(e.contains("Connections6") && !dir.join("refused").exists(), "{e}");
} 
/// A new via's record is copied from one already there, which must not bring its removed pads.
#[test]
fn a_new_via_does_not_take_another_vias_removed_pads() {
    use coppercraft_altium::pcb::{Primitive, build};
    let dir = scratch("new-via-flags");
    let src = dir.join("Board.PcbDoc");
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NEXT", "2"), ("LAYER2NEXT", "3"), ("LAYER3NEXT", "32"), ("LAYER32NEXT", "0")]));
    let mut v = build::via();
    v.set_x(10_000_000);
    v.set_diameter(500_000);
    v.set_hole(250_000);
    v.set_layers(1, 32);
    v.patch(203, &[0x0f, 0, 3, 1]);
    v.patch(210, &[1]);
    doc.vias_mut().push(v);
    doc.to_compound().write(&src).unwrap();
    let mut p = coppercraft_altium_import::import(&src).unwrap().project;
    assert_eq!(p.boards[0].stripped.len(), 1);
    let mut new = (*p.boards[0].items[0]).clone();
    new.id = p.new_id();
    new.origin = None;
    let Kind::Via(via) = &mut new.kind else { panic!() };
    via.at = via.at + pt(2_540_000, 0);
    p.boards[0].items.push(new.into());
    coppercraft_altium_import::writeback::export(&p, &src, &dir.join("out")).unwrap();
    let back = coppercraft_altium_import::import(&dir.join("out/Board.PcbDoc")).unwrap().project;
    let b = &back.boards[0];
    assert_eq!((b.items.iter().filter(|i| matches!(i.kind, Kind::Via(_))).count(), b.stripped.len()), (2, 1));
}

/// A net class changed here is named for what it is when it is not written.
#[test]
fn a_changed_net_class_is_reported_as_one() {
    use coppercraft_altium::ole::Stream;
    use coppercraft_altium::sch::{Record as R, RecordStream};
    use coppercraft_model::sch::Kind;
    let path = scratch("net-class").join("Main.SchDoc");
    let records = [
        "|HEADER=Protel for Windows - Schematic Capture Binary File Version 5.0|",
        "|RECORD=31|FONTIDCOUNT=1|SIZE1=10|FONTNAME1=Arial|",
        "|RECORD=43|OWNERPARTID=-1|LOCATION.X=50|LOCATION.Y=50|NAME=Net Class|",
        "|RECORD=41|OWNERINDEX=1|OWNERPARTID=-1|TEXT=Fast|NAME=ClassName|",
    ].map(|s| R::from_payload(0, format!("{s}\0").into_bytes())).to_vec();
    Compound { streams: vec![Stream { path: "/FileHeader".into(), data: RecordStream { records, trailing: vec![] }.encode().unwrap() }], ..Compound::default() }.write(&path).unwrap();
    let mut p = coppercraft_altium_import::import(&path).unwrap().project;
    let set = p.sheets[0].items.iter_mut().find_map(|i| match &mut i.kind { Kind::ParameterSet(s) => Some(s), _ => None }).unwrap();
    set.params[0].value = "Faster".into();
    let (_, report) = coppercraft_altium_import::writeback::render(&p, &path).unwrap();
    let said = report.warnings.join("; ");
    assert!(said.contains("net class") && !said.contains("changed kind"), "{said}");
}
