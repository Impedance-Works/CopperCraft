//! What KiCad's design check found on written boards that was the writer's doing. Each test reads
//! the written text, and has kicad-cli check the board where it is installed.

mod common;
use common::*;
use coppercraft_model::geom::{Arc, BoardPlacement, Placement, Point, Polygon, mm, pt};
use coppercraft_model::pcb::{self, Board, Edge, Footprint, Hole, KeepOutKinds, KeptOut, Layer, Net, NetId, Pad, PadShape, RegionKind};
use coppercraft_model::sch::{self, Sheet};
use coppercraft_model::{Id, Project};

fn item(id: u64, kind: pcb::Kind) -> pcb::Item {
    pcb::Item { id: Id(id), origin: None, net: None, kind }
}

fn line(layer: Layer, a: Point, b: Point) -> pcb::Item {
    item(0, pcb::Kind::Track { layer, a, b, width: mm(0.1) })
}

fn pad(layer: Layer, size: f64) -> Pad {
    Pad { name: "1".into(), at: pt(0, 0), angle: 0.0, layer, shape: PadShape::Rect, size: pt(mm(size), mm(size)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: None }
}

fn part(designator: &str, at: Point, items: Vec<pcb::Item>) -> pcb::Component {
    pcb::Component {
        part: Default::default(),
        id: Id(10),
        origin: None,
        designator: designator.into(),
        placement: BoardPlacement::from_xf(Placement { at, rotation: 0.0, mirror: false }),
        footprint: Footprint { name: "R_0805".into(), description: String::new(), items, bodies: vec![] },
        params: vec![],
        unique_id: format!("uid-{designator}"),
        locked: false,
    }
}

fn square(a: Point, side: f64) -> [Point; 4] {
    [a, pt(a.x + mm(side), a.y), pt(a.x + mm(side), a.y + mm(side)), pt(a.x, a.y + mm(side))]
}

fn outline(corners: &[Point]) -> Vec<Edge> {
    (0..corners.len()).map(|i| Edge::Line { a: corners[i], b: corners[(i + 1) % corners.len()] }).collect()
}

fn project(components: Vec<pcb::Component>, items: Vec<pcb::Item>) -> Project {
    let mut p = Project::new("demo");
    let components = components.into_iter().map(Into::into).collect();
    let items = items.into_iter().map(Into::into).collect();
    p.boards = vec![Board { id: Id(1), outline: outline(&square(pt(0, 0), 50.0)), components, items, ..Default::default() }.into()];
    p
}

/// The written board's text and what KiCad finds on it (none where it is not installed).
fn checked(p: &Project, tag: &str) -> (String, Vec<String>) {
    let dir = temp_dir(tag);
    let files = coppercraft_kicad::write_project(p, &dir, "demo").unwrap();
    let text = std::fs::read_to_string(&files.boards[0]).unwrap();
    let cli = kicad_cli();
    if cli.is_none() {
        coppercraft_skips::skip(&format!("drc_findings {tag}: the check in KiCad"), "kicad-cli");
    }
    let found = cli.map(|cli| {
        let report = dir.join("drc.json");
        let o = run(&cli, &["pcb", "drc", "--format", "json", "--schematic-parity", "--severity-all", "-o", report.to_str().unwrap(), files.boards[0].to_str().unwrap()]);
        let json = std::fs::read_to_string(&report).unwrap_or_else(|_| panic!("{}", out_text(&o)));
        let json: serde_json::Value = serde_json::from_str(&json).unwrap();
        ["violations", "unconnected_items", "schematic_parity"].iter().flat_map(|list| json[list].as_array().unwrap()).map(|v| v["type"].as_str().unwrap().to_string()).collect()
    });
    (text, found.unwrap_or_default())
}

#[test]
fn courtyard_lines_that_close_no_loop_are_drawn_on_fab() {
    let c = square(pt(mm(-2.0), mm(-2.0)), 4.0);
    let mut items: Vec<_> = (0..4).map(|i| line(Layer::COURTYARD, c[i], c[(i + 1) % 4])).collect();
    items.push(line(Layer::COURTYARD, pt(mm(-0.5), 0), pt(mm(0.5), 0)));
    items.push(line(Layer::COURTYARD, pt(0, mm(-0.5)), pt(0, mm(0.5))));
    let (text, found) = checked(&project(vec![part("R1", pt(mm(20.0), mm(20.0)), items)], vec![]), "courtyard");
    assert_eq!((text.matches("\"F.CrtYd\"").count() - 1, text.matches("\"F.Fab\"").count()), (4, 6), "less the layer table; with it, three fields and the crosshair");
    assert!(!found.iter().any(|t| t == "malformed_courtyard"), "{found:?}");
}

#[test]
fn a_courtyard_arc_is_written_where_the_lines_it_meets_end() {
    let arc = Arc::from_angles(pt(0, 0), mm(2.0), 20.0, 110.0);
    let near = |p: Point, by: i64| pt(p.x + by, p.y - by);
    let (a, b) = (near(arc.start_point(), 30), near(arc.end_point(), -20));
    let c = pt(mm(0.5), mm(0.5));
    let items = vec![
        item(1, pcb::Kind::Arc { layer: Layer::COURTYARD, arc, width: mm(0.05) }),
        line(Layer::COURTYARD, b, c),
        line(Layer::COURTYARD, c, a),
    ];
    let (text, found) = checked(&project(vec![part("R1", pt(mm(20.0), mm(20.0)), items)], vec![]), "courtyard-arc");
    let at = |p: Point| format!("{} {}", coppercraft_model::geom::to_mm(p.x), -coppercraft_model::geom::to_mm(p.y));
    for shared in [a, b, c] {
        assert_eq!(text.matches(&at(shared)).count(), 2, "{} in {text}", at(shared));
    }
    assert_eq!(text.matches("\"F.CrtYd\"").count() - 1, 3, "{text}");
    assert!(!found.iter().any(|t| t == "malformed_courtyard"), "{found:?}");
}

#[test]
fn a_keepout_writes_only_what_it_keeps_out() {
    let area = |id| item(id, pcb::Kind::Region { layer: Layer::Copper(0), polygon: Polygon::new(square(pt(mm(10.0), mm(10.0)), 5.0).to_vec()), kind: RegionKind::KeepOut });
    let track = line(Layer::Copper(0), pt(mm(11.0), mm(12.0)), pt(mm(14.0), mm(12.0)));
    let mut p = project(vec![], vec![area(7), track]);
    p.boards[0].keepout_kinds = vec![KeepOutKinds { id: Id(7), kinds: vec![KeptOut::Via], owner: coppercraft_model::pcb::KeepOutOwner::Board }];
    let (text, found) = checked(&p, "kinds");
    for flag in ["(vias not_allowed)", "(tracks allowed)", "(pads allowed)", "(copperpour allowed)", "(footprints allowed)"] {
        assert!(text.contains(flag), "{flag}");
    }
    assert!(!found.iter().any(|t| t == "items_not_allowed"), "{found:?}");
    // A keepout for all copper still lets parts sit over it, as it does here.
    p.boards[0].keepout_kinds.clear();
    let (text, _) = checked(&p, "all-copper");
    assert!(text.contains("(tracks not_allowed)") && text.contains("(footprints allowed)"));
}

#[test]
fn a_paste_margin_that_leaves_no_paste_takes_the_pad_off_the_paste_layer() {
    let mut none = pad(Layer::Copper(0), 1.0);
    none.expansion.paste = Some(mm(-0.5));
    let (text, found) = checked(&project(vec![part("R1", pt(mm(20.0), mm(20.0)), vec![item(0, pcb::Kind::Pad(none))])], vec![]), "paste");
    assert!(!text.contains("(layers \"F.Cu\" \"F.Mask\" \"F.Paste\")") && !text.contains("solder_paste_margin"), "{text}");
    assert!(!found.iter().any(|t| t == "padstack"), "{found:?}");
}

#[test]
fn edges_too_short_to_cut_are_left_out_of_the_outline() {
    let mut corners = square(pt(0, 0), 50.0).to_vec();
    corners.insert(1, pt(mm(50.0) - 3, 0));
    let mut p = project(vec![], vec![]);
    p.boards[0].outline = outline(&corners);
    let (text, found) = checked(&p, "edges");
    assert_eq!(text.matches("\"Edge.Cuts\"").count() - 1, 4, "{text}");
    assert!(!found.iter().any(|t| t == "invalid_outline"), "{found:?}");
}

/// Altium works an arc's ends out from its centre, radius and angles, a few nanometres from the
/// corners it was drawn between. KiCad takes ends that are not the same point as an open outline,
/// and a repeated edge as a second side.
#[test]
fn outline_and_cutout_arc_ends_are_the_very_points_their_neighbours_end_on() {
    let rounded = |x: f64, y: f64, side: f64, r: f64| {
        let (x, y) = (mm(x), mm(y));
        let arc = Arc::from_angles(pt(x + mm(side - r), y + mm(side - r)), mm(r), 5.0, 85.0);
        let (s, e) = (arc.start_point(), arc.end_point());
        let (s2, e2) = (pt(s.x - 3, s.y + 2), pt(e.x + 30, e.y - 20));
        let (a, b, c) = (pt(x, y), pt(x + mm(side), y), pt(x, y + mm(side)));
        let edges = vec![
            Edge::Line { a, b },
            Edge::Line { a: b, b: s2 },
            Edge::Arc { arc },
            Edge::Line { a: e2, b: c },
            Edge::Line { a: c, b: a },
        ];
        (edges, [s2, e2])
    };
    let (mut outline, shared) = rounded(0.0, 0.0, 50.0, 10.0);
    let repeated = outline[0].clone();
    outline.push(repeated);
    let (cutout, cut_shared) = rounded(20.0, 20.0, 20.0, 5.0);
    let mut p = project(vec![], vec![]);
    p.boards[0].outline = outline;
    p.boards[0].cutouts = vec![cutout];
    let (text, found) = checked(&p, "outline-arcs");
    let at = |p: Point| format!("{} {}", coppercraft_model::geom::to_mm(p.x), -coppercraft_model::geom::to_mm(p.y));
    for q in shared.into_iter().chain(cut_shared) {
        assert_eq!(text.matches(&at(q)).count(), 2, "{} in {text}", at(q));
    }
    assert_eq!(text.matches("\"Edge.Cuts\"").count() - 1, 10, "{text}");
    assert!(!found.iter().any(|t| t == "invalid_outline"), "{found:?}");
}

/// A connector's notch runs in from the board's edge: KiCad takes a closed loop across the
/// perimeter as a malformed outline, so the notch becomes part of the perimeter. A hole well inside
/// the board stays with its part, which moves it.
#[test]
fn a_parts_notch_at_the_edge_joins_the_outline_and_its_hole_stays_with_it() {
    let cut = |id, at: Point, side| item(id, pcb::Kind::Region { layer: Layer::MultiLayer, polygon: Polygon::new(square(at, side).to_vec()), kind: RegionKind::BoardCutout });
    let notched = |turn| {
        let mut j = part("J1", pt(0, mm(25.0)), vec![cut(1, pt(mm(-1.0), mm(-1.0)), 2.0)]);
        j.placement.rotation = turn;
        let hole = part("J2", pt(mm(25.0), mm(25.0)), vec![cut(2, pt(mm(-1.0), mm(-1.0)), 2.0)]);
        let mut p = project(vec![j, hole], vec![cut(3, pt(mm(49.0), mm(10.0)), 2.0)]);
        p.boards[0].outline = outline(&square(pt(0, 0), 50.0));
        p
    };
    for (turn, name) in [(0.0, "notch"), (90.0, "notch-turned")] {
        let (text, found) = checked(&notched(turn), name);
        // Four sides, two of them now five pieces each.
        assert_eq!(text.matches("(gr_line").count(), 12, "{text}");
        assert_eq!(text.matches("\"Edge.Cuts\"").count() - 1, 13, "{text}");
        assert!(!found.iter().any(|t| t == "invalid_outline"), "{found:?}");
    }
}

#[test]
fn a_pad_on_its_own_needs_no_library_and_no_schematic_part() {
    let mut hole = pad(Layer::MultiLayer, 3.0);
    hole.hole = Some(Hole { diameter: mm(3.0), slot: None, plated: false });
    hole.shape = PadShape::Round;
    let mut free = item(3, pcb::Kind::Pad(hole));
    free.id = Id(3);
    let mut p = project(vec![], vec![free]);
    p.boards[0].outline = outline(&square(pt(mm(-10.0), mm(-10.0)), 30.0));
    let (text, found) = checked(&p, "freepad");
    assert!(text.contains("(footprint \"MountingHole\"") && text.contains("board_only"), "{text}");
    assert!(!found.iter().any(|t| t == "lib_footprint_issues"), "{found:?}");
}

#[test]
fn a_symbol_names_the_library_footprint_its_board_part_uses() {
    let copper = |size| vec![item(0, pcb::Kind::Pad(pad(Layer::Copper(0), size)))];
    let parts = vec![part("R1", pt(mm(10.0), mm(10.0)), copper(1.0)), part("R2", pt(mm(20.0), mm(10.0)), copper(1.5))];
    let mut p = project(parts, vec![]);
    // A symbol's footprint name may differ from the board's in case.
    let symbol = |id, d: &str, x| {
        let c = resistor(d, "1k", pt(mm(x), mm(100.0)), &format!("uid-{d}"));
        sch_item(id, sch::Component { footprints: vec!["r_0805".into()], ..c })
    };
    let items = vec![symbol(1, "R1", 100.0).into(), symbol(2, "R2", 150.0).into()];
    p.sheets = vec![Sheet { id: Id(2), name: "Main".into(), file: "Main.SchDoc".into(), size: pt(mm(297.0), mm(210.0)), items, ..Default::default() }.into()];
    let dir = temp_dir("fpnames");
    let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let board = std::fs::read_to_string(&files.boards[0]).unwrap();
    let sheets: String = files.schematics.iter().map(|f| std::fs::read_to_string(f).unwrap()).collect();
    for name in ["demo:R_0805", "demo:R_0805_2"] {
        assert!(board.contains(&format!("(footprint \"{name}\"")), "{name} on the board: {:?}", files.footprints);
        assert!(sheets.contains(&format!("\"{name}\"")), "{name} on the sheet");
    }
}

fn sch_item(id: u64, c: sch::Component) -> sch::Item {
    common::item(id, sch::Kind::Component(c))
}

/// An arc's ends are worked out from its centre and angles, a few nanometres from the tracks it
/// was drawn between. KiCad takes ends that are not the same point as not joined.
#[test]
fn an_arcs_ends_are_the_very_points_its_neighbours_end_on() {
    let arc = |from: f64, to: f64| Arc::from_angles(pt(mm(20.0), mm(20.0)), mm(5.0), from, to);
    let (first, second) = (arc(0.0, 37.0), arc(37.0, 90.0));
    let near = |p: Point, by: i64| pt(p.x + by, p.y - by);
    let end = near(second.end_point(), 30);
    let track = |a, b| pcb::Item { net: Some(NetId(0)), ..line(Layer::Copper(0), a, b) };
    let bend = |arc| pcb::Item { net: Some(NetId(0)), ..item(0, pcb::Kind::Arc { layer: Layer::Copper(0), arc, width: mm(0.1) }) };
    let start = near(first.start_point(), -3);
    let joined = Arc { radius: second.radius + 3, ..second };
    let mut p = project(vec![], vec![track(pt(mm(25.0), mm(10.0)), start), bend(first), bend(joined), track(end, pt(mm(10.0), mm(25.0)))]);
    p.boards[0].nets = vec![Net { name: "SIG".into() }];
    let (text, found) = checked(&p, "arcends");
    let at = |p: Point| format!("{} {}", coppercraft_model::geom::to_mm(p.x), -coppercraft_model::geom::to_mm(p.y));
    for shared in [start, first.end_point(), end] {
        assert_eq!(text.matches(&at(shared)).count(), 2, "{} in {text}", at(shared));
    }
    // The two outer tracks' far ends are the only loose ones.
    assert!(!found.iter().any(|t| t == "unconnected_items") && found.iter().filter(|t| *t == "track_dangling").count() <= 2, "{found:?}");
}

/// Copper drawn in a footprint has no net in KiCad, which calls it a short where it meets a pad.
#[test]
fn copper_drawn_onto_a_pad_is_part_of_that_pad() {
    let netted = |it: pcb::Item, net| pcb::Item { net, ..it };
    let fill = |a: Point, b: Point| item(0, pcb::Kind::Fill { layer: Layer::Copper(0), a, b, angle: 0.0 });
    let one = netted(item(0, pcb::Kind::Pad(pad(Layer::Copper(0), 1.0))), Some(NetId(0)));
    let two = netted(item(0, pcb::Kind::Pad(Pad { name: "2".into(), at: pt(mm(4.0), 0), ..pad(Layer::Copper(0), 1.0) })), Some(NetId(1)));
    // A patch beside pad 1 with a track on to it, a patch from pad 1 to pad 2 on the other side,
    // and a mark that meets neither.
    let patch = fill(pt(mm(0.4), mm(-0.3)), pt(mm(1.2), mm(0.3)));
    let tail = line(Layer::Copper(0), pt(mm(1.2), 0), pt(mm(2.0), 0));
    let mark = fill(pt(mm(-3.0), mm(2.0)), pt(mm(-2.0), mm(3.0)));
    let items = vec![one.clone(), two.clone(), patch, tail, mark];
    let mut p = project(vec![part("R1", pt(mm(20.0), mm(20.0)), items)], vec![]);
    p.boards[0].nets = vec![Net { name: "A".into() }, Net { name: "B".into() }];
    let (text, found) = checked(&p, "padcopper");
    assert_eq!(text.matches("smd custom").count(), 2, "{text}");
    assert_eq!(text.matches("(fp_poly").count(), 1, "{text}");
    assert!(!found.iter().any(|t| t == "clearance" || t == "shorting_items" || t == "solder_mask_bridge"), "{found:?}");

    // Copper between pads of two numbers is left as drawn.
    let bridge = fill(pt(0, mm(-0.1)), pt(mm(4.0), mm(0.1)));
    let p = project(vec![part("R1", pt(mm(20.0), mm(20.0)), vec![one, two, bridge])], vec![]);
    let (text, _) = checked(&p, "padbridge");
    assert!(!text.contains("smd custom"), "{text}");
}

#[test]
fn a_copper_shape_on_the_board_keeps_its_net() {
    let netted = |it: pcb::Item| pcb::Item { net: Some(NetId(0)), ..it };
    let square = square(pt(mm(10.0), mm(10.0)), 2.0);
    let region = netted(item(2, pcb::Kind::Region { layer: Layer::Copper(0), polygon: Polygon { outline: square.to_vec(), holes: vec![] }, kind: RegionKind::Copper }));
    let fill = netted(item(3, pcb::Kind::Fill { layer: Layer::Copper(0), a: pt(mm(20.0), mm(10.0)), b: pt(mm(22.0), mm(12.0)), angle: 0.0 }));
    let mark = item(4, pcb::Kind::Fill { layer: Layer::TopOverlay, a: pt(mm(30.0), mm(10.0)), b: pt(mm(32.0), mm(12.0)), angle: 0.0 });
    let mut p = project(vec![], vec![region, fill, netted(mark)]);
    p.boards[0].nets = vec![Net { name: "GND".into() }];
    let (text, _) = checked(&p, "shapenet");
    assert_eq!(text.matches("(net \"GND\")").count(), 2, "{text}");
    let dir = temp_dir("shapenet-back");
    coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
    let back = coppercraft_kicad::project::import_project(&dir.join("demo.kicad_pcb")).unwrap();
    assert_eq!(back.project.boards[0].items.iter().filter(|i| i.net.is_some()).count(), 2);
}

/// KiCad names a net without a label after one of its pins, and calls any other name on the board
/// a difference from the schematic.
#[test]
fn a_net_without_a_label_has_kicads_name_on_the_board() {
    let netted = |it: pcb::Item| pcb::Item { net: Some(NetId(0)), ..it };
    let wired = netted(item(0, pcb::Kind::Pad(pad(Layer::Copper(0), 1.0))));
    let mut p = project(vec![part("R1", pt(mm(20.0), mm(20.0)), vec![wired])], vec![]);
    // The board's own spelling of the name, in other capitals.
    p.boards[0].nets = vec![Net { name: "NETR1_2".into() }];
    let parts = [resistor("R1", "1k", pt(mm(20.0), mm(20.0)), "uid-R1"), resistor("R2", "1k", pt(mm(50.0), mm(20.0)), "uid-R2")];
    let mut items: Vec<sch::Item> = parts.into_iter().enumerate().map(|(i, c)| sch_item(10 + i as u64, c)).collect();
    items.push(wire(20, pt(mm(25.08), mm(20.0)), pt(mm(44.92), mm(20.0))));
    p.sheets = vec![Sheet { name: "demo".into(), items: items.into_iter().map(Into::into).collect(), ..Default::default() }.into()];
    let (text, _) = checked(&p, "autonets");
    assert!(text.contains("Net-(R1-Pad2)") && !text.contains("NETR1_2"), "{text}");
}

/// KiCad's design check compares a footprint's fields with its symbol's.
#[test]
fn a_footprint_has_the_fields_of_its_symbol() {
    let mut symbol = resistor("R1", "1k", pt(mm(20.0), mm(20.0)), "uid-R1");
    symbol.params.push(coppercraft_model::Param { name: "Datasheet".into(), value: "r.pdf".into() });
    let mut p = project(vec![part("R1", pt(mm(20.0), mm(20.0)), vec![item(0, pcb::Kind::Pad(pad(Layer::Copper(0), 1.0)))])], vec![]);
    p.sheets = vec![Sheet { name: "demo".into(), items: vec![sch_item(10, symbol).into()], ..Default::default() }.into()];
    // The board's part says another value than the schematic's.
    p.boards[0].components[0].params = vec![coppercraft_model::Param { name: "Comment".into(), value: "R1".into() }];
    let (text, found) = checked(&p, "symbolfields");
    assert!(!found.iter().any(|t| t == "footprint_symbol_mismatch"), "{found:?}");
    for field in ["(property \"Value\" \"1k\"", "(property \"Tolerance\" \"1%\"", "(property \"Datasheet\" \"r.pdf\"", "(property \"Description\" \"Resistor\""] {
        assert_eq!(text.matches(field).count(), 1, "{field} in {text}");
    }
    assert!(!found.iter().any(|t| t == "footprint_symbol_field_mismatch"), "{found:?}");
}

/// KiCad's own limits for holes, text, thermals and rings are none of the board's.
#[test]
fn kicad_is_given_no_limit_the_board_does_not_have() {
    let via = |at: Point, diameter: i64| pcb::Item { net: Some(NetId(0)), ..item(0, pcb::Kind::Via(pcb::Via { at, diameter, hole: mm(0.2), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() })) };
    let text = item(0, pcb::Kind::Text(pcb::Text { on_baseline: false, at: pt(mm(30.0), mm(30.0)), text: "C1".into(), height: mm(0.5), width: None, stroke: mm(0.05), angle: 0.0, layer: Layer::TopOverlay, mirror: false, font: Default::default(), text_box: Default::default() }));
    // A ring a nanometre under KiCad's least, as sizes from mils come out.
    let under = via(pt(mm(10.0), mm(10.0)), mm(0.4) - 2);
    let mut p = project(vec![], vec![under, text]);
    p.boards[0].nets = vec![Net { name: "A".into() }];
    let (_, found) = checked(&p, "kicadlimits");
    assert!(!found.iter().any(|t| t == "text_height" || t == "text_thickness" || t == "annular_width"), "{found:?}");
}
