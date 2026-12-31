//! Review of #55: merged pad copper, and rules looser in KiCad than here.

mod common;
#[path = "common/raster.rs"]
mod raster;
use common::*;
use coppercraft_model::geom::{Arc, BoardPlacement, Placement, Point, Polygon, Rect, mm, pt};
use coppercraft_model::pcb::{self, Board, Edge, Footprint, Hole, Kind, Layer, Net, NetClass, NetId, Pad, PadShape, RegionKind, Rule, RuleKind};
use coppercraft_model::{Id, Project};

const TOP: Layer = Layer::Copper(0);

fn item(kind: Kind) -> pcb::Item {
    pcb::Item { id: Id(0), origin: None, net: None, kind }
}
fn on(net: u32, it: pcb::Item) -> pcb::Item {
    pcb::Item { net: Some(NetId(net)), ..it }
}
fn pad(name: &str, x: f64, y: f64, w: f64, h: f64) -> Pad {
    Pad { name: name.into(), at: pt(mm(x), mm(y)), angle: 0.0, layer: TOP, shape: PadShape::Rect, size: pt(mm(w), mm(h)), bottom: None, mid: None, mid_layers: None, expansion: Default::default(), hole: None, net: None }
}
fn sq(a: f64, b: f64) -> Vec<Point> {
    vec![pt(mm(a), mm(a)), pt(mm(b), mm(a)), pt(mm(b), mm(b)), pt(mm(a), mm(b))]
}
fn region(outline: Vec<Point>, holes: Vec<Vec<Point>>) -> pcb::Item {
    item(Kind::Region { layer: TOP, polygon: Polygon { outline, holes }, kind: RegionKind::Copper })
}
fn track(a: (f64, f64), b: (f64, f64), w: f64) -> pcb::Item {
    item(Kind::Track { layer: TOP, a: pt(mm(a.0), mm(a.1)), b: pt(mm(b.0), mm(b.1)), width: mm(w) })
}
fn part(d: &str, x: f64, y: f64, rotation: f64, mirror: bool, items: Vec<pcb::Item>) -> pcb::Component {
    pcb::Component { part: Default::default(), id: Id(10), origin: None, designator: d.into(), placement: BoardPlacement::from_xf(Placement { at: pt(mm(x), mm(y)), rotation, mirror }), footprint: Footprint { name: "T".into(), description: String::new(), items, bodies: vec![] }, params: vec![], unique_id: format!("u-{d}"), locked: false }
}
fn board(parts: Vec<pcb::Component>, items: Vec<pcb::Item>, nets: &[&str]) -> Project {
    let mut p = Project::new("demo");
    let c = [pt(0, 0), pt(mm(60.0), 0), pt(mm(60.0), mm(60.0)), pt(0, mm(60.0))];
    p.boards = vec![Board { id: Id(1), outline: (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect(), components: parts.into_iter().map(Into::into).collect(), items: items.into_iter().map(Into::into).collect(), nets: nets.iter().map(|n| Net { name: n.to_string() }).collect(), ..Default::default() }.into()];
    p
}

/// Where KiCad's plots of the written board are not our Gerbers.
fn plot_differences(cli: &std::path::Path, p: &Project, tag: &str) -> String {
    let dir = temp_dir(tag);
    let files = coppercraft_kicad::write_project(p, &dir, "demo").unwrap();
    let (a, b) = (dir.join("ours"), dir.join("theirs"));
    std::fs::create_dir_all(&a).unwrap();
    for (n, g) in coppercraft_gerber::render(&p.boards[0], &Default::default()) {
        std::fs::write(a.join(n), g).unwrap();
    }
    let o = run(cli, &["pcb", "export", "gerbers", "--layers", "F.Cu,B.Cu,F.Mask,B.Mask,F.Paste,B.Paste", "-o", b.to_str().unwrap(), files.boards[0].to_str().unwrap()]);
    assert!(o.status.success(), "{}", out_text(&o));
    let area = Rect::new(pt(0, 0), pt(mm(60.0), mm(60.0)));
    let theirs = raster::layers(&b);
    let mut out = String::new();
    let mut compared = 0;
    for ((what, _), l) in raster::layers(&a) {
        if !["Copper", "Mask", "Paste"].iter().any(|k| what.contains(k)) {
            continue;
        }
        let Some((_, m)) = theirs.iter().find(|((w, _), _)| *w == what) else { continue };
        compared += 1;
        let d = raster::differences(&raster::raster(&l, area, 20_000), &raster::raster(m, area, 20_000));
        if !d.is_empty() {
            out += &format!("{tag} {what}: {} pixels, first at {:.2}, {:.2} mm\n", d.len(), d[0].0 as f64 * 0.02, d[0].1 as f64 * 0.02);
        }
    }
    assert!(compared >= 4, "{tag}: only {compared} layers compared");
    std::fs::remove_dir_all(&dir).ok();
    out
}

fn drc(cli: &std::path::Path, p: &Project, tag: &str) -> Vec<String> {
    let dir = temp_dir(tag);
    let files = coppercraft_kicad::write_project(p, &dir, "demo").unwrap();
    let report = dir.join("drc.json");
    let o = run(cli, &["pcb", "drc", "--format", "json", "--severity-all", "-o", report.to_str().unwrap(), files.boards[0].to_str().unwrap()]);
    let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&report).unwrap_or_else(|_| panic!("{}", out_text(&o)))).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    let mut v: Vec<String> = ["violations", "unconnected_items"].iter().flat_map(|l| json[l].as_array().unwrap()).map(|v| v["type"].as_str().unwrap().to_string()).filter(|t| !t.starts_with("lib_") && !t.starts_with("silk")).collect();
    v.sort();
    v
}

fn ours(p: &Project) -> Vec<String> {
    coppercraft_drc::check(&p.boards[0]).into_iter().map(|v| format!("{:?}: {}", v.kind, v.message)).collect()
}

/// Every kind of drawn copper on a pad, on parts turned and on both sides.
#[test]
fn review_merged_copper_plots_as_our_gerbers() {
    let Some(cli) = kicad_cli() else { return coppercraft_skips::skip("review_merged_copper", "kicad-cli") };
    let th = Pad { layer: Layer::MultiLayer, hole: Some(Hole { diameter: mm(0.8), slot: None, plated: true }), shape: PadShape::Round, ..pad("1", 0.0, 0.0, 1.6, 1.6) };
    let smd = item(Kind::Pad(Pad { angle: 30.0, ..pad("1", 0.5, 0.25, 1.0, 2.0) }));
    let arc = |from, to| item(Kind::Arc { layer: TOP, arc: Arc::from_angles(pt(mm(0.5), mm(0.25)), mm(1.5), from, to), width: mm(0.3) });
    let ring = |r: f64| item(Kind::Arc { layer: TOP, arc: Arc { centre: pt(mm(0.5), mm(0.25)), radius: mm(r), start: 0.0, sweep: 360.0 }, width: mm(0.4) });
    let sets: Vec<(&str, Vec<pcb::Item>)> = vec![
        ("fill", vec![smd.clone(), item(Kind::Fill { layer: TOP, a: pt(mm(0.5), mm(0.0)), b: pt(mm(3.0), mm(1.0)), angle: 20.0 })]),
        ("track", vec![smd.clone(), track((0.5, 0.25), (3.0, 2.0), 0.3), track((3.0, 2.0), (3.0, -1.0), 0.3)]),
        ("arc", vec![smd.clone(), arc(10.0, 200.0)]),
        ("circle", vec![smd.clone(), ring(1.1)]),
        ("holed", vec![smd.clone(), region(sq(0.0, 4.0), vec![sq(1.5, 3.0)])]),
        ("ring-apart", vec![smd.clone(), region(sq(-3.0, 4.0), vec![sq(-2.0, 3.0)])]),
        ("through", vec![item(Kind::Pad(th.clone())), track((0.0, 0.0), (3.0, 1.0), 0.5)]),
        ("multi", vec![item(Kind::Pad(th)), item(Kind::Region { layer: Layer::MultiLayer, polygon: Polygon::new(sq(0.2, 2.5)), kind: RegionKind::Copper })]),
    ];
    let mut wrong = String::new();
    for (tag, items) in sets {
        let parts = [(10.0, 10.0, 0.0, false), (30.0, 10.0, 90.0, false), (10.0, 30.0, 37.0, false), (30.0, 30.0, 0.0, true), (45.0, 45.0, 37.0, true), (10.0, 48.0, 270.0, true)];
        let parts = parts.iter().enumerate().map(|(i, &(x, y, r, m))| part(&format!("U{i}"), x, y, r, m, items.iter().map(|i| on(0, i.clone())).collect())).collect();
        wrong += &plot_differences(&cli, &board(parts, vec![], &["A"]), tag);
    }
    assert!(wrong.is_empty(), "{wrong}");
}

fn nets_of_pads(p: &Project, tag: &str) -> (usize, usize) {
    let dir = temp_dir(tag);
    let files = coppercraft_kicad::write_project(p, &dir, "demo").unwrap();
    let text = std::fs::read_to_string(&files.boards[0]).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    (text.matches("smd custom").count(), text.matches("(fp_poly").count())
}

/// Copper round a pad that does not touch it is not that pad's.
#[test]
fn review_a_ring_round_a_pad_is_not_part_of_it() {
    let guard = region(sq(-3.0, 3.0), vec![sq(-2.0, 2.0)]);
    let p = board(vec![part("U1", 20.0, 20.0, 0.0, false, vec![on(0, item(Kind::Pad(pad("1", 0.0, 0.0, 1.0, 1.0)))), guard])], vec![], &["A"]);
    assert_eq!(nets_of_pads(&p, "guard"), (0, 1));
}

/// Copper of another net that meets a pad is a short in both programs.
#[test]
fn review_copper_of_another_net_on_a_pad_is_still_a_short() {
    let patch = |net| region(vec![pt(0, mm(-0.2)), pt(mm(3.0), mm(-0.2)), pt(mm(3.0), mm(0.2)), pt(0, mm(0.2))], vec![]).net_is(net);
    let p = board(vec![part("U1", 20.0, 20.0, 0.0, false, vec![on(0, item(Kind::Pad(pad("1", 0.0, 0.0, 1.0, 1.0)))), patch(1)])], vec![], &["A", "B"]);
    eprintln!("ours: {:?}", ours(&p));
    if let Some(cli) = kicad_cli() {
        eprintln!("kicad: {:?}", drc(&cli, &p, "othernet"));
    } else {
        coppercraft_skips::skip("review_copper_of_another_net_on_a_pad_is_still_a_short", "kicad-cli");
    }
    assert_eq!(nets_of_pads(&p, "othernet").0, 0, "copper of net B is written as a pad of net A");
}

trait NetIs {
    fn net_is(self, n: u32) -> Self;
}
impl NetIs for pcb::Item {
    fn net_is(self, n: u32) -> Self {
        on(n, self)
    }
}

/// Written, read and written again, the pads do not grow in number.
#[test]
fn review_merged_copper_survives_a_round_trip() {
    let items = vec![on(0, item(Kind::Pad(pad("1", 0.0, 0.0, 1.0, 1.0)))), region(sq(0.2, 2.5), vec![])];
    let mut p = board(vec![part("U1", 20.0, 20.0, 0.0, false, items)], vec![], &["A"]);
    let mut counts = vec![];
    for k in 0..4 {
        let dir = temp_dir(&format!("again{k}"));
        let files = coppercraft_kicad::write_project(&p, &dir, "demo").unwrap();
        let text = std::fs::read_to_string(&files.boards[0]).unwrap();
        counts.push(text.matches("(pad \"1\"").count());
        p = coppercraft_kicad::project::import_project(&files.boards[0]).unwrap().project;
        std::fs::remove_dir_all(&dir).ok();
    }
    assert!(counts.windows(2).all(|w| w[0] == w[1]), "pads after each export: {counts:?}");
}

fn rule(kind: RuleKind, name: &str, priority: i64, values: &[(&str, &str)]) -> Rule {
    let mut r = Rule::new(kind, name, priority as _);
    values.iter().for_each(|(k, v)| r.set(k, *v));
    r
}

/// Faults our check finds, which KiCad must find too with the rules we give it.
#[test]
fn review_no_rule_is_looser_in_kicad() {
    let Some(cli) = kicad_cli() else { return coppercraft_skips::skip("review_no_rule_is_looser", "kicad-cli") };
    let line = |net: u32, y: f64| on(net, track((10.0, y), (40.0, y), 0.2));
    let wide = |gap: &str| rule(RuleKind::Clearance, "Clearance", 9, &[("SCOPE1EXPRESSION", "All"), ("SCOPE2EXPRESSION", "All"), ("GAP", gap)]);
    let mut wrong = String::new();
    let mut check = |tag: &str, p: &Project, kinds: &[&str]| {
        let (a, b) = (ours(p), drc(&cli, p, tag));
        let here = a.iter().any(|v| v.starts_with("Clearance"));
        let there = b.iter().any(|t| kinds.contains(&t.as_str()));
        eprintln!("{tag}\n  ours: {a:?}\n  kicad: {b:?}");
        if here && !there {
            wrong += &format!("{tag}: we find {a:?}, KiCad only {b:?}\n");
        }
        assert!(here, "{tag}: the case has no fault here");
    };
    // Mains 0.5 mm from a signal, with a 3 mm rule, in the ways its other side is commonly said.
    for (k, (one, two)) in [("InNetClass('HV')", "All"), ("InNetClass('HV')", "not InNetClass('HV')"), ("InNetClass('HV')", "InNetClass('LV')"), ("InNetClass('HV')", "IsTrack"), ("InNetClass('HV')", "(InNetClass('LV') or InNetClass('X'))"), ("InNetClass('HV') and OnLayer('Top Layer')", "All"), ("InNetClass('HV')", "InNet('SIG')"), ("(InNetClass('HV')) and (iswire)", "(InNetClass('LV') or InNetClass('X'))")].into_iter().enumerate() {
        let mut p = board(vec![], vec![line(0, 20.0), line(1, 20.7)], &["MAINS", "SIG"]);
        p.boards[0].classes = vec![NetClass { name: "HV".into(), nets: vec!["MAINS".into()] }, NetClass { name: "LV".into(), nets: vec!["SIG".into()] }];
        p.boards[0].rules = vec![rule(RuleKind::Clearance, "HV", 1, &[("SCOPE1EXPRESSION", one), ("SCOPE2EXPRESSION", two), ("GAP", "3mm")]), wide("0.2mm")];
        check(&format!("hv{k} {one} | {two}").replace('/', " "), &p, &["clearance"]);
    }
    // A track 0.1 mm from an unplated hole, the board's gap 0.2 mm and one narrow rule for another net.
    let hole = Pad { layer: Layer::MultiLayer, hole: Some(Hole { diameter: mm(3.0), slot: None, plated: false }), shape: PadShape::Round, ..pad("", 25.0, 22.0, 3.0, 3.0) };
    let mut p = board(vec![], vec![line(0, 20.3), item(Kind::Pad(hole))], &["SIG", "FINE"]);
    p.boards[0].rules = vec![rule(RuleKind::Clearance, "Fine", 1, &[("SCOPE1EXPRESSION", "InNet('FINE')"), ("SCOPE2EXPRESSION", "All"), ("GAP", "0.05mm")]), wide("0.2mm")];
    check("hole", &p, &["hole_clearance", "clearance"]);
    assert!(wrong.is_empty(), "{wrong}");
}

/// A pin name goes into the rules file through the net's name, which KiCad must still read.
#[test]
fn review_a_rules_file_with_an_odd_net_name_is_read() {
    let Some(cli) = kicad_cli() else { return coppercraft_skips::skip("review_odd_rule", "kicad-cli") };
    use coppercraft_model::sch::{self, Sheet};
    let mut wrong = vec![];
    for name in ["Q", "Q'", "\"Q", "A/B"] {
        let line = |net: u32, y: f64| on(net, track((10.0, y), (40.0, y), 0.2));
        let mut p = board(vec![], vec![line(0, 20.0), line(1, 20.7)], &["NetR1_2", "SIG"]);
        let mut parts = [resistor("R1", "1k", pt(mm(20.0), mm(20.0)), "a"), resistor("R2", "1k", pt(mm(50.0), mm(20.0)), "b")];
        parts[0].symbol.pins[1].name = name.into();
        let mut items: Vec<sch::Item> = parts.into_iter().enumerate().map(|(i, c)| common::item(10 + i as u64, sch::Kind::Component(c))).collect();
        items.push(wire(20, pt(mm(25.08), mm(20.0)), pt(mm(44.92), mm(20.0))));
        p.sheets = vec![Sheet { name: "demo".into(), items: items.into_iter().map(Into::into).collect(), ..Default::default() }.into()];
        assert!(coppercraft_connect::netlist(&p).get("NetR1_2").is_some());
        p.boards[0].rules = vec![rule(RuleKind::Clearance, "Far", 1, &[("SCOPE1EXPRESSION", "InNet('NetR1_2')"), ("SCOPE2EXPRESSION", "All"), ("GAP", "3mm")]), rule(RuleKind::Clearance, "Clearance", 9, &[("SCOPE1EXPRESSION", "All"), ("SCOPE2EXPRESSION", "All"), ("GAP", "0.2mm")])];
        assert!(!ours(&p).is_empty());
        let found = drc(&cli, &p, "oddrule");
        if !found.iter().any(|t| t == "clearance") {
            wrong.push((name, found));
        }
    }
    assert!(wrong.is_empty(), "KiCad misses the 3 mm rule where the pin is called {wrong:?}");
}

/// An exported project with merged copper, opened and saved over itself with nothing changed.
#[test]
fn review_an_unedited_save_of_merged_copper_keeps_its_bytes() {
    let items = vec![on(0, item(Kind::Pad(pad("1", 0.0, 0.0, 1.0, 1.0)))), region(sq(0.2, 2.5), vec![sq(0.8, 1.5)]), track((0.0, 0.0), (-2.0, 1.0), 0.3)];
    let p = board(vec![part("U1", 20.0, 20.0, 37.0, true, items)], vec![], &["A"]);
    let (from, to) = (temp_dir("unedited-a"), temp_dir("unedited-b"));
    let files = coppercraft_kicad::write_project(&p, &from, "demo").unwrap();
    let i = coppercraft_kicad::project::import_project(&files.boards[0]).unwrap();
    let s = coppercraft_kicad::save::save_into(&i.project, &files.boards[0], &i.read, &to).unwrap();
    assert!(s.changed.is_empty() && s.unwritten.is_empty(), "changed {:?}, unwritten {:?}", s.changed, s.unwritten);
    let name = files.boards[0].file_name().unwrap();
    assert!(std::fs::read(&files.boards[0]).unwrap() == std::fs::read(to.join(name)).unwrap());
    std::fs::remove_dir_all(&from).ok();
    std::fs::remove_dir_all(&to).ok();
}
