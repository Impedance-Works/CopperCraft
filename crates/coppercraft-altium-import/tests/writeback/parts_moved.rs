//! Corpus edits: nets, moved, flipped and deleted parts and primitives.

use super::*;

/// Owner and raw bytes of every primitive record in the streams a component move touches.
pub(super) fn owned(doc: &PcbDoc) -> Vec<(&'static str, Vec<(Option<u16>, Vec<u8>)>)> {
    use coppercraft_altium::pcb::Primitive;
    fn rows<P: Primitive + Record>(v: &[P]) -> Vec<(Option<u16>, Vec<u8>)> {
        v.iter().map(|p| (p.component(), p.raw().to_vec())).collect()
    }
    vec![
        ("Tracks6", rows(doc.tracks())),
        ("Arcs6", rows(doc.arcs())),
        ("Vias6", rows(doc.vias())),
        ("Pads6", rows(doc.pads())),
        ("Fills6", rows(doc.fills())),
        ("Texts6", rows(doc.texts())),
        ("Regions6", rows(doc.regions())),
        ("ShapeBasedRegions6", rows(doc.shape_regions())),
        ("ComponentBodies6", rows(doc.bodies())),
        ("ShapeBasedComponentBodies6", rows(doc.shape_bodies())),
    ]
}

/// A real board with a net deleted, one renamed and the rest in another order: every track, arc,
/// via, pad and fill record of the written file is on the net it should be, by name. In memory.
#[test]
fn corpus_net_edits_round_trip() {
    use coppercraft_altium::pcb::Primitive;
    use coppercraft_model::pcb::NetId;
    let Some(prj) = coppercraft_altium::corpus_files(&["PrjPcb"]).into_iter().next() else {
        coppercraft_skips::skip("corpus_net_edits_round_trip", "COPPERCRAFT_CORPUS");
        return;
    };
    let mut p = coppercraft_altium_import::import(&prj).unwrap().project;
    let Some(bi) = p.boards.iter().position(|b| b.nets.len() > 2) else {
        coppercraft_skips::skip("corpus_net_edits_round_trip", "a corpus board with more than two nets");
        return;
    };
    let b = &mut p.boards[bi];
    let file = b.file.clone();
    let was: Vec<String> = b.nets.iter().map(|n| n.name.clone()).collect();
    // Net 0 goes, net 1 gets a new name, the order is reversed.
    let n = was.len() as u32;
    let to = |k: NetId| (k.0 > 0).then(|| NetId(n - 1 - k.0));
    b.nets.remove(0);
    b.nets[0].name = "CC_RENAMED".into();
    b.nets.reverse();
    let renet = |i: &mut Item| {
        i.net = i.net.and_then(to);
        if let Kind::Pad(pad) = &mut i.kind {
            pad.net = pad.net.and_then(to);
        }
    };
    b.items.iter_mut().for_each(|i| renet(i));
    for c in &mut b.components {
        c.footprint.items.iter_mut().for_each(&renet);
    }
    let (files, r) = coppercraft_altium_import::writeback::render(&p, &prj).unwrap();
    let bytes = &files.iter().find(|(f, _)| f.rsplit('/').next() == Some(file.as_str())).expect("the board").1;
    let now = PcbDoc::from_bytes(bytes).unwrap();
    let src = std::fs::read(prj.parent().unwrap().join(&files.iter().find(|(f, _)| f.rsplit('/').next() == Some(file.as_str())).unwrap().0)).unwrap();
    let orig = PcbDoc::from_bytes(&src).unwrap();
    let names = |d: &PcbDoc| d.nets().iter().map(|n| n.get("NAME").unwrap_or_default()).collect::<Vec<_>>();
    let (a, z) = (names(&orig), names(&now));
    assert!(z.len() == a.len() - 1, "one net fewer");
    let want = |k: Option<u16>| match k.map(usize::from) {
        None | Some(0) => None,
        Some(1) => Some("CC_RENAMED".to_string()),
        Some(k) => a.get(k).cloned(),
    };
    let got = |k: Option<u16>| k.and_then(|k| z.get(usize::from(k)).cloned());
    let mut checked = 0;
    macro_rules! same {
        ($($f:ident)*) => {$(
            assert!(orig.$f().len() == now.$f().len(), "record count");
            for (x, y) in orig.$f().iter().zip(now.$f()) {
                assert!(want(x.net()) == got(y.net()), "a record is on the wrong net");
                checked += 1;
            }
        )*};
    }
    same!(tracks arcs vias pads fills texts regions shape_regions);
    println!("net edits: {} nets, {checked} records on the right net, {} warnings", z.len(), r.warnings.len());
}

/// Move one component of the local test board by 10 mil: its Components6 record and every record
/// it owns (pads, regions, 3D bodies, hidden designator and comment texts) follow, nothing else
/// changes, and re-importing the result gives the moved component with the same footprint.
#[test]
fn corpus_component_move_round_trips() {
    use coppercraft_altium::pcb::Primitive;
    let Some(prj) = coppercraft_altium::corpus_files(&["PrjPcb"]).into_iter().next() else {
        coppercraft_skips::skip("corpus_component_move_round_trips", "COPPERCRAFT_CORPUS");
        return;
    };
    let mut imp = coppercraft_altium_import::import(&prj).unwrap();
    let bi = imp.project.boards.iter().position(|b| b.components.iter().any(|c| c.footprint.items.iter().any(|i| matches!(i.kind, Kind::Pad(_))))).expect("a board with components");
    let file = imp.project.boards[bi].file.clone();
    let src = original(&prj, &file);
    let orig = PcbDoc::read(&src).unwrap();
    // The component with pads that owns the most records the model has no twin for.
    let b = &mut imp.project.boards[bi];
    let extra = |c: u16| orig.regions().iter().filter(|r| r.component() == Some(c)).count() + orig.bodies().iter().filter(|r| r.component() == Some(c)).count() + orig.texts().iter().filter(|r| r.component() == Some(c)).count();
    let ci = (0..b.components.len()).filter(|&c| b.components[c].footprint.items.iter().any(|i| matches!(i.kind, Kind::Pad(_)))).max_by_key(|&c| extra(c as u16)).unwrap();
    b.components[ci].placement.at = b.components[ci].placement.at + pt(DX, -DX);
    let (files, r) = coppercraft_altium_import::writeback::render(&imp.project, &prj).unwrap();
    // Moving parts moves copper under and around the pours, so they are named for repouring.
    assert!(r.warnings.iter().all(|w| w.contains("no longer suits")), "{} warnings", r.warnings.len());
    assert_eq!(r.changed.get("Components6"), Some(&1));
    assert!(r.changed.get("Pads6").copied().unwrap_or(0) >= 1);
    let bytes = &files.iter().find(|(f, _)| f.rsplit('/').next() == Some(file.as_str())).unwrap().1;
    let doc = PcbDoc::from_bytes(bytes).unwrap();

    let bodies = orig.bodies().iter().chain(orig.shape_bodies()).filter(|b| b.component() == Some(ci as u16)).count();
    assert!(bodies > 0, "the moved component has 3D bodies to carry");
    // Raw records: the component's own changed (texts, regions and bodies by exactly 10 mil),
    // every other record is byte for byte the same.
    let mine = Some(ci as u16);
    let mut moved = 0;
    for ((s, a), (_, b)) in owned(&orig).into_iter().zip(owned(&doc)) {
        assert_eq!(a.len(), b.len(), "{s} record count");
        for ((oa, ra), (_, rb)) in a.iter().zip(&b) {
            if *oa != mine {
                assert!(ra == rb, "a {s} record of another component or the board changed");
            } else if ra != rb {
                moved += 1;
            }
        }
    }
    let near = |a: f64, b: f64| (a - b).abs() < 1e-3;
    for (t, u) in orig.texts().iter().zip(doc.texts()).filter(|(t, _)| t.component() == mine) {
        assert!((u.x() - t.x() - DU).abs() <= 1 && (u.y() - t.y() + DU).abs() <= 1, "a text did not follow");
    }
    let du = f64::from(DU);
    for (x, y) in orig.regions().iter().zip(doc.regions()).filter(|(t, _)| t.component() == mine) {
        assert!(x.outline(false).iter().zip(y.outline(false)).all(|(p, q)| near(q.x - p.x, du) && near(q.y - p.y, -du)), "a region did not follow");
    }
    for (shape, (xs, ys)) in [(false, (orig.bodies(), doc.bodies())), (true, (orig.shape_bodies(), doc.shape_bodies()))] {
        for (x, y) in xs.iter().zip(ys).filter(|(t, _)| t.component() == mine) {
            assert!(x.outline(shape).iter().zip(y.outline(shape)).all(|(p, q)| near(q.x - p.x, du) && near(q.y - p.y, -du)), "a 3D body did not follow");
            let at = |b: &coppercraft_altium::pcb::Body, k: &str| b.props().get(k).and_then(|v| coppercraft_altium::pcb::units::parse_length(&v));
            if let (Some(a), Some(b)) = (at(x, "MODEL.2D.X"), at(y, "MODEL.2D.X")) {
                assert_eq!(b - a, DU, "a 3D model did not follow");
            }
            assert_eq!(x.model_id(), y.model_id());
        }
    }

    // Re-import: the moved component, same footprint, nobody else moved.
    let back = coppercraft_altium_import::board(&mut coppercraft_model::Project::new("back"), &doc, &file, &mut vec![]);
    let (want, got) = (&imp.project.boards[bi].components[ci], &back.components[ci]);
    assert_eq!(want.placement, got.placement, "the component moved");
    let close = |a: coppercraft_model::geom::Point, b: coppercraft_model::geom::Point| (a.x - b.x).abs() <= 3 && (a.y - b.y).abs() <= 3;
    let mut checked = 0;
    for (x, y) in want.footprint.items.iter().zip(&got.footprint.items) {
        assert_eq!(x.origin, y.origin);
        let same = match (&x.kind, &y.kind) {
            (Kind::Pad(a), Kind::Pad(b)) => close(a.at, b.at) && (a.angle - b.angle).abs() < 1e-6,
            (Kind::Track { a, b, width, layer }, Kind::Track { a: a2, b: b2, width: w2, layer: l2 }) => close(*a, *a2) && close(*b, *b2) && width == w2 && layer == l2,
            (Kind::Text(a), Kind::Text(b)) => close(a.at, b.at),
            (Kind::Fill { a, b, .. }, Kind::Fill { a: a2, b: b2, .. }) => close(*a, *a2) && close(*b, *b2),
            (Kind::Arc { arc, .. }, Kind::Arc { arc: a2, .. }) => close(arc.centre, a2.centre),
            (Kind::Region { polygon: p, .. }, Kind::Region { polygon: q, .. }) => p.outline.iter().zip(&q.outline).all(|(a, b)| close(*a, *b)),
            _ => true,
        };
        assert!(same, "a footprint primitive did not follow the component");
        checked += 1;
    }
    assert_eq!(want.footprint.bodies.len(), got.footprint.bodies.len());
    for (x, y) in want.footprint.bodies.iter().zip(&got.footprint.bodies) {
        assert!(x.outline.iter().zip(&y.outline).all(|(a, b)| close(*a, *b)), "a body outline moved in the footprint");
        if let (Some(a), Some(b)) = (x.placement, y.placement) {
            assert!(close(a.offset, b.offset) && (a.angle - b.angle).abs() < 1e-6, "a 3D model moved in the footprint");
        }
        checked += 1;
    }
    let others = back.components.iter().zip(&imp.project.boards[bi].components).filter(|(a, b)| a.placement != b.placement).count();
    assert_eq!(others, 0);
    println!("component move: {moved} owned records changed, {checked} footprint objects followed, {} records reported", r.changed.values().sum::<usize>());
}

/// Flip a top-side component to the bottom, as Altium's L key does (same rotation, mirrored): only
/// its own records change, its layers swap sides, and the board reads back with the footprint
/// unchanged in its own frame.
#[test]
fn corpus_component_flip_round_trips() {
    use coppercraft_altium::pcb::Primitive;
    let Some(prj) = coppercraft_altium::corpus_files(&["PrjPcb"]).into_iter().next() else {
        coppercraft_skips::skip("corpus_component_flip_round_trips", "COPPERCRAFT_CORPUS");
        return;
    };
    let mut imp = coppercraft_altium_import::import(&prj).unwrap();
    let has_pads = |c: &coppercraft_model::pcb::Component| !c.placement.mirror && c.footprint.items.iter().any(|i| matches!(i.kind, Kind::Pad(_)));
    let bi = imp.project.boards.iter().position(|b| b.components.iter().any(|c| has_pads(c))).expect("a board with a top-side component");
    let file = imp.project.boards[bi].file.clone();
    let orig = PcbDoc::read(&original(&prj, &file)).unwrap();
    let b = &mut imp.project.boards[bi];
    let extra = |c: u16| orig.regions().iter().filter(|r| r.component() == Some(c)).count() + orig.bodies().iter().chain(orig.shape_bodies()).filter(|r| r.component() == Some(c)).count() + orig.texts().iter().filter(|r| r.component() == Some(c)).count();
    let ci = (0..b.components.len()).filter(|&c| has_pads(&b.components[c])).max_by_key(|&c| extra(c as u16)).unwrap();
    b.components[ci].placement.mirror = true;
    let (files, r) = coppercraft_altium_import::writeback::render(&imp.project, &prj).unwrap();
    // Copper under the part changed, so the pours there are named for repouring; the same below.
    assert!(r.warnings.iter().all(|w| w.contains("no longer suits")), "{} warnings", r.warnings.len());
    assert_eq!(r.changed.get("Components6"), Some(&1));
    let bytes = &files.iter().find(|(f, _)| f.rsplit('/').next() == Some(file.as_str())).unwrap().1;
    let doc = PcbDoc::from_bytes(bytes).unwrap();
    assert!(doc.components()[ci].get("LAYER").is_some_and(|l| l.eq_ignore_ascii_case("BOTTOM")), "the component is on the bottom");
    let mine = Some(ci as u16);
    let mut flipped = 0;
    for ((s, a), (_, b)) in owned(&orig).into_iter().zip(owned(&doc)) {
        assert_eq!(a.len(), b.len(), "{s} record count");
        for ((oa, ra), (_, rb)) in a.iter().zip(&b) {
            if *oa != mine {
                assert!(ra == rb, "a {s} record of another component or the board changed");
            } else if ra != rb {
                flipped += 1;
            }
        }
    }
    use coppercraft_altium::pcb::Layer as AL;
    let top = |l: AL| match l {
        AL::Top | AL::TopOverlay | AL::TopPaste | AL::TopSolder => Some(true),
        AL::Bottom | AL::BottomOverlay | AL::BottomPaste | AL::BottomSolder => Some(false),
        _ => None,
    };
    let sides = |d: &PcbDoc| -> Vec<Option<bool>> {
        let pads = d.pads().iter().filter(|p| p.component() == mine).map(|p| top(p.layer()));
        let texts = d.texts().iter().filter(|t| t.component() == mine).map(|t| top(t.layer()));
        pads.chain(texts).chain(d.tracks().iter().filter(|t| t.component() == mine).map(|t| top(t.layer()))).collect()
    };
    // A part can draw on both sides, so each object is looked at by itself.
    let (was, now) = (sides(&orig), sides(&doc));
    assert!(was.contains(&Some(true)), "the part has something on a top layer");
    assert!(was.len() == now.len() && was.iter().zip(&now).all(|(a, b)| a.map(|t| !t) == *b), "every object of the flipped part is on the other side");
    // Re-import: the same placement, and the footprint unchanged in its own frame.
    let back = coppercraft_altium_import::board(&mut coppercraft_model::Project::new("back"), &doc, &file, &mut vec![]);
    let (want, got) = (&imp.project.boards[bi].components[ci], &back.components[ci]);
    assert_eq!(want.placement, got.placement, "the component flipped");
    let close = |a: coppercraft_model::geom::Point, b: coppercraft_model::geom::Point| (a.x - b.x).abs() <= 3 && (a.y - b.y).abs() <= 3;
    let turn = |a: f64, b: f64| ((a - b).rem_euclid(360.0) + 1e-6) % 360.0 < 2e-6;
    let mut checked = 0;
    for (x, y) in want.footprint.items.iter().zip(&got.footprint.items) {
        assert_eq!(x.origin, y.origin);
        let same = match (&x.kind, &y.kind) {
            (Kind::Pad(a), Kind::Pad(b)) => close(a.at, b.at) && turn(a.angle, b.angle) && a.layer == b.layer && a.size == b.size && a.shape == b.shape,
            (Kind::Track { a, b, width, layer }, Kind::Track { a: a2, b: b2, width: w2, layer: l2 }) => close(*a, *a2) && close(*b, *b2) && width == w2 && layer == l2,
            (Kind::Text(a), Kind::Text(b)) => close(a.at, b.at) && turn(a.angle, b.angle) && a.mirror == b.mirror && a.layer == b.layer,
            (Kind::Fill { a, b, layer, .. }, Kind::Fill { a: a2, b: b2, layer: l2, .. }) => close(*a, *a2) && close(*b, *b2) && layer == l2,
            (Kind::Arc { arc, layer, .. }, Kind::Arc { arc: a2, layer: l2, .. }) => {
                let span = |a: &coppercraft_model::geom::Arc| if a.sweep < 0.0 { (a.start + a.sweep, -a.sweep) } else { (a.start, a.sweep) };
                let ((s1, w1), (s2, w2)) = (span(arc), span(a2));
                close(arc.centre, a2.centre) && arc.radius == a2.radius && layer == l2 && (w1 - w2).abs() < 1e-6 && (w1 >= 360.0 || turn(s1, s2))
            }
            (Kind::Region { polygon: p, layer, .. }, Kind::Region { polygon: q, layer: l2, .. }) => layer == l2 && p.outline.iter().zip(&q.outline).all(|(a, b)| close(*a, *b)),
            _ => true,
        };
        assert!(same, "a footprint primitive changed in its own frame");
        checked += 1;
    }
    assert_eq!(want.footprint.bodies.len(), got.footprint.bodies.len());
    for (x, y) in want.footprint.bodies.iter().zip(&got.footprint.bodies) {
        assert!(x.layer == y.layer && x.outline.iter().zip(&y.outline).all(|(a, b)| close(*a, *b)), "a body changed in the footprint");
        checked += 1;
    }
    let others = back.components.iter().zip(&imp.project.boards[bi].components).filter(|(a, b)| a.placement != b.placement).count();
    assert_eq!(others, 0);
    println!("component flip: {flipped} owned records changed, {checked} footprint objects checked, {} records reported", r.changed.values().sum::<usize>());
}

/// Delete a free track and one pad of a component from the local test board: both records go, the
/// records after them close up unchanged, Headers follow, and the per-primitive information
/// streams drop the deleted ones and renumber the rest. Nothing else changes.
#[test]
fn corpus_delete_round_trips() {
    use coppercraft_altium::pcb::Primitive;
    let Some(prj) = coppercraft_altium::corpus_files(&["PrjPcb"]).into_iter().next() else {
        coppercraft_skips::skip("corpus_delete_round_trips", "COPPERCRAFT_CORPUS");
        return;
    };
    let mut imp = coppercraft_altium_import::import(&prj).unwrap();
    let bi = imp.project.boards.iter().position(|b| b.components.iter().any(|c| c.footprint.items.iter().any(|i| matches!(i.kind, Kind::Pad(_))))).expect("a board with components");
    let file = imp.project.boards[bi].file.clone();
    let orig_bytes = std::fs::read(original(&prj, &file)).unwrap();
    let orig = PcbDoc::from_bytes(&orig_bytes).unwrap();
    let streams = |s: &str| match s {
        "Track" => orig.tracks().len(),
        "Arc" => orig.arcs().len(),
        "Via" => orig.vias().len(),
        "Pad" => orig.pads().len(),
        "Fill" => orig.fills().len(),
        "Text" => orig.texts().len(),
        "Region" => orig.regions().len(),
        "ComponentBody" => orig.bodies().len(),
        _ => usize::MAX,
    };
    // The information streams refer to primitives by their index in the stream.
    let info = infos(&orig);
    assert!(info.iter().all(|(o, k, _)| *k >= 0 && (*k as usize) < streams(o)), "an information record points past its stream");

    let b = &mut imp.project.boards[bi];
    let (_, t) = free_track(&mut b.items);
    b.items.retain(|i| !i.origin.as_ref().is_some_and(|o| o.stream == "Tracks6" && o.index == t));
    let c = b.components.iter_mut().find(|c| c.footprint.items.iter().filter(|i| matches!(i.kind, Kind::Pad(_))).count() > 1).expect("a component with two pads");
    let pi = c.footprint.items.iter().position(|i| matches!(i.kind, Kind::Pad(_))).unwrap();
    let p = c.footprint.items.remove(pi).origin.unwrap().index;
    let (files, r) = coppercraft_altium_import::writeback::render(&imp.project, &prj).unwrap();
    assert!(r.warnings.iter().all(|w| w.contains("no longer suits")) && r.changed.is_empty() && r.added.is_empty(), "{} warnings", r.warnings.len());
    assert_eq!((r.deleted.get("Tracks6"), r.deleted.get("Pads6")), (Some(&1), Some(&1)));
    let doc = PcbDoc::from_bytes(&files.iter().find(|(f, _)| f.rsplit('/').next() == Some(file.as_str())).unwrap().1).unwrap();

    let less = |v: Vec<Vec<u8>>, k: u32| v.into_iter().enumerate().filter(|(i, _)| *i != k as usize).map(|(_, r)| r).collect::<Vec<_>>();
    let raws = |v: &[coppercraft_altium::pcb::Track]| v.iter().map(|r| r.raw().to_vec()).collect::<Vec<_>>();
    assert!(raws(doc.tracks()) == less(raws(orig.tracks()), t), "the tracks other than the deleted one are unchanged");
    let praws = |v: &[coppercraft_altium::pcb::Pad]| v.iter().map(|r| r.raw().to_vec()).collect::<Vec<_>>();
    assert!(praws(doc.pads()) == less(praws(orig.pads()), p), "the pads other than the deleted one are unchanged");
    assert!(doc.pads().iter().all(|x| x.component().is_none_or(|c| (c as usize) < doc.components().len())));
    let want: Vec<(String, i64, String)> = info
        .iter()
        .filter(|(o, k, _)| !((o == "Track" && *k == i64::from(t)) || (o == "Pad" && *k == i64::from(p))))
        .map(|(o, k, u)| {
            let gone = if o == "Track" { i64::from(t) } else if o == "Pad" { i64::from(p) } else { i64::MAX };
            (o.clone(), if *k > gone { k - 1 } else { *k }, u.clone())
        })
        .collect();
    assert!(infos(&doc) == want, "information records follow the deletion");
    for s in &doc.compound.streams {
        let n = s.path.trim_start_matches('/').split('/').next().unwrap_or("");
        // Those with numbers in them are checked in tests/references.rs.
        if !["Tracks6", "Pads6", "Dimensions6"].contains(&n) && !n.contains("Viol") && !coppercraft_altium_import::writeback::INDEXED.contains(&n) {
            assert!(orig.compound.stream(&s.path) == Some(&s.data[..]), "a stream that should not change did");
        }
    }
    assert_eq!(doc.compound.stream("/Tracks6/Header"), Some(&((orig.tracks().len() - 1) as u32).to_le_bytes()[..]));
    println!("delete: 1 track, 1 pad, {} information records before, {} after", info.len(), want.len());
}
