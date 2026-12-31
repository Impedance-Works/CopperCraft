//! Pad copper, solder mask and paste openings: KiCad plots the same ones our Gerbers do.

mod common;
use common::*;
use coppercraft_kicad::sexpr::{self, Node};
use coppercraft_model::geom::{BoardPlacement, Placement, mm, pt};
use coppercraft_model::pcb::{self, Board, Expansion, Footprint, Hole, Kind, Layer, Pad, PadShape, Rule, RuleKind, Sides, StackKind, StackLayer, Via, ViaMask, ViaProtection};
use coppercraft_model::{Id, Project};

const NONE: Sides = Sides { top: false, bottom: false };
const TOP: Sides = Sides { top: true, bottom: false };
const BOTTOM: Sides = Sides { top: false, bottom: true };
const BOTH: Sides = Sides { top: true, bottom: true };

fn item(kind: Kind) -> pcb::Item {
    pcb::Item { id: Id(300), origin: None, net: None, kind }
}

fn via(x: f64, open: Sides, from: Layer, to: Layer) -> pcb::Item {
    item(Kind::Via(Via { at: pt(mm(x), mm(40.0)), diameter: mm(0.8), hole: mm(0.4), from, to, mask: ViaMask { open, expansion: None, protection: None } }))
}

/// What each pad is on, whether it has a hole, the sides the mask covers, and the layers KiCad
/// must be given for it in a part on the top and in one on the bottom.
type Case = (&'static str, Layer, bool, Sides, &'static [&'static str], &'static [&'static str]);
const PADS: [Case; 11] = [
    ("smd", Layer::Copper(0), false, NONE, &["F.Cu", "F.Mask", "F.Paste"], &["B.Cu", "B.Mask", "B.Paste"]),
    ("under", Layer::Copper(3), false, NONE, &["B.Cu", "B.Mask", "B.Paste"], &["F.Cu", "F.Mask", "F.Paste"]),
    ("covered", Layer::Copper(0), false, TOP, &["F.Cu", "F.Paste"], &["B.Cu", "B.Paste"]),
    ("inner", Layer::Copper(1), false, NONE, &["In1.Cu"], &["In2.Cu"]),
    ("paste", Layer::TopPaste, false, NONE, &["F.Paste"], &["B.Paste"]),
    ("paste under", Layer::BottomPaste, false, NONE, &["B.Paste"], &["F.Paste"]),
    ("mask", Layer::TopSolder, false, NONE, &["F.Mask"], &["B.Mask"]),
    ("hole", Layer::MultiLayer, true, NONE, &["*.Cu", "*.Mask"], &["*.Cu", "*.Mask"]),
    ("hole top", Layer::MultiLayer, true, TOP, &["*.Cu", "B.Mask"], &["*.Cu", "F.Mask"]),
    ("hole bottom", Layer::MultiLayer, true, BOTTOM, &["*.Cu", "F.Mask"], &["*.Cu", "B.Mask"]),
    ("hole both", Layer::MultiLayer, true, BOTH, &["*.Cu"], &["*.Cu"]),
];

fn pad(k: usize, y: f64) -> pcb::Item {
    let (name, layer, hole, tented, ..) = PADS[k];
    let hole = hole.then(|| Hole { diameter: mm(0.5), slot: None, plated: true });
    let expansion = Expansion { tented, ..Default::default() };
    item(Kind::Pad(Pad { name: name.into(), at: pt(mm(3.0 * k as f64), mm(y)), angle: 0.0, layer, shape: PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, mid_layers: None, expansion, hole, net: None }))
}

/// Six vias, and every pad of [`PADS`] in a part on the top, in one on the bottom and on its own.
fn project() -> Project {
    let layer = |i: u8| StackLayer { layer: Some(Layer::Copper(i)), name: format!("L{i}"), kind: StackKind::Signal, thickness: mm(0.035), material: String::new(), dielectric_constant: None, ply: None, altium: None };
    let mut b = Board { id: Id(50), name: "Main".into(), ..Default::default() };
    b.stack.layers = (0..4).map(layer).collect();
    b.rules = vec![expansion_rule(RuleKind::SolderMaskExpansion, "All", "0.05mm"), expansion_rule(RuleKind::PasteMaskExpansion, "All", "-0.1mm")];
    for (i, mirror) in [false, true].into_iter().enumerate() {
        let footprint = Footprint { name: "T".into(), description: String::new(), items: (0..PADS.len()).map(|k| pad(k, 0.0)).collect(), bodies: vec![] };
        let placement = BoardPlacement::from_xf(Placement { at: pt(mm(50.0), mm(10.0 * i as f64)), rotation: 0.0, mirror });
        b.components.push(pcb::Component { id: Id(1 + i as u64), origin: None, part: Default::default(), designator: format!("U{}", i + 1), placement, footprint, params: vec![], unique_id: format!("u{i}"), locked: false }.into());
    }
    let (top, inner, low, bottom) = (Layer::Copper(0), Layer::Copper(1), Layer::Copper(2), Layer::Copper(3));
    let vias = [(NONE, top, bottom), (BOTH, top, bottom), (TOP, top, bottom), (BOTTOM, top, bottom), (BOTH, top, inner), (BOTH, inner, low)];
    b.items.extend(vias.into_iter().enumerate().map(|(k, (open, from, to))| via(3.0 * k as f64, open, from, to).into()));
    b.items.extend((0..PADS.len()).map(|k| pad(k, 30.0).into()));
    let mut p = Project::new("demo");
    p.boards = vec![b.into()];
    p
}

fn expansion_rule(kind: RuleKind, scope: &str, by: &str) -> Rule {
    let mut r = Rule::new(kind, "Rule", 1);
    [("SCOPE1EXPRESSION", scope), ("SCOPE2EXPRESSION", "All"), ("EXPANSION", by)].iter().for_each(|(k, v)| r.set(k, *v));
    r
}

fn board_node(p: &Project, tag: &str) -> (Node, Vec<String>) {
    let dir = temp_dir(tag);
    let files = coppercraft_kicad::write_project(p, &dir, "demo").unwrap();
    let text = std::fs::read_to_string(&files.boards[0]).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    (sexpr::parse(&text).unwrap(), files.warnings)
}

fn opened_project(p: &Project, tag: &str) -> coppercraft_kicad::project::Imported {
    let dir = temp_dir(tag);
    let files = coppercraft_kicad::write_project(p, &dir, "demo").unwrap();
    let got = coppercraft_kicad::project::import_project(&files.boards[0]).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    got
}

fn opened_text(body: &str, tag: &str) -> coppercraft_kicad::project::Imported {
    let dir = temp_dir(tag);
    let file = dir.join("demo.kicad_pcb");
    let text = format!("(kicad_pcb (version 20260206) (generator \"test\") (general (thickness 1.6)) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (1 \"F.Mask\" user) (3 \"B.Mask\" user)) {body})");
    std::fs::write(&file, text).unwrap();
    let got = coppercraft_kicad::project::import_project(&file).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    got
}

fn protected(x: f64, open: Sides, protection: ViaProtection) -> pcb::Item {
    let mut it = via(x, open, Layer::Copper(0), Layer::Copper(3));
    if let Kind::Via(v) = &mut it.kind {
        v.mask.protection = Some(protection);
    }
    it
}

fn words(n: &Node) -> Vec<&str> {
    (0..).map_while(|i| n.arg(i)).collect()
}

/// Each type from II to VII comes back as itself with the same mask openings; I types have only
/// the mask in KiCad, so they come back as a plain via with the same openings.
#[test]
fn via_protection_types_are_written_and_read_back() {
    use ViaProtection as P;
    let cases: [(P, Sides); 12] = [
        (P::Ia, TOP), (P::Ib, NONE), (P::IIa, TOP), (P::IIb, NONE), (P::IIIa, BOTH), (P::IIIb, BOTH),
        (P::IVa, TOP), (P::IVb, NONE), (P::V, BOTH), (P::VIa, TOP), (P::VIb, NONE), (P::VII, BOTH),
    ];
    let mut p = project();
    p.boards[0].items = cases.iter().enumerate().map(|(k, &(protection, open))| protected(3.0 * k as f64, open, protection).into()).collect();
    let got = opened_project(&p, "via-protection");
    let vias: Vec<_> = got.project.boards[0].items.iter().filter_map(|i| match &i.kind { Kind::Via(v) => Some(v.clone()), _ => None }).collect();
    assert_eq!(vias.len(), cases.len());
    for (v, (protection, open)) in vias.iter().zip(cases) {
        let want = if matches!(protection, P::Ia | P::Ib) { None } else { Some(protection) };
        assert_eq!((v.mask.protection, v.mask.open), (want, open), "{}: I types come back as a plain via with the mask they have", protection.code());
    }
    assert!(!got.warnings.iter().any(|w| w.contains("plain via")), "{:?}", got.warnings);
}

/// The board's setup closes vias that say nothing, a via can say `(filling no)`, and capped alone
/// is not a type here.
#[test]
fn the_board_setup_closes_vias_and_capping_alone_is_not_kept() {
    let via = |how: &str, n: u32| format!("(via (at 5 {n}) (size 0.8) (drill 0.4) {how} (layers \"F.Cu\" \"B.Cu\") (uuid \"00000000-0000-4000-8000-00000000000{n}\"))");
    let setup = opened_text(&format!("(setup (filling yes) (capping yes)) {} {}", via("", 1), via("(filling no)", 2)), "via-setup");
    let vias: Vec<_> = setup.project.boards[0].items.iter().filter_map(|i| match &i.kind { Kind::Via(v) => Some(v.clone()), _ => None }).collect();
    assert_eq!(vias.len(), 2);
    assert_eq!(vias[0].mask.protection, Some(ViaProtection::VII));
    assert_eq!(vias[1].mask.protection, None);
    assert!(setup.warnings.iter().any(|w| w.contains("a via to be capped is a plain via here")), "{:?}", setup.warnings);
    let capped = opened_text(&via("(capping yes)", 3), "via-capped");
    let v = capped.project.boards[0].items.iter().find_map(|i| match &i.kind { Kind::Via(v) => Some(v.clone()), _ => None }).unwrap();
    assert_eq!(v.mask.protection, None);
    assert!(capped.warnings.iter().any(|w| w.contains("a via to be capped is a plain via here")), "{:?}", capped.warnings);
}

#[test]
fn a_via_is_open_on_the_sides_it_says() {
    let (board, warnings) = board_node(&project(), "via-mask");
    let got: Vec<_> = board.find_all("via").map(|v| v.find("tenting").map(|t| ["front", "back"].map(|s| t.find(s).and_then(|n| n.arg(0)).unwrap_or("").to_string()))).collect();
    let open = |front: &str, back: &str| Some([front.to_string(), back.to_string()]);
    assert_eq!(got, [None, open("no", "no"), open("no", "yes"), open("yes", "no"), open("no", "no"), open("no", "no")]);
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn a_pad_opens_the_mask_and_paste_only_where_it_says() {
    let (board, _) = board_node(&project(), "pad-mask");
    let parts: Vec<_> = board.find_all("footprint").collect();
    let check = |pad: &Node, k: usize, bottom: bool| {
        let (name, .., top, under) = PADS[k];
        assert_eq!(pad.arg(0), Some(name));
        assert_eq!(words(pad.find("layers").unwrap()), if bottom { under } else { top }, "{name}, bottom {bottom}");
    };
    for (part, bottom) in parts[..2].iter().zip([false, true]) {
        assert_eq!(part.find_all("pad").count(), PADS.len());
        part.find_all("pad").enumerate().for_each(|(k, pad)| check(pad, k, bottom));
    }
    assert_eq!(parts.len(), 2 + PADS.len());
    parts[2..].iter().enumerate().for_each(|(k, free)| check(free.find("pad").unwrap(), k, false));
}

/// KiCad gives every via the board's expansion, so one with another is named, once for them all.
#[test]
fn a_via_opening_of_another_size_is_warned_about() {
    let mut p = project();
    let own = |p: &mut Project, k: usize, by: f64| {
        if let Kind::Via(v) = &mut p.boards[0].items[k].kind {
            v.mask.expansion = Some(mm(by));
        }
    };
    // The board's own size, and one on a covered via, change nothing.
    own(&mut p, 1, 0.05);
    own(&mut p, 0, 0.3);
    assert!(board_node(&p, "via-same").1.is_empty());
    own(&mut p, 2, 0.1);
    own(&mut p, 3, 0.2);
    let warnings = board_node(&p, "via-other").1;
    assert!(warnings.len() == 1 && warnings[0].contains("2 vias (the first at 6, 40 mm)"), "{warnings:?}");
}

/// A via whose opening ends inside its hole bares no copper: KiCad must not open the board's size.
#[test]
fn a_via_opened_no_further_than_its_hole_is_written_covered() {
    let mut p = project();
    if let Kind::Via(v) = &mut p.boards[0].items[1].kind {
        v.mask.expansion = Some(mm(-0.2));
    }
    let (board, warnings) = board_node(&p, "via-shut");
    assert_eq!(board.find_all("via").filter(|v| v.find("tenting").is_some()).count(), 4);
    assert!(warnings.is_empty(), "{warnings:?}");
}

/// The openings of one layer of a Gerber: where, how wide and how high, in thousandths of a millimetre.
fn openings(gerber: &str) -> Vec<[i64; 4]> {
    let um = |mm: f64| (mm * 1e3).round() as i64;
    let numbers = |s: &str, by: char| s.trim_end_matches(['*', '%']).split(by).filter_map(|v| v.parse::<f64>().ok()).collect::<Vec<_>>();
    // Ours writes a macro for each rounded size, its body boxes (primitive 21); KiCad writes one
    // macro, given the radius and the four corners.
    let (mut macros, mut sizes) = (std::collections::HashMap::<&str, [f64; 2]>::new(), std::collections::HashMap::new());
    let (mut name, mut now, mut out) = ("", [0; 2], vec![]);
    for l in gerber.lines() {
        if let Some(n) = l.strip_prefix("%AM") {
            name = n.trim_end_matches('*');
        } else if l.starts_with("21,1,") {
            let (v, m) = (numbers(l, ','), macros.entry(name).or_default());
            *m = [m[0].max(v[2]), m[1].max(v[3])];
        } else if let Some(d) = l.strip_prefix("%ADD") {
            let (code, shape) = d.split_at(d.find(|c: char| !c.is_ascii_digit()).unwrap());
            let (kind, v) = shape.split_once(',').map_or((shape.trim_end_matches("*%"), vec![]), |(k, v)| (k, numbers(v, 'X')));
            let reach = |from: usize| v[from..9].iter().step_by(2).fold(0.0, |m: f64, x| m.max(x.abs()));
            let size = match kind {
                "C" => [v[0]; 2],
                "R" | "O" => [v[0], v[1]],
                "RoundRect" => [2.0 * (v[0] + reach(1)), 2.0 * (v[0] + reach(2))],
                _ => macros[kind],
            };
            sizes.insert(code, size.map(um));
        } else if let Some(size) = l.strip_prefix('D').and_then(|d| sizes.get(d.trim_end_matches('*'))) {
            now = *size;
        } else if let Some((x, y)) = l.strip_prefix('X').and_then(|l| l.strip_suffix("D03*")).and_then(|l| l.split_once('Y')) {
            out.push([um(x.parse::<f64>().unwrap() / 1e6), um(y.parse::<f64>().unwrap() / 1e6), now[0], now[1]]);
        }
    }
    out.sort_unstable();
    out
}

const OPENINGS: [&str; 4] = ["F_Mask", "B_Mask", "F_Paste", "B_Paste"];

/// The pads or openings of `p`'s board on `layers` are the same in our Gerbers and in KiCad's,
/// `counts` of them on each.
fn plots_the_same(cli: &std::path::Path, p: &Project, layers: [&str; 4], counts: [usize; 4]) {
    let ours = coppercraft_gerber::render(&p.boards[0], &Default::default());
    let dir = temp_dir("mask-plot");
    let files = coppercraft_kicad::write_project(p, &dir, "demo").unwrap();
    let out = dir.join("gerbers");
    let o = run(cli, &["pcb", "export", "gerbers", "--layers", &layers.join(",").replace('_', "."), "--no-protel-ext", "-o", out.to_str().unwrap(), files.boards[0].to_str().unwrap()]);
    assert!(o.status.success(), "{}", out_text(&o));
    for (layer, count) in layers.into_iter().zip(counts) {
        let end = format!("{layer}.gbr");
        let mine = ours.iter().find(|(n, _)| n.ends_with(&end)).map_or(vec![], |(_, g)| openings(g));
        let file = std::fs::read_dir(&out).unwrap().map(|e| e.unwrap().path()).find(|p| p.to_string_lossy().ends_with(&end)).unwrap();
        assert_eq!(openings(&std::fs::read_to_string(file).unwrap()), mine, "{layer}");
        assert_eq!(mine.len(), count, "{layer}");
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn kicad_plots_the_openings_our_gerbers_have() {
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip("kicad_plots_the_openings_our_gerbers_have", "kicad-cli");
        return;
    };
    plots_the_same(&cli, &project(), OPENINGS, [14, 12, 8, 7]);
    // Example boards, with the rules they start with and with none for the mask and paste.
    for (script, counts) in [(include_str!("../../../examples/led-board/design.json"), [8, 2, 6, 0]), (include_str!("../../../examples/usb-4layer/design.json"), [36, 10, 26, 0])] {
        let mut s = coppercraft_engine::session();
        // The board alone: from its save on, an example writes files.
        let mut steps: Vec<serde_json::Value> = serde_json::from_str(script).unwrap();
        steps.truncate(steps.iter().position(|x| x["command"] == "project.save").unwrap_or(steps.len()));
        s.run_script(&steps.into()).unwrap();
        let mut p = s.project.clone();
        plots_the_same(&cli, &p, OPENINGS, counts);
        p.boards[0].rules.retain(|r| !matches!(r.kind(), RuleKind::SolderMaskExpansion | RuleKind::PasteMaskExpansion));
        plots_the_same(&cli, &p, OPENINGS, counts);
    }
}

/// With no rule, a pad and a via open the mask by what our Gerbers use, and the paste not at all.
#[test]
fn a_board_without_rules_gets_the_openings_of_our_gerbers() {
    let mut p = project();
    p.boards[0].rules.clear();
    let (board, warnings) = board_node(&p, "unruled");
    let setup = |k: &str| board.find("setup").and_then(|s| s.find(k)).and_then(|n| n.arg(0)).map(String::from);
    let ours = coppercraft_gerber::Options::default();
    assert_eq!((ours.mask_expansion, ours.paste_expansion), (mm(0.05), 0));
    assert_eq!((setup("pad_to_mask_clearance").as_deref(), setup("pad_to_paste_clearance").as_deref()), (Some("0.05"), Some("0")));
    assert!(warnings.is_empty(), "{warnings:?}");
}

/// Square pads round a 3 mm hole: the size in mm on the top, the inner layers and the bottom, whether
/// the hole is plated, the inner layers its shape is removed from, and the copper layers KiCad must
/// be given for it in a part on the top and in one on the bottom.
type Holed = ([f64; 3], bool, &'static [u8], &'static [&'static str], &'static [&'static str]);
const HOLED: [Holed; 7] = [
    ([3.0, 3.0, 3.0], false, &[], &["*.Cu"], &["*.Cu"]),
    ([3.0, 3.0, 5.0], false, &[], &["B.Cu"], &["F.Cu"]),
    ([5.0, 3.0, 3.0], false, &[], &["F.Cu"], &["B.Cu"]),
    ([3.0, 5.0, 3.0], false, &[], &["In1.Cu", "In2.Cu"], &["In1.Cu", "In2.Cu"]),
    ([5.0, 5.0, 5.0], false, &[1], &["F.Cu", "In2.Cu", "B.Cu"], &["F.Cu", "In2.Cu", "B.Cu"]),
    ([5.0, 5.0, 5.0], true, &[1, 2], &["*.Cu"], &["*.Cu"]),
    ([3.0, 4.0, 5.0], true, &[], &["*.Cu"], &["*.Cu"]),
];

#[test]
fn a_pad_has_copper_on_the_layers_and_of_the_sizes_our_gerbers_have() {
    let mut p = project();
    let b = &mut p.boards[0];
    b.stack.layers.iter_mut().for_each(|l| l.name.clear());
    let pads = |y: f64, id: u64| -> Vec<pcb::Item> {
        let pad = |(k, (sizes, plated, ..)): (usize, &Holed)| {
            let [top, mid, bottom] = sizes.map(|x| pt(mm(x), mm(x)));
            let (shape, hole) = (PadShape::Rect, Some(Hole { diameter: mm(3.0), slot: None, plated: *plated }));
            let kind = Kind::Pad(Pad { name: k.to_string(), at: pt(mm(8.0 * k as f64), mm(y)), angle: 0.0, layer: Layer::MultiLayer, shape, size: top, bottom: Some((shape, bottom)), mid: Some((shape, mid)), mid_layers: None, expansion: Default::default(), hole, net: None });
            pcb::Item { id: Id(id + k as u64), ..item(kind) }
        };
        HOLED.iter().enumerate().map(pad).collect()
    };
    b.components.iter_mut().for_each(|c| c.footprint.items = pads(0.0, 400));
    b.items = pads(30.0, 500).into_iter().map(Into::into).collect();
    for (k, (_, _, removed, ..)) in HOLED.iter().enumerate().filter(|(_, h)| !h.2.is_empty()) {
        let layers: Vec<Layer> = removed.iter().map(|l| Layer::Copper(*l)).collect();
        let owners = [(Id(1), Some(k.to_string())), (Id(2), Some(k.to_string())), (Id(500 + k as u64), None)];
        b.stripped.extend(owners.map(|(id, pad)| pcb::Stripped { id, pad, layers: layers.clone() }));
    }
    let (board, warnings) = board_node(&p, "pad-copper");
    assert!(warnings.is_empty(), "{warnings:?}");
    let pads: Vec<_> = board.find_all("footprint").flat_map(|f| f.find_all("pad")).collect();
    assert_eq!(pads.len(), 3 * HOLED.len());
    for (i, pad) in pads.iter().enumerate() {
        let (part, (.., top, under)) = (i / HOLED.len(), HOLED[i % HOLED.len()]);
        let copper: Vec<_> = words(pad.find("layers").unwrap()).into_iter().filter(|l| l.ends_with(".Cu")).collect();
        assert_eq!(copper, if part == 1 { under } else { top }, "pad {} of part {part}", i % HOLED.len());
    }
    if let Some(cli) = kicad_cli() {
        plots_the_same(&cli, &p, ["F_Cu", "In1_Cu", "In2_Cu", "B_Cu"], [12, 6, 9, 12]);
        plots_the_same(&cli, &p, OPENINGS, [21, 21, 0, 0]);
    } else {
        coppercraft_skips::skip("a_pad_has_copper_on_the_layers_and_of_the_sizes_our_gerbers_have", "kicad-cli");
    }
}
