//! Our planes clear each hole from its edge and have no pads on them. KiCad must get no ring where
//! it would come nearer a plane of another net than the clearance, unless copper of its own net needs
//! that ring: then the export warns if it touches.

mod common;
use common::*;
use coppercraft_kicad::sexpr::{self, Node};
use coppercraft_model::geom::{BoardPlacement, Placement, Point, Polygon, mm, pt};
use coppercraft_model::pcb::{self, Board, Edge, Footprint, Hole, Kind, Layer, Net, NetId, Pad, PadShape, Pour, PourConnect, RegionKind, Rule, RuleKind, StackKind, StackLayer, Via};
use coppercraft_model::{Id, Project};

const TOP: Layer = Layer::Copper(0);
const INNER: Layer = Layer::Copper(1);
const BOTTOM: Layer = Layer::Copper(2);
const GND: Option<NetId> = Some(NetId(0));
const SIG: Option<NetId> = Some(NetId(1));
const V3: Option<NetId> = Some(NetId(2));

fn item(id: u64, net: Option<NetId>, kind: Kind) -> pcb::Item {
    pcb::Item { id: Id(id), origin: None, net, kind }
}

fn square(x: f64, y: f64, w: f64, h: f64) -> Vec<Point> {
    [(x, y), (x + w, y), (x + w, y + h), (x, y + h)].map(|(x, y)| pt(mm(x), mm(y))).to_vec()
}

fn diamond(x: f64, y: f64, r: f64) -> Vec<Point> {
    [(0.0, -r), (r, 0.0), (0.0, r), (-r, 0.0)].map(|(dx, dy)| pt(mm(x + dx), mm(y + dy))).to_vec()
}

fn pad(id: u64, name: &str, net: Option<NetId>, x: f64, y: f64, ring: f64) -> pcb::Item {
    let hole = Some(Hole { diameter: mm(1.0), slot: None, plated: true });
    let size = mm(1.0 + 2.0 * ring);
    item(id, None, Kind::Pad(Pad { name: name.into(), at: pt(mm(x), mm(y)), angle: 0.0, layer: Layer::MultiLayer, shape: PadShape::Round, size: pt(size, size), bottom: None, mid: None, mid_layers: None, expansion: Default::default(), hole, net }))
}

fn via(id: u64, net: Option<NetId>, x: f64, y: f64, from: Layer, to: Layer) -> pcb::Item {
    item(id, net, Kind::Via(Via { at: pt(mm(x), mm(y)), diameter: mm(1.0), hole: mm(0.4), from, to, mask: Default::default() }))
}

fn pour(id: u64, name: &str, layer: Layer, net: Option<NetId>, outline: Vec<Point>, gap: Option<f64>, joins: Option<PourConnect>) -> pcb::Item {
    let settings = pcb::PourSettings { clearance: gap.map(mm), pads: joins, vias: joins, ..Default::default() };
    item(id, None, Kind::Pour(Pour { name: name.into(), layer, outline, net, order: id as u32, remove_islands: false, settings, fill: Default::default(), poured: 0 }))
}

/// Top, a GND plane that clears holes by 0.2 mm and has a 3V3 split, a signal layer with a GND
/// pour, a GND plane that clears them by 0.5 mm, and the bottom. Without `planes` the
/// two are signal layers.
fn board(planes: bool) -> Board {
    let (p1, p2, kind) = if planes { (Layer::Plane(1), Layer::Plane(2), StackKind::Plane) } else { (Layer::Copper(3), Layer::Copper(4), StackKind::Signal) };
    let layer = |l, name: &str, kind| StackLayer { layer: Some(l), name: name.into(), kind, thickness: mm(0.035), material: String::new(), dielectric_constant: None, ply: None, altium: None };
    let mut b = Board { id: Id(50), name: "Main".into(), ..Default::default() };
    b.stack.layers = vec![layer(TOP, "Top", StackKind::Signal), layer(p1, "P1", kind), layer(INNER, "In", StackKind::Signal), layer(p2, "P2", kind), layer(BOTTOM, "Bottom", StackKind::Signal)];
    b.nets = ["GND", "SIG", "3V3"].map(|n| Net { name: n.into() }).to_vec();
    let edge = square(0.0, 0.0, 60.0, 40.0);
    b.outline = (0..4).map(|k| Edge::Line { a: edge[k], b: edge[(k + 1) % 4] }).collect();
    let inside = || square(1.0, 1.0, 58.0, 38.0);
    b.items = [
        pour(200, "p1", p1, GND, inside(), Some(0.2), None),
        pour(201, "split", p1, V3, square(35.0, 5.0, 20.0, 30.0), Some(0.2), None),
        pour(202, "p2", p2, GND, inside(), Some(0.5), None),
        pour(203, "in", INNER, GND, inside(), Some(0.2), None),
        // Free pads: another net with a small ring and a big one, no net, the plane's net, and each
        // of the two nets in the split.
        pad(1, "1", SIG, 5.0, 10.0, 0.3),
        pad(2, "1", SIG, 10.0, 10.0, 1.0),
        pad(3, "1", None, 15.0, 10.0, 0.3),
        pad(4, "1", GND, 20.0, 10.0, 0.3),
        pad(5, "1", V3, 40.0, 10.0, 0.3),
        pad(6, "1", GND, 45.0, 10.0, 0.3),
        via(7, SIG, 5.0, 20.0, TOP, BOTTOM),
        via(8, GND, 10.0, 20.0, TOP, BOTTOM),
        via(9, V3, 40.0, 20.0, TOP, BOTTOM),
        via(10, SIG, 15.0, 20.0, TOP, INNER),
        // In the split, but its ring reaches over the split's edge.
        pad(11, "1", V3, 35.8, 25.0, 0.6),
    ].map(Into::into).to_vec();
    // Two pads of one name, on nets of their own.
    let footprint = Footprint { name: "T".into(), description: String::new(), items: vec![pad(0, "S", SIG, 0.0, 0.0, 0.3), pad(0, "S", GND, 4.0, 0.0, 0.3)], bodies: vec![] };
    let placement = BoardPlacement::from_xf(Placement { at: pt(mm(10.0), mm(30.0)), rotation: 90.0, mirror: true });
    b.components.push(pcb::Component { id: Id(100), origin: None, part: Default::default(), designator: "J1".into(), placement, footprint, params: vec![], unique_id: "j1".into(), locked: false }.into());
    b
}

fn repoured(b: Board) -> Project {
    let mut p = Project::new("rings");
    p.boards = vec![b.into()];
    coppercraft_pour::repour_all(&mut p.boards[0]).unwrap();
    p
}

fn write(b: Board, tag: &str) -> (std::path::PathBuf, coppercraft_kicad::Files) {
    let p = repoured(b);
    let dir = temp_dir(tag);
    let f = coppercraft_kicad::write_project(&p, &dir, "rings").unwrap();
    (dir, f)
}

/// The inner layers each pad and via keeps its ring on, `None` for all of them, in board order, and
/// the warnings of rings.
fn rings(b: Board) -> (Vec<Option<Vec<String>>>, Vec<String>) {
    let (dir, files) = write(b, "rings");
    let root = sexpr::parse(&std::fs::read_to_string(&files.boards[0]).unwrap()).unwrap();
    std::fs::remove_dir_all(dir).ok();
    let kept = |n: &Node| n.find("zone_layer_connections").map(|k| (0..).map_while(|i| k.arg(i)).map(String::from).collect());
    let pads = root.find_all("footprint").flat_map(|f| f.find_all("pad").map(kept).collect::<Vec<_>>());
    (pads.chain(root.find_all("via").map(kept)).collect(), files.warnings.into_iter().filter(|w| w.contains("ring")).collect())
}

/// `board` where rings that touch a plane of another net also join their own: a track and a fill
/// that end on the ring of a SIG via each, a 3V3 pad centred on its split's edge and a 3V3 via past it.
fn needed() -> Board {
    let mut b = board(true);
    let track = |id, x0, y0, x1, y1| item(id, SIG, Kind::Track { layer: INNER, a: pt(mm(x0), mm(y0)), b: pt(mm(x1), mm(y1)), width: mm(0.2) });
    let more = [
        // Copper from 0.3 mm off the via's centre: past the hole (0.2), on the ring (0.5).
        track(20, 5.4, 20.0, 5.4, 10.0),
        via(21, SIG, 25.0, 20.0, TOP, BOTTOM),
        item(22, SIG, Kind::Fill { layer: INNER, a: pt(mm(25.3), mm(19.5)), b: pt(mm(27.0), mm(20.5)), angle: 0.0 }),
        track(23, 26.5, 20.0, 26.5, 15.0),
        pad(24, "1", SIG, 26.5, 15.0, 0.3),
        pad(25, "1", V3, 35.0, 15.0, 0.6),
        via(26, V3, 34.7, 30.0, TOP, BOTTOM),
    ];
    b.items.extend(more.map(Into::into));
    b
}

#[test]
fn a_ring_goes_only_where_it_comes_too_near_a_plane_of_another_net() {
    let on = |l: &[&str]| Some(l.iter().map(|l| l.to_string()).collect::<Vec<_>>());
    // In1 and In3 are the planes, In2 the signal layer: what keeps its ring on neither, on P1, on P2.
    // P2 clears holes by 0.5 mm, so a small ring stops short of its fill but nearer than that.
    let (none, p1, p2) = (|| on(&["In2.Cu"]), || on(&["In1.Cu", "In2.Cu"]), || on(&["In2.Cu", "In3.Cu"]));
    let want = [
        none(), None, // the part's
        none(), none(), none(), None, p1(), p2(), none(),
        none(), None, p1(), p2(),
    ];
    assert_eq!(rings(board(true)), (want.to_vec(), vec![]));
    let (kept, warnings) = rings(board(false));
    assert!(kept.iter().all(Option::is_none) && warnings.is_empty(), "a board without planes changed");
}

/// An Altium plane's antipads come from PlaneClearance, which clears the hole, and PlaneConnect
/// joins its net's holes. The export drops rings by those, not by the board's Clearance (10 mil).
#[test]
fn a_plane_ring_follows_the_planes_clearance_and_connection_rules() {
    let layer = |l, name: &str, kind| StackLayer { layer: Some(l), name: name.into(), kind, thickness: mm(0.035), material: String::new(), dielectric_constant: None, ply: None, altium: None };
    let mut b = Board { id: Id(51), name: "Plane rules".into(), ..Default::default() };
    b.stack.layers = vec![layer(TOP, "Top", StackKind::Signal), layer(Layer::Plane(1), "P1", StackKind::Plane), layer(BOTTOM, "Bottom", StackKind::Signal)];
    b.nets = ["GND", "SIG"].map(|n| Net { name: n.into() }).to_vec();
    let edge = square(0.0, 0.0, 40.0, 40.0);
    b.outline = (0..4).map(|k| Edge::Line { a: edge[k], b: edge[(k + 1) % 4] }).collect();
    let mut clearance = Rule::new(RuleKind::Clearance, "Clearance", 1);
    clearance.set("GAP", "10mil");
    let mut plane_clearance = Rule::new(RuleKind::PlaneClearance, "PlaneClearance", 1);
    plane_clearance.set("CLEARANCE", "20mil");
    let mut no_connect = Rule::new(RuleKind::PlaneConnect, "PlaneConnect", 1);
    no_connect.set("PLANECONNECTSTYLE", "NoConnect");
    b.rules = vec![clearance, plane_clearance, no_connect];
    let via = |id: u64, net: Option<NetId>, x: f64, dia: f64| item(id, net, Kind::Via(Via { at: pt(mm(x), mm(5.0)), diameter: mm(dia), hole: mm(0.3), from: TOP, to: BOTTOM, mask: Default::default() }));
    b.items = [
        pour(200, "plane", Layer::Plane(1), GND, square(1.0, 1.0, 38.0, 38.0), None, None),
        // Other net: 0.6 mm pad round a 0.3 mm hole, so a 0.15 mm ring. The 0.508 mm antipad from
        // the hole puts the fill 0.358 mm past the ring, over the 0.254 mm Clearance and under the
        // 0.508 mm PlaneClearance.
        via(7, SIG, 5.0, 0.6),
        // The plane's own net, which PlaneConnect NoConnect clears as well.
        via(8, GND, 15.0, 0.6),
    ].map(Into::into).to_vec();
    let (kept, warnings) = rings(b);
    assert_eq!(kept, vec![Some(vec![]), Some(vec![])], "each via loses its ring on the only inner plane");
    assert_eq!(warnings, Vec::<String>::new());
}

/// A plane listed on a numbered copper layer with kind Plane, as the stack of a board drawn here
/// has it, is filled round its rings by the Clearance, as any copper: they stay, as in our own
/// fabrication files. One goes when the stored fill comes nearer than that.
#[test]
fn a_plane_on_a_numbered_copper_layer_keeps_the_rings_its_fill_clears() {
    let layer = |l, name: &str, kind| StackLayer { layer: Some(l), name: name.into(), kind, thickness: mm(0.035), material: String::new(), dielectric_constant: None, ply: None, altium: None };
    let mut b = Board { id: Id(52), name: "Numbered plane".into(), ..Default::default() };
    b.stack.layers = vec![layer(TOP, "Top", StackKind::Signal), layer(INNER, "Copper", StackKind::Plane), layer(BOTTOM, "Bottom", StackKind::Signal)];
    b.nets = ["GND", "SIG"].map(|n| Net { name: n.into() }).to_vec();
    let edge = square(0.0, 0.0, 40.0, 40.0);
    b.outline = (0..4).map(|k| Edge::Line { a: edge[k], b: edge[(k + 1) % 4] }).collect();
    let mut clearance = Rule::new(RuleKind::Clearance, "Clearance", 1);
    clearance.set("GAP", "10mil");
    let mut plane_clearance = Rule::new(RuleKind::PlaneClearance, "PlaneClearance", 1);
    plane_clearance.set("CLEARANCE", "20mil");
    let mut no_connect = Rule::new(RuleKind::PlaneConnect, "PlaneConnect", 1);
    no_connect.set("PLANECONNECTSTYLE", "NoConnect");
    b.rules = vec![clearance, plane_clearance, no_connect];
    let via = |id: u64, net: Option<NetId>, x: f64| item(id, net, Kind::Via(Via { at: pt(mm(x), mm(5.0)), diameter: mm(0.6), hole: mm(0.3), from: TOP, to: BOTTOM, mask: Default::default() }));
    b.items = [
        pour(200, "plane", INNER, GND, square(1.0, 1.0, 38.0, 38.0), None, Some(PourConnect::None)),
        via(7, SIG, 5.0),
        via(8, GND, 15.0),
    ].map(Into::into).to_vec();
    let mut p = repoured(b.clone());
    assert_eq!(rings(b), (vec![None, None], vec![]), "the fill clears both rings");
    // The other net's via grows after the pour: its ring is 0.05 mm from the fill.
    for it in &mut p.boards[0].items {
        if let (Id(7), Kind::Via(v)) = (it.id, &mut it.kind) { v.diameter += mm(0.4); }
    }
    let near = coppercraft_pour::rings_on_planes(&p.boards[0]);
    assert_eq!(near.off.into_iter().collect::<Vec<_>>(), [((Id(7), pt(mm(5.0), mm(5.0))), vec![INNER])]);
    assert!(near.kept.is_empty());
}

#[test]
fn wide_thermal_flashes_fit_the_fill_and_leave_signal_layers_alone() {
    let mut b = board(true);
    b.components.clear();
    b.items = [
        pour(200, "ground", Layer::Plane(1), GND, square(1.0, 1.0, 50.0, 38.0), None, None),
        pad(2, "1", GND, 15.0, 5.0, 0.6),
        item(3, GND, Kind::Via(Via { at: pt(mm(25.0), mm(5.0)), diameter: mm(1.6), hole: mm(0.4), from: TOP, to: BOTTOM, mask: Default::default() })),
    ].map(Into::into).to_vec();
    let (dir, files) = write(b, "thermal-flashes");
    let root = sexpr::parse(&std::fs::read_to_string(&files.boards[0]).unwrap()).unwrap();
    std::fs::remove_dir_all(dir).ok();
    for (n, drill, outer) in [(root.find("footprint").unwrap().find("pad").unwrap(), 1.0, 2.2), (root.find("via").unwrap(), 0.4, 1.6)] {
        let stack = n.find("padstack").expect("a thermal flash needs a layer-specific size");
        let size = |n: &Node| n.find("size").unwrap().arg(0).unwrap().parse::<f64>().unwrap();
        let at = |name: &str| size(stack.find_all("layer").find(|l| l.arg(0) == Some(name)).unwrap());
        assert!(at("In1.Cu") > drill && at("In1.Cu") <= drill + 1.016);
        assert_eq!([size(n), at("In2.Cu"), at("B.Cu")], [outer; 3]);
        let kept = n.find("zone_layer_connections").unwrap();
        assert_eq!([kept.arg(0), kept.arg(1), kept.arg(2)], [Some("In1.Cu"), Some("In2.Cu"), None]);
    }
}

#[test]
fn direct_rings_stay_inside_the_fill_even_with_many_antipads() {
    let mut b = board(true);
    b.components.clear();
    b.items = [
        pour(200, "ground", Layer::Plane(1), GND, square(5.0, 1.0, 50.0, 38.0), None, Some(PourConnect::Direct)),
        // The barrel is in the plane, but its ring crosses the left edge.
        via(1, GND, 5.3, 5.0, TOP, BOTTOM),
        via(2, GND, 15.0, 5.0, TOP, BOTTOM),
    ].map(Into::into).to_vec();
    for n in 0..12 {
        b.items.push(via(10 + n, SIG, 8.0 + n as f64 * 3.0, 25.0, TOP, BOTTOM).into());
    }
    let (kept, warnings) = rings(b);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(kept[0], Some(vec!["In2.Cu".into()]));
    assert_eq!(kept[1], Some(vec!["In1.Cu".into(), "In2.Cu".into()]));
    assert!(kept[2..].iter().all(|k| k == &kept[0]));
}

#[test]
fn an_empty_plane_gains_no_pad_or_via_flashes() {
    let mut b = board(true);
    b.items.retain(|it| !matches!(&it.kind, Kind::Pour(p) if matches!(p.layer, Layer::Plane(_))));
    let (kept, warnings) = rings(b);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(kept.len(), 13);
    // The last via ends on the inner signal layer. All through holes keep that signal layer.
    assert!(kept[..12].iter().all(|v| v.as_deref() == Some(&["In2.Cu".to_string()][..])), "{kept:?}");
    assert_eq!(kept[12], Some(vec!["In2.Cu".into(), "In3.Cu".into()]));
}

#[test]
fn a_ring_its_net_needs_stays_and_is_warned_of() {
    let (kept, warnings) = rings(needed());
    // Pads 24 and 25 follow the nine before them; then come the vias.
    let stays: Vec<usize> = (0..kept.len()).filter(|&i| kept[i].is_none()).collect();
    assert_eq!(stays, [1, 5, 10, 11, 12, 15, 16], "{kept:?}");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("rings of 4 pads or vias") && warnings[0].contains("5, 20 mm") && warnings[0].contains("25, 20 mm") && warnings[0].contains("and 1 more") && warnings[0].contains("do not make the board from this file") && warnings[0].contains("make the fab files in CopperCraft"), "{warnings:?}");
}

/// As a teardrop does: copper on the ring of a via that a track to its centre already joins.
#[test]
fn copper_on_a_ring_keeps_nothing_where_a_track_reaches_the_hole() {
    let mut b = board(true);
    b.items.extend(
        [
            item(30, SIG, Kind::Track { layer: INNER, a: pt(mm(5.0), mm(20.0)), b: pt(mm(5.0), mm(25.0)), width: mm(0.2) }),
            item(31, SIG, Kind::Fill { layer: INNER, a: pt(mm(5.3), mm(19.5)), b: pt(mm(7.0), mm(20.5)), angle: 0.0 }),
        ]
        .map(Into::into),
    );
    assert_eq!(rings(b), rings(board(true)));
}

/// KiCad's faults about copper that touches or does not, each its kind and the things it is between.
/// Copper that is too near but does not touch is left out: until a refill, rings are.
fn faults(cli: &std::path::Path, dir: &std::path::Path, board: &std::path::Path, refill: bool) -> Vec<(String, String)> {
    let out = dir.join("drc.json");
    match std::fs::remove_file(&out) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => panic!("cannot remove the old KiCad DRC report {}: {e}", out.display()),
    }
    let mut args = vec!["pcb", "drc", "--format", "json", "-o", out.to_str().unwrap()];
    if refill {
        args.extend(["--refill-zones", "--save-board"]);
    }
    args.push(board.to_str().unwrap());
    let o = run(cli, &args);
    let output = out_text(&o);
    assert!(o.status.success(), "kicad-cli pcb drc failed: {output}");
    assert!(!output.contains("Failed to load"), "kicad-cli pcb drc could not load the board: {output}");
    if refill {
        let root = sexpr::parse(&std::fs::read_to_string(board).unwrap()).unwrap();
        assert_eq!(root.find("generator").and_then(|g| g.arg(0)), Some("pcbnew"), "KiCad did not save the refilled board {}", board.display());
    }
    let text = std::fs::read_to_string(&out).unwrap_or_else(|_| panic!("{output}"));
    let report: serde_json::Value = serde_json::from_str(&text).unwrap();
    let all = ["violations", "unconnected_items"].into_iter().flat_map(|k| report[k].as_array().unwrap());
    let between = |v: &serde_json::Value| v["items"].as_array().unwrap().iter().map(|i| i["description"].as_str().unwrap()).collect::<Vec<_>>().join(" / ");
    let near = |v: &serde_json::Value| v["type"] == "clearance" && !v["description"].as_str().unwrap().contains("actual 0.0000 mm");
    all.filter(|v| !near(v)).map(|v| (v["type"].as_str().unwrap().to_string(), between(v))).filter(|(t, _)| ["shorting_items", "clearance", "unconnected_items", "lib_footprint_mismatch"].contains(&t.as_str())).collect()
}

#[test]
fn kicad_finds_no_short_before_or_after_a_refill() {
    let Some(cli) = kicad_cli() else { return coppercraft_skips::skip("kicad_finds_no_short_before_or_after_a_refill", "kicad-cli") };
    let (dir, files) = write(board(true), "rings-drc");
    // The SIG pads and vias have no tracks. Until a refill KiCad does not see that the barrel of the
    // pad at the split's edge joins the split.
    for (refill, edge) in [(false, 1), (true, 0)] {
        let faults = faults(&cli, &dir, &files.boards[0], refill);
        assert!(faults.iter().all(|(t, _)| t == "unconnected_items"), "refill {refill}: {faults:#?}");
        let (sig, other): (Vec<_>, Vec<_>) = faults.iter().partition(|(_, w)| w.contains("[SIG]"));
        assert_eq!((sig.len(), other.len()), (4, edge), "refill {refill}: {faults:#?}");
    }
    std::fs::remove_dir_all(dir).ok();
}

/// A plane joins its own net's pads and vias by relief or directly, and KiCad's refill keeps them
/// joined: a normal ring and a small annulus both stay connected (#1041).
#[test]
fn same_net_via_and_pad_plane_connections_survive_refill() {
    let Some(cli) = kicad_cli() else { return coppercraft_skips::skip("same_net_via_and_pad_plane_connections_survive_refill", "kicad-cli") };
    let layer = |l, name: &str, kind| StackLayer { layer: Some(l), name: name.into(), kind, thickness: mm(0.035), material: String::new(), dielectric_constant: None, ply: None, altium: None };
    for style in ["Relief", "Direct"] {
        let mut b = Board { id: Id(52), name: format!("Same net {style}"), ..Default::default() };
        b.stack.layers = vec![layer(TOP, "Top", StackKind::Signal), layer(Layer::Plane(1), "P1", StackKind::Plane), layer(BOTTOM, "Bottom", StackKind::Signal)];
        b.nets = vec![Net { name: "GND".into() }];
        let edge = square(0.0, 0.0, 40.0, 40.0);
        b.outline = (0..4).map(|k| Edge::Line { a: edge[k], b: edge[(k + 1) % 4] }).collect();
        let mut connect = Rule::new(RuleKind::PlaneConnect, "PlaneConnect", 1);
        connect.set("PLANECONNECTSTYLE", style);
        b.rules = vec![connect];
        let hole_via = |id, x, diameter| item(id, GND, Kind::Via(Via { at: pt(mm(x), mm(5.0)), diameter: mm(diameter), hole: mm(0.4), from: TOP, to: BOTTOM, mask: Default::default() }));
        b.items = [
            pour(200, "plane", Layer::Plane(1), GND, square(1.0, 1.0, 38.0, 38.0), None, None),
            // Rings that stand past the plane's relief copper, and a small annulus inside it.
            hole_via(1, 5.0, 1.6),
            pad(2, "1", GND, 15.0, 5.0, 0.6),
            hole_via(3, 25.0, 0.6),
            pad(4, "1", GND, 35.0, 5.0, 0.1),
        ].map(Into::into).to_vec();
        let (dir, files) = write(b, &format!("rings-same-net-{style}"));
        let before = faults(&cli, &dir, &files.boards[0], false);
        let after = faults(&cli, &dir, &files.boards[0], true);
        std::fs::remove_dir_all(dir).ok();
        assert!(before.is_empty(), "{style} before a refill: {before:#?}, after: {after:#?}");
        assert!(after.is_empty(), "{style} after a refill: {after:#?}");
    }
}

/// A zone has no word for the angle of its spokes: KiCad does not open a board that gives one.
#[test]
fn kicad_opens_a_pour_with_turned_spokes() {
    let mut b = board(true);
    for it in &mut b.items {
        if let Kind::Pour(p) = &mut it.kind {
            p.settings.pads = Some(PourConnect::Relief { spokes: 4, angle: 45.0, width: mm(0.3), air_gap: mm(0.25) });
        }
    }
    let (dir, files) = write(b, "rings-spokes");
    let text = std::fs::read_to_string(&files.boards[0]).unwrap();
    assert!(text.contains("(thermal_gap 0.25)") && text.contains("(thermal_bridge_width 0.3)") && !text.contains("thermal_bridge_angle"), "{text}");
    match kicad_cli() {
        Some(cli) => drop(faults(&cli, &dir, &files.boards[0], false)),
        None => coppercraft_skips::skip("kicad_opens_a_pour_with_turned_spokes", "kicad-cli"),
    }
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn kicad_keeps_what_a_ring_joins_after_a_refill() {
    let Some(cli) = kicad_cli() else { return coppercraft_skips::skip("kicad_keeps_what_a_ring_joins_after_a_refill", "kicad-cli") };
    let (dir, files) = write(needed(), "rings-needed");
    let nets = || {
        let root = sexpr::parse(&std::fs::read_to_string(&files.boards[0]).unwrap()).unwrap();
        let name = |id: &str| root.find_all("net").find(|n| n.arg(0) == Some(id)).and_then(|n| n.arg(1)).unwrap_or(id).to_string();
        root.find_all("via").map(|v| (v.find("at").unwrap().to_text(), name(v.find("net").unwrap().arg(0).unwrap()))).collect::<std::collections::BTreeMap<_, _>>()
    };
    let ours = nets();
    let touching = faults(&cli, &dir, &files.boards[0], false).iter().filter(|f| f.0 == "clearance").count();
    let faults = faults(&cli, &dir, &files.boards[0], true);
    let theirs = nets();
    std::fs::remove_dir_all(dir).ok();
    assert_eq!(theirs, ours, "KiCad gave a via the net of the plane it touched");
    assert!(touching >= 3, "the rings that stay do not touch: {touching}");
    // As `board`, whose five loose SIG pads and vias need four joins: the track makes one of them,
    // and the fill joins the new via to its pad, which leaves the two one more to make.
    assert!(faults.iter().all(|(t, w)| t == "unconnected_items" && w.contains("[SIG]")), "{faults:#?}");
    assert_eq!(faults.len(), 4, "{faults:#?}");
}

fn turn(a: Point, b: Point, c: Point) -> i128 {
    (b.x - a.x) as i128 * (c.y - a.y) as i128 - (b.y - a.y) as i128 * (c.x - a.x) as i128
}

fn segments_cross(a: [Point; 2], b: [Point; 2]) -> bool {
    let side = |v: i128| v.signum();
    side(turn(a[0], a[1], b[0])) * side(turn(a[0], a[1], b[1])) < 0 && side(turn(b[0], b[1], a[0])) * side(turn(b[0], b[1], a[1])) < 0
}

fn segments_overlap(a: [Point; 2], b: [Point; 2]) -> bool {
    if turn(a[0], a[1], b[0]) != 0 || turn(a[0], a[1], b[1]) != 0 {
        return false;
    }
    let along_x = a[0].x != a[1].x;
    let (a0, a1) = if along_x { (a[0].x.min(a[1].x), a[0].x.max(a[1].x)) } else { (a[0].y.min(a[1].y), a[0].y.max(a[1].y)) };
    let (b0, b1) = if along_x { (b[0].x.min(b[1].x), b[0].x.max(b[1].x)) } else { (b[0].y.min(b[1].y), b[0].y.max(b[1].y)) };
    a0.max(b0) < a1.min(b1)
}

fn ring_contains(ring: &[Point], p: Point) -> bool {
    let mut inside = false;
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        if (a.y > p.y) != (b.y > p.y) {
            let x = a.x as f64 + (p.y - a.y) as f64 * (b.x - a.x) as f64 / (b.y - a.y) as f64;
            if (p.x as f64) < x {
                inside = !inside;
            }
        }
    }
    inside
}

fn ring_double_area(ring: &[Point]) -> i128 {
    (0..ring.len()).map(|i| {
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        a.x as i128 * b.y as i128 - b.x as i128 * a.y as i128
    }).sum()
}

fn plane_with_cutouts(cutouts: Vec<Vec<Point>>) -> Board {
    let layer = |l, name: &str, kind| StackLayer { layer: Some(l), name: name.into(), kind, thickness: mm(0.035), material: String::new(), dielectric_constant: None, ply: None, altium: None };
    let mut b = Board { id: Id(50), name: "Main".into(), ..Default::default() };
    b.stack.layers = vec![
        layer(TOP, "Top", StackKind::Signal),
        layer(Layer::Plane(1), "P1", StackKind::Plane),
        layer(BOTTOM, "Bottom", StackKind::Signal),
    ];
    b.nets = vec![Net { name: "GND".into() }];
    let edge = square(0.0, 0.0, 40.0, 30.0);
    b.outline = (0..4).map(|k| Edge::Line { a: edge[k], b: edge[(k + 1) % 4] }).collect();
    let mut plane = pour(200, "plane", Layer::Plane(1), GND, square(1.0, 1.0, 38.0, 28.0), Some(0.2), None);
    if let Kind::Pour(p) = &mut plane.kind {
        p.settings.min_width = Some(0);
    }
    let cutout = |(k, outline): (usize, Vec<Point>)| item(201 + k as u64, None, Kind::Region { layer: Layer::Plane(1), polygon: Polygon::new(outline), kind: RegionKind::Cutout });
    b.items = std::iter::once(plane).chain(cutouts.into_iter().enumerate().map(cutout)).map(Into::into).collect();
    b
}

fn plane_with_aligned_cutouts() -> Board {
    plane_with_cutouts(vec![square(4.0, 8.0, 6.0, 4.0), square(14.0, 8.0, 6.0, 4.0)])
}

/// The plane fill of `path`, each filled polygon with its corners in board coordinates.
fn plane_fills(path: &std::path::Path) -> Vec<Vec<Point>> {
    let root = sexpr::parse(&std::fs::read_to_string(path).unwrap()).unwrap();
    let zone = root.find_all("zone").find(|z| z.find("name").and_then(|n| n.arg(0)) == Some("plane")).expect("plane zone");
    zone.find_all("filled_polygon").map(|f| {
        f.find("pts").unwrap().find_all("xy").map(|xy| {
            let x = sexpr::nanometres(xy.arg(0).unwrap()).unwrap();
            let y = sexpr::nanometres(xy.arg(1).unwrap()).unwrap();
            pt(x, -y)
        }).collect()
    }).collect()
}

/// No edge of `ring` has zero length, two edges cross, or one runs along another.
fn check_ring_edges(ring: &[Point], what: &str) {
    let ring = if ring.len() > 1 && ring.first() == ring.last() { &ring[..ring.len() - 1] } else { ring };
    let edges: Vec<[Point; 2]> = (0..ring.len()).map(|i| [ring[i], ring[(i + 1) % ring.len()]]).collect();
    assert!(edges.iter().all(|e| e[0] != e[1]), "{what} has a zero-length edge: {edges:?}");
    let mut bad = None;
    'edges: for i in 0..edges.len() {
        for j in i + 1..edges.len() {
            let (a, b) = (edges[i], edges[j]);
            if a[0] == b[1] && a[1] == b[0] {
                continue;
            }
            if segments_cross(a, b) {
                bad = Some(format!("edges {i} {a:?} and {j} {b:?} cross"));
                break 'edges;
            }
            if segments_overlap(a, b) {
                bad = Some(format!("edges {i} {a:?} and {j} {b:?} overlap along a line"));
                break 'edges;
            }
        }
    }
    assert!(bad.is_none(), "{what} lets a slit run along or across another edge: {bad:?}");
}

/// `fills` is a plane with `cuts` removed: one fill, the right copper, and no slit running along or
/// across another edge. `holes` are points inside the cutouts the fill must leave out, `copper`
/// points it must keep. `slack` is twice the allowed area difference in square nanometres, zero for
/// the exact fill we write and a little for KiCad's refill.
fn check_cutout_fill(fills: &[Vec<Point>], cuts: &[Vec<Point>], holes: &[Point], copper: &[Point], what: &str, slack: i128) {
    assert_eq!(fills.len(), 1, "{what} should remain one connected fill");
    let ring = &fills[0];
    let inside = mm(38.0) as i128 * mm(28.0) as i128;
    let removed: i128 = cuts.iter().map(|c| ring_double_area(c).abs()).sum();
    let area = ring_double_area(ring).abs();
    let want = 2 * inside - removed;
    assert!((area - want).abs() <= slack, "{what} must keep its copper and its holes: double area {area}, wanted {want}");
    for &hole in holes {
        assert!(!ring_contains(ring, hole), "{what} fills a cutout at {:.1}, {:.1} mm", hole.x as f64 / 1e6, hole.y as f64 / 1e6);
    }
    for &copper in copper {
        assert!(ring_contains(ring, copper), "{what} is missing the copper at {:.1}, {:.1} mm", copper.x as f64 / 1e6, copper.y as f64 / 1e6);
    }
    check_ring_edges(ring, what);
}

/// `fills` is the plane with its two aligned rectangular cutouts: one fill, the right copper, and
/// no slit running along or across another edge. `slack` is twice the allowed area difference in
/// square nanometres, zero for the exact fill we write and a little for KiCad's refill.
fn check_aligned_cutout_fill(fills: &[Vec<Point>], what: &str, slack: i128) {
    let cuts = [square(4.0, 8.0, 6.0, 4.0), square(14.0, 8.0, 6.0, 4.0)];
    let holes = [pt(mm(7.0), mm(10.0)), pt(mm(17.0), mm(10.0))];
    let copper = [pt(mm(3.0), mm(20.0)), pt(mm(12.0), mm(15.0)), pt(mm(25.0), mm(10.0))];
    check_cutout_fill(fills, &cuts, &holes, &copper, what, slack);
}

#[test]
fn exported_plane_with_aligned_rectangular_holes_has_no_slit_along_a_hole() {
    let (dir, files) = write(plane_with_aligned_cutouts(), "rings-cutouts");
    let fills = plane_fills(&files.boards[0]);
    std::fs::remove_dir_all(dir).ok();
    check_aligned_cutout_fill(&fills, "the exported plane ring", 0);
}

/// Two cutouts that touch at their corners leave both holes and all the copper around them, with
/// no zero-length edge and no slit running along or across another edge.
#[test]
fn exported_plane_with_touching_holes_keeps_its_copper_and_has_no_slit() {
    let b = plane_with_cutouts(vec![square(4.0, 8.0, 6.0, 4.0), square(10.0, 12.0, 6.0, 4.0)]);
    let (dir, files) = write(b, "rings-touching");
    let fills = plane_fills(&files.boards[0]);
    std::fs::remove_dir_all(dir).ok();
    assert_eq!(fills.len(), 1, "the plane with touching holes should remain one connected fill");
    let ring = &fills[0];
    let inside = mm(38.0) as i128 * mm(28.0) as i128;
    let cutout = mm(6.0) as i128 * mm(4.0) as i128;
    let area = ring_double_area(ring).abs();
    let want = 2 * (inside - 2 * cutout);
    assert_eq!(area, want, "the touching holes must keep the plane's copper and both holes");
    for hole in [pt(mm(7.0), mm(10.0)), pt(mm(13.0), mm(14.0))] {
        assert!(!ring_contains(ring, hole), "the plane fills the touching hole at {:.1}, {:.1} mm", hole.x as f64 / 1e6, hole.y as f64 / 1e6);
    }
    for copper in [pt(mm(3.0), mm(20.0)), pt(mm(12.0), mm(11.0)), pt(mm(25.0), mm(10.0))] {
        assert!(ring_contains(ring, copper), "the plane is missing copper at {:.1}, {:.1} mm", copper.x as f64 / 1e6, copper.y as f64 / 1e6);
    }
    check_ring_edges(ring, "the exported plane with touching holes");
}

fn plane_with_a_duplicate_cutout_vertex() -> Board {
    let mut duplicated = square(4.0, 8.0, 6.0, 4.0);
    duplicated.insert(2, duplicated[1]);
    plane_with_cutouts(vec![duplicated, square(14.0, 8.0, 6.0, 4.0)])
}

/// A cutout with a repeated vertex pours and exports without a panic or a zero-length edge, with
/// the same copper and holes as a clean cutout.
#[test]
fn exported_plane_with_a_duplicate_cutout_vertex_has_no_zero_length_edge() {
    let (dir, files) = write(plane_with_a_duplicate_cutout_vertex(), "rings-duplicate");
    let fills = plane_fills(&files.boards[0]);
    std::fs::remove_dir_all(dir).ok();
    check_aligned_cutout_fill(&fills, "the exported plane with a duplicate cutout vertex", 0);
}

/// The same repeated-vertex fixture exports to both Gerber and KiCad without a spurious zero-length
/// edge in either plane region, and both keep the same copper and holes.
#[test]
fn exported_gerber_and_kicad_plane_regions_have_no_zero_length_edge_for_a_duplicate_cutout_vertex() {
    let p = repoured(plane_with_a_duplicate_cutout_vertex());
    let dir = temp_dir("rings-duplicate-gerber");
    let files = coppercraft_kicad::write_project(&p, &dir, "rings").unwrap();
    let kicad = plane_fills(&files.boards[0]);
    std::fs::remove_dir_all(dir).ok();
    let gerber: Vec<(String, String)> = coppercraft_gerber::render(&p.boards[0], &Default::default());
    let text = gerber.iter().find(|(n, _)| n.ends_with("-In1_Cu.gbr")).map(|(_, t)| t).expect("the plane's Gerber");
    let regions: Vec<Vec<Point>> = coppercraft_gerber::read::read_text("rings-In1_Cu.gbr", text)
        .objs
        .into_iter()
        .filter_map(|o| match o.geom {
            coppercraft_gerber::read::Geom::Poly(pts) => Some(pts),
            _ => None,
        })
        .collect();
    check_aligned_cutout_fill(&kicad, "the exported KiCad plane with a duplicate cutout vertex", 0);
    check_aligned_cutout_fill(&regions, "the exported Gerber plane with a duplicate cutout vertex", 0);
    assert_eq!(ring_double_area(&regions[0]).abs(), ring_double_area(&kicad[0]).abs(), "the Gerber and KiCad plane regions differ in area");
}

fn angled_cutouts() -> Vec<Vec<Point>> {
    vec![diamond(8.0, 10.0, 3.0), diamond(20.0, 12.0, 3.0)]
}

/// The plane with two angled cutouts keeps its copper and both holes, with no slit running along
/// or across another edge.
#[test]
fn exported_plane_with_angled_holes_keeps_its_copper_and_has_no_slit() {
    let cuts = angled_cutouts();
    let (dir, files) = write(plane_with_cutouts(cuts.clone()), "rings-angled");
    let fills = plane_fills(&files.boards[0]);
    std::fs::remove_dir_all(dir).ok();
    let holes = [pt(mm(8.0), mm(11.0)), pt(mm(20.0), mm(13.0))];
    let copper = [pt(mm(3.0), mm(20.0)), pt(mm(12.0), mm(15.0)), pt(mm(18.0), mm(9.0))];
    check_cutout_fill(&fills, &cuts, &holes, &copper, "the exported plane with angled holes", 0);
}

/// Two angled cutouts that touch at a corner leave both holes and all the copper around them, with
/// no zero-length edge and no slit running along or across another edge.
#[test]
fn exported_plane_with_touching_angled_holes_keeps_its_copper_and_has_no_slit() {
    let cuts = vec![diamond(8.0, 10.0, 3.0), diamond(14.0, 10.0, 3.0)];
    let (dir, files) = write(plane_with_cutouts(cuts.clone()), "rings-angled-touching");
    let fills = plane_fills(&files.boards[0]);
    std::fs::remove_dir_all(dir).ok();
    let holes = [pt(mm(8.0), mm(11.0)), pt(mm(14.0), mm(11.0))];
    let copper = [pt(mm(3.0), mm(20.0)), pt(mm(11.0), mm(11.0)), pt(mm(25.0), mm(20.0))];
    check_cutout_fill(&fills, &cuts, &holes, &copper, "the exported plane with touching angled holes", 0);
}

/// KiCad finds nothing wrong with the exported angled cutouts before or after its own refill, and
/// the refill keeps one connected fill with both holes and no slit.
#[test]
fn kicad_refills_plane_with_angled_cutouts_without_a_slit() {
    let Some(cli) = kicad_cli() else { return coppercraft_skips::skip("kicad_refills_plane_with_angled_cutouts_without_a_slit", "kicad-cli") };
    let cuts = angled_cutouts();
    let (dir, files) = write(plane_with_cutouts(cuts.clone()), "rings-angled-drc");
    let before = faults(&cli, &dir, &files.boards[0], false);
    let after = faults(&cli, &dir, &files.boards[0], true);
    let fills = plane_fills(&files.boards[0]);
    std::fs::remove_dir_all(dir).ok();
    let holes = [pt(mm(8.0), mm(11.0)), pt(mm(20.0), mm(13.0))];
    let copper = [pt(mm(3.0), mm(20.0)), pt(mm(12.0), mm(15.0)), pt(mm(18.0), mm(9.0))];
    assert!(before.is_empty(), "KiCad finds a fault in the angled plane before a refill: {before:#?}");
    assert!(after.is_empty(), "KiCad finds a fault in the angled plane after a refill: {after:#?}");
    check_cutout_fill(&fills, &cuts, &holes, &copper, "KiCad's refilled angled plane", 2 * mm(0.1) as i128 * mm(0.1) as i128);
}

/// KiCad finds nothing wrong with the exported plane before or after its own refill, and the refill
/// keeps one connected fill with both holes and no slit.
#[test]
fn kicad_refills_plane_with_aligned_cutouts_without_a_slit() {
    let Some(cli) = kicad_cli() else { return coppercraft_skips::skip("kicad_refills_plane_with_aligned_cutouts_without_a_slit", "kicad-cli") };
    let (dir, files) = write(plane_with_aligned_cutouts(), "rings-cutouts-drc");
    let before = faults(&cli, &dir, &files.boards[0], false);
    let after = faults(&cli, &dir, &files.boards[0], true);
    let fills = plane_fills(&files.boards[0]);
    std::fs::remove_dir_all(dir).ok();
    assert!(before.is_empty(), "KiCad finds a fault in the plane before a refill: {before:#?}");
    assert!(after.is_empty(), "KiCad finds a fault in the plane after a refill: {after:#?}");
    check_aligned_cutout_fill(&fills, "KiCad's refilled plane", 2 * mm(0.1) as i128 * mm(0.1) as i128);
}
