//! Parts deleted here, or given another footprint, are so in the Altium file they came from too
//! (#621). Hand-made boards, and public ones when `COPPERCRAFT_CORPUS` names their folder.

use coppercraft_altium::pcb::{PcbDoc, Primitive, Record};
use coppercraft_altium_import::import;
use coppercraft_altium_import::writeback::{INDEXED, Report, export_new, render};
use coppercraft_model::geom::{BoardPlacement, pt};
use coppercraft_model::pcb::{Board, Body, Component, Footprint, Item, Kind, Layer, Net, NetId, Pad, PadShape, Text};
use coppercraft_model::{Id, Param, Project};
use std::path::{Path, PathBuf};

const MM: i64 = 1_000_000;

fn item(id: u64, net: Option<u32>, kind: Kind) -> Item {
    Item { id: Id(id), origin: None, net: net.map(NetId), kind }
}

/// A footprint with `pads` pads, a line, its designator and a 3D body.
fn footprint(name: &str, pads: i64, id: u64) -> Footprint {
    let mut f = Footprint { name: name.into(), description: format!("{name} of {pads}"), ..Default::default() };
    for k in 0..pads {
        let pad = Pad { name: (k + 1).to_string(), at: pt(k * MM, 0), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: pt(MM / 2, MM / 2), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(0)) };
        f.items.push(item(id + k as u64, Some(0), Kind::Pad(pad)));
    }
    f.items.push(item(id + 50, None, Kind::Track { layer: Layer::TopOverlay, a: pt(0, MM), b: pt(pads * MM, MM), width: 150_000 }));
    let text = Text { layer: Layer::TopOverlay, at: pt(0, 2 * MM), text: ".Designator".into(), height: MM, width: None, stroke: 150_000, angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false };
    f.items.push(item(id + 51, None, Kind::Text(text)));
    f.bodies.push(Body { height: pads * MM, ..Body::for_model(vec![pt(0, 0), pt(pads * MM, 0), pt(pads * MM, MM), pt(0, MM)], None) });
    f
}

fn part(k: i64) -> Component {
    let id = 1000 * k as u64;
    Component {
        id: Id(id),
        origin: None,
        designator: format!("R{k}"),
        placement: BoardPlacement { at: pt(10 * MM * k, 10 * MM), rotation: 0.0, mirror: false },
        footprint: footprint("OLD", 2, id + 100),
        params: vec![Param { name: "Comment".into(), value: format!("{k}k") }],
        unique_id: String::new(),
        locked: false,
        part: String::new(),
    }
}

/// A project of a board with parts R1 to R3 and a free track, as read from the Altium file at the path.
fn board(name: &str) -> (Project, PathBuf, tempfile::TempDir) {
    let dir = tempfile::Builder::new().prefix(name).tempdir().unwrap();
    let mut b = Board { name: "B".into(), file: "B.PcbDoc".into(), nets: vec![Net { name: "GND".into() }], ..Default::default() };
    b.components.extend((1..=3).map(|k| part(k).into()));
    b.items.push(item(9000, Some(0), Kind::Track { layer: Layer::Copper(0), a: pt(0, 0), b: pt(5 * MM, 0), width: 200_000 }).into());
    let mut p = Project::new("P");
    p.boards.push(b.into());
    export_new(&p, dir.path()).unwrap();
    let src = dir.path().join("B.PcbDoc");
    (import(&src).unwrap().project, src, dir)
}

fn written(p: &Project, src: &Path) -> (PcbDoc, Report) {
    let (files, r) = render(p, src).unwrap();
    let name = &p.boards[0].file;
    (PcbDoc::from_bytes(&files.iter().find(|f| f.0.rsplit('/').next() == Some(name.as_str())).unwrap().1).unwrap(), r)
}

/// A board like [`board`], with two parameters of its own in PrimitiveParameters on every part.
fn params_board(name: &str) -> (Project, PathBuf, tempfile::TempDir) {
    let dir = tempfile::Builder::new().prefix(name).tempdir().unwrap();
    let mut b = Board { name: "B".into(), file: "B.PcbDoc".into(), nets: vec![Net { name: "GND".into() }], ..Default::default() };
    for k in 1..=3 {
        let mut c = part(k);
        c.params.push(Param { name: "Tolerance".into(), value: format!("{k}%") });
        c.params.push(Param { name: "Maker".into(), value: format!("M{k}") });
        b.components.push(c.into());
    }
    b.items.push(item(9000, Some(0), Kind::Track { layer: Layer::Copper(0), a: pt(0, 0), b: pt(5 * MM, 0), width: 200_000 }).into());
    let mut p = Project::new("P");
    p.boards.push(b.into());
    export_new(&p, dir.path()).unwrap();
    let src = dir.path().join("B.PcbDoc");
    (import(&src).unwrap().project, src, dir)
}

/// Raw bytes of each PrimitiveParameters list, head and parameters.
fn raw_lists(d: &PcbDoc) -> Vec<Vec<Vec<u8>>> {
    let Some(coppercraft_altium::pcb::Data::Props(r)) = d.streams.get("PrimitiveParameters") else { return vec![] };
    let mut out = vec![];
    let mut items = r.items.iter();
    while let Some(h) = items.next() {
        let n = h.get_i64("COUNT").unwrap_or(0).max(0) as usize;
        let mut list = vec![h.raw().to_vec()];
        list.extend(items.by_ref().take(n).map(|p| p.raw().to_vec()));
        out.push(list);
    }
    out
}

/// Write `doc` back and import it again.
fn read_back(doc: &PcbDoc, src: &Path) -> Project {
    let to = src.with_file_name("Back.PcbDoc");
    doc.to_compound().write(&to).unwrap();
    import(&to).unwrap().project
}

/// The records of each stream, each with the designator of its part in place of the part's number.
fn owned(d: &PcbDoc) -> Vec<(&'static str, String, Vec<u8>)> {
    let mut out = vec![];
    let whose = |c: Option<u16>| c.map_or_else(String::new, |c| d.designator(c as usize).expect("a part of that number"));
    macro_rules! add {
        ($($s:literal $of:ident),*) => { $(out.extend(d.$of().iter().map(|r| { let mut x = r.clone(); x.set_component(None); ($s, whose(r.component()), x.raw().to_vec()) }));)* };
    }
    add!("Tracks6" tracks, "Arcs6" arcs, "Vias6" vias, "Pads6" pads, "Fills6" fills, "Texts6" texts, "Regions6" regions, "ShapeBasedRegions6" shape_regions, "ComponentBodies6" bodies, "ShapeBasedComponentBodies6" shape_bodies);
    out.extend(d.components().iter().map(|c| ("Components6", c.get("SOURCEDESIGNATOR").unwrap_or_default(), c.raw().to_vec())));
    out
}

/// The unique id of every object that is not of parts `of`, with what it is on.
fn ids(d: &PcbDoc, of: &[&str]) -> Vec<(String, Vec<u8>)> {
    let Some(coppercraft_altium::pcb::Data::Props(r)) = d.streams.get(INDEXED[0]) else { return vec![] };
    // Without the part's number, which is of no interest here.
    macro_rules! raw {
        ($x:expr) => {{
            let mut x = $x.clone();
            let theirs = x.component().and_then(|c| d.designator(c as usize)).is_some_and(|c| of.contains(&c.as_str()));
            x.set_component(None);
            (!theirs).then(|| x.raw().to_vec())
        }};
    }
    let raw = |kind: &str, k: usize| match kind.to_ascii_lowercase().as_str() {
        "track" => raw!(d.tracks()[k]),
        "arc" => raw!(d.arcs()[k]),
        "via" => raw!(d.vias()[k]),
        "pad" => raw!(d.pads()[k]),
        "fill" => raw!(d.fills()[k]),
        "text" => raw!(d.texts()[k]),
        "region" => raw!(d.regions()[k]),
        "componentbody" => raw!(d.bodies()[k]),
        _ => Some(vec![]),
    };
    r.items.iter().filter_map(|r| Some((r.get("UNIQUEID").unwrap(), raw(&r.get("PRIMITIVEOBJECTID").unwrap(), r.get_i64("PRIMITIVEINDEX").unwrap() as usize)?))).collect()
}

/// Everything in `was` that is not of parts `of` is in `now` as it was, in the same order.
fn others_kept(was: &PcbDoc, now: &PcbDoc, of: &[&str]) {
    let rest = |d: &PcbDoc| owned(d).into_iter().filter(|(_, c, _)| !of.contains(&c.as_str())).collect::<Vec<_>>();
    assert!(rest(was) == rest(now), "a record of something else changed");
    // As a list: LimeSDR-USB has the same id on many objects.
    assert!(ids(was, of) == ids(now, of), "a unique id is on another object");
    assert!(lists(was, of) == lists(now, of), "a list of parameters is of another part");
}

fn pads(d: &PcbDoc, designator: &str) -> usize {
    owned(d).iter().filter(|(s, c, _)| *s == "Pads6" && c == designator).count()
}

/// The parameter lists of parts other than `of`: whose each is, by number and by unique id, and what
/// is in it. A list that names no part of the file fails.
fn lists(d: &PcbDoc, of: &[&str]) -> Vec<(String, Vec<(String, String)>)> {
    let Some(coppercraft_altium::pcb::Data::Props(r)) = d.streams.get("PrimitiveParameters") else { return vec![] };
    let uid = |k: usize| d.components().get(k).and_then(|c| c.get("UNIQUEID"));
    let (mut out, mut items) = (vec![], r.items.iter());
    while let Some(head) = items.next() {
        let id = head.get("PRIMITIVEID").unwrap();
        let by_id = (0..d.components().len()).find(|&k| uid(k).as_ref() == Some(&id)).expect("a list of a part that is not there");
        let k = head.get("ID").map_or(by_id, |v| v.strip_prefix("Component#").unwrap().parse().unwrap());
        assert_eq!(uid(k), Some(id), "a list has the number of another part");
        let mut all: Vec<_> = head.pairs().into_iter().filter(|(k, _)| k != "ID").collect();
        items.by_ref().take(head.get_i64("COUNT").unwrap() as usize).for_each(|r| all.extend(r.pairs()));
        out.push((d.designator(k).unwrap(), all));
    }
    // As in every file of Altium's own: with another count it says the section has a wrong format.
    let header = d.compound.stream("/PrimitiveParameters/Header").unwrap();
    assert_eq!(header, (out.len() as u32).to_le_bytes(), "the header holds the number of lists");
    out.retain(|(c, _)| !of.contains(&c.as_str()));
    out
}

/// The list of parameters a part has in Altium names the part by its number (#979).
#[test]
fn the_parameter_lists_of_other_parts_stay_theirs() {
    use coppercraft_altium::ole::Stream;
    use coppercraft_altium::pcb::{Data, PropRecord, Records};
    for numbered in [true, false] {
        let (mut p, src, _dir) = board(if numbered { "lists" } else { "lists-by-id" });
        let d = PcbDoc::read(&src).unwrap();
        let mut items = vec![];
        for k in [2, 0, 1] {
            let id = d.components()[k].get("UNIQUEID").unwrap();
            let number = format!("Component#{k}");
            let head = [("PRIMITIVEID", id.as_str()), ("ID", &number), ("VARIANTGUID", ""), ("COUNT", "2")];
            items.push(PropRecord::from_pairs(&head.into_iter().filter(|(k, _)| numbered || *k != "ID").collect::<Vec<_>>()));
            items.extend(["Value", "Maker"].map(|n| PropRecord::from_pairs(&[("NAME", n), ("VALUE", &format!("{n} {k}")), ("ISIMPORTED", "TRUE")])));
        }
        let mut c = d.to_compound();
        c.storages.push("/PrimitiveParameters".into());
        c.streams.push(Stream { path: "/PrimitiveParameters/Header".into(), data: 3u32.to_le_bytes().to_vec() });
        c.streams.push(Stream { path: "/PrimitiveParameters/Data".into(), data: Data::Props(Records { items, ..Default::default() }).encode() });
        c.write(&src).unwrap();
        let was = PcbDoc::read(&src).unwrap();
        p = import(&src).unwrap().project;
        assert_eq!(lists(&was, &[]).len(), 3);
        p.boards[0].components.retain(|c| c.designator != "R1");
        let (now, _) = written(&p, &src);
        assert_eq!(lists(&now, &[]), lists(&was, &["R1"]));
        // They name no net, so they are no reason to refuse a change of the nets.
        let b = &mut *p.boards[0];
        b.nets.insert(0, Net { name: "FIRST".into() });
        b.each_net(|n| *n = n.map(|n| NetId(n.0 + 1)));
        let (now, _) = written(&p, &src);
        assert_eq!((now.nets().len(), lists(&now, &[])), (2, lists(&was, &["R1"])));
    }
}

#[test]
fn a_deleted_part_leaves_the_file_with_all_it_owns() {
    let (mut p, src, _dir) = board("deleted");
    let was = PcbDoc::read(&src).unwrap();
    p.boards[0].components.retain(|c| c.designator != "R1");
    let (now, r) = written(&p, &src);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!((r.deleted.get("Components6"), r.deleted.get("Pads6")), (Some(&1), Some(&2)));
    assert!(owned(&now).iter().all(|(_, c, _)| c != "R1"));
    others_kept(&was, &now, &["R1"]);
}

#[test]
fn a_swapped_footprint_takes_the_place_of_the_old_one() {
    for again in [false, true] {
        let (mut p, src, _dir) = board(if again { "again" } else { "swapped" });
        let was = PcbDoc::read(&src).unwrap();
        let c = &mut p.boards[0].components[1];
        c.footprint = footprint("NEW", 3, 50_000);
        // Deleted here, then put back by Update PCB.
        if again {
            (c.origin, c.id) = (None, Id(60_000));
            c.placement.at = pt(40 * MM, 0);
        }
        let (now, r) = written(&p, &src);
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        others_kept(&was, &now, &["R2"]);
        let rec = |d: &PcbDoc| d.components()[1].clone();
        assert_eq!(rec(&now).get("PATTERN").as_deref(), Some("NEW"));
        assert_eq!(rec(&now).get("UNIQUEID"), rec(&was).get("UNIQUEID"), "still the same part in Altium");
        assert_eq!((now.components().len(), pads(&now, "R2"), now.bodies().len(), now.shape_bodies().len()), (3, 3, 3, 3));
        assert_eq!(now.texts().len(), was.texts().len(), "one designator and one comment");
        // Read back, it is the part as edited here.
        let to = src.with_file_name("Back.PcbDoc");
        now.to_compound().write(&to).unwrap();
        let back = import(&to).unwrap().project;
        let (a, b) = (&back.boards[0].components[1], &p.boards[0].components[1]);
        // Altium's unit is not a whole number of nanometres.
        let near = |v: i64| (v + 500).div_euclid(1000);
        let at = |c: &Component| (near(c.placement.at.x), near(c.placement.at.y));
        assert_eq!((&a.designator, &a.footprint.name, at(a)), (&b.designator, &b.footprint.name, at(b)));
        assert!((a.footprint.bodies[0].height - 3 * MM).abs() < 10);
        // Pads and nothing else: a text comes back with its place in the font's box.
        let pads = |c: &Component| c.footprint.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some((p.name.clone(), near(p.at.x), near(p.size.x), i.net)) } else { None }).collect::<Vec<_>>();
        assert_eq!(pads(a), pads(b));
    }
}

#[test]
fn a_pad_added_to_a_part_is_written() {
    let (mut p, src, _dir) = board("pad");
    let mut pad = footprint("OLD", 3, 50_000).items.remove(2);
    pad.net = None;
    p.boards[0].components[2].footprint.items.push(pad);
    let (now, r) = written(&p, &src);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!((pads(&now, "R3"), r.added.get("Pads6"), r.deleted.len()), (3, Some(&1), 0));
}

/// On real boards: every third part deleted and another given a new footprint, with every other
/// record as it was. Only counts are printed.
#[test]
fn corpus_parts_are_deleted_and_swapped() {
    let files = coppercraft_altium::corpus_files(&["PrjPcb"]);
    if files.is_empty() {
        coppercraft_skips::skip("corpus_parts_are_deleted_and_swapped", "COPPERCRAFT_CORPUS");
        return;
    }
    for prj in files {
        let mut p = import(&prj).unwrap().project;
        let Some(b) = p.boards.first_mut().filter(|b| b.components.len() > 4) else { continue };
        let folder = prj.parent().unwrap();
        let below = std::fs::read_dir(folder).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_dir());
        let at = std::iter::once(folder.to_path_buf()).chain(below).map(|d| d.join(&b.file)).find(|p| p.is_file()).unwrap();
        let was = PcbDoc::read(&at).unwrap();
        // The name in the part's record: on a repeated sheet the board calls the part something else.
        let name = |c: &Component| was.designator(c.origin.as_ref().unwrap().index as usize).unwrap();
        // Two parts of one name, as in the copies of a repeated sheet, stay: a record says only the name.
        let mut named = std::collections::HashMap::<String, usize>::new();
        b.components.iter().for_each(|c| *named.entry(name(c)).or_default() += 1);
        let mut k = 0;
        let mut gone = vec![];
        b.components.retain(|c| {
            k += 1;
            let go = k % 3 == 0 && named[&name(c)] == 1;
            if go { gone.push(name(c)) }
            !go
        });
        let swap = b.components.iter().skip(1).position(|c| named[&name(c)] == 1).unwrap() + 1;
        let new = name(&b.components[swap]);
        b.components[swap].footprint = footprint("NEW", 3, 1 << 40);
        let (now, r) = written(&p, &prj);
        let mut of: Vec<&str> = gone.iter().map(String::as_str).collect();
        assert!(owned(&now).iter().all(|(_, c, _)| !of.contains(&c.as_str())), "a deleted part is still there");
        assert_eq!((now.components().len() + gone.len(), pads(&now, &new)), (was.components().len(), 3));
        of.push(&new);
        others_kept(&was, &now, &of);
        println!("{} parts deleted of {}, {} records of others kept, {} warnings", gone.len(), was.components().len(), owned(&now).len(), r.warnings.len());
    }
}

#[test]
fn a_changed_parameter_value_goes_back_and_comes_in_again() {
    let (mut p, src, _dir) = params_board("change-param");
    let was = PcbDoc::read(&src).unwrap();
    p.boards[0].components[1].params.iter_mut().find(|q| q.name == "Tolerance").unwrap().value = "5%".into();
    let (now, r) = written(&p, &src);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(r.changed.get("PrimitiveParameters"), Some(&1), "{r:?}");
    let (before, after) = (raw_lists(&was), raw_lists(&now));
    assert!(before.len() == 3 && after.len() == 3 && before[0] == after[0] && before[2] == after[2], "other lists stay byte for byte");
    assert!(before[1] != after[1], "the changed part's list changed");
    assert_eq!(lists(&now, &[]).len(), 3);
    let back = read_back(&now, &src);
    let c = &back.boards[0].components[1];
    assert_eq!((coppercraft_model::param(&c.params, "Tolerance"), coppercraft_model::param(&c.params, "Maker")), (Some("5%"), Some("M2")));
}

#[test]
fn an_added_and_a_removed_parameter_go_back_and_come_in_again() {
    let (mut p, src, _dir) = params_board("add-remove-param");
    let c = &mut p.boards[0].components[0];
    c.params.retain(|q| q.name != "Maker");
    c.params.push(Param { name: "Rating".into(), value: "2W".into() });
    let (now, r) = written(&p, &src);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert!(r.added.contains_key("PrimitiveParameters") && r.deleted.contains_key("PrimitiveParameters"), "{r:?}");
    assert_eq!(lists(&now, &[]).len(), 3);
    let back = read_back(&now, &src);
    let c = &back.boards[0].components[0];
    assert_eq!(coppercraft_model::param(&c.params, "Rating"), Some("2W"));
    assert_eq!(coppercraft_model::param(&c.params, "Maker"), None);
    assert_eq!(coppercraft_model::param(&c.params, "Tolerance"), Some("1%"));
}

#[test]
fn a_replaced_parts_parameters_go_back_and_come_in_again() {
    let (mut p, src, _dir) = params_board("replace-param");
    let c = &mut p.boards[0].components[1];
    c.footprint = footprint("NEW", 3, 50_000);
    c.params.retain(|q| q.name != "Maker");
    c.params.iter_mut().find(|q| q.name == "Tolerance").unwrap().value = "2%".into();
    c.params.push(Param { name: "Rating".into(), value: "1W".into() });
    let (now, r) = written(&p, &src);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    let back = read_back(&now, &src);
    let c = &back.boards[0].components[1];
    assert_eq!(c.footprint.name, "NEW");
    assert_eq!(coppercraft_model::param(&c.params, "Tolerance"), Some("2%"));
    assert_eq!(coppercraft_model::param(&c.params, "Rating"), Some("1W"));
    assert_eq!(coppercraft_model::param(&c.params, "Maker"), None);
}

#[test]
fn an_unchanged_board_with_parameters_is_written_byte_for_byte() {
    let (p, src, _dir) = params_board("unchanged-params");
    let (files, r) = render(&p, &src).unwrap();
    assert!(r.changed.is_empty() && r.added.is_empty() && r.deleted.is_empty() && r.warnings.is_empty(), "{r:?}");
    let bytes = files.iter().find(|(f, _)| f.rsplit('/').next() == Some("B.PcbDoc")).unwrap().1.clone();
    assert!(bytes == std::fs::read(&src).unwrap(), "an unchanged board is byte for byte the original");
    assert_eq!(lists(&PcbDoc::from_bytes(&bytes).unwrap(), &[]).len(), 3);
}

#[test]
fn a_file_without_primitive_parameters_gets_one_for_a_changed_part() {
    let (mut p, src, _dir) = board("no-param-stream");
    assert!(PcbDoc::read(&src).unwrap().streams.get("PrimitiveParameters").is_none());
    p.boards[0].components[0].params.push(Param { name: "Tolerance".into(), value: "1%".into() });
    let (now, r) = written(&p, &src);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    let back = read_back(&now, &src);
    assert_eq!(coppercraft_model::param(&back.boards[0].components[0].params, "Tolerance"), Some("1%"));
}

#[test]
fn an_older_import_leaves_its_unread_parameters_alone() {
    let (mut p, src, _dir) = params_board("older-params");
    p.boards[0].imported = coppercraft_altium_import::PART_PARAMS_REV - 1;
    for c in &mut p.boards[0].components {
        c.params.retain(|q| q.name != "Tolerance" && q.name != "Maker");
    }
    assert!(coppercraft_altium_import::board_read_otherwise(coppercraft_altium_import::PART_PARAMS_REV - 1, &p).is_none());
    let (files, r) = render(&p, &src).unwrap();
    assert!(r.changed.is_empty() && r.warnings.is_empty(), "{r:?}");
    let bytes = files.iter().find(|(f, _)| f.rsplit('/').next() == Some("B.PcbDoc")).unwrap().1.clone();
    assert!(bytes == std::fs::read(&src).unwrap(), "an older import leaves the file as it was");
}

