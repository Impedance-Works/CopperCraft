//! Altium's Blanket: an area on the sheet whose parameters (`ClassName`, `DifferentialPairs`,
//! `Impedance`) apply to every net with a wire or label inside it. Design > Update PCB carries them
//! to the board as a net class, differential pairs, an impedance profile and rules scoped to the class.

use super::check::loc;
use super::{P, push_sch};
use crate::{Command, Error, params};
use coppercraft_model::geom::Point;
use coppercraft_model::pcb::{self, Rule, RuleKind};
use coppercraft_model::{Id, Param, Project, Shared, sch};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashSet};

pub fn all() -> Vec<&'static Command> {
    vec![&BLANKET, &BLANKET_NETS]
}

cmd!(BLANKET, "sch.place.directives.blanket", "Blanket", "Place a blanket: a dashed, tinted area (corners `a` and `b`, or a polygon through `points`) that gives its settings to every net with a pin, a whole wire or a net identifier inside it (on the outline is not inside). Place it without parameters if you intend to add directives to its edge. `class` puts those nets in that PCB net class (`ClassName`); `differential_pairs` true pairs the nets named like `X_P`/`X_N` (also `+`/`-`, `_DP`/`_DN`) inside it; `impedance` is a target such as \"90R diff\" (add `diff` for a differential pair, \"50R\" for single ended). `params` adds any other parameters. Design > Update PCB then makes the net class, the diff pairs, an impedance profile and a Width and DiffPairsRouting rule scoped to the class. Returns the nets found inside.", edits: true,
    example: json!({"sheet": 0, "a": ["1000mil", "1000mil"], "b": ["4000mil", "3000mil"], "name": "HighSpeed 90R", "class": "HighSpeed", "differential_pairs": true, "impedance": "90R diff"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A {
            sheet: usize,
            a: Option<P>,
            b: Option<P>,
            points: Option<Vec<P>>,
            #[serde(default)] name: String,
            class: Option<String>,
            differential_pairs: Option<bool>,
            impedance: Option<String>,
            #[serde(default)] params: serde_json::Map<String, Value>,
        }
        let a: A = params("sch.place.directives.blanket", v)?;
        let points: Vec<Point> = match (a.points, a.a, a.b) {
            (Some(p), _, _) if p.len() >= 3 => p.into_iter().map(|p| p.pt()).collect(),
            (Some(_), _, _) => return Err(Error::Refused("a blanket polygon needs at least 3 `points`".into())),
            (None, Some(a), Some(b)) => {
                let (a, b) = (a.pt(), b.pt());
                if a.x == b.x || a.y == b.y {
                    return Err(Error::Refused("the blanket's corners `a` and `b` must differ in both x and y (they are opposite corners)".into()));
                }
                vec![a, Point { x: b.x, y: a.y }, b, Point { x: a.x, y: b.y }]
            }
            _ => return Err(Error::Refused("give the blanket corners `a` and `b`, or a polygon `points`".into())),
        };
        if coppercraft_model::geom::on_one_line(&points) {
            return Err(Error::Refused("the blanket has no area: give corners or `points` that are not in a line".into()));
        }
        if a.params.keys().any(|k| k.trim().is_empty()) {
            return Err(Error::Refused("give each parameter in `params` a name, such as \"ClassName\"".into()));
        }
        let mut ps: Vec<Param> = vec![];
        let mut put = |n: &str, val: String| ps.push(Param { name: n.into(), value: val });
        if let Some(c) = a.class.filter(|c| !c.trim().is_empty()) {
            put("ClassName", c.trim().into());
        }
        if let Some(d) = a.differential_pairs {
            put("DifferentialPairs", if d { "True" } else { "False" }.into());
        }
        if let Some(i) = a.impedance.filter(|i| !i.trim().is_empty()) {
            if coppercraft_model::impedance::parse_target(i.split_whitespace().next().unwrap_or("")).is_none() {
                return Err(Error::Refused(format!("`{i}` is not an impedance target; write it like \"90R diff\" or \"50R\"")));
            }
            put("Impedance", i.trim().into());
        }
        for (name, val) in a.params {
            put(&name, val.as_str().map_or_else(|| val.to_string(), str::to_string));
        }
        let mut out = push_sch(s, a.sheet, sch::Kind::Blanket(sch::Blanket { points, name: a.name, params: ps, tag: None, hidden: vec![] }))?;
        let netlist = coppercraft_connect::netlist(&s.project);
        let id = Id(out["id"].as_u64().unwrap_or(0));
        let nets: Vec<String> = nets_in(&s.project, &netlist, a.sheet, id).into_iter().collect();
        if nets.is_empty() {
            out["warning"] = json!("no wire or net label lies inside the blanket yet; draw it around the nets it should cover");
        }
        out["nets"] = json!(nets);
        Ok(out)
    });

cmd!(BLANKET_NETS, "sch.blanket.nets", "Blanket Nets", "What a blanket covers, without changing anything: `sheet` and the `id` of the blanket, or of a directive on its edge. Returns the `blanket` id, the `nets` it covers, and what it gives them: the net `class`, the `differential_pairs` (each with its positive and negative net) and the `impedance`. A net is covered when one of its pins, labels, ports, power ports or whole wires is inside the outline; what only touches the outline is not.", edits: false, effect: Reads,
    example: json!({"sheet": 0, "id": 1}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, id: u64 }
        let a: A = params("sch.blanket.nets", v)?;
        let netlist = coppercraft_connect::netlist(&s.project);
        let Some((id, plan)) = plan_at(&s.project, &netlist, a.sheet, Id(a.id)) else {
            let blankets: Vec<u64> = s.project.sheets.get(a.sheet).into_iter().flat_map(|sh| &sh.items).filter(|i| matches!(i.kind, sch::Kind::Blanket(_))).map(|i| i.id.0).collect();
            let fix = if blankets.is_empty() { "that sheet has no blanket (place one with sch.place.directives.blanket)".into() } else { format!("the blankets on that sheet are {blankets:?}") };
            return Err(Error::Refused(format!("item {} on sheet {} is not a blanket or a directive on the edge of one; {fix}", a.id, a.sheet)));
        };
        let mut out = json!({"blanket": id.0, "nets": plan.nets, "class": plan.class, "differential_pairs": plan.pairs(), "impedance": plan.impedance});
        if plan.nets.is_empty() {
            out["warning"] = json!(format!("the blanket covers no nets; {COVER}"));
        }
        Ok(out)
    });

/// What to do about a blanket on no net.
pub(super) const COVER: &str = "resize it (sch.resize) or move it (edit.move) so wires, labels or pins of the nets lie inside it";

/// The nets with a pin, whole wire, label, power port or port inside the blanket `id` on
/// `sheet`. One that only touches the outline is not inside, as in Altium. On a sheet that several
/// channels use, `project` may be the drawn one: then it is the nets of every channel.
pub fn nets_in(project: &Project, netlist: &coppercraft_connect::Netlist, sheet: usize, id: Id) -> BTreeSet<String> {
    let Some(sh) = project.sheets.get(sheet) else { return Default::default() };
    let Some(sch::Kind::Blanket(bl)) = sh.items.iter().find(|i| i.id == id).map(|i| &i.kind) else { return Default::default() };
    let covers = |p: Point| bl.contains(p) && !on_edge(bl, p);
    let compiled = project.sheets.len() == netlist.drawn.len();
    let sheets: Vec<usize> = if compiled { vec![sheet] } else { (0..netlist.drawn.len()).filter(|&i| netlist.drawn[i] == sheet).collect() };
    let pins: HashSet<(&str, &str)> = sh.items.iter().filter_map(|i| if let sch::Kind::Component(c) = &i.kind { Some(c) } else { None })
        .flat_map(|c| c.symbol.pins.iter().filter(|p| (p.part == 0 || p.part == c.part) && covers(c.placement.apply(p.hot()))).map(|p| (c.designator.as_str(), p.number.as_str())))
        .collect();
    let drawn = |d: &'_ str| -> Option<&str> { if compiled { None } else { netlist.drawn_names.get(d).map(String::as_str) } };
    let mut out: BTreeSet<String> = netlist.nets.iter().filter(|_| !pins.is_empty())
        .filter(|n| n.pins.iter().any(|p| pins.contains(&(drawn(&p.designator).unwrap_or(&p.designator), p.pin.as_str()))))
        .map(|n| n.name.clone()).collect();
    for it in &sh.items {
        let inside = match &it.kind {
            // One that only crosses the outline does not bring its net: Altium's boards leave it out.
            sch::Kind::Wire { points, .. } => points.iter().all(|p| covers(*p)),
            sch::Kind::NetLabel(l) => covers(l.at),
            sch::Kind::PowerPort(p) => covers(p.at),
            sch::Kind::Port(p) => covers(p.at),
            _ => false,
        };
        if inside {
            out.extend(sheets.iter().filter_map(|&si| netlist.items.get(&(si, it.id)).cloned()));
        }
    }
    out
}

/// True when a Parameter Set at `at` belongs to a blanket on `sheet` (its tip is on the outline, or a hair off it).
pub(super) fn on_blanket_edge(project: &Project, sheet: usize, at: Point) -> bool {
    project.sheets.get(sheet).is_some_and(|sh| coppercraft_connect::directives::sets_a_blanket(sh, at))
}

pub(super) fn on_edge(blanket: &sch::Blanket, at: Point) -> bool {
    let points = &blanket.points;
    (0..points.len()).any(|i| coppercraft_model::geom::distance_to_segment(at, points[i], points[(i + 1) % points.len()]) < 1.0)
}

/// `(base, true when it is the positive side)` for a net named like a pair side.
pub(super) fn pair_side(net: &str) -> Option<(String, bool)> {
    let up = net.to_ascii_uppercase();
    for (p, n) in [("_P", "_N"), ("_DP", "_DN"), ("_POS", "_NEG"), ("+", "-")] {
        for (suffix, positive) in [(p, true), (n, false)] {
            if up.ends_with(suffix) && net.len() > suffix.len() {
                return Some((net[..net.len() - suffix.len()].trim_end_matches(['_', '-']).to_string(), positive));
            }
        }
    }
    None
}

/// One blanket's settings and the nets it covers, read from the schematic.
pub struct Plan {
    pub class: Option<String>,
    pub nets: BTreeSet<String>,
    pairs_on: bool,
    pub impedance: Option<String>,
    diff_imp: bool,
    /// Whether it has anything to give its nets.
    gives: bool,
}

impl Plan {
    /// The differential pairs the blanket makes: its nets named like the two sides of one.
    pub fn pairs(&self) -> Vec<pcb::DiffPair> {
        let mut sides: BTreeMap<String, (Option<String>, Option<String>)> = BTreeMap::new();
        for n in self.nets.iter().filter(|_| self.pairs_on) {
            if let Some((base, pos)) = pair_side(n) {
                let e = sides.entry(base).or_default();
                if pos { e.0 = Some(n.clone()) } else { e.1 = Some(n.clone()) }
            }
        }
        sides.into_iter().filter_map(|(name, (positive, negative))| Some(pcb::DiffPair { name, positive: positive?, negative: negative? })).collect()
    }

    /// Whether the blanket's impedance target is for a differential pair.
    pub fn diff_impedance(&self) -> bool {
        self.diff_imp
    }
}

/// Every blanket in the project, ready to apply to a board.
pub fn plan_blankets(project: &Project, netlist: &coppercraft_connect::Netlist) -> Vec<Plan> {
    project.sheets.iter().enumerate().flat_map(|(si, sheet)| sheet.items.iter().filter_map(move |item| Some((si, item.id, blanket_of(&item.kind)?))))
        .map(|(si, id, bl)| plan(project, netlist, si, id, bl)).collect()
}

/// The blanket that the object `id` is, or that it sets as a directive on the edge, with its plan.
pub fn plan_at(project: &Project, netlist: &coppercraft_connect::Netlist, sheet: usize, id: Id) -> Option<(Id, Plan)> {
    let sh = project.sheets.get(sheet)?;
    let kind = &sh.items.iter().find(|i| i.id == id)?.kind;
    let (id, bl) = sh.items.iter().filter_map(|i| Some((i.id, blanket_of(&i.kind)?))).find(|(other, bl)| match kind {
        sch::Kind::ParameterSet(p) => coppercraft_connect::directives::sets_blanket(sh, bl, p.at),
        _ => *other == id,
    })?;
    Some((id, plan(project, netlist, sheet, id, bl)))
}

fn blanket_of(kind: &sch::Kind) -> Option<&sch::Blanket> {
    if let sch::Kind::Blanket(bl) = kind { Some(bl) } else { None }
}

fn plan(project: &Project, netlist: &coppercraft_connect::Netlist, si: usize, id: Id, bl: &sch::Blanket) -> Plan {
    let sheet = &project.sheets[si];
    // A Parameter Set whose tip sits on the blanket's edge adds its parameters (the inline ones win).
    let mut all = bl.params.clone();
    // Altium's Differential Pair directive carries `DifferentialPair=True`.
    let asks = |ps: &[Param]| coppercraft_model::param(ps, "DifferentialPair").is_some_and(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "" | "false" | "no" | "0"));
    let mut edge_pairs = asks(&bl.params);
    let enabled = |value: &str| matches!(value.trim().to_ascii_lowercase().as_str(), "true" | "yes" | "1");
    for other in &sheet.items {
        if let sch::Kind::ParameterSet(ps) = &other.kind
            && coppercraft_connect::directives::sets_blanket(sheet, bl, ps.at)
        {
            edge_pairs |= asks(&ps.params) || coppercraft_model::param(&ps.params, "DifferentialPairs").is_some_and(enabled);
            all.extend(ps.params.iter().filter(|q| !bl.params.iter().any(|b| b.name.eq_ignore_ascii_case(&q.name))).cloned());
        }
    }
    let get = |n: &str| coppercraft_model::param(&all, n).map(str::trim).filter(|v| !v.is_empty());
    let impedance = get("Impedance").map(str::to_string);
    let diff_imp = impedance.as_deref().is_some_and(|i| i.to_ascii_lowercase().contains("diff"));
    Plan {
        class: get("ClassName").map(str::to_string).or_else(|| (!bl.name.trim().is_empty() && !bl.is_diff_pair()).then(|| bl.name.trim().to_string())),
        nets: nets_in(project, netlist, si, id),
        pairs_on: edge_pairs || get("DifferentialPairs").map(enabled).unwrap_or(diff_imp),
        impedance,
        diff_imp,
        gives: !all.is_empty() || !bl.name.trim().is_empty(),
    }
}

/// Where a blanket with settings that no net gets is, and what to say of it. `drawing` is the
/// project as [`coppercraft_connect::compiled`] gives it.
pub(super) fn on_no_net(drawing: &Project, netlist: &coppercraft_connect::Netlist, sheet: usize, item: &sch::Item) -> Option<(Point, String)> {
    let bl = blanket_of(&item.kind)?;
    let plan = plan(drawing, netlist, sheet, item.id, bl);
    let at = *bl.points.first().filter(|_| plan.gives && plan.nets.is_empty())?;
    let name = if bl.name.trim().is_empty() { "a blanket".into() } else { format!("blanket {}", bl.name.trim()) };
    Some((at, format!("{name} on {} at {} covers no net, so its settings go nowhere (a wire that only crosses its outline does not count)", drawing.sheets[sheet].name, loc(at))))
}

/// What Update PCB says of every blanket on no net.
pub(super) fn all_on_no_net(project: &Project, netlist: &coppercraft_connect::Netlist) -> Vec<String> {
    let drawing = coppercraft_connect::compiled(project);
    let on = |(si, sheet): (usize, &Shared<sch::Sheet>)| sheet.items.iter().filter_map(|i| on_no_net(&drawing, netlist, si, i)).map(|(_, what)| format!("{what}: {COVER}")).collect::<Vec<_>>();
    drawing.sheets.iter().enumerate().flat_map(on).collect()
}

/// What an update took from the classes and pairs of `was` that the schematic gave it, though the
/// blanket for it is still there and so are the nets, `drawn`: it covers them no more.
pub(super) fn no_longer_covered(was: &pcb::Board, now: &pcb::Board, plans: &[Plan], drawn: &HashSet<String>) -> Vec<String> {
    let mut out = vec![];
    for had in was.schematic_constraints.members.iter().filter(|c| plans.iter().any(|p| p.class.as_ref() == Some(&c.name))) {
        let has = now.classes.iter().find(|c| c.name == had.name).map_or(&[][..], |c| &c.nets);
        let mut lost: Vec<&str> = had.nets.iter().filter(|n| drawn.contains(*n) && !has.contains(n)).map(String::as_str).collect();
        lost.sort_unstable();
        if !lost.is_empty() {
            let are = if lost.len() == 1 { "is" } else { "are" };
            out.push(format!("{} {are} no longer in net class {1}, because the blanket for it does not cover them now: draw the blanket around them (sch.resize), or add them on the board (pcb.class.set {{\"name\": \"{1}\", \"add\": [...]}})", lost.join(", "), had.name));
        }
    }
    let lost = |p: &&pcb::DiffPair| [&p.positive, &p.negative].iter().all(|n| drawn.contains(*n)) && !now.pairs.iter().any(|q| q.positive == p.positive && q.negative == p.negative);
    for p in was.schematic_constraints.pairs.iter().filter(|_| plans.iter().any(|p| p.pairs_on)).filter(lost) {
        out.push(format!("{} and {} are no longer differential pair {}, because no blanket or directive pairs them now: draw the blanket around both (sch.resize), or pair them on the board (pcb.diff_pair.set)", p.positive, p.negative, p.name));
    }
    out
}

/// Take off the pairs and class memberships the last update brought from the schematic, so only the
/// board's own are left.
pub(super) fn drop_schematic_constraints(board: &mut pcb::Board) {
    let previous = std::mem::take(&mut board.schematic_constraints);
    board.pairs.retain(|pair| !previous.pairs.contains(pair));
    for member in previous.members {
        if let Some(class) = board.classes.iter_mut().find(|c| c.name == member.name) {
            class.nets.retain(|net| !member.nets.contains(net));
        }
    }
}

/// Refresh schematic-owned pair definitions and class memberships on every update.
pub(super) fn update_schematic_constraints(
    board: &mut pcb::Board,
    netlist: &coppercraft_connect::Netlist,
    plans: &[Plan],
) {
    drop_schematic_constraints(board);
    let board_pairs = board.pairs.len();
    let board_member_count: Vec<_> = board.classes.iter().map(|class| class.nets.len()).collect();
    for (net, params) in &netlist.params {
        let Some(class) = coppercraft_model::param(params, "ClassName").filter(|name| !name.is_empty()) else { continue };
        add_class_members(board, class, std::iter::once(net));
    }
    super::sch_more::pairs_from_netlist(board, netlist);
    apply_blankets(board, plans);

    board.schematic_constraints = pcb::SchematicConstraints {
        pairs: board.pairs[board_pairs..].to_vec(),
        members: board.classes.iter().enumerate().filter_map(|(i, class)| {
            let nets = &class.nets[board_member_count.get(i).copied().unwrap_or(0)..];
            (!nets.is_empty()).then(|| pcb::NetClass { name: class.name.clone(), nets: nets.to_vec() })
        }).collect(),
    };
}

fn add_class_members<'a>(board: &mut pcb::Board, name: &str, nets: impl IntoIterator<Item = &'a String>) {
    let i = board.classes.iter().position(|class| class.name == name).unwrap_or_else(|| {
        board.classes.push(pcb::NetClass { name: name.into(), nets: vec![] });
        board.classes.len() - 1
    });
    let class = &mut board.classes[i];
    for net in nets {
        if !class.nets.contains(net) {
            class.nets.push(net.clone());
        }
    }
}

/// Add `pair` unless the board has one of that name or of those nets.
pub(super) fn add_pair(board: &mut pcb::Board, pair: pcb::DiffPair) -> bool {
    let same = |p: &pcb::DiffPair| p.name == pair.name
        || (p.positive == pair.positive && p.negative == pair.negative)
        || (p.positive == pair.negative && p.negative == pair.positive);
    let new = !board.pairs.iter().any(same);
    if new {
        board.pairs.push(pair);
    }
    new
}

/// What Update PCB does for every blanket: nets into its class, diff pairs, an impedance profile and
/// rules scoped to the class.
pub fn apply_blankets(b: &mut pcb::Board, plans: &[Plan]) {
    for plan in plans {
        let Plan { class, nets, impedance, diff_imp, .. } = plan;
        if let Some(class) = class {
            add_class_members(b, class, nets);
        }
        for pair in plan.pairs() {
            add_pair(b, pair);
        }
        let (Some(class), Some(imp)) = (class, impedance) else { continue };
        let Some(target) = coppercraft_model::impedance::parse_target(imp.split_whitespace().next().unwrap_or("")) else { continue };
        if !b.impedance.iter().any(|p| p.name.eq_ignore_ascii_case(imp)) {
            b.impedance.push(coppercraft_model::impedance::ImpedanceProfile { name: imp.clone(), differential: *diff_imp, target, ..Default::default() });
        }
        let scope = format!("InNetClass('{}')", class.replace('\'', ""));
        let mut kinds = vec![(RuleKind::Width, format!("{class} width"))];
        if *diff_imp {
            kinds.push((RuleKind::DiffPairsRouting, format!("{class} diff pair")));
        }
        for (kind, name) in kinds {
            let at = b.rules.iter().position(|r| r.name().eq_ignore_ascii_case(&name));
            let i = at.unwrap_or_else(|| {
                for r in b.rules.iter_mut().filter(|r| r.kind() == kind) {
                    let p = r.priority();
                    r.set_priority(p + 1);
                }
                b.rules.push(Rule::new(kind.clone(), &name, 1));
                b.rules.len() - 1
            });
            b.rules[i].set_scope1(&scope);
            b.rules[i].set("IMPEDANCEPROFILE", imp.as_str());
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    #[test]
    fn pair_sides_share_a_base_whatever_joins_the_suffix() {
        let side = |n| super::pair_side(n);
        assert_eq!((side("USB+"), side("USB-")), (Some(("USB".into(), true)), Some(("USB".into(), false))));
        assert_eq!((side("USB_D+"), side("USB_D-")), (Some(("USB_D".into(), true)), Some(("USB_D".into(), false))));
        assert_eq!((side("CLK-_P"), side("CLK-_N")), (Some(("CLK".into(), true)), Some(("CLK".into(), false))));
        assert_eq!((side("USB"), side("CAN_H")), (None, None));
        assert_ne!(side("USB_D+").unwrap().0, side("USB-").unwrap().0);
    }

    #[test]
    fn a_blanket_carries_class_pairs_and_impedance_to_the_board() {
        let mut s = crate::session();
        s.run("project.new", json!({"name": "T"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        // Two pairs inside the blanket, one net outside it.
        for (i, name) in ["USB_D_P", "USB_D_N", "ETH_TX_P", "ETH_TX_N", "SLOW"].iter().enumerate() {
            let y = format!("{}mil", 1000 + 500 * i);
            // Two resistors, their facing pins joined by a wire that carries the net label.
            let base = if i < 4 { 1300 } else { 5800 };
            let (xa, xb) = (format!("{}mil", base), format!("{}mil", base + 700));
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [xa, y], "designator": format!("R{}", 2 * i + 1)})).unwrap();
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [xb, y], "designator": format!("R{}", 2 * i + 2)})).unwrap();
            let (w0, w1) = (format!("{}mil", base + 200), format!("{}mil", base + 500));
            s.run("sch.place.wire", json!({"sheet": 0, "points": [[w0, y], [w1, y]]})).unwrap();
            s.run("sch.place.net_label", json!({"sheet": 0, "at": [w0, y], "text": name})).unwrap();
        }
        let r = s.run("sch.place.directives.blanket", json!({"sheet": 0, "a": ["1000mil", "800mil"], "b": ["3000mil", "2700mil"], "name": "HighSpeed 90R", "class": "HighSpeed", "differential_pairs": false, "impedance": "90R diff"})).unwrap();
        let edge = s.run("sch.place.directives.differential_pair", json!({
            "sheet": 0, "at": ["1000mil", "2100mil"], "name": "", "polarity": "positive",
        })).unwrap();
        assert!(edge.get("warning").is_none());
        let nets: Vec<&str> = r["nets"].as_array().unwrap().iter().filter_map(|n| n.as_str()).collect();
        assert_eq!(nets.len(), 4, "{nets:?}");
        assert!(!nets.contains(&"SLOW"));
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        let b = &s.project.boards[0];
        let class = b.classes.iter().find(|c| c.name == "HighSpeed").expect("net class");
        assert_eq!(class.nets.len(), 4);
        assert!(!class.nets.contains(&"SLOW".to_string()));
        let mut pairs: Vec<&str> = b.pairs.iter().map(|p| p.name.as_str()).collect();
        pairs.sort();
        assert_eq!(pairs, ["ETH_TX", "USB_D"]);
        assert!(b.impedance.iter().any(|p| p.name == "90R diff" && p.differential && (p.target - 90.0).abs() < 1e-9));
        let rule = b.rules.iter().find(|r| r.name() == "HighSpeed diff pair").expect("diff pair rule");
        assert_eq!(rule.scope1(), "InNetClass('HighSpeed')");
        assert!(b.rules.iter().any(|r| r.name() == "HighSpeed width" && r.scope1() == "InNetClass('HighSpeed')"));
        // A second update changes nothing.
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        let b = &s.project.boards[0];
        assert_eq!((b.classes.len(), b.pairs.len(), b.impedance.len()), (1, 2, 1));
        assert_eq!(b.rules.iter().filter(|r| r.name() == "HighSpeed width").count(), 1);

        // Recreating an identical pair and member in the PCB editor makes those entries PCB-owned.
        s.run("pcb.diff_pair.delete", json!({"name": "USB_D"})).unwrap();
        s.run("pcb.diff_pair.set", json!({"name": "USB_D", "positive": "USB_D_P", "negative": "USB_D_N"})).unwrap();
        s.run("pcb.class.set", json!({"name": "HighSpeed", "remove": ["USB_D_P"]})).unwrap();
        s.run("pcb.class.set", json!({"name": "HighSpeed", "add": ["USB_D_P", "SLOW"]})).unwrap();
        use coppercraft_model::sch;
        s.project.sheets[0].items.retain(|i| !matches!(i.kind, sch::Kind::Blanket(_)));
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        let b = &s.project.boards[0];
        assert_eq!(b.pairs.len(), 1);
        assert_eq!(b.pairs[0].name, "USB_D");
        assert_eq!(b.classes[0].nets, ["SLOW", "USB_D_P"]);
        assert!(b.schematic_constraints.is_empty());
    }

    #[test]
    fn a_blanket_respects_an_explicit_pair_for_the_same_two_nets() {
        use super::{Plan, apply_blankets, pcb};
        let mut board = pcb::Board::default();
        board.pairs.push(pcb::DiffPair { name: "Named USB".into(), positive: "USB_P".into(), negative: "USB_N".into() });
        let plan = Plan {
            class: None, nets: ["USB_P".into(), "USB_N".into()].into_iter().collect(),
            pairs_on: true, impedance: None, diff_imp: false, gives: true,
        };
        apply_blankets(&mut board, &[plan]);
        assert_eq!(board.pairs.len(), 1);
        assert_eq!(board.pairs[0].name, "Named USB");
    }

    /// The boards of LimeSDR-USB, PCIe and QPCIe leave such a net out of the class.
    #[test]
    fn a_wire_that_only_crosses_the_outline_does_not_bring_its_net() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        for (des, x) in [("R1", "1300mil"), ("R2", "3300mil")] {
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [x, "1000mil"], "designator": des})).unwrap();
        }
        s.run("sch.place.wire", json!({"sheet": 0, "points": [["1500mil", "1000mil"], ["2000mil", "1000mil"], ["3100mil", "1000mil"]]})).unwrap();
        let mut inside = |a: &str, b: &str| s.run("sch.place.directives.blanket", json!({"sheet": 0, "a": [a, "800mil"], "b": [b, "1500mil"]})).unwrap()["nets"].as_array().unwrap().len();
        assert_eq!(inside("1600mil", "2500mil"), 0, "a corner is inside, no pin");
        assert_eq!(inside("1450mil", "3200mil"), 1);
        assert_eq!(inside("1450mil", "2500mil"), 1, "the pin at one end is inside");
    }

    /// USB_P and USB_N each with a wire between two resistors, 1500 to 1800 mil, on a sheet Top.
    fn pair_of_wires() -> crate::Session {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        for (i, name) in ["USB_P", "USB_N"].iter().enumerate() {
            let y = format!("{}mil", 1000 + 500 * i);
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1300mil", y], "designator": format!("R{}", 2 * i + 1)})).unwrap();
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", y], "designator": format!("R{}", 2 * i + 2)})).unwrap();
            s.run("sch.place.wire", json!({"sheet": 0, "points": [["1500mil", y], ["1800mil", y]]})).unwrap();
            s.run("sch.place.net_label", json!({"sheet": 0, "at": ["1500mil", y], "text": name})).unwrap();
        }
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s
    }

    fn warnings(s: &mut crate::Session, p: Value) -> Vec<String> {
        let r = s.run("pcb.update_from_schematic", p).unwrap();
        r["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).filter(|w| w.contains("blanket")).collect()
    }

    /// A blanket across the middle of its wires, as designs from before only whole wires counted have.
    #[test]
    fn a_blanket_on_no_net_is_named_by_update_pcb_and_the_check() {
        use coppercraft_model::sch::Kind;
        let mut s = pair_of_wires();
        let r = s.run("sch.place.directives.blanket", json!({"sheet": 0, "a": ["1400mil", "800mil"], "b": ["1900mil", "1700mil"], "name": "USB", "class": "USB", "impedance": "90R diff"})).unwrap();
        assert_eq!(warnings(&mut s, json!({})), [""; 0]);
        assert_eq!((s.project.boards[0].classes[0].nets.len(), s.project.boards[0].pairs.len()), (2, 1));
        let floating = |s: &mut crate::Session| {
            let r = s.run("design.check", json!({"limit": 0})).unwrap().to_string();
            (r.matches("blanket USB on Top at (40.64mm, 20.32mm) covers no net").count(), r.contains("sch.resize"))
        };
        assert_eq!(floating(&mut s), (0, false));

        let id = r["id"].as_u64().unwrap();
        for i in s.project.sheets[0].items.iter_mut().filter(|i| i.id.0 == id) {
            if let Kind::Blanket(b) = &mut i.kind {
                for p in &mut b.points { p.x = if p.x < 40_000_000 { 40_640_000 } else { 43_180_000 } }
            }
        }
        let w = warnings(&mut s, json!({}));
        assert_eq!(w.len(), 3, "{w:#?}");
        assert!(w[0].starts_with("blanket USB on Top at (40.64mm, 20.32mm) covers no net") && w[0].contains("sch.resize"), "{w:#?}");
        assert!(w[1].starts_with("USB_N, USB_P are no longer in net class USB"), "{w:#?}");
        assert!(w[2].starts_with("USB_P and USB_N are no longer differential pair USB"), "{w:#?}");
        assert_eq!(floating(&mut s), (1, true));
        // What was lost is said once, what is wrong until it is put right.
        assert_eq!(warnings(&mut s, json!({})).len(), 1);
        // One that gives nothing misses nothing.
        for i in s.project.sheets[0].items.iter_mut() {
            if let Kind::Blanket(b) = &mut i.kind { b.name.clear(); b.params.clear(); }
        }
        assert_eq!((warnings(&mut s, json!({})), floating(&mut s).0), (vec![], 0));
    }

    /// One net of a class is left outside by a blanket that covers the other.
    #[test]
    fn a_net_that_a_blanket_no_longer_covers_is_named_when_it_leaves_the_class() {
        let mut s = pair_of_wires();
        let place = |s: &mut crate::Session, top: &str| s.run("sch.place.directives.blanket", json!({"sheet": 0, "a": ["1400mil", "800mil"], "b": ["1900mil", top], "name": "USB", "class": "USB"})).unwrap()["id"].as_u64().unwrap();
        let id = place(&mut s, "1700mil");
        assert_eq!(warnings(&mut s, json!({})), [""; 0]);
        s.run("edit.delete", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}]})).unwrap();
        place(&mut s, "1300mil");
        let w = warnings(&mut s, json!({"preview": true}));
        assert_eq!(w.len(), 1, "{w:#?}");
        assert_eq!(warnings(&mut s, json!({"leave_out": ["remove_net_class_member"]})), [""; 0], "nothing was taken off");
        let w = warnings(&mut s, json!({}));
        assert!(w.len() == 1 && w[0].starts_with("USB_N is no longer in net class USB"), "{w:#?}");
        assert_eq!(s.project.boards[0].classes[0].nets, ["USB_P"]);
        // Without a blanket for the class, somebody took it away on purpose.
        s.project.sheets[0].items.retain(|i| !matches!(i.kind, coppercraft_model::sch::Kind::Blanket(_)));
        assert_eq!(warnings(&mut s, json!({})), [""; 0]);
        assert!(s.project.boards[0].classes[0].nets.is_empty());
    }

    #[test]
    fn a_parameter_set_on_the_blanket_edge_or_a_few_mil_off_it_adds_its_settings() {
        // LimeSDR-USB has directives up to 7.7 mil outside the blanket Altium applies them to.
        for x in ["1000mil", "992.3mil", "1007.7mil"] {
            edge_directive_sets_the_class(x);
        }
    }

    fn edge_directive_sets_the_class(x: &str) {
        let mut s = crate::session();
        s.run("project.new", json!({"name": "T"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        for (i, des) in ["R1", "R2"].iter().enumerate() {
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [format!("{}mil", 1300 + 700 * i), "1000mil"], "designator": des})).unwrap();
        }
        s.run("sch.place.wire", json!({"sheet": 0, "points": [["1500mil", "1000mil"], ["1800mil", "1000mil"]]})).unwrap();
        s.run("sch.place.net_label", json!({"sheet": 0, "at": ["1500mil", "1000mil"], "text": "CLK"})).unwrap();
        s.run("sch.place.directives.blanket", json!({"sheet": 0, "a": ["1000mil", "800mil"], "b": ["3000mil", "1500mil"], "name": "Fast", "params": {"Note": "x"}})).unwrap();
        let r = s.run("sch.place.directives.parameter_set", json!({"sheet": 0, "at": [x, "1000mil"], "params": {"ClassName": "Clocks"}})).unwrap();
        assert!(r.get("warning").is_none(), "{r}");
        assert!(coppercraft_connect::netlist(&s.project).warnings.iter().all(|w| !w.contains("touches no net")));
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        let c = s.project.boards[0].classes.iter().find(|c| c.name == "Clocks").expect("class from the edge directive");
        assert_eq!(c.nets, ["CLK"]);
        let checks = s.run("sch.erc", json!({})).unwrap().to_string();
        assert!(!checks.contains("floating_directive"), "{x}: {checks}");
    }

    #[test]
    fn an_imported_diff_pair_blanket_puts_its_nets_in_the_class_and_pairs_them() {
        use coppercraft_model::sch::{Kind, ParameterSet};
        let mut s = crate::session();
        s.run("project.new", json!({"name": "T"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        for (i, name) in ["USB_P", "USB_N"].iter().enumerate() {
            let y = format!("{}mil", 1000 + 500 * i);
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1300mil", y], "designator": format!("R{}", 2 * i + 1)})).unwrap();
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", y], "designator": format!("R{}", 2 * i + 2)})).unwrap();
            s.run("sch.place.wire", json!({"sheet": 0, "points": [["1500mil", y], ["1800mil", y]]})).unwrap();
            s.run("sch.place.net_label", json!({"sheet": 0, "at": ["1500mil", y], "text": name})).unwrap();
        }
        // Altium's shape: a bare blanket with two directives on its left edge, a DIFFPAIR and a net class.
        s.run("sch.place.directives.blanket", json!({"sheet": 0, "a": ["1000mil", "800mil"], "b": ["3000mil", "1700mil"]})).unwrap();
        for (i, params) in [json!({"DifferentialPair": "True"}), json!({"ClassName": "USB"})].into_iter().enumerate() {
            s.run("sch.place.directives.parameter_set", json!({"sheet": 0, "at": ["1000mil", format!("{}mil", 1000 + 300 * i)], "params": params})).unwrap();
        }
        for it in &mut s.project.sheets[0].items {
            if let Kind::ParameterSet(ParameterSet { name, params, hidden, .. }) = &mut it.kind
                && coppercraft_model::param(params, "DifferentialPair").is_some()
            {
                *name = "DIFFPAIR".into();
                *hidden = vec!["DifferentialPair".into()];
            }
        }
        let dir = std::env::temp_dir().join(format!("coppercraft-diffpair-blanket-{}", std::process::id()));
        let written = coppercraft_altium_import::writeback::export_new(&s.project, &dir).unwrap();
        let prj = written.files.iter().find(|f| f.ends_with(".PrjPcb")).unwrap();
        let back = coppercraft_altium_import::import(&dir.join(prj)).unwrap().project;
        let _ = std::fs::remove_dir_all(&dir);
        let bl = back.sheets[0].items.iter().find_map(|i| if let Kind::Blanket(b) = &i.kind { Some(b) } else { None }).expect("the blanket");
        assert!(bl.is_diff_pair(), "{bl:?}");
        assert_eq!(bl.hidden, ["DifferentialPair"], "hidden parameters stay hidden");
        let mut s = crate::session();
        s.project = back;
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        let b = &s.project.boards[0];
        assert_eq!(b.classes.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["USB"], "no class named after the directive");
        assert_eq!(b.classes[0].nets.len(), 2);
        assert_eq!(b.pairs.len(), 1);
        assert_eq!((b.pairs[0].name.as_str(), b.pairs[0].positive.as_str(), b.pairs[0].negative.as_str()), ("USB", "USB_P", "USB_N"));
    }

    #[test]
    fn altium_true_directives_on_wires_pair_nets_by_their_names() {
        let mut nl = coppercraft_connect::Netlist::default();
        for net in ["TXD_P", "TXD_N", "RXD_P", "RXD_N", "SOLO"] {
            nl.params.insert(net.into(), vec![coppercraft_model::Param { name: "DifferentialPair".into(), value: "True".into() }]);
        }
        let mut board = coppercraft_model::pcb::Board::default();
        assert_eq!(super::super::sch_more::pairs_from_netlist(&mut board, &nl), ["RXD", "TXD"]);
        assert_eq!((board.pairs[1].positive.as_str(), board.pairs[1].negative.as_str()), ("TXD_P", "TXD_N"));
    }

    /// R1 to R4 in pairs, their facing pins joined by a wire named `net` at `y` mil.
    fn joined(s: &mut crate::Session, r: usize, y: i64, net: &str) {
        for (x, r) in [(1300, r), (2000, r + 1)] {
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [format!("{x}mil"), format!("{y}mil")], "designator": format!("R{r}")})).unwrap();
        }
        s.run("sch.place.wire", json!({"sheet": 0, "points": [["1500mil", format!("{y}mil")], ["1800mil", format!("{y}mil")]]})).unwrap();
        s.run("sch.place.net_label", json!({"sheet": 0, "at": ["1500mil", format!("{y}mil")], "text": net})).unwrap();
    }

    #[test]
    fn the_nets_of_a_blanket_are_the_members_of_its_class_and_asking_changes_nothing() {
        let mut s = crate::session();
        s.run("project.new", json!({"name": "T"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        for (i, net) in ["USB_P", "USB_N", "EDGE", "FAR"].into_iter().enumerate() {
            joined(&mut s, 2 * i + 1, 1000 + 500 * i as i64, net);
        }
        // The wire of EDGE runs along the top edge.
        let bl = s.run("sch.place.directives.blanket", json!({"sheet": 0, "a": ["1000mil", "800mil"], "b": ["3000mil", "2000mil"], "differential_pairs": true})).unwrap();
        let edge = s.run("sch.place.directives.parameter_set", json!({"sheet": 0, "at": ["1000mil", "1200mil"], "params": {"ClassName": "USB"}})).unwrap();
        let before = (s.edits, s.project.clone());
        for id in [&bl["id"], &edge["id"]] {
            let r = s.run("sch.blanket.nets", json!({"sheet": 0, "id": id})).unwrap();
            assert_eq!(r, json!({"blanket": bl["id"], "nets": ["USB_N", "USB_P"], "class": "USB", "impedance": null,
                "differential_pairs": [{"name": "USB", "positive": "USB_P", "negative": "USB_N"}]}));
        }
        let e = s.run("sch.blanket.nets", json!({"sheet": 0, "id": 999_999})).unwrap_err().to_string();
        assert!(e.contains("not a blanket") && e.contains(&bl["id"].to_string()), "{e}");
        assert_eq!((s.edits, &s.project), (before.0, &before.1));
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        assert_eq!(s.project.boards[0].classes[0].nets, ["USB_N", "USB_P"]);
        let bare = s.run("sch.place.directives.blanket", json!({"sheet": 0, "a": ["7000mil", "800mil"], "b": ["8000mil", "2000mil"]})).unwrap();
        assert!(s.run("sch.blanket.nets", json!({"sheet": 0, "id": bare["id"]})).unwrap()["warning"].as_str().unwrap().contains("covers no nets"));
    }

    #[test]
    fn a_blanket_on_a_repeated_sheet_covers_the_nets_of_every_channel() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Channel"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        // The symbols have no entries, so Automatic would make one net of the two.
        s.run("sch.set_net_scope", json!({"scope": "Hierarchical"})).unwrap();
        joined(&mut s, 1, 1000, "SIG");
        for y in ["2000mil", "4000mil"] {
            s.run("sch.place.sheet_symbol", json!({"sheet": 1, "at": ["2000mil", y], "child_sheet": "Channel"})).unwrap();
        }
        // Over the pins only, then over the wire.
        for x in ["1490mil", "900mil"] {
            let r = s.run("sch.place.directives.blanket", json!({"sheet": 0, "a": [x, "800mil"], "b": ["1550mil", "1200mil"]})).unwrap();
            assert_eq!(s.run("sch.blanket.nets", json!({"sheet": 0, "id": r["id"]})).unwrap()["nets"].as_array().unwrap().iter().filter(|n| n.as_str().unwrap().contains("SIG")).count(), 2);
        }
    }

    #[test]
    fn a_self_crossing_blanket_with_area_is_placed() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        let crossed = json!([[0, 0], ["1000mil", "1000mil"], [0, "1000mil"], ["1000mil", 0]]);
        s.run("sch.place.directives.blanket", json!({"sheet": 0, "points": crossed})).unwrap();
        let line = json!([[0, 0], ["1000mil", 0], ["2000mil", 0]]);
        assert!(s.run("sch.place.directives.blanket", json!({"sheet": 0, "points": line})).is_err());
    }

    #[test]
    fn a_polygon_blanket_tests_points_against_its_outline() {
        use coppercraft_model::geom::pt;
        let bl = coppercraft_model::sch::Blanket { points: vec![pt(0, 0), pt(100, 0), pt(100, 100), pt(50, 50), pt(0, 100)], name: String::new(), params: vec![], tag: None, hidden: vec![] };
        assert!(bl.contains(pt(10, 10)));
        assert!(bl.contains(pt(100, 50)), "edge counts");
        assert!(!bl.contains(pt(50, 90)), "inside the notch is outside");
        assert!(!bl.contains(pt(200, 10)));
    }
}
