//! What is made here, taken to Altium, changed there and loaded again.

use super::*;

fn via(s: &mut Session, x: &str) {
    s.run("pcb.place.via", json!({"board": 0, "at": [x, "20.000001mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
}

/// How many objects of each kind the board and the sheet have.
fn count(s: &Session) -> std::collections::BTreeMap<&'static str, usize> {
    let mut n = std::collections::BTreeMap::new();
    s.project.boards[0].items.iter().for_each(|i| *n.entry(coppercraft_vcs::pcb_object(&i.kind)).or_insert(0) += 1);
    s.project.sheets[0].items.iter().for_each(|i| *n.entry(coppercraft_vcs::sch_object(&i.kind)).or_insert(0) += 1);
    n
}

/// Move the last object of the board that `is` one, as a drag in Altium does.
fn drag(s: &mut Session, is: fn(&Kind) -> bool) {
    let i = s.project.boards[0].items.iter_mut().rfind(|i| is(&i.kind)).unwrap();
    match &mut i.kind {
        Kind::Via(v) => v.at.x += 3_000_000,
        Kind::Track { a, b, .. } => { a.y += 3_000_000; b.y += 3_000_000; }
        Kind::Text(t) => t.at.x += 3_000_000,
        k => panic!("{k:?}"),
    }
}

/// A via, a track and a text made here and moved in Altium are still one each.
#[test]
fn what_altium_moved_is_not_doubled() {
    let b = Bench::new("again-moved");
    let mut s = b.open();
    via(&mut s, "50.123456mm");
    s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["40mm", "20mm"], ["45mm", "20mm"]], "width": "0.2mm"})).unwrap();
    s.run("pcb.place.text", json!({"board": 0, "at": ["2mm", "2mm"], "text": "REV A", "layer": "top_silk", "height": "1mm"})).unwrap();
    let was = count(&s);
    b.to_altium(&mut s, false);
    // The app sees the files as they were put there; Altium saves later.
    changes(&mut s);
    b.in_altium(|s| {
        drag(s, |k| matches!(k, Kind::Via(_)));
        drag(s, |k| matches!(k, Kind::Track { .. }));
        drag(s, |k| matches!(k, Kind::Text(_)));
    });
    let r = changes(&mut s);
    assert_eq!((&r["can_keep"], &r["both"]), (&json!(true), &json!([])), "{r:#}");
    s.run("project.reload_altium", json!({"keep": true})).unwrap();
    assert_eq!(count(&s), was, "{r:#}");
    assert!(s.project.boards[0].items.iter().any(|i| matches!(&i.kind, Kind::Via(v) if (v.at.x - 53_123_456).abs() < 10)));
}

/// After a new sheet was kept, the next change in Altium loads like any other.
#[test]
fn a_new_sheet_that_was_kept_is_no_other_version() {
    let b = Bench::new("again-sheet");
    let mut s = b.open();
    s.run("sch.sheet.add", json!({"name": "Power"})).unwrap();
    s.run("sch.place.part", json!({"sheet": 1, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R9"})).unwrap();
    b.to_altium(&mut s, true);
    s.run("project.reload_altium", json!({"keep": true})).unwrap();
    assert_eq!(s.project.sheets.len(), 2);
    b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
    let r = changes(&mut s);
    assert_eq!((&r["can_keep"], &r["why"]), (&json!(true), &Value::Null), "{r:#}");
}

/// With nothing edited since the last load, nothing was changed here.
#[test]
fn what_the_trip_moved_is_no_change_here() {
    for new_files in [false, true] {
        let b = Bench::new(if new_files { "again-quiet-new" } else { "again-quiet" });
        let mut s = b.open();
        via(&mut s, "50.123456mm");
        // One covered on both sides, one on the bottom only: Altium has each with a mask of its own.
        via(&mut s, "52.123456mm");
        if let Kind::Via(v) = &mut s.project.boards[0].items.last_mut().unwrap().kind {
            v.mask.open.top = true;
        }
        s.run("pcb.place.footprint", json!({"board": 0, "part": "CAP-0805", "at": ["40.123456mm", "35.000001mm"], "designator": "C9", "rotation": 37.3, "bottom": true})).unwrap();
        if new_files {
            // Not written into a sheet that has no text to copy the look of, as the export says.
            s.run("sch.place.text", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "text": "Power input"})).unwrap();
        }
        b.to_altium(&mut s, new_files);
        s.run("project.reload_altium", json!({"keep": true})).unwrap();
        b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
        let r = changes(&mut s);
        assert_eq!(r["here"], json!([]), "new files: {new_files}: {r:#}");
        s.run("project.reload_altium", json!({})).unwrap();
    }
}

/// A sheet taken out of the project in Altium is named, before and after the load.
#[test]
fn a_sheet_removed_in_altium_is_named() {
    let b = Bench::new("again-gone");
    let mut s = crate::session();
    s.run("project.import_altium", json!({"path": b.prj})).unwrap();
    s.run("sch.sheet.add", json!({"name": "Power"})).unwrap();
    s.run("sch.place.part", json!({"sheet": 1, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R9"})).unwrap();
    b.to_altium(&mut s, true);
    let mut s = b.open();
    assert_eq!(s.project.sheets.len(), 2);
    let text = std::fs::read_to_string(&b.prj).unwrap();
    let parts: Vec<&str> = text.split_inclusive('\n').collect();
    let at = parts.iter().position(|l| l.contains("DocumentPath=Power.SchDoc")).unwrap();
    let from = (0..=at).rev().find(|k| parts[*k].starts_with('[')).unwrap();
    let to = (at..parts.len()).find(|k| parts[*k].starts_with('[')).unwrap_or(parts.len());
    std::fs::write(&b.prj, [&parts[..from], &parts[to..]].concat().concat()).unwrap();
    std::fs::remove_file(b.prj.with_file_name("Power.SchDoc")).unwrap();
    let named = |v: &Value| v.as_array().unwrap().iter().any(|x| x.as_str().unwrap().contains("sheet Power removed"));
    let r = changes(&mut s);
    assert!(named(&r["theirs"]), "{r:#}");
    let r = s.run("project.reload_altium", json!({"keep": false})).unwrap();
    assert!(named(&r["loaded"]) && s.project.sheets.len() == 1, "{r:#}");
}

/// A file that is only gone from its folder is refused by name while the project still lists it,
/// however the project file itself has changed, and nothing here is lost.
#[test]
fn a_missing_file_the_project_still_lists_is_refused() {
    for (k, (gone, listed)) in [("Board.PcbDoc", "Board.PcbDoc"), ("Main.SchDoc", "Main.SchDoc"), ("Main.SchDoc", ".\\MAIN.SCHDOC")].into_iter().enumerate() {
        let b = Bench::new(&format!("again-lost{k}"));
        let mut s = b.open();
        let was = s.project.clone();
        b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
        let text = std::fs::read_to_string(&b.prj).unwrap();
        assert!(text.contains(&format!("DocumentPath={gone}")), "{text}");
        std::fs::write(&b.prj, text.replace(&format!("DocumentPath={gone}"), &format!("DocumentPath={listed}")) + "\r\n[Parameter1]\r\nName=Rev\r\nValue=B\r\n").unwrap();
        std::fs::remove_file(b.prj.with_file_name(gone)).unwrap();
        let r = changes(&mut s);
        let why = r["why"].as_str().unwrap_or_default();
        assert!(r["state"] == "missing" && why.contains(gone) && why.contains("put it back"), "{r:#}");
        for a in [json!({}), json!({"keep": true}), json!({"keep": false})] {
            let e = s.run("project.reload_altium", a).unwrap_err().to_string();
            assert!(e.contains(gone) && e.contains("put it back"), "{e}");
        }
        assert!(s.project == was, "{gone}: something changed");
    }
}

/// What Altium removed is removed, and what was only exported to a folder stays.
#[test]
fn an_export_counts_only_when_altium_got_it() {
    for taken in [true, false] {
        let b = Bench::new(if taken { "again-taken" } else { "again-left" });
        let mut s = b.open();
        let was = count(&s);
        via(&mut s, "50.123456mm");
        let with = count(&s);
        if taken {
            b.to_altium(&mut s, false);
            changes(&mut s);
            b.in_altium(|s| {
                let k = s.project.boards[0].items.iter().rposition(|i| matches!(i.kind, Kind::Via(_))).unwrap();
                s.project.boards[0].items.remove(k);
            });
        } else {
            s.run("export.altium", json!({"dir": b.root.join("elsewhere")})).unwrap();
            b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
        }
        let r = changes(&mut s);
        assert_eq!(r["can_keep"], true, "{r:#}");
        s.run("project.reload_altium", json!({"keep": true})).unwrap();
        assert_eq!(count(&s), if taken { was } else { with }, "{r:#}");
    }
}

/// A via like the exported one, elsewhere, in files that nobody saw arrive: it is asked, not guessed.
#[test]
fn a_via_that_may_have_been_moved_is_asked_about() {
    for (from, vias) in [(true, 1), (false, 2)] {
        let b = Bench::new(if from { "again-asked-yes" } else { "again-asked-no" });
        let mut s = b.open();
        let was = count(&s).get("via").copied().unwrap_or(0);
        via(&mut s, "50.123456mm");
        b.to_altium(&mut s, false);
        b.in_altium(|s| drag(s, |k| matches!(k, Kind::Via(_))));
        let r = changes(&mut s);
        assert!(r["can_keep"] == false && r["next"].as_str().unwrap().contains("from_export"), "{r:#}");
        let asks = r["asks"].as_array().unwrap();
        assert_eq!(asks.len(), 1, "{r:#}");
        assert_eq!(asks[0]["object"], "Via", "{r:#}");
        assert_eq!(asks[0]["here"], "(50.1235, 20.0) mm", "{r:#}");
        assert_eq!(asks[0]["there"], "(53.1235, 20.0) mm", "{r:#}");
        let before = s.project.clone();
        let e = s.run("project.reload_altium", json!({"keep": true})).unwrap_err().to_string();
        assert!(e.contains("from_export") && e.contains("via at (50.1235, 20.0) mm"), "{e}");
        assert_eq!(s.project, before);
        s.run("project.reload_altium", json!({"keep": true, "from_export": from})).unwrap();
        assert_eq!(count(&s)["via"], was + vias);
    }
}

/// The change orders made here are history: loading Altium's version, with or without the changes
/// made here, keeps them.
#[test]
fn change_orders_stay_when_altium_is_loaded() {
    let b = Bench::new("again-orders");
    let mut s = b.open();
    s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["4000mil", "1000mil"], "designator": "R4"})).unwrap();
    s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
    let was = s.project.change_orders.clone();
    assert_eq!(was.len(), 1);
    b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
    for keep in [true, false] {
        s.run("project.reload_altium", json!({"keep": keep})).unwrap();
        assert_eq!(s.project.change_orders, was, "keep: {keep}");
        s.run("edit.undo", json!({})).unwrap();
    }
}

/// The import puts a pour mostly inside a larger one before it. A board saved before it did has the
/// numbers of the file: no change anybody made, and it keeps them, as does an order chosen here.
#[test]
fn a_pour_order_from_before_is_no_change() {
    let b = Bench::new("again-pour-order");
    let mut s = b.open();
    for [x0, y0, x1, y1] in [["1mm", "5mm", "40mm", "39mm"], ["20mm", "2mm", "30mm", "15mm"], ["45mm", "5mm", "59mm", "39mm"]] {
        s.run("pcb.pour.add", json!({"board": 0, "layer": "bottom", "points": [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]})).unwrap();
    }
    s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
    b.to_altium(&mut s, true);
    let file = b.prj.with_file_name("Board.PcbDoc");
    let mut doc = PcbDoc::read(&file).unwrap();
    (0..3).for_each(|k| doc.polygons_mut()[k].set("POURINDEX", &k.to_string()));
    doc.to_compound().write(&file).unwrap();
    let set = |s: &mut Session, to: Option<[u32; 3]>| {
        let mut pours: Vec<_> = s.project.boards[0].items.iter_mut().filter_map(|i| if let Kind::Pour(p) = &mut i.kind { Some(p) } else { None }).collect();
        if let Some(to) = to {
            pours.iter_mut().zip(to).for_each(|(p, n)| (p.order, p.poured) = (n, 0));
        }
        let now = [0, 1, 2].map(|k| pours[k].order);
        coppercraft_pour::adopt(&mut s.project.boards[0]);
        now
    };
    let (mut fresh, mut old, mut chosen) = (b.open(), b.open(), b.open());
    assert_eq!(set(&mut fresh, None), [1, 0, 2]);
    set(&mut old, Some([0, 1, 2]));
    set(&mut chosen, Some([2, 1, 0]));
    b.in_altium(|s| {
        place(s, "R2", "25mm", "20mm");
        let id = s.project.boards[0].items.iter().filter(|i| matches!(i.kind, Kind::Pour(_))).nth(1).unwrap().id.0;
        s.run("pcb.pour.set", json!({"board": 0, "id": id, "name": "rim"})).unwrap();
    });
    let numbers: Vec<_> = PcbDoc::read(&file).unwrap().polygons().iter().map(|r| r.get_i64("POURINDEX")).collect();
    assert_eq!(numbers, [Some(0), Some(1), Some(2)], "the file keeps its own");
    for (s, here, want) in [(&mut fresh, 0, [1, 0, 2]), (&mut old, 0, [0, 1, 2])] {
        let r = changes(s);
        assert_eq!((&r["can_keep"], r["here"].as_array().map(Vec::len), r["theirs"].as_array().map(Vec::len)), (&json!(true), Some(here), Some(2)), "{r:#}");
        s.run("project.reload_altium", json!({"keep": true})).unwrap();
        assert_eq!((set(s, None), at(s, "R2")), (want, (25, 20)));
        let named = s.project.boards[0].items.iter().any(|i| matches!(&i.kind, Kind::Pour(p) if p.name == "rim"));
        assert!(named);
    }
    let r = changes(&mut chosen);
    assert!(r["here"].as_array().is_some_and(|v| !v.is_empty()), "{r:#}");
}

/// A board imported before length tuning patterns were read gets them, and that is no change made
/// here.
#[test]
fn an_older_import_gets_its_tuning_patterns() {
    use coppercraft_altium::pcb::PropRecord;
    let b = Bench::new("tuning");
    let mut s = b.open();
    s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["5mm", "35mm"], ["8mm", "35mm"], ["8mm", "36mm"], ["9mm", "36mm"], ["9mm", "35mm"], ["12mm", "35mm"]], "width": "0.25mm"})).unwrap();
    b.to_altium(&mut s, false);
    let file = b.prj.with_file_name("Board.PcbDoc");
    let mut doc = PcbDoc::read(&file).unwrap();
    let mil = |v: i32| format!("{}mil", f64::from(v) / 10_000.0);
    let mut own: Vec<(String, String)> = [("UNIONINDEX", "5"), ("UNIONTYPE", "4"), ("GAP", "30mil"), ("STYLE", "1"), ("AMPLITUDE", "40mil"), ("MODE", "0"), ("NETNAME", "X")].map(|(k, v)| (k.into(), v.into())).to_vec();
    let mut ends = vec![];
    for (n, t) in doc.tracks_mut().iter_mut().filter(|t| t.component().is_none() && t.layer_id() == 1).enumerate() {
        assert!(t.set_union_index(5));
        ends.extend([(t.x1(), t.y1()), (t.x2(), t.y2())]);
        own.extend([("X1", t.x1()), ("Y1", t.y1()), ("X2", t.x2()), ("Y2", t.y2()), ("WIDTH", t.width())].map(|(k, v)| (format!("ACCLIST{n}{k}"), mil(v))));
    }
    assert_eq!(ends.len(), 10);
    let (a, z) = (ends.iter().min().unwrap(), ends.iter().max().unwrap());
    own.extend([("X1", a.0), ("Y1", a.1), ("X2", z.0), ("Y2", z.1), ("WIDTH", 98_425)].map(|(k, v)| (format!("LINE0{k}"), mil(v))));
    doc.smart_unions_mut().push(PropRecord::from_pairs(&own.iter().map(|(k, v)| (k.as_str(), v.clone())).collect::<Vec<_>>()));
    doc.to_compound().write(&file).unwrap();
    let mut s = b.open();
    let own = s.project.boards[0].tunings.clone();
    assert_eq!((own.len(), own[0].lanes[0].members.len()), (1, 5));
    s.project.boards[0].tunings.clear();
    s.project.boards[0].imported = coppercraft_altium_import::TUNING_REV - 1;
    b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
    let r = changes(&mut s);
    assert_eq!((&r["can_keep"], &r["here"]), (&json!(true), &json!([])), "{r:#}");
    s.run("project.reload_altium", json!({"keep": true})).unwrap();
    let now = &s.project.boards[0].tunings;
    assert_eq!((at(&s, "R2"), now.len(), &now[0].settings, &now[0].lanes[0].base), ((25, 10), 1, &own[0].settings, &own[0].lanes[0].base));
    assert!(now[0].lanes[0].members.iter().all(|m| s.project.boards[0].items.iter().any(|i| i.id == *m)));
}

/// A board imported before dimensions were read gets them, whether what was done here is kept or
/// not, and that is no change made here.
#[test]
fn an_older_import_gets_its_dimensions() {
    for keep in [true, false] {
        let b = Bench::new(&format!("dimensions-{keep}"));
        let mut s = b.open();
        for y in ["35mm", "38mm"] {
            s.run("pcb.place.dimension", json!({"board": 0, "a": ["5mm", y], "b": ["25mm", y]})).unwrap();
        }
        // Only a new file gets dimensions made here.
        b.to_altium(&mut s, true);
        let dimensions = |s: &Session| s.project.boards[0].items.iter().filter(|i| matches!(i.kind, Kind::Dimension(_))).count();
        let mut s = b.open();
        assert_eq!(dimensions(&s), 2);
        s.project.boards[0].items.retain(|i| !matches!(i.kind, Kind::Dimension(_)));
        s.project.boards[0].imported = coppercraft_altium_import::DIMENSION_REV - 1;
        b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
        let r = changes(&mut s);
        assert_eq!((&r["can_keep"], &r["here"]), (&json!(true), &json!([])), "{r:#}");
        s.run("project.reload_altium", json!({"keep": keep})).unwrap();
        assert_eq!((at(&s, "R2"), dimensions(&s)), ((25, 10), 2), "keep {keep}");
        assert_eq!(changes(&mut s)["state"], "same");
    }
}

/// A board imported before unboxed TrueType text was read on its baseline gets that, and it is no
/// change made here.
#[test]
fn an_older_import_puts_its_true_type_text_on_the_baseline() {
    let b = Bench::new("text-baseline");
    let mut s = b.open();
    s.run("pcb.place.text", json!({"board": 0, "at": ["10mm", "20mm"], "text": "NOTE", "layer": "top_silk", "height": "1.5mm", "font": "Liberation Sans"})).unwrap();
    b.to_altium(&mut s, true);
    let mut s = b.open();
    fn text(s: &mut Session) -> &mut coppercraft_model::pcb::Text {
        s.project.boards[0].items.iter_mut().find_map(|i| if let Kind::Text(t) = &mut i.kind { Some(t) } else { None }).unwrap()
    }
    let t = text(&mut s);
    assert!(t.on_baseline);
    t.on_baseline = false;
    s.project.boards[0].imported = coppercraft_altium_import::BASELINE_REV - 1;
    b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
    let r = changes(&mut s);
    assert_eq!((&r["can_keep"], &r["here"]), (&json!(true), &json!([])), "{r:#}");
    s.run("project.reload_altium", json!({"keep": true})).unwrap();
    assert!(text(&mut s).on_baseline);
    assert_eq!(changes(&mut s)["state"], "same");
}

/// A board imported before teardrops were told from plain copper gets that, and it is no change made
/// here.
#[test]
fn the_teardrops_of_an_older_import_are_no_change() {
    use coppercraft_model::pcb::RegionKind;
    let b = Bench::new("teardrops");
    let mut s = b.open();
    s.run("pcb.place.via", json!({"board": 0, "at": ["10mm", "35mm"], "diameter": "0.8mm", "hole": "0.4mm", "net": "A"})).unwrap();
    s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["10mm", "35mm"], ["20mm", "35mm"]], "width": "0.2mm", "net": "A"})).unwrap();
    assert_eq!(s.run("pcb.teardrops", json!({"board": 0, "nets": ["A"]})).unwrap()["added"], 1);
    b.to_altium(&mut s, true);
    let kind = |s: &mut Session, now: Option<RegionKind>| s.project.boards[0].items.iter_mut().find_map(|i| if let Kind::Region { kind, .. } = &mut i.kind { *kind = now.unwrap_or(*kind); Some(*kind) } else { None });
    let mut s = b.open();
    assert_eq!(kind(&mut s, Some(RegionKind::Copper)), Some(RegionKind::Copper));
    s.project.boards[0].imported = coppercraft_altium_import::TEARDROP_REV - 1;
    b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
    let r = changes(&mut s);
    assert_eq!((&r["can_keep"], &r["here"]), (&json!(true), &json!([])), "{r:#}");
    s.run("project.reload_altium", json!({"keep": true})).unwrap();
    assert_eq!((at(&s, "R2"), kind(&mut s, None)), ((25, 10), Some(RegionKind::Teardrop)));
}

/// A teardrop inside a part's footprint of an older import gets its mark too, and is no change made
/// here, also when the part has moved. Copper of a footprint put in its place since gets none.
#[test]
fn the_teardrops_in_a_footprint_of_an_older_import_are_no_change() {
    use coppercraft_model::geom::{Polygon, mm, pt};
    use coppercraft_model::pcb::{Item, Layer, RegionKind};
    let b = Bench::new("teardrops-footprint");
    let mut s = b.open();
    let id = s.project.new_id();
    let polygon = Polygon::new(vec![pt(0, 0), pt(mm(0.5), 0), pt(mm(0.5), mm(0.5))]);
    s.project.boards[0].components[0].footprint.items.push(Item { id, origin: None, net: None, kind: Kind::Region { layer: Layer::Copper(0), polygon, kind: RegionKind::Teardrop } });
    b.to_altium(&mut s, true);
    fn drop(s: &mut Session) -> &mut Item {
        s.project.boards[0].components.iter_mut().flat_map(|c| &mut c.footprint.items).find(|i| matches!(i.kind, Kind::Region { .. })).unwrap()
    }
    fn kind(i: &mut Item) -> &mut RegionKind {
        let Kind::Region { kind, .. } = &mut i.kind else { unreachable!() };
        kind
    }
    for (y, moved, replaced) in [(10, false, false), (15, true, false), (20, false, true)] {
        let mut s = b.open();
        assert_eq!(*kind(drop(&mut s)), RegionKind::Teardrop);
        *kind(drop(&mut s)) = RegionKind::Copper;
        if replaced {
            drop(&mut s).origin = None;
        }
        if moved {
            place(&mut s, "R1", "12mm", "17mm");
        }
        s.project.boards[0].imported = coppercraft_altium_import::TEARDROP_REV - 1;
        b.in_altium(|s| place(s, "R2", "25mm", &format!("{y}mm")));
        let r = changes(&mut s);
        let here = r["here"].as_array().unwrap();
        assert_eq!((&r["can_keep"], here.len()), (&json!(true), usize::from(moved || replaced)), "{r:#}");
        assert_eq!(here.iter().any(|h| h.as_str().unwrap().contains("footprint")), replaced, "{r:#}");
        s.run("project.reload_altium", json!({"keep": true})).unwrap();
        let want = if replaced { RegionKind::Copper } else { RegionKind::Teardrop };
        assert_eq!((at(&s, "R2"), *kind(drop(&mut s))), ((25, y), want));
    }
}

/// A project with a child sheet, used twice by a Repeat symbol or once under a sheet symbol, in
/// Altium files of its own.
fn two_sheets(name: &str, repeated: bool) -> Bench {
    let root = std::env::temp_dir().join(format!("coppercraft-altium-reload-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut s = crate::session();
    s.run("project.new", json!({"name": "L"})).unwrap();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s.run("sch.sheet.add", json!({"name": "Child"})).unwrap();
    s.run("sch.place.part", json!({"sheet": 1, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1", "value": "10k"})).unwrap();
    if repeated {
        s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["4000mil", "5000mil"], "name": "Repeat(Ch, 1, 2)", "file": "Child", "entries": []})).unwrap();
    } else {
        s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["4000mil", "5000mil"], "child_sheet": "Child"})).unwrap();
    }
    s.run("pcb.board.add", json!({"name": "Board"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["60mm", "40mm"]})).unwrap();
    s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
    let prj = root.join("altium/L.PrjPcb");
    s.run("export.altium", json!({"dir": root.join("altium")})).unwrap();
    Bench { root, prj }
}

fn value_of(s: &Session, designator: &str) -> Option<String> {
    s.project.sheets.iter().flat_map(|sh| &sh.items).find_map(|i| match &i.kind {
        coppercraft_model::sch::Kind::Component(c) if c.designator == designator => c.params.iter().find(|p| p.name == "Value").map(|p| p.value.clone()),
        _ => None,
    })
}

/// Change the value of R1 to `first`, export, change it to `then` and load the export back. It
/// holds what was written from here, so it says nothing against the later value: there is no
/// clash to stop `keep`.
fn changed_after_export(name: &str, repeated: bool, first: &str, then: &str) {
    let b = two_sheets(name, repeated);
    let mut s = b.open();
    s.run("sch.set_param", json!({"designator": "R1", "name": "Value", "value": first})).unwrap();
    b.to_altium(&mut s, false);
    s.run("sch.set_param", json!({"designator": "R1", "name": "Value", "value": then})).unwrap();
    let r = s.run("project.reload_altium", json!({"keep": true})).unwrap();
    assert_eq!(value_of(&s, "R1").as_deref(), Some(then), "{r:#}");
}

#[test]
fn a_value_changed_after_an_export_stays_on_a_sheet_used_twice() {
    changed_after_export("twice-value", true, "22k", "27k");
}

/// A value changed on a sheet used twice, exported over the originals, loads back with it kept.
#[test]
fn a_value_on_a_sheet_used_twice_loads_after_export() {
    let b = two_sheets("twice-value-kept", true);
    let mut s = b.open();
    s.run("sch.set_param", json!({"designator": "R1", "name": "Value", "value": "22k"})).unwrap();
    b.to_altium(&mut s, false);
    let r = s.run("project.reload_altium", json!({"keep": true})).unwrap();
    assert_eq!(value_of(&s, "R1").as_deref(), Some("22k"), "{r:#}");
}

/// A part swapped here and updated on the board loads back after an export over the originals.
#[test]
fn a_part_swapped_on_the_board_loads_after_export() {
    let b = Bench::new("swapped-board");
    let mut s = b.open();
    let want = s.library.get("RES-0805").unwrap().footprint.name.clone();
    s.run("sch.component.replace", json!({"designator": "R1", "part": "RES-0805", "connections": "leave"})).unwrap();
    s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
    b.to_altium(&mut s, false);
    let r = s.run("project.reload_altium", json!({"keep": true})).unwrap();
    let parts: Vec<_> = s.project.boards[0].components.iter().filter(|c| c.designator == "R1").collect();
    assert_eq!(parts.len(), 1, "{r:#}");
    assert_eq!(parts[0].footprint.name, want, "{r:#}");
}

/// A part added on a sheet used twice loads back after the export, also when it could not be
/// copied from a part already there.
#[test]
fn a_part_added_to_a_sheet_used_twice_loads_after_export() {
    let b = two_sheets("twice-part", true);
    let mut s = b.open();
    s.run("sch.place.part", json!({"sheet": 1, "part": "CAP-0603", "at": ["3000mil", "2000mil"], "designator": "C9", "value": "100n"})).unwrap();
    b.to_altium(&mut s, false);
    let r = s.run("project.reload_altium", json!({"keep": true})).unwrap();
    let added = s.project.sheets.iter().any(|sh| sh.items.iter().any(|i| matches!(&i.kind, coppercraft_model::sch::Kind::Component(c) if c.designator == "C9")));
    assert!(added, "{r:#}");
}

/// A part put in the place of another, which the SchDoc keeps as the old one, still loads back
/// replaced here: only CopperCraft changed it.
#[test]
fn a_part_that_could_not_be_redrawn_loads_after_export() {
    let b = two_sheets("twice-replaced", true);
    let mut s = b.open();
    s.run("sch.component.replace", json!({"designator": "R1", "part": "CAP-0603", "connections": "leave"})).unwrap();
    b.to_altium(&mut s, false);
    let r = s.run("project.reload_altium", json!({"keep": true})).unwrap();
    let replaced = s.project.sheets.iter().flat_map(|sh| &sh.items).any(|i| matches!(&i.kind, coppercraft_model::sch::Kind::Component(c) if c.designator == "R1" && c.lib_ref == "CAP-0603"));
    assert!(replaced, "{r:#}");
}

/// The same on a hierarchical design, where the top sheet opens the child once.
#[test]
fn a_value_changed_after_an_export_stays_on_a_hierarchical_sheet() {
    changed_after_export("hier-value", false, "33k", "39k");
}

/// A value changed on a hierarchical sheet, exported over the originals, loads back with it kept.
#[test]
fn a_value_on_a_hierarchical_sheet_loads_after_export() {
    let b = two_sheets("hier-value-kept", false);
    let mut s = b.open();
    s.run("sch.set_param", json!({"designator": "R1", "name": "Value", "value": "33k"})).unwrap();
    b.to_altium(&mut s, false);
    let r = s.run("project.reload_altium", json!({"keep": true})).unwrap();
    assert_eq!(value_of(&s, "R1").as_deref(), Some("33k"), "{r:#}");
}

/// A board imported before the locks of its copper were read has them after it is loaded again,
/// and that they were missing is no change made here.
#[test]
fn the_locks_of_an_older_import_are_no_change() {
    let b = Bench::new("locks");
    let mut s = b.open();
    let id = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["10mm", "35mm"], ["20mm", "35mm"]], "width": "0.2mm", "net": "A"})).unwrap()["ids"][0].as_u64().unwrap();
    s.run("pcb.lock", json!({"items": [{"in": "board", "board": 0, "id": id}]})).unwrap();
    b.to_altium(&mut s, true);
    let mut s = b.open();
    assert_eq!(s.project.boards[0].locked.len(), 1);
    s.project.boards[0].locked.clear();
    s.project.boards[0].imported = coppercraft_altium_import::TEARDROP_REV;
    b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
    let r = changes(&mut s);
    assert_eq!((&r["can_keep"], &r["here"]), (&json!(true), &json!([])), "{r:#}");
    s.run("project.reload_altium", json!({"keep": true})).unwrap();
    assert_eq!((at(&s, "R2"), s.project.boards[0].locked.len()), ((25, 10), 1));
}
