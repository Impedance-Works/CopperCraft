//! Corpus edits: new tracks, pads, texts, names, through-hole stacks, pours and sheets.

use super::*;

/// A new track on the local test board is appended free (no component, no polygon) and, when the
/// file keeps unique ids for tracks, gets one that no other object has.
#[test]
fn corpus_new_track_gets_a_unique_id() {
    use coppercraft_altium::pcb::Primitive;
    let Some(prj) = coppercraft_altium::corpus_files(&["PrjPcb"]).into_iter().next() else {
        coppercraft_skips::skip("corpus_new_track_gets_a_unique_id", "COPPERCRAFT_CORPUS");
        return;
    };
    let mut imp = coppercraft_altium_import::import(&prj).unwrap();
    let bi = imp.project.boards.iter().position(|b| b.items.iter().any(|i| matches!(i.kind, Kind::Track { .. }) && i.origin.is_some())).expect("a board with tracks");
    let file = imp.project.boards[bi].file.clone();
    let orig = PcbDoc::read(&original(&prj, &file)).unwrap();
    let layer = imp.project.boards[bi].items.iter().find_map(|i| match i.kind {
        Kind::Track { layer, .. } if i.origin.is_some() => Some(layer),
        _ => None,
    });
    let new = Item { id: coppercraft_model::Id(u64::MAX / 2), origin: None, net: None, kind: Kind::Track { layer: layer.unwrap(), a: pt(0, 0), b: pt(DX, DX), width: DX } };
    imp.project.boards[bi].items.push(new.into());
    let (files, r) = coppercraft_altium_import::writeback::render(&imp.project, &prj).unwrap();
    assert_eq!(r.added.get("Tracks6"), Some(&1), "{} warnings", r.warnings.len());
    let doc = PcbDoc::from_bytes(&files.iter().find(|(f, _)| f.rsplit('/').next() == Some(file.as_str())).unwrap().1).unwrap();
    let n = orig.tracks().len();
    assert_eq!(doc.tracks().len(), n + 1);
    let t = &doc.tracks()[n];
    assert_eq!((t.x1(), t.y1(), t.x2(), t.y2(), t.width(), t.net(), t.component(), t.polygon()), (0, 0, DU, DU, DU, None, None, None));
    let (before, mut after) = (infos(&orig), infos(&doc));
    // The entry copies one for another track when there is one, else it is made from scratch.
    let had = before.iter().any(|(o, _, _)| o == "Track");
    assert_eq!(after.len(), before.len() + 1);
    let at = after.iter().position(|(o, k, _)| (o.as_str(), *k) == ("Track", n as i64)).expect("an entry for the new track");
    let (_, _, u) = after.remove(at);
    assert!(after == before, "the other entries are as they were");
    assert!(u.len() == 8 && before.iter().all(|(_, _, v)| *v != u), "the unique id is new");
    println!("new track: unique id entry added (template: {had})");
}

/// Edit one pad of a component (size, shape, net, name) and one free text (height, stroke): only
/// those two records change, and re-importing gives back exactly the edited pad and text.
#[test]
fn corpus_pad_and_text_edits_round_trip() {
    use coppercraft_model::pcb::PadShape;
    let Some(prj) = coppercraft_altium::corpus_files(&["PrjPcb"]).into_iter().next() else {
        coppercraft_skips::skip("corpus_pad_and_text_edits_round_trip", "COPPERCRAFT_CORPUS");
        return;
    };
    let mut imp = coppercraft_altium_import::import(&prj).unwrap();
    let bi = imp.project.boards.iter().position(|b| b.components.iter().any(|c| c.footprint.items.iter().any(|i| matches!(i.kind, Kind::Pad(_))))).expect("a board with components");
    let file = imp.project.boards[bi].file.clone();
    let orig = PcbDoc::read(&original(&prj, &file)).unwrap();
    let b = &mut imp.project.boards[bi];
    let nets = b.nets.len() as u32;
    let (ci, k) = b
        .components
        .iter()
        .enumerate()
        .find_map(|(ci, c)| c.footprint.items.iter().position(|i| matches!(&i.kind, Kind::Pad(p) if p.bottom.is_none() && matches!(p.shape, PadShape::Round | PadShape::Rect) && p.hole.as_ref().is_none_or(|h| h.slot.is_none()))).map(|k| (ci, k)))
        .expect("a plain round or rectangular pad");
    let item = &mut b.components[ci].footprint.items[k];
    let pi = item.origin.as_ref().unwrap().index as usize;
    let net = coppercraft_model::pcb::NetId(item.net.map_or(0, |n| (n.0 + 1) % nets));
    item.net = Some(net);
    let Kind::Pad(p) = &mut item.kind else { unreachable!() };
    p.net = Some(net);
    p.size = p.size + pt(DX, DX);
    p.shape = if p.shape == PadShape::Round { PadShape::Rect } else { PadShape::Round };
    p.name = format!("{}X", p.name);
    let want_pad = p.clone();
    let ti = b.items.iter().position(|i| matches!(i.kind, Kind::Text(_)) && i.origin.as_ref().is_some_and(|o| o.stream == "Texts6"));
    let mut want_text = None;
    if let Some(ti) = ti
        && let idx = b.items[ti].origin.as_ref().unwrap().index as usize
        && let Kind::Text(t) = &mut b.items[ti].kind
    {
        t.height += DX;
        t.stroke += DX / 10;
        t.font = coppercraft_model::pcb::TextFont::TrueType { family: "JetBrains Mono".into(), bold: true, italic: false };
        want_text = Some((idx, t.clone()));
    }
    let (files, r) = coppercraft_altium_import::writeback::render(&imp.project, &prj).unwrap();
    assert!(r.warnings.iter().all(|w| w.contains("no longer suits")), "{} warnings", r.warnings.len());
    assert_eq!(r.changed.get("Pads6"), Some(&1));
    assert_eq!(r.changed.get("Texts6").copied(), want_text.as_ref().map(|_| 1));
    let doc = PcbDoc::from_bytes(&files.iter().find(|(f, _)| f.rsplit('/').next() == Some(file.as_str())).unwrap().1).unwrap();
    for ((s, a), (_, b)) in owned(&orig).into_iter().zip(owned(&doc)) {
        let differ: Vec<usize> = (0..a.len()).filter(|&i| a[i].1 != b[i].1).collect();
        let want = match s {
            "Pads6" => vec![pi],
            "Texts6" => want_text.iter().map(|(i, _)| *i).collect(),
            _ => vec![],
        };
        assert_eq!(differ, want, "{s}: only the edited records change");
    }
    let back = coppercraft_altium_import::board(&mut coppercraft_model::Project::new("back"), &doc, &file, &mut vec![]);
    let Kind::Pad(got) = &back.components[ci].footprint.items[k].kind else { panic!("the pad is still a pad") };
    let close = |a: coppercraft_model::geom::Point, b: coppercraft_model::geom::Point| (a.x - b.x).abs() <= 3 && (a.y - b.y).abs() <= 3;
    assert!(close(got.size, want_pad.size) && got.shape == want_pad.shape && got.net == want_pad.net && got.name == want_pad.name, "the pad came back as edited");
    if let Some((i, t)) = want_text {
        let got = back.items.iter().find_map(|it| match &it.kind {
            Kind::Text(x) if it.origin.as_ref().is_some_and(|o| o.stream == "Texts6" && o.index as usize == i) => Some(x.clone()),
            _ => None,
        });
        let got = got.expect("the text is still there");
        assert!((got.height - t.height).abs() <= 3 && (got.stroke - t.stroke).abs() <= 3, "the text came back as edited");
        assert_eq!(got.font, t.font, "the text's font came back as edited");
    }
    println!("pad and text edits: {} records changed", r.changed.values().sum::<usize>());
}

/// Rename and lock one component and change the string of one free text: Components6 gets the
/// new SOURCEDESIGNATOR and LOCKED, the component's designator texts (narrow and wide strings)
/// follow, the free text changes, and nothing else does.
#[test]
fn corpus_designator_rename_and_text_string_round_trip() {
    use coppercraft_altium::pcb::Primitive;
    let Some(prj) = coppercraft_altium::corpus_files(&["PrjPcb"]).into_iter().next() else {
        coppercraft_skips::skip("corpus_designator_rename_and_text_string_round_trip", "COPPERCRAFT_CORPUS");
        return;
    };
    let mut imp = coppercraft_altium_import::import(&prj).unwrap();
    let bi = imp.project.boards.iter().position(|b| b.components.iter().any(|c| c.footprint.items.iter().any(|i| matches!(i.kind, Kind::Pad(_))))).expect("a board with components");
    let file = imp.project.boards[bi].file.clone();
    let orig = PcbDoc::read(&original(&prj, &file)).unwrap();
    let b = &mut imp.project.boards[bi];
    let is_des = |t: &coppercraft_altium::pcb::Text| t.prim().sub(0).get(41) == Some(&1);
    // The component with the most designator texts that hold its designator.
    let des_texts = |c: usize, d: &str| (0..orig.texts().len()).filter(|&t| orig.texts()[t].component() == Some(c as u16) && is_des(&orig.texts()[t]) && orig.text_string(&orig.texts()[t]) == d).collect::<Vec<_>>();
    let ci = (0..b.components.len()).filter(|&c| b.components[c].origin.as_ref().is_some_and(|o| o.index as usize == c)).max_by_key(|&c| des_texts(c, &b.components[c].designator).len()).unwrap();
    let old = b.components[ci].designator.clone();
    let want_texts = des_texts(ci, &old);
    let new = format!("{old}WB");
    let c = &mut *b.components[ci];
    for i in &mut c.footprint.items {
        if let Kind::Text(t) = &mut i.kind
            && t.text == c.designator
        {
            t.text = new.clone();
        }
    }
    c.designator = new.clone();
    c.locked = !c.locked;
    let locked = c.locked;
    // A free text (no component, not a designator or comment).
    let free = b.items.iter().position(|i| matches!(i.kind, Kind::Text(_)) && i.origin.as_ref().is_some_and(|o| o.stream == "Texts6" && orig.texts()[o.index as usize].component().is_none()));
    let mut want_free = None;
    if let Some(fi) = free
        && let idx = b.items[fi].origin.as_ref().unwrap().index as usize
        && let Kind::Text(t) = &mut b.items[fi].kind
    {
        t.text = format!("{} WB", t.text);
        want_free = Some((idx, t.text.clone()));
    }
    let (files, r) = coppercraft_altium_import::writeback::render(&imp.project, &prj).unwrap();
    // Name the kind of each warning only: their text carries designators.
    let kinds: Vec<&str> = r.warnings.iter().map(|w| ["parameters of", "new footprint name", "designator text", "comment text", "not written back yet", "deleted"].into_iter().find(|k| w.contains(k)).unwrap_or("other")).collect();
    assert!(r.warnings.is_empty(), "warnings: {kinds:?}");
    assert_eq!(r.changed.get("Components6"), Some(&1));
    assert_eq!(r.changed.get("Texts6").copied().unwrap_or(0), want_texts.len() + usize::from(want_free.is_some()));
    let doc = PcbDoc::from_bytes(&files.iter().find(|(f, _)| f.rsplit('/').next() == Some(file.as_str())).unwrap().1).unwrap();
    assert_eq!(doc.designator(ci).as_deref(), Some(new.as_str()), "SOURCEDESIGNATOR is the new name");
    let differ: Vec<usize> = (0..orig.components().len()).filter(|&i| orig.components()[i] != doc.components()[i]).collect();
    assert_eq!(differ, vec![ci], "only the renamed Components6 record changes");
    for ((s, a), (_, bb)) in owned(&orig).into_iter().zip(owned(&doc)) {
        let differ: Vec<usize> = (0..a.len()).filter(|&i| a[i].1 != bb[i].1).collect();
        let mut want = if s == "Texts6" { want_texts.clone() } else { vec![] };
        if s == "Texts6" {
            want.extend(want_free.iter().map(|(i, _)| *i));
            want.sort_unstable();
        }
        assert_eq!(differ, want, "{s}: only the renamed texts change");
    }
    for &t in &want_texts {
        assert_eq!(doc.text_string(&doc.texts()[t]), new, "a designator text shows the new name");
        assert_eq!(doc.texts()[t].text(), new, "the narrow copy follows");
    }
    let back = coppercraft_altium_import::board(&mut coppercraft_model::Project::new("back"), &doc, &file, &mut vec![]);
    assert_eq!(back.components[ci].designator, new);
    assert_eq!(back.components[ci].locked, locked);
    if let Some((i, want)) = &want_free {
        assert_eq!(&doc.text_string(&doc.texts()[*i]), want, "the free text has its new string");
    }
    println!("designator rename: {} designator texts, free text {}", want_texts.len(), want_free.is_some());
}

/// Through-hole pads with a different top and bottom: Altium stores the stacks by board side,
/// the model by footprint side, so on a bottom part they swap on import, an untouched board comes
/// back byte for byte, and flipping a part swaps Altium's stacks while the footprint stays put.
#[test]
fn corpus_through_hole_stacks_follow_the_side() {
    use coppercraft_altium::pcb::{Layer as AL, Pad, Primitive};
    use coppercraft_model::pcb::PadShape;
    // Shape bytes as Altium stores them.
    const ROUND: u8 = 1;
    const RECT: u8 = 2;
    let Some(prj) = coppercraft_altium::corpus_files(&["PrjPcb"]).into_iter().next() else {
        coppercraft_skips::skip("corpus_through_hole_stacks_follow_the_side", "COPPERCRAFT_CORPUS");
        return;
    };
    let imp = coppercraft_altium_import::import(&prj).unwrap();
    let Some(b) = imp.project.boards.iter().find(|b| b.components.iter().any(|c| c.footprint.items.iter().any(|i| matches!(i.kind, Kind::Pad(_))))) else {
        coppercraft_skips::skip("corpus_through_hole_stacks_follow_the_side", "a corpus board with a part having a pad");
        return;
    };
    let file = b.file.clone();
    let bytes = std::fs::read(original(&prj, &file)).unwrap();
    let mut doc = PcbDoc::from_bytes(&bytes).unwrap();
    let on_bottom = |doc: &PcbDoc, c: u16| doc.components()[c as usize].get("LAYER").is_some_and(|l| l.eq_ignore_ascii_case("BOTTOM"));
    let plain = |p: &Pad| p.layer() == AL::MultiLayer && p.hole() > 0 && p.component().is_some() && p.prim().sub(5).get(532) != Some(&9);
    let picks: Vec<(usize, bool)> = [true, false].into_iter().filter_map(|bottom| (0..doc.pads().len()).find(|&i| plain(&doc.pads()[i]) && on_bottom(&doc, doc.pads()[i].component().unwrap()) == bottom).map(|i| (i, bottom))).collect();
    if picks.is_empty() {
        coppercraft_skips::skip("corpus_through_hole_stacks_follow_the_side", "a corpus board with a through-hole pad");
        return;
    }
    // A rectangular top and a larger round bottom, as Altium stores them (board sides).
    let mut small = vec![];
    for &(i, _) in &picks {
        let p = &mut doc.pads_mut()[i];
        let (x, y) = (p.top_size_x(), p.top_size_y());
        p.set_shapes(RECT, RECT, ROUND);
        p.set_bottom_size_x(x + DU);
        p.set_bottom_size_y(y + DU);
        small.push(x);
    }
    let patched = coppercraft_altium::patch::pcb_doc(&doc, &bytes).unwrap();
    let path = scratch("stacks").join(&file);
    std::fs::write(&path, &patched).unwrap();

    let mut imp = coppercraft_altium_import::import(&path).unwrap();
    let model = |b: &coppercraft_model::pcb::Board, i: usize| {
        b.components.iter().enumerate().find_map(|(ci, c)| {
            c.footprint.items.iter().find_map(|it| match &it.kind {
                Kind::Pad(p) if it.origin.as_ref().is_some_and(|o| o.stream == "Pads6" && o.index as usize == i) => Some((ci, p.clone())),
                _ => None,
            })
        })
    };
    let mut before = vec![];
    for &(i, bottom) in &picks {
        let (ci, p) = model(&imp.project.boards[0], i).expect("the pad is on its part");
        let (top, under) = ((p.shape, p.size), p.bottom.expect("the stacks differ"));
        // The footprint's top is the board's top on a top part and the board's bottom on a bottom part.
        let (rect, round) = if bottom { (under, top) } else { (top, under) };
        assert!(rect.0 == PadShape::Rect && round.0 == PadShape::Round && round.1.x > rect.1.x, "bottom part {bottom}: the stacks land on the right footprint sides");
        before.push((ci, p));
    }
    let (files, r) = coppercraft_altium_import::writeback::render(&imp.project, &path).unwrap();
    assert!(r.warnings.is_empty() && r.changed.is_empty(), "{} warnings, {} streams changed", r.warnings.len(), r.changed.len());
    assert!(files[0].1 == patched, "an untouched board comes back byte for byte");

    for (ci, _) in &before {
        let pl = &mut imp.project.boards[0].components[*ci].placement;
        pl.mirror = !pl.mirror;
    }
    let (files, r) = coppercraft_altium_import::writeback::render(&imp.project, &path).unwrap();
    // Moving parts moves copper under and around the pours, so they are named for repouring.
    assert!(r.warnings.iter().all(|w| w.contains("no longer suits")), "{} warnings", r.warnings.len());
    let out = PcbDoc::from_bytes(&files[0].1).unwrap();
    for (k, &(i, _)) in picks.iter().enumerate() {
        let p = &out.pads()[i];
        assert_eq!((p.top_shape(), p.bottom_shape()), (ROUND, RECT), "the flipped pad's stacks swap board sides");
        assert_eq!((p.top_size_x(), p.bottom_size_x()), (small[k] + DU, small[k]));
    }
    let back = coppercraft_altium_import::board(&mut coppercraft_model::Project::new("back"), &out, &file, &mut vec![]);
    for (k, &(i, _)) in picks.iter().enumerate() {
        let (_, p) = model(&back, i).unwrap();
        let w = &before[k].1;
        assert!(p.shape == w.shape && p.bottom.map(|b| b.0) == w.bottom.map(|b| b.0) && (p.size.x - w.size.x).abs() <= 3, "the footprint's own stacks are unchanged by the flip");
    }
    println!("through-hole stacks: {} pads (bottom part {}, top part {})", picks.len(), picks.iter().any(|p| p.1), picks.iter().any(|p| !p.1));
}

/// Pours on the local test board: one vertex moved and the net changed, then a whole pour moved
/// (one with arc edges when the board has one). The Polygons6 record is rewritten, the fill
/// regions keep their shape (taking the new net, or moving with the pour), the report asks for a
/// repour in Altium, and re-importing gives the edited pour.
#[test]
fn corpus_pour_edits_round_trip() {
    use coppercraft_altium::pcb::Primitive;
    use coppercraft_model::pcb::{NetId, Pour};
    let Some(prj) = coppercraft_altium::corpus_files(&["PrjPcb"]).into_iter().next() else {
        coppercraft_skips::skip("corpus_pour_edits_round_trip", "COPPERCRAFT_CORPUS");
        return;
    };
    let src = coppercraft_altium_import::import(&prj).unwrap();
    let pours = |b: &coppercraft_model::pcb::Board| -> Vec<(usize, u32)> {
        b.items.iter().enumerate().filter_map(|(k, it)| match (&it.kind, &it.origin) {
            (Kind::Pour(p), Some(o)) if o.stream == "Polygons6" && !p.fill.is_empty() => Some((k, o.index)),
            _ => None,
        }).collect()
    };
    let Some(bi) = src.project.boards.iter().position(|b| !pours(b).is_empty()) else {
        coppercraft_skips::skip("corpus_pour_edits_round_trip", "a corpus board with a pour");
        return;
    };
    let file = src.project.boards[bi].file.clone();
    let bytes = std::fs::read(original(&prj, &file)).unwrap();
    let doc = PcbDoc::from_bytes(&bytes).unwrap();
    let arcs = |pi: u32| doc.polygons()[pi as usize].pairs().iter().any(|(k, v)| k.starts_with("KIND") && v.trim() == "1");
    let fills = |d: &PcbDoc, pi: u32| d.regions().iter().chain(d.shape_regions()).filter(|r| r.polygon() == Some(pi as u16)).map(|r| r.net()).collect::<Vec<_>>();
    let pour = |b: &coppercraft_model::pcb::Board, pi: u32| -> (Pour, Option<NetId>) {
        b.items.iter().find_map(|it| match &it.kind {
            Kind::Pour(p) if it.origin.as_ref().is_some_and(|o| o.stream == "Polygons6" && o.index == pi) => Some((p.clone(), it.net)),
            _ => None,
        }).expect("the pour is still there")
    };
    let list = pours(&src.project.boards[bi]);

    // One vertex moved 10 mil up and right, and a new net, on a pour without arcs.
    if let Some(&(k, pi)) = list.iter().find(|&&(_, pi)| !arcs(pi)) {
        let mut imp = src.clone();
        let it = &mut imp.project.boards[bi].items[k];
        let n = doc.nets().len() as u32;
        let to = NetId(it.net.map_or(0, |NetId(v)| (v + 1) % n));
        it.net = Some(to);
        let Kind::Pour(p) = &mut it.kind else { unreachable!() };
        p.net = Some(to);
        p.outline[1].x += DX;
        p.outline[1].y += DX;
        let want = p.clone();
        let (files, r) = coppercraft_altium_import::writeback::render(&imp.project, &prj).unwrap();
        let regions = fills(&doc, pi).len();
        assert_eq!(r.changed.get("Polygons6"), Some(&1));
        assert_eq!(r.changed.values().sum::<usize>(), 1 + regions, "only the pour and its fill regions change");
        assert!(r.warnings.len() <= 2 && !r.warnings.is_empty() && r.warnings.iter().all(|w| w.contains("repour")), "{} warnings", r.warnings.len());
        let (_, out) = files.iter().find(|(f, _)| f.rsplit('/').next() == Some(file.as_str())).unwrap();
        let out = PcbDoc::from_bytes(out).unwrap();
        for (j, rec) in out.polygons().iter().enumerate() {
            assert!(j == pi as usize || rec.raw() == doc.polygons()[j].raw(), "other pours are untouched");
        }
        assert!(fills(&out, pi).iter().all(|&v| v == Some(to.0 as u16)) && fills(&out, pi).len() == regions, "the fill keeps its regions and takes the new net");
        let back = coppercraft_altium_import::board(&mut coppercraft_model::Project::new("back"), &out, &file, &mut vec![]);
        let (got, net) = pour(&back, pi);
        assert_eq!(net, Some(to));
        assert!(got.outline == want.outline, "the moved vertex comes back");
        assert_eq!(got.fill.len(), want.fill.len());
        println!("pour vertex and net: 1 Polygons6 record, {regions} fill regions renetted");
    }

    // A whole pour moved 10 mil right and 10 mil down, arcs and all.
    let &(k, pi) = list.iter().find(|&&(_, pi)| arcs(pi)).unwrap_or(&list[0]);
    let mut imp = src.clone();
    let Kind::Pour(p) = &mut imp.project.boards[bi].items[k].kind else { unreachable!() };
    let was = p.clone();
    p.outline.iter_mut().for_each(|q| *q = pt(q.x + DX, q.y - DX));
    let (files, r) = coppercraft_altium_import::writeback::render(&imp.project, &prj).unwrap();
    assert_eq!(r.changed.get("Polygons6"), Some(&1));
    assert!(r.warnings.len() <= 2 && !r.warnings.is_empty() && r.warnings.iter().all(|w| w.contains("repour")), "{} warnings", r.warnings.len());
    let (_, out) = files.iter().find(|(f, _)| f.rsplit('/').next() == Some(file.as_str())).unwrap();
    let out = PcbDoc::from_bytes(out).unwrap();
    let back = coppercraft_altium_import::board(&mut coppercraft_model::Project::new("back"), &out, &file, &mut vec![]);
    let (got, _) = pour(&back, pi);
    let near = |a: &coppercraft_model::geom::Point, b: &coppercraft_model::geom::Point| (a.x - b.x - DX).abs() <= 3 && (a.y - b.y + DX).abs() <= 3;
    assert!(got.outline.len() == was.outline.len() && got.outline.iter().zip(&was.outline).all(|(a, b)| near(a, b)), "the outline moved whole");
    assert!(got.fill.len() == was.fill.len() && got.fill.iter().zip(&was.fill).all(|(a, b)| a.outline.len() == b.outline.len() && a.outline.iter().zip(&b.outline).all(|(a, b)| near(a, b))), "the fill moved with it");
    println!("pour move: arcs {}, {} fill regions moved", arcs(pi), got.fill.len());
}

#[test]
fn corpus_sheet_edits_round_trip() {
    use coppercraft_altium::sch::SchDoc;
    use coppercraft_model::sch::Kind as S;
    let Some(prj) = coppercraft_altium::corpus_files(&["PrjPcb"]).into_iter().next() else {
        coppercraft_skips::skip("corpus_sheet_edits_round_trip", "COPPERCRAFT_CORPUS");
        return;
    };
    let src_dir = prj.parent().unwrap().to_path_buf();
    let mut imp = coppercraft_altium_import::import(&prj).unwrap();
    let read = |bytes: &[u8]| SchDoc::from_compound(Compound::from_bytes(bytes).unwrap()).unwrap();
    // Sheets may sit in folders below the project: find each original by its file name.
    let (plain, _) = coppercraft_altium_import::writeback::render(&imp.project, &prj).unwrap();
    let rel = |name: &str| plain.iter().map(|(f, _)| f.clone()).find(|f| f.rsplit('/').next() == Some(name)).unwrap();
    // A sheet with a part whose records are all text, a wire and a net label.
    let mut pick = None;
    for (si, sh) in imp.project.sheets.iter().enumerate() {
        let orig = read(&std::fs::read(src_dir.join(rel(&sh.file))).unwrap());
        let objs = orig.objects();
        let owned = |i: usize| {
            let mut out = vec![i];
            let mut k = 0;
            while k < out.len() {
                let o = out[k];
                out.extend(objs.iter().enumerate().filter(|(_, r)| r.owner_index() == Some(o)).map(|(j, _)| j));
                k += 1;
            }
            out
        };
        let find = |f: &dyn Fn(&S) -> bool| sh.items.iter().position(|it| it.origin.as_ref().is_some_and(|o| o.stream == "FileHeader") && f(&it.kind));
        let comp = sh.items.iter().position(|it| {
            matches!(it.kind, S::Component(_)) && it.origin.as_ref().is_some_and(|o| owned(o.index as usize).iter().all(|&k| objs[k].is_text()))
        });
        if let (Some(c), Some(w), Some(l)) = (comp, find(&|k: &S| matches!(k, S::Wire { .. })), find(&|k: &S| matches!(k, S::NetLabel(_)))) {
            let idx = |i: usize| sh.items[i].origin.as_ref().unwrap().index as usize;
            let mut expect = owned(idx(c));
            expect.extend([idx(w), idx(l)]);
            pick = Some((si, c, w, l, expect));
            break;
        }
    }
    let Some((si, c, w, l, expect)) = pick else { panic!("no sheet with a part, a wire and a net label") };
    let d = pt(2_540_000, -2_540_000);
    let sh = &mut imp.project.sheets[si];
    let file = sh.file.clone();
    if let S::Component(p) = &mut sh.items[c].kind {
        p.placement.at = p.placement.at + d;
        p.designator.push('X');
    }
    if let S::Wire { points, .. } = &mut sh.items[w].kind {
        points.iter_mut().for_each(|q| *q = *q + d);
    }
    if let S::NetLabel(n) = &mut sh.items[l].kind {
        n.at = n.at + d;
        n.text.push('X');
        n.angle = (n.angle + 90.0).rem_euclid(360.0);
    }
    let (files, r) = coppercraft_altium_import::writeback::render(&imp.project, &prj).unwrap();
    assert!(r.warnings.is_empty(), "{} warnings", r.warnings.len());
    let out = &files.iter().find(|(f, _)| f.rsplit('/').next() == Some(file.as_str())).unwrap().1;
    let (orig, back) = (read(&std::fs::read(src_dir.join(rel(&file))).unwrap()), read(out));
    assert_eq!(orig.objects().len(), back.objects().len());
    let differ: Vec<usize> = (0..orig.objects().len()).filter(|&i| orig.objects()[i] != back.objects()[i]).collect();
    assert!(differ.iter().all(|i| expect.contains(i)), "only the edited records change");
    for i in [c, w, l] {
        assert!(differ.contains(&(imp.project.sheets[si].items[i].origin.as_ref().unwrap().index as usize)));
    }
    assert_eq!(r.changed.get("FileHeader"), Some(&differ.len()));
    assert!(orig.header.records[0] == back.header.records[0]);
    // Read back, the sheet is the edited one.
    let mut scratch = coppercraft_model::Project::new(&imp.project.name);
    scratch.params.clone_from(&imp.project.params);
    let again = coppercraft_altium_import::sheet(&mut scratch, &back, &file, &mut vec![]);
    let edited = &imp.project.sheets[si];
    assert_eq!(again.items.len(), edited.items.len());
    for (a, b) in again.items.iter().zip(&edited.items) {
        assert!(a.origin == b.origin && a.kind == b.kind, "re-imported sheet matches the edit");
    }
    for (f, bytes) in &files {
        if f.rsplit('/').next() != Some(file.as_str()) {
            assert!(std::fs::read(src_dir.join(f)).unwrap() == *bytes, "a file that was not edited changed");
        }
    }
    println!("sheet edit: {} FileHeader records changed ({} owned by the part), re-import matches", differ.len(), expect.len() - 2);
}
