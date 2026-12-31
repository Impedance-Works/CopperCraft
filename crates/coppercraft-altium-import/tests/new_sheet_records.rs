//! What Altium writes for every object of a sheet, on every public board that was looked at, is in a
//! new sheet too (#78).

use coppercraft_altium::sch::{Record, RecordType as T, SchDoc};
use coppercraft_altium::{ole::Compound, sch::RecordStream};
use coppercraft_altium_import::import;
use coppercraft_altium_import::writeback::{export, export_new, render_library, render_new};
use coppercraft_model::geom::pt;
use coppercraft_model::sch::{Component, Item, Kind, Pin, PinType, Shape, Sheet, Symbol};
use coppercraft_model::{Id, Param, Project};
use std::collections::BTreeSet;

const STEP: i64 = 254_000;

fn pin(number: &str, x: i64) -> Pin {
    Pin { number: number.into(), name: number.into(), at: pt(x, 0), length: 10 * STEP, angle: 0.0, electrical: PinType::Passive, hidden: false, hide_number: false, hide_name: false, part: 0, number_size: 0, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None }
}

fn param(name: &str, value: &str) -> Param {
    Param { name: name.into(), value: value.into() }
}

/// A part of two pins and a box.
fn part(unique_id: &str) -> Kind {
    let symbol = Symbol { pins: vec![pin("1", -10 * STEP), pin("2", 10 * STEP)], shapes: vec![Shape::Rect { a: pt(-STEP, -STEP), b: pt(STEP, STEP), width: STEP, filled: false }], ..Default::default() };
    Kind::Component(Component {
        designator: "R1".into(),
        part: 1,
        part_count: 1,
        placement: Default::default(),
        symbol,
        lib_ref: "Res".into(),
        description: "A resistor".into(),
        params: vec![param("Comment", "10k"), param("Supplier", "")],
        footprints: vec!["R0402".into(), "R0603".into()],
        unique_id: unique_id.into(),
        shown: None,
        attrs: Default::default(),
    })
}

fn sheet(name: &str, kinds: Vec<Kind>) -> Sheet {
    let items = kinds.into_iter().map(|kind| Item { id: Id::default(), origin: None, style: Default::default(), kind }.into()).collect();
    Sheet { name: name.into(), file: format!("{name}.SchDoc"), size: pt(1000 * STEP, 800 * STEP), items, params: vec![param("Title", "")], ..Default::default() }
}

fn written(sheets: Vec<Sheet>) -> Vec<SchDoc> {
    let mut p = Project::new("P");
    p.sheets.extend(sheets.into_iter().map(Into::into));
    let (files, _) = render_new(&p).unwrap();
    files.iter().filter(|f| f.0.ends_with(".SchDoc")).map(|f| SchDoc::from_compound(Compound::from_bytes(&f.1).unwrap()).unwrap()).collect()
}

fn of(doc: &SchDoc, t: T) -> Vec<(usize, &Record)> {
    doc.objects().iter().enumerate().filter(|(_, r)| r.kind() == Some(t)).collect()
}

fn texts(r: &Record, keys: &[&str]) -> Vec<String> {
    keys.iter().map(|k| r.get_str(k).unwrap_or_else(|| format!("no {k}"))).collect()
}

fn named<'a>(doc: &'a SchDoc, name: &str) -> Vec<&'a Record> {
    of(doc, T::Parameter).into_iter().map(|p| p.1).filter(|r| r.get_str("NAME").as_deref() == Some(name)).collect()
}

/// Each footprint of a part has its pin map and its parameters, both empty.
#[test]
fn a_footprint_has_its_two_lists_and_an_id() {
    let doc = &written(vec![sheet("Top", vec![part("")])])[0];
    let links = of(doc, T::Implementation);
    assert_eq!(links.len(), 2);
    for (at, link) in links {
        assert_eq!(texts(link, &["INDEXINSHEET"]), ["-1"]);
        assert_eq!(link.get_str("UNIQUEID").map(|u| u.len()), Some(8));
        let kids: Vec<_> = doc.children(at).map(|k| doc.objects()[k].kind()).collect();
        assert_eq!(kids, [Some(T::MapDefinerList), Some(T::ImplParams)]);
    }
}

#[test]
fn a_pin_has_its_type_and_its_id_as_a_hidden_parameter() {
    let doc = &written(vec![sheet("Top", vec![part("")])])[0];
    let ids = named(doc, "PinUniqueId");
    assert_eq!(ids.len(), 2);
    for (id, (at, pin)) in ids.iter().zip(of(doc, T::Pin)) {
        assert_eq!(texts(pin, &["FORMALTYPE"]), ["1"]);
        assert_eq!(id.owner_index(), Some(at));
        assert_eq!(texts(id, &["OWNERPARTID", "COLOR", "FONTID", "ISHIDDEN"]), ["-1", "8388608", "1", "T"]);
        assert_eq!(texts(id, &["LOCATION.X", "LOCATION.Y"]), texts(pin, &["LOCATION.X", "LOCATION.Y"]));
        assert_eq!(id.get_str("TEXT").map(|u| u.len()), Some(8));
    }
}

#[test]
fn a_part_and_its_texts_have_the_fields_altium_always_writes() {
    let doc = &written(vec![sheet("Top", vec![part("")])])[0];
    assert_eq!(texts(of(doc, T::Component)[0].1, &["PARTIDLOCKED", "TARGETFILENAME"]), ["T", "*"]);
    assert_eq!(texts(of(doc, T::Rectangle)[0].1, &["ISNOTACCESIBLE"]), ["T"]);
    assert_eq!(texts(of(doc, T::Designator)[0].1, &["INDEXINSHEET"]), ["-1"]);
    assert_eq!(texts(named(doc, "Comment")[0], &["INDEXINSHEET"]), ["-1"]);
    // A hidden text has a font as well, and an empty one no TEXT.
    assert_eq!(texts(named(doc, "Supplier")[0], &["FONTID", "TEXT", "INDEXINSHEET"]), ["1", "no TEXT", "no INDEXINSHEET"]);
    assert_eq!(texts(named(doc, "Title")[0], &["OWNERPARTID", "FONTID", "TEXT"]), ["-1", "1", "no TEXT"]);
}

#[test]
fn an_object_of_the_sheet_belongs_to_no_unit_of_a_part() {
    let wire = Kind::Wire { points: vec![pt(0, 0), pt(10 * STEP, 0)], style: Default::default() };
    let line = Kind::Shape(Shape::Line { a: pt(0, 0), b: pt(STEP, 0), width: STEP });
    let doc = &written(vec![sheet("Top", vec![wire, Kind::Junction { at: pt(0, 0) }, line, Kind::NoErc { at: pt(0, 0), violation: None }])])[0];
    for t in [T::Wire, T::Junction, T::Line, T::NoErc] {
        assert_eq!(texts(of(doc, t)[0].1, &["OWNERPARTID", "ISNOTACCESIBLE"]), ["-1", "no ISNOTACCESIBLE"], "{t:?}");
    }
    let has = |t: T| of(doc, t)[0].1.get_str("UNIQUEID").is_some();
    assert_eq!([T::Wire, T::NoErc, T::Junction].map(has), [true, true, false]);
}

/// No id is given twice in the project, and none that a part further on brings from Altium: the
/// second sheet's part has the id the first sheet's wire would get.
#[test]
fn no_id_is_given_twice() {
    let wire = || Kind::Wire { points: vec![pt(0, 0), pt(10 * STEP, 0)], style: Default::default() };
    let first = written(vec![sheet("Top", vec![wire()])]);
    let taken = of(&first[0], T::Wire)[0].1.get_str("UNIQUEID").unwrap();
    let docs = written(vec![sheet("Top", vec![wire(), part("")]), sheet("Next", vec![wire(), part(&taken), part("")])]);
    assert_eq!(of(&docs[1], T::Component)[0].1.get_str("UNIQUEID"), Some(taken));
    assert!(distinct_ids(&docs) > 20);
}

/// How many ids `docs` have, none of them twice.
fn distinct_ids(docs: &[SchDoc]) -> usize {
    let mut seen = BTreeSet::new();
    for r in docs.iter().flat_map(|d| d.objects()) {
        let pin = r.get_str("TEXT").filter(|_| r.get_str("NAME").as_deref() == Some("PinUniqueId"));
        for id in r.get_str("UNIQUEID").into_iter().chain(pin) {
            assert!(seen.insert(id.clone()), "{id} is given twice");
        }
    }
    seen.len()
}

/// A part placed on a sheet that is there, first one unlike all others and then two like it, each
/// in an export of its own over the files of the one before.
#[test]
fn parts_added_in_one_export_after_another_have_ids_of_their_own() {
    let dir = std::env::temp_dir().join(format!("cc-new-sheet-records-{}", std::process::id()));
    _ = std::fs::remove_dir_all(&dir);
    let mut p = Project::new("P");
    p.sheets.push(sheet("Top", vec![Kind::Junction { at: pt(0, 0) }]).into());
    let mut from = dir.join("0");
    export_new(&p, &from).unwrap();
    let mut counts = vec![];
    for n in 1..4 {
        let mut p = import(&from.join("P.PrjPcb")).unwrap().project;
        let mut kind = part("");
        if let Kind::Component(c) = &mut kind {
            c.designator = format!("R{n}");
            c.placement.at = pt(n * 100 * STEP, 100 * STEP);
        }
        p.sheets[0].items.push(Item { id: Id(1 << 40), origin: None, style: Default::default(), kind }.into());
        let to = dir.join(n.to_string());
        let report = export(&p, &from.join("P.PrjPcb"), &to).unwrap();
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        let doc = SchDoc::read(&to.join("Top.SchDoc")).unwrap();
        assert_eq!(of(&doc, T::Component).len(), n as usize);
        counts.push(distinct_ids(&[doc]));
        from = to;
    }
    // A part, its two pins and their id parameters, designator, two parameters and two footprints.
    assert_eq!([counts[1] - counts[0], counts[2] - counts[1]], [10, 10]);
    _ = std::fs::remove_dir_all(&dir);
}

/// Altium keeps no pin ids in a library.
#[test]
fn a_library_has_the_lists_but_no_pin_ids() {
    let part = coppercraft_parts::generate::chip("R", "0603").unwrap();
    let (files, _) = render_library(std::slice::from_ref(&part), &Default::default(), "L").unwrap();
    let file = Compound::from_bytes(&files.iter().find(|f| f.0.ends_with(".SchLib")).unwrap().1).unwrap();
    let data = file.streams.iter().find(|s| s.path == format!("/{}/Data", part.id)).unwrap();
    let recs = RecordStream::decode(&data.data).records;
    let count = |t: T| recs.iter().filter(|r| r.kind() == Some(t)).count();
    assert_eq!([T::Implementation, T::MapDefinerList, T::ImplParams].map(count), [1; 3]);
    assert!(!recs.iter().any(|r| r.get_str("NAME").as_deref() == Some("PinUniqueId")));
}
