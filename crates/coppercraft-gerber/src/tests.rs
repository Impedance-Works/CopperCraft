use super::*;
use coppercraft_geom::{Arc, Coord, Placement, Point, Polygon, mm, pt};
use coppercraft_model::Id;
use coppercraft_model::pcb::*;
use std::collections::HashMap;

fn item(kind: Kind) -> Item {
    Item { id: Id(0), origin: None, net: None, kind }
}

fn pad(name: &str, at: Point, layer: Layer, shape: PadShape, size: Point, hole: Option<Hole>) -> Item {
    item(Kind::Pad(Pad { name: name.into(), at, angle: 0.0, layer, shape, size, bottom: None, mid: None, expansion: Default::default(), hole, net: None }))
}

fn comp(des: &str, placement: Placement, items: Vec<Item>) -> Component {
    Component { part: Default::default(),
        id: Id(0),
        origin: None,
        designator: des.into(),
        placement: coppercraft_geom::BoardPlacement::from_xf(placement),
        footprint: Footprint { name: des.into(), items, ..Default::default() },
        params: vec![],
        unique_id: String::new(),
        locked: false,
    }
}

pub(crate) fn board() -> Board {
    let sz = pt(mm(0.8), mm(0.95));
    let line = |a: Point, b: Point| Edge::Line { a, b };
    let (p0, p1, p2, p3) = (pt(0, 0), pt(mm(30.0), 0), pt(mm(30.0), mm(20.0)), pt(0, mm(20.0)));
    let tri = Polygon { outline: vec![pt(mm(1.0), mm(1.0)), pt(mm(4.0), mm(1.0)), pt(mm(1.0), mm(4.0))], holes: vec![vec![pt(mm(1.5), mm(1.5)), pt(mm(2.0), mm(1.5)), pt(mm(1.5), mm(2.0))]] };
    Board {
        name: "demo".into(),
        outline: vec![line(p0, p1), line(p1, p2), line(p2, p3), line(p3, p0)],
        items: vec![
            item(Kind::Track { layer: Layer::Copper(0), a: pt(mm(5.0), mm(5.0)), b: pt(mm(15.0), mm(5.0)), width: mm(0.25) }),
            item(Kind::Arc { layer: Layer::Copper(0), arc: Arc { centre: pt(mm(20.0), mm(10.0)), radius: mm(3.0), start: 0.0, sweep: 90.0 }, width: mm(0.25) }),
            item(Kind::Via(Via { at: pt(mm(25.0), mm(15.0)), diameter: mm(0.8), hole: mm(0.4), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() })),
            item(Kind::Region { layer: Layer::Copper(0), polygon: tri, kind: RegionKind::Copper }),
            item(Kind::Text(Text { layer: Layer::TopOverlay, at: pt(mm(3.0), mm(18.0)), text: "R1 a-b".into(), height: mm(1.0), width: None, stroke: mm(0.15), angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false })),
            pad("1", pt(mm(5.0), mm(15.0)), Layer::MultiLayer, PadShape::Round, pt(mm(1.6), mm(1.6)), Some(Hole { diameter: mm(0.9), slot: None, plated: true })),
        ].into_iter().map(Into::into).collect::<Vec<_>>(),
        components: vec![
            comp("R1", Placement { at: pt(mm(10.0), mm(10.0)), rotation: 90.0, mirror: false }, vec![
                pad("1", pt(-mm(0.8), 0), Layer::Copper(0), PadShape::Rect, sz, None),
                pad("2", pt(mm(0.8), 0), Layer::Copper(0), PadShape::Rect, sz, None),
            ]),
            comp("B1", Placement { at: pt(mm(20.0), mm(5.0)), rotation: 0.0, mirror: true }, vec![
                pad("1", pt(mm(1.0), 0), Layer::Copper(0), PadShape::Rect, pt(mm(1.0), mm(1.0)), None),
                item(Kind::Text(Text { layer: Layer::TopOverlay, at: pt(0, mm(2.0)), text: "B".into(), height: mm(1.0), width: None, stroke: mm(0.1), angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false })),
            ]),
        ].into_iter().map(Into::into).collect::<Vec<_>>(),
        ..Default::default()
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Ev {
    Flash { ap: String, x: i64, y: i64 },
    Draw { ap: String, from: (i64, i64), to: (i64, i64) },
    Arc { ap: String, to: (i64, i64), cw: bool, i: i64, j: i64 },
    Region { pts: Vec<(i64, i64)>, clear: bool },
}

#[derive(Default)]
struct Parsed {
    defs: HashMap<String, String>,
    used: Vec<String>,
    ev: Vec<Ev>,
}

fn num(s: &str, c: char) -> Option<i64> {
    let i = s.find(c)? + 1;
    let e = s[i..].find(|ch: char| !(ch.is_ascii_digit() || ch == '-')).map_or(s.len(), |k| i + k);
    s[i..e].parse().ok()
}

fn parse(text: &str) -> Parsed {
    let mut p = Parsed::default();
    let (mut cur, mut pos, mut mode, mut clear) = (String::new(), (0i64, 0i64), 1, false);
    let mut region: Option<Vec<(i64, i64)>> = None;
    for tok in text.split('*') {
        let t = tok.trim_matches(|c: char| c == '%' || c.is_whitespace());
        if t.is_empty() || t == "%" {
            continue;
        }
        if let Some(d) = t.strip_prefix("ADD") {
            let (code, def) = d.split_at(d.find(|c: char| !c.is_ascii_digit()).unwrap());
            p.defs.insert(format!("D{code}"), def.trim_end_matches('%').to_string());
        } else if t == "LPD" || t == "LPC" || t == "LPD%" || t == "LPC%" {
            clear = t.starts_with("LPC");
        } else if t.starts_with("AM") || ["TF", "TA", "TO", "TD"].iter().any(|x| t.starts_with(x)) || t.starts_with("FS") || t.starts_with("MO") || t.starts_with("G04") || t.starts_with("21,") || t.starts_with("1,") || t == "M02" {
        } else if t == "G36" {
            region = Some(vec![]);
        } else if t == "G37" {
            let pts = region.take().unwrap();
            p.ev.push(Ev::Region { pts, clear });
        } else if let Some(m) = t.strip_prefix('G') {
            mode = m.parse().unwrap();
        } else if t.starts_with('D') && t.len() <= 4 {
            cur = t.to_string();
            p.used.push(cur.clone());
        } else if t.starts_with('X') {
            let (x, y) = (num(t, 'X').unwrap(), num(t, 'Y').unwrap());
            let op = &t[t.rfind('D').unwrap()..];
            match (op, region.as_mut()) {
                ("D02", Some(r)) => {
                    r.push((x, y));
                    pos = (x, y);
                }
                ("D01", Some(r)) => {
                    r.push((x, y));
                    pos = (x, y);
                }
                ("D02", None) => pos = (x, y),
                ("D03", _) => {
                    p.ev.push(Ev::Flash { ap: cur.clone(), x, y });
                    pos = (x, y);
                }
                ("D01", None) if mode == 1 => {
                    p.ev.push(Ev::Draw { ap: cur.clone(), from: pos, to: (x, y) });
                    pos = (x, y);
                }
                ("D01", None) => {
                    p.ev.push(Ev::Arc { ap: cur.clone(), to: (x, y), cw: mode == 2, i: num(t, 'I').unwrap(), j: num(t, 'J').unwrap() });
                    pos = (x, y);
                }
                _ => panic!("bad op {t}"),
            }
        } else {
            panic!("unknown token {t:?}");
        }
    }
    p
}

fn files() -> HashMap<String, String> {
    render(&board(), &Options::default()).into_iter().collect()
}

#[test]
fn file_list_and_headers() {
    let f = files();
    let mut names: Vec<_> = f.keys().cloned().collect();
    names.sort();
    for n in ["demo-F_Cu.gbr", "demo-B_Cu.gbr", "demo-F_Mask.gbr", "demo-B_Mask.gbr", "demo-F_Paste.gbr", "demo-B_Paste.gbr", "demo-F_Silkscreen.gbr", "demo-B_Silkscreen.gbr", "demo-Edge_Cuts.gbr", "demo-PTH.drl", "demo-NPTH.drl", "demo-job.gbrjob"] {
        assert!(f.contains_key(n), "missing {n} in {names:?}");
    }
    let cu = &f["demo-F_Cu.gbr"];
    for h in ["%FSLAX46Y46*%", "%MOMM*%", "%TF.FileFunction,Copper,L1,Top*%", "%TF.FilePolarity,Positive*%", "%TF.GenerationSoftware,CopperCraft,", "M02*"] {
        assert!(cu.contains(h), "F_Cu lacks {h}");
    }
    assert!(f["demo-B_Cu.gbr"].contains("Copper,L2,Bot"));
    assert!(f["demo-Edge_Cuts.gbr"].contains("Profile,NP"));
    assert!(f["demo-F_Mask.gbr"].contains("Soldermask,Top") && f["demo-F_Mask.gbr"].contains("Negative"));
    let job = serde_json::from_str::<serde_json::Value>(&f["demo-job.gbrjob"]).unwrap();
    // A dielectric with a Dk carries it into the job file, for the fab's impedance check.
    let mut b = board();
    b.stack.layers.push(coppercraft_model::pcb::StackLayer { layer: None, name: "Core".into(), kind: coppercraft_model::pcb::StackKind::Dielectric, thickness: 1_500_000, material: "FR-4".into(), dielectric_constant: Some(4.3), ply: None, altium: None });
    let f: HashMap<String, String> = render(&b, &Options::default()).into_iter().collect();
    let job2 = serde_json::from_str::<serde_json::Value>(&f["demo-job.gbrjob"]).unwrap();
    let dk = |j: &serde_json::Value| j["MaterialStackup"].as_array().unwrap().iter().find_map(|l| l["DielectricConstant"].as_f64());
    assert_eq!(dk(&job2), Some(4.3), "{job}");
}

/// The job file gives every layer its full X2 function, so a mill knows top, inner, bottom, mask and paste apart.
#[test]
fn the_job_file_names_each_layers_full_function() {
    let mut b = board();
    b.stack.layers = (0..4)
        .map(|i| StackLayer { layer: Some(Layer::Copper(i)), name: format!("L{}", i + 1), kind: StackKind::Signal, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None })
        .collect();
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    let job: serde_json::Value = serde_json::from_str(&f["demo-job.gbrjob"]).unwrap();
    let function = |path: &str| job["FilesAttributes"].as_array().unwrap().iter().find(|x| x["Path"] == path).unwrap()["FileFunction"].as_str().unwrap().to_string();
    for (path, want) in [
        ("demo-F_Cu.gbr", "Copper,L1,Top"),
        ("demo-In1_Cu.gbr", "Copper,L2,Inr"),
        ("demo-In2_Cu.gbr", "Copper,L3,Inr"),
        ("demo-B_Cu.gbr", "Copper,L4,Bot"),
        ("demo-F_Mask.gbr", "Soldermask,Top"),
        ("demo-B_Mask.gbr", "Soldermask,Bot"),
        ("demo-F_Paste.gbr", "Paste,Top"),
        ("demo-B_Paste.gbr", "Paste,Bot"),
        ("demo-F_Silkscreen.gbr", "Legend,Top"),
        ("demo-B_Silkscreen.gbr", "Legend,Bot"),
        ("demo-Edge_Cuts.gbr", "Profile,NP"),
        ("demo-PTH.drl", "Plated,1,4,PTH,Drill"),
    ] {
        assert_eq!(function(path), want, "{path}");
    }
}

#[test]
fn structure_is_valid_in_every_layer() {
    for (name, text) in files().iter().filter(|(n, _)| n.ends_with(".gbr")) {
        let p = parse(text);
        for u in &p.used {
            assert!(p.defs.contains_key(u), "{name}: {u} used but not defined");
        }
        assert_eq!(text.matches("G36*").count(), text.matches("G37*").count(), "{name}");
        for e in &p.ev {
            if let Ev::Region { pts, .. } = e {
                assert!(pts.len() >= 4 && pts.first() == pts.last(), "{name}: open region {pts:?}");
            }
        }
    }
}

#[test]
fn top_copper_geometry() {
    let f = files();
    let p = parse(&f["demo-F_Cu.gbr"]);
    // Track from (5,5) to (15,5) mm with a 0.25 round aperture.
    let t = p.ev.iter().find_map(|e| match e {
        Ev::Draw { ap, from, to } if *from == (5_000_000, 5_000_000) => Some((ap.clone(), *to)),
        _ => None,
    });
    let (ap, to) = t.expect("track");
    assert_eq!(to, (15_000_000, 5_000_000));
    assert_eq!(p.defs[&ap], "C,0.250000");
    // Arc from (23,10) to (20,13), counter-clockwise, centre offset (-3,0).
    assert!(p.ev.contains(&Ev::Arc { ap: ap.clone(), to: (20_000_000, 13_000_000), cw: false, i: -3_000_000, j: 0 }));
    // Via flashed on the top layer.
    let via = p.ev.iter().find(|e| matches!(e, Ev::Flash { x: 25_000_000, y: 15_000_000, .. })).expect("via");
    if let Ev::Flash { ap, .. } = via {
        assert_eq!(p.defs[ap], "C,0.800000");
    }
    // The 0603 pair rotated 90 degrees: pads at (10, 10 -+ 0.8), the 0.8 x 0.95 rectangle turned to 0.95 x 0.8.
    for y in [9_200_000, 10_800_000] {
        let fl = p.ev.iter().find(|e| matches!(e, Ev::Flash { x: 10_000_000, y: yy, .. } if *yy == y)).expect("0603 pad");
        if let Ev::Flash { ap, .. } = fl {
            assert_eq!(p.defs[ap], "R,0.950000X0.800000");
        }
    }
    // Through-hole pad on the top layer, and a region whose hole joins its outline by a cut-in:
    // one dark contour (3 + 3 hole points, the bridge's two ends and the way back, then closed).
    assert!(p.ev.iter().any(|e| matches!(e, Ev::Flash { x: 5_000_000, y: 15_000_000, .. })));
    let regions: Vec<_> = p.ev.iter().filter_map(|e| if let Ev::Region { pts, clear } = e { Some((pts.len(), *clear)) } else { None }).collect();
    assert_eq!(regions, vec![(10, false)]);
    assert!(matches!(p.ev[0], Ev::Region { clear: false, .. }));
    // Nothing from the bottom component lands on top.
    assert!(!p.ev.iter().any(|e| matches!(e, Ev::Flash { x: 19_000_000, .. })));
}

/// An arc whose ends are the same point is a full circle in a Gerber file.
#[test]
fn an_arc_too_short_to_have_two_ends_is_a_dot() {
    let mut b = board();
    let arc = |sweep| Arc { centre: pt(mm(20.0), mm(10.0)), radius: mm(5.0), start: 0.0, sweep };
    b.items = vec![item(Kind::Arc { layer: Layer::Copper(0), arc: arc(0.000_002), width: mm(0.25) }).into(), item(Kind::Arc { layer: Layer::Copper(0), arc: arc(360.0), width: mm(0.3) }).into()];
    b.components = vec![];
    let f: HashMap<String, String> = render(&b, &Options::default()).into_iter().collect();
    let p = parse(&f["demo-F_Cu.gbr"]);
    let at = (25_000_000, 10_000_000);
    assert!(matches!(&p.ev[..], [Ev::Draw { from, to, .. }, Ev::Arc { to: round, .. }] if (*from, *to, *round) == (at, at, at)), "{:?}", p.ev);
}

#[test]
fn bottom_component_is_mirrored_onto_bottom_copper() {
    let f = files();
    let b = parse(&f["demo-B_Cu.gbr"]);
    // Mirror about the component's Y axis: footprint x = +1 lands at 20 - 1 = 19.
    let fl = b.ev.iter().find(|e| matches!(e, Ev::Flash { x: 19_000_000, y: 5_000_000, .. })).expect("mirrored pad on B_Cu");
    if let Ev::Flash { ap, .. } = fl {
        assert_eq!(b.defs[ap], "R,1.000000X1.000000");
    }
    // The through pad and the via appear on both sides; the top-only 0603 does not.
    assert!(b.ev.iter().any(|e| matches!(e, Ev::Flash { x: 5_000_000, y: 15_000_000, .. })));
    assert!(b.ev.iter().any(|e| matches!(e, Ev::Flash { x: 25_000_000, y: 15_000_000, .. })));
    assert!(!b.ev.iter().any(|e| matches!(e, Ev::Flash { x: 10_000_000, .. })));
    // Its top overlay text goes to the bottom silkscreen, not the top one.
    let bs = parse(&f["demo-B_Silkscreen.gbr"]);
    assert!(bs.ev.iter().any(|e| matches!(e, Ev::Draw { from, .. } if from.0 <= 20_000_000 && from.1 >= 6_900_000)));
    let ts = parse(&f["demo-F_Silkscreen.gbr"]);
    assert!(!ts.ev.iter().any(|e| matches!(e, Ev::Draw { from, .. } if from.0 > 15_000_000)));
}

/// Altium lets a footprint have pads on the paste, mask, overlay and mechanical layers: windows
/// and marks drawn as pads. Each is its own shape on its own layer, with no expansion.
#[test]
fn pads_on_paste_mask_and_drawing_layers_are_plotted() {
    let marks = |x: f64| [Layer::TopPaste, Layer::TopSolder, Layer::TopOverlay, Layer::Mechanical(3)].map(|l| pad("0", pt(mm(x), 0), l, PadShape::Rect, pt(mm(0.6), mm(0.4)), None)).to_vec();
    let place = |x: f64, mirror| Placement { at: pt(mm(x), mm(5.0)), rotation: 0.0, mirror };
    let mut b = Board { name: "demo".into(), ..Default::default() };
    b.components = vec![comp("U1", place(10.0, false), marks(0.0)).into(), comp("U2", place(20.0, true), marks(1.0)).into()];
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    for (file, x) in [("F_Paste", 10.0), ("F_Mask", 10.0), ("F_Silkscreen", 10.0), ("B_Paste", 19.0), ("B_Mask", 19.0), ("B_Silkscreen", 19.0)] {
        let g = parse(&f[&format!("demo-{file}.gbr")]);
        let mut at: Vec<_> = g.ev.iter().filter_map(|e| if let Ev::Flash { ap, x, y } = e { Some((g.defs[ap].as_str(), *x, *y)) } else { None }).collect();
        at.dedup(); // the mask opening is cut from the silk it covers
        assert_eq!(at, [("R,0.600000X0.400000", mm(x), mm(5.0))], "{file}");
    }
    assert_eq!(parse(&f["demo-Mechanical_3.gbr"]).ev.len(), 2);
    assert!(parse(&f["demo-F_Cu.gbr"]).ev.is_empty(), "no copper");
}

#[test]
fn mask_paste_and_silk() {
    let f = files();
    let m = parse(&f["demo-F_Mask.gbr"]);
    // Pad openings grow by 0.05 mm a side; vias are tented.
    let fl = m.ev.iter().find(|e| matches!(e, Ev::Flash { x: 10_000_000, y: 9_200_000, .. })).expect("mask opening");
    if let Ev::Flash { ap, .. } = fl {
        assert_eq!(m.defs[ap], "R,1.050000X0.900000");
    }
    assert!(!m.ev.iter().any(|e| matches!(e, Ev::Flash { x: 25_000_000, .. })));
    // Paste has SMD pads only, not the through hole pad.
    let pa = parse(&f["demo-F_Paste.gbr"]);
    assert!(pa.ev.iter().any(|e| matches!(e, Ev::Flash { x: 10_000_000, y: 9_200_000, .. })));
    assert!(!pa.ev.iter().any(|e| matches!(e, Ev::Flash { x: 5_000_000, .. })));
    // Text strokes use the stroke width and sit near the anchor (3, 18) mm.
    let s = parse(&f["demo-F_Silkscreen.gbr"]);
    let d = s.ev.iter().find_map(|e| if let Ev::Draw { ap, from, .. } = e { Some((ap.clone(), *from)) } else { None }).expect("text");
    assert_eq!(s.defs[&d.0], "C,0.150000");
    assert!(d.1.0 >= 3_000_000 && d.1.1 >= 18_000_000 && d.1.1 <= 19_000_000);
}

#[test]
fn vias_left_bare_open_the_mask_and_tented_pads_close_it() {
    let sides = |top, bottom| Sides { top, bottom };
    let via = |x: f64, to: u8, open, expansion| item(Kind::Via(Via { at: pt(mm(x), mm(5.0)), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(to), mask: ViaMask { open, expansion, protection: None } }));
    let mut b = Board { name: "v".into(), ..Default::default() };
    b.stack.layers = (0..4).map(|i| StackLayer { layer: Some(Layer::Copper(i)), name: format!("L{}", i + 1), kind: StackKind::Signal, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None }).collect();
    b.items = [
        via(1.0, 3, sides(true, true), None),
        via(2.0, 3, sides(false, true), Some(mm(0.2))),
        // A blind via does not reach the bottom, and an expansion past the middle opens nothing.
        via(3.0, 1, sides(true, true), None),
        via(4.0, 3, sides(true, true), Some(-mm(1.0))),
    ].map(Into::into).into();
    let mut p = pad("1", pt(mm(5.0), mm(5.0)), Layer::MultiLayer, PadShape::Round, pt(mm(1.0), mm(1.0)), None);
    if let Kind::Pad(p) = &mut p.kind {
        p.expansion.tented = sides(true, false);
    }
    b.items.push(p.into());
    // A rule only for vias, and in a part on the bottom its top is the board's bottom.
    let mut r = Rule::new(RuleKind::SolderMaskExpansion, "m", 1);
    r.set("EXPANSION", "0.1mm");
    r.set_scope1("IsVia");
    b.rules.push(r);
    let mut c = (*board().components[0]).clone();
    c.placement = coppercraft_model::geom::BoardPlacement { at: pt(mm(10.0), 0), rotation: 0.0, mirror: true };
    c.footprint.items = vec![via(-4.0, 3, sides(true, false), None)];
    b.components.push(c.into());
    let c = collect::collect(&b, &Options::default());
    let holes = |s: usize| c.mask[s].iter().map(|q| if let crate::gbr::Prim::Flash(at, crate::gbr::Ap::C(d)) = q { (at.x as f64 / 1e6, *d) } else { panic!("{q:?}") }).collect::<Vec<_>>();
    assert_eq!(holes(0), [(1.0, mm(0.8)), (3.0, mm(0.8))]);
    assert_eq!(holes(1), [(1.0, mm(0.8)), (2.0, mm(1.0)), (5.0, mm(1.1)), (6.0, mm(0.8))]);
}

#[test]
fn mask_rule_overrides_default() {
    let mut b = board();
    let mut r = Rule::new(RuleKind::SolderMaskExpansion, "m", 1);
    r.set("EXPANSION", "0.1mm");
    b.rules.push(r);
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    assert!(f["demo-F_Mask.gbr"].contains("R,1.150000X1.000000"));
}

#[test]
fn a_pads_own_expansion_beats_the_board_rule() {
    // An exposed pad with no paste of its own (paste windows are separate fills) and a pad with
    // a wider mask opening.
    let mut b = Board { name: "e".into(), ..Default::default() };
    let mut ep = pad("EP", pt(mm(10.0), mm(10.0)), Layer::Copper(0), PadShape::Rect, pt(mm(2.0), mm(2.0)), None);
    let mut wide = pad("1", pt(mm(20.0), mm(10.0)), Layer::Copper(0), PadShape::Rect, pt(mm(1.0), mm(1.0)), None);
    if let Kind::Pad(p) = &mut ep.kind {
        p.expansion.paste = Some(-mm(2.0));
    }
    if let Kind::Pad(p) = &mut wide.kind {
        p.expansion.mask = Some(mm(0.2));
    }
    b.items.extend([ep.into(), wide.into()]);
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    let pa = parse(&f["e-F_Paste.gbr"]);
    assert!(!pa.ev.iter().any(|e| matches!(e, Ev::Flash { x: 10_000_000, .. })), "the exposed pad has no paste");
    assert!(pa.ev.iter().any(|e| matches!(e, Ev::Flash { x: 20_000_000, .. })));
    assert!(f["e-F_Mask.gbr"].contains("R,1.400000X1.400000"), "own mask expansion 0.2 mm a side");
}

#[test]
fn edge_cuts_and_drill() {
    let f = files();
    let e = parse(&f["demo-Edge_Cuts.gbr"]);
    assert_eq!(e.ev.len(), 4);
    assert!(e.ev.iter().all(|x| matches!(x, Ev::Draw { ap, .. } if e.defs[ap] == "C,0.100000")));
    assert!(e.ev.contains(&Ev::Draw { ap: e.ev.iter().find_map(|x| if let Ev::Draw { ap, .. } = x { Some(ap.clone()) } else { None }).unwrap(), from: (30_000_000, 0), to: (30_000_000, 20_000_000) }));
    let pth = &f["demo-PTH.drl"];
    assert!(pth.starts_with("M48") && pth.contains("METRIC") && pth.contains("T1C0.4\n") && pth.contains("T2C0.9\n"));
    // G90 sits in the header, before the % that ends it; the body starts with G05.
    let (head, body) = pth.split_once("\n%\n").unwrap();
    assert!(head.contains("\nG90\n") && !body.contains("G90") && body.starts_with("G05\n"), "{pth}");
    assert!(pth.contains("TF.FileFunction,Plated,1,2,PTH"), "{pth}");
    // The header carries the local date it was written, not "date unknown".
    let today = drill::local_stamp()[..10].to_string();
    assert!(today.len() == 10 && today.as_bytes()[4] == b'-' && today.as_bytes()[7] == b'-', "{today}");
    assert!(head.lines().nth(1).is_some_and(|l| l.starts_with(&format!("; DRILL file {{CopperCraft}} date {today}T"))), "{pth}");
    assert!(pth.contains("X25.0Y15.0") && pth.contains("X5.0Y15.0") && pth.trim_end().ends_with("M30"));
    assert!(!f["demo-NPTH.drl"].contains("\nX"));
}

#[test]
fn pads_with_no_width_or_height_draw_no_copper_mask_or_paste() {
    let mut b = Board { name: "z".into(), ..Default::default() };
    b.items = vec![
        pad("0", pt(mm(1.0), mm(1.0)), Layer::Copper(0), PadShape::Rect, pt(0, 0), None),
        pad("1", pt(mm(2.0), mm(2.0)), Layer::Copper(0), PadShape::RoundRect(25), pt(0, mm(1.0)), None),
        pad("2", pt(mm(3.0), mm(3.0)), Layer::MultiLayer, PadShape::Round, pt(mm(1.0), 0), None),
    ].into_iter().map(Into::into).collect();
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    for n in ["z-F_Cu.gbr", "z-B_Cu.gbr", "z-F_Mask.gbr", "z-B_Mask.gbr", "z-F_Paste.gbr", "z-B_Paste.gbr"] {
        assert!(parse(&f[n]).ev.is_empty(), "{n}: {}", f[n]);
    }
    // A non-plated slot that is the whole pad still opens the mask over the slot.
    let hole = Some(Hole { diameter: mm(1.0), slot: Some(mm(3.0)), plated: false });
    b.items = vec![pad("SL", pt(mm(4.0), mm(4.0)), Layer::MultiLayer, PadShape::Round, pt(0, 0), hole)].into_iter().map(Into::into).collect();
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    assert!(f["z-F_Mask.gbr"].contains("O,3.100000X1.100000") && parse(&f["z-F_Cu.gbr"]).ev.is_empty(), "{}", f["z-F_Mask.gbr"]);
}

#[test]
fn a_non_plated_slot_with_no_ring_has_no_copper() {
    let mut b = board();
    b.components.clear();
    let hole = Some(Hole { diameter: mm(1.0), slot: Some(mm(3.0)), plated: false });
    let mut run = |size: Point| {
        b.items = vec![pad("MH", pt(mm(5.0), mm(5.0)), Layer::MultiLayer, PadShape::Round, size, hole.clone())].into_iter().map(Into::into).collect::<Vec<_>>();
        render(&b, &Options::default()).into_iter().collect::<HashMap<_, _>>()
    };
    // The pad is the size of the slot, or only of its width: no ring either way.
    for size in [pt(mm(3.0), mm(1.0)), pt(mm(1.0), mm(1.0))] {
        let f = run(size);
        assert!(parse(&f["demo-F_Cu.gbr"]).ev.is_empty() && parse(&f["demo-B_Cu.gbr"]).ev.is_empty(), "{size:?}");
        // The mask opening covers the whole slot.
        assert!(f["demo-F_Mask.gbr"].contains("O,3.100000X1.100000"), "{}", f["demo-F_Mask.gbr"]);
    }
    // A ring in either direction is copper.
    for size in [pt(mm(4.0), mm(1.0)), pt(mm(3.0), mm(2.0))] {
        assert_eq!(parse(&run(size)["demo-F_Cu.gbr"]).ev.len(), 1, "{size:?}");
    }
}

#[test]
fn slots_rotated_pads_and_roundrects() {
    let mut b = Board { name: "s".into(), ..Default::default() };
    let hole = Hole { diameter: mm(1.0), slot: Some(mm(3.0)), plated: false };
    b.items.push(pad("1", pt(mm(10.0), mm(10.0)), Layer::MultiLayer, PadShape::Round, pt(mm(2.0), mm(2.0)), Some(hole)).into());
    b.items.push(item(Kind::Pad(Pad { angle: 45.0, ..match &pad("2", pt(mm(20.0), mm(10.0)), Layer::Copper(0), PadShape::Rect, pt(mm(2.0), mm(1.0)), None).kind {
        Kind::Pad(p) => p.clone(),
        _ => unreachable!(),
    } })).into());
    b.items.push(pad("3", pt(mm(30.0), mm(10.0)), Layer::Copper(0), PadShape::RoundRect(50), pt(mm(2.0), mm(1.0)), None).into());
    b.items.push(pad("4", pt(mm(40.0), mm(10.0)), Layer::Copper(0), PadShape::Octagon, pt(mm(2.0), mm(2.0)), None).into());
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    assert!(f["s-NPTH.drl"].contains("G00X9.0Y10.0\nM15\nG01X11.0Y10.0\nM16\nG05\n"), "routed slot");
    assert!(!f["s-NPTH.drl"].contains("G85"));
    // And it reads back as the same slot.
    let back = crate::read::read_text("s-NPTH.drl", &f["s-NPTH.drl"]);
    assert!(back.objs.iter().any(|o| matches!(&o.geom, crate::read::Geom::Stroke { pts, .. } if pts.len() == 2 && pts[0].x == 9_000_000 && pts[1].x == 11_000_000)), "slot read back");
    let cu = &f["s-F_Cu.gbr"];
    let p = parse(cu);
    assert!(cu.contains("%AMRR"), "round rect macro");
    assert!(p.ev.iter().any(|e| matches!(e, Ev::Flash { x: 30_000_000, .. })));
    let regions: Vec<_> = p.ev.iter().filter(|e| matches!(e, Ev::Region { .. })).collect();
    assert_eq!(regions.len(), 2);
    for r in regions {
        if let Ev::Region { pts, .. } = r {
            assert_eq!(pts.first(), pts.last());
        }
    }
}

#[test]
fn export_writes_files() {
    let dir = std::env::temp_dir().join(format!("coppercraft-gerber-test-{}", std::process::id()));
    let paths = export(&board(), &dir, &Options::default()).unwrap();
    assert_eq!(paths.len(), 12);
    assert!(paths.iter().all(|p| p.exists()));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Writes the demo board for visual inspection: `COPPERCRAFT_GERBER_OUT=/some/dir cargo test`.
#[test]
fn dump_demo_for_inspection() {
    if let Some(dir) = std::env::var_os("COPPERCRAFT_GERBER_OUT") {
        export(&board(), std::path::Path::new(&dir), &Options::default()).unwrap();
    }
}

#[test]
fn upside_down_silk_text_is_turned_upright() {
    let silk = |angle: f64, placement: Option<Placement>| {
        let t = item(Kind::Text(Text { layer: Layer::TopOverlay, at: pt(0, 0), text: "R1".into(), height: mm(1.0), width: None, stroke: mm(0.15), angle, mirror: false, font: Default::default(), text_box: None, on_baseline: false }));
        let b = match placement {
            None => Board { items: vec![t].into_iter().map(Into::into).collect::<Vec<_>>(), ..Default::default() },
            Some(pl) => Board { components: vec![comp("R1", pl, vec![t])].into_iter().map(Into::into).collect::<Vec<_>>(), ..Default::default() },
        };
        let c = collect::collect(&b, &Options::default());
        let side = if placement.is_some_and(|p| p.mirror) { 1 } else { 0 };
        c.silk[side].iter().filter_map(|p| if let gbr::Prim::Draw(a, b, _) = p { Some((*a, *b)) } else { None }).collect::<Vec<_>>()
    };
    let up = silk(0.0, None);
    let r: coppercraft_geom::Rect = up.iter().flat_map(|(a, b)| [*a, *b]).collect();
    // At 180 degrees the strokes are the upright ones, turned about the text's centre: the same
    // glyphs, moved back by the box size, instead of the glyphs rotated upside down.
    let turned = silk(180.0, None);
    assert_eq!(turned, up.iter().map(|(a, b)| (*a - r.max - r.min, *b - r.max - r.min)).collect::<Vec<_>>());
    // A footprint rotated 180 does the same; one at 90 stays as it is (reads bottom to top).
    let placed = silk(0.0, Some(Placement { at: Point::ZERO, rotation: 180.0, mirror: false }));
    assert_eq!(placed, turned);
    assert_eq!(silk(90.0, None), up.iter().map(|(a, b)| (a.rotated(90.0), b.rotated(90.0))).collect::<Vec<_>>());
    // On the bottom, seen from below, a mirrored footprint at 0 reads normally and is left alone.
    let bottom = silk(0.0, Some(Placement { at: Point::ZERO, rotation: 0.0, mirror: true }));
    assert_eq!(bottom, up.iter().map(|(a, b)| (pt(-a.x, a.y), pt(-b.x, b.y))).collect::<Vec<_>>());
}

#[test]
fn copper_carries_x2_net_pad_and_function_attributes() {
    let mut b = board();
    b.nets = vec![Net { name: "VBUS,5V".into() }, Net { name: "GND".into() }];
    b.items[0].net = Some(NetId(1));
    if let Kind::Pad(p) = &mut b.components[0].footprint.items[0].kind {
        p.net = Some(NetId(0));
    }
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    let top = &f["demo-F_Cu.gbr"];
    // The comma in the net name is escaped; pads name their component and pin.
    for want in ["%TO.N,VBUS\\u002C5V*%", "%TO.P,R1,1*%", "%TO.C,R1*%", "%TO.N,GND*%", "%TA.AperFunction,SMDPad,CuDef*%", "%TA.AperFunction,Conductor*%", "%TA.AperFunction,ViaPad*%", "%TD*%"] {
        assert!(top.contains(want), "missing {want}");
    }
    // Every aperture function is set just before its definition and cleared after.
    assert_eq!(top.matches("%TA.AperFunction").count(), top.matches("%TD.AperFunction*%").count());
    assert!(f["demo-Edge_Cuts.gbr"].contains("%TA.AperFunction,Profile*%"));
    assert!(!f["demo-F_Silkscreen.gbr"].contains("%TO."));
}

#[test]
fn non_plated_hole_has_no_copper_and_goes_in_the_npth_file() {
    let mut b = board();
    let hole = |plated| Some(Hole { diameter: mm(3.2), slot: None, plated });
    b.items = vec![pad("MH", pt(mm(3.0), mm(3.0)), Layer::MultiLayer, PadShape::Round, pt(mm(3.2), mm(3.2)), hole(false))].into_iter().map(Into::into).collect::<Vec<_>>();
    b.components.clear();
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    assert!(parse(&f["demo-F_Cu.gbr"]).ev.is_empty() && parse(&f["demo-B_Cu.gbr"]).ev.is_empty());
    assert!(parse(&f["demo-F_Paste.gbr"]).ev.is_empty());
    assert_eq!(parse(&f["demo-F_Mask.gbr"]).ev.len(), 1);
    assert!(f["demo-NPTH.drl"].contains("T1C3.2") && f["demo-NPTH.drl"].contains("X3.0Y3.0"));
    assert!(!f["demo-PTH.drl"].contains("X3.0Y3.0"));
    // A plated one with a pad has copper on both sides, as a washer pad.
    b.items = vec![pad("MH", pt(mm(3.0), mm(3.0)), Layer::MultiLayer, PadShape::Round, pt(mm(6.0), mm(6.0)), hole(true))].into_iter().map(Into::into).collect::<Vec<_>>();
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    assert_eq!(parse(&f["demo-B_Cu.gbr"]).ev.len(), 1);
    assert!(f["demo-F_Cu.gbr"].contains("AperFunction,WasherPad") && f["demo-PTH.drl"].contains("T1C3.2"));
}

#[test]
fn free_text_reaches_silk_and_copper() {
    let mut b = board();
    b.items = vec![
        item(Kind::Text(Text { layer: Layer::BottomOverlay, at: pt(mm(5.0), mm(5.0)), text: "REV A".into(), height: mm(1.0), width: None, stroke: mm(0.15), angle: 0.0, mirror: true, font: Default::default(), text_box: None, on_baseline: false })),
        item(Kind::Text(Text { layer: Layer::Copper(0), at: pt(mm(5.0), mm(8.0)), text: "CU".into(), height: mm(1.0), width: None, stroke: mm(0.15), angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false })),
    ].into_iter().map(Into::into).collect::<Vec<_>>();
    b.components.clear();
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    assert!(parse(&f["demo-B_Silkscreen.gbr"]).ev.len() > 5);
    assert!(parse(&f["demo-F_Cu.gbr"]).ev.len() > 3 && f["demo-F_Cu.gbr"].contains("NonConductor"));
}

#[test]
fn silk_over_a_pad_is_cleared_and_warned_about() {
    let mut b = board();
    let silk = |y: f64| item(Kind::Track { layer: Layer::TopOverlay, a: pt(mm(-2.0), mm(y)), b: pt(mm(2.0), mm(y)), width: mm(0.15) });
    let p = Placement { at: pt(mm(10.0), mm(10.0)), rotation: 0.0, mirror: false };
    b.components = vec![comp("R9", p, vec![pad("1", pt(0, 0), Layer::Copper(0), PadShape::Rect, pt(mm(1.0), mm(1.0)), None), silk(0.0)])].into_iter().map(Into::into).collect::<Vec<_>>();
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    assert!(f["demo-F_Silkscreen.gbr"].contains("%LPC*%"));
    let w = silk_warnings(&b, &Options::default());
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(w[0].contains("1 top") && w[0].contains("(1 over pads)"), "{w:?}");
    // Silk well clear of the pad is left alone.
    b.components[0].footprint.items[1] = silk(2.0);
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    assert!(!f["demo-F_Silkscreen.gbr"].contains("%LPC*%") && silk_warnings(&b, &Options::default()).is_empty());
}

/// A board that keeps silk over mask openings plots it there, warns of no clip and lists no cuts.
#[test]
fn silk_over_mask_is_not_cut_when_the_board_says_so() {
    let mut b = board();
    let silk = |y: f64| item(Kind::Track { layer: Layer::TopOverlay, a: pt(mm(-2.0), mm(y)), b: pt(mm(2.0), mm(y)), width: mm(0.15) });
    let p = Placement { at: pt(mm(10.0), mm(10.0)), rotation: 0.0, mirror: false };
    b.components = vec![comp("R9", p, vec![pad("1", pt(0, 0), Layer::Copper(0), PadShape::Rect, pt(mm(1.0), mm(1.0)), None), silk(0.0)])].into_iter().map(Into::into).collect::<Vec<_>>();
    b.silk_over_mask = true;
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    assert!(!f["demo-F_Silkscreen.gbr"].contains("%LPC*%"));
    assert!(silk_cuts(&b, &Options::default()).is_empty());
    assert!(silk_warnings(&b, &Options::default()).is_empty());
    b.silk_over_mask = false;
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    assert!(f["demo-F_Silkscreen.gbr"].contains("%LPC*%"));
    assert!(!silk_cuts(&b, &Options::default()).is_empty());
}

/// Vias are not called pads, a stroke over both counts for each, and every stroke is listed where
/// it is cut, with what drew it.
#[test]
fn silk_cuts_say_what_opened_the_mask_and_where() {
    let mut b = board();
    let line = |id: u64, x0: f64, x1: f64, y: f64| Item { id: Id(id), ..item(Kind::Track { layer: Layer::TopOverlay, a: pt(mm(x0), mm(y)), b: pt(mm(x1), mm(y)), width: mm(0.1) }) };
    let via = |x: f64, y: f64| item(Kind::Via(Via { at: pt(mm(x), mm(y)), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: ViaMask { open: Sides { top: true, bottom: true }, ..Default::default() } }));
    let at = Placement { at: pt(mm(10.0), mm(10.0)), rotation: 0.0, mirror: false };
    b.components = vec![comp("R9", at, vec![pad("1", pt(0, 0), Layer::Copper(0), PadShape::Rect, pt(mm(1.0), mm(1.0)), None), line(71, -1.0, 1.0, 0.0)]).into()];
    b.items = vec![via(14.0, 10.0), via(5.0, 5.0), line(72, 9.0, 15.0, 10.2), line(73, 4.0, 6.0, 5.0), line(74, 4.0, 6.0, 15.0)].into_iter().map(Into::into).collect();
    let cuts = silk_cuts(&b, &Options::default());
    let mut got: Vec<_> = cuts.iter().map(|c| (c.item.0, c.part, c.over.clone())).collect();
    got.sort();
    assert_eq!(got, [(71, Some(0), vec![Opener::Pad]), (72, None, vec![Opener::Pad, Opener::Via]), (73, None, vec![Opener::Via])]);
    assert!(cuts.iter().any(|c| c.item.0 == 73 && c.at == pt(mm(5.0), mm(5.0))));
    let w = silk_warnings(&b, &Options::default());
    assert!(w.len() == 1 && w[0].contains("3 top") && w[0].contains("(2 over pads, 2 over vias)") && !w[0].contains("pcb.drc"), "{w:?}");
}

#[test]
fn via_protection_gets_its_own_tool_and_attribute() {
    let via = |x: f64, protection: Option<ViaProtection>| {
        item(Kind::Via(Via { at: pt(mm(x), mm(5.0)), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: ViaMask { protection, ..Default::default() } }))
    };
    let mut b = board();
    b.items = vec![via(8.0, None), via(10.0, Some(ViaProtection::VII))].into_iter().map(Into::into).collect();
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    let drl = &f["demo-PTH.drl"];
    assert!(drl.contains("T1C0.3\n") && drl.contains("; #@! TA.AperFunction,Plated,PTH,ViaDrill,VII\nT2C0.3\n; #@! TD.AperFunction\n"), "{drl}");
    assert_eq!(drl.matches("AperFunction").count(), 2, "{drl}");
    // The comment lines are skipped and both holes read back.
    let back = crate::read::read_text("demo-PTH.drl", drl);
    let mut holes: Vec<(Coord, Coord)> = back
        .objs
        .iter()
        .filter_map(|o| match &o.geom {
            crate::read::Geom::Disc { at, d } if *d == mm(0.3) => Some((at.x, at.y)),
            _ => None,
        })
        .collect();
    holes.sort();
    assert_eq!(holes, [(mm(8.0), mm(5.0)), (mm(10.0), mm(5.0))]);
    assert_eq!(back.skipped, 0);

    b.items = vec![via(8.0, Some(ViaProtection::VIb)).into()];
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    assert!(f["demo-PTH.drl"].contains("ViaDrill,VI\n"), "the format has no VIa or VIb");

    let f: HashMap<_, _> = render(&board(), &Options::default()).into_iter().collect();
    assert!(f.iter().filter(|(n, _)| n.ends_with(".drl")).all(|(_, t)| !t.contains("AperFunction")));
}

#[test]
fn silk_inside_a_hole_of_a_mask_opening_is_kept() {
    let mut b = board();
    let square = |r: f64| vec![pt(mm(10.0 - r), mm(10.0 - r)), pt(mm(10.0 + r), mm(10.0 - r)), pt(mm(10.0 + r), mm(10.0 + r)), pt(mm(10.0 - r), mm(10.0 + r))];
    let ring = Polygon { outline: square(4.0), holes: vec![square(2.0)] };
    b.components.clear();
    b.items = vec![
        item(Kind::Region { layer: Layer::TopSolder, polygon: ring, kind: RegionKind::Copper }).into(),
        item(Kind::Track { layer: Layer::TopOverlay, a: pt(mm(4.0), mm(10.0)), b: pt(mm(16.0), mm(10.0)), width: mm(0.2) }).into(),
    ];
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    let silk = read::read_text("demo-F_Silkscreen.gbr", &f["demo-F_Silkscreen.gbr"]);
    let dark = |x: f64| silk.dark_at(pt(mm(x), mm(10.0)));
    // Outside the opening, over it, and on the mask left inside it.
    assert_eq!([dark(5.0), dark(7.0), dark(10.0), dark(13.0), dark(15.0)], [true, false, true, false, true]);
}

#[test]
fn silk_inside_a_hole_of_a_mask_opening_is_not_cut() {
    let mut b = board();
    let square = |r: f64| vec![pt(mm(10.0 - r), mm(10.0 - r)), pt(mm(10.0 + r), mm(10.0 - r)), pt(mm(10.0 + r), mm(10.0 + r)), pt(mm(10.0 - r), mm(10.0 + r))];
    let ring = Polygon { outline: square(4.0), holes: vec![square(2.0)] };
    b.components.clear();
    b.items = vec![
        item(Kind::Region { layer: Layer::TopSolder, polygon: ring, kind: RegionKind::Copper }).into(),
        item(Kind::Track { layer: Layer::TopOverlay, a: pt(mm(9.0), mm(10.0)), b: pt(mm(11.0), mm(10.0)), width: mm(0.2) }).into(),
    ];
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    assert!(silk_cuts(&b, &Options::default()).is_empty());
    assert!(silk_warnings(&b, &Options::default()).is_empty());
    assert!(!f["demo-F_Silkscreen.gbr"].contains("%LPC*%"));
}

#[test]
fn mechanical_layers_in_use_are_plotted_unless_left_out() {
    let mut b = board();
    let track = |layer, y| item(Kind::Track { layer, a: pt(0, mm(y)), b: pt(mm(5.0), mm(y)), width: mm(0.1) });
    b.items.push(track(Layer::Mechanical(1), 1.0).into());
    b.items.push(item(Kind::Text(Text { layer: Layer::Mechanical(1), at: pt(0, mm(2.0)), text: "25.00 MM".into(), height: mm(1.0), width: None, stroke: mm(0.1), angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false })).into());
    b.items.push(track(Layer::VSCORE, 3.0).into());
    b.items.push(track(Layer::OUTLINE_MARKS, 4.0).into());
    b.items.push(track(Layer::COURTYARD, 5.0).into());
    b.items.push(track(Layer::Mechanical(13), 6.0).into());
    // Altium's "Used On": every mechanical layer with something on it gets its own file, but for
    // the courtyards and the assembly drawing, which a fab does not build.
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    let m1 = &f["demo-Mechanical_1.gbr"];
    assert!(m1.contains("%TF.FileFunction,Other,Mechanical 1*%"), "{m1}");
    assert!(parse(m1).ev.len() > 5, "the line and the dimension text's strokes");
    assert!(f.contains_key("demo-V_Score.gbr") && f["demo-job.gbrjob"].contains("demo-Mechanical_1.gbr"));
    // Mechanical 10 (outline marks) stays in the profile; unused layers get no file.
    assert!(!f.contains_key("demo-Mechanical_10.gbr") && !f.contains_key("demo-Mechanical_2.gbr"));
    assert!(!f.contains_key("demo-Mechanical_15.gbr") && !f.contains_key("demo-Mechanical_13.gbr") && !f["demo-job.gbrjob"].contains("Mechanical_15"));
    // A list plots only those layers, courtyards too when asked for.
    let f: HashMap<_, _> = render(&b, &Options { mechanical: Some(vec![9, 15]), ..Options::default() }).into_iter().collect();
    assert!(!f.contains_key("demo-Mechanical_1.gbr") && f.contains_key("demo-V_Score.gbr") && f.contains_key("demo-Mechanical_15.gbr"));
}

#[test]
fn a_bottom_parts_courtyard_is_on_the_bottom_courtyard_layer_and_left_out_of_the_plot() {
    let mut b = board();
    let line = item(Kind::Track { layer: Layer::COURTYARD, a: pt(mm(-1.0), 0), b: pt(mm(1.0), 0), width: mm(0.05) });
    let p = Placement { at: pt(mm(10.0), mm(10.0)), rotation: 0.0, mirror: true };
    b.components = vec![comp("C1", p, vec![line]).into()];
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    assert!(!f.contains_key("demo-Mechanical_15.gbr") && !f.contains_key("demo-Mechanical_16.gbr"));
    let f: HashMap<_, _> = render(&b, &Options { mechanical: Some(vec![15, 16]), ..Options::default() }).into_iter().collect();
    assert!(!f.contains_key("demo-Mechanical_15.gbr") && f.contains_key("demo-Mechanical_16.gbr"));
    // A board that pairs other layers flips the part to those.
    let mut other = b.clone();
    other.layer_pairs = vec![(2, 15)];
    let f: HashMap<_, _> = render(&other, &Options::default()).into_iter().collect();
    assert!(f.contains_key("demo-Mechanical_2.gbr") && !f.contains_key("demo-Mechanical_16.gbr"));
    // A board that draws fab notes of its own on Mechanical 16 keeps that layer in the plot.
    b.items.push(item(Kind::Track { layer: Layer::BOTTOM_COURTYARD, a: pt(0, 0), b: pt(mm(5.0), 0), width: mm(0.1) }).into());
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    assert!(!f.contains_key("demo-Mechanical_15.gbr") && f.contains_key("demo-Mechanical_16.gbr"));
    let f: HashMap<_, _> = render(&b, &Options { mechanical: Some(vec![]), ..Options::default() }).into_iter().collect();
    assert!(!f.contains_key("demo-Mechanical_16.gbr"), "an explicit list wins");
}

#[test]
fn a_region_hole_erases_nothing_drawn_before_it() {
    // A pour-like square with a hole, drawn after a smaller copper island inside that hole: the
    // island must survive (clear polarity for the hole would erase it).
    let sq = |c: Point, h: Coord| vec![pt(c.x - h, c.y - h), pt(c.x + h, c.y - h), pt(c.x + h, c.y + h), pt(c.x - h, c.y + h)];
    let c = pt(mm(10.0), mm(10.0));
    let mut b = Board { name: "h".into(), ..Default::default() };
    b.items.push(item(Kind::Region { layer: Layer::Copper(0), polygon: Polygon::new(sq(c, mm(1.0))), kind: RegionKind::Copper }).into());
    let holes = vec![sq(c, mm(2.0)), sq(pt(mm(4.0), mm(4.0)), mm(0.5)), sq(pt(mm(16.0), mm(10.0)), mm(0.5))];
    b.items.push(item(Kind::Region { layer: Layer::Copper(0), polygon: Polygon { outline: sq(c, mm(8.0)), holes }, kind: RegionKind::Copper }).into());
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    let cu = &f["h-F_Cu.gbr"];
    assert!(!cu.contains("%LPC*%"), "holes are cut-ins, not clear polarity");
    let l = crate::read::read_text("h-F_Cu.gbr", cu);
    for (p, want) in [(c, true), (pt(mm(11.5), mm(10.0)), false), (pt(mm(13.0), mm(10.0)), true), (pt(mm(4.0), mm(4.0)), false), (pt(mm(16.0), mm(10.0)), false), (pt(mm(17.0), mm(10.0)), true), (pt(mm(3.0), mm(17.0)), true), (pt(mm(19.0), mm(10.0)), false)] {
        assert_eq!(l.dark_at(p), want, "{p:?}");
    }
}

#[test]
fn truetype_text_plots_as_filled_regions_with_its_counters_cut_in() {
    let mut b = board();
    let font = TextFont::TrueType { family: "Inter".into(), bold: false, italic: false };
    let t = Text { layer: Layer::TopOverlay, at: pt(mm(5.0), mm(5.0)), text: "Bg8".into(), height: mm(2.0), width: None, stroke: mm(0.15), angle: 0.0, mirror: false, font, text_box: None, on_baseline: false };
    b.items = vec![item(Kind::Text(t.clone()))].into_iter().map(Into::into).collect::<Vec<_>>();
    b.components.clear();
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    let silk = read::read_text("demo-F_Silkscreen.gbr", &f["demo-F_Silkscreen.gbr"]);
    let polys: Vec<&Vec<Point>> = silk.objs.iter().filter_map(|o| if let read::Geom::Poly(p) = &o.geom { Some(p) } else { None }).collect();
    assert_eq!(polys.len(), 3, "one region per glyph, counters joined by cut-ins");
    assert!(silk.objs.iter().all(|o| !o.clear && !matches!(o.geom, read::Geom::Stroke { .. })), "filled, no strokes and no clear polarity");
    // The regions cover what the outlines cover (holes subtracted), to a fraction of a percent.
    let area = |r: &[Point]| (0..r.len()).map(|i| { let (p, q) = (r[i], r[(i + 1) % r.len()]); p.x as f64 * q.y as f64 - q.x as f64 * p.y as f64 }).sum::<f64>().abs() / 2.0;
    let plotted: f64 = polys.iter().map(|p| area(p)).sum();
    let want: f64 = font::board_outline(&t).iter().map(|g| area(&g.outline) - g.holes.iter().map(|h| area(h)).sum::<f64>()).sum();
    assert!(want > 0.0 && (plotted - want).abs() / want < 0.01, "plotted {plotted} want {want}");
    // The cell is 2 mm from the anchor up: the g's descender sits on y = 5 mm.
    let r: coppercraft_geom::Rect = polys.iter().flat_map(|p| p.iter().copied()).collect();
    assert!(r.min.y >= mm(4.99) && r.min.y < mm(5.1) && r.max.y <= mm(7.01) && r.min.x >= mm(5.0), "{r:?}");
}

/// A blind via drills only its own layers: its hole goes in a file of its own, not with the through holes.
#[test]
fn blind_and_buried_vias_get_their_own_drill_files() {
    let mut b = board();
    let cu = |i: u8| StackLayer { layer: Some(Layer::Copper(i)), name: format!("L{}", i + 1), kind: StackKind::Signal, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
    b.stack.layers = [0, 2, 3, 1].into_iter().map(cu).collect();
    let via = |x: f64, from: u8, to: u8| Kind::Via(Via { at: pt(mm(x), mm(3.0)), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(from), to: Layer::Copper(to), mask: Default::default() });
    let drills = |b: &Board| -> HashMap<String, String> { render(b, &Options::default()).into_iter().filter(|(n, _)| n.ends_with(".drl") || n.ends_with(".gbrjob")).collect() };
    let names = |f: &HashMap<String, String>| { let mut n: Vec<String> = f.keys().cloned().collect(); n.sort(); n };
    let through = drills(&b);
    assert_eq!(names(&through), ["demo-NPTH.drl", "demo-PTH.drl", "demo-job.gbrjob"]);

    b.items.push(item(via(8.0, 0, 2)).into());
    b.items.push(item(via(9.0, 2, 3)).into());
    let f = drills(&b);
    assert_eq!(names(&f), ["demo-L1-L2.drl", "demo-L2-L3.drl", "demo-NPTH.drl", "demo-PTH.drl", "demo-job.gbrjob"]);
    let pth = &f["demo-PTH.drl"];
    assert!(pth.contains("X25.0Y15.0") && !pth.contains("X8.0Y3.0") && !pth.contains("X9.0Y3.0"), "{pth}");
    for (name, function, hole) in [("demo-L1-L2.drl", "Plated,1,2,Blind", "X8.0Y3.0"), ("demo-L2-L3.drl", "Plated,2,3,Buried", "X9.0Y3.0")] {
        assert!(f[name].contains(&format!("TF.FileFunction,{function}\n")) && f[name].contains(hole), "{}", f[name]);
        assert!(f["demo-job.gbrjob"].contains(&format!("{function},Drill")) && f["demo-job.gbrjob"].contains(name));
    }
}

#[test]
fn a_blind_via_in_a_bottom_part_is_drilled_from_the_bottom() {
    let mut b = board();
    b.stack.layers = (0..4).map(|i| StackLayer { name: format!("L{i}"), kind: StackKind::Signal, layer: Some(Layer::Copper(i)), thickness: 35_000, dielectric_constant: None, material: String::new(), ply: None, altium: None }).collect();
    let via = item(Kind::Via(Via { at: pt(0, 0), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }));
    b.items.clear();
    b.components = vec![comp("U1", Placement { at: pt(mm(10.0), mm(10.0)), rotation: 0.0, mirror: true }, vec![via]).into()];
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    assert!(f.keys().any(|k| k.contains("-L3-L4")) && !f.keys().any(|k| k.contains("-L1-L2")), "{:?}", f.keys());
    let on: Vec<bool> = ["F_Cu", "In1_Cu", "In2_Cu", "B_Cu"].iter().map(|l| !parse(&f[&format!("demo-{l}.gbr")]).ev.is_empty()).collect();
    assert_eq!(on, [false, false, true, true]);
    let w = blind_warning(&b).unwrap();
    assert!(w.contains("L3-L4") && !w.contains("import it again"), "{w}");
    // An older import kept the board's layers there.
    b.imported = VIA_REV - 1;
    assert!(blind_warning(&b).unwrap().contains("import it again"));
    let keepouts = |b: &Board| fab_warnings(b).iter().any(|w| w.contains("read keepouts on copper layers as copper"));
    assert!(keepouts(&b));
    b.imported = coppercraft_model::pcb::KEEPOUT_REV;
    assert!(!keepouts(&b));
    // Inner copper could be read wrongly until later; the ones above are told to import again anyway.
    let pads = |b: &Board| fab_warnings(b).iter().any(|w| w.contains("mostly on inner layers: import it again"));
    for (rev, says) in [(0, false), (VIA_REV, false), (MASK_REV, true), (PADS_REV - 1, true), (PADS_REV, false)] {
        b.imported = rev;
        assert_eq!(pads(&b), says, "{rev}");
        assert_eq!(fab_warnings(&b).iter().any(|w| w.contains("import it again")), (1..PADS_REV).contains(&rev), "{rev}");
    }
}

/// A panel is not imported itself: it says which of its boards an older import may have read wrongly.
#[test]
fn a_panel_names_its_boards_from_an_older_import() {
    use coppercraft_model::panel::flatten;
    let says = |revs: &[(&str, u32)]| {
        let mut p = coppercraft_model::Project::new("P");
        let array = |name: &str| EmbeddedBoard { id: Id(900), child: name.into(), at: pt(0, 0), rows: 2, cols: 2, spacing: pt(mm(60.0), mm(40.0)), rotation: 0.0, mirror: false };
        let arrays = revs.iter().map(|r| array(r.0)).collect();
        p.boards = revs.iter().map(|&(name, imported)| Board { name: name.into(), imported, ..board() }.into()).collect();
        p.boards.push(Board { name: "Panel".into(), stack: board().stack, arrays, ..Default::default() }.into());
        fab_warnings(&flatten(&p, revs.len()).unwrap()).into_iter().filter(|w| w.contains("import it again")).collect::<Vec<_>>()
    };
    assert_eq!(says(&[("Old", 0), ("New", PADS_REV)]), Vec::<String>::new());
    let one = says(&[("Old", PADS_REV - 1)]);
    assert!(one.len() == 1 && one[0].starts_with("board `Old` was imported from Altium by an older CopperCraft"), "{one:?}");
    assert_eq!(says(&[("New", PADS_REV), ("Old", PADS_REV - 1)]), one);
    let both = says(&[("Older", VIA_REV), ("Old", PADS_REV - 1)]);
    assert!(both.len() == 3 && both[..2].iter().all(|w| w.starts_with("board `Older` ")) && both[2] == one[0], "{both:?}");
}

/// A via on a layer the stack lacks is refused by name; a plane stack is read by position.
#[test]
fn vias_outside_the_stack_are_refused() {
    let mut b = board();
    let via = |from: Layer, to: Layer| Kind::Via(Via { at: pt(mm(8.0), mm(3.0)), diameter: mm(0.6), hole: mm(0.3), from, to, mask: Default::default() });
    b.stack.layers.clear();
    b.items.push(item(via(Layer::Copper(0), Layer::Copper(1))).into());
    assert!(check_vias(&b).is_ok());
    b.items.push(item(via(Layer::Copper(0), Layer::Copper(3))).into());
    let why = check_vias(&b).unwrap_err();
    assert!(why.contains("(8.000, 3.000) mm from copper layer 1 to copper layer 4") && why.contains("pcb.stackup"), "{why}");

    let layer = |l: Layer| StackLayer { layer: Some(l), name: String::new(), kind: StackKind::Signal, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
    b.stack.layers = [Layer::Copper(0), Layer::Plane(0), Layer::Copper(2), Layer::Copper(3)].into_iter().map(layer).collect();
    b.items.truncate(b.items.len() - 2);
    b.items.push(item(via(Layer::Copper(0), Layer::Copper(1))).into());
    assert!(check_vias(&b).is_ok());
    assert_eq!(via_span(&b, &Via { at: pt(0, 0), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }), Some((0, 1)));
}

#[test]
fn an_internal_plane_has_no_pad_or_via_flashes() {
    let sl = |layer, kind| StackLayer { layer: Some(layer), name: format!("{layer:?}"), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
    let mut b = board();
    b.stack = LayerStack { layers: vec![sl(Layer::Copper(0), StackKind::Signal), sl(Layer::Plane(0), StackKind::Plane), sl(Layer::Copper(2), StackKind::Signal)] };
    b.items = vec![
        item(Kind::Via(Via { at: pt(mm(25.0), mm(15.0)), diameter: mm(0.8), hole: mm(0.4), from: Layer::Copper(0), to: Layer::Copper(2), mask: Default::default() })).into(),
        pad("1", pt(mm(5.0), mm(15.0)), Layer::MultiLayer, PadShape::Round, pt(mm(1.6), mm(1.6)), Some(Hole { diameter: mm(0.9), slot: None, plated: true })).into(),
    ];
    b.components.clear();
    let f = render(&b, &Options::default());
    let flashes = |n: &str| f.iter().find(|(k, _)| k.contains(n)).map(|(_, t)| parse(t).ev.iter().filter(|e| matches!(e, Ev::Flash { .. })).count());
    assert_eq!(flashes("In1"), Some(0), "{:?}", f.iter().map(|x| &x.0).collect::<Vec<_>>());
    assert_eq!(flashes("F_Cu"), Some(2));
}

/// Altium cuts what is drawn on an internal plane out of it; here it is copper, so say so.
#[test]
fn copper_drawn_on_an_altium_plane_is_warned_about() {
    let sl = |layer, kind, name: &str| StackLayer { layer: Some(layer), name: name.into(), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
    let mut b = board();
    b.stack = LayerStack { layers: vec![sl(Layer::Copper(0), StackKind::Signal, "Top"), sl(Layer::Plane(0), StackKind::Plane, "GND"), sl(Layer::Copper(2), StackKind::Signal, "Mid"), sl(Layer::Copper(3), StackKind::Signal, "Bottom")] };
    let track = |layer| item(Kind::Track { layer, a: pt(0, 0), b: pt(mm(2.0), 0), width: mm(0.2) });
    let text = Text { layer: Layer::Plane(0), at: pt(mm(4.0), mm(5.0)), text: "REV A".into(), height: mm(1.0), width: None, stroke: mm(0.15), angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false };
    let void = Kind::Region { layer: Layer::Plane(0), polygon: Polygon::new(vec![pt(0, 0), pt(mm(1.0), 0), pt(0, mm(1.0))]), kind: RegionKind::Cutout };
    let place = |mirror| Placement { at: pt(mm(10.0), mm(10.0)), rotation: 0.0, mirror };
    b.components = vec![comp("U1", place(false), vec![track(Layer::Copper(2))]).into()];
    b.items = vec![item(void).into(), track(Layer::Copper(0)).into(), pad("1", pt(0, 0), Layer::MultiLayer, PadShape::Round, pt(mm(1.0), mm(1.0)), None).into()];
    assert_eq!(fab_warnings(&b), Vec::<String>::new());

    b.items.push(item(Kind::Text(text)).into());
    b.components[0].footprint.items.extend([track(Layer::Plane(0)), track(Layer::Plane(0))]);
    // Seen from the bottom, the third layer is the plane.
    b.components.push(comp("U2", place(true), vec![track(Layer::Copper(2))]).into());
    let w = fab_warnings(&b);
    assert_eq!(w.len(), 1, "{w:?}");
    for part in ["internal plane GND has 4 object(s)", "text \"REV A\" at (", "2 in U1's footprint", "1 in U2's footprint", "pour_cutout"] {
        assert!(w[0].contains(part), "{part}: {}", w[0]);
    }
    // They are indeed plotted as copper.
    let f = render(&b, &Options::default());
    assert!(f.iter().any(|(n, t)| n.contains("In1") && !parse(t).ev.is_empty()));
}

/// An import from before plane graphics were gaps says so when it has them as copper.
#[test]
fn an_older_import_with_text_or_part_graphics_on_an_internal_plane_says_so() {
    let sl = |layer, kind, name: &str| StackLayer { layer: Some(layer), name: name.into(), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
    let mut b = board();
    b.stack = LayerStack { layers: vec![sl(Layer::Copper(0), StackKind::Signal, "Top"), sl(Layer::Plane(0), StackKind::Plane, "GND"), sl(Layer::Copper(2), StackKind::Signal, "Bottom")] };
    let text = |layer| Text { layer, at: pt(mm(4.0), mm(5.0)), text: "REV A".into(), height: mm(1.0), width: None, stroke: mm(0.15), angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false };
    let on_plane = |b: &Board| import_warnings(b).iter().any(|w| w.contains("internal plane") && w.contains("import it again"));
    b.imported = PLANE_VOID_REV - 1;
    assert!(!on_plane(&b), "no plane graphics yet");
    b.items.push(item(Kind::Text(text(Layer::TopOverlay))).into());
    assert!(!on_plane(&b), "text off a plane is no plane art");
    b.items.push(item(Kind::Text(text(Layer::Plane(0)))).into());
    assert!(on_plane(&b), "free text on a plane");
    b.items.pop();
    let track = || item(Kind::Track { layer: Layer::Plane(0), a: pt(0, 0), b: pt(mm(2.0), 0), width: mm(0.2) });
    b.components.push(comp("U1", Placement { at: pt(mm(10.0), mm(10.0)), rotation: 0.0, mirror: false }, vec![track()]).into());
    assert!(on_plane(&b), "a part's graphic on a plane");
    b.components.pop();
    b.imported = PLANE_VOID_REV;
    b.items.push(item(Kind::Text(text(Layer::Plane(0)))).into());
    assert!(!on_plane(&b), "a current import asks for no new import");
}

/// A panel names an embedded board whose plane art an older import left as copper.
#[test]
fn a_panel_names_a_board_with_old_plane_art() {
    use coppercraft_model::panel::flatten;
    let mut child = board();
    child.imported = PLANE_VOID_REV - 1;
    let text = Text { layer: Layer::Plane(0), at: pt(mm(4.0), mm(5.0)), text: "REV A".into(), height: mm(1.0), width: None, stroke: mm(0.15), angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false };
    child.items.push(item(Kind::Text(text)).into());
    let mut p = coppercraft_model::Project::new("P");
    p.boards.push(Board { stack: child.stack.clone(), ..child }.into());
    let array = EmbeddedBoard { id: Id(900), child: "demo".into(), at: pt(0, 0), rows: 1, cols: 1, spacing: pt(mm(60.0), mm(40.0)), rotation: 0.0, mirror: false };
    p.boards.push(Board { name: "Panel".into(), stack: board().stack, arrays: vec![array], ..Default::default() }.into());
    let w = import_warnings(&flatten(&p, 1).unwrap());
    assert!(w.len() == 1 && w[0].starts_with("board `demo` was imported from Altium by an older CopperCraft") && w[0].contains("internal plane") && w[0].contains("import it again"), "{w:?}");
}

#[test]
fn coordinates_are_relative_to_the_user_origin_unless_absolute() {
    let mut b = board();
    b.items = vec![pad("MH", pt(mm(3.0), mm(3.0)), Layer::MultiLayer, PadShape::Round, pt(mm(3.2), mm(3.2)), Some(Hole { diameter: mm(3.2), slot: None, plated: false })).into()];
    b.components.clear();
    b.options = Some(BoardOptions { origin: pt(mm(1.0), mm(2.0)), ..Default::default() });
    let f: HashMap<_, _> = render(&b, &Options::default()).into_iter().collect();
    assert!(f["demo-NPTH.drl"].contains("X2.0Y1.0"), "{}", f["demo-NPTH.drl"]);
    assert!(parse(&f["demo-Edge_Cuts.gbr"]).ev.iter().any(|e| matches!(e, Ev::Draw { from, .. } if *from == (-1_000_000, -2_000_000))));
    let f: HashMap<_, _> = render(&b, &Options { absolute: true, ..Options::default() }).into_iter().collect();
    assert!(f["demo-NPTH.drl"].contains("X3.0Y3.0"));
}

#[test]
fn scoped_mask_and_paste_rules_reach_their_pads() {
    // Two 1 mm pads: U1.1 on net A, and a free pad on no net.
    let mut b = Board { name: "s".into(), nets: vec![Net { name: "A".into() }], classes: vec![NetClass { name: "Power".into(), nets: vec!["A".into()] }], ..Default::default() };
    let one = pt(mm(1.0), mm(1.0));
    let mut in_part = pad("1", pt(0, 0), Layer::Copper(0), PadShape::Rect, one, None);
    in_part.net = Some(NetId(0));
    b.components.push(comp("U1", Placement { at: pt(mm(10.0), mm(10.0)), rotation: 0.0, mirror: false }, vec![in_part]).into());
    b.items.push(pad("9", pt(mm(20.0), mm(10.0)), Layer::Copper(0), PadShape::Rect, one, None).into());
    b.component_classes.push(ComponentClass { name: "Fine".into(), components: vec!["U1".into()] });
    let rule = |kind: RuleKind, name: &str, priority: i64, scope: &str, expansion: &str| {
        let mut r = Rule::new(kind, name, priority);
        r.set_scope1(scope);
        r.set("EXPANSION", expansion);
        r
    };
    let files = |b: &Board| -> HashMap<String, String> { render(b, &Options::default()).into_iter().collect() };
    for scope in ["InComponent('U1')", "InComponentClass('Fine')", "InNetClass('Power')", "InNet('A') and IsPad and OnLayer('Top Layer')", "HasFootprint('U1') and Name = '1'"] {
        b.rules = vec![
            rule(RuleKind::SolderMaskExpansion, "wide", 1, scope, "0.2mm"),
            rule(RuleKind::SolderMaskExpansion, "all", 2, "All", "0.1mm"),
            rule(RuleKind::PasteMaskExpansion, "less", 1, scope, "-0.1mm"),
        ];
        let f = files(&b);
        let (mask, paste) = (parse(&f["s-F_Mask.gbr"]), parse(&f["s-F_Paste.gbr"]));
        let size = |p: &Parsed, x: i64| p.ev.iter().find_map(|e| match e { Ev::Flash { ap, x: at, .. } if *at == x => Some(p.defs[ap].clone()), _ => None }).expect("a flash");
        assert_eq!(size(&mask, 10_000_000), "R,1.400000X1.400000", "{scope}: the scoped rule");
        assert_eq!(size(&mask, 20_000_000), "R,1.200000X1.200000", "{scope}: the board-wide rule");
        assert_eq!(size(&paste, 10_000_000), "R,0.800000X0.800000", "{scope}: the scoped paste rule");
        assert_eq!(size(&paste, 20_000_000), "R,1.000000X1.000000", "{scope}: no paste rule matches, so the default");
    }
    // A scoped rule alone leaves the other pads on the default (0.05 mm), and a pad's own wins.
    b.rules.remove(1);
    if let Kind::Pad(p) = &mut b.components[0].footprint.items[0].kind {
        p.expansion.mask = Some(mm(0.3));
    }
    let f = files(&b);
    assert!(f["s-F_Mask.gbr"].contains("R,1.600000X1.600000") && f["s-F_Mask.gbr"].contains("R,1.100000X1.100000"), "{}", f["s-F_Mask.gbr"]);
}

#[test]
fn a_scoped_paste_rule_counts_whatever_the_mask_rules_are() {
    let mut b = Board { name: "s".into(), ..Default::default() };
    b.components.push(comp("U1", Placement { at: pt(mm(10.0), mm(10.0)), rotation: 0.0, mirror: false }, vec![pad("1", pt(0, 0), Layer::Copper(0), PadShape::Rect, pt(mm(1.0), mm(1.0)), None)]).into());
    let rule = |kind: RuleKind, name: &str, priority: i64, scope: &str, expansion: &str| {
        let mut r = Rule::new(kind, name, priority);
        r.set_scope1(scope);
        r.set("EXPANSION", expansion);
        r
    };
    let scoped = rule(RuleKind::PasteMaskExpansion, "less", 1, "InComponent('U1')", "-0.1mm");
    let mask = rule(RuleKind::SolderMaskExpansion, "mask", 1, "All", "0.1mm");
    let paste = rule(RuleKind::PasteMaskExpansion, "paste", 2, "All", "0mm");
    for (case, rules) in [("no mask rule", vec![scoped.clone()]), ("a board-wide mask rule", vec![scoped.clone(), mask.clone()]), ("board-wide mask and paste rules", vec![scoped, mask, paste])] {
        b.rules = rules;
        let files: HashMap<String, String> = render(&b, &Options::default()).into_iter().collect();
        let sizes: Vec<&str> = files["s-F_Paste.gbr"].lines().filter(|l| l.contains("%ADD")).collect();
        assert!(sizes.iter().any(|l| l.contains("0.800000X0.800000")), "{case}: {sizes:?}");
    }
}

/// `.Designator` typed in a footprint plots as the part's name (#849).
#[test]
fn special_strings_in_a_part_plot_as_its_values() {
    let text = |words: &str| item(Kind::Text(Text { layer: Layer::TopOverlay, at: pt(0, 0), text: words.into(), height: mm(1.0), width: None, stroke: mm(0.15), angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false }));
    let plot = |words: &str| {
        let mut b = board();
        b.components = vec![comp("R7", Placement { at: pt(mm(10.0), mm(10.0)), rotation: 0.0, mirror: false }, vec![text(words)]).into()];
        let mut files: Vec<_> = render(&b, &Options::default()).into_iter().filter(|(n, _)| n.ends_with(".gbr")).map(|(n, t)| (n, format!("{:?}", parse(&t).ev))).collect();
        files.sort();
        files
    };
    assert_eq!(plot(".designator"), plot("R7"));
    assert_ne!(plot(".designator"), plot("R8"), "the layer is plotted");
}

#[test]
fn a_dimension_in_a_turned_or_bottom_part_plots_as_the_same_one_on_the_board() {
    use coppercraft_model::dimension::DimKind;
    let dim = coppercraft_model::dimension::Dimension::new(DimKind::Linear, Layer::TopOverlay, vec![pt(0, 0), pt(mm(6.0), 0)]);
    for (rotation, mirror) in [(180.0, false), (90.0, false), (0.0, true), (30.0, true)] {
        let placement = Placement { at: pt(mm(10.0), mm(10.0)), rotation, mirror };
        let mut in_part = board();
        in_part.items = vec![];
        let mut free = in_part.clone();
        in_part.components = vec![comp("D1", placement, vec![item(Kind::Dimension(dim.clone()))]).into()];
        free.components = vec![];
        free.items = vec![item(Kind::Dimension(dim.placed(&placement, free.flip()))).into()];
        let silk = |b: &Board| {
            let files = render(b, &Options::default());
            // The draws alone: a part's carry its designator as an attribute.
            let mut draws: Vec<String> = files.iter().filter(|(name, _)| name.ends_with("_Silkscreen.gbr"))
                .flat_map(|(name, text)| text.lines().filter(|l| l.ends_with("D01*") || l.ends_with("D02*")).map(move |l| format!("{name} {l}"))).collect();
            draws.sort();
            draws
        };
        assert!(!silk(&free).is_empty(), "the dimension plots nothing");
        assert_eq!(silk(&in_part), silk(&free), "turned {rotation}, bottom {mirror}");
    }
}
