//! A new Altium file has its internal planes as planes, with their nets, splits, voids and pullback
//! (#1064). Hand-made boards, and the corpus when there is one.

#[path = "planes_new/cut.rs"]
mod cut;

use coppercraft_altium::ole::Compound;
use coppercraft_altium::pcb::{Layer as AL, OutlineVertex, PcbDoc, Primitive, PropRecord, Track, build, nm_to_units};
use coppercraft_altium_import::import;
use coppercraft_altium_import::writeback::render_new;
use coppercraft_model::geom::{Coord, Point, Polygon, distance_to_segment, pt};
use coppercraft_model::pcb::{Board, Edge, Item, Kind, Layer, Pour, RegionKind, StackKind};
use coppercraft_model::{Id, Project};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay::{Overlay, ShapeType};
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::i_float::int::point::IntPoint;
use std::collections::BTreeMap;
use std::path::Path;

const MIL: i32 = 10_000;
type At = (i32, i32);

/// Altium's mil to nanometres.
fn nm(mil: i32) -> i64 {
    i64::from(mil) * 25_400
}

fn rect(x1: i32, y1: i32, x2: i32, y2: i32) -> Vec<At> {
    vec![(x1, y1), (x2, y1), (x2, y2), (x1, y2)]
}

/// An area of plane `k` as Altium stores it, its first corner again at the end.
fn area(k: u8, net: &str, corners: &[At]) -> PropRecord {
    let mut kv: Vec<(String, String)> = [("LAYER", format!("PLANE{k}").as_str()), ("POLYGONTYPE", "Split Plane"), ("NET", net)].map(|(k, v)| (k.into(), v.into())).to_vec();
    for (n, (x, y)) in corners.iter().chain(corners.first()).enumerate() {
        kv.extend([(format!("KIND{n}"), "0".into()), (format!("VX{n}"), format!("{x}mil")), (format!("VY{n}"), format!("{y}mil"))]);
    }
    PropRecord::from_pairs(&kv.iter().map(|(k, v)| (k.as_str(), v.clone())).collect::<Vec<_>>())
}

fn line(k: u8, a: At, b: At, width: i32) -> Track {
    let mut t = build::track();
    t.set_layer(AL::Plane(k));
    t.set_x1(a.0 * MIL);
    t.set_y1(a.1 * MIL);
    t.set_x2(b.0 * MIL);
    t.set_y2(b.1 * MIL);
    t.set_width(width * MIL);
    t
}

/// Top, plane 3 on GND, a signal layer, plane 1 split between GND and an island of VCC, Bottom. On
/// plane 3 a fill, an arc, a line and a region cut the copper. Each plane has its own pullback.
fn original() -> PcbDoc {
    let mut doc = PcbDoc::from_compound(Compound::default());
    let mut board: Vec<(String, String)> = [
        ("LAYER1NEXT", "41"),
        ("LAYER41NEXT", "5"),
        ("LAYER5NEXT", "39"),
        ("LAYER39NEXT", "32"),
        ("LAYER32NEXT", "0"),
        ("LAYER41NAME", "Ground"),
        ("LAYER39NAME", "Power"),
        ("PLANE3NETNAME", "GND"),
        ("PLANE1NETNAME", "(Multiple Nets)"),
        ("PLANE1PULLBACK", "20mil"),
        ("PLANE1PULLBACK.LAYER", "PLANE3"),
        ("PLANE2PULLBACK", "30mil"),
        ("PLANE2PULLBACK.LAYER", "PLANE1"),
    ]
    .map(|(k, v)| (k.into(), v.into()))
    .to_vec();
    for (n, (x, y)) in rect(0, 0, 3000, 3000).into_iter().chain([(0, 0)]).enumerate() {
        board.extend([(format!("KIND{n}"), "0".into()), (format!("VX{n}"), format!("{x}mil")), (format!("VY{n}"), format!("{y}mil"))]);
    }
    doc.board_records_mut().push(PropRecord::from_pairs(&board.iter().map(|(k, v)| (k.as_str(), v.clone())).collect::<Vec<_>>()));
    for net in ["GND", "VCC"] {
        doc.nets_mut().push(PropRecord::from_pairs(&[("NAME", net)]));
    }
    doc.polygons_mut().push(area(3, "0", &rect(20, 20, 2980, 2980)));
    doc.polygons_mut().push(area(1, "0", &rect(30, 30, 2970, 2970)));
    doc.polygons_mut().push(area(1, "1", &rect(410, 410, 1190, 1190)));
    let corners = rect(400, 400, 1200, 1200);
    for (n, a) in corners.iter().enumerate() {
        doc.tracks_mut().push(line(1, *a, corners[(n + 1) % 4], 20));
    }
    for (k, w) in [(3, 40), (1, 60)] {
        for (a, b) in [((0, 0), (3000, 0)), ((3000, 0), (3000, 3000)), ((3000, 3000), (0, 3000)), ((0, 3000), (0, 0))] {
            let mut t = line(k, a, b, w);
            t.patch(5, &0xFFFEu16.to_le_bytes());
            doc.tracks_mut().push(t);
        }
    }
    doc.tracks_mut().push(line(3, (1500, 500), (1900, 700), 10));
    let mut a = build::arc();
    a.set_layer(AL::Plane(3));
    a.set_cx(2200 * MIL);
    a.set_cy(600 * MIL);
    a.set_radius(100 * MIL);
    a.set_start_angle(0.0);
    a.set_end_angle(90.0);
    a.set_width(10 * MIL);
    doc.arcs_mut().push(a);
    let mut f = build::fill();
    f.set_layer(AL::Plane(3));
    f.set_x1(900 * MIL);
    f.set_y1(950 * MIL);
    f.set_x2(1500 * MIL);
    f.set_y2(1050 * MIL);
    f.set_rotation(30.0);
    doc.fills_mut().push(f);
    let ring: Vec<OutlineVertex> = rect(900, 1950, 1500, 2050).into_iter().map(|(x, y)| OutlineVertex { x: x * MIL, y: y * MIL, arc: None }).collect();
    doc.regions_mut().push(build::region(41, &PropRecord::from_pairs(&[("V7_LAYER", "PLANE3"), ("KIND", "1")]), &ring, false));
    for (net, x, y) in [(0, 600, 600), (1, 600, 800), (0, 2000, 2000), (1, 2000, 2200)] {
        let mut v = build::via();
        v.set_x(x * MIL);
        v.set_y(y * MIL);
        v.set_diameter(50 * MIL);
        v.set_hole(25 * MIL);
        v.set_layers(1, 32);
        v.set_net(Some(net));
        doc.vias_mut().push(v);
    }
    doc
}

fn folder(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(name).tempdir().unwrap()
}

fn read(dir: &Path, doc: &PcbDoc) -> Project {
    let src = dir.join("Board.PcbDoc");
    doc.to_compound().write(&src).unwrap();
    import(&src).unwrap().project
}

/// `p` as a new Altium file has its first board, what is said about it, and the board read again.
fn there_and_back(name: &str, p: &Project) -> (PcbDoc, Vec<String>, Project) {
    let (files, report) = render_new(p).unwrap();
    let doc = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
    let back = read(folder(name).path(), &doc);
    (doc, report.warnings, back)
}

/// One plane: its name, Altium's number for it, its areas (the net, the corners of the box round
/// them and the pullback) and how many shapes cut it.
type Plane = (String, Option<u8>, Vec<(Option<String>, [Coord; 4])>, usize);

/// The areas of plane `l`, where the file has them. An import that does not read them keeps them too,
/// without copper, beside a pour for all of the plane.
fn areas_of(b: &Board, l: Layer) -> Vec<(&Item, &Pour)> {
    let mut pours: Vec<(&Item, &Pour)> = b.items.iter().filter_map(|i| if let Kind::Pour(p) = &i.kind { (p.layer == l).then_some((&**i, p)) } else { None }).collect();
    let stored = |i: &Item| i.origin.as_ref().is_some_and(|o| o.stream == "Polygons6");
    if pours.iter().any(|(i, _)| stored(i)) {
        pours.retain(|(i, _)| stored(i));
    }
    pours
}

fn planes(b: &Board) -> Vec<Plane> {
    let of = |l: Layer| {
        let mut areas: Vec<_> = areas_of(b, l)
            .into_iter()
            .map(|(_, p)| {
                let bx = coppercraft_model::geom::Polygon::new(p.outline.clone()).bbox();
                (p.net.map(|n| b.nets[n.0 as usize].name.clone()), [bx.min.x, bx.min.y, bx.max.x, bx.max.y].map(|v| i64::from(nm_to_units(v))))
            })
            .collect();
        areas.sort();
        (areas, voids(b, l).len())
    };
    b.stack.layers.iter().filter(|l| l.kind == StackKind::Plane).map(|l| {
        let (areas, voids) = of(l.layer.unwrap());
        (l.name.clone(), l.altium, areas, voids)
    }).collect()
}

fn copper_at(b: &Board, plane: usize, p: Point) -> bool {
    let l = b.stack.layers.iter().filter(|l| l.kind == StackKind::Plane).nth(plane).unwrap().layer.unwrap();
    b.items.iter().any(|i| matches!(&i.kind, Kind::Pour(q) if q.layer == l && q.fill.iter().any(|f| f.contains(p))))
}

#[test]
fn an_internal_plane_is_a_plane_with_its_net_splits_and_voids() {
    let p = read(folder("planes").path(), &original());
    let was = planes(&p.boards[0]);
    assert_eq!(was.iter().map(|p| (p.0.as_str(), p.1, p.2.len())).collect::<Vec<_>>(), [("Ground", Some(41), 1), ("Power", Some(39), 2)]);
    let (doc, said, back) = there_and_back("planes-back", &p);
    assert_eq!(planes(&back.boards[0]), was);
    assert_eq!(doc.copper_layers().iter().map(|l| l.id).collect::<Vec<_>>(), [1, 41, 5, 39, 32]);
    assert!(!said.iter().any(|w| w.contains("signal layer") || w.contains("PlaneConnect_Vias")), "{said:?}");
    let r = doc.board().unwrap();
    let key = |k: &str| r.get(k).unwrap_or_default();
    assert_eq!((key("PLANE3NETNAME"), key("PLANE1NETNAME"), key("PLANE2NETNAME")), ("GND".into(), "(Multiple Nets)".into(), "(No Net)".into()));
    assert_eq!([key("PLANE1PULLBACK.LAYER"), key("PLANE1PULLBACK"), key("PLANE2PULLBACK.LAYER"), key("PLANE2PULLBACK")], ["PLANE3", "20mil", "PLANE1", "30mil"]);
    assert!(doc.polygons().iter().all(|p| p.get("POLYGONTYPE").as_deref() == Some("Split Plane")));
    // The shapes that cut a plane are those Altium had: 4 lines round the island, one on its own, the arc.
    let free = |t: &&Track| (39..55).contains(&t.layer_id()) && t.polygon().is_none();
    assert_eq!(doc.fills().iter().filter(|f| f.layer_id() == 41).count(), 1);
    assert!(doc.tracks().iter().filter(free).count() >= 5);
    // The pullback along the edge is Altium's own, not a line someone drew.
    assert_eq!(doc.tracks().iter().filter(|t| t.main()[5..7] == [0xFE, 0xFF]).count(), 8);
    // The same copper in the same places.
    let (a, b) = (&p.boards[0], &back.boards[0]);
    for at in [(600, 300), (500, 500), (400, 700), (1200, 1000), (1700, 600), (1200, 2000), (2800, 2800), (25, 1000), (10, 10)] {
        for plane in 0..2 {
            let at = pt(nm(at.0), nm(at.1));
            assert_eq!(copper_at(a, plane, at), copper_at(b, plane, at), "plane {plane} at {at:?}");
        }
    }
    // Once more changes nothing.
    assert_eq!(planes(&there_and_back("planes-twice", &back).2.boards[0]), was);
}

/// Altium keeps the line along an edge of the board only when the outline has that edge, and the
/// last one is there only when the first vertex comes again.
#[test]
fn the_outline_of_a_new_board_is_closed() {
    let p = read(folder("closed").path(), &original());
    let (doc, _, back) = there_and_back("closed-new", &p);
    let ring = doc.board_outline();
    assert_eq!(ring.len(), 5);
    assert_eq!((ring[0].x, ring[0].y), (ring[4].x, ring[4].y));
    assert_eq!(back.boards[0].outline, p.boards[0].outline);
}

/// The rows a current Altium reads the stack from say what the older keys say. Without them it
/// shows a plane of a new file with no net.
#[test]
fn the_newer_stack_keys_say_what_the_older_ones_do() {
    let dir = folder("stack-keys");
    let mut imported = read(dir.path(), &original());
    imported.boards[0].stack.layers.iter_mut().find(|l| l.name == "Ground").unwrap().name = "Masse \u{3a9}".into();
    let mut plain = imported.clone();
    let b = &mut plain.boards[0];
    b.items.clear();
    for (n, l) in b.stack.layers.iter_mut().filter(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane)).enumerate() {
        (l.layer, l.kind, l.altium) = (Some(Layer::Copper(n as u8)), StackKind::Signal, None);
    }
    for (name, p) in [("planes", &imported), ("none", &plain)] {
        let (doc, _, back) = there_and_back(&format!("stack-{name}"), p);
        let b = doc.board().unwrap();
        let get = |k: String| b.get(&k);
        let rows: Vec<(usize, u32)> = (0..).map_while(|n| Some((n, get(format!("LAYER_V8_{n}LAYERID"))?.parse().unwrap()))).collect();
        let chain = coppercraft_altium::pcb::stack::Stack::older_copper(b);
        let copper: Vec<_> = rows.iter().filter(|r| matches!(r.1 >> 16, 0x0100 | 0x0101)).collect();
        assert_eq!(copper.iter().map(|r| AL::from_v7_id(r.1)).collect::<Vec<_>>(), chain, "{name}");
        for (i, (&&(n, _), l)) in copper.iter().zip(&chain).enumerate() {
            let old = format!("LAYER{}", l.id().unwrap());
            let mut same = vec![(n, "NAME", format!("{old}NAME")), (n, "COPTHICK", format!("{old}COPTHICK"))];
            if i + 1 < chain.len() {
                assert_eq!(rows[n + 1].1, 0x0104_0001 + i as u32, "{name}: one dielectric below each copper layer but the last");
                same.extend(["DIELTYPE", "DIELCONST", "DIELHEIGHT", "DIELMATERIAL"].map(|k| (n + 1, k, format!("{old}{k}"))));
            }
            for (n, new, old) in same {
                let v = get(format!("LAYER_V8_{n}{new}"));
                assert!(v.is_some() && v == get(old.clone()), "{name}: {new} of row {n} is {v:?}, {old} is not");
            }
            let plane = matches!(l, AL::Plane(_));
            assert_eq!((get(format!("LAYER_V8_{n}PULLBACKDISTANCE")).is_some(), get(format!("LAYER_V8_{n}COMPONENTPLACEMENT")).is_some()), (plane, !plane), "{name}");
        }
        for (id, old) in [(0x0103_000A, "TOP"), (0x0103_000B, "BOTTOM")] {
            let n = rows.iter().find(|r| r.1 == id).unwrap().0;
            for k in ["TYPE", "CONST", "HEIGHT", "MATERIAL"] {
                assert_eq!(get(format!("LAYER_V8_{n}DIEL{k}")), get(format!("{old}{k}")), "{name}");
            }
        }
        let stack = |p: &Project| p.boards[0].stack.layers.iter().filter(|l| l.kind != StackKind::Dielectric).map(|l| (l.layer, l.name.clone(), l.kind, nm_to_units(l.thickness))).collect::<Vec<_>>();
        assert_eq!(stack(&back), stack(p), "{name}");
    }
}

/// Altium drops an impedance profile without sizes for the layers of the newest stack keys.
#[test]
fn an_impedance_profile_has_its_sizes_on_every_copper_layer_of_the_newest_stack() {
    use coppercraft_model::impedance::{ImpedanceProfile, profile_guid, solve};
    let mut p = read(folder("impedance-keys").path(), &original());
    p.boards[0].stack.layers.iter_mut().filter(|l| l.kind == StackKind::Dielectric).for_each(|l| l.dielectric_constant = Some(4.2));
    let (doc, ..) = there_and_back("impedance-none", &p);
    assert!(!doc.board().unwrap().pairs().iter().any(|(k, _)| k.starts_with("V9_")), "a board without profiles is as before");
    let profile = |name: &str, differential, target| ImpedanceProfile { name: name.into(), differential, target, ..Default::default() };
    p.boards[0].impedance = vec![profile("50R", false, 50.0), profile("90R diff", true, 90.0), profile("Out of reach", false, 900.0)];
    let (doc, _, back) = there_and_back("impedance-new", &p);
    // Only what Altium writes of a profile: no file of its own with profiles has a tolerance.
    assert!(doc.board_records().iter().all(|r| r.get("V9_IMPEDANCEPROFILE0_IMPEDANCE_TOLERANCE").is_none()));
    let r = doc.board().unwrap();
    let get = |k: String| r.get(&k).unwrap_or_else(|| panic!("no {k}"));
    // The newest stack is the V8 one under other names.
    let sub = get("LAYERSUBSTACK_V8_0ID".into());
    assert_eq!((get("V9_SUBSTACK0_ID".into()), get("V9_MASTERSTACK_ID".into())), (sub.clone(), get("LAYERMASTERSTACK_V8ID".into())));
    let (mut stacked, mut all) = (0, 0);
    while let Some(id) = r.get(&format!("LAYER_V8_{all}ID")) {
        let own = |p: &str| r.pairs().iter().filter_map(|(k, v)| Some((k.strip_prefix(p)?.trim_start_matches('_').to_string(), v.clone()))).filter(|(k, _)| !k.starts_with(|c: char| c.is_ascii_digit())).collect::<Vec<_>>();
        assert_eq!(own(&format!("V9_CACHE_LAYER{all}_")), own(&format!("LAYER_V8_{all}")));
        if r.contains(&format!("LAYER_V8_{all}_{sub}CONTEXT")) {
            assert_eq!(own(&format!("V9_STACK_LAYER{all}_")), own(&format!("LAYER_V8_{all}")));
            stacked += 1;
        } else {
            assert!(!r.contains(&format!("V9_STACK_LAYER{all}_ID")), "{id} is not in the stack");
        }
        all += 1;
    }
    assert!(stacked >= 11 && all > stacked, "{stacked} of {all}");
    // One row per profile and copper layer, on where the profile has a width.
    let copper: Vec<String> = coppercraft_altium::pcb::stack::Stack::older_copper(r).iter().map(|l| l.v7_id().unwrap().to_string()).collect();
    let b = &p.boards[0];
    let layers: Vec<_> = b.stack.layers.iter().filter(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane)).map(|l| l.layer).collect();
    let mut n = 0;
    for p in &b.impedance {
        let solved: Vec<_> = solve(&b.stack, p).into_iter().flatten().collect();
        assert_eq!(solved.is_empty(), p.name == "Out of reach");
        for (layer, v7) in layers.iter().zip(&copper) {
            let t = |k: &str| get(format!("V9_TRACEIMPEDANCE{n}_{k}"));
            assert_eq!((t("PROFILE_ID"), t("SUBSTACK_ID"), &t("LAYER_V7ID")), (profile_guid(&p.name), sub.clone(), v7));
            let s = solved.iter().find(|s| Some(s.layer) == *layer);
            assert_eq!(t("ENABLED"), if s.is_some() { "TRUE" } else { "FALSE" });
            assert_eq!(t("TRACE_WIDTH"), build::mil(nm_to_units(s.map_or(0, |s| s.width))));
            let of = |l: Option<Layer>| l.map_or("16973824".into(), |l| copper[layers.iter().position(|x| *x == Some(l)).unwrap()].clone());
            assert_eq!((t("REF_TOP_V7ID"), t("REF_BOT_V7ID")), (of(s.and_then(|s| s.top_ref)), of(s.and_then(|s| s.bottom_ref))));
            if let Some(gap) = s.and_then(|s| s.gap) {
                assert_eq!(t("DIFF_PAIR_GAP"), build::mil(nm_to_units(gap)));
            }
            if s.is_some() {
                let speed: f64 = t("PROPAGATION_SPEED").parse().unwrap();
                assert!((0.1..0.3).contains(&speed), "mm in a ps: {speed}");
            }
            n += 1;
        }
    }
    assert!(!r.contains(&format!("V9_TRACEIMPEDANCE{n}_PROFILE_ID")));
    assert_eq!(back.boards[0].impedance, b.impedance);
}

#[test]
fn the_origin_and_the_names_of_the_dielectrics_are_in_a_new_file() {
    let mut p = read(folder("origin").path(), &original());
    let gaps = |p: &Project| p.boards[0].stack.layers.iter().filter(|l| l.kind == StackKind::Dielectric).map(|l| l.name.clone()).collect::<Vec<_>>();
    let origin = |p: &Project| p.boards[0].options.as_ref().map_or(Default::default(), |o| o.origin);
    let (doc, _, back) = there_and_back("origin-none", &p);
    assert_eq!((doc.board().unwrap().get("ORIGINX"), origin(&back), gaps(&back)), (Some("0mil".into()), pt(0, 0), gaps(&p)));
    p.boards[0].options.get_or_insert_default().origin = pt(nm(1250), -nm(300));
    let mut names = (1..).map(|n| format!("Prepreg \u{3a9} {n}"));
    for l in p.boards[0].stack.layers.iter_mut().filter(|l| l.kind == StackKind::Dielectric) {
        l.name = names.next().unwrap();
    }
    let (_, _, back) = there_and_back("origin-set", &p);
    assert_eq!((origin(&back), gaps(&back)), (pt(nm(1250), -nm(300)), gaps(&p)));
}

/// The names of the solder masks and the mechanical layers come back too.
#[test]
fn mask_and_mechanical_layer_names_are_in_a_new_file() {
    let mut p = read(folder("names").path(), &original());
    let mut n = 0;
    for l in p.boards[0].stack.layers.iter_mut() {
        if matches!(l.kind, StackKind::SolderMask) {
            n += 1;
            l.name = format!("Resist {n}");
        }
    }
    p.boards[0].mechanical_names.insert(1, "Assembly".into());
    p.boards[0].mechanical_names.insert(17, "Panel marks".into());
    let (doc, _, back) = there_and_back("names-back", &p);
    let named = |p: &Project| p.boards[0].stack.layers.iter().filter(|l| l.kind == StackKind::SolderMask).map(|l| l.name.clone()).collect::<Vec<_>>();
    assert_eq!(named(&back), named(&p));
    assert_eq!(back.boards[0].mechanical_names, p.boards[0].mechanical_names);
    let row = |id: &str| doc.board().unwrap().get(id);
    assert_eq!((row("LAYER37NAME").as_deref(), row("LAYER38NAME").as_deref()), (Some("Resist 1"), Some("Resist 2")));
    assert_eq!(row("LAYER57NAME").as_deref(), Some("Assembly"));
}

/// The board as if made here: its second plane has a pour of GND and one of VCC on it, the first none.
fn made(name: &str) -> Project {
    let mut p = read(folder(name).path(), &original());
    let b = &mut p.boards[0];
    b.imported = 0;
    b.items.retain(|i| i.kind.layers()[0].is_none_or(|l| !matches!(l, Layer::Plane(_))));
    for (n, l) in (0..).zip(b.stack.layers.iter_mut().filter(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane))) {
        (l.layer, l.altium) = (Some(Layer::Copper(n)), None);
    }
    let pour = |id, net, ring: Vec<At>| {
        let outline = ring.into_iter().map(|(x, y)| pt(nm(x), nm(y))).collect();
        let pour = Pour { name: format!("P{id}"), layer: Layer::Copper(3), outline, net: Some(coppercraft_model::pcb::NetId(net)), order: 0, remove_islands: false, settings: Default::default(), fill: Default::default(), poured: 0 };
        Item { id: Id(id), origin: None, net: Some(coppercraft_model::pcb::NetId(net)), kind: Kind::Pour(pour) }
    };
    b.items.push(pour(9001, 0, rect(0, 0, 3000, 3000)).into());
    b.items.push(pour(9002, 1, rect(400, 400, 1200, 1200)).into());
    p
}

/// A plane of a board made here: its number is that of the layer, and its pours have no lines round
/// them. One with a track on it can only be a signal layer.
#[test]
fn a_plane_made_here_is_a_plane_unless_copper_is_drawn_on_it() {
    let mut p = made("made");
    let (doc, said, back) = there_and_back("made-back", &p);
    assert_eq!(doc.copper_layers().iter().map(|l| l.id).collect::<Vec<_>>(), [1, 39, 2, 40, 32]);
    let now = planes(&back.boards[0]);
    assert_eq!(now[1].2.iter().map(|a| a.0.as_deref()).collect::<Vec<_>>(), [Some("GND"), Some("VCC")]);
    assert!(doc.tracks().iter().filter(|t| t.layer_id() == 40 && t.polygon().is_none() && t.main()[5..7] != [0xFE, 0xFF]).count() >= 4, "a line round the island");
    assert!(said.iter().any(|w| w.contains("Ground") && w.contains("no pour")), "{said:?}");

    // Its vias join it directly, as they do here, by a rule before the others.
    assert!(said.iter().any(|w| w.contains("PlaneConnect_Vias")), "{said:?}");
    assert_eq!(doc.vias().len(), 4, "{said:?}");
    assert!(doc.vias().iter().all(|v| v.main()[31] == 2));
    let rule = back.boards[0].rules.iter().find(|r| r.name() == "PlaneConnect_Vias").unwrap();
    assert_eq!((rule.scope1(), rule.priority(), rule.get("PLANECONNECTSTYLE")), ("IsVia", 1, Some("Direct")));

    let track = Kind::Track { layer: Layer::Copper(3), a: pt(nm(2000), nm(100)), b: pt(nm(2500), nm(100)), width: nm(10) };
    p.boards[0].items.push(Item { id: Id(9003), origin: None, net: None, kind: track }.into());
    let (doc, said, _) = there_and_back("made-signal", &p);
    assert_eq!(doc.copper_layers().iter().map(|l| l.id).collect::<Vec<_>>(), [1, 39, 2, 3, 32]);
    assert!(said.iter().any(|w| w.contains("Power") && w.contains("signal layer") && w.contains("track")), "{said:?}");
    assert_eq!(doc.tracks().iter().filter(|t| t.layer_id() == 3).count(), 1, "the track is there");
}

/// The most the copper of a plane may differ in a new file: the sum of what the shapes are off by
/// along a round edge. Altium's short lines are up to 5 um from the arc, our arcs 1 um, and the
/// round ends of a 0.88 mm line 8.5 um (18 corners, `r * (1 - cos 11.25)`).
const LIMIT: Coord = 14_500;

type Shapes = Vec<Vec<Vec<IntPoint<i64>>>>;

/// The polygons `a` without `b`, overlaps joined.
fn without(a: &[Polygon], b: &[Polygon]) -> Vec<Polygon> {
    let mut o: Overlay<i64> = Overlay::new(0);
    for (polygons, as_) in [(a, ShapeType::Subject), (b, ShapeType::Clip)] {
        for p in polygons {
            // Outlines one way round and holes the other, so that a hole cancels only its own outline.
            for (n, r) in std::iter::once(&p.outline).chain(&p.holes).enumerate() {
                let mut r: Vec<IntPoint<i64>> = r.iter().map(|p| IntPoint::new(p.x, p.y)).collect();
                if (twice_the_area(&r) > 0) != (n == 0) {
                    r.reverse();
                }
                o.add_contour(&r, as_);
            }
        }
    }
    let shapes: Shapes = o.overlay(OverlayRule::Difference, FillRule::NonZero);
    shapes.into_iter().map(|s| {
        let mut rings = s.into_iter().map(|r| r.into_iter().map(|p| pt(p.x, p.y)).collect());
        Polygon { outline: rings.next().unwrap(), holes: rings.collect() }
    }).collect()
}

fn twice_the_area(r: &[IntPoint<i64>]) -> i128 {
    r.iter().zip(r.iter().cycle().skip(1)).map(|(p, q)| i128::from(p.x) * i128::from(q.y) - i128::from(q.x) * i128::from(p.y)).sum()
}

/// The area in square millimetres.
fn mm2(polygons: &[Polygon]) -> f64 {
    polygons.iter().flat_map(|p| std::iter::once((1.0, &p.outline)).chain(p.holes.iter().map(|h| (-1.0, h)))).map(|(sign, r)| {
        let r: Vec<_> = r.iter().map(|p| IntPoint::new(p.x, p.y)).collect();
        sign * twice_the_area(&r).abs() as f64 / 2e12
    }).sum()
}

/// The voids on plane `l`.
fn voids(b: &Board, l: Layer) -> Vec<Polygon> {
    b.items.iter().filter_map(|i| if let Kind::Region { layer, polygon, kind: RegionKind::Cutout } = &i.kind { (*layer == l).then(|| polygon.clone()) } else { None }).collect()
}

/// The copper of the pours on layer `l` in the box `at`, in square millimetres.
fn copper_in(b: &Board, l: Layer, at: &[At]) -> f64 {
    let all = [Polygon::new(at.iter().map(|&(x, y)| pt(nm(x), nm(y))).collect())];
    let fill: Vec<Polygon> = b.items.iter().flat_map(|i| if let Kind::Pour(p) = &i.kind && p.layer == l { p.fill.to_vec() } else { vec![] }).collect();
    mm2(&all) - mm2(&without(&all, &fill))
}

fn keepout(id: u64, layer: Layer, at: &[At]) -> Item {
    let polygon = Polygon::new(at.iter().map(|&(x, y)| pt(nm(x), nm(y))).collect());
    Item { id: Id(id), origin: None, net: None, kind: Kind::Region { layer, polygon, kind: RegionKind::KeepOut } }
}

/// Altium's planes go through keepouts, so a plane made of our pours has voids where they stay out of one.
#[test]
fn a_plane_made_here_stays_out_of_the_keepouts_its_pours_do() {
    let (on, all) = (Layer::Copper(3), Layer::KeepOut);
    let mut p = made("kept");
    let b = &mut p.boards[0];
    let plain = there_and_back("kept-plain", &Project { boards: vec![b.clone()], ..Project::new("P") });
    let mut bare = b.clone();
    coppercraft_pour::repour_all(&mut bare).unwrap();
    b.items.push(keepout(9100, on, &rect(1400, 300, 1800, 500)).into());
    let line = Kind::Track { layer: all, a: pt(nm(1400), nm(800)), b: pt(nm(1900), nm(900)), width: nm(20) };
    b.items.push(Item { id: Id(9101), origin: None, net: None, kind: line }.into());
    b.items.push(keepout(9102, Layer::Copper(2), &rect(2200, 300, 2600, 500)).into());
    b.items.push(keepout(9103, on, &rect(1100, 600, 1400, 700)).into());
    // Over the hole of a via of the net, and all of another one.
    b.items.push(keepout(9104, on, &rect(1800, 1950, 2008, 2050)).into());
    b.items.push(keepout(9105, on, &rect(500, 2300, 700, 2500)).into());
    let mut via = b.items.iter().find(|i| matches!(&i.kind, Kind::Via(v) if v.at == pt(nm(2000), nm(2000)))).unwrap().to_owned();
    via.id = Id(9106);
    if let Kind::Via(v) = &mut via.kind { v.at = pt(nm(600), nm(2400)); }
    b.items.push(via);
    // An arc in a turned part on the bottom.
    let arc = Kind::Arc { layer: all, arc: coppercraft_model::geom::Arc { centre: pt(nm(100), 0), radius: nm(100), start: 0.0, sweep: 90.0 }, width: nm(20) };
    let footprint = coppercraft_model::pcb::Footprint { name: "K".into(), items: vec![Item { id: Id(9108), origin: None, net: None, kind: arc }], ..Default::default() };
    let placement = coppercraft_model::geom::BoardPlacement { at: pt(nm(2500), nm(1200)), rotation: 30.0, mirror: true };
    b.components.push(coppercraft_model::pcb::Component { id: Id(9107), designator: "K1".into(), placement, origin: None, footprint, params: vec![], unique_id: "ABCDEFGH".into(), locked: false, part: String::new() }.into());
    coppercraft_pour::repour_all(b).unwrap();

    let (doc, said, back) = there_and_back("kept-back", &p);
    // Each void is a polygon cutout, as Altium draws one on a plane. The four keepouts on
    // that layer are there too, each inside its void. The one over two areas has a void in each: the
    // small area fills first, as it lies inside the big one.
    for regions in [doc.regions(), doc.shape_regions()] {
        let on: Vec<_> = regions.iter().filter(|r| matches!(r.layer(), AL::Plane(_)) && !r.is_keepout()).collect();
        assert_eq!(on.len(), 7, "{:?}", on.iter().map(|r| (r.kind(), r.vertex_count())).collect::<Vec<_>>());
        assert!(on.iter().all(|r| r.kind() == Some(1) && r.net().is_none() && r.polygon().is_none() && r.component().is_none()));
    }
    let (b, back) = (&p.boards[0], &back.boards[0]);
    let to = back.stack.layers.iter().filter(|l| l.kind == StackKind::Plane).nth(1).unwrap().layer.unwrap();
    for (what, at, least) in [
        ("on the layer", rect(1350, 250, 1850, 550), 50.0),
        ("on all layers", rect(1350, 750, 1950, 950), 10.0),
        ("on another layer", rect(2150, 250, 2650, 550), 0.0),
        ("over two areas", rect(1050, 550, 1450, 750), 15.0),
        ("in a part", rect(2250, 950, 2750, 1450), 3.0),
        ("over a via", rect(1700, 1900, 1950, 2100), 10.0),
        ("round a via", rect(450, 2250, 750, 2550), 20.0),
    ] {
        let [box_, was, now, without] = [mm2(&[Polygon::new(at.iter().map(|&(x, y)| pt(nm(x), nm(y))).collect())]), copper_in(b, on, &at), copper_in(back, to, &at), copper_in(&plain.2.boards[0], to, &at)];
        // The line between two areas takes some of the plane, with or without a keepout.
        let line = copper_in(&bare, on, &at) - without;
        assert!(was - now > -0.05 && was - now < line + 0.05, "{what}: {was:.3} mm2 here, {now:.3} in Altium");
        assert!(box_ - was >= least && without - now >= least * 0.5, "{what}: {box_:.3}, {was:.3}, {without:.3}");
    }
    // The via at the edge of its keepout joins the plane as it does here, and the one in the middle does not.
    assert!(copper_at(back, 1, pt(nm(2015), nm(2000))) && copper_at(back, 1, pt(nm(2060), nm(2000))));
    assert!(!copper_at(back, 1, pt(nm(620), nm(2400))));
    assert!(!said.iter().any(|w| w.contains("keepout")), "{said:?}");
    assert_eq!(voids(back, to).len(), voids(&plain.2.boards[0], to).len() + 7);
    // Without keepouts there is nothing to add.
    assert!(coppercraft_pour::kept_off(&bare, on).is_empty());
}

/// The copper that is made of each plane and net: the areas without the voids.
fn copper(b: &Board) -> Vec<(String, Vec<Polygon>)> {
    b.stack.layers.iter().filter(|l| l.kind == StackKind::Plane).flat_map(|l| {
        let on = l.layer.unwrap();
        let cut = voids(b, on);
        let mut nets: BTreeMap<Option<String>, Vec<Polygon>> = BTreeMap::new();
        for (_, p) in areas_of(b, on) {
            nets.entry(p.net.map(|n| b.nets[n.0 as usize].name.clone())).or_default().push(Polygon::new(p.outline.clone()));
        }
        nets.into_iter().map(move |(net, areas)| (format!("{}/{}", l.name, net.unwrap_or_default()), without(&areas, &cut))).collect::<Vec<_>>()
    }).collect()
}

/// By how much, in nanometres, the copper of each of two boards has to shrink to lie inside that of
/// the other: the least of these steps that will do. None when none does.
fn apart(a: &[Polygon], b: &[Polygon]) -> Option<Coord> {
    [1_000, 1_500, 3_000, 5_000, 8_000, 11_000, LIMIT, 22_000, 50_000, 100_000].into_iter().find(|d| {
        // Shrinking goes up to 1 um too far.
        let inside = |a: &[Polygon], b| without(&a.iter().flat_map(|p| coppercraft_pour::grown(p, 1_000 - d)).collect::<Vec<_>>(), b).is_empty();
        inside(a, b) && inside(b, a)
    })
}

/// How many voids each plane has, but for the lines that run along the edge of the board or of a
/// hole in it: they are the pullback, which Altium has in short pieces and we in arcs.
fn off_the_edge(b: &Board) -> Vec<usize> {
    let edges: Vec<(Point, Point)> = std::iter::once(&b.outline[..]).chain(b.cutouts.iter().map(|c| &c[..])).flatten().flat_map(|e| match e {
        Edge::Line { a, b } => vec![(*a, *b)],
        Edge::Arc { arc } => arc.flatten(1_000).windows(2).map(|w| (w[0], w[1])).collect(),
    }).collect();
    let on_edge = |p: Point| edges.iter().any(|&(a, b)| distance_to_segment(p, a, b) <= 6_000.0);
    // A line is a bar with two round ends of nine corners each, the first and last across from each other.
    let along = |v: &Polygon| v.outline.len() == 18 && v.outline.chunks(9).all(|end| on_edge(pt((end[0].x + end[8].x) / 2, (end[0].y + end[8].y) / 2)));
    b.stack.layers.iter().filter(|l| l.kind == StackKind::Plane).map(|l| voids(b, l.layer.unwrap()).iter().filter(|v| !along(v)).count()).collect()
}

#[test]
fn a_void_that_is_gone_new_moved_or_narrower_changes_the_copper() {
    let p = read(folder("voids").path(), &original());
    let b = &p.boards[0];
    assert_eq!(off_the_edge(b), [31, 4], "a line, the 28 pieces of an arc, a fill and a region, and the four lines round the island");
    let l = b.stack.layers.iter().find(|l| l.kind == StackKind::Plane).unwrap().layer.unwrap();
    let (areas, was): (Vec<Polygon>, _) = (areas_of(b, l).iter().map(|(_, p)| Polygon::new(p.outline.clone())).collect(), voids(b, l));
    let old = without(&areas, &was);
    let off = |now: &[Polygon]| apart(&old, &without(&areas, now));
    assert!(off(&was).is_some_and(|d| d <= 1_500), "the same voids");
    // The line, the fill and the region, each on its own in the copper, and which way each runs.
    for (at, angle) in [((1700, 600), 0.5f64.atan()), ((1200, 1000), 30f64.to_radians()), ((1200, 2000), 0.0)] {
        let n = was.iter().position(|v| v.contains(pt(nm(at.0), nm(at.1)))).unwrap();
        let (sin, cos) = angle.sin_cos();
        let (along, across) = ((cos, sin), (-sin, cos));
        let far = |p: Point, (x, y): (f64, f64)| p.x as f64 * x + p.y as f64 * y;
        let push = |p: Point, (x, y): (f64, f64), by: f64| pt(p.x + (x * by).round() as Coord, p.y + (y * by).round() as Coord);
        let with = |f: &dyn Fn(Point) -> Point| {
            let mut now = was.clone();
            now[n].outline.iter_mut().for_each(|p| *p = f(*p));
            off(&now)
        };
        // What sticks out past the line 20 um inside the far side goes back to it.
        let shorter = |way| {
            let end = was[n].outline.iter().map(|&p| far(p, way)).fold(f64::MIN, f64::max) - 20_000.0;
            with(&|p| push(p, way, (end - far(p, way)).min(0.0)))
        };
        let mut gone = was.clone();
        gone.remove(n);
        assert_eq!(off(&gone), None, "gone");
        let mut more = was.clone();
        more.push(Polygon::new(was[n].outline.iter().map(|&p| pt(p.x, p.y + nm(400))).collect()));
        assert_eq!(off(&more), None, "new");
        for way in [along, across] {
            assert_eq!(with(&|p| push(p, way, 20_000.0)), Some(22_000), "moved 20 um");
            assert_eq!(with(&|p| push(p, way, 10_000.0)), Some(11_000), "moved 10 um");
            assert_eq!(shorter(way), Some(22_000), "20 um shorter or narrower");
        }
    }
}

/// One of each object on Altium's `layer`, all in the empty part of the board: a track, an arc, a
/// fill, a region, a text, and a track of a part.
fn drawn(doc: &mut PcbDoc, layer: AL, only: &str) {
    let has = |what: &str| only == what;
    if has("track") || has("part") {
        let mut t = line(1, (2000, 1500), (2500, 1500), 20);
        t.set_layer(layer);
        if has("part") {
            doc.components_mut().push(PropRecord::from_pairs(&[("SOURCEDESIGNATOR", "U1"), ("PATTERN", "P"), ("LAYER", "TOP"), ("X", "2000mil"), ("Y", "1500mil"), ("ROTATION", "0")]));
            t.set_component(Some(0));
        }
        doc.tracks_mut().push(t);
    }
    if has("arc") {
        let mut a = build::arc();
        a.set_layer(layer);
        a.set_cx(2200 * MIL);
        a.set_cy(1500 * MIL);
        a.set_radius(100 * MIL);
        a.set_start_angle(0.0);
        a.set_end_angle(90.0);
        a.set_width(20 * MIL);
        doc.arcs_mut().push(a);
    }
    if has("fill") {
        let mut f = build::fill();
        f.set_layer(layer);
        f.set_x1(2000 * MIL);
        f.set_y1(1450 * MIL);
        f.set_x2(2500 * MIL);
        f.set_y2(1550 * MIL);
        doc.fills_mut().push(f);
    }
    if has("region") {
        let ring: Vec<OutlineVertex> = rect(2000, 1450, 2500, 1550).into_iter().map(|(x, y)| OutlineVertex { x: x * MIL, y: y * MIL, arc: None }).collect();
        let name = if let AL::Plane(k) = layer { format!("PLANE{k}") } else { "MID4".into() };
        doc.regions_mut().push(build::region(layer.id().unwrap(), &PropRecord::from_pairs(&[("V7_LAYER", name.as_str())]), &ring, false));
    }
    if has("text") {
        let mut t = build::text("X", 0, None);
        t.set_layer(layer);
        t.set_x(2000 * MIL);
        t.set_y(1500 * MIL);
        t.set_height(100 * MIL);
        t.set_stroke_width(10 * MIL);
        doc.texts_mut().push(t);
    }
}

const DRAWN: [&str; 6] = ["track", "arc", "fill", "region", "text", "part"];

/// How many objects of the kind `what` file `doc` has on layer `id`, without Altium's own pullback.
fn count_on(doc: &PcbDoc, what: &str, id: u8) -> usize {
    match what {
        "arc" => doc.arcs().iter().filter(|a| a.layer_id() == id).count(),
        "fill" => doc.fills().iter().filter(|f| f.layer_id() == id).count(),
        "region" => doc.regions().iter().filter(|r| r.layer_id() == id && r.polygon().is_none()).count(),
        "text" => doc.texts().iter().filter(|t| t.layer_id() == id).count(),
        "part" => doc.tracks().iter().filter(|t| t.layer_id() == id && t.component().is_some()).count(),
        _ => doc.tracks().iter().filter(|t| t.layer_id() == id && t.polygon().is_none() && t.main()[5..7] != [0xFE, 0xFF]).count(),
    }
}

/// The signal layer of [`original`] with a `what` on it, made a plane of GND here.
fn made_plane(what: &str) -> (tempfile::TempDir, Project) {
    let mut doc = original();
    drawn(&mut doc, AL::Mid(4), what);
    let dir = folder(&format!("signal-{what}"));
    let mut p = read(dir.path(), &doc);
    let b = &mut p.boards[0];
    coppercraft_model::copper::set_plane(b, 2, true);
    let net = Some(coppercraft_model::pcb::NetId(0));
    let outline = rect(0, 0, 3000, 3000).into_iter().map(|(x, y)| pt(nm(x), nm(y))).collect();
    let pour = Pour { name: "GND".into(), layer: Layer::Copper(2), outline, net, order: 0, remove_islands: false, settings: Default::default(), fill: Default::default(), poured: 0 };
    b.items.push(Item { id: Id(9001), origin: None, net, kind: Kind::Pour(pour) }.into());
    (dir, p)
}

/// Copper Altium had on a signal layer stays copper when that layer is made a plane here: the layer
/// is written as a signal layer, and named.
#[test]
fn copper_from_altium_on_a_layer_made_a_plane_here_stays_copper() {
    let mut wrong = vec![];
    for what in DRAWN {
        let (_dir, p) = made_plane(what);
        let (doc, said, _) = there_and_back(&format!("signal-{what}-back"), &p);
        let mid = doc.copper_layers()[2].id;
        let named = said.iter().any(|w| w.contains("signal layer") && w.contains(if what == "part" { "track" } else { what }));
        if !(2..32).contains(&mid) || count_on(&doc, what, mid) != 1 || !named {
            wrong.push(format!("{what}: layer {mid}, {} there, {said:?}", count_on(&doc, what, mid)));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    // With nothing on it, it is a plane.
    let (doc, ..) = there_and_back("signal-none-back", &made_plane("none").1);

    assert!((39..55).contains(&doc.copper_layers()[2].id));
}

/// Over the originals the layer stays the signal layer it is there, with what is on it.
#[test]
fn a_layer_made_a_plane_here_stays_a_signal_layer_in_the_original() {
    for what in DRAWN {
        let (dir, p) = made_plane(what);
        let out = dir.path().join("out");
        let r = coppercraft_altium_import::writeback::export(&p, &dir.path().join("Board.PcbDoc"), &out).unwrap();
        let doc = PcbDoc::read(&out.join("Board.PcbDoc")).unwrap();
        assert_eq!(doc.copper_layers().iter().map(|l| l.id).collect::<Vec<_>>(), [1, 41, 5, 39, 32], "{what}");
        assert_eq!(count_on(&doc, what, 5), 1, "{what}");
        assert!(r.warnings.iter().any(|w| w.contains("kind (signal or plane)")), "{what}: {:?}", r.warnings);
    }
}

/// What cut a plane in Altium still does in a new file, also after the plane was a signal layer here
/// for a while. Texts become polygon cutouts, as Altium has them.
#[test]
fn voids_of_an_altium_plane_stay_voids() {
    for what in DRAWN {
        let mut doc = original();
        let was = count_on(&doc, what, 41);
        let regions = count_on(&doc, "region", 41);
        drawn(&mut doc, AL::Plane(3), what);
        let mut p = read(folder(&format!("void-{what}")).path(), &doc);
        for turned in [false, true] {
            if turned {
                coppercraft_model::copper::set_plane(&mut p.boards[0], 1, false);
                coppercraft_model::copper::set_plane(&mut p.boards[0], 1, true);
            }
            let (doc, said, back) = there_and_back(&format!("void-{what}-back"), &p);
            assert_eq!(doc.copper_layers().iter().map(|l| l.id).collect::<Vec<_>>(), [1, 41, 5, 39, 32], "{what}: {said:?}");
            // Lines and arcs are compared as cuts: an arc comes back as short lines.
            if matches!(what, "track" | "arc") {
                let at = if what == "arc" { pt(nm(2300), nm(1500)) } else { pt(nm(2250), nm(1500)) };
                assert!(!copper_at(&back.boards[0], 0, at) && copper_at(&back.boards[0], 0, pt(nm(2250), nm(1300))), "{what}");
            } else if what == "text" {
                assert_eq!(count_on(&doc, "text", 41), was, "{what}");
                assert!(count_on(&doc, "region", 41) > regions, "{what}");
            } else {
                assert_eq!(count_on(&doc, what, 41), was + 1, "{what}");
            }
            assert!(!said.iter().any(|w| w.contains("cut its copper in Altium")), "{what}: {said:?}");
        }
    }
}

/// Text with no stroke width covers nothing, so it cuts nothing: it stays a text and the board is
/// still written.
#[test]
fn text_that_covers_nothing_on_a_plane_stays_a_text() {
    let mut doc = original();
    drawn(&mut doc, AL::Plane(3), "text");
    doc.texts_mut().last_mut().unwrap().set_stroke_width(0);
    let p = read(folder("thin-text").path(), &doc);
    assert_eq!(p.boards[0].items.iter().filter(|i| matches!(i.kind, Kind::Text(_))).count(), 1);
    there_and_back("thin-text-back", &p);
}

/// A line moved from a signal layer onto an Altium plane is copper there, whatever file it is from.
#[test]
fn copper_moved_onto_an_altium_plane_stays_copper() {
    let mut doc = original();
    drawn(&mut doc, AL::Mid(4), "track");
    let mut p = read(folder("moved").path(), &doc);
    let b = &mut p.boards[0];
    let plane = b.stack.layers.iter().find(|l| l.kind == StackKind::Plane).unwrap().layer.unwrap();
    let moved = b.items.iter_mut().find_map(|i| if let Kind::Track { layer, .. } = &mut i.kind { Some(layer) } else { None });
    *moved.unwrap() = plane;
    let (doc, said, _) = there_and_back("moved-back", &p);
    assert!((2..32).contains(&doc.copper_layers()[1].id));
    assert!(said.iter().any(|w| w.contains("Ground") && w.contains("signal layer") && w.contains("track")), "{said:?}");
}

/// An Altium plane made a signal layer here (#1093) is one in a new file: its voids are cutouts of
/// its polygon and no copper. Over the original it is refused.
#[test]
fn an_altium_plane_made_a_signal_layer_has_no_copper_in_its_voids() {
    for what in ["track", "arc", "fill", "region"] {
        let mut doc = original();
        drawn(&mut doc, AL::Plane(3), what);
        let dir = folder(&format!("reverse-{what}"));
        let mut p = read(dir.path(), &doc);
        coppercraft_model::copper::set_plane(&mut p.boards[0], 1, false);
        let e = coppercraft_altium_import::writeback::export(&p, &dir.path().join("Board.PcbDoc"), &dir.path().join("out")).unwrap_err().to_string();
        assert!(e.contains("Ground") && e.contains("signal layer"), "{e}");
        let (doc, _, back) = there_and_back(&format!("reverse-{what}-back"), &p);
        let mid = doc.copper_layers()[1].id;
        assert!((2..32).contains(&mid), "{what}: {mid}");
        assert_eq!(doc.tracks().iter().filter(|t| t.layer_id() == mid).count() + doc.arcs().iter().filter(|t| t.layer_id() == mid).count() + doc.fills().iter().filter(|t| t.layer_id() == mid).count(), 0, "{what}");
        let at = if what == "arc" { pt(nm(2300), nm(1500)) } else { pt(nm(2250), nm(1500)) };
        let b = &back.boards[0];
        let l = b.stack.layers.iter().find(|l| l.name == "Ground").unwrap().layer.unwrap();
        let cut = |i: &Item| matches!(&i.kind, Kind::Region { layer, polygon, kind: RegionKind::Cutout } if *layer == l && polygon.contains(at));
        assert!(b.items.iter().any(|i| cut(i)), "{what}: the void is still there");
        assert!(!b.items.iter().any(|i| matches!(&i.kind, Kind::Pour(q) if q.layer == l && q.fill.iter().any(|f| f.contains(at)))), "{what}");
    }
}

/// On real boards: the planes and their areas are the same after a new file as before it, and so is
/// the copper that is left between the voids. Along the edge of the board that is what counts: the
/// lines of the pullback there are pieces of another length in our file. A second new file is the same.
#[test]
fn corpus_planes_come_back() {
    let mut wrong = vec![];
    let files = coppercraft_altium::corpus_files(&["PcbDoc"]);
    if files.is_empty() {
        coppercraft_skips::skip("corpus_planes_come_back", "COPPERCRAFT_CORPUS");
        return;
    }
    for (n, src) in files.into_iter().enumerate() {
        let p = import(&src).unwrap().project;
        let (_, _, back) = there_and_back(&format!("corpus{n}"), &p);
        let (_, _, twice) = there_and_back(&format!("corpus{n}-twice"), &back);
        let boards: [&Board; 3] = [&p.boards[0], &back.boards[0], &twice.boards[0]];
        let all = boards.map(planes);
        let count = all.each_ref().map(|p| p.iter().map(|p| p.3).sum::<usize>());
        let areas = all.map(|p| p.into_iter().map(|(name, id, areas, _)| (name, id, areas)).collect::<Vec<_>>());
        let inner = boards.map(off_the_edge);
        println!("  board {n}: {} planes, {} areas, voids {count:?}, off the edge {:?}", areas[0].len(), areas[0].iter().map(|p| p.2.len()).sum::<usize>(), inner.each_ref().map(|c| c.iter().sum::<usize>()));
        let made = boards.map(copper);
        let mut same = made[0].len() == made[1].len() && made[1].len() == made[2].len();
        for (k, (was, now)) in made[0].iter().zip(&made[1]).enumerate() {
            let off = [apart(&was.1, &now.1), made[2].get(k).and_then(|x| apart(&now.1, &x.1))];
            println!("    copper {k}: {:.3} mm2, now {:+.4}, gone {:.4}, new {:.4}, apart {off:?} nm", mm2(&was.1), mm2(&now.1) - mm2(&was.1), mm2(&without(&was.1, &now.1)), mm2(&without(&now.1, &was.1)));
            same &= was.0 == now.0 && off.iter().all(|d| d.is_some_and(|d| d <= LIMIT));
        }
        for (ok, what) in [
            (areas[0] == areas[1] && areas[1] == areas[2], "areas"),
            (inner[0] == inner[1] && inner[1] == inner[2], "number of voids off the edge"),
            (same, "copper"),
            (count[2] == count[1], "number of voids the second time"),
        ] {
            if !ok {
                wrong.push(format!("board {n}: {what}"));
            }
        }
    }
    assert!(wrong.is_empty(), "not the same: {wrong:?}");
}
