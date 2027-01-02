//! Altium's Component Clearance in 3D: component bodies must not touch each other (closer than
//! the rule's gap sideways and its vertical gap in height), and must not hang over the board
//! edge. The bodies come from the 3D view (coppercraft-3d), as convex outlines with their height ranges.

use super::fab::{at_edge, courtyard, on_board, outline_ring};
use super::*;

/// One side of a component body: its outline seen from above and the heights it spans (nm, the
/// board's bottom face at 0). A through-hole part has one above the board and one for the leads
/// under it.
#[derive(Debug, Clone)]
pub struct BodyShape {
    /// Index into the board's components.
    pub component: usize,
    pub hull: Vec<Point>,
    pub z: (Coord, Coord),
    pub kind: BodyKind,
}

/// What a [`BodyShape`] is the shape of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BodyKind {
    /// A 3D body the part holds.
    Body,
    /// A body made up from the footprint of a part that holds none.
    MadeUp,
    /// The leads of such a body, on the side of the board away from the part.
    Leads,
    /// The box round the footprint of a part that holds none, as high as the part's Height:
    /// what Altium takes for it. Flat (no height) when the part has none.
    Box,
}

/// How close the real shapes of the bodies of two components come seen from above, where they
/// are within a height of each other: `None` when that is more than a reach. Takes the two
/// components (by index, with which of its shapes: [`BodyKind::MadeUp`] is all of it, leads
/// too), the reach and the height (nm).
pub type Closest<'a> = &'a dyn Fn((usize, BodyKind), (usize, BodyKind), f64, f64) -> Option<f64>;

/// A rule Altium wrote to test 3D bodies: "the exact shape of the contained 3D model is used for
/// clearance checking without regard to objects on any other layer". Altium's documentation does
/// not list the values of this key; 3 is what boards checked that way hold.
fn by_body(rule: &Rule) -> bool {
    rule.get("COLLISIONCHECKMODE") == Some("3")
}

/// Adds to `found` where a body meets another body or hangs over the board edge. Pairs and parts
/// it already holds (overlapping courtyards, parts off the board) are not reported again. Under
/// a rule that tests bodies, two parts that each hold a body or have a known height are judged by
/// those alone, and by the leads that come out under a through-hole part with no body: what
/// `found` says of their courtyards is dropped. A part with neither a body nor any height takes
/// no room there: Altium's own check of finished boards accepts such parts (a fiducial, a net
/// tie) under others. One warning lists those that come that close to another part. `bodies` only find the pairs that may clash;
/// `closest` measures them.
pub fn body_clearance(board: &Board, bodies: &[BodyShape], closest: Closest, found: &mut Vec<Violation>) {
    let mut rules = effective_rules(board);
    for r in rules.iter_mut().filter(|r| r.get("DRCCHECK") == Some("FALSE")) {
        r.set_enabled(false);
    }
    let mut of = rules.iter().filter(|r| r.kind() == RuleKind::ComponentClearance).peekable();
    let off = of.peek().is_some() && of.all(|r| !r.enabled());
    let parts: HashSet<usize> = bodies.iter().filter(|b| matches!(b.kind, BodyKind::Body | BodyKind::Box)).map(|b| b.component).collect();
    // What was found names its parts, and parts may share a name.
    let mut named_so: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, c) in board.components.iter().enumerate() {
        named_so.entry(&c.designator).or_default().push(i);
    }
    let alone = |d: &str| named_so.get(d).is_none_or(|l| l.len() < 2);
    let judged = |a: usize, b: usize| {
        let info = |i: usize| Info::part(board, &board.components[i]);
        parts.contains(&a) && parts.contains(&b) && applicable(&rules, &RuleKind::ComponentClearance, &info(a), Some(&info(b))).is_some_and(by_body)
    };
    // Parts of the pairs that the bodies decide.
    let mut decided: HashSet<usize> = HashSet::new();
    found.retain(|v| {
        let [ItemRef::Part { designator: a, .. }, ItemRef::Part { designator: b, .. }] = &v.items[..] else { return true };
        let (Some(a), Some(b)) = (named_so.get(a.as_str()), named_so.get(b.as_str())) else { return true };
        let keep = v.kind != Kind::ComponentClearance || !a.iter().all(|&a| b.iter().all(|&b| a == b || judged(a, b)));
        if !keep {
            decided.extend(a.iter().chain(b));
        }
        keep
    });
    let mut out = vec![];
    let named = |v: &Violation, kind: Kind, d: &str| v.kind == kind && v.items.iter().any(|i| matches!(i, ItemRef::Part { designator, .. } if designator == d && alone(d)));
    let info = |c: &Component| Info::part(board, c);
    let geos: Vec<Geo> = bodies.iter().map(|b| Geo::polygon(vec![b.hull.clone()])).collect();
    // Only pairs whose boxes come within the widest gap of any rule can break one.
    let widest = mfg::widest(&rules, &RuleKind::ComponentClearance, "GAP");
    let mut pairs = vec![];
    mfg::near_pairs(&geos.iter().map(|g| g.bbox).collect::<Vec<_>>(), widest, |i, j| pairs.push((i.min(j), i.max(j))));
    pairs.sort_unstable();
    let reported: HashSet<(&str, &str)> = found.iter().filter(|v| v.kind == Kind::ComponentClearance).flat_map(|v| {
        let names: Vec<&str> = v.items.iter().filter_map(|i| match i { ItemRef::Part { designator, .. } => Some(designator.as_str()), _ => None }).collect();
        let names: Vec<&str> = if names.iter().all(|d| alone(d)) { names } else { vec![] };
        names.iter().flat_map(|&a| names.iter().map(move |&b| (a, b))).collect::<Vec<_>>()
    }).collect();
    let mut seen = HashSet::new();
    let mut clash: HashSet<(usize, usize)> = HashSet::new();
    for (i, j) in pairs {
        let (a, b) = (&bodies[i], &bodies[j]);
        {
            let (ca, cb) = (&board.components[a.component], &board.components[b.component]);
            if off || a.component == b.component || clash.contains(&(a.component, b.component)) {
                continue;
            }
            if reported.contains(&(ca.designator.as_str(), cb.designator.as_str())) {
                continue;
            }
            let (ia, ib) = (info(ca), info(cb));
            let rule = applicable(&rules, &RuleKind::ComponentClearance, &ia, Some(&ib));
            let gap = rule.and_then(|r| r.length("GAP")).map_or(0, |l| l.0);
            if gap < 0 || rule.is_some_and(|r| coppercraft_model::rules::values::ComponentClearance::read(r).bodies == Some(false)) {
                continue;
            }
            // By their own shapes, else by those the 3D view shows.
            let own = rule.is_some_and(by_body) && parts.contains(&a.component) && parts.contains(&b.component);
            let which = |s: &BodyShape| (s.component, if s.kind == BodyKind::Leads && !own { BodyKind::MadeUp } else { s.kind });
            let (sa, sb) = (which(a), which(b));
            if seen.contains(&(sa, sb)) {
                continue;
            }
            let unused = if own { BodyKind::MadeUp } else { BodyKind::Box };
            if [a, b].iter().any(|s| s.kind == unused) {
                continue;
            }
            // No vertical gap means Altium's "Infinite": parts are never apart in height.
            let vgap = rule.and_then(|r| r.length("VERTICALGAP")).map_or(Coord::MAX, |l| l.0);
            // Apart in height (a part under another's overhang, or the other side of the board).
            let dz = (a.z.0 - b.z.1).max(b.z.0 - a.z.1);
            if dz as f64 + SLACK >= vgap as f64 && dz >= 0 {
                continue;
            }
            if !geos[i].bbox.inflate(gap).intersects(&geos[j].bbox) {
                continue;
            }
            let (d, at) = distance(&geos[i], &geos[j]);
            let reach = TOUCH.max(gap as f64 - SLACK);
            if d > reach {
                continue;
            }
            if [a, b].iter().any(|s| s.kind == BodyKind::Box && s.z.0 == s.z.1) {
                decided.extend([a.component, b.component]);
                continue;
            }
            seen.insert((sa, sb));
            let Some(d) = closest(sa, sb, reach, (vgap as f64 - SLACK).max(0.0)) else { continue };
            clash.insert((a.component, b.component));
            let what = if d <= TOUCH { "touch".to_string() } else { format!("are {:.3} mm apart", to_mm(d.round() as Coord)) };
            let name = rule.map_or_else(|| format!("ComponentClearance {}", mm_str(gap)), |r| label(r, &mm_str(gap)));
            let message = format!("{name}: the 3D bodies of {} and {} {what}: move one of them (pcb.component.place)", ca.designator, cb.designator);
            let items = vec![ItemRef::Part { designator: ca.designator.clone(), id: Id(0) }, ItemRef::Part { designator: cb.designator.clone(), id: Id(0) }];
            out.push(Violation { kind: Kind::ComponentClearance, message, at, items });
        }
    }
    if !off {
        out.extend(unjudged(board, &decided, bodies));
    }
    let ring = outline_ring(board);
    if ring.len() >= 3 {
        let mut done: HashSet<usize> = HashSet::new();
        for b in bodies.iter().filter(|b| b.kind != BodyKind::Box) {
            let c = &board.components[b.component];
            if at_edge(c) || done.contains(&b.component) || found.iter().any(|v| named(v, Kind::ComponentOffBoard, &c.designator)) {
                continue;
            }
            let Some(at) = b.hull.iter().find(|p| !on_board(&ring, **p)) else { continue };
            done.insert(b.component);
            let message = format!("the 3D body of {} overhangs the board edge: move it onto the board (pcb.component.place), or grow the outline", c.designator);
            out.push(Violation { kind: Kind::ComponentOffBoard, message, at: *at, items: vec![ItemRef::Part { designator: c.designator.clone(), id: Id(0) }] });
        }
    }
    found.extend(out);
}

/// The parts, by index, that a rule testing 3D bodies judges by the box round their footprint, as
/// they have a height but no body. A part wider than its footprint can then clash unseen.
pub fn judged_by_box(board: &Board, bodies: &[BodyShape]) -> Vec<usize> {
    let rules = effective_rules(board);
    let testing: Vec<&Rule> = rules.iter().filter(|r| r.kind() == RuleKind::ComponentClearance && r.enabled() && r.get("DRCCHECK") != Some("FALSE") && by_body(r) && r.length("GAP").is_none_or(|g| g.0 >= 0)).collect();
    let mut parts: Vec<usize> = bodies.iter().filter(|b| b.kind == BodyKind::Box && b.z.0 != b.z.1).map(|b| b.component).collect();
    parts.sort_unstable();
    parts.dedup();
    parts.retain(|&i| testing.iter().any(|r| r.applies(&Info::part(board, &board.components[i]), None)));
    parts
}

/// One warning for the parts of the pairs `decided` by 3D bodies that cannot be judged that way:
/// those with no body and no height, and those whose body is somewhere else on the board.
fn unjudged(board: &Board, decided: &HashSet<usize>, bodies: &[BodyShape]) -> Option<Violation> {
    // The box round what is tested of each part, and whether that has any height.
    let mut of: HashMap<usize, (Rect, bool)> = HashMap::new();
    for b in bodies.iter().filter(|b| matches!(b.kind, BodyKind::Body | BodyKind::Box)) {
        let (r, tall) = of.entry(b.component).or_insert((Rect::EMPTY, false));
        b.hull.iter().for_each(|p| r.add(*p));
        *tall |= b.z.0 != b.z.1;
    }
    let (mut flat, mut away) = (vec![], vec![]);
    for (i, c) in board.components.iter().enumerate().filter(|(i, _)| decided.contains(i)) {
        let Some((r, tall)) = of.get(&i) else { continue };
        let away_from = |yard: Vec<Point>| !yard.into_iter().collect::<Rect>().intersects(r);
        let list = if !tall { &mut flat } else if courtyard(c).is_some_and(away_from) { &mut away } else { continue };
        list.push(&**c);
    }
    let all: Vec<&Component> = flat.iter().chain(&away).copied().collect();
    let names = |l: &[&Component]| {
        let more = if l.len() > 20 { format!(" and {} more", l.len() - 20) } else { String::new() };
        l.iter().take(20).map(|c| c.designator.as_str()).collect::<Vec<_>>().join(", ") + &more
    };
    let why: Vec<String> = [(&flat, "no 3D body and no height"), (&away, "3D body placed away from the part")].into_iter().filter(|(l, _)| !l.is_empty()).map(|(l, why)| format!("{why} ({})", names(l))).collect();
    let message = format!("Component clearance not checked for {} part{}: {}", all.len(), if all.len() == 1 { "" } else { "s" }, why.join(", "));
    let items = all.iter().map(|c| ItemRef::Part { designator: c.designator.clone(), id: Id(0) }).collect();
    Some(Violation { kind: Kind::UncheckedPart, message, at: all.first()?.placement.at, items })
}

#[cfg(test)]
mod tests {
    use super::super::fab::{rounded_rect_hull, rounded_rect_outline};
    use super::*;

    fn clashes(b: &Board, bodies: &[BodyShape]) -> Vec<Violation> {
        let mut found = vec![];
        // Shapes as simple as their outlines.
        body_clearance(b, bodies, &|_, _, _, _| Some(0.0), &mut found);
        found
    }

    fn square(x: Coord, y: Coord, s: Coord) -> Vec<Point> {
        vec![pt(x, y), pt(x + s, y), pt(x + s, y + s), pt(x, y + s)]
    }

    fn board(n: usize) -> Board {
        let mut b = Board::default();
        let o = square(0, 0, mm(50.0));
        b.outline = (0..4).map(|i| Edge::Line { a: o[i], b: o[(i + 1) % 4] }).collect();
        for i in 0..n {
            let footprint = Footprint { name: "X".into(), description: String::new(), items: vec![], bodies: vec![] };
            let placement = coppercraft_model::geom::BoardPlacement { at: pt(0, 0), rotation: 0.0, mirror: false };
            b.components.push(Component { part: Default::default(), id: Id(0), origin: None, designator: format!("U{}", i + 1), placement, footprint, params: vec![], unique_id: String::new(), locked: false }.into());
        }
        b
    }

    #[test]
    fn overlapping_bodies_at_the_same_height_clash_but_not_when_one_stands_above_the_other() {
        let b = board(2);
        let low = BodyShape { component: 0, hull: square(mm(10.0), mm(10.0), mm(5.0)), z: (mm(1.6), mm(3.0)), kind: BodyKind::Body };
        let beside = BodyShape { component: 1, hull: square(mm(12.0), mm(12.0), mm(5.0)), z: (mm(1.6), mm(2.0)), kind: BodyKind::Body };
        let v = clashes(&b, &[low.clone(), beside.clone()]);
        assert_eq!(v.iter().map(|v| v.kind).collect::<Vec<_>>(), vec![Kind::ComponentClearance]);
        assert!(v[0].message.contains("U1 and U2"), "{}", v[0].message);
        // With no rule the vertical clearance is infinite (Altium's default): a part higher up still clashes.
        let over = BodyShape { z: (mm(3.5), mm(5.0)), ..beside.clone() };
        assert_eq!(clashes(&b, &[low.clone(), over.clone()]).len(), 1);
        // A rule with a vertical gap lets a part stand clear above the other.
        let mut with_gap = b.clone();
        let mut rule = Rule::new(RuleKind::ComponentClearance, "ComponentClearance", 1);
        rule.set("GAP", "10mil");
        rule.set("VERTICALGAP", "10mil");
        with_gap.rules.push(rule);
        assert!(clashes(&with_gap, &[low.clone(), over]).is_empty());
        // Apart sideways.
        let far = BodyShape { hull: square(mm(30.0), mm(30.0), mm(5.0)), ..beside };
        assert!(clashes(&b, &[low, far]).is_empty());
    }

    #[test]
    fn a_body_with_the_same_round_corners_is_not_overhanging_until_moved_out() {
        let mut b = board(1);
        b.outline = rounded_rect_outline(0, 0, mm(40.0), mm(30.0), mm(3.5));
        let hull = rounded_rect_hull(0, 0, mm(40.0), mm(30.0), mm(3.5), 10);
        let flush = BodyShape { component: 0, hull, z: (mm(1.6), mm(3.0)), kind: BodyKind::Body };
        assert!(clashes(&b, &[flush.clone()]).is_empty(), "{:?}", clashes(&b, &[flush.clone()]));
        let moved = BodyShape { hull: flush.hull.iter().map(|p| *p + pt(0, mm(0.02))).collect(), ..flush };
        let v = clashes(&b, &[moved]);
        assert_eq!(v.iter().map(|v| v.kind).collect::<Vec<_>>(), vec![Kind::ComponentOffBoard], "{v:?}");
        assert!(v[0].message.contains("U1"));
    }

    #[test]
    fn a_body_over_the_board_edge_is_reported_once() {
        let b = board(1);
        let hang = BodyShape { component: 0, hull: square(mm(48.0), mm(10.0), mm(5.0)), z: (mm(1.6), mm(3.0)), kind: BodyKind::Body };
        let legs = BodyShape { z: (mm(-1.0), mm(0.0)), ..hang.clone() };
        let v = clashes(&b, &[hang, legs]);
        assert_eq!(v.iter().map(|v| v.kind).collect::<Vec<_>>(), vec![Kind::ComponentOffBoard]);
        assert!(v[0].message.contains("U1"));
    }

    /// Which pairs are still reported when `found` holds a courtyard overlap of U1 and U2 and the
    /// bodies of the two have these kinds, under Altium's rule for 3D bodies or a plain one.
    fn left(kinds: [BodyKind; 2], by_body: bool, meet: bool) -> Vec<String> {
        let mut b = board(2);
        let mut rule = Rule::new(RuleKind::ComponentClearance, "Bodies", 1);
        rule.set("GAP", "0.01mm");
        rule.set("VERTICALGAP", "10mil");
        rule.set("COLLISIONCHECKMODE", if by_body { "3" } else { "FullCheck" });
        b.rules.push(rule);
        let shape = |component: usize| BodyShape { component, hull: square(mm(10.0), mm(10.0), mm(2.0)), z: (mm(1.6), mm(2.0)), kind: kinds[component] };
        let part = |d: &str| ItemRef::Part { designator: d.into(), id: Id(0) };
        let mut found = vec![Violation { kind: Kind::ComponentClearance, message: "courtyards".into(), at: pt(0, 0), items: vec![part("U1"), part("U2")] }];
        body_clearance(&b, &[shape(0), shape(1)], &|_, _, _, _| meet.then_some(0.0), &mut found);
        found.into_iter().map(|v| v.message).collect()
    }

    #[test]
    fn bodies_replace_courtyards_only_where_the_rule_and_both_parts_allow_it() {
        use BodyKind::*;
        // Their real shapes keep apart: Altium accepts them.
        assert!(left([Body, Body], true, false).is_empty());
        assert!(left([Body, Box], true, false).is_empty());
        // They meet: reported as bodies.
        for other in [Body, Box] {
            let v = left([Body, other], true, true);
            assert!(v.len() == 1 && v[0].contains("3D bodies of U1 and U2 touch"), "{v:?}");
        }
        // Unless the rule tests no bodies at all.
        let mut b = board(2);
        b.rules.push(Rule::new(RuleKind::ComponentClearance, "Drawn", 1));
        let shape = |component| BodyShape { component, hull: square(mm(10.0), mm(10.0), mm(2.0)), z: (mm(1.6), mm(2.0)), kind: Body };
        assert_eq!(clashes(&b, &[shape(0), shape(1)]).len(), 1);
        b.rules[0].set("CHECKBODIES", "FALSE");
        assert!(clashes(&b, &[shape(0), shape(1)]).is_empty());
        // A rule for courtyards, or a part with no body and no known height, keeps the courtyards.
        assert_eq!(left([Body, Body], false, false), ["courtyards"]);
        assert_eq!(left([Body, MadeUp], true, false), ["courtyards"]);
    }

    #[test]
    fn parts_that_share_a_designator_do_not_hide_each_other() {
        let mut b = board(3);
        b.components[1].designator = "U1".into();
        b.components[2].designator = "U2".into();
        let mut rule = Rule::new(RuleKind::ComponentClearance, "Bodies", 1);
        rule.set("GAP", "0.01mm");
        rule.set("COLLISIONCHECKMODE", "3");
        b.rules.push(rule);
        let shape = |component, x: f64, kind| BodyShape { component, hull: square(mm(x), mm(10.0), mm(2.0)), z: (mm(1.6), mm(2.0)), kind };
        let part = |d: &str| ItemRef::Part { designator: d.into(), id: Id(0) };
        let courtyards = || vec![Violation { kind: Kind::ComponentClearance, message: "courtyards".into(), at: pt(0, 0), items: vec![part("U1"), part("U2")] }];
        // One U1 holds a body, the one whose courtyard meets U2's does not.
        let mut found = courtyards();
        body_clearance(&b, &[shape(0, 30.0, BodyKind::Body), shape(1, 10.0, BodyKind::MadeUp), shape(2, 10.0, BodyKind::Body)], &|_, _, _, _| None, &mut found);
        assert!(found.iter().any(|v| v.message == "courtyards"), "{found:?}");
        // The courtyard report is of one U1, the bodies that meet are of the other.
        b.rules[0].set("COLLISIONCHECKMODE", "0");
        let mut found = courtyards();
        body_clearance(&b, &[shape(0, 10.0, BodyKind::Body), shape(2, 10.0, BodyKind::Body)], &|_, _, _, _| Some(0.0), &mut found);
        assert_eq!(found.len(), 2, "{found:?}");
        // One U1 is off the board, and the body of the other hangs over its edge.
        let mut found = vec![Violation { kind: Kind::ComponentOffBoard, message: "off".into(), at: pt(0, 0), items: vec![part("U1")] }];
        body_clearance(&b, &[shape(1, 49.0, BodyKind::Body)], &|_, _, _, _| None, &mut found);
        assert_eq!(found.len(), 2, "{found:?}");
    }
}
