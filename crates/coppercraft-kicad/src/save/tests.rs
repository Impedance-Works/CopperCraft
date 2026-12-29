//! The check after a save finds what the writer did to things that nobody edited.

#[path = "../../tests/common/ruled.rs"]
mod ruled;
#[path = "../../tests/common/small.rs"]
mod small;

use super::{DAMAGE, Hurt, save_into};
use crate::project::import_project;
use crate::sexpr::{Doc, Ref};
use coppercraft_model::geom::pt;
use coppercraft_model::Project;
use coppercraft_model::dimension::{DimKind, Dimension};
use coppercraft_model::geom::Arc;
use coppercraft_model::pcb::{Item, Kind, Layer};
use small::uid;
use coppercraft_model::pcb::StackKind;
use std::ops::Range;
use std::path::Path;

const TEXT: u32 = 5;
const TRACK: u32 = 6;
const VIA: u32 = 8;
const ZONE: u32 = 9;
const GROUP: u32 = 10;
const R1: u32 = 100;
const R2: u32 = 200;
const PAD: u32 = 107;
const OTHER_PAD: u32 = 108;
const BOX: u32 = 150;

/// The small board, with a zone that has a side to it, and R1 with a chamfered pad, a text box and a 3D model.
fn rich() -> String {
    let text_box = format!("\t\t(fp_text_box \"box\"\n\t\t\t(start -2 2)\n\t\t\t(end 2 4)\n\t\t\t(margins 0.1 0.1 0.1 0.1)\n\t\t\t(layer \"F.SilkS\")\n\t\t\t(uuid \"{}\")\n\t\t\t(effects\n\t\t\t\t(font\n\t\t\t\t\t(size 0.6 0.6)\n\t\t\t\t\t(thickness 0.1)\n\t\t\t\t)\n\t\t\t\t(justify left top)\n\t\t\t)\n\t\t\t(border yes)\n\t\t\t(stroke\n\t\t\t\t(width 0.1)\n\t\t\t\t(type solid)\n\t\t\t)\n\t\t)\n", uid(BOX));
    let model = "\t\t(model \"${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0805_2012Metric.step\"\n\t\t\t(offset (xyz 0 0 0))\n\t\t\t(scale (xyz 1 1 1))\n\t\t\t(rotate (xyz 0 0 0))\n\t\t)\n";
    small::board()
        .replacen("(roundrect_rratio 0.25)", "(roundrect_rratio 0)\n\t\t\t(chamfer_ratio 0.3)\n\t\t\t(chamfer top_left)", 1)
        .replacen("\t\t(embedded_fonts no)\n\t)\n", &format!("{text_box}\t\t(embedded_fonts no)\n{model}\t)\n"), 1)
        .replace("(xy 101 101) (xy 108 101) (xy 108 108) (xy 101 108)", ELL)
}

const ELL: &str = "(xy 101 101) (xy 108 101) (xy 108 104) (xy 104 104) (xy 104 108) (xy 101 108)";
/// The same area in the same box.
const OTHER_ELL: &str = "(xy 101 101) (xy 108 101) (xy 108 108) (xy 105 108) (xy 105 104) (xy 101 104)";

/// Where the object `n` is in the text, of the board or of a part.
fn node(text: &str, n: u32) -> Range<usize> {
    let doc = Doc::parse(text).unwrap();
    let is = |l: &Ref| l.value("uuid").is_some_and(|u| *u == *uid(n));
    let inner = || doc.root().lists().filter(|l| l.head() == "footprint").find_map(|f| f.lists().find(is));
    doc.root().lists().find(is).or_else(inner).unwrap().range()
}

fn within(at: impl Fn(&str) -> Range<usize> + 'static, a: &'static str, b: &'static str) -> Hurt {
    Box::new(move |t| {
        let r = at(t);
        assert!(t[r.clone()].contains(a), "{a}: {}", &t[r]);
        format!("{}{}{}", &t[..r.start], t[r.clone()].replace(a, b), &t[r.end..])
    })
}

/// In object `n`, `b` for `a`.
fn swap(n: u32, a: &'static str, b: &'static str) -> Hurt {
    within(move |t| node(t, n), a, b)
}

fn all(a: &'static str, b: &'static str) -> Hurt {
    Box::new(move |t| { assert!(t.contains(a), "{a}"); t.replacen(a, b, 1) })
}

fn cut(at: impl Fn(&str) -> Range<usize> + 'static) -> Hurt {
    Box::new(move |t| { let r = at(t); format!("{}{}", &t[..r.start], &t[r.end..]) })
}

fn gone(n: u32) -> Hurt {
    cut(move |t| node(t, n))
}

/// From `a` to the end of `b` after it.
fn span(a: &'static str, b: &'static str) -> impl Fn(&str) -> Range<usize> {
    move |t| { let x = t.find(a).unwrap(); x..x + t[x..].find(b).unwrap() + b.len() }
}

/// The drawn copper of the zone.
fn fill(t: &str) -> Range<usize> {
    let r = node(t, ZONE);
    r.start + t[r.clone()].find("(filled_polygon").unwrap()..r.end - 1
}

fn board_damage() -> Vec<(&'static str, Hurt)> {
    vec![
        ("track gone", gone(TRACK)),
        ("track twice", Box::new(|t| { let r = node(t, TRACK); format!("{}{}{}", &t[..r.end], t[r.clone()].replace(&uid(TRACK), &uid(900)), &t[r.end..]) })),
        ("track width", swap(TRACK, "(width 0.25)", "(width 0.2)")),
        ("track layer", swap(TRACK, "F.Cu", "B.Cu")),
        ("track net", swap(TRACK, "\"/A\"", "\"GND\"")),
        ("track without a net", swap(TRACK, "(net \"/A\")", "")),
        ("via moved", swap(VIA, "(at 116 107)", "(at 116 107.1)")),
        ("via drill", swap(VIA, "(drill 0.3)", "(drill 0.2)")),
        ("via tenting", swap(VIA, "(size 0.6)", "(size 0.6) (tenting (front no) (back no))")),
        ("zone gone", gone(ZONE)),
        ("zone net", swap(ZONE, "GND", "/A")),
        ("zone clearance", swap(ZONE, "(clearance 0.2)", "(clearance 0.1)")),
        ("zone layer", swap(ZONE, "B.Cu", "F.Cu")),
        ("zone fill gone", cut(fill)),
        ("zone mirrored in its box", swap(ZONE, ELL, OTHER_ELL)),
        ("zone fill mirrored in its box", within(fill, ELL, OTHER_ELL)),
        ("zone thermal gap", swap(ZONE, "(thermal_gap 0.5)", "(thermal_gap 0.2)")),
        ("zone solid on pads", swap(ZONE, "(connect_pads", "(connect_pads yes")),
        ("zone name", swap(ZONE, "\"ground\"", "\"x\"")),
        ("teardrop gone", cut(span("\t(zone\n\t\t(net \"/A\")", "\n\t)\n"))),
        ("text on another layer", swap(TEXT, "F.SilkS", "F.Fab")),
        ("board edge moved", swap(2, "(end 130 120)", "(end 130 121)")),
        ("board edge gone", gone(2)),
        ("board thickness", all("(thickness 1.6)", "(thickness 0.8)")),
        ("mask expansion", all("(pad_to_mask_clearance 0)", "(pad_to_mask_clearance 0.2)")),
        ("layer type", all("(0 \"F.Cu\" signal)", "(0 \"F.Cu\" power)")),
        ("group member gone", Box::new(|t| t.replace(&format!("(members \"{}\" ", uid(TRACK)), "(members "))),
        ("group gone", gone(GROUP)),
        ("circle filled", all("(fill no)", "(fill yes)")),
    ]
}

fn part_damage() -> Vec<(&'static str, Hurt)> {
    vec![
        ("pad on the other side", swap(OTHER_PAD, "\"F.Cu\"", "\"B.Cu\"")),
        ("pad net", swap(PAD, "GND", "/A")),
        ("pad without a net", swap(PAD, "(net \"GND\")", "")),
        ("pad size", swap(OTHER_PAD, "(size 1 1.45)", "(size 1 1.4)")),
        ("pad gone", gone(PAD)),
        ("pad mask gone", swap(PAD, " \"F.Mask\"", "")),
        ("pad paste gone", swap(PAD, " \"F.Paste\"", "")),
        ("chamfered pad half a turn on", swap(PAD, "(at -0.9125 0 0)", "(at -0.9125 0 180)")),
        ("chamfer at another corner", swap(PAD, "(chamfer top_left)", "(chamfer bottom_right)")),
        ("pad thermal gap", swap(PAD, "(pintype", "(thermal_gap 0.1) (pintype")),
        ("pad joined to no zone", swap(PAD, "(pintype", "(zone_connect 0) (pintype")),
        ("pad clearance", swap(PAD, "(pintype", "(clearance 0.9) (pintype")),
        ("part moved", swap(R2, "(at 120 110 90)", "(at 120 110.1 90)")),
        ("part turned", swap(R2, "(at 120 110 90)", "(at 120 110 270)")),
        ("part gone", gone(R2)),
        ("part value", swap(R1, "10k", "11k")),
        ("part not to fit", swap(R1, "(attr smd)", "(attr smd dnp)")),
        ("part not in positions", swap(R1, "(attr smd)", "(attr smd exclude_from_pos_files)")),
        ("part not in BOM", swap(R1, "(attr smd)", "(attr smd exclude_from_bom)")),
        ("part through hole", swap(R1, "(attr smd)", "(attr through_hole)")),
        ("3D model gone", cut(span("\t\t(model \"", "\n\t\t)\n"))),
        ("3D model turned", swap(R1, "(rotate (xyz 0 0 0))", "(rotate (xyz 90 0 0))")),
        ("text of a part", swap(BOX, "\"box\"", "\"bix\"")),
        ("line of a part gone", gone(105)),
    ]
}

/// What the save says, when a text is moved in `src` and the writer also does `damage`.
fn said(src: &str, damage: Option<Hurt>) -> Result<Vec<String>, String> {
    said_after(src, &|p| for item in &mut p.boards[0].items {
        if let Kind::Text(t) = &mut item.kind { t.at = t.at + pt(1_000_000, 0) }
    }, damage)
}

/// What the save says after `edit`, when the writer also does `damage`.
fn said_after(src: &str, edit: &dyn Fn(&mut Project), damage: Option<Hurt>) -> Result<Vec<String>, String> {
    let dir = std::env::temp_dir().join(format!("coppercraft-kicad-damage-{}-{:?}", std::process::id(), std::thread::current().id()));
    let from = small::project(&dir);
    std::fs::write(from.with_extension("kicad_pcb"), src).unwrap();
    // Every net is in a class.
    let settings = std::fs::read_to_string(&from).unwrap().replacen("\"unknown\"", "\"net_settings\": {\"classes\": [{\"name\": \"Default\", \"clearance\": 0.2}, {\"name\": \"Wide\", \"track_width\": 0.5}], \"netclass_patterns\": [{\"netclass\": \"Wide\", \"pattern\": \"*\"}]},\n  \"unknown\"", 1);
    std::fs::write(&from, settings).unwrap();
    said_of(&dir, &from, edit, damage.map(|d| ("kicad_pcb", d)))
}

/// The same for the project `from` in the folder `dir`, with damage to one of its files.
fn said_of(dir: &Path, from: &Path, edit: &dyn Fn(&mut Project), damage: Option<(&'static str, Hurt)>) -> Result<Vec<String>, String> {
    let mut i = import_project(from).unwrap();
    edit(&mut i.project);
    let hurt = damage.map(|(of, f)| -> (&'static str, Hurt) { (of, Box::new(move |t| { let new = f(t); assert!(new != t, "no damage done"); new })) });
    DAMAGE.with(|d| *d.borrow_mut() = hurt);
    let r = save_into(&i.project, from, &i.read, &dir.join("out"));
    DAMAGE.with(|d| *d.borrow_mut() = None);
    std::fs::remove_dir_all(dir).unwrap();
    r.map(|s| s.unwritten.iter().map(|u| format!("{}: {}", u.object, u.what)).collect())
}

#[test]
fn damage_is_named_or_refused() {
    assert_eq!(said(&rich(), None), Ok(vec![]));
    let mut missed = vec![];
    for (name, f) in board_damage().into_iter().chain(part_damage()) {
        let r = said(&rich(), Some(f));
        println!("{name}: {r:?}");
        if r.is_ok_and(|s| s.is_empty()) { missed.push(name) }
    }
    assert!(missed.is_empty(), "not seen: {missed:?}");
}

/// The rank of the only zone says nothing, so another number is no damage.
#[test]
fn the_priority_of_the_only_zone() {
    assert_eq!(said(&rich(), Some(swap(ZONE, "(hatch edge 0.5)", "(hatch edge 0.5) (priority 7)"))), Ok(vec![]));
}

#[test]
fn a_part_that_is_fitted_only_here() {
    let s = said(&rich(), Some(swap(R1, "(attr smd)", "(attr smd dnp)"))).unwrap();
    assert!(s.contains(&"R1: it is fitted here, and not in the KiCad file: clear Do not populate on its symbol in KiCad too".to_string()), "{s:?}");
}

/// Every object of the board whose text has `mark` in it.
fn marked(text: &str, mark: &str) -> Vec<Range<usize>> {
    Doc::parse(text).unwrap().root().lists().filter(|l| l.raw().contains(mark)).map(|l| l.range()).collect()
}

/// A new thing that is several objects in KiCad: each of them has to be there, and as it is here.
#[test]
fn every_piece_of_a_new_thing_is_looked_at() {
    let dimension = || {
        let mut d = Dimension::new(DimKind::Linear, Layer::TopOverlay, vec![pt(2_000_000, 2_000_000), pt(22_000_000, 2_000_000)]);
        (d.line_width, d.offset) = (123_000, 3_000_000);
        Kind::Dimension(d)
    };
    // Its text is at -0.016 degrees here and at 359.984 in the file.
    let sloped = || {
        let mut d = Dimension::new(DimKind::Aligned, Layer::TopOverlay, vec![pt(20_001_100, 3_496_400), pt(7_000_000, 3_500_000)]);
        (d.line_width, d.offset, d.precision) = (123_000, -1_153_769, 4);
        Kind::Dimension(d)
    };
    let dot = || Kind::Arc { layer: Layer::Copper(1), arc: Arc { centre: pt(26_000_000, 3_000_000), radius: 0, start: 0.0, sweep: 360.0 }, width: 123_000 };
    let track = || Kind::Track { layer: Layer::MultiLayer, a: pt(2_000_000, 1_000_000), b: pt(8_000_000, 1_000_000), width: 123_000 };
    let circle = || Kind::Arc { layer: Layer::Copper(1), arc: Arc { centre: pt(26_000_000, 3_000_000), radius: 1_000_000, start: 0.0, sweep: 360.0 }, width: 123_000 };
    // Four copper layers, for a thing on every layer to be more than two.
    let src = small::board().replacen("\t\t(2 \"B.Cu\" signal)\n", "\t\t(4 \"In1.Cu\" signal)\n\t\t(6 \"In2.Cu\" signal)\n\t\t(2 \"B.Cu\" signal)\n", 1);
    let things: [(&str, &dyn Fn() -> Kind, usize); 5] = [("dimension", &dimension, 3), ("sloped dimension", &sloped, 3), ("dot", &dot, 2), ("track on every layer", &track, 4), ("circle", &circle, 2)];
    for (name, kind, least) in things {
        let edit = |p: &mut Project| {
            let id = p.new_id();
            p.boards[0].items.push(Item { id, origin: None, net: None, kind: kind() }.into());
        };
        const MARK: &str = "(width 0.123)";
        assert_eq!(said_after(&src, &edit, Some(Box::new(move |t| {
            let n = marked(t, MARK).len();
            assert!(n >= least, "{name}: {n} objects");
            format!("{t}\n")
        }))), Ok(vec![]), "{name}");
        for (what, with) in [("only partly", ""), ("not as it is here", "(width 0.223)")] {
            let s = said_after(&src, &edit, Some(Box::new(move |t| {
                let r = marked(t, MARK).swap_remove(1);
                let piece = if with.is_empty() { String::new() } else { t[r.clone()].replace(MARK, with) };
                format!("{}{piece}{}", &t[..r.start], &t[r.end..])
            }))).unwrap();
            assert!(s.iter().any(|s| s.contains(what)), "{name}, {what}: {s:?}");
        }
    }
}

fn settings_damage() -> Vec<(&'static str, Hurt)> {
    vec![
        ("colour of a class", all("0.000)", "0.500)")),
        ("wire width of a class", all("\"wire_width\": 6", "\"wire_width\": 7")),
        ("clearance of a class", all("\"clearance\": 0.4", "\"clearance\": 0.3")),
        ("track width of a class gone", all("\"track_width\": 0.25,", "")),
        ("rank of a class", all("\"priority\": 0", "\"priority\": 5")),
        ("name of a class", all("\"name\": \"Power\"", "\"name\": \"Pover\"")),
        ("nets of a class", all("\"pattern\": \"GND\"", "\"pattern\": \"/A\"")),
        ("least clearance", all("\"min_clearance\": 0.0", "\"min_clearance\": 0.3")),
        ("least track", all("\"min_track_width\": 0.150", "\"min_track_width\": 0.1")),
        ("check turned off", all("\"clearance\": \"error\"", "\"clearance\": \"ignore\"")),
        ("check turned to a warning", all("\"clearance\": \"error\"", "\"clearance\": \"warning\"")),
        ("line width of drawings", all("\"copper_line_width\": 0.2", "\"copper_line_width\": 0.1")),
        ("name of the file", all("small.kicad_pro", "x.kicad_pro")),
        ("what we do not know", all("2.50", "2.51")),
        ("what we do not know gone", all(",\n  \"unknown\":   [1, 2.50]", "")),
    ]
}

fn custom_damage() -> Vec<(&'static str, Hurt)> {
    vec![
        ("comment", all("# the supply is wide", "")),
        ("comment in a rule", all(" # like this", "")),
        ("rule we do not read", all("(constraint disallow via)", "(constraint disallow track)")),
        ("its condition", all("('x')", "('y')")),
        ("its name", all("no vias here", "no vias")),
        ("condition", all("hasNetclass('Power')", "hasNetclass('Default')")),
        ("least width", all("(min 0.3mm)", "(min 0.2mm)")),
        ("usual width gone", all(" (opt 0.6mm)", "")),
        ("name", all("(rule \"wide\"", "(rule \"wise\"")),
        ("severity", all("(severity warning)", "(severity error)")),
        ("severity gone", all("\t(severity warning)\n", "")),
        ("turned off", all("(severity warning)", "(severity ignore)")),
        ("rule gone", cut(span("(rule \"apart\"", "mm)))"))),
    ]
}

fn stack_damage() -> Vec<(&'static str, Hurt)> {
    vec![
        ("name of a layer", all(" \"Inner\"", "")),
        ("kind of a layer", all("\"In1.Cu\" power", "\"In1.Cu\" signal")),
        ("row of another layer", all("\t\t(33 \"B.Fab\" user)\n", "")),
        ("thickness of copper", all("(thickness 0.035)", "(thickness 0.07)")),
        ("dielectric constant", all("(epsilon_r 4.5)", "(epsilon_r 4.4)")),
        ("loss", all("(loss_tangent 0.02)", "(loss_tangent 0.03)")),
        ("material", all("\"FR4\"", "\"FR5\"")),
        ("core or prepreg", all("(type \"core\")", "(type \"prepreg\")")),
        ("mask colour", all("(color \"Green\")", "(color \"Red\")")),
        ("silkscreen colour", all("(color \"White\")", "(color \"Black\")")),
        ("finish", all("\"ENIG\"", "\"None\"")),
        ("impedance control", all("(dielectric_constraints no)", "(dielectric_constraints yes)")),
        ("total", all("(thickness 1.5)", "(thickness 1.6)")),
        ("rank of the top layer", all("\"F.Cu\" signal", "\"F.Cu\" mixed")),
        ("mask bridges", all("(allow_soldermask_bridges_in_footprints no)", "(allow_soldermask_bridges_in_footprints yes)")),
        ("teardrops", all("(legacy_teardrops no)", "(legacy_teardrops yes)")),
        ("a drawing", gone(2)),
    ]
}

/// The same for the rules, the net classes and the layer stack: each file is changed by an edit, and
/// the writer does more than that to it.
#[test]
fn damage_to_the_rules_and_the_stack_is_named() {
    let ring = |p: &mut Project| p.boards[0].rules.iter_mut().find(|r| r.name() == "MinimumAnnularRing").unwrap().set("MINIMUMRING", "0.13mm");
    let apart = |p: &mut Project| p.boards[0].rules.iter_mut().find(|r| r.name() == "apart").unwrap().set_gap("0.4mm");
    let core = |p: &mut Project| p.boards[0].stack.layers.iter_mut().find(|l| l.kind == StackKind::Dielectric && l.thickness > 1_000_000).unwrap().thickness -= 100_000;
    type Edited<'a> = (&'static str, &'a dyn Fn(&mut Project), Vec<(&'static str, Hurt)>);
    let files: [Edited; 3] = [("kicad_pro", &ring, settings_damage()), ("kicad_dru", &apart, custom_damage()), ("stack", &core, stack_damage())];
    let mut missed = vec![];
    for (of, edit, damage) in files {
        for (name, f) in std::iter::once(("nothing", None)).chain(damage.into_iter().map(|(n, f)| (n, Some(f)))) {
            let dir = std::env::temp_dir().join(format!("coppercraft-kicad-rule-damage-{}", std::process::id()));
            let from = small::project(&dir);
            for (ext, text) in [("kicad_pro", ruled::PRO), ("kicad_dru", ruled::DRU), ("kicad_pcb", &ruled::four())] {
                std::fs::write(from.with_extension(ext), text).unwrap();
            }
            let whole = f.is_none();
            let r = said_of(&dir, &from, edit, f.map(|f| (of, f)));
            println!("{of}, {name}: {r:?}");
            if r.is_ok_and(|s| s.is_empty()) != whole { missed.push(format!("{of}: {name}")) }
        }
    }
    assert!(missed.is_empty(), "not seen, or named with no damage: {missed:?}");
}

/// What pads say for themselves is a class and a rule here, with a new name and number at each read.
#[test]
fn what_pads_say_stays_theirs() {
    // R1 and R2 each have a gap and a way of joining, and R1's come first.
    let says = |n: u32, gap: &'static str, way: u32| move |t: &str| {
        let r = node(t, n);
        let at = r.start + t[r].find("(uuid").unwrap();
        format!("{}(clearance {gap})\n\t\t(zone_connect {way})\n\t\t{}", &t[..at], &t[at..])
    };
    let src = says(R2, "0.3", 2)(&says(R1, "0.4", 0)(&small::board()));
    let named = |s: Vec<String>| s.into_iter().filter(|s| s.starts_with("board ") || s.contains("what the pads of parts say")).collect::<Vec<_>>();
    let after = |edit: &dyn Fn(&mut Project)| named(said_after(&src, &|p| {
        let before = p.boards[0].clone();
        assert_eq!((before.components.len(), before.pad_classes.len()), (2, 4));
        edit(p);
        p.boards[0].follow_components(&before);
    }, None).unwrap());
    let none: Vec<String> = vec![];
    assert_eq!(after(&|_| {}), none);
    assert_eq!(after(&|p| drop(p.boards[0].components.remove(0))), none);
    assert_eq!(after(&|p| drop(p.boards[0].components.remove(1))), none);
    assert_eq!(after(&|p| p.boards[0].components.iter_mut().for_each(|c| c.designator += "9")), none);
    // A change to them is told of, with a part gone too.
    let change = "the change is not written to the KiCad files: make it in KiCad too";
    let classes = vec![format!("board pad classes: {change}")];
    assert_eq!(after(&|p| drop(p.boards[0].pad_classes[0].pads.remove(0))), classes);
    assert_eq!(after(&|p| { p.boards[0].components.remove(1); p.boards[0].pad_classes[0].pads.remove(0); }), classes);
    assert_eq!(after(&|p| { let mut new = p.boards[0].pad_classes[0].clone(); new.name = "Mine".into(); p.boards[0].pad_classes.push(new) }), classes);
    // Each rule by its name, changed or deleted.
    let pad_rule = |r: &coppercraft_model::pcb::Rule| r.name().starts_with("PadClearance");
    let edits: [&dyn Fn(&mut Project); 2] = [&|p| p.boards[0].rules.iter_mut().find(|r| pad_rule(r)).unwrap().set("GAP", "1mm"), &|p| { let i = p.boards[0].rules.iter().position(pad_rule).unwrap(); p.boards[0].rules.remove(i); }];
    for edit in edits {
        let told = after(edit);
        assert!(told.len() == 1 && told[0].starts_with("rule PadClearance") && told[0].contains("change those pads in KiCad too"), "{told:?}");
    }
    // The others are looked at one by one.
    assert_eq!(after(&|p| { p.boards[0].components.remove(0); p.boards[0].rules.pop(); }), none);
    // And so is damage to what a pad says that nobody edited.
    for (a, b) in [("(clearance 0.3)", "(clearance 0.35)"), ("(zone_connect 0)", "(zone_connect 1)")] {
        let s = said_after(&src, &|_| {}, Some(all(a, b))).map(named);
        assert!(s.as_ref().is_err() || s.as_ref().is_ok_and(|s| s.iter().any(|s| s.starts_with("board pad classes: it was not changed"))), "{b}: {s:?}");
    }
}

/// A net that nothing is on any more is not in the file, nor in the class it was in.
#[test]
fn a_net_leaves_its_class_with_the_last_thing_on_it() {
    let r = node(&small::board(), TRACK);
    let lone = small::board()[r.clone()].replace(&*uid(TRACK), &uid(160)).replace("(net \"/A\")", "(net \"LONE\")");
    let src = format!("{}{lone}\n\t{}", &small::board()[..r.start], &small::board()[r.start..]);
    let after = |edit: &dyn Fn(&mut Project)| said_after(&src, edit, None).unwrap();
    let gone = |p: &mut Project| {
        let b = &mut p.boards[0];
        let lone = b.nets.iter().position(|n| n.name == "LONE").unwrap() as u32;
        assert!(b.classes[0].nets.contains(&"LONE".to_string()));
        b.items.retain(|i| i.net.is_none_or(|n| n.0 != lone));
    };
    let none: Vec<String> = vec![];
    assert_eq!(after(&gone), none);
    // One that is taken out is written, and one that no net has the name of is told of.
    assert_eq!(after(&|p| { gone(p); p.boards[0].classes[0].nets.remove(0); }), none);
    assert_eq!(after(&|p| p.boards[0].classes[0].nets.push("NEW".into())), vec!["net class Wide: in the KiCad files these nets are not in it: NEW".to_string()]);
}
