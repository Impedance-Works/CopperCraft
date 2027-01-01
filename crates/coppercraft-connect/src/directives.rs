//! What a directive (Parameter Set) belongs to when its tip is not exactly on a line: Altium's
//! sheets hold tips a few mil off the blanket they set.

use super::{entry_point, port_ends};
use coppercraft_model::contact::CONTACT_REACH;
use coppercraft_model::geom::{Point, distance_to_segment};
use coppercraft_model::impedance;
use coppercraft_model::pcb::{Board, RuleKind};
use coppercraft_model::pairs;
use coppercraft_model::rules::{ObjectInfo, ObjectKind};
use coppercraft_model::sch::{Blanket, Item, Kind, Sheet};
use coppercraft_model::{Id, Param, Project};
use std::collections::{BTreeSet, HashMap, HashSet};

/// How far off a blanket's outline a directive still sets the blanket (10 mil). LimeSDR-USB 1v4 has
/// directives up to 7.7 mil off that Altium applied to its board, and none from there to 15 mil.
const BLANKET_REACH: f64 = 254_000.0;

fn off_line(points: &[Point], at: Point) -> f64 {
    points.windows(2).map(|w| distance_to_segment(at, w[0], w[1])).fold(f64::INFINITY, f64::min)
}

fn off_edge(blanket: &Blanket, at: Point) -> f64 {
    let ends = [blanket.points.last(), blanket.points.first()].map(|p| p.copied().unwrap_or_default());
    if blanket.points.is_empty() { f64::INFINITY } else { off_line(&blanket.points, at).min(off_line(&ends, at)) }
}

/// True when `at` lies on the outline of `blanket`.
pub fn on_edge(blanket: &Blanket, at: Point) -> bool {
    off_edge(blanket, at) < 1.0
}

/// Whether `at` is a point of a net or bus, so a directive there is the net's.
fn on_net(sheet: &Sheet, at: Point) -> bool {
    let near = |p: Point| p.distance(at) <= CONTACT_REACH;
    sheet.items.iter().any(|i| match &i.kind {
        Kind::Wire { points, .. } => off_line(points, at) <= CONTACT_REACH,
        Kind::Bus { points, .. } => off_line(points, at) < 1.0,
        Kind::NetLabel(l) => near(l.at),
        Kind::PowerPort(p) => near(p.at),
        Kind::Port(p) => port_ends(p).into_iter().any(near),
        Kind::SheetSymbol(s) => s.entries.iter().any(|e| near(entry_point(s, e))),
        Kind::Component(c) => c.symbol.pins.iter().any(|p| (p.part == 0 || p.part == c.part) && near(c.placement.apply(p.hot()))),
        _ => false,
    })
}

/// Whether a directive with its tip `at` sets `blanket`: on its outline, or a little off it when
/// no net is there and no other blanket is nearer.
pub fn sets_blanket(sheet: &Sheet, blanket: &Blanket, at: Point) -> bool {
    let d = off_edge(blanket, at);
    d < 1.0 || d <= BLANKET_REACH && !on_net(sheet, at) && !sheet.items.iter().any(|i| matches!(&i.kind, Kind::Blanket(b) if off_edge(b, at) < d))
}

/// Whether a directive with its tip `at` sets any blanket of `sheet`.
pub fn sets_a_blanket(sheet: &Sheet, at: Point) -> bool {
    sheet.items.iter().any(|i| matches!(&i.kind, Kind::Blanket(b) if sets_blanket(sheet, b, at)))
}

/// The nets with a pin, whole wire, label, power port or port inside the blanket `id` on
/// `sheet`. One that only touches the outline is not inside, as in Altium. On a sheet that several
/// channels use, `project` may be the drawn one: then it is the nets of every channel.
pub fn nets_in(project: &Project, netlist: &super::Netlist, sheet: usize, id: Id) -> BTreeSet<String> {
    let Some(sh) = project.sheets.get(sheet) else { return Default::default() };
    let Some(Kind::Blanket(bl)) = sh.items.iter().find(|i| i.id == id).map(|i| &i.kind) else { return Default::default() };
    let covers = |p: Point| bl.contains(p) && !on_edge(bl, p);
    let compiled = project.sheets.len() == netlist.drawn.len();
    let sheets: Vec<usize> = if compiled { vec![sheet] } else { (0..netlist.drawn.len()).filter(|&i| netlist.drawn[i] == sheet).collect() };
    let pins: HashSet<(&str, &str)> = sh.items.iter().filter_map(|i| if let Kind::Component(c) = &i.kind { Some(c) } else { None })
        .flat_map(|c| c.symbol.pins.iter().filter(|p| (p.part == 0 || p.part == c.part) && covers(c.placement.apply(p.hot()))).map(|p| (c.designator.as_str(), p.number.as_str())))
        .collect();
    let drawn = |d: &'_ str| -> Option<&str> { if compiled { None } else { netlist.drawn_names.get(d).map(String::as_str) } };
    let mut out: BTreeSet<String> = netlist.nets.iter().filter(|_| !pins.is_empty())
        .filter(|n| n.pins.iter().any(|p| pins.contains(&(drawn(&p.designator).unwrap_or(&p.designator), p.pin.as_str()))))
        .map(|n| n.name.clone()).collect();
    for it in &sh.items {
        let inside = match &it.kind {
            // One that only crosses the outline does not bring its net: Altium's boards leave it out.
            Kind::Wire { points, .. } => points.iter().all(|p| covers(*p)),
            Kind::NetLabel(l) => covers(l.at),
            Kind::PowerPort(p) => covers(p.at),
            Kind::Port(p) => covers(p.at),
            _ => false,
        };
        if inside {
            out.extend(sheets.iter().filter_map(|&si| netlist.items.get(&(si, it.id)).cloned()));
        }
    }
    out
}

/// A board object standing for a net, pair or class when a rule scope is asked about it.
struct Mark {
    net: Option<String>,
    classes: Vec<String>,
    pair: Option<String>,
    pair_classes: Vec<String>,
}

impl ObjectInfo for Mark {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Track
    }
    fn net(&self) -> Option<&str> {
        self.net.as_deref()
    }
    fn net_classes(&self) -> &[String] {
        &self.classes
    }
    fn diff_pair(&self) -> Option<&str> {
        self.pair.as_deref()
    }
    fn diff_pair_classes(&self) -> &[String] {
        &self.pair_classes
    }
}

fn pair_classes(board: &Board, pair: &str) -> Vec<String> {
    std::iter::once("All Differential Pairs".to_string())
        .chain(board.pair_classes.iter().filter(|c| c.pairs.iter().any(|p| p.eq_ignore_ascii_case(pair))).map(|c| c.name.clone()))
        .collect()
}

fn net_mark(board: &Board, net: &str) -> Mark {
    let classes = board.classes.iter().filter(|c| c.nets.iter().any(|n| n.eq_ignore_ascii_case(net))).map(|c| c.name.clone()).collect();
    let pair = pairs::diff_pairs(board).into_iter().find(|p| {
        board.net_name(p.pos).is_some_and(|n| n.eq_ignore_ascii_case(net)) || board.net_name(p.neg).is_some_and(|n| n.eq_ignore_ascii_case(net))
    }).map(|p| p.name);
    let pair_classes = pair.as_deref().map_or_else(Vec::new, |p| pair_classes(board, p));
    Mark { net: Some(net.to_string()), classes, pair, pair_classes }
}

fn pair_mark(board: &Board, pair: &str) -> Mark {
    Mark { net: None, classes: vec![], pair: Some(pair.to_string()), pair_classes: pair_classes(board, pair) }
}

fn class_mark(class: &str) -> Mark {
    Mark { net: None, classes: vec![class.to_string()], pair: None, pair_classes: vec![] }
}

fn rule_targets(board: &Board, marks: &[Mark]) -> Vec<f64> {
    if marks.is_empty() {
        return vec![];
    }
    let mut out = vec![];
    for rule in board.rules.iter().filter(|r| r.enabled()) {
        if !matches!(rule.kind(), RuleKind::Width | RuleKind::DiffPairsRouting) {
            continue;
        }
        let Some(name) = rule.get("IMPEDANCEPROFILE") else { continue };
        let Some(p) = board.impedance.iter().find(|p| p.name.eq_ignore_ascii_case(name)) else { continue };
        if p.differential && p.target > 0.0 && p.target.is_finite() && marks.iter().any(|m| rule.applies(m, None)) {
            out.push(p.target);
        }
    }
    out
}

fn board_target(project: &Project, nets: &BTreeSet<String>, classes: &BTreeSet<String>, pairs_wanted: &BTreeSet<String>) -> Option<f64> {
    if nets.is_empty() && classes.is_empty() && pairs_wanted.is_empty() {
        return None;
    }
    let mut targets: Vec<f64> = vec![];
    for board in &project.boards {
        let mut marks: Vec<Mark> = vec![];
        for net in nets {
            marks.push(net_mark(board, net));
        }
        for class in classes {
            marks.push(class_mark(class));
            if let Some(c) = board.classes.iter().find(|c| c.name.eq_ignore_ascii_case(class)) {
                marks.extend(c.nets.iter().map(|n| net_mark(board, n)));
            }
        }
        for pair in pairs_wanted {
            marks.push(pair_mark(board, pair));
            for p in pairs::diff_pairs(board).into_iter().filter(|p| p.name.eq_ignore_ascii_case(pair)) {
                if let Some(n) = board.net_name(p.pos) {
                    marks.push(net_mark(board, n));
                }
                if let Some(n) = board.net_name(p.neg) {
                    marks.push(net_mark(board, n));
                }
            }
        }
        for z in rule_targets(board, &marks) {
            if !targets.iter().any(|x: &f64| (x - z).abs() < 1e-6) {
                targets.push(z);
            }
        }
    }
    if targets.len() == 1 { Some(targets[0]) } else { None }
}

fn add_params(params: &[Param], classes: &mut BTreeSet<String>, pairs_wanted: &mut BTreeSet<String>) {
    for q in params {
        if q.name.eq_ignore_ascii_case("ClassName") && !q.value.trim().is_empty() {
            classes.insert(q.value.trim().to_string());
        }
        if ["DifferentialPair", "DifferentialPairs"].iter().any(|n| q.name.eq_ignore_ascii_case(n)) {
            let v = q.value.trim();
            if !v.is_empty() && !v.eq_ignore_ascii_case("true") && !v.eq_ignore_ascii_case("false") {
                pairs_wanted.insert(v.to_string());
            }
        }
    }
}

fn set_nets(project: &Project, netlist: &super::Netlist, sheet: usize, item: &Item, at: Point) -> BTreeSet<String> {
    let mut nets = BTreeSet::new();
    if let Some(n) = netlist.directives.get(&(sheet, item.id)) {
        nets.insert(n.clone());
    }
    if let Some(ns) = netlist.bus_directives.get(&(sheet, item.id)) {
        nets.extend(ns.iter().cloned());
    }
    for n in netlist.nets_at(sheet, item.id) {
        nets.insert(n.to_string());
    }
    if let Some(sh) = project.sheets.get(sheet) {
        for other in &sh.items {
            if let Kind::Blanket(bl) = &other.kind && sets_blanket(sh, bl, at) {
                nets.extend(nets_in(project, netlist, sheet, other.id));
            }
        }
    }
    nets
}

fn item_target(project: &Project, netlist: &super::Netlist, sheet: usize, item: &Item) -> Option<String> {
    let mut classes = BTreeSet::new();
    let mut pairs_wanted = BTreeSet::new();
    let nets = match &item.kind {
        Kind::ParameterSet(p) if p.is_diff_pair() => {
            if let Some(v) = impedance::param_label(&p.params) {
                return Some(v);
            }
            add_params(&p.params, &mut classes, &mut pairs_wanted);
            set_nets(project, netlist, sheet, item, p.at)
        }
        Kind::Blanket(b) if b.is_diff_pair() => {
            if let Some(v) = impedance::param_label(&b.params) {
                return Some(v);
            }
            add_params(&b.params, &mut classes, &mut pairs_wanted);
            nets_in(project, netlist, sheet, item.id)
        }
        _ => return None,
    };
    board_target(project, &nets, &classes, &pairs_wanted).map(impedance::target_label)
}

/// The impedance value shown inside the differential pair mark `id` on `sheet`, if one is known:
/// the directive's or blanket's own `Impedance` first, else the board rule for its net, pair or
/// class. None when no answer or when the rules disagree.
pub fn diff_pair_value(project: &Project, netlist: &super::Netlist, sheet: usize, id: Id) -> Option<String> {
    let sh = project.sheets.get(sheet)?;
    let item = sh.items.iter().find(|i| i.id == id)?;
    item_target(project, netlist, sheet, item)
}

/// The value for every differential pair mark on `sheet`, by item id. Marks with no value are left out.
pub fn diff_pair_values(project: &Project, netlist: &super::Netlist, sheet: usize) -> HashMap<u64, String> {
    let Some(sh) = project.sheets.get(sheet) else { return Default::default() };
    sh.items.iter().filter(|i| matches!(&i.kind, Kind::ParameterSet(p) if p.is_diff_pair()) || matches!(&i.kind, Kind::Blanket(b) if b.is_diff_pair()))
        .filter_map(|i| Some((i.id.0, item_target(project, netlist, sheet, i)?))).collect()
}

#[cfg(test)]
mod tests {
    use coppercraft_model::geom::{Point, pt};
    use coppercraft_model::impedance::ImpedanceProfile;
    use coppercraft_model::pcb::{Board, DiffPair, Rule, RuleKind};
    use coppercraft_model::sch::{Blanket, Component, Item, Kind, ParameterSet, Sheet};
    use coppercraft_model::{Id, Param, Project};

    const MIL: i64 = 25_400;

    fn sheet(kinds: Vec<Kind>) -> Sheet {
        let items = kinds.into_iter().enumerate().map(|(i, kind)| Item { id: Id(i as u64 + 1), origin: None, style: Default::default(), kind }.into()).collect();
        Sheet { name: "Main".into(), items, ..Default::default() }
    }
    fn blanket(x: i64) -> Kind {
        Kind::Blanket(Blanket { points: vec![pt(x, 0), pt(x + 1000 * MIL, 0), pt(x + 1000 * MIL, 1000 * MIL), pt(x, 1000 * MIL)], ..Default::default() })
    }
    fn wire(y: i64) -> Kind {
        Kind::Wire { points: vec![pt(-500 * MIL, y), pt(-4 * MIL, y)], style: Default::default() }
    }
    fn sets(s: &Sheet, x: i64, y: i64) -> Vec<u64> {
        s.items.iter().filter(|i| matches!(&i.kind, Kind::Blanket(b) if super::sets_blanket(s, b, pt(x, y)))).map(|i| i.id.0).collect()
    }

    #[test]
    fn a_directive_a_few_mil_off_a_blanket_sets_the_nearest_one_unless_it_is_on_a_net() {
        let s = sheet(vec![blanket(0), blanket(1012 * MIL), wire(500 * MIL)]);
        assert_eq!(sets(&s, 0, 300 * MIL), [1], "on the edge");
        assert_eq!(sets(&s, -77 * MIL / 10, 300 * MIL), [1], "LimeSDR-USB has one 7.7 mil off");
        assert_eq!(sets(&s, -15 * MIL, 300 * MIL), [0; 0], "too far");
        assert_eq!(sets(&s, 1004 * MIL, 300 * MIL), [1]);
        assert_eq!(sets(&s, 1008 * MIL, 300 * MIL), [2]);
        assert_eq!(sets(&s, -4 * MIL, 500 * MIL), [0; 0], "on a wire's end");
    }

    #[test]
    fn a_directive_or_net_label_a_rounding_error_off_a_wire_is_on_its_net() {
        let on = |label_dy: i64, dy: i64| {
            let mut s = sheet(vec![wire(0)]);
            let label = coppercraft_model::sch::Label { at: pt(-300 * MIL, label_dy), text: "RF".into(), angle: 0.0, size: 0, justify: Default::default(), font: Default::default() };
            let set = ParameterSet { at: pt(-200 * MIL, dy), angle: 0.0, name: String::new(), params: vec![Param { name: "ClassName".into(), value: "RF".into() }], ..Default::default() };
            // A resistor pin at the wire's end, so the net has a pin.
            let part = coppercraft_parts::Library::default().get("RES-0603").unwrap().clone();
            let mut c = Component { designator: "R1".into(), part: 1, part_count: 1, placement: Default::default(), symbol: part.symbol, lib_ref: part.id, description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default() };
            c.placement.at = pt(-4 * MIL, 0) - c.symbol.pins[0].hot();
            for (id, kind) in [(7, Kind::Component(c)), (8, Kind::NetLabel(label)), (9, Kind::ParameterSet(set))] {
                s.items.push(Item { id: Id(id), origin: None, style: Default::default(), kind }.into());
            }
            let mut p = Project::new("t");
            p.sheets.push(s.into());
            let n = crate::netlist(&p);
            (n.directives.get(&(0, Id(9))).cloned(), n.net_of("R1", "1").is_some_and(|n| n == "RF"), n.loose_labels.is_empty())
        };
        let rf = || Some("RF".to_string());
        assert_eq!(on(0, 0), (rf(), true, true));
        assert_eq!(on(0, 33), (rf(), true, true));
        assert_eq!(on(33, 0), (rf(), true, true), "LimeSDR-USB's TXRF1_2BB_P label");
        assert_eq!(on(33, 33), (rf(), true, true));
        assert_eq!(on(0, 29 * MIL / 10), (None, true, true), "Altium leaves one 2.9 mil off");
        assert_eq!(on(29 * MIL / 10, 0), (None, false, false), "a label that far off names nothing");
    }

    /// LimeSDR-USB 1v4 puts its DDR2 data and address nets in classes with a directive on each bus.
    #[test]
    fn a_directive_on_a_bus_gives_its_parameters_to_every_net_in_the_bus() {
        let build = |bus: &str, tip_y: i64| {
            let mut s = sheet(vec![Kind::Bus { points: vec![pt(0, 0), pt(0, 3000 * MIL), pt(1000 * MIL, 3000 * MIL)], style: Default::default() }]);
            let mut push = |kind| s.items.push(Item { id: Id(s.items.len() as u64 + 1), origin: None, style: Default::default(), kind }.into());
            let label = |x, y, text: &str| Kind::NetLabel(coppercraft_model::sch::Label { at: pt(x, y), text: text.into(), angle: 0.0, size: 0, justify: Default::default(), font: Default::default() });
            // Three resistors on nets D0, D1 and D9; only the first two are in the bus.
            for (i, net) in ["D0", "D1", "D9"].into_iter().enumerate() {
                let y = 500 * MIL * (i as i64 + 1);
                let part = coppercraft_parts::Library::default().get("RES-0603").unwrap().clone();
                let hot = part.symbol.pins[0].hot();
                push(Kind::Component(Component { designator: format!("R{}", i + 1), part: 1, part_count: 1, placement: coppercraft_model::geom::Placement { at: pt(600 * MIL - hot.x, y - hot.y), rotation: 0.0, mirror: false }, symbol: part.symbol, lib_ref: part.id, description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default() }));
                push(Kind::Wire { points: vec![pt(100 * MIL, y), pt(600 * MIL, y)], style: Default::default() });
                push(Kind::BusEntry { a: pt(100 * MIL, y), b: pt(0, y - 100 * MIL) });
                push(label(200 * MIL, y, net));
            }
            // The name is on the far leg of the bus.
            push(label(500 * MIL, 3000 * MIL, bus));
            push(Kind::ParameterSet(ParameterSet { at: pt(0, tip_y), angle: 0.0, name: String::new(), params: vec![Param { name: "ClassName".into(), value: "DQ".into() }], ..Default::default() }));
            let mut p = Project::new("T");
            p.sheets.push(s.into());
            crate::netlist(&p)
        };
        let in_class = |n: &crate::Netlist| n.params.iter().filter(|(_, p)| coppercraft_model::param(p, "ClassName") == Some("DQ")).map(|(n, _)| n.clone()).collect::<Vec<_>>();
        let n = build("D[0..2]", 2500 * MIL);
        assert_eq!((in_class(&n), n.warnings.len()), (vec!["D0".to_string(), "D1".into()], 0), "{:?}", n.warnings);
        assert_eq!(in_class(&build("D[2..0]", 2500 * MIL)).len(), 2, "written high to low");
        // A bus with no range names no nets, and a tip off the bus is on nothing.
        for n in [build("DATA", 2500 * MIL), build("D[0..2]", 3500 * MIL)] {
            assert_eq!((in_class(&n).len(), n.warnings.len()), (0, 1), "{:?}", n.warnings);
        }
    }

    fn pair_set(at: Point, params: Vec<Param>) -> Kind {
        Kind::ParameterSet(ParameterSet { at, angle: 0.0, name: "DIFFPAIR".into(), params, ..Default::default() })
    }

    fn project_with(kind: Kind) -> Project {
        let mut p = Project::new("T");
        p.sheets.push(sheet(vec![kind]).into());
        p
    }

    fn board_with_rules(rules: Vec<Rule>, profiles: Vec<ImpedanceProfile>) -> Board {
        Board {
            nets: vec![coppercraft_model::pcb::Net { name: "D_P".into() }, coppercraft_model::pcb::Net { name: "D_N".into() }],
            pairs: vec![DiffPair { name: "D".into(), positive: "D_P".into(), negative: "D_N".into() }],
            rules,
            impedance: profiles,
            ..Default::default()
        }
    }

    fn rule(target: &str, scope: &str, priority: i64) -> Rule {
        let mut r = Rule::new(RuleKind::DiffPairsRouting, &format!("rule {priority}"), priority);
        r.set_scope1(scope);
        r.set("IMPEDANCEPROFILE", target);
        r
    }

    #[test]
    fn a_diff_pair_mark_shows_the_impedance_on_the_directive_or_blanket_itself() {
        let p = project_with(pair_set(pt(0, 0), vec![Param { name: "Impedance".into(), value: "90R diff".into() }]));
        let nl = crate::netlist(&p);
        assert_eq!(super::diff_pair_value(&p, &nl, 0, Id(1)).as_deref(), Some("90Ω"));
        let blanket = Kind::Blanket(Blanket {
            points: vec![pt(0, 0), pt(1000 * MIL, 0), pt(1000 * MIL, 1000 * MIL), pt(0, 1000 * MIL)],
            name: "DIFFPAIR".into(),
            params: vec![Param { name: "Impedance".into(), value: "100R diff".into() }],
            ..Default::default()
        });
        let p = project_with(blanket);
        let nl = crate::netlist(&p);
        assert_eq!(super::diff_pair_value(&p, &nl, 0, Id(1)).as_deref(), Some("100Ω"));
    }

    #[test]
    fn a_diff_pair_mark_shows_the_impedance_of_its_boards_rule() {
        let mut p = project_with(pair_set(pt(0, 0), vec![]));
        p.boards.push(board_with_rules(
            vec![rule("90R", "InDifferentialPair('D')", 1)],
            vec![ImpedanceProfile { name: "90R".into(), differential: true, target: 90.0, ..Default::default() }],
        ).into());
        let mut nl = crate::Netlist::default();
        nl.directives.insert((0, Id(1)), "D_P".into());
        assert_eq!(super::diff_pair_value(&p, &nl, 0, Id(1)).as_deref(), Some("90Ω"));

        // The same lookup for a blanket's own differential pair mark, through the nets it covers.
        let bl = Kind::Blanket(Blanket {
            points: vec![pt(0, 0), pt(1000 * MIL, 0), pt(1000 * MIL, 1000 * MIL), pt(0, 1000 * MIL)],
            name: "DIFFPAIR".into(),
            ..Default::default()
        });
        let mut p = project_with(bl);
        p.sheets[0].items.push(Item { id: Id(2), origin: None, style: Default::default(), kind: Kind::Wire { points: vec![pt(100 * MIL, 100 * MIL), pt(900 * MIL, 100 * MIL)], style: Default::default() } }.into());
        p.boards.push(board_with_rules(
            vec![rule("90R", "InNet('D_P')", 1)],
            vec![ImpedanceProfile { name: "90R".into(), differential: true, target: 90.0, ..Default::default() }],
        ).into());
        let mut nl = crate::Netlist::default();
        nl.drawn = vec![0];
        nl.items.insert((0, Id(2)), "D_P".into());
        assert_eq!(super::diff_pair_value(&p, &nl, 0, Id(1)).as_deref(), Some("90Ω"));
    }

    #[test]
    fn conflicting_rules_single_ended_profiles_and_no_rule_leave_the_plain_mark() {
        let mut p = project_with(pair_set(pt(0, 0), vec![]));
        p.boards.push(board_with_rules(
            vec![rule("90R", "InNet('D_P')", 1), rule("100R", "InNet('D_P')", 2)],
            vec![
                ImpedanceProfile { name: "90R".into(), differential: true, target: 90.0, ..Default::default() },
                ImpedanceProfile { name: "100R".into(), differential: true, target: 100.0, ..Default::default() },
            ],
        ).into());
        let mut nl = crate::Netlist::default();
        nl.directives.insert((0, Id(1)), "D_P".into());
        assert_eq!(super::diff_pair_value(&p, &nl, 0, Id(1)), None, "two different answers");

        let mut p = project_with(pair_set(pt(0, 0), vec![]));
        p.boards.push(board_with_rules(
            vec![rule("50R", "InNet('D_P')", 1)],
            vec![ImpedanceProfile { name: "50R".into(), differential: false, target: 50.0, ..Default::default() }],
        ).into());
        assert_eq!(super::diff_pair_value(&p, &nl, 0, Id(1)), None, "single-ended profile");

        let mut p = project_with(pair_set(pt(0, 0), vec![]));
        p.boards.push(board_with_rules(vec![], vec![]).into());
        assert_eq!(super::diff_pair_value(&p, &nl, 0, Id(1)), None, "no rule");
    }
}
