//! Edits of a board saved back into its KiCad file: only what was edited differs there, and the
//! file says what the design does.

mod common;
#[path = "common/case.rs"]
mod case;
#[path = "common/small.rs"]
mod small;

use case::Case;
use common::*;
use coppercraft_kicad::project::import_project;
use coppercraft_kicad::save::{Saved, save_into};
use coppercraft_kicad::sexpr::{Doc, Ref};
use coppercraft_model::geom::{Point, Polygon, pt};
use coppercraft_model::pcb::{Board, Component, Edge, Item, Kind, Layer, NetId, Pad, PadShape, RegionKind, RuleKind, TextFont};
use coppercraft_model::{Param, Project};
use small::uid;
use std::collections::{BTreeMap, BTreeSet};

/// The ids of the small board's objects.
const TEXT: u32 = 5;
const TRACK: u32 = 6;
const ARC: u32 = 7;
const VIA: u32 = 8;
const ZONE: u32 = 9;
const GROUP: u32 = 10;
const TOP: u32 = 100;
const BOTTOM: u32 = 200;

impl Case {
    /// Save, check the file against the design, and return its text.
    fn saved(&self) -> (Saved, String) {
        let to = self.dir.join("out");
        let s = save_into(&self.p, &self.from, &self.read, &to).unwrap();
        assert!(s.unwritten.is_empty(), "{:?}", s.unwritten);
        assert_eq!(s.changed, ["small.kicad_pcb"]);
        let text = std::fs::read_to_string(to.join("small.kicad_pcb")).unwrap();
        let again = import_project(&to.join("small.kicad_pro")).unwrap().project;
        let (file, here) = (view(&again.boards[0]), view(&self.p.boards[0]));
        assert!(file == here, "only in the file: {:#?}\nonly here: {:#?}", file.difference(&here).collect::<Vec<_>>(), here.difference(&file).collect::<Vec<_>>());
        if let Some(cli) = kicad_cli() {
            let o = run(&cli, &["pcb", "export", "gerbers", "-o", &format!("{}/", self.dir.join("plots").display()), to.join("small.kicad_pcb").to_str().unwrap()]);
            assert!(o.status.success(), "{}", out_text(&o));
        } else {
            coppercraft_skips::skip("save_edits: KiCad opens the saved board", "kicad-cli");
        }
        std::fs::remove_dir_all(&self.dir).unwrap();
        (s, text)
    }

    /// Save, and check that the objects `changed` are all that differs, with `added` new ones, and
    /// `gone` taken out.
    fn check(&self, changed: &[u32], added: usize, gone: &[u32]) -> String {
        let (_, text) = self.saved();
        let was = small::board();
        let (a, b) = (objects(&was), objects(&text));
        let ids = |v: &[u32]| v.iter().map(|n| uid(*n)).collect::<BTreeSet<_>>();
        let differ: BTreeSet<String> = a.iter().filter(|(k, v)| b.get(*k).is_some_and(|w| w != *v)).map(|(k, _)| k.clone()).collect();
        assert_eq!(differ, ids(changed));
        assert_eq!(a.keys().filter(|k| !b.contains_key(*k)).cloned().collect::<BTreeSet<_>>(), ids(gone));
        let new: Vec<&String> = b.keys().filter(|k| !a.contains_key(*k)).collect();
        assert_eq!(new.len(), added, "{new:?}");
        assert!(new.iter().all(|k| k.len() == 36), "a new object has no id: {new:?}");
        // The rest of the file is there to the byte.
        let mut cut: Vec<String> = differ.iter().cloned().collect();
        cut.extend(ids(gone));
        assert_eq!(bare(&was, &cut), bare(&text, &differ.into_iter().chain(new.into_iter().cloned()).collect::<Vec<_>>()));
        text
    }
}

fn id_of(n: Ref) -> String {
    n.value("uuid").map_or_else(|| n.raw().to_string(), |u| u.into_owned())
}

/// The text of each object on the board by its id, or by itself where it has none.
fn objects(text: &str) -> BTreeMap<String, String> {
    let doc = Doc::parse(text).unwrap();
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    for n in doc.root().lists() {
        *out.entry(id_of(n)).or_default() += n.raw();
    }
    out
}

/// The file without the objects `cut`.
fn bare(text: &str, cut: &[String]) -> String {
    let doc = Doc::parse(text).unwrap();
    let (mut out, mut at) = (String::new(), 0);
    for n in doc.root().lists().filter(|n| cut.contains(&id_of(*n))) {
        out += text[at..n.range().start].trim_end();
        at = n.range().end;
    }
    out + &text[at..]
}

/// The texts of the children of the object `n` that differ, by their ids or names.
fn within(was: &str, now: &str, n: u32) -> BTreeSet<String> {
    let of = |text: &str| {
        let doc = Doc::parse(text).unwrap();
        let object = doc.root().lists().find(|o| id_of(*o) == uid(n)).unwrap();
        object.lists().map(|c| (c.value("uuid").map_or_else(|| c.head().to_string(), |u| u.into_owned()), c.raw().to_string())).collect::<BTreeMap<_, _>>()
    };
    let (a, b) = (of(was), of(now));
    a.keys().chain(b.keys()).filter(|k| a.get(*k) != b.get(*k)).cloned().collect()
}

/// What a board says, without our numbers for things.
fn view(b: &Board) -> BTreeSet<String> {
    let item = |i: &Item| {
        let mut k = i.kind.clone();
        let mut net = i.net;
        match &mut k {
            Kind::Pad(p) => {
                net = p.net.take().or(net);
                // No paste is no paste, however far the opening is shrunk.
                p.expansion.paste = p.expansion.paste.map(|e| e.max(-p.size.x.min(p.size.y) / 2));
            }
            // A ring may start at any of its corners.
            Kind::Region { polygon, .. } => polygon.outline.sort_by_key(|p| (p.x, p.y)),
            Kind::Pour(p) => { net = p.net.take().or(net); (p.order, p.poured) = (0, 0) }
            // Each end is where it is, whichever is called the first.
            // Which way up a field is and where it starts hang on its words: the save itself checks them.
            Kind::Text(t) if t.text.starts_with('.') => (t.at, t.angle) = (pt(0, 0), t.angle.rem_euclid(180.0)),
            Kind::Track { a, b, .. } if (a.x, a.y) > (b.x, b.y) => std::mem::swap(a, b),
            _ => {}
        }
        format!("{k:.3?} on {:?}", net.and_then(|n| b.net_name(n)))
    };
    let edge = |e: &Edge| match e {
        Edge::Line { a, b } => format!("edge {:?}", BTreeSet::from([(a.x, a.y), (b.x, b.y)])),
        Edge::Arc { arc } => format!("edge arc {arc:.3?}"),
    };
    let part = |c: &Component| {
        let params: BTreeSet<_> = c.params.iter().filter(|p| !p.value.is_empty()).map(|p| (&p.name, &p.value)).collect();
        let items: Vec<String> = { let mut v: Vec<_> = c.footprint.items.iter().map(item).collect(); v.sort(); v };
        format!("part {} {:.3?} {:?} {} {params:?} {items:?}", c.designator, c.placement, c.locked, c.footprint.name)
    };
    let all = b.items.iter().map(|i| item(i)).chain(b.components.iter().map(|c| part(c)));
    all.chain(b.outline.iter().chain(b.cutouts.iter().flatten()).map(edge)).collect()
}

fn net(b: &Board, name: &str) -> Option<NetId> {
    b.nets.iter().position(|n| n.name.ends_with(name)).map(|i| NetId(i as u32))
}

#[test]
fn moved_parts() {
    let mut c = Case::new();
    c.part(TOP).placement.at = c.part(TOP).placement.at + pt(1_000_000, -500_000);
    let text = c.check(&[TOP], 0, &[]);
    assert_eq!(within(&small::board(), &text, TOP), BTreeSet::from(["at".to_string()]));
    assert!(text.contains("(at 111 105.5)"));
}

/// Every turn and side, with the fields and pads of the part where KiCad has them.
#[test]
fn turned_and_flipped_parts() {
    for n in [TOP, BOTTOM] {
        for angle in [0.0, 45.0, 90.0, 180.0, 270.0] {
            for flip in [false, true] {
                let mut c = Case::new();
                let p = c.part(n);
                if p.placement.rotation == angle && !flip {
                    continue;
                }
                p.placement.rotation = angle;
                p.placement.mirror ^= flip;
                p.placement.at.x += 250_000;
                c.check(&[n], 0, &[]);
            }
        }
    }
}

/// KiCad turns a part's text about its point to keep it readable, so one that starts or ends there
/// has to change sides for the letters to stay where they are here.
#[test]
fn texts_of_turned_parts_that_are_not_centred() {
    for (just, lock) in ["left", "right", "left bottom", "right top"].into_iter().flat_map(|j| [(j, ""), (j, "(unlocked yes)")]) {
        for n in [TOP, BOTTOM] {
            for (angle, flip) in [0.0, 90.0, 180.0, 270.0].into_iter().flat_map(|a| [(a, false), (a, true)]) {
                let font = "(thickness 0.15)\n\t\t\t\t)\n";
                let text = small::board().replace("\n\t\t\t\t(justify mirror)", "\n\t\t\t\t(justify XX mirror)");
                let text = text.replace(&format!("\t{font}\t\t\t)"), &format!("\t{font}\t\t\t\t(justify {just})\n\t\t\t)")).replace("XX", just);
                // Of the texts only: KiCad opens no file with a line that is unlocked.
                let text: String = text.split_inclusive("\n\t\t)").map(|n| if n.contains("(effects") { n.replace("(layer \"F.SilkS\")\n\t\t\t(uuid", &format!("(layer \"F.SilkS\"){lock}\n\t\t\t(uuid")) } else { n.into() }).collect();
                assert_eq!(text.matches(&format!("(justify {just}")).count(), 8 + usize::from(just.starts_with("left")));
                let mut c = Case::of(&text);
                let p = c.part(n);
                p.placement.rotation = angle;
                p.placement.mirror ^= flip;
                p.placement.at.x += 250_000;
                c.saved();
            }
        }
    }
}

#[test]
fn changed_parts() {
    let check = |edit: &dyn Fn(&mut Case), within_it: &[String]| {
        let mut c = Case::new();
        edit(&mut c);
        let text = c.check(&[TOP], 0, &[]);
        assert_eq!(within(&small::board(), &text, TOP), within_it.iter().cloned().collect());
        text
    };
    check(&|c| c.part(TOP).designator = "R7".into(), &[uid(101)]);
    check(&|c| c.part(TOP).params.iter_mut().find(|p| p.name == "Value").unwrap().value = "4k7 \"x\"".into(), &[uid(102)]);
    check(&|c| c.part(TOP).locked = true, &["locked".into()]);
    check(&|c| c.inner(107).kind = resized(&c.inner(107).kind), &[uid(107)]);
    check(&|c| c.inner(107).kind = moved(&c.inner(107).kind, pt(0, 100_000)), &[uid(107)]);
    check(&|c| c.inner(105).kind = moved(&c.inner(105).kind, pt(0, 100_000)), &[uid(105)]);
    check(&|c| if let Kind::Track { width, .. } = &mut c.inner(105).kind { *width = 200_000 }, &[uid(105)]);
    check(&|c| if let Kind::Pad(p) = &mut c.inner(107).kind { (p.shape, p.name) = (PadShape::Rect, "A".into()) }, &[uid(107)]);
    check(&|c| c.part(TOP).footprint.items.retain(|i| i.origin.as_ref().is_none_or(|o| o.stream != uid(105))), &[uid(105)]);
    // A pad put on another net, with the name KiCad has for it.
    let text = check(&|c| { let gnd = net(c.board(), "GND"); let it = c.inner(108); it.net = gnd; if let Kind::Pad(p) = &mut it.kind { p.net = gnd } }, &[uid(108)]);
    assert_eq!(text.matches("(net \"GND\")").count(), small::board().matches("(net \"GND\")").count() + 1);
}

#[test]
fn a_new_field_and_line_of_a_part() {
    let mut c = Case::new();
    c.part(TOP).params.push(Param { name: "Maker".into(), value: "Someone".into() });
    let text = c.check(&[TOP], 0, &[]);
    assert_eq!(within(&small::board(), &text, TOP).len(), 1);
    assert!(text.contains("(property \"Maker\" \"Someone\""));

    let mut c = Case::new();
    let (id, mut new) = (c.p.new_id(), c.inner(105).clone());
    (new.id, new.origin, new.kind) = (id, None, moved(&new.kind, pt(0, 300_000)));
    c.part(TOP).footprint.items.push(new);
    let text = c.check(&[TOP], 0, &[]);
    assert_eq!(within(&small::board(), &text, TOP).len(), 1);
}

#[test]
fn deleted_and_added_parts() {
    let mut c = Case::new();
    c.board().components.retain(|c| c.designator != "R1");
    c.check(&[], 0, &[TOP]);

    for n in [TOP, BOTTOM] {
        let mut c = Case::new();
        let mut new = c.part(n).clone();
        (new.id, new.origin, new.designator) = (c.p.new_id(), None, "R3".into());
        new.placement.at.x += 5_000_000;
        new.footprint.items.iter_mut().for_each(|i| (i.id, i.origin) = (c.p.new_id(), None));
        c.board().components.push(new.into());
        let text = c.check(&[], 1, &[]);
        // Nothing in the new one has the id of something else.
        let doc = Doc::parse(&*text).unwrap();
        let ids: Vec<String> = doc.root().find_all("footprint").flat_map(|f| f.lists().filter_map(|c| c.value("uuid")).map(|u| u.into_owned()).chain([id_of(f)]).collect::<Vec<_>>()).collect();
        assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), ids.len());
    }
}

fn resized(k: &Kind) -> Kind {
    let mut k = k.clone();
    if let Kind::Pad(p) = &mut k {
        p.size = p.size + pt(100_000, 50_000);
    }
    k
}

fn moved(k: &Kind, d: Point) -> Kind {
    let mut k = k.clone();
    let ring = |r: &mut Vec<Point>| r.iter_mut().for_each(|p| *p = *p + d);
    match &mut k {
        Kind::Track { a, b, .. } | Kind::Fill { a, b, .. } => (*a, *b) = (*a + d, *b + d),
        Kind::Arc { arc, .. } => arc.centre = arc.centre + d,
        Kind::Via(v) => v.at = v.at + d,
        Kind::Pad(p) => p.at = p.at + d,
        Kind::Region { polygon, .. } => ring(&mut polygon.outline),
        Kind::Text(t) => t.at = t.at + d,
        Kind::Pour(p) => {
            ring(&mut p.outline);
            p.fill = p.fill.iter().cloned().map(|mut f| { ring(&mut f.outline); f }).collect::<Vec<_>>().into();
        }
        Kind::Dimension(x) => x.shift(d),
    }
    k
}

/// Tracks, arcs, vias, pours and texts: moved, added and deleted.
#[test]
fn objects_moved_added_and_deleted() {
    for n in [TEXT, TRACK, ARC, VIA, ZONE] {
        let mut c = Case::new();
        c.item(n).kind = moved(&c.item(n).kind, pt(300_000, -200_000));
        c.check(&[n], 0, &[]);

        let mut c = Case::new();
        let mut new = c.item(n).clone();
        (new.id, new.origin, new.kind) = (c.p.new_id(), None, moved(&new.kind, pt(8_000_000, -5_000_000)));
        c.board().items.push(new.into());
        c.check(&[], 1, &[]);

        let mut c = Case::new();
        let id = c.item(n).id;
        c.board().items.retain(|i| i.id != id);
        // KiCad's group holds the track and the arc.
        let grouped = [TRACK, ARC].contains(&n);
        if grouped {
            c.board().unions.clear();
        }
        c.check(if grouped { &[GROUP] } else { &[] }, 0, &[n]);
    }
}

#[test]
fn objects_changed() {
    let check = |n: u32, edit: &dyn Fn(&mut Kind)| {
        let mut c = Case::new();
        edit(&mut c.item(n).kind);
        c.check(&[n], 0, &[])
    };
    check(TRACK, &|k| if let Kind::Track { width, .. } = k { *width = 300_000 });
    check(TRACK, &|k| if let Kind::Track { b, .. } = k { *b = *b + pt(200_000, 100_000) });
    check(TRACK, &|k| if let Kind::Track { layer, .. } = k { *layer = Layer::Copper(1) });
    check(ARC, &|k| if let Kind::Arc { width, .. } = k { *width = 300_000 });
    check(ARC, &|k| if let Kind::Arc { layer, .. } = k { *layer = Layer::Copper(1) });
    check(VIA, &|k| if let Kind::Via(v) = k { (v.diameter, v.hole) = (800_000, 400_000) });
    check(VIA, &|k| if let Kind::Via(v) = k { v.mask.open.top = !v.mask.open.top });
    check(TEXT, &|k| if let Kind::Text(t) = k { t.text = "Rev \"2\"\\nnew".into() });
    check(TEXT, &|k| if let Kind::Text(t) = k { (t.height, t.stroke, t.angle) = (2_000_000, 200_000, 90.0) });
    check(TEXT, &|k| if let Kind::Text(t) = k { (t.layer, t.mirror) = (Layer::BottomOverlay, true) });
    check(TEXT, &|k| if let Kind::Text(t) = k { t.font = TextFont::TrueType { family: "Some Sans".into(), bold: true, italic: false } });
    check(ZONE, &|k| if let Kind::Pour(p) = k { p.name = "earth".into() });
    check(ZONE, &|k| if let Kind::Pour(p) = k { (p.settings.clearance, p.settings.min_width) = (Some(300_000), Some(30_000)) });
    check(ZONE, &|k| if let Kind::Pour(p) = k { (p.remove_islands, p.settings.min_island) = (false, Some(5_000_000_000_000)) });
    check(ZONE, &|k| if let Kind::Pour(p) = k { p.outline[1].x += 1_000_000 });
    check(ZONE, &|k| if let Kind::Pour(p) = k { p.fill = vec![].into() });
}

#[test]
fn objects_on_another_net() {
    for (n, name) in [(TRACK, "GND"), (ARC, "GND"), (VIA, "GND"), (ZONE, "A")] {
        let mut c = Case::new();
        let to = net(c.board(), name);
        let it = c.item(n);
        it.net = to;
        if let Kind::Pour(p) = &mut it.kind {
            p.net = to;
        }
        c.check(&[n], 0, &[]);
    }
}

/// Teardrops have no ids in a KiCad file.
#[test]
fn teardrops() {
    let drops = |b: &Board| b.items.iter().filter(|i| matches!(i.kind, Kind::Region { kind: RegionKind::Teardrop, .. })).map(|i| i.id).collect::<Vec<_>>();
    let mut c = Case::new();
    let gone = drops(c.board())[0];
    c.board().items.retain(|i| i.id != gone);
    let (_, text) = c.saved();
    assert_eq!(text.matches("(teardrop").count(), 1);
    assert!(small::board().starts_with(&text[..text.find("(teardrop").unwrap() - 200]));

    let mut c = Case::new();
    let id = drops(c.board())[0];
    let mut new = (**c.board().items.iter().find(|i| i.id == id).unwrap()).clone();
    (new.id, new.kind) = (c.p.new_id(), moved(&new.kind, pt(3_000_000, 0)));
    c.board().items.push(new.into());
    let text = c.check(&[], 1, &[]);
    assert_eq!(text.matches("(teardrop").count(), 3);
}

/// Two that meet have a corner in common.
#[test]
fn teardrops_that_share_a_corner() {
    for k in 0..2 {
        let mut c = Case::with("(xy 115.7 107)", "(xy 112 105)");
        let b = c.board();
        let drops: Vec<_> = b.items.iter().filter(|i| matches!(i.kind, Kind::Region { kind: RegionKind::Teardrop, .. })).map(|i| i.id).collect();
        assert_eq!(drops.len(), 2);
        b.items.retain(|i| i.id != drops[k]);
        c.saved();
    }
}

/// A pad with no paste stays one when it grows.
#[test]
fn a_pad_with_no_paste_that_grows() {
    let mut c = Case::with(" \"F.Paste\")\n\t\t\t(roundrect", ")\n\t\t\t(roundrect");
    let new = resized(&c.inner(107).kind);
    c.inner(107).kind = new;
    let (_, text) = c.saved();
    assert_eq!(text.matches("\"F.Paste\"").count(), small::board().matches("\"F.Paste\"").count() - 1);
}

/// KiCad may have a bare hole on the mask alone, which would leave out the copper it is given here.
#[test]
fn a_bare_hole_that_gets_copper() {
    let pad = "(pad \"\" np_thru_hole circle (at 0 3) (size 1 1) (drill 1) (layers \"*.Mask\") (uuid \"00000000-0000-4000-8000-000000000190\"))\n\t\t(pad \"1\" smd";
    for (grown, layers) in [(100_000, "\"*.Cu\" \"*.Mask\""), (0, "\"*.Mask\"")] {
        let mut c = Case::with("(pad \"1\" smd", pad);
        let hole = c.inner(190);
        hole.kind = match hole.kind.clone() {
            Kind::Pad(p) => Kind::Pad(Pad { size: pt(p.size.x + grown, p.size.y + grown), at: p.at + pt(100_000, 0), ..p }),
            k => k,
        };
        let (_, text) = c.saved();
        assert!(text.lines().any(|l| l.contains("np_thru_hole") && l.contains(&format!("(layers {layers})"))), "{text}");
    }
}

/// The drawn copper of a pad through the board is on every layer: more than one object for one here.
#[test]
fn a_copied_part_with_copper_on_every_layer() {
    let custom = "(pad \"1\" thru_hole custom\n\t\t\t(at -0.9125 0)\n\t\t\t(size 1 1)\n\t\t\t(drill 0.5)\n\t\t\t(layers \"*.Cu\" \"*.Mask\")\n\t\t\t(options (clearance outline) (anchor circle))\n\t\t\t(primitives (gr_poly (pts (xy -0.6 -0.6) (xy 0.6 -0.6) (xy 0 0.9)) (width 0) (fill yes)))";
    let mut c = Case::with("(pad \"1\" smd roundrect\n\t\t\t(at -0.9125 0 0)\n\t\t\t(size 1 1.45)\n\t\t\t(layers \"F.Cu\" \"F.Mask\" \"F.Paste\")\n\t\t\t(roundrect_rratio 0.25)", custom);
    let mut new = c.part(TOP).clone();
    (new.id, new.origin, new.designator) = (c.p.new_id(), None, "R3".into());
    new.placement.at.y -= 10_000_000;
    new.footprint.items.iter_mut().for_each(|i| (i.id, i.origin) = (c.p.new_id(), None));
    c.board().components.push(new.into());
    let s = save_into(&c.p, &c.from, &c.read, &c.dir.join("out")).unwrap();
    std::fs::remove_dir_all(&c.dir).unwrap();
    // Its drawn copper has no net in KiCad, and that is all.
    assert!(s.unwritten.iter().all(|u| u.what.contains("no net")), "{:?}", s.unwritten);
}

/// A pad of a shape of its own is several things here and one in KiCad, with its shape in its own frame.
#[test]
fn a_pad_with_a_drawn_shape_is_moved_once() {
    let custom = "(pad \"1\" smd custom\n\t\t\t(at -0.9125 0)\n\t\t\t(size 1 0.8)\n\t\t\t(layers \"F.Cu\" \"F.Mask\")\n\t\t\t(options (clearance outline) (anchor rect))\n\t\t\t(primitives (gr_poly (pts (xy -0.6 -0.6) (xy 0.6 -0.6) (xy 0 0.9)) (width 0) (fill yes)))";
    let case = || Case::with("(pad \"1\" smd roundrect\n\t\t\t(at -0.9125 0 0)\n\t\t\t(size 1 1.45)\n\t\t\t(layers \"F.Cu\" \"F.Mask\" \"F.Paste\")\n\t\t\t(roundrect_rratio 0.25)", custom);
    let shape = "(xy -0.6 -0.6) (xy 0.6 -0.6) (xy 0 0.9)";

    // All of it moved: the place of the pad, and not its shape as well.
    let mut c = case();
    let d = pt(100_000, 50_000);
    let mut moved = 0;
    for i in &mut c.part(TOP).footprint.items {
        match &mut i.kind {
            Kind::Pad(p) if p.name == "1" => p.at = p.at + d,
            Kind::Region { polygon, .. } => polygon.outline.iter_mut().for_each(|p| *p = *p + d),
            _ => continue,
        }
        moved += 1;
    }
    assert!(moved > 1);
    let (_, text) = c.saved();
    assert!(text.contains("(at -0.8125 -0.05)") && text.contains(shape), "{text}");

    // The pad without its shape: the file cannot say it, and the shape stays where it is here.
    for (d, turn) in [(d, 0.0), (pt(0, 0), 90.0)] {
        let mut c = case();
        for i in &mut c.part(TOP).footprint.items {
            if let Kind::Pad(p) = &mut i.kind && p.name == "1" {
                (p.at, p.angle) = (p.at + d, p.angle + turn);
                p.name = "7".into();
            }
        }
        let s = save_into(&c.p, &c.from, &c.read, &c.dir.join("out")).unwrap();
        let text = std::fs::read_to_string(c.dir.join("out/small.kicad_pcb")).unwrap();
        std::fs::remove_dir_all(&c.dir).unwrap();
        assert!(text.contains("(pad \"7\" smd custom") && text.contains("(at -0.9125 0)") && text.contains(shape), "{text}");
        assert_eq!(s.unwritten.len(), 1, "{d:?} {turn}: {:?}", s.unwritten);
        assert!(s.unwritten[0].object.contains("pad"), "{:?}", s.unwritten);
    }
}

/// KiCad works out the opening for the paste from the pad: it does not hold the pad where it was.
#[test]
fn a_pad_with_an_opening_of_its_own_is_moved() {
    let ratio = "(pad \"1\" smd roundrect\n\t\t\t(at -0.9125 0 0)\n\t\t\t(size 1 1.45)\n\t\t\t(solder_paste_margin -0.05)\n\t\t\t(solder_paste_margin_ratio -0.1)";
    let mut c = Case::with("(pad \"1\" smd roundrect\n\t\t\t(at -0.9125 0 0)\n\t\t\t(size 1 1.45)", ratio);
    assert!(c.part(TOP).footprint.items.iter().any(|i| matches!(i.kind, Kind::Region { .. })));
    for i in &mut c.part(TOP).footprint.items {
        if let Kind::Pad(p) = &mut i.kind && p.name == "1" {
            p.at = p.at + pt(100_000, 50_000);
        }
    }
    let s = save_into(&c.p, &c.from, &c.read, &c.dir.join("out")).unwrap();
    let text = std::fs::read_to_string(c.dir.join("out/small.kicad_pcb")).unwrap();
    std::fs::remove_dir_all(&c.dir).unwrap();
    assert!(text.contains("(at -0.8125 -0.05"), "{text}");
    assert!(s.unwritten.len() == 1 && s.unwritten[0].object.contains("region"), "{:?}", s.unwritten);
}

/// KiCad works out a stroke the file does not give from the size of the text.
#[test]
fn a_larger_text_without_a_stroke_in_the_file_keeps_it() {
    let mut c = Case::with("\n\t\t\t\t(thickness 0.15)\n\t\t\t)\n\t\t\t(justify left bottom)", "\n\t\t\t)\n\t\t\t(justify left bottom)");
    let Kind::Text(t) = &mut c.item(TEXT).kind else { panic!() };
    t.height += 200_000;
    let (_, text) = c.saved();
    assert_eq!(text.matches("(size 1.2 1.2)").count(), 1, "{text}");
    assert_eq!(text.matches("(thickness 0.15)").count(), small::board().matches("(thickness 0.15)").count(), "{text}");
}

/// The letters of an outline font are copper where they are on the board, not where the part is.
#[test]
fn letters_of_a_moved_part() {
    let letters = format!("(fp_text user \"O\" (at 0 3 0) (layer \"F.Cu\") (uuid \"{}\") (effects (font (face \"No Such Font\") (size 1 1) (thickness 0.15))) (render_cache \"O\" 0 (polygon (pts (xy 109.6 107.5) (xy 110.4 107.5) (xy 110.4 108.6) (xy 109.6 108.5)))))\n\t\t(pad \"1\" smd", uid(190));
    for (angle, flip) in [(0.0, false), (90.0, false), (180.0, false), (0.0, true), (90.0, true)] {
        let mut c = Case::with("(pad \"1\" smd", &letters);
        assert!(matches!(c.inner(190).kind, Kind::Region { .. }));
        let p = c.part(TOP);
        p.placement.at.x += 5_000_000;
        p.placement.rotation = angle;
        p.placement.mirror ^= flip;
        c.saved();
    }
}

#[test]
fn the_outline() {
    // A corner moved: the two lines that meet there.
    let mut c = Case::new();
    let (was, now) = (pt(130_000_000, -100_000_000), pt(135_000_000, -98_000_000));
    for e in c.board().outline.iter_mut() {
        if let Edge::Line { a, b } = e {
            [a, b].into_iter().filter(|p| **p == was).for_each(|p| *p = now);
        }
    }
    c.check(&[1, 2], 0, &[]);

    // A hole in the board.
    let mut c = Case::new();
    let ring = [pt(104, -112), pt(106, -112), pt(106, -114)].map(|p| pt(p.x * 1_000_000, p.y * 1_000_000));
    c.board().cutouts.push((0..3).map(|i| Edge::Line { a: ring[i], b: ring[(i + 1) % 3] }).collect());
    c.check(&[], 3, &[]);

    // An opening with a side that is all but straight: its centre is far away, and not the same to
    // the nanometre when it is worked out again.
    let on = |kind: &str, mid: &str, n: u32| format!("({kind} (start 104 112) {mid} (end 106.000001 112.000002) (stroke (width 0.05) (type default)) (layer \"Edge.Cuts\") (uuid \"{}\"))\n\t", uid(n));
    let mut c = Case::with("(gr_line", &format!("{}{}(gr_line", on("gr_arc", "(mid 105.000003 111.990001)", 191), on("gr_line", "", 192)));
    for e in c.board().cutouts.iter_mut().flatten() {
        match e {
            Edge::Line { a, b } => [a, b].into_iter().for_each(|p| *p = *p + pt(500_000, 250_000)),
            Edge::Arc { arc } => arc.centre = arc.centre + pt(500_000, 250_000),
        }
    }
    let (_, text) = c.saved();
    assert!(text.contains("(start 104.5 111.75)") && !text.contains("(start 104 112)"), "{text}");
}

/// What the KiCad file cannot hold is told of, and never dropped without a word.
#[test]
fn what_is_not_written_is_told() {
    let told = |edit: &dyn Fn(&mut Project)| {
        let mut c = Case::new();
        edit(&mut c.p);
        let s = save_into(&c.p, &c.from, &c.read, &c.dir.join("out")).unwrap();
        std::fs::remove_dir_all(&c.dir).unwrap();
        s.unwritten.into_iter().map(|u| format!("{}: {}", u.object, u.what)).collect::<Vec<_>>().join("; ")
    };
    assert!(told(&|p| p.sheets[0].name += " changed").contains("sheet"));
    assert!(told(&|p| drop(p.sheets.pop())).contains("sheet"));
    assert!(told(&|p| p.boards.clear()).contains("board"));
    assert!(told(&|p| { let b = p.boards[0].clone(); p.boards.push(b) }).contains("board"));
    // The rules that KiCad always has.
    assert!(told(&|p| p.boards[0].rules.retain(|r| r.kind() != RuleKind::ShortCircuit)).contains("rule ShortCircuit"));
    // Copper with a hole in it, which is drawn as one ring, is all there.
    let hole = |p: &mut Project| {
        let ring = |a: i64, b: i64| vec![pt(a, a), pt(b, a), pt(b, b), pt(a, b)];
        let polygon = Polygon { outline: ring(0, 5_000_000), holes: vec![ring(1_000_000, 2_000_000)] };
        let new = Item { id: p.new_id(), origin: None, net: None, kind: Kind::Region { layer: Layer::Copper(0), polygon, kind: RegionKind::Copper } };
        p.boards[0].items.push(new.into());
    };
    assert_eq!(told(&hole), "");
    // A zone that joins a part of its net now, which it did not: nobody changed its settings.
    let over = |p: &mut Project| p.boards[0].components.iter_mut().find(|c| c.designator == "R2").unwrap().placement.at = pt(104_000_000, -104_000_000);
    assert_eq!(told(&over), "");
}

/// A polygon with no settings of its own has those of the rules in KiCad's file.
#[test]
fn a_polygon_that_follows_the_rules() {
    let told = |edit: &dyn Fn(&mut coppercraft_model::pcb::Pour)| {
        let mut c = Case::new();
        let (id, mut new) = (c.p.new_id(), c.item(ZONE).clone());
        (new.id, new.origin) = (id, None);
        let Kind::Pour(p) = &mut new.kind else { panic!() };
        (p.settings, p.name) = (Default::default(), "ours".into());
        p.outline.iter_mut().for_each(|q| *q = *q + pt(0, -40_000_000));
        (p.fill, p.poured) = (vec![].into(), 0);
        edit(p);
        c.board().items.push(new.into());
        let s = save_into(&c.p, &c.from, &c.read, &c.dir.join("out")).unwrap();
        std::fs::remove_dir_all(&c.dir).unwrap();
        s.unwritten.into_iter().map(|u| format!("{}: {}", u.object, u.what)).collect::<Vec<_>>().join("; ")
    };
    assert_eq!(told(&|_| {}), "");
    assert_eq!(told(&|p| p.settings.clearance = Some(700_000)), "");
    // KiCad has the gap to the edge for the whole board only.
    assert!(told(&|p| p.settings.edge_clearance = Some(700_000)).contains("another settings"));
}

/// A net of ours that KiCad has not, and one that only the name has changed of.
#[test]
fn nets_stay_what_they_are() {
    let mut c = Case::new();
    let b = c.board();
    let mut new = b.nets[0].clone();
    new.name = "NEW".into();
    b.nets.push(new);
    let n = NetId(b.nets.len() as u32 - 1);
    c.item(TRACK).net = Some(n);
    let text = c.check(&[TRACK], 0, &[]);
    assert!(text.contains("(net \"NEW\")"));
}

/// A part's text that KiCad turns to read has its point where its words put it here: new words,
/// also the first ones of an empty value, are not taken for a text that was moved.
#[test]
fn new_words_in_a_turned_part_text_are_written() {
    for (was, justify) in [("", ""), ("", "(justify left)"), ("1k", "(justify left)")] {
        let dir = std::env::temp_dir().join(format!("coppercraft-kicad-turned-{}-{}{}", std::process::id(), was.len(), justify.len()));
        let _ = std::fs::remove_dir_all(&dir);
        let from = dir.join("from");
        std::fs::create_dir_all(&from).unwrap();
        let text = |name: &str, value: &str, y: i32| format!("(property \"{name}\" \"{value}\" (at 0 {y} 180) (layer \"F.SilkS\") (uuid \"{name}\") (effects (font (size 1 1) (thickness 0.15)) {justify}))");
        let board = format!("(kicad_pcb (version 20260206) (generator \"pcbnew\") (general (thickness 1.6)) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (5 \"F.SilkS\" user) (25 \"Edge.Cuts\" user)) (footprint \"L:P\" (layer \"F.Cu\") (uuid \"f\") (at 10 10) {} {} (pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\") (uuid \"p\"))))", text("Reference", "R1", -2), text("Value", was, 2));
        std::fs::write(from.join("b.kicad_pcb"), board).unwrap();
        std::fs::write(from.join("b.kicad_pro"), "{}").unwrap();
        let mut i = import_project(&from.join("b.kicad_pro")).unwrap();
        for c in &mut i.project.boards[0].components {
            c.params.iter_mut().filter(|p| p.name == "Value").for_each(|p| p.value += "v");
        }
        let saved = save_into(&i.project, &from.join("b.kicad_pro"), &i.read, &dir.join("out")).unwrap();
        assert!(saved.unwritten.is_empty(), "{was:?} {justify}: {:?}", saved.unwritten);
        std::fs::remove_dir_all(dir).ok();
    }
}
