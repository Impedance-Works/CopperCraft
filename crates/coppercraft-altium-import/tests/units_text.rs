//! What a design written with no Altium original keeps of its text and of the units of its parts
//! (#925). Hand-made designs, and pin counts of the corpus.

use coppercraft_altium::pcb::{PcbDoc, Record as _};
use coppercraft_altium::sch::{RecordType as T, SchDoc};
use coppercraft_altium_import::writeback::{export_new, render_new};
use coppercraft_model::geom::{BoardPlacement, pt};
use coppercraft_model::pcb::{Board, Component as Placed, Footprint};
use coppercraft_model::sch::{Component, Item, Kind, Pin, PinType, Shape, Sheet, Symbol};
use coppercraft_model::{Id, Param, Project};
use std::path::PathBuf;

fn pin(number: &str, part: u32) -> Pin {
    Pin { number: number.into(), name: format!("P{number}"), at: pt(0, 0), length: 5_080_000, angle: 0.0, electrical: PinType::Passive, hidden: false, hide_number: false, hide_name: false, part, number_size: 0, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None }
}

/// Unit `part` of a part with `units`: its own pins, and pin 14, which every unit shares.
fn unit(id: u64, designator: &str, (part, units): (u32, u32), pins: &[&str]) -> Item {
    let mut symbol = Symbol { shapes: vec![Shape::Line { a: pt(0, 0), b: pt(2_540_000, 0), width: 0 }], ..Default::default() };
    symbol.pins = pins.iter().map(|n| pin(n, part)).chain([pin("14", 0)]).collect();
    let c = Component { designator: designator.into(), part, part_count: units, placement: Default::default(), symbol, lib_ref: "GATE".into(), description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default() };
    Item { id: Id(id), origin: None, kind: Kind::Component(c), style: Default::default() }
}

fn sheet(file: &str, items: Vec<Item>) -> Sheet {
    Sheet { name: file.trim_end_matches(".SchDoc").into(), file: file.into(), size: pt(279_400_000, 215_900_000), items: items.into_iter().map(Into::into).collect(), ..Default::default() }
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("coppercraft-units-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The file named `file` in `dir` or a folder under it.
fn found(dir: &std::path::Path, file: &str) -> Option<PathBuf> {
    let (dirs, files): (Vec<_>, Vec<_>) = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).partition(|p| p.is_dir());
    let same = |p: &PathBuf| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(file.rsplit(['/', '\\']).next().unwrap_or(file)));
    files.into_iter().find(same).or_else(|| dirs.iter().find_map(|d| found(d, file)))
}

/// Each part of a sheet with more than one unit, as (designator, pins as (unit, number)).
fn pins(doc: &SchDoc) -> Vec<(String, Vec<(i64, String)>)> {
    let objs = doc.objects();
    let many = |i: &usize| objs[*i].kind() == Some(T::Component) && objs[*i].get_i64("PARTCOUNT").unwrap_or(0) > 2;
    (0..objs.len()).filter(many).map(|i| {
        let designator = doc.designator_record(i).and_then(|d| objs[d].get_str("TEXT")).unwrap_or_default();
        // Altium also keeps the pins of display modes besides the first, which are not imported.
        let mut p: Vec<_> = doc.children(i).filter(|&k| objs[k].kind() == Some(T::Pin) && objs[k].get_i64("OWNERPARTDISPLAYMODE").unwrap_or(0) == 0).map(|k| (objs[k].get_i64("OWNERPARTID").unwrap_or(0).max(0), objs[k].get_str("DESIGNATOR").unwrap_or_default())).collect();
        p.sort();
        (designator, p)
    }).collect()
}

#[test]
fn every_placed_unit_carries_the_pins_of_the_others() {
    let mut p = Project::new("P");
    p.sheets.push(sheet("A.SchDoc", vec![unit(1, "U1", (1, 2), &["1", "2"]), unit(2, "U2", (2, 2), &["3"])]).into());
    p.sheets.push(sheet("B.SchDoc", vec![unit(3, "U1", (2, 2), &["3"]), unit(4, "U3", (1, 3), &["7"])]).into());
    let dir = folder("pins");
    let report = export_new(&p, &dir).unwrap();
    let own = |list: &[(i64, &str)]| list.iter().map(|&(u, n)| (u, n.to_string())).collect::<Vec<_>>();
    let whole = own(&[(0, "14"), (1, "1"), (1, "2"), (2, "3")]);
    let only_pins = |doc: &SchDoc| pins(doc).into_iter().map(|(_, p)| p).collect::<Vec<_>>();
    assert_eq!(only_pins(&SchDoc::read(&dir.join("A.SchDoc")).unwrap()), [whole.clone(), whole.clone()], "U2 takes its first unit from a part like it");
    assert_eq!(only_pins(&SchDoc::read(&dir.join("B.SchDoc")).unwrap()), [whole, own(&[(0, "14"), (1, "7")])]);
    let said: Vec<_> = report.warnings.iter().filter(|w| w.contains("on no sheet")).collect();
    assert!(said.len() == 1 && said[0].contains("U3 is") && !said[0].contains("U1"), "{:?}", report.warnings);
    // Reading it back gives each part its own unit only, as before.
    let back = coppercraft_altium_import::import(&dir.join("P.PrjPcb")).unwrap().project;
    let Kind::Component(c) = &back.sheets[0].items[0].kind else { panic!("no part") };
    assert_eq!(c.symbol.pins.iter().map(|p| (p.number.as_str(), p.part)).collect::<Vec<_>>(), [("1", 1), ("2", 1), ("14", 0)]);
    assert_eq!(c.symbol.shapes.len(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Altium writes the letters Windows-1252 has as one byte each.
#[test]
fn text_outside_ascii_survives() {
    let text = "10 k\u{3a9} \u{b1} 1% \u{2122}";
    let mut p = Project::new("P");
    p.params.push(Param { name: "Note".into(), value: text.into() });
    let mut it = unit(1, "U1", (1, 1), &["1"]);
    let Kind::Component(c) = &mut it.kind else { unreachable!() };
    (c.description, c.footprints) = (text.into(), vec!["R\u{b1}1".into()]);
    p.sheets.push(sheet("A.SchDoc", vec![it]).into());
    let mut b = Board { name: "B".into(), file: "B.PcbDoc".into(), ..Default::default() };
    let footprint = Footprint { name: "R\u{b1}1".into(), description: "\u{b1} 1%".into(), ..Default::default() };
    b.components.push(Placed { part: "1".into(), id: Id(20), origin: None, designator: "U1".into(), placement: BoardPlacement { at: pt(0, 0), rotation: 0.0, mirror: false }, footprint, params: vec![], unique_id: String::new(), locked: false }.into());
    p.boards.push(b.into());
    let dir = folder("text");
    export_new(&p, &dir).unwrap();
    let sch = SchDoc::read(&dir.join("A.SchDoc")).unwrap();
    let part = sch.objects().iter().find(|r| r.kind() == Some(T::Component)).unwrap();
    assert_eq!(part.get("COMPONENTDESCRIPTION"), Some(&b"10 k? \xb1 1% \x99"[..]));
    assert_eq!(part.get_str("COMPONENTDESCRIPTION").as_deref(), Some(text));
    let model = sch.objects().iter().find(|r| r.kind() == Some(T::Implementation)).unwrap();
    assert_eq!(model.get("MODELDATAFILEENTITY0"), Some(&b"R\xb11"[..]));
    let pcb = PcbDoc::read(&dir.join("B.PcbDoc")).unwrap();
    let raw = pcb.components()[0].raw();
    assert!(raw.windows(4).any(|w| w == b"=R\xb11") && !raw.windows(2).any(|w| w == b"\xc2\xb1"), "one byte a letter on the board");
    let back = coppercraft_altium_import::import(&dir.join("P.PrjPcb")).unwrap().project;
    assert_eq!(back.params.iter().find(|p| p.name == "Note").map(|p| p.value.as_str()), Some(text));
    assert!(std::fs::read(dir.join("P.PrjPcb")).unwrap().starts_with(b"\xef\xbb\xbf[Design]"));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Every real project: how many of the pins Altium keeps under its multi-unit parts are written.
#[test]
fn corpus_units_keep_their_pins() {
    let projects = coppercraft_altium::corpus_files(&["PrjPcb"]);
    if projects.is_empty() {
        coppercraft_skips::skip("corpus_units_keep_their_pins", "COPPERCRAFT_CORPUS");
        return;
    }
    let (mut checked, mut imported_projects) = (0, 0);
    for (n, prj) in projects.iter().enumerate() {
        let Ok(imported) = coppercraft_altium_import::import(prj) else { continue };
        imported_projects += 1;
        let mut p = imported.project;
        p.boards.clear();
        p.models.clear();
        for s in &mut p.sheets {
            s.items.retain(|i| matches!(i.kind, Kind::Component(_)));
            s.frame.border_color = None;
            s.items.iter_mut().for_each(|i| if let Kind::Component(c) = &mut i.kind { c.attrs = Default::default() });
        }
        let Ok((files, report)) = render_new(&p) else { panic!("project {n} is not written") };
        assert_eq!(files.len(), p.sheets.len() + 1, "project {n}: every sheet and only the sheets are written");
        let warning = report.warnings.iter().find(|w| w.contains("on no sheet")).cloned().unwrap_or_default();
        let listed = warning.split_once(": ").and_then(|(_, rest)| rest.split_once(" written without")).map_or("", |(names, _)| names);
        let listed = listed.trim_end_matches(" are").trim_end_matches(" is");
        let (shown, more) = listed.split_once(" and ").map_or((listed, 0), |(shown, n)| (shown, n.trim_end_matches(" more").parse::<usize>().unwrap_or(0)));
        let named = |d: &str| shown.split(", ").any(|name| name == d);
        let (mut parts, mut was, mut now, mut missing, mut extra, mut shared, mut unnamed) = (0, 0, 0, 0, 0, 0, 0);
        for (s, (_, bytes)) in p.sheets.iter().zip(&files[1..]) {
            let old = SchDoc::read(&found(prj.parent().unwrap(), &s.file).unwrap_or_else(|| panic!("project {n}: a sheet file is not found"))).unwrap();
            let new = SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(bytes).unwrap()).unwrap();
            let (old_parts, new_parts) = (pins(&old), pins(&new));
            assert_eq!(old_parts.len(), new_parts.len(), "project {n}: multi-unit parts on a sheet");
            for ((name, a), (new_name, b)) in old_parts.iter().zip(&new_parts) {
                assert!(name == new_name, "project {n}: a part is missing or moved");
                parts += 1;
                (was, now) = (was + a.len(), now + b.len());
                shared += a.iter().filter(|p| p.0 == 0).count();
                let lost = a.iter().filter(|p| !b.contains(p)).count();
                missing += lost;
                extra += b.iter().filter(|p| !a.contains(p)).count();
                if lost > 0 && !named(name) {
                    assert!(more > 0, "project {n}: a part lost {lost} pins with no warning naming it");
                    unnamed += 1;
                }
            }
        }
        assert!(unnamed <= more, "project {n}: {unnamed} parts lost pins without being named in the warning");
        checked += parts;
        println!("project {n}: {parts} multi-unit parts, {was} pins ({shared} shared), {now} written, {missing} missing, {extra} extra, warned: {}", !warning.is_empty());
    }
    assert!(imported_projects == 0 || checked > 0, "no multi-unit parts in {imported_projects} imported projects");
}
