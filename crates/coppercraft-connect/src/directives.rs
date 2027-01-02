//! What a directive (Parameter Set) belongs to when its tip is not exactly on a line: Altium's
//! sheets hold tips a few mil off the blanket they set.

use super::{entry_point, port_ends};
use coppercraft_model::contact::CONTACT_REACH;
use coppercraft_model::geom::{Point, distance_to_segment};
use coppercraft_model::impedance;
use coppercraft_model::pairs::{self, Pair};
use coppercraft_model::pcb::{Board, Rule, RuleKind};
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
    let compiled = netlist.drawn.is_empty() || project.sheets.len() == netlist.drawn.len();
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

/// The names of the classes each member is in, by the member's name in small letters.
fn classes_of<'a>(classes: impl Iterator<Item = (&'a str, &'a [String])>) -> HashMap<String, Vec<String>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for (class, members) in classes {
        for member in members.iter().map(|m| m.to_ascii_lowercase()).collect::<HashSet<_>>() {
            out.entry(member).or_default().push(class.to_string());
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Of {
    Net,
    Class,
    Pair,
}

/// What one board says about impedance, worked out once for all the marks of a sheet: a class can
/// have hundreds of nets, and many marks can name it.
struct BoardRules<'a> {
    board: &'a Board,
    /// The rules that name a differential impedance profile, with its value.
    rules: Vec<(&'a Rule, f64)>,
    pairs: Vec<Pair>,
    pair_of: HashMap<String, usize>,
    net_classes: HashMap<String, Vec<String>>,
    pair_classes: HashMap<String, Vec<String>>,
    /// Which of `rules` each net, class or pair asked about so far has.
    found: HashMap<(Of, String), BTreeSet<usize>>,
}

impl<'a> BoardRules<'a> {
    /// None when no rule of `board` can give a mark a value, before any of its nets are looked at.
    fn new(board: &'a Board) -> Option<Self> {
        let rules: Vec<(&Rule, f64)> = board.rules.iter().filter(|r| r.enabled() && matches!(r.kind(), RuleKind::Width | RuleKind::DiffPairsRouting)).filter_map(|r| {
            let name = r.get("IMPEDANCEPROFILE")?;
            let p = board.impedance.iter().find(|p| p.name.eq_ignore_ascii_case(name))?;
            (p.differential && p.target > 0.0 && p.target.is_finite()).then_some((r, p.target))
        }).collect();
        if rules.is_empty() {
            return None;
        }
        let pairs = pairs::diff_pairs(board);
        let mut pair_of = HashMap::new();
        for (i, p) in pairs.iter().enumerate() {
            for net in [p.pos, p.neg].into_iter().filter_map(|n| board.net_name(n)) {
                pair_of.entry(net.to_ascii_lowercase()).or_insert(i);
            }
        }
        let net_classes = classes_of(board.classes.iter().map(|c| (c.name.as_str(), c.nets.as_slice())));
        let pair_classes = classes_of(board.pair_classes.iter().map(|c| (c.name.as_str(), c.pairs.as_slice())));
        Some(BoardRules { board, rules, pairs, pair_of, net_classes, pair_classes, found: HashMap::new() })
    }

    fn mark(&self, of: Of, name: &str) -> Mark {
        let key = name.to_ascii_lowercase();
        let pair = match of {
            Of::Net => self.pair_of.get(&key).map(|&i| self.pairs[i].name.clone()),
            Of::Class => None,
            Of::Pair => Some(name.to_string()),
        };
        let pair_classes = pair.iter().flat_map(|p| {
            std::iter::once("All Differential Pairs".to_string()).chain(self.pair_classes.get(&p.to_ascii_lowercase()).into_iter().flatten().cloned())
        }).collect();
        let classes = match of {
            Of::Net => self.net_classes.get(&key).cloned().unwrap_or_default(),
            Of::Class => vec![name.to_string()],
            Of::Pair => vec![],
        };
        Mark { net: (of == Of::Net).then(|| name.to_string()), classes, pair, pair_classes }
    }

    /// Which of the rules apply to the net, class or pair `name`, or to a net in it.
    fn applying(&mut self, of: Of, name: &str) -> BTreeSet<usize> {
        let key = (of, name.to_string());
        if let Some(found) = self.found.get(&key) {
            return found.clone();
        }
        let board = self.board;
        let nets: Vec<&str> = match of {
            Of::Net => vec![],
            Of::Class => board.classes.iter().find(|c| c.name.eq_ignore_ascii_case(name)).map_or_else(Vec::new, |c| c.nets.iter().map(String::as_str).collect()),
            Of::Pair => self.pairs.iter().filter(|p| p.name.eq_ignore_ascii_case(name)).flat_map(|p| [p.pos, p.neg]).filter_map(|n| board.net_name(n)).collect(),
        };
        let mark = self.mark(of, name);
        let mut out: BTreeSet<usize> = self.rules.iter().enumerate().filter(|(_, (rule, _))| rule.applies(&mark, None)).map(|(i, _)| i).collect();
        for net in nets {
            out.extend(self.applying(Of::Net, net));
        }
        self.found.insert(key, out.clone());
        out
    }
}

/// The one impedance that the boards' rules give these nets, classes and pairs.
fn board_target(boards: &mut [BoardRules], nets: &BTreeSet<String>, classes: &BTreeSet<String>, pairs_wanted: &BTreeSet<String>) -> Option<f64> {
    let mut targets: Vec<f64> = vec![];
    for board in boards {
        let mut applying = BTreeSet::new();
        for (of, names) in [(Of::Net, nets), (Of::Class, classes), (Of::Pair, pairs_wanted)] {
            for name in names {
                applying.extend(board.applying(of, name));
            }
        }
        for z in applying.into_iter().map(|i| board.rules[i].1) {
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
    let compiled = netlist.drawn.is_empty() || project.sheets.len() == netlist.drawn.len();
    let sheets: Vec<usize> = if compiled { vec![sheet] } else { (0..netlist.drawn.len()).filter(|&i| netlist.drawn[i] == sheet).collect() };
    for si in sheets {
        if let Some(n) = netlist.directives.get(&(si, item.id)) {
            nets.insert(n.clone());
        }
        if let Some(ns) = netlist.bus_directives.get(&(si, item.id)) {
            nets.extend(ns.iter().cloned());
        }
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

fn item_target(project: &Project, netlist: &super::Netlist, sheet: usize, item: &Item, boards: &mut [BoardRules]) -> Option<String> {
    let mut classes = BTreeSet::new();
    let mut pairs_wanted = BTreeSet::new();
    let nets = match &item.kind {
        Kind::ParameterSet(p) if p.is_diff_pair() => {
            if let Some(v) = impedance::param_label(&p.params) {
                return Some(v);
            }
            if boards.is_empty() {
                return None;
            }
            add_params(&p.params, &mut classes, &mut pairs_wanted);
            set_nets(project, netlist, sheet, item, p.at)
        }
        Kind::Blanket(b) if b.is_diff_pair() => {
            if let Some(v) = impedance::param_label(&b.params) {
                return Some(v);
            }
            if boards.is_empty() {
                return None;
            }
            add_params(&b.params, &mut classes, &mut pairs_wanted);
            nets_in(project, netlist, sheet, item.id)
        }
        _ => return None,
    };
    board_target(boards, &nets, &classes, &pairs_wanted).map(impedance::target_label)
}

fn board_rules(project: &Project) -> Vec<BoardRules<'_>> {
    project.boards.iter().filter_map(|b| BoardRules::new(b)).collect()
}

/// The impedance value shown inside the differential pair mark `id` on `sheet`, if one is known:
/// the directive's or blanket's own `Impedance` first, else the board rule for its net, pair or
/// class. None when no answer or when the rules disagree.
pub fn diff_pair_value(project: &Project, netlist: &super::Netlist, sheet: usize, id: Id) -> Option<String> {
    let sh = project.sheets.get(sheet)?;
    let item = sh.items.iter().find(|i| i.id == id)?;
    item_target(project, netlist, sheet, item, &mut board_rules(project))
}

/// The value for every differential pair mark on `sheet`, by item id. Marks with no value are left out.
pub fn diff_pair_values(project: &Project, netlist: &super::Netlist, sheet: usize) -> HashMap<u64, String> {
    let Some(sh) = project.sheets.get(sheet) else { return Default::default() };
    let marks: Vec<&Item> = sh.items.iter().map(|i| &**i).filter(|i| matches!(&i.kind, Kind::ParameterSet(p) if p.is_diff_pair()) || matches!(&i.kind, Kind::Blanket(b) if b.is_diff_pair())).collect();
    if marks.is_empty() {
        return Default::default();
    }
    let mut boards = board_rules(project);
    marks.into_iter().filter_map(|i| Some((i.id.0, item_target(project, netlist, sheet, i, &mut boards)?))).collect()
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

    /// The plain way to the same answer: every net, class and pair looked up by itself.
    fn plain_target(board: &Board, net: Option<&str>, classes: &[&str], wanted: Option<&str>) -> Option<f64> {
        use coppercraft_model::pairs::diff_pairs;
        let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        let in_pair_classes = |pair: &str| {
            let named = board.pair_classes.iter().filter(|c| c.pairs.iter().any(|p| same(p, pair))).map(|c| c.name.clone());
            std::iter::once("All Differential Pairs".to_string()).chain(named).collect::<Vec<_>>()
        };
        let net_mark = |net: &str| {
            let pair = diff_pairs(board).into_iter().find(|p| [p.pos, p.neg].iter().any(|&n| board.net_name(n).is_some_and(|n| same(n, net)))).map(|p| p.name);
            super::Mark {
                net: Some(net.to_string()),
                classes: board.classes.iter().filter(|c| c.nets.iter().any(|n| same(n, net))).map(|c| c.name.clone()).collect(),
                pair_classes: pair.as_deref().map_or_else(Vec::new, in_pair_classes),
                pair,
            }
        };
        let mut marks: Vec<super::Mark> = net.into_iter().map(net_mark).collect();
        for class in classes {
            marks.push(super::Mark { net: None, classes: vec![class.to_string()], pair: None, pair_classes: vec![] });
            marks.extend(board.classes.iter().find(|c| same(&c.name, class)).into_iter().flat_map(|c| &c.nets).map(|n| net_mark(n)));
        }
        if let Some(pair) = wanted {
            marks.push(super::Mark { net: None, classes: vec![], pair: Some(pair.to_string()), pair_classes: in_pair_classes(pair) });
            let nets = diff_pairs(board).into_iter().filter(|p| same(&p.name, pair)).flat_map(|p| [p.pos, p.neg]);
            marks.extend(nets.filter_map(|n| board.net_name(n)).map(net_mark));
        }
        let mut targets: Vec<f64> = board.rules.iter().filter(|r| r.enabled() && marks.iter().any(|m| r.applies(m, None)))
            .filter_map(|r| board.impedance.iter().find(|p| p.differential && Some(p.name.as_str()) == r.get("IMPEDANCEPROFILE"))).map(|p| p.target).collect();
        targets.sort_by(f64::total_cmp);
        targets.dedup();
        if let [one] = targets[..] { Some(one) } else { None }
    }

    /// A sheet's marks share one look at each board, which must give what asking mark by mark does.
    #[test]
    fn many_marks_on_a_big_board_get_the_same_values_as_one_by_one() {
        use coppercraft_model::pcb::{Net, NetClass, PairClass};
        let class = |name: &str, nets: &[String]| NetClass { name: name.into(), nets: nets.to_vec() };
        let names: Vec<String> = (0..40).flat_map(|i| [format!("L{i}_P"), format!("L{i}_N"), format!("S{i}")]).collect();
        let profile = |name: &str, differential, target| ImpedanceProfile { name: name.into(), differential, target, ..Default::default() };
        let mut off = rule("100R", "All", 7);
        off.set("ENABLED", "FALSE");
        let board = Board {
            nets: names.iter().map(|n| Net { name: n.clone() }).collect(),
            // The first pair has a name of its own; the others are found by their nets' names.
            pairs: vec![DiffPair { name: "Clock".into(), positive: "L0_P".into(), negative: "L1_N".into() }],
            classes: vec![class("Fast", &names[..60]), class("Slow", &names[60..].iter().map(|n| n.to_lowercase()).collect::<Vec<_>>()), class("Mixed", &names[30..90]), class("FAST", &names[90..]), class("Plain", &[names[2].clone()])],
            pair_classes: vec![PairClass { name: "Memory".into(), pairs: vec!["l5".into(), "L25".into(), "clock".into()] }],
            rules: vec![
                rule("90R", "InNetClass('Fast') And InAnyDifferentialPair", 1),
                rule("85R", "InDifferentialPairClass('Memory')", 2),
                rule("100R", "InDifferentialPair('L30')", 3),
                rule("100R", "InNet('S35')", 4),
                rule("50R", "All", 5),
                rule("Missing", "All", 6),
                off,
            ],
            impedance: vec![profile("90R", true, 90.0), profile("85R", true, 85.0), profile("100R", true, 100.0), profile("50R", false, 50.0)],
            ..Default::default()
        };
        // One mark on each net, then marks that name a class or a pair, some of them on a net too.
        let mut asked: Vec<(Option<String>, Vec<&str>, Option<String>)> = names.iter().map(|n| (Some(n.clone()), vec![], None)).collect();
        for classes in [vec!["Fast"], vec!["fast"], vec!["Slow"], vec!["Mixed"], vec!["Plain"], vec!["Nowhere"], vec!["Plain", "Slow"]] {
            asked.push((None, classes.clone(), None));
            asked.push((Some("L30_P".into()), classes, None));
        }
        asked.extend((0..40).map(|i| (None, vec![], Some(format!("l{i}")))));
        asked.extend(["Clock", "CLOCK", "Nowhere"].map(|p| (Some("S35".into()), vec![], Some(p.to_string()))));

        let param = |name: &str, value: &str| Param { name: name.into(), value: value.into() };
        let mut nl = crate::Netlist::default();
        let marks = asked.iter().enumerate().map(|(i, (net, classes, pair))| {
            if let Some(net) = net {
                nl.directives.insert((0, Id(i as u64 + 1)), net.clone());
            }
            let params = classes.iter().map(|c| param("ClassName", c)).chain(pair.iter().map(|p| param("DifferentialPair", p))).collect();
            pair_set(pt(i as i64 * 1000 * MIL, 0), params)
        }).collect();
        let mut p = Project::new("T");
        p.sheets.push(sheet(marks).into());
        let want: std::collections::HashMap<u64, String> = asked.iter().enumerate().filter_map(|(i, (net, classes, pair))| {
            Some((i as u64 + 1, coppercraft_model::impedance::target_label(plain_target(&board, net.as_deref(), classes, pair.as_deref())?)))
        }).collect();
        for value in ["85Ω", "90Ω", "100Ω"] {
            assert!(want.values().any(|v| v == value), "no mark shows {value}");
        }
        assert!(want.len() < asked.len(), "some marks have no value");
        p.boards.push(board.into());
        assert_eq!(super::diff_pair_values(&p, &nl, 0), want);
        for i in 0..asked.len() as u64 {
            assert_eq!(super::diff_pair_value(&p, &nl, 0, Id(i + 1)), want.get(&(i + 1)).cloned());
        }
    }

    #[test]
    fn a_board_whose_rules_give_no_differential_impedance_is_not_looked_through() {
        let profiles = || vec![ImpedanceProfile { name: "50R".into(), target: 50.0, ..Default::default() }, ImpedanceProfile { name: "90R".into(), differential: true, target: 90.0, ..Default::default() }];
        let looked = |rules| super::BoardRules::new(&board_with_rules(rules, profiles())).is_some();
        assert!(looked(vec![rule("90R", "All", 1)]));
        assert!(!looked(vec![]));
        assert!(!looked(vec![rule("50R", "All", 1), rule("Missing", "All", 2)]));
    }
}
