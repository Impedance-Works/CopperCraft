//! Signal harnesses in a project written without the original files: the records in `/Additional`,
//! the harness type on ports and sheet entries, and the `.Harness` files.

use coppercraft_altium::ole::Compound;
use coppercraft_altium::sch::{Record, SchDoc};
use coppercraft_altium_import::import;
use coppercraft_altium_import::writeback::{export_new, render, render_new};
use coppercraft_connect::netlist;
use coppercraft_model::geom::{Point, pt};
use coppercraft_model::sch::{HarnessConnector, HarnessEntry, HarnessType, Item, Kind, LineWidth, Port, Sheet, SheetEntry, SheetSymbol, Side, Style};
use coppercraft_model::{Id, Project};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Hundreds of mils.
const STEP: i64 = 2_540_000;

fn doc(bytes: &[u8]) -> SchDoc {
    SchDoc::from_compound(Compound::from_bytes(bytes).unwrap()).unwrap()
}

/// The records of `/Additional` after its header.
fn extra(d: &SchDoc) -> &[Record] {
    d.additional.as_ref().map_or(&[], |a| &a.records[1..])
}

fn put(sheet: &mut Sheet, color: Option<u32>, kind: Kind) {
    let id = Id(1000 + sheet.id.0 * 100 + sheet.items.len() as u64);
    sheet.items.push(Item { id, origin: None, style: Style { color, ..Default::default() }, kind }.into());
}

fn connector(at: Point, side: Side, exit: Option<i64>) -> Kind {
    let entries = [("SCK", STEP / 2), ("MOSI", STEP * 5 / 2)].map(|(n, offset)| HarnessEntry { name: n.into(), offset }).to_vec();
    Kind::HarnessConnector(HarnessConnector { at, size: pt(6 * STEP, 4 * STEP), type_name: "SPI".into(), side, entries, exit })
}

/// A child sheet with a connector to each side, one of them wired to port BUS by a red harness,
/// and a top sheet with a harness on entry BUS of the child's symbol.
fn project() -> Project {
    let mut p = Project::new("harnesses");
    p.harness_types.push(HarnessType { name: "SPI".into(), signals: ["MOSI", "SCK", "CS"].map(String::from).to_vec() });
    let mut child = Sheet { id: Id(2), name: "Child".into(), file: "Child.SchDoc".into(), ..Default::default() };
    for (k, side) in [Side::Right, Side::Left, Side::Top, Side::Bottom].into_iter().enumerate() {
        put(&mut child, None, connector(pt(10 * STEP, (20 + 10 * k as i64) * STEP), side, (k == 0).then_some(STEP)));
    }
    put(&mut child, Some(0xFF_0000), Kind::SignalHarness { points: vec![pt(16 * STEP, 19 * STEP), pt(20 * STEP, 19 * STEP), pt(20 * STEP, 15 * STEP)], name: "MAIN".into(), width: Some(LineWidth::Large) });
    put(&mut child, None, Kind::Port(Port { name: "BUS".into(), at: pt(20 * STEP, 15 * STEP), width: 5 * STEP, height: STEP, ..Default::default() }));
    let mut top = Sheet { id: Id(1), name: "Top".into(), file: "Top.SchDoc".into(), ..Default::default() };
    let entries = vec![SheetEntry { name: "BUS".into(), side: Side::Right, offset: STEP, ..Default::default() }, SheetEntry { name: "EN".into(), side: Side::Right, offset: 3 * STEP, ..Default::default() }];
    put(&mut top, None, Kind::SheetSymbol(SheetSymbol { name: "U_Child".into(), file: "Child.SchDoc".into(), at: pt(10 * STEP, 20 * STEP), size: pt(10 * STEP, 8 * STEP), entries, ..Default::default() }));
    put(&mut top, None, Kind::SignalHarness { points: vec![pt(20 * STEP, 19 * STEP), pt(25 * STEP, 19 * STEP)], name: String::new(), width: None });
    p.sheets = vec![top.into(), child.into()];
    p
}

#[test]
fn a_new_sheet_has_its_harnesses_where_altium_keeps_them() {
    let (files, report) = render_new(&project()).unwrap();
    assert!(report.warnings.iter().all(|w| !w.contains("harness")), "{:?}", report.warnings);
    let file = |n: &str| &files.iter().find(|f| f.0 == n).unwrap_or_else(|| panic!("no {n}")).1;
    let child = doc(file("Child.SchDoc"));
    let kinds: Vec<i64> = extra(&child).iter().map(|r| r.get_i64("RECORD").unwrap()).collect();
    assert_eq!(kinds, [[215, 216, 216, 217].repeat(4), vec![218]].concat());
    assert_eq!(child.additional.as_ref().unwrap().records[0].get_i64("WEIGHT"), Some(17));
    for (i, r) in extra(&child).iter().enumerate().take(16) {
        // Owner 0 is left out, as Altium does.
        let owner = (i % 4 != 0 && i >= 4).then_some(i - i % 4);
        assert_eq!((r.owner_index(), r.get_bool("OWNERINDEXADDITIONALLIST") == Some(true)), (owner, i % 4 != 0), "record {i}");
    }
    // So is a whole step of 0: SCK is half a step down.
    let sck = &extra(&child)[1];
    assert_eq!((sck.get_str("DISTANCEFROMTOP"), sck.get_i64("DISTANCEFROMTOP_FRAC1")), (None, Some(500_000)));
    let ids: BTreeSet<_> = extra(&child).iter().filter_map(|r| r.get_str("UNIQUEID")).collect();
    assert_eq!(ids.len(), 4 + 8 + 1);
    // The harness type reaches the port, and the entry on the sheet above.
    let typed = |d: &SchDoc| d.objects().iter().filter_map(|r| Some((r.get_str("NAME")?, r.get_str("HARNESSTYPE")?))).collect::<Vec<_>>();
    let bus = [("BUS".to_string(), "SPI".to_string())];
    assert_eq!(typed(&child), bus);
    assert_eq!(typed(&doc(file("Top.SchDoc"))), bus);
    // The definitions, listed in the project. Only the child sheet has connectors.
    assert_eq!(file("Child.Harness"), b"SPI=MOSI,SCK,CS\n");
    assert_eq!(files.iter().filter(|f| f.0.ends_with(".Harness")).count(), 1);
    assert!(String::from_utf8_lossy(file("harnesses.PrjPcb")).contains("DocumentPath=Child.Harness\r\n"));
}

#[test]
fn harness_types_come_back_from_their_file() {
    let p = project();
    let dir = std::env::temp_dir().join(format!("coppercraft-harness-types-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    export_new(&p, &dir).unwrap();
    let back = import(&dir.join("harnesses.PrjPcb")).unwrap().project;
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(back.harness_types, p.harness_types);
}

#[test]
fn an_entry_has_the_harness_type_of_the_sheet_below_it() {
    let mut p = project();
    let mut other = (*p.sheets[1]).clone();
    (other.id, other.name, other.file) = (Id(3), "Other".into(), "Other.SchDoc".into());
    for (k, it) in other.items.iter_mut().enumerate() {
        let it = &mut **it;
        it.id = Id(1300 + k as u64);
        if let Kind::HarnessConnector(c) = &mut it.kind {
            c.type_name = "SPI2".into();
        }
    }
    p.sheets.push(other.into());
    // Side by side on the top sheet, with one harness on BUS of both.
    let entries = vec![SheetEntry { name: "BUS".into(), side: Side::Left, offset: STEP, ..Default::default() }];
    put(&mut p.sheets[0], None, Kind::SheetSymbol(SheetSymbol { name: "U_Other".into(), file: "Other.SchDoc".into(), at: pt(25 * STEP, 20 * STEP), size: pt(10 * STEP, 8 * STEP), entries, ..Default::default() }));
    let (files, _) = render_new(&p).unwrap();
    let top = doc(&files.iter().find(|f| f.0 == "Top.SchDoc").unwrap().1);
    let types: Vec<_> = top.objects().iter().filter_map(|r| r.get_str("HARNESSTYPE")).collect();
    assert_eq!(types, ["SPI", "SPI2"]);
}

#[test]
fn harnesses_come_back_from_a_new_project() {
    let p = project();
    let dir = std::env::temp_dir().join(format!("coppercraft-harnesses-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    export_new(&p, &dir).unwrap();
    let back = import(&dir.join("harnesses.PrjPcb")).unwrap().project;
    std::fs::remove_dir_all(&dir).unwrap();
    let child = back.sheets.iter().find(|s| s.name == "Child").unwrap();
    let connectors = |s: &Sheet| s.items.iter().filter_map(|i| match &i.kind { Kind::HarnessConnector(c) => Some(HarnessConnector { exit: c.exit.or(Some(if matches!(c.side, Side::Left | Side::Right) { c.size.y } else { c.size.x } / 2)), ..c.clone() }), _ => None }).collect::<Vec<_>>();
    assert_eq!(connectors(child), connectors(&p.sheets[1]));
    let lines = |s: &Sheet| s.items.iter().filter_map(|i| match &i.kind { Kind::SignalHarness { points, width, .. } => Some((points.clone(), i.style.color, *width)), _ => None }).collect::<Vec<_>>();
    assert_eq!(lines(child), lines(&p.sheets[1]));
    // The usual width and colour stay unsaid.
    let top = back.sheets.iter().find(|s| s.name == "Top").unwrap();
    assert_eq!(lines(top), lines(&p.sheets[0]));
    // Altium has no name on the harness itself: it is a net label at its start.
    let label = child.items.iter().find_map(|i| match &i.kind { Kind::NetLabel(l) => Some((l.text.as_str(), l.at)), _ => None });
    assert_eq!(label, Some(("MAIN", pt(16 * STEP, 19 * STEP))));
}

/// The harness records name their owners in their own table, so a deletion among the other objects
/// leaves them be.
#[test]
fn an_object_deleted_beside_harnesses_leaves_the_sheet() {
    let mut p = project();
    let child = &mut p.sheets[1];
    for y in [2, 4] {
        put(child, None, Kind::Wire { points: vec![pt(STEP, y * STEP), pt(5 * STEP, y * STEP)], style: Default::default() });
    }
    let entries = vec![SheetEntry { name: "EN".into(), side: Side::Right, offset: STEP, ..Default::default() }];
    put(child, None, Kind::SheetSymbol(SheetSymbol { name: "U_Leaf".into(), file: "Leaf.SchDoc".into(), at: pt(40 * STEP, 20 * STEP), size: pt(10 * STEP, 8 * STEP), entries, ..Default::default() }));
    let dir = std::env::temp_dir().join(format!("coppercraft-harness-delete-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    export_new(&p, &dir).unwrap();
    let prj = dir.join("harnesses.PrjPcb");
    let mut edited = import(&prj).unwrap().project;
    let child = edited.sheets.iter_mut().find(|s| s.name == "Child").unwrap();
    let wire = child.items.iter().position(|i| matches!(i.kind, Kind::Wire { .. })).unwrap();
    child.items.remove(wire);
    let want: Vec<Kind> = child.items.iter().map(|i| i.kind.clone()).collect();
    let was = doc(&std::fs::read(dir.join("Child.SchDoc")).unwrap());
    let (files, report) = render(&edited, &prj).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let now = doc(&files.iter().find(|f| f.0 == "Child.SchDoc").unwrap().1);
    assert_eq!(now.objects().len(), was.objects().len() - 1);
    assert!(extra(&now) == extra(&was), "the harness records changed");
    let back = coppercraft_altium_import::sheet(&mut Project::new("harnesses"), &now, "Child.SchDoc", &mut vec![]);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(back.items.iter().map(|i| i.kind.clone()).collect::<Vec<_>>(), want);
}

/// What a harness record says, without what CopperCraft does not keep: its place in the drawing
/// order, its unique id, fonts, and where the type name is drawn.
fn said(all: &[Record], r: &Record) -> Vec<(String, String)> {
    const NOT_KEPT: [&str; 7] = ["INDEXINSHEET", "UNIQUEID", "OWNERINDEX", "TEXTFONTID", "FONTID", "UNIONINDEX", "AREACOLOR"];
    let mut out: Vec<_> = r.fields().iter().map(|(k, v)| (k.to_ascii_uppercase(), String::from_utf8_lossy(v).into_owned())).collect();
    let class = r.get_i64("RECORD");
    out.retain(|(k, _)| !NOT_KEPT.contains(&k.as_str()) && (class != Some(217) || matches!(k.as_str(), "RECORD" | "TEXT")));
    if matches!(class, Some(216 | 217)) {
        let o = &all[r.owner_index().unwrap_or(0)];
        out.push(("on".into(), format!("{:?} {:?}", o.coord("LOCATION.X"), o.coord("LOCATION.Y"))));
    }
    out.sort();
    out
}

/// Every harness record of the originals is in the new files with the same content, and the nets
/// are the same. The harness types on ports and entries are only counted: an original may keep one
/// from before the harness was changed.
#[test]
fn corpus_harnesses_are_all_written() {
    let files = coppercraft_altium::corpus_files(&["PrjPcb"]);
    if files.is_empty() {
        coppercraft_skips::skip("corpus_harnesses_are_all_written", "COPPERCRAFT_CORPUS");
        return;
    }
    for (n, prj) in files.into_iter().enumerate() {
        let imp = import(&prj).unwrap();
        let (files, _) = render_new(&imp.project).unwrap();
        // Where the originals are: sheets may sit in folders below the project.
        let originals: Vec<_> = render(&imp.project, &prj).unwrap().0.into_iter().map(|f| f.0.replace('\\', "/")).collect();
        let (mut count, mut types, mut wrong) = (BTreeMap::new(), [0; 3], 0);
        for f in files.iter().filter(|f| f.0.ends_with(".SchDoc")) {
            let found: Vec<_> = originals.iter().filter(|p| Path::new(p).ends_with(&f.0)).collect();
            let [path] = found[..] else { panic!("project {n}: {} files are called what a sheet is", found.len()) };
            let (old, new) = (SchDoc::read(&prj.parent().unwrap().join(path)).unwrap(), doc(&f.1));
            let harness = |d: &SchDoc| {
                let all = extra(d);
                let mut v: Vec<_> = all.iter().filter(|r| matches!(r.get_i64("RECORD"), Some(215..=218))).map(|r| said(all, r)).collect();
                v.sort();
                v
            };
            let (a, b) = (harness(&old), harness(&new));
            for r in &a {
                *count.entry(r.iter().find(|x| x.0 == "RECORD").unwrap().1.clone()).or_insert(0) += 1;
            }
            assert_eq!(a.len(), b.len(), "project {n}: harness records missing");
            wrong += a.iter().zip(&b).filter(|(x, y)| x != y).count();
            let typed = |d: &SchDoc| -> BTreeMap<_, _> { d.objects().iter().filter(|r| matches!(r.get_i64("RECORD"), Some(16 | 18))).map(|r| ((r.get_str("NAME"), r.coord("LOCATION.X"), r.coord("LOCATION.Y"), r.get_i64("SIDE"), r.owner_index().map(|i| (d.objects()[i].coord("LOCATION.X"), d.objects()[i].coord("LOCATION.Y")))), r.get_str("HARNESSTYPE"))).collect() };
            let new = typed(&new);
            for (k, t) in typed(&old).into_iter().filter(|x| x.1.is_some()) {
                types[match new.get(&k) { Some(x) if *x == t => 0, Some(Some(_)) => 1, _ => 2 }] += 1;
            }
        }
        let nets = |p: &Project| netlist(p).nets.iter().map(|n| n.pins.iter().map(|q| (q.designator.clone(), q.pin.clone())).collect::<BTreeSet<_>>()).collect::<BTreeSet<_>>();
        let dir = std::env::temp_dir().join(format!("coppercraft-harness-corpus-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        export_new(&imp.project, &dir).unwrap();
        let back = import(&dir.join(&files[0].0)).unwrap().project;
        std::fs::remove_dir_all(&dir).unwrap();
        let (a, b) = (nets(&imp.project), nets(&back));
        println!("project {n}: records {count:?}, {wrong} not the same; harness types same, other, missing {types:?}; nets {} and {}, {} differ", a.len(), b.len(), a.symmetric_difference(&b).count());
        assert_eq!(wrong, 0, "project {n}: harness records changed");
        assert_eq!(a, b, "project {n}: the nets changed");
    }
}
