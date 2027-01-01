//! A board part written with no Altium original still names its schematic part. Hand-made designs only.

use coppercraft_altium::pcb::{PcbDoc, Primitive};
use coppercraft_model::geom::{BoardPlacement, pt};
use coppercraft_model::pcb::{Board, Component as Placed, Footprint};
use coppercraft_model::sch::{Component, Item, Kind, Sheet, SheetSymbol};
use coppercraft_model::{Id, Project};
use std::collections::BTreeMap;

fn item(id: u64, kind: Kind) -> Item {
    Item { id: Id(id), origin: None, kind, style: Default::default() }
}

fn symbol(id: u64, name: &str, file: &str) -> Item {
    item(id, Kind::SheetSymbol(SheetSymbol { name: name.into(), file: file.into(), size: pt(25_400_000, 25_400_000), ..Default::default() }))
}

/// A symbol with a sheet entry, which makes the design hierarchical.
fn entered(id: u64, name: &str, file: &str) -> Item {
    let mut it = symbol(id, name, file);
    if let Kind::SheetSymbol(s) = &mut it.kind {
        s.entries.push(coppercraft_model::sch::SheetEntry { name: "IN".into(), ..Default::default() });
    }
    it
}

fn part(id: u64, designator: &str, lib_ref: &str, unique_id: &str, unit: (u32, u32)) -> Item {
    let c = Component { designator: designator.into(), part: unit.0, part_count: unit.1, placement: Default::default(), symbol: Default::default(), lib_ref: lib_ref.into(), description: String::new(), params: vec![], footprints: vec![], unique_id: unique_id.into(), shown: None, attrs: Default::default() };
    item(id, Kind::Component(c))
}

fn placed(id: u64, designator: &str, key: &str, unique_id: &str) -> Placed {
    Placed { part: key.into(), id: Id(id), origin: None, designator: designator.into(), placement: BoardPlacement { at: pt(0, 0), rotation: 0.0, mirror: false }, footprint: Footprint { name: "R0603".into(), ..Default::default() }, params: vec![], unique_id: unique_id.into(), locked: false }
}

fn sheet(file: &str, items: Vec<Item>) -> Sheet {
    Sheet { name: file.trim_end_matches(".SchDoc").into(), file: file.into(), size: pt(279_400_000, 215_900_000), items: items.into_iter().map(Into::into).collect(), ..Default::default() }
}

/// The design written as new files: the warnings, each board record's (designator, id path,
/// library reference), and the designs read back.
fn round(name: &str, p: &Project) -> (Vec<String>, Vec<(String, String, String)>, Project) {
    let dir = std::env::temp_dir().join(format!("coppercraft-links-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let report = coppercraft_altium_import::writeback::export_new(p, &dir).unwrap();
    let doc = PcbDoc::read(&dir.join("B.PcbDoc")).unwrap();
    let get = |c: &coppercraft_altium::pcb::PropRecord, k: &str| c.get(k).unwrap_or_default();
    let records = doc.components().iter().map(|c| (get(c, "SOURCEDESIGNATOR"), get(c, "SOURCEUNIQUEID"), get(c, "SOURCELIBREFERENCE"))).collect();
    let back = coppercraft_altium_import::import(&dir.join("P.PrjPcb")).unwrap().project;
    std::fs::remove_dir_all(&dir).unwrap();
    (report.warnings, records, back)
}

/// The designator and library reference each board part's key leads to after reading back.
fn paired(p: &Project) -> Vec<(String, Option<(String, String)>)> {
    let by_id: BTreeMap<String, (String, String)> = p.sheets.iter().flat_map(|s| &s.items).filter_map(|i| match &i.kind {
        Kind::Component(c) => Some((i.id.0.to_string(), (c.designator.clone(), c.lib_ref.clone()))),
        _ => None,
    }).collect();
    p.boards[0].components.iter().map(|c| (c.designator.clone(), c.part.rsplit('/').next().and_then(|k| by_id.get(k)).cloned())).collect()
}

fn unlinked(warnings: &[String]) -> Vec<&String> {
    warnings.iter().filter(|w| w.contains("schematic part")).collect()
}

/// Parts of an imported design: on the top sheet, on a sheet used twice (each use has its own
/// path), and a part whose units are on two symbols. Their ids are Altium paths already.
#[test]
fn every_part_names_its_schematic_part_by_its_path() {
    let mut p = Project::new("P");
    p.sheets.push(sheet("Top.SchDoc", vec![
        entered(1, "LEFT", "Child.SchDoc"), entered(2, "RIGHT", "Child.SchDoc"),
        part(3, "R1", "RES", "AAAAAAAA", (1, 1)), part(4, "U1", "OPAMP", "", (2, 2)), part(5, "U1", "OPAMP", "", (1, 2)),
    ]).into());
    p.sheets.push(sheet("Child.SchDoc", vec![part(6, "C1", "CAP", "CCCCCCCC", (1, 1))]).into());
    let mut b = Board { name: "B".into(), file: "B.PcbDoc".into(), ..Default::default() };
    for c in [placed(20, "R9", "3", "\\AAAAAAAA"), placed(21, "C1A", "1/6", "\\LLLLLLLL\\CCCCCCCC"), placed(22, "C1B", "2/6", "\\RRRRRRRR\\CCCCCCCC"), placed(23, "U1", "5", "")] {
        b.components.push(c.into());
    }
    p.boards.push(b.into());
    let (warnings, records, back) = round("paths", &p);
    assert!(unlinked(&warnings).is_empty(), "{warnings:?}");
    assert_eq!(records[0], ("R9".into(), "\\AAAAAAAA".into(), "RES".into()));
    let depth = |k: usize| records[k].1.matches('\\').count();
    assert_eq!((depth(1), depth(2), depth(3)), (2, 2, 1), "{records:?}");
    assert!(records[1].1.ends_with("\\CCCCCCCC") && records[2].1.ends_with("\\CCCCCCCC") && records[1].1 != records[2].1, "{records:?}");
    assert_eq!(records.iter().map(|r| r.2.as_str()).collect::<Vec<_>>(), ["RES", "CAP", "CAP", "OPAMP"]);
    let some = |d: &str, l: &str| Some((d.to_string(), l.to_string()));
    assert_eq!(paired(&back).into_iter().map(|p| p.1).collect::<Vec<_>>(), [some("R1", "RES"), some("C1", "CAP"), some("C1", "CAP"), some("U1", "OPAMP")]);
    // The two uses of the child sheet stay two parts.
    assert_ne!(back.boards[0].components[1].part, back.boards[0].components[2].part);
}

fn last(path: &str) -> &str {
    path.rsplit('\\').next().unwrap_or_default()
}

/// Every unit has an id of its own. Altium's boards name a part by the path to its first unit's
/// sheet and the id of its last placed unit, whatever sheets those are on.
#[test]
fn a_part_of_several_units_is_named_as_altium_does() {
    let mut p = Project::new("P");
    p.sheets.push(sheet("Top.SchDoc", vec![entered(1, "LEFT", "Left.SchDoc"), entered(2, "RIGHT", "Right.SchDoc"), part(7, "U3", "GATE", "", (2, 2)), part(8, "U3", "GATE", "", (1, 2))]).into());
    p.sheets.push(sheet("Left.SchDoc", vec![part(3, "U1", "FPGA", "CCCCCCCC", (3, 4)), part(4, "U1", "FPGA", "BBBBBBBB", (2, 4))]).into());
    p.sheets.push(sheet("Right.SchDoc", vec![part(5, "U1", "FPGA", "AAAAAAAA", (1, 4)), part(6, "R1", "RES", "RRRRRRRR", (1, 1))]).into());
    let mut b = Board { name: "B".into(), file: "B.PcbDoc".into(), ..Default::default() };
    for c in [placed(20, "U1", "2/5", ""), placed(21, "R1", "2/6", ""), placed(22, "U3", "8", "")] {
        b.components.push(c.into());
    }
    p.boards.push(b.into());
    let (warnings, records, back) = round("units", &p);
    assert!(unlinked(&warnings).is_empty(), "{warnings:?}");
    let right = records[1].1.strip_suffix("\\RRRRRRRR").unwrap();
    assert_eq!(records[0], ("U1".into(), format!("{right}\\CCCCCCCC"), "FPGA".into()));
    let ids: Vec<&str> = back.sheets[0].items.iter().filter_map(|i| match &i.kind { Kind::Component(c) => Some(c.unique_id.as_str()), _ => None }).collect();
    assert_ne!(ids[0], ids[1], "two units share an id");
    assert_eq!(records[2].1, format!("\\{}", ids[0]));
    let key = |k: usize| back.boards[0].components[k].part.clone();
    let index = coppercraft_connect::channels::parts(&back);
    let index = coppercraft_connect::variants::Index::new(&index);
    assert_eq!((0..3).map(|k| index.key(&records[k].0).unwrap().to_string()).collect::<Vec<_>>(), [key(0), key(1), key(2)]);

    // A link to another of its units is kept, as long as that is on a sheet.
    for (own, unit) in [("\\XXXXXXXX\\BBBBBBBB", "BBBBBBBB"), ("\\XXXXXXXX\\GONEGONE", "CCCCCCCC")] {
        p.boards[0].components[0].unique_id = own.into();
        let (_, records, _) = round("units", &p);
        assert_eq!(last(&records[0].1), unit, "{own}");
    }
}

/// A project saved before board parts had keys: the Altium ids, then the designators, say which.
/// Two unnumbered parts are two parts.
#[test]
fn parts_without_a_key_are_found_by_id_then_designator() {
    let mut p = Project::new("P");
    p.sheets.push(sheet("Top.SchDoc", vec![part(3, "R1", "RES", "AAAAAAAA", (1, 1)), part(4, "C1", "CAP", "", (1, 1)), part(5, "R?", "RES", "", (1, 1)), part(6, "R?", "RES", "", (1, 1)), part(7, "R8", "RES", "BBBBBBBB", (1, 1))]).into());
    let mut b = Board { name: "B".into(), file: "B.PcbDoc".into(), ..Default::default() };
    // An alternate part that a variant fits keeps the variant's name on its path, as Altium has it.
    for c in [placed(20, "R7", "", "\\AAAAAAAA"), placed(21, "C1", "", ""), placed(22, "R7", "", "\\AAAAAAAA@Lite"), placed(23, "R1", "99", "\\BBBBBBBB")] {
        b.components.push(c.into());
    }
    p.boards.push(b.into());
    let (warnings, records, back) = round("keys", &p);
    assert!(unlinked(&warnings).is_empty(), "{warnings:?}");
    assert_eq!([&records[0].1, &records[2].1, &records[3].1], ["\\AAAAAAAA", "\\AAAAAAAA@Lite", "\\BBBBBBBB"]);
    let ids: Vec<&str> = back.sheets[0].items.iter().filter_map(|i| match &i.kind { Kind::Component(c) => Some(c.unique_id.as_str()), _ => None }).collect();
    assert_eq!(records[1].1, format!("\\{}", ids[1]));
    assert_ne!(ids[2], ids[3], "two parts share an id");
}

/// A part whose schematic part is gone keeps the id it had, and is named in a warning; one that
/// was only ever on the board is written without an id. The channels of a Repeat have their numbers
/// in the path, and come back as the channels they were.
#[test]
fn parts_with_no_schematic_part_are_said() {
    let mut p = Project::new("P");
    p.sheets.push(sheet("Top.SchDoc", vec![entered(1, "Repeat(CH,1,2)", "Child.SchDoc")]).into());
    p.sheets.push(sheet("Child.SchDoc", vec![part(6, "C1", "CAP", "CCCCCCCC", (1, 1))]).into());
    let mut b = Board { name: "B".into(), file: "B.PcbDoc".into(), ..Default::default() };
    for c in [placed(20, "R5", "", "\\GONEGONE"), placed(21, "M1", "", ""), placed(22, "C1.1", "1:1/6", "channel:1:1/6"), placed(23, "C1.2", "1:2/6", "channel:1:2/6")] {
        b.components.push(c.into());
    }
    p.boards.push(b.into());
    let (warnings, records, back) = round("gone", &p);
    let said = unlinked(&warnings);
    assert_eq!(said.len(), 1, "{warnings:?}");
    assert!(said[0].contains("R5") && !said[0].contains("M1") && !said[0].contains("C1"), "{said:?}");
    assert_eq!((records[0].1.as_str(), records[1].1.as_str()), ("\\GONEGONE", ""));
    let symbol = records[2].1.strip_prefix("\\1").and_then(|p| p.strip_suffix("\\CCCCCCCC")).unwrap();
    assert_eq!(records[3].1, format!("\\2{symbol}\\CCCCCCCC"));
    let channel = |k: usize| back.boards[0].components[k].part.split('/').next().unwrap().rsplit(':').next().unwrap().to_string();
    assert_eq!((channel(2), channel(3)), ("1".to_string(), "2".to_string()));
    assert_eq!((records[1].2.as_str(), records[2].2.as_str()), ("", "CAP"));
}

/// The id path of each part of the board of an export, and its warnings about what Altium compiles.
fn over(p: &Project, source: &std::path::Path, to: &std::path::Path) -> (Vec<String>, Vec<String>) {
    let r = coppercraft_altium_import::writeback::export(p, source, to).unwrap();
    let doc = PcbDoc::read(&to.join("B.PcbDoc")).unwrap();
    (doc.components().iter().map(|c| c.get("SOURCEUNIQUEID").unwrap_or_default()).collect(), r.warnings.into_iter().filter(|w| w.contains("Altium compiles") || w.contains("repeats a sheet")).collect())
}

fn folder(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("coppercraft-links-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Without a sheet entry anywhere Altium compiles every sheet beside the others, and leaves the
/// sheet symbols out of the paths (#1063). The first entry brings them in, for every part.
#[test]
fn the_symbols_are_in_a_path_only_when_the_design_follows_them() {
    let mut p = Project::new("P");
    p.sheets.push(sheet("Top.SchDoc", vec![part(3, "R1", "RES", "AAAAAAAA", (1, 1))]).into());
    p.boards.push(Board { name: "B".into(), file: "B.PcbDoc".into(), components: vec![placed(20, "R1", "3", "").into()], ..Default::default() }.into());
    let dir = folder("flat");
    let at = |n: &str| dir.join(n);
    coppercraft_altium_import::writeback::export_new(&p, &at("a")).unwrap();
    let (a, b) = (at("a").join("P.PrjPcb"), at("b").join("P.PrjPcb"));

    // A new sheet over the originals, and the same design in new files.
    let mut p = coppercraft_altium_import::import(&a).unwrap().project;
    p.sheets[0].items.push(symbol(1001, "CHILD", "Child.SchDoc").into());
    p.sheets.push(Sheet { id: Id(1002), ..sheet("Child.SchDoc", vec![part(1003, "C1", "CAP", "CCCCCCCC", (1, 1))]) }.into());
    p.boards[0].components.push(placed(1004, "C1", "1001/1003", "").into());
    p.variants.push(coppercraft_model::StoredVariant { name: "Lite".into(), not_fitted: vec![coppercraft_model::PartRef::Part { part: "1003".into(), was: "C1".into() }], ..Default::default() });
    assert_eq!(over(&p, &a, &at("b")), (vec!["\\AAAAAAAA".into(), "\\CCCCCCCC".into()], vec![]));
    let variation = |f: &std::path::Path| std::fs::read_to_string(f).unwrap().lines().filter(|l| l.contains("Designator=C1|")).map(|l| l.split('|').nth(1).unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(variation(&b), ["UniqueId=\\CCCCCCCC"]);
    let (_, records, back) = round("flat-new", &p);
    assert_eq!([&records[0].1, &records[1].1], ["\\AAAAAAAA", "\\CCCCCCCC"]);
    assert_eq!(back.boards[0].components[1].part.split('/').count(), 2);

    // Over those files with nothing changed, and with an entry on the symbol.
    let mut p = coppercraft_altium_import::import(&b).unwrap().project;
    assert_eq!(over(&p, &b, &at("c")), (vec!["\\AAAAAAAA".into(), "\\CCCCCCCC".into()], vec![]));
    assert_eq!(std::fs::read(at("c").join("B.PcbDoc")).unwrap(), std::fs::read(at("b").join("B.PcbDoc")).unwrap());
    for it in &mut p.sheets[0].items {
        if let Kind::SheetSymbol(s) = &mut it.kind {
            s.entries.push(coppercraft_model::sch::SheetEntry { name: "IN".into(), ..Default::default() });
        }
    }
    let (paths, said) = over(&p, &b, &at("d"));
    assert_eq!((paths[0].as_str(), said), ("\\AAAAAAAA", vec![]));
    assert!(paths[1].len() == 18 && paths[1].ends_with("\\CCCCCCCC"), "{paths:?}");
    assert_eq!(variation(&at("d").join("P.PrjPcb")), [format!("UniqueId={}", paths[1])]);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// What Altium compiles otherwise is said when an edit brings it about, and in new files.
#[test]
fn a_sheet_that_altium_leaves_out_or_has_once_is_said() {
    let mut p = Project::new("P");
    let r = |id, d: &str| part(id, d, "RES", "", (1, 1));
    p.sheets.push(sheet("Top.SchDoc", vec![symbol(1, "CHILD", "Child.SchDoc"), r(2, "R1")]).into());
    p.sheets.push(sheet("Child.SchDoc", vec![r(3, "R2")]).into());
    p.sheets.push(sheet("Power.SchDoc", vec![r(4, "R3")]).into());
    p.boards.push(Board { name: "B".into(), file: "B.PcbDoc".into(), ..Default::default() }.into());
    let dir = folder("said");
    let source = dir.join("a").join("P.PrjPcb");
    let about = |w: &[String]| w.iter().filter(|w| w.contains("Altium compiles") || w.contains("repeats a sheet")).cloned().collect::<Vec<_>>();
    assert_eq!(about(&coppercraft_altium_import::writeback::export_new(&p, &dir.join("a")).unwrap().warnings), [""; 0]);
    let p = coppercraft_altium_import::import(&source).unwrap().project;
    assert_eq!(over(&p, &source, &dir.join("b")).1, [""; 0]);

    // An entry makes Power another top sheet.
    let edit = |f: &dyn Fn(&mut SheetSymbol)| {
        let mut q = p.clone();
        for it in &mut q.sheets[0].items {
            if let Kind::SheetSymbol(s) = &mut it.kind {
                f(s);
            }
        }
        q
    };
    let entry = edit(&|s| s.entries.push(coppercraft_model::sch::SheetEntry { name: "IN".into(), ..Default::default() }));
    let repeat = edit(&|s| s.name = "Repeat(CH,1,2)".into());
    for (q, says) in [(&entry, ["Top, Power have no sheet symbol", "sch.set_net_scope"]), (&repeat, ["Child is used several times", "Hierarchical (sch.set_net_scope)"])] {
        let to = dir.join("edited");
        let said = over(q, &source, &to).1;
        assert!(said.len() == 1 && says.iter().all(|s| said[0].contains(s)), "{said:?}");
        assert_eq!(about(&round("said-new", q).0).len(), 1);
        // The files have it now, so the next export says nothing.
        let back = coppercraft_altium_import::import(&to.join("P.PrjPcb")).unwrap().project;
        assert_eq!(over(&back, &to.join("P.PrjPcb"), &dir.join("again")).1, [""; 0]);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The projects of the test corpus, those in folders of their own too.
fn corpus_projects() -> Vec<std::path::PathBuf> {
    fn walk(dir: &std::path::Path, depth: usize, out: &mut Vec<std::path::PathBuf>) {
        for path in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
            if path.is_dir() && depth > 0 {
                walk(&path, depth - 1, out);
            } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("PrjPcb")) {
                out.push(path);
            }
        }
    }
    let mut out = vec![];
    if let Some(dir) = coppercraft_altium::corpus_dir() {
        walk(&dir, 3, &mut out);
    }
    out.sort();
    out
}

/// Every real project: each board part that has a schematic part leads to the same one after the
/// round trip. Only the links are written, so this is quick on the largest boards too.
#[test]
fn corpus_parts_keep_their_schematic_parts() {
    let (mut projects, mut parts) = (0, 0);
    let files = corpus_projects();
    if files.is_empty() {
        coppercraft_skips::skip("corpus_parts_keep_their_schematic_parts", "COPPERCRAFT_CORPUS");
        return;
    }
    for prj in files {
        let Ok(imported) = coppercraft_altium_import::import(&prj) else { continue };
        let mut p = imported.project;
        p.name = "P".into();
        p.models.clear();
        p.images.clear();
        p.boards.truncate(1);
        let Some(b) = p.boards.first_mut() else { continue };
        b.name = "B".into();
        b.file = "B.PcbDoc".into();
        b.items.clear();
        b.shelved.clear();
        for c in &mut b.components {
            c.footprint.items.clear();
            c.footprint.bodies.clear();
        }
        for s in &mut p.sheets {
            s.items.retain(|i| matches!(i.kind, Kind::Component(_) | Kind::SheetSymbol(_)));
            for i in &mut s.items {
                if let Kind::Component(c) = &mut i.kind {
                    c.symbol = Default::default();
                    c.attrs = Default::default();
                }
            }
            s.frame.border_color = None;
        }
        // What Altium calls each part, which the export has to find by itself. The name of an
        // alternate that a variant fits is only there.
        let altium: Vec<String> = p.boards[0].components.iter().map(|c| c.unique_id.clone()).collect();
        for c in p.boards[0].components.iter_mut().filter(|c| !c.part.is_empty() && !c.unique_id.contains('@')) {
            c.unique_id.clear();
        }
        let before = paired(&p);
        let (warnings, records, back) = round(&format!("corpus{projects}"), &p);
        let after = paired(&back);
        assert_eq!(before.len(), after.len(), "project {projects}: parts");
        // Alternates that a variant fits, and parts under a mask, have no key before or after.
        let lost = before.iter().zip(&after).filter(|(b, a)| b.1.is_some() && a.1 != b.1).count();
        let paths = |p: &Project| p.boards[0].components.iter().filter(|c| c.part.contains('/')).count();
        println!("project {projects}: {} parts, {} paired before, {} after, {lost} lost, {} by a path ({} before), {} with no id, {} warnings", before.len(), before.iter().filter(|b| b.1.is_some()).count(), after.iter().filter(|b| b.1.is_some()).count(), paths(&back), paths(&p), records.iter().filter(|r| r.1.is_empty()).count(), unlinked(&warnings).len());
        // A part Altium's own board names by an id that is on no sheet is out of date there, and is
        // found by its designator.
        let ids: std::collections::BTreeSet<&str> = p.sheets.iter().flat_map(|s| &s.items).filter_map(|i| if let Kind::Component(c) = &i.kind { Some(c.unique_id.as_str()) } else { None }).collect();
        let linked: Vec<_> = before.iter().zip(&altium).zip(&records).filter(|((b, a), _)| b.1.is_some() && ids.contains(last(a))).collect();
        let same = linked.iter().filter(|((_, a), r)| last(a) == last(&r.1) && a.matches('\\').count() == r.1.matches('\\').count()).count();
        println!("project {projects}: {same} of {} named as Altium names them", linked.len());
        assert_eq!(same, linked.len(), "project {projects}: parts named otherwise than by Altium");
        assert_eq!(lost, 0, "project {projects}: parts that lost or changed their schematic part");
        projects += 1;
        parts += before.len();
    }
    println!("{projects} projects, {parts} parts");
}

/// On a repeated sheet Altium's board has two names for a part: the sheet's (C1) in the record and
/// its own (C1A) in the designator text. The board's is the part's name, the project's format
/// gives the same one, and writing the project back keeps both.
#[test]
fn channel_parts_keep_the_names_the_board_has() {
    use coppercraft_altium_import::{import, writeback::render};
    let mut p = Project::new("P");
    p.params.push(coppercraft_model::Param { name: "ChannelDesignatorFormatString".into(), value: "$Component$ChannelAlpha".into() });
    p.sheets.push(sheet("Top.SchDoc", vec![symbol(1, "LEFT", "Child.SchDoc"), symbol(2, "RIGHT", "Child.SchDoc")]).into());
    p.sheets.push(sheet("Child.SchDoc", vec![part(6, "C1", "CAP", "CCCCCCCC", (1, 1))]).into());
    let mut b = Board { name: "B".into(), file: "B.PcbDoc".into(), ..Default::default() };
    for c in [placed(21, "C1A", "1/6", ""), placed(22, "C1B", "2/6", "")] {
        b.components.push(c.into());
    }
    p.boards.push(b.into());
    let dir = std::env::temp_dir().join(format!("coppercraft-links-names-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    coppercraft_altium_import::writeback::export_new(&p, &dir).unwrap();
    // As Altium has it: the record holds the name on the sheet.
    let (file, prj) = (dir.join("B.PcbDoc"), dir.join("P.PrjPcb"));
    let mut doc = PcbDoc::read(&file).unwrap();
    doc.components_mut().iter_mut().for_each(|c| c.set("SOURCEDESIGNATOR", "C1"));
    std::fs::write(&file, doc.to_bytes().unwrap()).unwrap();

    let names = |p: &Project| p.boards[0].components.iter().map(|c| c.designator.clone()).collect::<Vec<_>>();
    let imported = import(&prj).unwrap();
    assert!(!imported.warnings.iter().any(|w| w.contains("repeated sheets")), "{:?}", imported.warnings);
    let mut q = imported.project;
    assert_eq!(names(&q), ["C1A", "C1B"]);
    let design = coppercraft_connect::channels::parts(&q);
    let index = coppercraft_connect::variants::Index::new(&design);
    assert_eq!(q.boards[0].components.iter().map(|c| index.name_of(&c.part).unwrap()).collect::<Vec<_>>(), ["C1A", "C1B"]);

    let written = |p: &Project| {
        let (files, report) = render(p, &prj).unwrap();
        let doc = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with("B.PcbDoc")).unwrap().1).unwrap();
        let sources: Vec<String> = (0..2).map(|i| doc.designator(i).unwrap()).collect();
        let texts: Vec<String> = doc.texts().iter().filter(|t| t.prim().sub(0).get(41) == Some(&1)).map(|t| doc.text_string(t)).collect();
        (sources, texts, report.changed)
    };
    let own = |v: [&str; 2]| v.map(String::from).to_vec();
    assert_eq!(written(&q), (own(["C1", "C1"]), own(["C1A", "C1B"]), BTreeMap::new()));
    // A project imported before this had both parts as C1: nothing is changed for that.
    let mut old = q.clone();
    old.boards[0].imported = 9;
    old.boards[0].components.iter_mut().for_each(|c| c.designator = "C1".into());
    assert_eq!(written(&old), (own(["C1", "C1"]), own(["C1A", "C1B"]), BTreeMap::new()));
    // The sheet's part gets a new number: both names follow. Another channel is only the board's.
    q.boards[0].components[0].designator = "C7A".into();
    q.boards[0].components[1].designator = "C1D".into();
    let (sources, texts, _) = written(&q);
    assert_eq!((sources, texts), (own(["C7", "C1"]), own(["C7A", "C1D"])));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A board part whose Altium record only has the sheet's designator (C1) takes the channel's own
/// name (C1A), from its unique id path and the project's designator format, and the placement file
/// uses that name.
#[test]
fn channel_parts_are_named_from_their_channel_when_the_board_holds_the_sheet_name() {
    let mut p = Project::new("P");
    p.params.push(coppercraft_model::Param { name: "ChannelDesignatorFormatString".into(), value: "$Component$ChannelAlpha".into() });
    p.sheets.push(sheet("Top.SchDoc", vec![symbol(1, "LEFT", "Child.SchDoc"), symbol(2, "RIGHT", "Child.SchDoc")]).into());
    p.sheets.push(sheet("Child.SchDoc", vec![part(6, "C1", "CAP", "CCCCCCCC", (1, 1))]).into());
    let mut b = Board { name: "B".into(), file: "B.PcbDoc".into(), ..Default::default() };
    for c in [placed(21, "C1", "1/6", ""), placed(22, "C1", "2/6", "")] {
        b.components.push(c.into());
    }
    p.boards.push(b.into());
    let dir = std::env::temp_dir().join(format!("coppercraft-links-channel-names-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    coppercraft_altium_import::writeback::export_new(&p, &dir).unwrap();
    let imported = coppercraft_altium_import::import(&dir.join("P.PrjPcb")).unwrap();
    let names: Vec<&str> = imported.project.boards[0].components.iter().map(|c| c.designator.as_str()).collect();
    assert_eq!(names, ["C1A", "C1B"]);
    let mut warnings = vec![];
    let s = coppercraft_outjob::PnpSettings { columns: vec!["Designator".into()], ..Default::default() };
    let (_, rows) = coppercraft_outjob::pnp_table(&imported.project, &imported.project.boards[0], None, &s, &mut warnings).unwrap();
    assert_eq!(rows, [["C1A"], ["C1B"]], "{warnings:?}");
    // With nothing edited, the board file is written back as it was.
    let (files, report) = coppercraft_altium_import::writeback::render(&imported.project, &dir.join("P.PrjPcb")).unwrap();
    let written = &files.iter().find(|f| f.0 == "B.PcbDoc").unwrap().1;
    assert!(*written == std::fs::read(dir.join("B.PcbDoc")).unwrap(), "the board file changed: {:?}", report.changed);
    // A project an older CopperCraft saved holds the sheet's names: it is said to be read
    // otherwise, not edited in Altium.
    let mut older = imported.project.clone();
    older.boards[0].imported = 16;
    older.boards[0].components.iter_mut().for_each(|c| c.designator = "C1".into());
    assert!(imported.read_otherwise(&older).is_some_and(|w| w.contains("channel") && w.contains("import it again")));
    assert_eq!(imported.read_otherwise(&imported.project), None);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A sheet nothing opens repeats a designator of the design with other parameters. The import takes
/// the board part's from the sheets under the top alone, and so does the export: nothing changed.
#[test]
fn a_sheet_outside_the_design_does_not_change_a_board_parts_parameters() {
    let rated = |id, power: &str| {
        let mut it = part(id, "R1", "RES", "AAAAAAAA", (1, 1));
        if let Kind::Component(c) = &mut it.kind {
            c.params.push(coppercraft_model::Param { name: "Power".into(), value: power.into() });
        }
        it
    };
    let mut p = Project::new("P");
    p.sheets.push(sheet("Old.SchDoc", vec![entered(1, "CHILD", "Child.SchDoc"), rated(2, "1W")]).into());
    p.sheets.push(sheet("Top.SchDoc", vec![entered(3, "CHILD", "Child.SchDoc"), rated(4, "2W"), part(5, "R2", "RES", "BBBBBBBB", (1, 1))]).into());
    p.sheets.push(sheet("Child.SchDoc", vec![part(6, "C1", "CAP", "CCCCCCCC", (1, 1))]).into());
    let mut b = Board { name: "B".into(), file: "B.PcbDoc".into(), ..Default::default() };
    b.components.push(placed(20, "R1", "4", "\\AAAAAAAA").into());
    b.components.push(placed(21, "R2", "5", "\\BBBBBBBB").into());
    p.boards.push(b.into());
    let dir = std::env::temp_dir().join(format!("coppercraft-links-outside-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    coppercraft_altium_import::writeback::export_new(&p, &dir).unwrap();
    let src = dir.join("P.PrjPcb");
    let back = coppercraft_altium_import::import(&src).unwrap().project;
    let (_, report) = coppercraft_altium_import::writeback::render(&back, &src).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(coppercraft_model::param(&back.params, coppercraft_connect::top::TOP_PARAM), Some("Top"));
    assert_eq!(coppercraft_model::param(&back.boards[0].components[0].params, "Power"), Some("2W"));
    assert!(!report.warnings.iter().any(|w| w.contains("parameters of")), "{:?}", report.warnings);
}
