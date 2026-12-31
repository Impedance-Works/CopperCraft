//! Whose id is whose when a board is saved back into its KiCad file: parts with ids of their own
//! library, objects that share a KiCad id, and a file that KiCad has changed since it was read.

mod common;
#[path = "common/small.rs"]
#[allow(dead_code)]
mod small;

use common::*;
use coppercraft_kicad::project::import_project;
use coppercraft_kicad::save::{Saved, save_into, save_over};
use coppercraft_kicad::sexpr::Doc;
use coppercraft_model::Project;
use coppercraft_model::pcb::{Item, Kind, RegionKind};
use small::uid;
use std::path::Path;

/// Import the small board as `read`, edit it, and save it.
fn save(read: &str, edit: &dyn Fn(&mut Project)) -> (Saved, String) {
    let dir = temp_dir("ids");
    let from = small::project(&dir);
    let pcb = from.with_extension("kicad_pcb");
    std::fs::write(&pcb, read).unwrap();
    let i = import_project(&from).unwrap();
    let mut p = i.project;
    edit(&mut p);
    let to = dir.join("out");
    let s = save_into(&p, &from, &i.read, &to).unwrap();
    assert_eq!(std::fs::read_to_string(&pcb).unwrap(), read, "the source was written");
    let text = std::fs::read_to_string(to.join("small.kicad_pcb")).unwrap();
    opens(&dir, &to.join("small.kicad_pcb"));
    std::fs::remove_dir_all(&dir).unwrap();
    (s, text)
}

fn opens(dir: &Path, pcb: &Path) {
    if let Some(cli) = kicad_cli() {
        let o = run(&cli, &["pcb", "export", "gerbers", "-o", &format!("{}/", dir.join("plots").display()), pcb.to_str().unwrap()]);
        assert!(o.status.success(), "{}", out_text(&o));
    } else {
        coppercraft_skips::skip("save_ids: KiCad opens the saved board", "kicad-cli");
    }
}

fn told(s: &Saved) -> String {
    s.unwritten.iter().map(|u| format!("{}: {}", u.object, u.what)).collect::<Vec<_>>().join("; ")
}

/// The raw text of each object with that id, in file order.
fn objects(text: &str, n: u32) -> Vec<String> {
    Doc::parse(text).unwrap().root().lists().filter(|o| o.value("uuid").as_deref() == Some(&*uid(n))).map(|o| o.raw().to_string()).collect()
}

/// The text of the `n`th object, or of each one with that id.
fn object(text: &str, n: u32) -> String {
    objects(text, n).concat()
}

/// Each unknown field with that head on every object with that id, in file order, exact as written.
fn unknowns(text: &str, n: u32, head: &str) -> Vec<String> {
    let doc = Doc::parse(text).unwrap();
    let out: Vec<String> = doc.root().lists().filter(|o| o.value("uuid").as_deref() == Some(&*uid(n))).map(|o| {
        let found: Vec<String> = o.find_all(head).map(|f| f.raw().to_string()).collect();
        assert_eq!(found.len(), 1, "{n}: one {head} field in {}", o.raw());
        found.into_iter().next().unwrap()
    }).collect();
    out
}

/// Each field with that head inside the keepout of every object with that id, in file order.
fn keepout_fields(text: &str, n: u32, head: &str) -> Vec<String> {
    let doc = Doc::parse(text).unwrap();
    doc.root().lists().filter(|o| o.value("uuid").as_deref() == Some(&*uid(n))).map(|o| {
        let keepout = o.find("keepout").expect("a keepout field");
        let found: Vec<String> = keepout.find_all(head).map(|f| f.raw().to_string()).collect();
        assert_eq!(found.len(), 1, "{n}: one keepout {head} field in {}", o.raw());
        found.into_iter().next().unwrap()
    }).collect()
}

fn is(i: &Item, n: u32) -> bool {
    i.origin.as_ref().is_some_and(|o| o.stream == uid(n))
}

fn opening(p: &mut Project) -> &mut Item {
    p.boards[0].components.iter_mut().find(|c| c.designator == "R1").unwrap().footprint.items.iter_mut()
        .find(|i| matches!(&i.kind, Kind::Region { kind: RegionKind::BoardCutout, .. })).expect("opening in R1")
}

fn move_opening(p: &mut Project, dx: i64) {
    let Kind::Region { polygon, .. } = &mut opening(p).kind else { unreachable!() };
    polygon.outline.iter_mut().for_each(|p| p.x += dx);
}

fn shift(i: &mut Item) {
    match &mut i.kind {
        Kind::Track { a, b, .. } => (a.y, b.y) = (a.y + 1_000_000, b.y + 1_000_000),
        Kind::Arc { arc, .. } => arc.centre.x += 1_000_000,
        Kind::Via(v) => v.at.x += 1_000_000,
        Kind::Region { polygon, .. } => polygon.outline.iter_mut().chain(polygon.holes.iter_mut().flatten()).for_each(|p| p.x += 1_000_000),
        Kind::Pour(p) => {
            p.outline.iter_mut().for_each(|q| q.x += 1_000_000);
            p.fill = p.fill.iter().map(|f| {
                let mut f = f.clone();
                f.outline.iter_mut().for_each(|q| q.x += 1_000_000);
                f
            }).collect::<Vec<_>>().into();
        }
        k => panic!("{k:?}"),
    }
}

/// The top-level objects of a board as their uuid (none where they have none) and raw text, in
/// file order.
fn raw_nodes(text: &str) -> Vec<(Option<String>, String)> {
    Doc::parse(text).unwrap().root().lists().map(|o| (o.value("uuid").map(|u| u.into_owned()), o.raw().to_string())).collect()
}

/// The objects whose raw text differs between two boards, keeping every object in its place.
fn changed_nodes(before: &str, after: &str) -> Vec<Option<String>> {
    let (a, b) = (raw_nodes(before), raw_nodes(after));
    assert_eq!(a.len(), b.len(), "the number of objects changed");
    let mut changed = vec![];
    for ((ka, ra), (kb, rb)) in a.iter().zip(&b) {
        assert_eq!(ka, kb, "an object moved in the file");
        if ra != rb {
            changed.push(ka.clone());
        }
    }
    changed
}

/// Only the object `n` has other raw text in `after` than in `before`.
fn only_object_changed(before: &str, after: &str, n: u32) {
    assert_eq!(changed_nodes(before, after), vec![Some(uid(n))], "only the edited object is written");
}

/// Only the objects `changed` have other raw text in `after` than in `before`.
fn only_objects_changed(before: &str, after: &str, changed: &[u32]) {
    let mut want: Vec<Option<String>> = changed.iter().map(|n| Some(uid(*n))).collect();
    want.sort();
    let mut got = changed_nodes(before, after);
    got.sort();
    assert_eq!(got, want, "only the expected objects are written");
}

/// The raw text of the ground zone's stored fill.
fn ground_fill(text: &str) -> String {
    let doc = Doc::parse(text).unwrap();
    let zone = doc.root().lists().find(|z| z.value("uuid").as_deref() == Some(&*uid(9))).expect("the ground zone");
    zone.find_all("filled_polygon").map(|f| f.raw().to_string()).collect::<Vec<_>>().join("\n")
}

fn track_points(p: &Project, n: u32) -> ((i64, i64), (i64, i64)) {
    match &p.boards[0].items.iter().find(|i| is(i, n)).unwrap_or_else(|| panic!("no item {n}")).kind {
        Kind::Track { a, b, .. } => ((a.x, a.y), (b.x, b.y)),
        k => panic!("item {n} is {k:?}"),
    }
}

fn via_at(p: &Project, n: u32) -> (i64, i64) {
    match &p.boards[0].items.iter().find(|i| is(i, n)).unwrap_or_else(|| panic!("no item {n}")).kind {
        Kind::Via(v) => (v.at.x, v.at.y),
        k => panic!("item {n} is {k:?}"),
    }
}

/// The small board with a copper line under the ground pour, which a refill has to go around.
fn with_obstacle() -> String {
    let text = small::board();
    let marker = "\t(embedded_fonts no)\n)";
    assert_eq!(text.matches(marker).count(), 1, "the small board changed shape");
    let obstacle = format!("\t(segment\n\t\t(start 104 104)\n\t\t(end 105 104)\n\t\t(width 0.25)\n\t\t(layer \"B.Cu\")\n\t\t(net \"/A\")\n\t\t(uuid \"{}\")\n\t)\n", uid(900));
    text.replace(marker, &format!("{obstacle}{marker}"))
}

fn nudge(i: &mut Item) {
    match &mut i.kind {
        Kind::Track { a, .. } => a.x += 250_000,
        Kind::Region { polygon, .. } => {
            if let Some(p) = polygon.outline.first_mut() {
                p.x += 250_000;
            }
        }
        k => panic!("{k:?}"),
    }
}

const DUP_TRACK: u32 = 300;
const DUP_REGION: u32 = 301;
const UNNAMED_REGION: u32 = 302;
const NAMED_REGION: u32 = 303;
const CUSTOM_REGION: u32 = 304;
const COINCIDENT_CUSTOM_REGION: u32 = 305;
const COINCIDENT_POUR: u32 = 306;
const AMBIGUOUS_KEEPOUT: u32 = 307;

/// The small board with two coincident objects of one KiCad id and shape, each with its own unknown field.
fn duplicate_source(id: u32, first: &str, second: &str) -> String {
    let raw = |extra: &str| match id {
        DUP_TRACK => format!(
            "\t(segment\n\t\t(start 110.9125 105)\n\t\t(end 114 105)\n\t\t(width 0.25)\n\t\t(layer \"F.Cu\")\n\t\t(net \"/A\")\n\t\t{extra}\n\t\t(uuid \"{}\")\n\t)\n",
            uid(id)
        ),
        DUP_REGION => format!(
            "\t(gr_poly\n\t\t(pts\n\t\t\t(xy 120 108) (xy 122 108) (xy 122 110) (xy 120 110)\n\t\t)\n\t\t(stroke\n\t\t\t(width 0)\n\t\t\t(type solid)\n\t\t)\n\t\t(fill yes)\n\t\t(layer \"F.Cu\")\n\t\t(net \"/A\")\n\t\t{extra}\n\t\t(uuid \"{}\")\n\t)\n",
            uid(id)
        ),
        _ => panic!("no coincident shape {id}"),
    };
    let board = small::board();
    let end = board.rfind("\n)\n").expect("the board's closing paren");
    assert_eq!(&board[end..], "\n)\n", "the board ends with its closing paren");
    let out = format!("{}\n{}{})\n", &board[..end], raw(first), raw(second));
    assert_eq!(objects(&out, id).len(), 2, "{id}: two duplicates selected by uid");
    out
}

/// KiCad's own tools on a copy without the fields KiCad does not know.
fn opens_valid(dir: &Path, text: &str) {
    let mut valid = text.to_string();
    for field in ["(mystery \"one\")", "(mystery \"two\")", "(mystery \"three\")"] {
        valid = valid.replace(field, "");
    }
    assert!(!valid.contains("(mystery"), "no mystery fields for KiCad");
    let pcb = dir.join("valid.kicad_pcb");
    std::fs::write(&pcb, valid).unwrap();
    opens(dir, &pcb);
}

/// A footprint line of our synthetic parts, with an id of its own.
fn line_node(k: u32, y: &str) -> String {
    format!("\t\t(fp_line\n\t\t\t(start -0.25 {y})\n\t\t\t(end 0.25 {y})\n\t\t\t(stroke\n\t\t\t\t(width 0.12)\n\t\t\t\t(type solid)\n\t\t\t)\n\t\t\t(layer \"F.SilkS\")\n\t\t\t(uuid \"{}\")\n\t\t)\n", uid(k))
}

/// A part of the small board given another KiCad id, and other ids for its own items when asked.
fn part_for(foot: u32, base: u32, offset: u32) -> String {
    let mut p = object(&small::board(), base).replace(&uid(base), &uid(foot));
    if offset != 0 {
        for k in base + 1..=base + 8 {
            p = p.replace(&uid(k), &uid(k + offset));
        }
    }
    p
}

/// The small board with two equal objects of one KiCad id and shape and a third of another shape,
/// each with its own unknown field.
fn mixed_source(id: u32) -> String {
    let raw = |which: u32, extra: &str| match id {
        DUP_TRACK => {
            let y = if which < 2 { "105" } else { "106" };
            format!(
                "\t(segment\n\t\t(start 110.9125 {y})\n\t\t(end 114 {y})\n\t\t(width 0.25)\n\t\t(layer \"F.Cu\")\n\t\t(net \"/A\")\n\t\t{extra}\n\t\t(uuid \"{}\")\n\t)\n",
                uid(id)
            )
        }
        DUP_REGION => {
            let (a, b) = if which < 2 { ("108", "110") } else { ("112", "114") };
            format!(
                "\t(gr_poly\n\t\t(pts\n\t\t\t(xy 120 {a}) (xy 122 {a}) (xy 122 {b}) (xy 120 {b})\n\t\t)\n\t\t(stroke\n\t\t\t(width 0)\n\t\t\t(type solid)\n\t\t)\n\t\t(fill yes)\n\t\t(layer \"F.Cu\")\n\t\t(net \"/A\")\n\t\t{extra}\n\t\t(uuid \"{}\")\n\t)\n",
                uid(id)
            )
        }
        _ => panic!("no mixed shape {id}"),
    };
    let nodes = [raw(0, "(mystery \"one\")"), raw(1, "(mystery \"two\")"), raw(2, "(mystery \"three\")")].concat();
    let board = small::board();
    let end = board.rfind("\n)\n").expect("the board's closing paren");
    assert_eq!(&board[end..], "\n)\n", "the board ends with its closing paren");
    let out = format!("{}\n{nodes})\n", &board[..end]);
    assert_eq!(objects(&out, id).len(), 3, "{id}: three mixed shapes selected by uid");
    out
}

fn regions_source(id: u32, layer: &str, names: Option<[&str; 3]>) -> String {
    let raw = |which: u32, extra: &str| {
        let (a, b) = [(108, 110), (112, 114), (116, 118)][which as usize];
        let name = names.map(|n| format!("\t\t(name \"{}\")\n", n[which as usize])).unwrap_or_default();
        format!(
            "\t(zone\n\t\t(net 0)\n\t\t(net_name \"\")\n\t\t{layer}\n\t\t(uuid \"{}\")\n{name}\t\t(hatch edge 0.5)\n\t\t(connect_pads\n\t\t\t(clearance 0)\n\t\t)\n\t\t(min_thickness 0.2)\n\t\t(keepout\n\t\t\t(tracks not_allowed)\n\t\t\t(vias allowed)\n\t\t\t(pads allowed)\n\t\t\t(copperpour allowed)\n\t\t\t(footprints not_allowed)\n\t\t)\n\t\t{extra}\n\t\t(polygon\n\t\t\t(pts\n\t\t\t\t(xy 120 {a}) (xy 122 {a}) (xy 122 {b}) (xy 120 {b})\n\t\t\t)\n\t\t)\n\t)\n",
            uid(id)
        )
    };
    let nodes = [raw(0, "(mystery \"one\")"), raw(1, "(mystery \"two\")"), raw(2, "(mystery \"three\")")].concat();
    let board = small::board();
    let end = board.rfind("\n)\n").expect("the board's closing paren");
    assert_eq!(&board[end..], "\n)\n", "the board ends with its closing paren");
    let out = format!("{}\n{nodes})\n", &board[..end]);
    assert_eq!(objects(&out, id).len(), 3, "{id}: three regions selected by uid");
    out
}

fn unnamed_regions_source(id: u32) -> String {
    regions_source(id, "(layer \"F.Cu\")", None)
}

fn named_regions_source(id: u32) -> String {
    regions_source(id, "(layers \"F.Cu\")", Some(["Zone one", "Zone two", "Zone three"]))
}

/// Three regions with shapes of their own and raw hatch, minimum thickness, clearance and keepout
/// settings that our model does not store.
fn custom_regions_source(id: u32) -> String {
    let raw = |which: u32, extra: &str| {
        let (a, b) = [(108, 110), (112, 114), (116, 118)][which as usize];
        let (hatch, thickness, footprints) = [("edge 0.25", "0.35", "allowed"), ("edge 0.1", "0.15", "not_allowed"), ("edge 0.4", "0.3", "allowed")][which as usize];
        format!(
            "\t(zone\n\t\t(net 0)\n\t\t(net_name \"\")\n\t\t(layer \"F.Cu\")\n\t\t(uuid \"{}\")\n\t\t(name \"Zone {which}\")\n\t\t(hatch {hatch})\n\t\t(connect_pads\n\t\t\t(clearance 0.3)\n\t\t)\n\t\t(min_thickness {thickness})\n\t\t(keepout\n\t\t\t(tracks not_allowed)\n\t\t\t(vias allowed)\n\t\t\t(pads allowed)\n\t\t\t(copperpour allowed)\n\t\t\t(footprints {footprints})\n\t\t)\n\t\t{extra}\n\t\t(polygon\n\t\t\t(pts\n\t\t\t\t(xy 120 {a}) (xy 122 {a}) (xy 122 {b}) (xy 120 {b})\n\t\t\t)\n\t\t)\n\t)\n",
            uid(id)
        )
    };
    let nodes = [raw(0, "(mystery \"one\")"), raw(1, "(mystery \"two\")"), raw(2, "(mystery \"three\")")].concat();
    let board = small::board();
    let end = board.rfind("\n)\n").expect("the board's closing paren");
    assert_eq!(&board[end..], "\n)\n", "the board ends with its closing paren");
    let out = format!("{}\n{nodes})\n", &board[..end]);
    assert_eq!(objects(&out, id).len(), 3, "{id}: three custom regions selected by uid");
    out
}

/// Two coincident regions with one id and shape, whose raw hatch, minimum thickness and keepout
/// settings differ.
fn coincident_custom_regions_source(id: u32) -> String {
    let raw = |which: u32, extra: &str| {
        let (hatch, thickness, footprints) = if which == 0 { ("edge 0.25", "0.35", "allowed") } else { ("edge 0.1", "0.15", "not_allowed") };
        format!(
            "\t(zone\n\t\t(net 0)\n\t\t(net_name \"\")\n\t\t(layer \"F.Cu\")\n\t\t(uuid \"{}\")\n\t\t(name \"Zone {which}\")\n\t\t(hatch {hatch})\n\t\t(connect_pads\n\t\t\t(clearance 0.3)\n\t\t)\n\t\t(min_thickness {thickness})\n\t\t(keepout\n\t\t\t(tracks not_allowed)\n\t\t\t(vias allowed)\n\t\t\t(pads allowed)\n\t\t\t(copperpour allowed)\n\t\t\t(footprints {footprints})\n\t\t)\n\t\t{extra}\n\t\t(polygon\n\t\t\t(pts\n\t\t\t\t(xy 120 108) (xy 122 108) (xy 122 110) (xy 120 110)\n\t\t\t)\n\t\t)\n\t)\n",
            uid(id)
        )
    };
    let nodes = [raw(0, "(mystery \"one\")"), raw(1, "(mystery \"two\")")].concat();
    let board = small::board();
    let end = board.rfind("\n)\n").expect("the board's closing paren");
    assert_eq!(&board[end..], "\n)\n", "the board ends with its closing paren");
    let out = format!("{}\n{nodes})\n", &board[..end]);
    assert_eq!(objects(&out, id).len(), 2, "{id}: two coincident custom regions selected by uid");
    out
}

/// Two coincident ordinary copper pours with one id and shape, each with its own raw hatch and
/// unknown field.
fn coincident_pours_source(id: u32, hatch: [&str; 2]) -> String {
    let raw = |which: u32, extra: &str| {
        object(&small::board(), 9)
            .replace(&uid(9), &uid(id))
            .replace("(hatch edge 0.5)", &format!("(hatch {})", hatch[which as usize]))
            .replace("(name \"ground\")", &format!("(name \"Zone\")\n\t\t{extra}"))
    };
    let nodes = [raw(0, "(mystery \"one\")"), raw(1, "(mystery \"two\")")].concat();
    let board = small::board();
    let end = board.rfind("\n)\n").expect("the board's closing paren");
    assert_eq!(&board[end..], "\n)\n", "the board ends with its closing paren");
    let out = format!("{}\n{nodes})\n", &board[..end]);
    assert_eq!(objects(&out, id).len(), 2, "{id}: two pours selected by uid");
    out
}

/// Two coincident keepout zones with one id, shape and kept-out kinds, differing only in raw
/// settings our model does not keep.
fn ambiguous_keepout_source(id: u32) -> String {
    let raw = |which: u32, extra: &str| {
        let (name, hatch, clearance, thickness, thickness_line, footprints, fill) = match which {
            0 => ("Zone one", "edge 0.25", "0.3", "0.35", "\t\t(filled_areas_thickness yes)\n", "allowed", "(fill\n\t\t\t(thermal_gap 0.4)\n\t\t\t(thermal_bridge_width 0.6)\n\t\t)\n"),
            _ => ("Zone two", "edge 0.1", "0.1", "0.15", "", "not_allowed", "(fill\n\t\t\t(thermal_gap 0.2)\n\t\t\t(thermal_bridge_width 0.3)\n\t\t)\n"),
        };
        format!(
            "\t(zone\n\t\t(net 0)\n\t\t(net_name \"\")\n\t\t(layer \"F.Cu\")\n\t\t(uuid \"{}\")\n\t\t(name \"{name}\")\n\t\t(hatch {hatch})\n\t\t(connect_pads\n\t\t\t(clearance {clearance})\n\t\t)\n\t\t(min_thickness {thickness})\n{thickness_line}\t\t(keepout\n\t\t\t(tracks not_allowed)\n\t\t\t(vias allowed)\n\t\t\t(pads allowed)\n\t\t\t(copperpour allowed)\n\t\t\t(footprints {footprints})\n\t\t)\n\t\t{fill}\t\t{extra}\n\t\t(polygon\n\t\t\t(pts\n\t\t\t\t(xy 120 108) (xy 122 108) (xy 122 110) (xy 120 110)\n\t\t\t)\n\t\t)\n\t)\n",
            uid(id)
        )
    };
    let nodes = [raw(0, "(mystery \"one\")"), raw(1, "(mystery \"two\")")].concat();
    let board = small::board();
    let end = board.rfind("\n)\n").expect("the board's closing paren");
    assert_eq!(&board[end..], "\n)\n", "the board ends with its closing paren");
    let out = format!("{}\n{nodes})\n", &board[..end]);
    assert_eq!(objects(&out, id).len(), 2, "{id}: two ambiguous keepout zones selected by uid");
    out
}

/// Import, edit, save and open the result again, then save that too.
fn save_again(read: &str, id: u32, count: usize, edit: &dyn Fn(&mut Project)) -> (Saved, String, Project, Saved, String) {
    let dir = temp_dir("ids-again");
    let from = small::project(&dir);
    let pcb = from.with_extension("kicad_pcb");
    std::fs::write(&pcb, read).unwrap();
    let i = import_project(&from).unwrap();
    let imported: Vec<&Item> = i.project.boards[0].items.iter().filter(|it| is(it, id)).map(|it| &**it).collect();
    let parts: Vec<_> = i.project.boards[0].components.iter().filter(|part| part.origin.as_ref().is_some_and(|o| o.stream == uid(id))).collect();
    assert_eq!(imported.len() + parts.len(), count, "{id}: {count} objects with that id imported");
    for item in imported {
        match (id, &item.kind) {
            (DUP_TRACK, Kind::Track { a, b, .. }) => assert_ne!(a, b, "{id}: a valid track"),
            (DUP_REGION | UNNAMED_REGION | NAMED_REGION | CUSTOM_REGION | COINCIDENT_CUSTOM_REGION | AMBIGUOUS_KEEPOUT, Kind::Region { polygon, .. }) => assert!(polygon.outline.len() >= 3, "{id}: a valid region"),
            (COINCIDENT_POUR, Kind::Pour(p)) => assert!(p.outline.len() >= 3, "{id}: a valid pour"),
            (_, kind) => panic!("{id}: duplicate parsed as {kind:?}"),
        }
    }
    let mut p = i.project;
    edit(&mut p);
    let to = dir.join("out");
    let s = save_into(&p, &from, &i.read, &to).unwrap();
    assert_eq!(std::fs::read_to_string(&pcb).unwrap(), read, "the source was written");
    let text = std::fs::read_to_string(to.join("small.kicad_pcb")).unwrap();
    opens_valid(&dir, &text);
    let again = import_project(&to.join("small.kicad_pro")).unwrap();
    let to2 = dir.join("again");
    let s2 = save_into(&again.project, &to.join("small.kicad_pro"), &again.read, &to2).unwrap();
    let stable = std::fs::read_to_string(to2.join("small.kicad_pcb")).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    (s, text, again.project, s2, stable)
}

/// Identical coincident objects that share a KiCad id are all written when they all get the same
/// move, keeping each raw occurrence's unknown fields and reopening as the same design.
#[test]
fn coincident_duplicates_move_together_and_reopen() {
    for id in [DUP_TRACK, DUP_REGION] {
        let read = duplicate_source(id, "(mystery \"one\")", "(mystery \"two\")");
        let want = std::cell::RefCell::new(None);
        let edit = |p: &mut Project| {
            let targets: Vec<usize> = p.boards[0].items.iter().enumerate().filter(|(_, it)| is(it, id)).map(|(at, _)| at).collect();
            assert_eq!(targets.len(), 2, "two duplicates of {id}");
            let mut expected = p.boards[0].items[targets[0]].clone();
            shift(&mut expected);
            *want.borrow_mut() = Some(expected.kind.clone());
            for at in targets {
                shift(&mut p.boards[0].items[at]);
            }
        };
        let (s, text, again, s2, stable) = save_again(&read, id, 2, &edit);
        let want = want.borrow_mut().take().expect("the expected shape");
        assert!(s.unwritten.is_empty(), "{id}: {:?}", s.unwritten);
        assert_eq!(s.changed, ["small.kicad_pcb"], "{id}");
        assert!(s2.changed.is_empty(), "{id}: {:?}", s2.changed);
        assert!(s2.unwritten.is_empty(), "{id}: {:?}", s2.unwritten);
        assert_eq!(stable, text, "{id}: a second save writes the same bytes");
        let before = objects(&read, id);
        let after = objects(&text, id);
        assert_eq!((before.len(), after.len()), (2, 2), "{id}");
        assert!(after[0].contains("(mystery \"one\")") && !after[0].contains("two"), "{id}: {}", after[0]);
        assert!(after[1].contains("(mystery \"two\")") && !after[1].contains("one"), "{id}: {}", after[1]);
        assert_ne!(after[0], before[0], "{id}");
        assert_ne!(after[1], before[1], "{id}");
        let want_unknowns = vec!["(mystery \"one\")".to_string(), "(mystery \"two\")".to_string()];
        assert_eq!(unknowns(&read, id, "mystery"), want_unknowns, "{id}: distinct unknown fields in the source");
        assert_eq!(unknowns(&text, id, "mystery"), want_unknowns, "{id}: each duplicate keeps its own unknown field");
        let kinds: Vec<_> = again.boards[0].items.iter().filter(|it| is(it, id)).map(|it| it.kind.clone()).collect();
        assert_eq!(kinds.len(), 2, "{id}");
        assert!(kinds.iter().all(|k| *k == want), "{id}: both duplicates moved alike");
    }
}

/// A partial or unequal edit to identical coincident duplicates is still refused as a whole, leaves
/// the file as it was, and reopens with both objects.
#[test]
fn partial_edits_to_coincident_duplicates_are_refused() {
    for id in [DUP_TRACK, DUP_REGION] {
        let read = duplicate_source(id, "(mystery \"one\")", "(mystery \"two\")");
        let name = if id == DUP_TRACK { "track" } else { "region" };
        let cases: [(&str, &dyn Fn(&mut Project)); 2] = [
            ("partial", &|p| {
                let at = p.boards[0].items.iter().enumerate().filter(|(_, it)| is(it, id)).map(|(at, _)| at).next().unwrap();
                shift(&mut p.boards[0].items[at]);
            }),
            ("unequal", &|p| {
                let targets: Vec<usize> = p.boards[0].items.iter().enumerate().filter(|(_, it)| is(it, id)).map(|(at, _)| at).collect();
                for &at in &targets {
                    shift(&mut p.boards[0].items[at]);
                }
                nudge(&mut p.boards[0].items[targets[1]]);
            }),
        ];
        for (what, edit) in cases {
            let (s, text, again, s2, stable) = save_again(&read, id, 2, edit);
            assert!(told(&s).contains(name), "{name} {what}: {}", told(&s));
            assert_eq!(s.unwritten.len(), 1, "{name} {what}: one refusal for the group: {:?}", s.unwritten);
            assert!(s.unwritten[0].kind.contains("give the objects separate ids in KiCad"), "{name} {what}: {}", s.unwritten[0].kind);
            assert_eq!(text, read, "{name} {what}: the file is left as it was");
            assert_eq!(stable, text, "{name} {what}: saving the reopened file writes the same bytes");
            assert!(s2.changed.is_empty() && s2.unwritten.is_empty(), "{name} {what}: {:?} {:?}", s2.changed, s2.unwritten);
            let reopened: Vec<&Item> = again.boards[0].items.iter().filter(|it| is(it, id)).map(|it| &**it).collect();
            assert_eq!(reopened.len(), 2, "{name} {what}: both duplicates reopen");
            assert_eq!(object(&text, id), object(&read, id), "{name} {what}");
        }
    }
}

/// A group with two equal objects and one of another shape moves together, each keeping its own
/// unknown fields, and opens again as the same design.
#[test]
fn mixed_groups_with_equal_and_distinct_shapes_move_together() {
    for id in [DUP_TRACK, DUP_REGION] {
        let read = mixed_source(id);
        let want = std::cell::RefCell::new(None);
        let edit = |p: &mut Project| {
            let targets: Vec<usize> = p.boards[0].items.iter().enumerate().filter(|(_, it)| is(it, id)).map(|(at, _)| at).collect();
            assert_eq!(targets.len(), 3, "two equal and one distinct {id}");
            let expected: Vec<Kind> = targets.iter().map(|&at| {
                let mut it = p.boards[0].items[at].clone();
                shift(&mut it);
                it.kind.clone()
            }).collect();
            *want.borrow_mut() = Some(expected);
            for at in targets {
                shift(&mut p.boards[0].items[at]);
            }
        };
        let (s, text, again, s2, stable) = save_again(&read, id, 3, &edit);
        let want = want.borrow_mut().take().expect("the expected shapes");
        assert!(s.unwritten.is_empty(), "{id}: {:?}", s.unwritten);
        assert_eq!(s.changed, ["small.kicad_pcb"], "{id}");
        assert!(s2.changed.is_empty(), "{id}: {:?}", s2.changed);
        assert!(s2.unwritten.is_empty(), "{id}: {:?}", s2.unwritten);
        assert_eq!(stable, text, "{id}: a second save writes the same bytes");
        let before = objects(&read, id);
        let after = objects(&text, id);
        assert_eq!((before.len(), after.len()), (3, 3), "{id}");
        for (at, name) in ["one", "two", "three"].iter().enumerate() {
            assert!(after[at].contains(&format!("(mystery \"{name}\")")), "{id}: {}", after[at]);
            for other in ["one", "two", "three"].iter().filter(|other| *other != name) {
                assert!(!after[at].contains(&format!("(mystery \"{other}\")")), "{id}: {}", after[at]);
            }
            assert_ne!(after[at], before[at], "{id}");
        }
        let want_unknowns: Vec<String> = ["one", "two", "three"].iter().map(|name| format!("(mystery \"{name}\")")).collect();
        assert_eq!(unknowns(&read, id, "mystery"), want_unknowns, "{id}: distinct unknown fields in the source");
        assert_eq!(unknowns(&text, id, "mystery"), want_unknowns, "{id}: each mixed object keeps its own unknown field");
        let kinds: Vec<_> = again.boards[0].items.iter().filter(|it| is(it, id)).map(|it| it.kind.clone()).collect();
        assert_eq!(kinds, want, "{id}: all three have their new shapes");
    }
}

#[test]
fn unnamed_regions_with_a_shared_id_keep_their_fields() {
    let id = UNNAMED_REGION;
    let read = unnamed_regions_source(id);
    let want = std::cell::RefCell::new(None);
    let edit = |p: &mut Project| {
        let targets: Vec<usize> = p.boards[0].items.iter().enumerate().filter(|(_, it)| is(it, id)).map(|(at, _)| at).collect();
        assert_eq!(targets.len(), 3, "three unnamed regions");
        let expected: Vec<Kind> = targets.iter().enumerate().map(|(k, &at)| {
            let mut item = p.boards[0].items[at].clone();
            let Kind::Region { polygon, .. } = &mut item.kind else { panic!("not a region") };
            let dx = (k as i64 + 1) * 1_000_000;
            polygon.outline.iter_mut().for_each(|q| q.x += dx);
            let kind = item.kind.clone();
            p.boards[0].items[at] = item;
            kind
        }).collect();
        *want.borrow_mut() = Some(expected);
    };
    let (s, text, again, s2, stable) = save_again(&read, id, 3, &edit);
    let want = want.borrow_mut().take().expect("the expected shapes");
    assert!(s.unwritten.is_empty(), "{id}: {:?}", s.unwritten);
    assert_eq!(s.changed, ["small.kicad_pcb"], "{id}");
    assert!(s2.changed.is_empty(), "{id}: {:?}", s2.changed);
    assert!(s2.unwritten.is_empty(), "{id}: {:?}", s2.unwritten);
    assert_eq!(stable, text, "{id}: a second save writes the same bytes");
    let before = objects(&read, id);
    let after = objects(&text, id);
    assert_eq!((before.len(), after.len()), (3, 3), "{id}");
    let bands = [(108, 110), (112, 114), (116, 118)];
    for (at, name) in ["one", "two", "three"].iter().enumerate() {
        assert!(after[at].contains(&format!("(mystery \"{name}\")")), "{id}: {}", after[at]);
        for other in ["one", "two", "three"].iter().filter(|other| *other != name) {
            assert!(!after[at].contains(&format!("(mystery \"{other}\")")), "{id}: {}", after[at]);
        }
        let (a, b) = bands[at];
        let (x0, x1) = (121 + at, 123 + at);
        for (x, y) in [(x0, a), (x1, a), (x1, b), (x0, b)] {
            assert!(after[at].contains(&format!("(xy {x} {y})")), "{id}: region {at} moved to its own shape: {}", after[at]);
        }
        assert!(!after[at].contains("(name "), "{id}: no name added to region {at}: {}", after[at]);
        assert_ne!(after[at], before[at], "{id}");
    }
    let want_unknowns: Vec<String> = ["one", "two", "three"].iter().map(|name| format!("(mystery \"{name}\")")).collect();
    assert_eq!(unknowns(&read, id, "mystery"), want_unknowns, "{id}: distinct unknown fields in the source");
    assert_eq!(unknowns(&text, id, "mystery"), want_unknowns, "{id}: each unnamed region keeps its own unknown field");
    let kinds: Vec<_> = again.boards[0].items.iter().filter(|it| is(it, id)).map(|it| it.kind.clone()).collect();
    assert_eq!(kinds, want, "{id}: all three have their new shapes");
}

#[test]
fn named_regions_with_a_shared_id_keep_their_names() {
    let id = NAMED_REGION;
    let read = named_regions_source(id);
    let names = ["Zone one", "Zone two", "Zone three"];
    let want_names: Vec<String> = names.iter().map(|name| format!("(name \"{name}\")")).collect();
    let want = std::cell::RefCell::new(None);
    let edit = |p: &mut Project| {
        let targets: Vec<usize> = p.boards[0].items.iter().enumerate().filter(|(_, it)| is(it, id)).map(|(at, _)| at).collect();
        assert_eq!(targets.len(), 3, "three named regions");
        let expected: Vec<Kind> = targets.iter().enumerate().map(|(k, &at)| {
            let mut item = p.boards[0].items[at].clone();
            let Kind::Region { polygon, .. } = &mut item.kind else { panic!("not a region") };
            let dx = (k as i64 + 1) * 1_000_000;
            polygon.outline.iter_mut().for_each(|q| q.x += dx);
            let kind = item.kind.clone();
            p.boards[0].items[at] = item;
            kind
        }).collect();
        *want.borrow_mut() = Some(expected);
    };
    let (s, text, again, s2, stable) = save_again(&read, id, 3, &edit);
    let want = want.borrow_mut().take().expect("the expected shapes");
    assert!(s.unwritten.is_empty(), "{id}: {:?}", s.unwritten);
    assert_eq!(s.changed, ["small.kicad_pcb"], "{id}");
    assert!(s2.changed.is_empty(), "{id}: {:?}", s2.changed);
    assert!(s2.unwritten.is_empty(), "{id}: {:?}", s2.unwritten);
    assert_eq!(stable, text, "{id}: a second save writes the same bytes");
    let before = objects(&read, id);
    let after = objects(&text, id);
    assert_eq!((before.len(), after.len()), (3, 3), "{id}");
    assert_eq!(unknowns(&read, id, "name"), want_names, "{id}: raw names in the source");
    assert_eq!(unknowns(&text, id, "name"), want_names, "{id}: each named region keeps its raw name exactly");
    let bands = [(108, 110), (112, 114), (116, 118)];
    for (at, name) in names.iter().enumerate() {
        assert!(after[at].contains(&format!("(name \"{name}\")")), "{id}: {}", after[at]);
        for other in names.iter().filter(|other| *other != name) {
            assert!(!after[at].contains(&format!("(name \"{other}\")")), "{id}: {}", after[at]);
        }
        let (a, b) = bands[at];
        let (x0, x1) = (121 + at, 123 + at);
        for (x, y) in [(x0, a), (x1, a), (x1, b), (x0, b)] {
            assert!(after[at].contains(&format!("(xy {x} {y})")), "{id}: region {at} moved to its own shape: {}", after[at]);
        }
        assert_ne!(after[at], before[at], "{id}");
    }
    let want_unknowns: Vec<String> = ["one", "two", "three"].iter().map(|name| format!("(mystery \"{name}\")")).collect();
    assert_eq!(unknowns(&read, id, "mystery"), want_unknowns, "{id}: distinct unknown fields in the source");
    assert_eq!(unknowns(&text, id, "mystery"), want_unknowns, "{id}: each named region keeps its own unknown field");
    let kinds: Vec<_> = again.boards[0].items.iter().filter(|it| is(it, id)).map(|it| it.kind.clone()).collect();
    assert_eq!(kinds, want, "{id}: all three have their new shapes");
}

#[test]
fn regions_with_custom_hatch_thickness_and_keepout_keep_them_when_moved() {
    let id = CUSTOM_REGION;
    let read = custom_regions_source(id);
    let want = std::cell::RefCell::new(None);
    let edit = |p: &mut Project| {
        let targets: Vec<usize> = p.boards[0].items.iter().enumerate().filter(|(_, it)| is(it, id)).map(|(at, _)| at).collect();
        assert_eq!(targets.len(), 3, "three custom regions");
        let expected: Vec<Kind> = targets.iter().enumerate().map(|(k, &at)| {
            let mut item = p.boards[0].items[at].clone();
            let Kind::Region { polygon, .. } = &mut item.kind else { panic!("not a region") };
            let dx = (k as i64 + 1) * 1_000_000;
            polygon.outline.iter_mut().for_each(|q| q.x += dx);
            let kind = item.kind.clone();
            p.boards[0].items[at] = item;
            kind
        }).collect();
        *want.borrow_mut() = Some(expected);
    };
    let (s, text, again, s2, stable) = save_again(&read, id, 3, &edit);
    let want = want.borrow_mut().take().expect("the expected shapes");
    assert!(s.unwritten.is_empty(), "{id}: {:?}", s.unwritten);
    assert_eq!(s.changed, ["small.kicad_pcb"], "{id}");
    assert!(s2.changed.is_empty(), "{id}: {:?}", s2.changed);
    assert!(s2.unwritten.is_empty(), "{id}: {:?}", s2.unwritten);
    assert_eq!(stable, text, "{id}: a second save writes the same bytes");
    let before = objects(&read, id);
    let after = objects(&text, id);
    assert_eq!((before.len(), after.len()), (3, 3), "{id}");
    for head in ["name", "hatch", "min_thickness", "connect_pads", "mystery"] {
        assert_eq!(unknowns(&text, id, head), unknowns(&read, id, head), "{id}: raw {head} kept exact");
    }
    for head in ["tracks", "vias", "pads", "copperpour", "footprints"] {
        assert_eq!(keepout_fields(&text, id, head), keepout_fields(&read, id, head), "{id}: keepout {head} kept exact");
    }
    assert_eq!(unknowns(&read, id, "hatch"), vec!["(hatch edge 0.25)".to_string(), "(hatch edge 0.1)".to_string(), "(hatch edge 0.4)".to_string()], "{id}: distinct raw hatch fields");
    assert_eq!(unknowns(&read, id, "min_thickness"), vec!["(min_thickness 0.35)".to_string(), "(min_thickness 0.15)".to_string(), "(min_thickness 0.3)".to_string()], "{id}: distinct raw thickness fields");
    assert_eq!(keepout_fields(&read, id, "footprints"), vec!["(footprints allowed)".to_string(), "(footprints not_allowed)".to_string(), "(footprints allowed)".to_string()], "{id}: distinct raw keepout fields");
    let bands = [(108, 110), (112, 114), (116, 118)];
    for at in 0..3 {
        let (a, b) = bands[at];
        let (x0, x1) = (121 + at, 123 + at);
        for (x, y) in [(x0, a), (x1, a), (x1, b), (x0, b)] {
            assert!(after[at].contains(&format!("(xy {x} {y})")), "{id}: region {at} moved to its own shape: {}", after[at]);
        }
        assert_ne!(after[at], before[at], "{id}");
    }
    let kinds: Vec<_> = again.boards[0].items.iter().filter(|it| is(it, id)).map(|it| it.kind.clone()).collect();
    assert_eq!(kinds, want, "{id}: all three have their new shapes");
}

/// Move coincident keepout zones with one id together, then save, reopen and save again: one write,
/// a byte exact second save, every raw setting kept, and every zone reopening with the same shape.
fn coincident_keepouts_roundtrip(read: &str, id: u32, raw_heads: &[&str], what: &str) -> (String, Vec<String>) {
    let want = std::cell::RefCell::new(None);
    let edit = |p: &mut Project| {
        let targets: Vec<usize> = p.boards[0].items.iter().enumerate().filter(|(_, it)| is(it, id)).map(|(at, _)| at).collect();
        assert_eq!(targets.len(), 2, "two {what}");
        let mut expected = p.boards[0].items[targets[0]].clone();
        shift(&mut expected);
        *want.borrow_mut() = Some(expected.kind.clone());
        for at in targets {
            shift(&mut p.boards[0].items[at]);
        }
    };
    let (s, text, again, s2, stable) = save_again(read, id, 2, &edit);
    let want = want.borrow_mut().take().expect("the expected shape");
    assert!(s.unwritten.is_empty(), "{id}: {:?}", s.unwritten);
    assert_eq!(s.changed, ["small.kicad_pcb"], "{id}");
    assert!(s2.changed.is_empty(), "{id}: {:?}", s2.changed);
    assert!(s2.unwritten.is_empty(), "{id}: {:?}", s2.unwritten);
    assert_eq!(stable, text, "{id}: a second save writes the same bytes");
    let before = objects(read, id);
    let after = objects(&text, id);
    assert_eq!((before.len(), after.len()), (2, 2), "{id}");
    for &head in raw_heads {
        assert_eq!(unknowns(&text, id, head), unknowns(read, id, head), "{id}: raw {head} kept exact");
    }
    for head in ["tracks", "vias", "pads", "copperpour", "footprints"] {
        assert_eq!(keepout_fields(&text, id, head), keepout_fields(read, id, head), "{id}: keepout {head} kept exact");
    }
    for at in 0..2 {
        assert!(after[at].contains("(xy 121 108)") && after[at].contains("(xy 123 110)"), "{id}: {}", after[at]);
        assert_ne!(after[at], before[at], "{id}");
    }
    let kinds: Vec<_> = again.boards[0].items.iter().filter(|it| is(it, id)).map(|it| it.kind.clone()).collect();
    assert_eq!(kinds.len(), 2, "{id}");
    assert!(kinds.iter().all(|k| *k == want), "{id}: both {what} moved alike");
    (text, after)
}

#[test]
fn coincident_regions_with_different_raw_settings_move_together() {
    let id = COINCIDENT_CUSTOM_REGION;
    let read = coincident_custom_regions_source(id);
    let (_text, _after) = coincident_keepouts_roundtrip(&read, id, &["name", "hatch", "min_thickness", "connect_pads", "mystery"], "coincident regions");
    assert_eq!(unknowns(&read, id, "hatch"), vec!["(hatch edge 0.25)".to_string(), "(hatch edge 0.1)".to_string()], "{id}: distinct raw hatch fields");
    assert_eq!(unknowns(&read, id, "min_thickness"), vec!["(min_thickness 0.35)".to_string(), "(min_thickness 0.15)".to_string()], "{id}: distinct raw thickness fields");
    assert_eq!(keepout_fields(&read, id, "footprints"), vec!["(footprints allowed)".to_string(), "(footprints not_allowed)".to_string()], "{id}: distinct raw keepout fields");
}

/// Coincident keepout zones that share an id and shape but differ in unsupported raw settings are
/// ambiguous; moving both together keeps every raw setting exactly and saving again is byte exact.
#[test]
fn ambiguous_keepout_zones_keep_unsupported_settings_after_move() {
    let id = AMBIGUOUS_KEEPOUT;
    let read = ambiguous_keepout_source(id);
    let (_text, after) = coincident_keepouts_roundtrip(&read, id, &["name", "hatch", "connect_pads", "min_thickness", "fill", "mystery"], "ambiguous keepouts");
    assert_eq!(unknowns(&read, id, "name"), vec!["(name \"Zone one\")".to_string(), "(name \"Zone two\")".to_string()], "{id}: distinct raw names");
    assert_eq!(unknowns(&read, id, "hatch"), vec!["(hatch edge 0.25)".to_string(), "(hatch edge 0.1)".to_string()], "{id}: distinct raw hatch fields");
    assert_eq!(unknowns(&read, id, "min_thickness"), vec!["(min_thickness 0.35)".to_string(), "(min_thickness 0.15)".to_string()], "{id}: distinct raw thickness fields");
    assert_eq!(keepout_fields(&read, id, "footprints"), vec!["(footprints allowed)".to_string(), "(footprints not_allowed)".to_string()], "{id}: distinct raw keepout fields");
    assert!(after[0].contains("(filled_areas_thickness yes)") && !after[1].contains("(filled_areas_thickness"), "{id}: raw filled_areas_thickness kept on one zone only");
    assert!(after[0].contains("(thermal_gap 0.4)") && after[1].contains("(thermal_gap 0.2)"), "{id}: distinct raw fill settings kept");
    assert!(after[0].contains("(clearance 0.3)") && after[1].contains("(clearance 0.1)"), "{id}: distinct raw clearances kept");
}

#[test]
fn partial_move_of_ambiguous_regions_with_different_settings_is_refused() {
    let id = COINCIDENT_CUSTOM_REGION;
    let read = coincident_custom_regions_source(id);
    let (s, text, again, s2, stable) = save_again(&read, id, 2, &|p| {
        let at = p.boards[0].items.iter().enumerate().filter(|(_, it)| is(it, id)).map(|(at, _)| at).next().unwrap();
        shift(&mut p.boards[0].items[at]);
    });
    assert!(told(&s).contains("region"), "{}", told(&s));
    assert_eq!(s.unwritten.len(), 1, "one refusal for the group: {:?}", s.unwritten);
    assert!(s.unwritten[0].kind.contains("give the objects separate ids in KiCad"), "{}", s.unwritten[0].kind);
    assert_eq!(text, read, "the file is left as it was");
    assert_eq!(stable, text, "saving the reopened file writes the same bytes");
    assert!(s2.changed.is_empty() && s2.unwritten.is_empty(), "{:?} {:?}", s2.changed, s2.unwritten);
    let reopened: Vec<&Item> = again.boards[0].items.iter().filter(|it| is(it, id)).map(|it| &**it).collect();
    assert_eq!(reopened.len(), 2, "both regions reopen");
    assert_eq!(object(&text, id), object(&read, id));
}

/// Move coincident ordinary pours with one id together, save, reopen and save again. Every
/// persisted field of both copies must come back; only the derived `poured` hash may differ.
fn coincident_pours_roundtrip(read: &str, id: u32, hatch: &str, before_shift: &dyn Fn(&mut Project, &[usize])) {
    let want = std::cell::RefCell::new(None);
    let want_nets = std::cell::RefCell::new(None);
    let edit = |p: &mut Project| {
        let targets: Vec<usize> = p.boards[0].items.iter().enumerate().filter(|(_, it)| is(it, id)).map(|(at, _)| at).collect();
        assert_eq!(targets.len(), 2, "two coincident pours");
        let mut expected = p.boards[0].items[targets[0]].clone();
        shift(&mut expected);
        *want.borrow_mut() = Some(expected.kind.clone());
        *want_nets.borrow_mut() = Some(targets.iter().map(|&at| p.boards[0].items[at].net).collect::<Vec<_>>());
        before_shift(p, &targets);
        for at in targets {
            shift(&mut p.boards[0].items[at]);
        }
    };
    let (s, text, again, s2, stable) = save_again(read, id, 2, &edit);
    let want = want.borrow_mut().take().expect("the expected shape");
    let want_nets = want_nets.borrow_mut().take().expect("the expected nets");
    assert!(s.unwritten.is_empty(), "{id} {hatch}: {:?}", s.unwritten);
    assert_eq!(s.changed, ["small.kicad_pcb"], "{id} {hatch}");
    assert!(s2.changed.is_empty(), "{id} {hatch}: {:?}", s2.changed);
    assert!(s2.unwritten.is_empty(), "{id} {hatch}: {:?}", s2.unwritten);
    assert_eq!(stable, text, "{id} {hatch}: a second save writes the same bytes");
    let before = objects(read, id);
    let after = objects(&text, id);
    assert_eq!((before.len(), after.len()), (2, 2), "{id} {hatch}");
    let want_unknowns = vec!["(mystery \"one\")".to_string(), "(mystery \"two\")".to_string()];
    assert_eq!(unknowns(&text, id, "mystery"), want_unknowns, "{id} {hatch}: each duplicate keeps its own unknown field");
    for at in 0..2 {
        assert!(after[at].contains(&format!("(hatch {hatch})")), "{id} {hatch}: {}", after[at]);
        assert_ne!(after[at], before[at], "{id} {hatch}");
    }
    for n in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 100, 200] {
        assert_eq!(object(&text, n), object(read, n), "{id} {hatch}: object {n} is left as it was");
    }
    // `poured` is only a derived cache of the fill and the geometry it was poured from. KiCad does
    // not store it, so reopening computes a new hash from the moved geometry; ignore only that
    // value and compare both copies strictly on every persisted field, including outline and fill.
    let reopened = |kind: &Kind| {
        let mut kind = kind.clone();
        if let Kind::Pour(pour) = &mut kind {
            pour.poured = 0;
        }
        kind
    };
    let kinds: Vec<_> = again.boards[0].items.iter().filter(|it| is(it, id)).map(|it| reopened(&it.kind)).collect();
    let expected = reopened(&want);
    assert_eq!(kinds, vec![expected.clone(), expected], "{id} {hatch}: both coincident pours moved alike");
    assert!(want_nets.iter().all(|net| net.is_some()), "{id} {hatch}: both pours have a net before saving");
    let nets: Vec<_> = again.boards[0].items.iter().filter(|it| is(it, id)).map(|it| it.net).collect();
    assert_eq!(nets, want_nets, "{id} {hatch}: both coincident pours keep their net");
}

/// Coincident ordinary pours with one id and the same hatch, default or not, move together, each
/// keeping its own raw fields, and reopen as the same design.
#[test]
fn coincident_pours_with_the_same_hatch_move_together() {
    let id = COINCIDENT_POUR;
    for hatch in ["edge 0.5", "edge 0.25", "full 0.25"] {
        let read = coincident_pours_source(id, [hatch, hatch]);
        coincident_pours_roundtrip(&read, id, hatch, &|_, _| {});
    }
}

/// Coincident pours with one id and otherwise identical raw zones but different derived fill hashes
/// still match as duplicates and move together; the hash is not in the KiCad file.
#[test]
fn coincident_pours_with_different_derived_hashes_move_together() {
    let id = COINCIDENT_POUR;
    let read = coincident_pours_source(id, ["edge 0.25", "edge 0.25"]);
    coincident_pours_roundtrip(&read, id, "edge 0.25", &|p, targets| {
        for (k, &at) in targets.iter().enumerate() {
            if let Kind::Pour(pour) = &mut p.boards[0].items[at].kind {
                pour.poured = [11, 22][k];
            }
        }
    });
}

/// Ordinary pour duplicates that share an id and shape but differ in raw hatch are ambiguous:
/// hatch is not kept in our model, so changes are refused and each raw field stays as written.
#[test]
fn coincident_pours_with_different_hatch_are_protected() {
    let id = COINCIDENT_POUR;
    let read = coincident_pours_source(id, ["edge 0.25", "edge 0.1"]);
    let (s, text, again, s2, stable) = save_again(&read, id, 2, &|p| {
        let targets: Vec<usize> = p.boards[0].items.iter().enumerate().filter(|(_, it)| is(it, id)).map(|(at, _)| at).collect();
        assert_eq!(targets.len(), 2, "two coincident pours");
        for at in targets {
            shift(&mut p.boards[0].items[at]);
        }
    });
    assert!(told(&s).contains("polygon"), "{}", told(&s));
    assert_eq!(s.unwritten.len(), 1, "one refusal for the group: {:?}", s.unwritten);
    assert!(s.unwritten[0].kind.contains("give the objects separate ids in KiCad"), "{}", s.unwritten[0].kind);
    assert_eq!(text, read, "the file is left as it was");
    assert_eq!(stable, text, "saving the reopened file writes the same bytes");
    assert!(s2.changed.is_empty() && s2.unwritten.is_empty(), "{:?} {:?}", s2.changed, s2.unwritten);
    let reopened: Vec<&Item> = again.boards[0].items.iter().filter(|it| is(it, id)).map(|it| &**it).collect();
    assert_eq!(reopened.len(), 2, "both pours reopen");
    assert_eq!(unknowns(&text, id, "hatch"), vec!["(hatch edge 0.25)".to_string(), "(hatch edge 0.1)".to_string()], "raw hatch fields stay exact");
    assert_eq!(unknowns(&text, id, "mystery"), vec!["(mystery \"one\")".to_string(), "(mystery \"two\")".to_string()], "each duplicate keeps its own unknown field");
    assert_eq!(object(&text, id), object(&read, id));
}

/// Partial or unequal edits to coincident ordinary pours are refused as a whole, leaving the file
/// and its raw hatch as they were.
fn partial_or_unequal_pour_edits_are_refused(read: &str, hatch: &str, before_shift: &dyn Fn(&mut Project, &[usize])) {
    let id = COINCIDENT_POUR;
    let cases: [(&str, &dyn Fn(&mut Project)); 2] = [
        ("partial", &|p| {
            let targets: Vec<usize> = p.boards[0].items.iter().enumerate().filter(|(_, it)| is(it, id)).map(|(at, _)| at).collect();
            assert_eq!(targets.len(), 2, "two coincident pours");
            before_shift(p, &targets);
            shift(&mut p.boards[0].items[targets[0]]);
        }),
        ("unequal", &|p| {
            let targets: Vec<usize> = p.boards[0].items.iter().enumerate().filter(|(_, it)| is(it, id)).map(|(at, _)| at).collect();
            assert_eq!(targets.len(), 2, "two coincident pours");
            before_shift(p, &targets);
            for &at in &targets {
                shift(&mut p.boards[0].items[at]);
            }
            shift(&mut p.boards[0].items[targets[1]]);
        }),
    ];
    for (what, edit) in cases {
        let (s, text, again, s2, stable) = save_again(read, id, 2, edit);
        assert!(told(&s).contains("polygon"), "polygon {what}: {}", told(&s));
        assert_eq!(s.unwritten.len(), 1, "polygon {what}: one refusal for the group: {:?}", s.unwritten);
        assert!(s.unwritten[0].kind.contains("give the objects separate ids in KiCad"), "polygon {what}: {}", s.unwritten[0].kind);
        assert_eq!(text, read, "polygon {what}: the file is left as it was");
        assert_eq!(stable, text, "polygon {what}: saving the reopened file writes the same bytes");
        assert!(s2.changed.is_empty() && s2.unwritten.is_empty(), "polygon {what}: {:?} {:?}", s2.changed, s2.unwritten);
        let reopened: Vec<&Item> = again.boards[0].items.iter().filter(|it| is(it, id)).map(|it| &**it).collect();
        assert_eq!(reopened.len(), 2, "polygon {what}: both pours reopen");
        let raw_hatch = format!("(hatch {hatch})");
        assert_eq!(unknowns(&text, id, "hatch"), vec![raw_hatch.clone(), raw_hatch], "polygon {what}: raw hatch fields stay exact");
        assert_eq!(object(&text, id), object(read, id), "polygon {what}");
    }
}

/// Partial or unequal edits to coincident ordinary pours with the same hatch are refused as a
/// whole, leaving the file and its raw hatch as they were.
#[test]
fn partial_or_unequal_pour_edits_with_the_same_hatch_are_refused() {
    let id = COINCIDENT_POUR;
    let read = coincident_pours_source(id, ["edge 0.25", "edge 0.25"]);
    partial_or_unequal_pour_edits_are_refused(&read, "edge 0.25", &|_, _| {});
}

/// Partial or unequal edits to coincident ordinary pours with different derived fill hashes are
/// refused as a whole, even though the hash is not stored in the KiCad file.
#[test]
fn partial_or_unequal_pour_edits_with_different_derived_hashes_are_refused() {
    let id = COINCIDENT_POUR;
    let read = coincident_pours_source(id, ["edge 0.25", "edge 0.25"]);
    partial_or_unequal_pour_edits_are_refused(&read, "edge 0.25", &|p, targets| {
        for (k, &at) in targets.iter().enumerate() {
            if let Kind::Pour(pour) = &mut p.boards[0].items[at].kind {
                pour.poured = [11, 22][k];
            }
        }
    });
}

/// A group with two equal parts and one of another place moves together and reopens as the same
/// design.
#[test]
fn mixed_part_groups_move_together() {
    let foot = 400;
    let a = part_for(foot, 100, 0);
    let b = part_for(foot, 100, 500);
    let c = part_for(foot, 200, 700);
    let read = small::board();
    let read = read.replacen(&object(&read, 100), &format!("{a}\n\t{b}"), 1);
    let read = read.replacen(&object(&read, 200), &c, 1);
    let edit = |p: &mut Project| {
        let targets: Vec<usize> = p.boards[0].components.iter().enumerate()
            .filter(|(_, part)| part.origin.as_ref().is_some_and(|o| o.stream == uid(foot)))
            .map(|(at, _)| at).collect();
        assert_eq!(targets.len(), 3, "two equal and one distinct part");
        for at in targets {
            p.boards[0].components[at].placement.at.y += 1_000_000;
        }
    };
    let (s, text, again, s2, stable) = save_again(&read, foot, 3, &edit);
    assert!(s.unwritten.is_empty(), "{:?}", s.unwritten);
    assert_eq!(s.changed, ["small.kicad_pcb"]);
    assert!(s2.changed.is_empty(), "{:?}", s2.changed);
    assert!(s2.unwritten.is_empty(), "{:?}", s2.unwritten);
    assert_eq!(stable, text, "a second save writes the same bytes");
    let before = objects(&read, foot);
    let after = objects(&text, foot);
    assert_eq!((before.len(), after.len()), (3, 3));
    for at in 0..2 {
        assert!(after[at].contains("(at 110 104)"), "{at}: {}", after[at]);
    }
    assert!(after[2].contains("(at 120 109 90)"), "{}", after[2]);
    let moved = again.boards[0].components.iter().filter(|part| part.origin.as_ref().is_some_and(|o| o.stream == uid(foot))).count();
    assert_eq!(moved, 3, "all three parts reopen");
}

/// Many equal shapes in a part, with a last one that differs, are matched without trying every
/// ordering, and the part edited is the one that has its shape.
#[test]
fn many_equal_shapes_with_a_last_mismatch_are_matched() {
    const MANY: u32 = 14;
    let foot = 400;
    let lines = |first: u32, last: &str| {
        let mut s = String::new();
        for i in 0..MANY {
            s.push_str(&line_node(first + i, "0.735"));
        }
        s.push_str(&line_node(first + MANY, last));
        s
    };
    let a = part_for(foot, 100, 0).replacen("\t\t(pad \"1\"", &format!("{}\t\t(pad \"1\"", lines(1000, "1.5")), 1);
    let b = part_for(foot, 100, 500).replacen("\t\t(pad \"1\"", &format!("{}\t\t(pad \"1\"", lines(2000, "2.5")), 1);
    let read = small::board();
    let read = read.replacen(&object(&read, 100), &format!("{a}\n\t{b}"), 1);
    let edit = |p: &mut Project| {
        let second = p.boards[0].components.iter().enumerate()
            .filter(|(_, part)| part.origin.as_ref().is_some_and(|o| o.stream == uid(foot)))
            .nth(1).unwrap().0;
        p.boards[0].components[second].placement.at.y += 1_000_000;
    };
    let (s, text, again, s2, stable) = save_again(&read, foot, 2, &edit);
    assert!(s.unwritten.is_empty(), "{:?}", s.unwritten);
    assert_eq!(s.changed, ["small.kicad_pcb"]);
    assert!(s2.changed.is_empty(), "{:?}", s2.changed);
    assert!(s2.unwritten.is_empty(), "{:?}", s2.unwritten);
    assert_eq!(stable, text, "a second save writes the same bytes");
    let before = objects(&read, foot);
    let after = objects(&text, foot);
    assert_eq!((before.len(), after.len()), (2, 2));
    assert!(after[0].contains("(at 110 105)") && after[0].contains("(start -0.25 1.5)"), "{}", after[0]);
    assert!(after[1].contains("(at 110 104)") && after[1].contains("(start -0.25 2.5)"), "{}", after[1]);
    assert_eq!(object(&text, 200), object(&read, 200), "the other part keeps its text");
    let parts = again.boards[0].components.iter().filter(|part| part.origin.as_ref().is_some_and(|o| o.stream == uid(foot))).count();
    assert_eq!(parts, 2, "both parts reopen");
}

/// The items of a part from our own library have the ids they have there, which other things on the
/// board can have too.
#[test]
fn new_parts_with_the_ids_of_others() {
    let read = small::board();
    let (s, text) = save(&read, &|p| {
        let b = &p.boards[0];
        let taken: Vec<_> = b.components.iter().map(|c| c.id).chain(b.items.iter().rev().map(|i| i.id)).collect();
        for (k, name) in (1..).zip(["R3", "R4"]) {
            let mut new = (*p.boards[0].components[0]).clone();
            (new.id, new.origin, new.designator) = (p.new_id(), None, name.into());
            new.placement.at.x += 5_000_000 * k;
            new.footprint.items.iter_mut().zip(&taken).for_each(|(i, id)| (i.id, i.origin) = (*id, None));
            p.boards[0].components.push(new.into());
        }
    });
    assert_eq!(told(&s), "");
    assert!(s.taken_out.is_empty(), "{:?}", s.taken_out);
    assert_eq!(Doc::parse(&text).unwrap().root().find_all("footprint").count(), 4);
}

/// With one id for two objects of one place and shape it cannot be told which is which: what is done
/// to either is told.
#[test]
fn objects_that_share_an_id() {
    let read = small::board();
    let track = object(&read, 6);
    let twice = |o: &str| read.replacen(o, &format!("{o}\n\t{o}"), 1);
    let nth = |p: &Project, n: u32, k: usize| p.boards[0].items.iter().enumerate().filter(|(_, i)| is(i, n)).nth(k).unwrap().0;
    for k in 0..2 {
        let two = twice(&track);
        let edits: [&dyn Fn(&mut Project); 2] = [
            &|p| {
                let at = nth(p, 6, k);
                p.boards[0].items.remove(at);
            },
            &|p| {
                let at = nth(p, 6, k);
                shift(&mut p.boards[0].items[at]);
            },
        ];
        for edit in edits {
            let (s, text) = save(&two, edit);
            assert!(told(&s).contains("track"), "{k}: {}", told(&s));
            assert_eq!(s.unwritten.len(), 1, "{k}: one refusal for the group: {:?}", s.unwritten);
            assert!(s.unwritten[0].kind.contains("give the objects separate ids in KiCad"), "{k}: {}", s.unwritten[0].kind);
            assert_eq!(text, two);
        }
    }
    // Two lines of one part with different places.
    let two = read.replacen(&uid(106), &uid(105), 1);
    let (_, text) = save(&two, &|p| {
        let c = p.boards[0].components.iter_mut().find(|c| c.designator == "R1").unwrap();
        let at = c.footprint.items.iter().rposition(|i| is(i, 105)).unwrap();
        c.footprint.items.remove(at);
    });
    assert_eq!(text.matches(&uid(105)).count(), 1);
    let r1 = object(&text, 100);
    assert!(r1.contains("(start -0.25 -0.735)"), "{r1}");
    assert!(!r1.contains("(start -0.25 0.735)"), "{r1}");
    assert_eq!(object(&text, 200), object(&two, 200), "R2 is byte identical to before");
}

/// Parts with one KiCad id but different places are told apart by where they are; editing one leaves
/// the other and every unrelated object as it was.
#[test]
fn parts_that_share_an_id_are_told_apart_by_place() {
    let read = small::board();
    let part = object(&read, 200);
    let two = read.replacen(&part, &format!("{part}\n\t{}", part.replace("(at 120 110 90)", "(at 125 110 90)")), 1);
    let second = |p: &Project, k: usize| p.boards[0].components.iter().enumerate().filter(|(_, c)| c.designator == "R2").nth(k).unwrap().0;
    for k in 0..2 {
        let (s, text) = save(&two, &|p| {
            let at = second(p, k);
            p.boards[0].components[at].placement.at.y += 1_000_000;
        });
        assert!(told(&s).is_empty(), "{k}: {}", told(&s));
        let ats: Vec<String> = Doc::parse(&text).unwrap().root().find_all("footprint").filter(|f| f.value("uuid").as_deref() == Some(&*uid(200))).map(|f| f.find("at").unwrap().raw().to_string()).collect();
        let want: Vec<String> = if k == 0 { vec!["(at 120 109 90)".into(), "(at 125 110 90)".into()] } else { vec!["(at 120 110 90)".into(), "(at 125 109 90)".into()] };
        assert_eq!(ats, want, "{k}: {text}");
        for n in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 100] {
            assert_eq!(object(&text, n), object(&two, n), "object {n} survives moving R2 {k}");
        }
    }
    for k in 0..2 {
        let (s, text) = save(&two, &|p| {
            let at = second(p, k);
            p.boards[0].components[at].footprint.items.pop();
        });
        assert!(told(&s).is_empty(), "{k}: {}", told(&s));
        assert_eq!(text.matches(&uid(208)).count(), 1, "only one R2 loses its pad {k}");
        let footprints: Vec<String> = Doc::parse(&text).unwrap().root().find_all("footprint").filter(|f| f.value("uuid").as_deref() == Some(&*uid(200))).map(|f| f.raw().to_string()).collect();
        assert_eq!(footprints.len(), 2, "{k}");
        assert_eq!(footprints.iter().filter(|f| f.contains(&uid(208))).count(), 1, "{k}: both R2 would lose their pad");
        for n in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 100] {
            assert_eq!(object(&text, n), object(&two, n), "object {n} survives editing R2 {k}");
        }
    }
    for k in 0..2 {
        let (s, text) = save(&two, &|p| {
            let at = second(p, k);
            p.boards[0].components.remove(at);
        });
        assert!(told(&s).is_empty(), "{k}: {}", told(&s));
        let footprints: Vec<String> = Doc::parse(&text).unwrap().root().find_all("footprint").filter(|f| f.value("uuid").as_deref() == Some(&*uid(200))).map(|f| f.raw().to_string()).collect();
        assert_eq!(footprints.len(), 1, "{k}");
        let left = if k == 0 { "(at 125 110 90)" } else { "(at 120 110 90)" };
        assert!(footprints[0].contains(left), "{k}: {left}");
        for n in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 100] {
            assert_eq!(object(&text, n), object(&two, n), "object {n} survives deleting R2 {k}");
        }
    }
}

/// Either of two objects that share a UUID and have different shapes is edited by its shape; the
/// bytes of the other objects stay, and saving the reopened file again writes the same text. Objects
/// of one shape cannot be told apart and are left as they were.
#[test]
fn shared_id_with_distinct_shapes_edits_one_and_reopens() {
    let read = small::board();
    let track = object(&read, 6);
    let copy = track.replace("(start 110.9125 105)", "(start 110.9125 115)").replace("(end 114 105)", "(end 114 115)");
    assert_ne!(copy, track);
    let two = read.replacen(&track, &format!("{track}\n\t{copy}"), 1);
    for k in 0..2 {
        let dir = temp_dir("shared-shape");
        let from = small::project(&dir);
        let pcb = from.with_extension("kicad_pcb");
        std::fs::write(&pcb, &two).unwrap();
        let i = import_project(&from).unwrap();
        let mut p = i.project;
        let target = p.boards[0].items.iter().enumerate().filter(|(_, it)| is(it, 6)).nth(k).unwrap().0;
        if let Kind::Track { width, .. } = &mut p.boards[0].items[target].kind {
            *width = 400_000;
        }
        let to = dir.join("out");
        let s = save_into(&p, &from, &i.read, &to).unwrap();
        assert_eq!(s.changed, ["small.kicad_pcb"]);
        assert!(s.unwritten.is_empty(), "{k}: {:?}", s.unwritten);
        assert_eq!(std::fs::read_to_string(&pcb).unwrap(), two, "the source was written");
        let text = std::fs::read_to_string(to.join("small.kicad_pcb")).unwrap();
        opens(&dir, &to.join("small.kicad_pcb"));
        let segments = |text: &str| Doc::parse(text).unwrap().root().find_all("segment").filter(|n| n.value("uuid").as_deref() == Some(&*uid(6))).map(|n| n.raw().to_string()).collect::<Vec<_>>();
        let before = segments(&two);
        let after = segments(&text);
        assert_eq!((before.len(), after.len()), (2, 2));
        let other = 1 - k;
        let place = if k == 0 { "105" } else { "115" };
        assert_eq!(after[other], before[other], "{k}: the other object with that id keeps its bytes");
        assert!(after[k].contains("(width 0.4)"), "{k}: the edited object is written: {}", after[k]);
        assert!(after[k].contains(place), "{k}: the edited object is the one at {place}: {}", after[k]);
        assert_eq!(text, two.replacen(&before[k], &after[k], 1), "{k}: only the edited object's bytes changed");
        let again = import_project(&to.join("small.kicad_pro")).unwrap();
        let to2 = dir.join("again");
        let s2 = save_into(&again.project, &to.join("small.kicad_pro"), &again.read, &to2).unwrap();
        assert!(s2.changed.is_empty(), "{k}: {:?}", s2.changed);
        assert!(s2.unwritten.is_empty(), "{k}: {:?}", s2.unwritten);
        assert_eq!(std::fs::read_to_string(to2.join("small.kicad_pcb")).unwrap(), text, "{k}: a second save writes the same bytes");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    let dir = temp_dir("shared-shape-ambiguous");
    let from = small::project(&dir);
    let pcb = from.with_extension("kicad_pcb");
    let same = read.replacen(&track, &format!("{track}\n\t{track}"), 1);
    std::fs::write(&pcb, &same).unwrap();
    let i = import_project(&from).unwrap();
    let mut p = i.project;
    let target = p.boards[0].items.iter().enumerate().filter(|(_, it)| is(it, 6)).nth(1).unwrap().0;
    if let Kind::Track { width, .. } = &mut p.boards[0].items[target].kind {
        *width = 400_000;
    }
    let to = dir.join("out");
    let s = save_into(&p, &from, &i.read, &to).unwrap();
    assert!(told(&s).contains("track"), "{}", told(&s));
    assert_eq!(s.unwritten.len(), 1, "one refusal for the group: {:?}", s.unwritten);
    assert!(s.unwritten[0].kind.contains("give the objects separate ids in KiCad"), "{}", s.unwritten[0].kind);
    assert_eq!(std::fs::read_to_string(&pcb).unwrap(), same);
    assert_eq!(std::fs::read_to_string(to.join("small.kicad_pcb")).unwrap(), same, "indistinguishable objects leave the file untouched");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// KiCad writes files with one id for more than one object, and a part can have an opening of its own
/// in the board. Moving the part, or the opening inside it, leaves every other object where it was.
#[test]
fn shared_ids_and_moved_openings_keep_unaffected_items() {
    let opening = format!(
        "\t\t(fp_poly\n\t\t\t(pts (xy -0.5 2) (xy 0.5 2) (xy 0.5 3) (xy -0.5 3))\n\t\t\t(stroke (width 0.05) (type solid))\n\t\t\t(fill no)\n\t\t\t(layer \"Edge.Cuts\")\n\t\t\t(uuid \"{}\")\n\t\t)\n",
        uid(141)
    );
    let read = small::board().replacen("\t\t(pad \"1\" smd roundrect", &format!("{opening}\t\t(pad \"1\" smd roundrect"), 1);
    assert_eq!(read.matches("(fp_poly").count(), 1);
    // Every object except R1, which carries the opening.
    let unaffected = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 200];

    // The opening moves with its part.
    let (_, text) = save(&read, &|p| {
        p.boards[0].components.iter_mut().find(|c| c.designator == "R1").unwrap().placement.at.x += 5_000_000;
    });
    assert!(text.contains("(at 115 105)"), "{text}");
    for n in unaffected {
        assert_eq!(object(&text, n), object(&read, n), "object {n} survives the moved part");
    }
    assert_eq!(text.matches(&uid(11)).count(), 2, "both objects with one id survive");
    assert_eq!(text.matches("(fp_poly").count(), 1, "the opening survives with its part");

    // Moving the opening inside its part leaves the rest of the board alone too. What the save says
    // of the opening is looked at elsewhere; no other object is taken or changed.
    let (_, text) = save(&read, &|p| move_opening(p, 2_000_000));
    assert!(text.contains("(xy 2.5"), "moved opening is written: {text}");
    for n in unaffected {
        assert_eq!(object(&text, n), object(&read, n), "object {n} survives the moved opening");
    }
    assert_eq!(text.matches(&uid(11)).count(), 2, "both objects with one id survive");
}

/// Moving an opening inside a part keeps the opening's own id, leaves one opening in its place, and
/// changes no other object on the board.
#[test]
fn a_moved_opening_in_a_part_keeps_its_id_and_other_ids() {
    let opening = format!(
        "\t\t(fp_poly\n\t\t\t(pts (xy -0.5 2) (xy 0.5 2) (xy 0.5 3) (xy -0.5 3))\n\t\t\t(stroke (width 0.05) (type solid))\n\t\t\t(fill no)\n\t\t\t(layer \"Edge.Cuts\")\n\t\t\t(uuid \"{}\")\n\t\t)\n",
        uid(141)
    );
    let read = small::board().replacen("\t\t(pad \"1\" smd roundrect", &format!("{opening}\t\t(pad \"1\" smd roundrect"), 1);
    let (_, text) = save(&read, &|p| move_opening(p, 2_000_000));
    let doc = Doc::parse(&text).unwrap();
    let openings: Vec<_> = doc.root().find_all("footprint").flat_map(|f| f.find_all("fp_poly")).collect();
    assert_eq!(openings.len(), 1, "the moved opening replaces the old one");
    assert_eq!(openings[0].value("uuid").as_deref(), Some(&*uid(141)), "the opening keeps its id");
    assert!(openings[0].raw().contains("(xy 2.5"), "the opening is where it was moved: {}", openings[0].raw());
    for n in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 200] {
        assert_eq!(object(&text, n), object(&read, n), "object {n} keeps its id and text");
    }
}

/// Moving an opening twice, through a save and a new import, keeps its id and every other object's
/// id, and leaves one opening and one of every other object.
#[test]
fn moving_an_opening_twice_across_a_save_keeps_its_identity() {
    let opening = format!(
        "\t\t(fp_poly\n\t\t\t(pts (xy -0.5 2) (xy 0.5 2) (xy 0.5 3) (xy -0.5 3))\n\t\t\t(stroke (width 0.05) (type solid))\n\t\t\t(fill no)\n\t\t\t(layer \"Edge.Cuts\")\n\t\t\t(uuid \"{}\")\n\t\t)\n",
        uid(141)
    );
    let read = small::board().replacen("\t\t(pad \"1\" smd roundrect", &format!("{opening}\t\t(pad \"1\" smd roundrect"), 1);
    let dir = temp_dir("ids");
    let from = small::project(&dir);
    std::fs::write(from.with_extension("kicad_pcb"), &read).unwrap();

    let check = |text: &str, x: &str| {
        let doc = Doc::parse(text).unwrap();
        let openings: Vec<_> = doc.root().find_all("footprint").flat_map(|f| f.find_all("fp_poly")).collect();
        assert_eq!(openings.len(), 1, "one opening after the save: {text}");
        assert_eq!(openings[0].value("uuid").as_deref(), Some(&*uid(141)), "the opening keeps its id");
        assert!(openings[0].raw().contains(&format!("(xy {x}")), "the opening is where it was moved: {}", openings[0].raw());
        assert_eq!(doc.root().find_all("footprint").count(), 2, "no part is duplicated: {text}");
        assert_eq!(text.matches("(uuid \"").count(), read.matches("(uuid \"").count(), "no object is added or duplicated");
        for n in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 100, 101, 102, 103, 104, 105, 106, 107, 108, 141, 200] {
            assert_eq!(text.matches(&uid(n)).count(), read.matches(&uid(n)).count(), "object {n} keeps its id");
        }
        for n in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 200] {
            assert_eq!(object(text, n), object(&read, n), "object {n} keeps its id and text");
        }
    };

    let mut first = import_project(&from).unwrap();
    move_opening(&mut first.project, 2_000_000);
    let one = dir.join("one");
    save_into(&first.project, &from, &first.read, &one).unwrap();
    check(&std::fs::read_to_string(one.join("small.kicad_pcb")).unwrap(), "2.5");

    let from = one.join("small.kicad_pro");
    let mut second = import_project(&from).unwrap();
    move_opening(&mut second.project, 2_000_000);
    let two = dir.join("two");
    save_into(&second.project, &from, &second.read, &two).unwrap();
    check(&std::fs::read_to_string(two.join("small.kicad_pcb")).unwrap(), "4.5");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// KiCad's tuning patterns name the tracks they made.
#[test]
fn tuning_patterns() {
    let read = small::board().replacen(&format!("(group \"pair\"\n\t\t(uuid \"{}\")", uid(10)), &format!("(generated\n\t\t(uuid \"{}\")\n\t\t(type tuning_pattern)\n\t\t(name \"Tuning Pattern\")\n\t\t(layer \"F.Cu\")", uid(10)), 1);
    assert!(read.contains("tuning_pattern"));
    // The group around the pattern goes with it.
    let around = format!("\t(group \"around\"\n\t\t(uuid \"{}\")\n\t\t(members \"{}\")\n\t)\n\t(embedded_fonts no)\n)\n", uid(12), uid(10));
    let end = read.rfind("\t(embedded_fonts no)").unwrap();
    let read = format!("{}{around}", &read[..end]);
    let warned = |s: &Saved| s.warnings.iter().filter(|w| w.contains("tuning pattern")).count();

    let (s, text) = save(&read, &|p| shift(p.boards[0].items.iter_mut().find(|i| is(i, 7)).unwrap()));
    assert_eq!((told(&s), warned(&s)), (String::new(), 1));
    assert_eq!(object(&text, 10), object(&read, 10));

    let (s, text) = save(&read, &|p| p.boards[0].items.retain(|i| !is(i, 7)));
    assert_eq!((told(&s), warned(&s)), (String::new(), 1));
    assert!(object(&text, 10).contains(&uid(6)) && !text.contains(&uid(7)));

    let (s, text) = save(&read, &|p| p.boards[0].items.retain(|i| !is(i, 6) && !is(i, 7)));
    assert_eq!(told(&s), "");
    assert_eq!((object(&text, 10), object(&text, 12)), (String::new(), String::new()));

    let (s, _) = save(&read, &|p| shift(p.boards[0].items.iter_mut().find(|i| is(i, 8)).unwrap()));
    assert_eq!(warned(&s), 0);
}

/// What was deleted here is listed, by its name.
#[test]
fn what_is_taken_out_is_listed() {
    let read = small::board();
    let (s, _) = save(&read, &|p| p.boards[0].components.retain(|c| c.designator != "R2"));
    assert_eq!(told(&s), "");
    assert!(s.taken_out.len() == 1 && s.taken_out[0].contains("R2"), "{:?}", s.taken_out);
}

/// A project that is not as it was read is refused, with the names of the files.
#[test]
fn files_that_are_not_as_they_were() {
    let is_refused = |what: &str, change: &dyn Fn(&Path), said: &[&str]| {
        let dir = temp_dir("since");
        let from = small::project(&dir);
        let i = import_project(&from).unwrap();
        change(from.parent().unwrap());
        let e = save_into(&i.project, &from, &i.read, &dir.join("out")).map(|s| s.changed).unwrap_err();
        assert!(e.starts_with("nothing was written: ") && said.iter().all(|s| e.contains(s)), "{what}: {e}");
        assert!(!dir.join("out").exists(), "{what}");
        std::fs::remove_dir_all(&dir).unwrap();
    };
    let edit = |f: &'static str, a: &'static str, b: &'static str| move |d: &Path| {
        let old = std::fs::read_to_string(d.join(f)).unwrap();
        assert!(old.contains(a), "{a}");
        std::fs::write(d.join(f), old.replacen(a, b, 1)).unwrap();
    };
    for (a, b) in [("(width 0.25)", "(width 0.5)"), ("(at 110 105)", "(at 111 106)"), ("\"10k\"", "\"22k\"")] {
        is_refused(a, &edit("small.kicad_pcb", a, b), &["small.kicad_pcb was changed", "import the project again"]);
    }
    is_refused("sheet", &edit("sub/below.kicad_sch", "note", "word"), &["sub/below.kicad_sch was changed"]);
    is_refused("project", &edit("small.kicad_pro", "2.50", "2.51"), &["small.kicad_pro was changed"]);
    is_refused("rules", &edit("small.kicad_dru", "a note", "a rule"), &["small.kicad_dru was changed"]);
    is_refused("rules gone", &|d| std::fs::remove_file(d.join("small.kicad_dru")).unwrap(), &["small.kicad_dru is not used or not there any more"]);
    is_refused("board gone", &|d| std::fs::remove_file(d.join("small.kicad_pcb")).unwrap(), &["small.kicad_pcb is not used or not there any more"]);
    is_refused("a sheet more", &|d| {
        std::fs::write(d.join("small.kicad_sch"), small::sheet(1000, &["sub/below.kicad_sch", "more.kicad_sch"])).unwrap();
        std::fs::write(d.join("more.kicad_sch"), small::sheet(3000, &[])).unwrap();
    }, &["small.kicad_sch was changed", "more.kicad_sch is new"]);
    // Other line ends, as git makes them, are no change.
    let dir = temp_dir("since");
    let from = small::project(&dir);
    let i = import_project(&from).unwrap();
    let pcb = from.with_extension("kicad_pcb");
    std::fs::write(&pcb, small::board().replace('\n', "\r\n")).unwrap();
    save_into(&i.project, &from, &i.read, &dir.join("out")).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A board save with no edit keeps its bytes, and an edit writes only the object that changed.
#[test]
fn board_edits_keep_every_other_object_byte_for_byte() {
    let read = small::board();
    let (s, text) = save(&read, &|_| {});
    assert_eq!(told(&s), "");
    assert_eq!(text, read, "a save with no edit changes nothing");

    let (s, text) = save(&read, &|p| {
        p.boards[0].components.iter_mut().find(|c| c.designator == "R1").unwrap().placement.at.y += 1_000_000;
    });
    assert_eq!(told(&s), "");
    only_object_changed(&read, &text, 100);

    let (s, text) = save(&read, &|p| {
        let c = p.boards[0].components.iter_mut().find(|c| c.designator == "R1").unwrap();
        c.params.iter_mut().find(|q| q.name == "Value").unwrap().value = "22k".into();
    });
    assert_eq!(told(&s), "");
    only_object_changed(&read, &text, 100);

    let (s, text) = save(&read, &|p| shift(p.boards[0].items.iter_mut().find(|i| is(i, 6)).unwrap()));
    assert_eq!(told(&s), "");
    only_object_changed(&read, &text, 6);

    let (s, text) = save(&read, &|p| {
        let zone = p.boards[0].items.iter_mut().find(|i| is(i, 9)).unwrap();
        if let Kind::Pour(z) = &mut zone.kind { z.settings.clearance = Some(250_000) } else { panic!("item 9 is not a pour") }
    });
    assert_eq!(told(&s), "");
    only_object_changed(&read, &text, 9);
}

/// A CopperCraft edit, a native KiCad save with a refill, a reload and a different CopperCraft edit:
/// both edits and KiCad's fill stay, and each own save writes only its edited object.
#[test]
fn alternating_edits_with_native_kicad_keep_all_changes_and_untouched_objects() {
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip("alternating_edits_with_native_kicad_keep_all_changes_and_untouched_objects", "kicad-cli");
        return;
    };
    let dir = temp_dir("alternate-native");
    let from = small::project(&dir);
    let pcb = from.with_extension("kicad_pcb");
    let read = with_obstacle();
    std::fs::write(&pcb, &read).unwrap();
    let store = dir.join("backups");

    let i = import_project(&from).unwrap();
    let mut p = i.project;
    let was_track = track_points(&p, 6);
    shift(p.boards[0].items.iter_mut().find(|i| is(i, 6)).unwrap());
    let want_track = ((was_track.0.0, was_track.0.1 + 1_000_000), (was_track.1.0, was_track.1.1 + 1_000_000));
    let first_before = std::fs::read(&pcb).unwrap();
    let first = save_over(&p, &from, &i.read, &store, &[]).unwrap();
    assert_eq!(first.saved.changed, ["small.kicad_pcb"]);
    assert_eq!(told(&first.saved), "");
    assert_eq!(first.files, [pcb.clone()]);
    assert!(first.backup.starts_with(&store) && first.backup.is_dir(), "the first save made a backup: {:?}", first.backup);
    assert_eq!(std::fs::read(first.backup.join("small.kicad_pcb")).unwrap(), first_before, "the first backup holds the board before the first save");
    let first_text = std::fs::read_to_string(&pcb).unwrap();
    only_object_changed(&read, &first_text, 6);

    let fill_before = ground_fill(&first_text);
    assert!(!fill_before.is_empty(), "the fixture has a ground fill");
    let report = dir.join("native-drc.txt");
    let out = run(&cli, &["pcb", "drc", "--refill-zones", "--save-board", "-o", report.to_str().unwrap(), pcb.to_str().unwrap()]);
    assert!(out.status.success(), "native KiCad refill failed: {}", out_text(&out));
    let native_text = std::fs::read_to_string(&pcb).unwrap();
    assert_ne!(native_text, first_text, "native KiCad saved the board: {}", out_text(&out));
    let fill_after = ground_fill(&native_text);
    assert_ne!(fill_after, fill_before, "native KiCad refilled the ground pour: {}", out_text(&out));

    let i = import_project(&from).unwrap();
    let mut p = i.project;
    assert_eq!(track_points(&p, 6), want_track, "the first CopperCraft edit survived KiCad's save");
    let was_via = via_at(&p, 8);
    shift(p.boards[0].items.iter_mut().find(|i| is(i, 8)).unwrap());
    let want_via = (was_via.0 + 1_000_000, was_via.1);
    let second_before = std::fs::read(&pcb).unwrap();
    assert_eq!(second_before, native_text.as_bytes(), "nothing changed between KiCad's save and the second own save");
    let second = save_over(&p, &from, &i.read, &store, &[]).unwrap();
    assert_eq!(second.saved.changed, ["small.kicad_pcb"]);
    assert_eq!(told(&second.saved), "");
    assert_eq!(second.files, [pcb.clone()]);
    assert!(second.backup.starts_with(&store) && second.backup.is_dir() && second.backup != first.backup, "the second save made its own backup: {:?}", second.backup);
    assert_eq!(std::fs::read(second.backup.join("small.kicad_pcb")).unwrap(), second_before, "the second backup holds the board as KiCad left it");
    let final_text = std::fs::read_to_string(&pcb).unwrap();
    only_object_changed(&native_text, &final_text, 8);
    assert_eq!(ground_fill(&final_text), fill_after, "the second own save kept KiCad's refill");

    let back = import_project(&from).unwrap().project;
    assert_eq!(track_points(&back, 6), want_track, "the first edit is still there after both saves");
    assert_eq!(via_at(&back, 8), want_via, "the second edit is in the saved board");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Without KiCad, an external edit of the board between two own saves: the external change and both
/// edits stay, and objects untouched between the own saves keep their exact raw text.
#[test]
fn alternating_edits_with_a_simulated_external_change_keep_all_changes_and_untouched_objects() {
    let dir = temp_dir("alternate-external");
    let from = small::project(&dir);
    let pcb = from.with_extension("kicad_pcb");
    let read = small::board();
    let store = dir.join("backups");

    let i = import_project(&from).unwrap();
    let mut p = i.project;
    let was_track = track_points(&p, 6);
    shift(p.boards[0].items.iter_mut().find(|i| is(i, 6)).unwrap());
    let want_track = ((was_track.0.0, was_track.0.1 + 1_000_000), (was_track.1.0, was_track.1.1 + 1_000_000));
    let first_before = std::fs::read(&pcb).unwrap();
    let first = save_over(&p, &from, &i.read, &store, &[]).unwrap();
    assert_eq!(first.saved.changed, ["small.kicad_pcb"]);
    assert_eq!(told(&first.saved), "");
    assert_eq!(first.files, [pcb.clone()]);
    assert!(first.backup.starts_with(&store) && first.backup.is_dir(), "the first save made a backup: {:?}", first.backup);
    assert_eq!(std::fs::read(first.backup.join("small.kicad_pcb")).unwrap(), first_before, "the first backup holds the board before the first save");
    let first_text = std::fs::read_to_string(&pcb).unwrap();
    only_object_changed(&read, &first_text, 6);

    // What KiCad does on a save: the ground pour is filled again, inside the same outline.
    let fill = ground_fill(&first_text);
    let refilled = fill.replace("(xy 101 101) (xy 108 101) (xy 108 108) (xy 101 108)", "(xy 101.5 101.5) (xy 107.5 101.5) (xy 107.5 107.5) (xy 101.5 107.5)");
    assert_ne!(refilled, fill, "the fixture's ground fill changed shape");
    let external_text = first_text.replacen(&fill, &refilled, 1);
    assert_ne!(external_text, first_text, "the external edit changed the board");
    std::fs::write(&pcb, &external_text).unwrap();

    let i = import_project(&from).unwrap();
    let mut p = i.project;
    assert_eq!(track_points(&p, 6), want_track, "the first edit stays after the external edit");
    let was_via = via_at(&p, 8);
    shift(p.boards[0].items.iter_mut().find(|i| is(i, 8)).unwrap());
    let want_via = (was_via.0 + 1_000_000, was_via.1);
    let second = save_over(&p, &from, &i.read, &store, &[]).unwrap();
    assert_eq!(second.saved.changed, ["small.kicad_pcb"]);
    assert_eq!(told(&second.saved), "");
    assert_eq!(second.files, [pcb.clone()]);
    assert!(second.backup.starts_with(&store) && second.backup.is_dir() && second.backup != first.backup, "the second save made its own backup: {:?}", second.backup);
    assert_eq!(std::fs::read(second.backup.join("small.kicad_pcb")).unwrap(), external_text.as_bytes(), "the second backup holds the board after the external edit");
    let final_text = std::fs::read_to_string(&pcb).unwrap();
    only_object_changed(&external_text, &final_text, 8);
    assert_eq!(ground_fill(&final_text), refilled, "the second own save kept the external fill");
    only_objects_changed(&first_text, &final_text, &[8, 9]);

    let back = import_project(&from).unwrap().project;
    assert_eq!(track_points(&back, 6), want_track, "the first edit is still there after both saves");
    assert_eq!(via_at(&back, 8), want_via, "the second edit is in the saved board");
    std::fs::remove_dir_all(&dir).unwrap();
}
