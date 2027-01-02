//! Rule scopes DRC cannot evaluate.

use super::*;
use coppercraft_model::rules::{Expr, Func, query::Literal};

/// A rule whose scope CopperCraft cannot evaluate, with why and how to put it right.
#[derive(Debug, Clone, PartialEq)]
pub struct UncheckedRule {
    pub kind: RuleKind,
    pub rule: String,
    pub reason: String,
    pub fix: String,
    /// The nets the rule covers when that is known (a delay rule's groups); none when the scope
    /// itself cannot be evaluated, so which nets it holds is not known.
    pub nets: Option<Vec<NetId>>,
}

impl UncheckedRule {
    pub fn label(&self) -> String {
        format!("{} ({})", self.kind, self.rule)
    }

    /// The warning `pcb.drc` gives.
    pub fn message(&self) -> String {
        if self.fix.is_empty() { format!("{}: {}", self.label(), self.reason) } else { format!("{}: {}; {}", self.label(), self.reason, self.fix) }
    }

    /// For `design.check` and the tuning commands: says it could not be checked, with the reason
    /// and what to do next.
    pub fn not_checked(&self) -> String {
        if self.fix.is_empty() { format!("{} could not be checked: {}", self.label(), self.reason) } else { format!("{} could not be checked: {}; {}", self.label(), self.reason, self.fix) }
    }
}

impl Ctx<'_> {
    /// One warning for each enabled rule whose scope uses something that cannot be evaluated: an
    /// Altium function or property CopperCraft does not have, or a scope that does not parse.
    /// That part counts as false, so the rule may match nothing, and `not` of it everything.
    pub(crate) fn unsupported_scopes(&mut self) {
        let classed = coppercraft_shapes::Classed::of(self.board);
        for rule in self.rules.iter().filter(|r| used(r)) {
            if let Some(u) = unsupported_rule(rule, self.board, classed) {
                self.out.push(Violation { kind: Kind::UncheckedScope, message: u.message(), at: pt(0, 0), items: vec![] });
            }
        }
    }

    /// One warning on a board imported before Altium's layer numbers were kept, when a rule has
    /// values by layer: which inner layer they are for is not known, so they are not used there.
    pub(crate) fn unknown_layers(&mut self) {
        let by_layer = |r: &&Rule| match r.values() {
            RuleValues::Width(w) => w.layers.iter().any(|l| routing::layer_key(&l.0).starts_with("MID")),
            RuleValues::DiffPairsRouting(d) => d.layers.iter().any(|l| routing::layer_key(&l.0).starts_with("MID")),
            RuleValues::RoutingLayers(l) => l.layers.iter().any(|(l, on)| !on && routing::layer_key(l).starts_with("MID")),
            _ => false,
        };
        let numbered = self.board.stack.layers.iter().any(|l| l.altium.is_some());
        if self.board.imported == 0 || numbered || self.copper.count() < 3 {
            return;
        }
        let rules: Vec<&str> = self.rules.iter().filter(|r| used(r)).filter(by_layer).map(Rule::name).collect();
        if !rules.is_empty() {
            let message = format!("{}: these rules give values for single inner layers, but this board was imported by an older CopperCraft, which did not keep which layer is which, so they are not checked on the inner layers; import the Altium board again to check them", rules.join(", "));
            self.out.push(Violation { kind: Kind::UncheckedScope, message, at: pt(0, 0), items: vec![] });
        }
    }
}

/// Why a rule's scope uses something DRC cannot evaluate, with the fix, if it does.
fn unsupported_rule(rule: &Rule, board: &Board, classed: coppercraft_shapes::Classed) -> Option<UncheckedRule> {
    // Mask and paste expansions ask pads that do not know their differential pair.
    let pairs = !matches!(rule.kind(), RuleKind::SolderMaskExpansion | RuleKind::PasteMaskExpansion);
    let (a, b) = rule.queries();
    let mut odd = vec![];
    for q in [a, b] {
        q.expr.each(&mut |e| odd.extend(unsupported(e, classed, pairs)));
    }
    odd.sort();
    odd.dedup();
    if odd.is_empty() {
        return None;
    }
    let again = if board.imported > 0 && odd.iter().any(|o| ["InDifferentialPairClass", "InPadClass", "InPolygonClass"].contains(&o.as_str())) { " (if the Altium board has classes of that kind, import it again to bring them in)" } else { "" };
    Some(UncheckedRule {
        kind: rule.kind(),
        rule: rule.name().to_string(),
        reason: format!("the scope uses {}, which CopperCraft cannot evaluate, so that part counts as false and the rule may match nothing, or with `not` everything", odd.join(", ")),
        fix: format!("rewrite the scope with nets, net classes, parts, layers or object kinds (rules.set {{\"name\": \"{}\", \"scope1\": \"InNet('GND') or InComponent('U1')\"}}){again}", rule.name()),
        nets: None,
    })
}

/// The component classes a scope names that the board does not have, with the fix.
pub(crate) fn missing_class_rule(rule: &Rule, board: &Board) -> Option<UncheckedRule> {
    let has = |class: &String| board.component_classes.iter().any(|c| c.name.eq_ignore_ascii_case(class));
    let (a, b) = rule.queries();
    let mut classes = vec![];
    component_classes(&a.expr, &mut classes);
    component_classes(&b.expr, &mut classes);
    classes.retain(|c| !has(c));
    classes.dedup();
    let first = classes.first()?;
    Some(UncheckedRule {
        kind: rule.kind(),
        rule: rule.name().to_string(),
        reason: format!("the scope names component class {}, which the board does not have, so it matches no part and this rule does not check those parts", classes.join(", ")),
        fix: format!("make the class (pcb.component_class.set {{\"name\": \"{first}\", \"components\": [\"U1\", \"C1\"]}}) or change the scope (rules.set)"),
        nets: None,
    })
}

/// The component classes a scope names, other than Altium's own `All Components`.
fn component_classes(e: &Expr, out: &mut Vec<String>) {
    match e {
        Expr::Call(Func::InComponentClass, args) => out.extend(args.first().filter(|a| !a.eq_ignore_ascii_case("All Components")).cloned()),
        Expr::Cmp(property, _, Literal::Str(class)) if property.eq_ignore_ascii_case("ComponentClass") && !class.eq_ignore_ascii_case("All Components") => out.push(class.clone()),
        Expr::Not(a) => component_classes(a, out),
        Expr::And(a, b) | Expr::Or(a, b) | Expr::Xor(a, b) => {
            component_classes(a, out);
            component_classes(b, out);
        }
        _ => {}
    }
}

/// Every enabled rule whose scope CopperCraft cannot evaluate, as `pcb.drc` warns about them.
pub fn unchecked_rules(board: &Board) -> Vec<UncheckedRule> {
    let classed = coppercraft_shapes::Classed::of(board);
    let rules = effective_rules(board);
    let mut out = vec![];
    for rule in rules.iter().filter(|r| used(r)) {
        out.extend(unsupported_rule(rule, board, classed));
        out.extend(missing_class_rule(rule, board));
    }
    out
}

/// Whether the rule's scope matters: DRC checks the rule, or the Gerbers apply it to the mask or paste.
pub(crate) fn used(r: &Rule) -> bool {
    r.enabled() && !silent(r) && (checks(&r.kind()) || matches!(r.kind(), RuleKind::SolderMaskExpansion | RuleKind::PasteMaskExpansion))
}

/// What `e` itself asks that DRC cannot answer. `pairs`: the rule is checked on objects that know
/// their differential pair.
fn unsupported(e: &Expr, classed: coppercraft_shapes::Classed, pairs: bool) -> Option<String> {
    let of_pair = match e {
        Expr::Call(f, _) => matches!(f, Func::InDifferentialPair | Func::InAnyDifferentialPair | Func::InDifferentialPairClass),
        Expr::Cmp(property, ..) => property.eq_ignore_ascii_case("DifferentialPair"),
        _ => false,
    };
    if Info::answers(e, classed) && (pairs || !of_pair) {
        return None;
    }
    match e {
        Expr::Unsupported(name) | Expr::Cmp(name, ..) => Some(name.clone()),
        Expr::Call(f, _) => Some(format!("{f:?}")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use crate::*;

    fn warnings(rules: Vec<Rule>) -> Vec<String> {
        let b = Board { rules, ..Default::default() };
        check(&b).into_iter().filter(|v| v.kind == Kind::UncheckedScope).map(|v| v.message).collect()
    }

    fn rule(name: &str, scope1: &str, scope2: &str) -> Rule {
        let mut r = Rule::new(RuleKind::Clearance, name, 1);
        r.set_scope1(scope1);
        r.set_scope2(scope2);
        r
    }

    #[test]
    fn a_scope_drc_cannot_evaluate_is_reported_once_for_each_enabled_rule() {
        // An unknown function, alone, negated and on both sides: one warning for the rule.
        for (scope1, scope2, what) in [
            ("InNet('A') and IsBGA", "All", "IsBGA"),
            ("not IsBGA", "IsLCC or IsBGA", "IsBGA, IsLCC"),
            ("InPadClass('Thermal')", "All", "InPadClass"),
            ("not InPolygonClass('ToEdge')", "All", "InPolygonClass"),
            ("All", "InRoom('Radio')", "InRoom"),
            ("InDifferentialPairClass('USB')", "All", "InDifferentialPairClass"),
            ("Colour = 'red'", "All", "Colour"),
            ("PadClass = 'Thermal'", "All", "PadClass"),
            ("TrackWidth > 10mil", "All", "TrackWidth"),
            ("InNet('A'", "All", "InNet('A'"),
        ] {
            let w = warnings(vec![rule("Odd", scope1, scope2)]);
            assert_eq!(w.len(), 1, "{scope1} / {scope2}: {w:?}");
            assert!(w[0].starts_with(&format!("Clearance (Odd): the scope uses {what}, which CopperCraft cannot evaluate")), "{}", w[0]);
            assert!(w[0].contains("rules.set {\"name\": \"Odd\", \"scope1\": "), "{}", w[0]);
        }
        // Scopes it can evaluate, and a disabled rule, say nothing.
        for scope in ["All", "", "InNet('A') or InNetClass('P')", "HoleDiameter > 10mil", "Net Like 'A*' and OnLayer('Top Layer')", "IsVia and not InComponent('U1')", "InAnyDifferentialPair and OnMid", "inPoly or IsThruPin or iswire", "IsKeepOut", "InPadClass('All Pads')", "InPolygonClass('All Polygons') or IsThruVia", "ComponentClass = 'All Components'", "ComponentClass <> 'all components'"] {
            assert!(warnings(vec![rule("Fine", scope, "All")]).is_empty(), "{scope}");
        }
        let mut off = rule("Off", "IsBGA", "All");
        off.set_enabled(false);
        assert!(warnings(vec![off]).is_empty());
        let mut pair = Rule::new(RuleKind::DiffPairsRouting, "Pairs", 1);
        pair.set_scope1("InDifferentialPair('USB')");
        assert!(warnings(vec![pair]).is_empty());
        // Pair classes are answered on a board that has some, and Altium's own class of every pair always.
        let classed = Board { rules: vec![rule("USB", "InDifferentialPairClass('USB')", "All")], pair_classes: vec![coppercraft_model::pcb::PairClass { name: "USB".into(), pairs: vec![] }], ..Default::default() };
        assert!(!check(&classed).iter().any(|v| v.kind == Kind::UncheckedScope));
        assert!(warnings(vec![rule("Fine", "InDifferentialPairClass('All Differential Pairs')", "All")]).is_empty());
        // So are pad and polygon classes.
        let classed = Board {
            rules: vec![rule("Pads", "InPadClass('Hot') or PadClass = 'Hot'", "All"), rule("Edge", "not InPolygonClass('ToEdge')", "All")],
            pad_classes: vec![coppercraft_model::pcb::PadClass { name: "Hot".into(), pads: vec![] }],
            polygon_classes: vec![coppercraft_model::pcb::PolygonClass { name: "ToEdge".into(), polygons: vec![] }],
            ..Default::default()
        };
        assert!(!check(&classed).iter().any(|v| v.kind == Kind::UncheckedScope));
        // Mask and paste expansion rules are applied when Gerbers are made: theirs count too.
        let mut mask = Rule::new(RuleKind::SolderMaskExpansion, "Mask", 1);
        mask.set_scope1("IsBGA or InDifferentialPair('USB')");
        assert_eq!(warnings(vec![mask.clone()]).len(), 1);
        // So does a component class the board does not have.
        mask.set_scope1("InComponentClass('Fine')");
        let w = warnings(vec![mask]);
        assert!(w.len() == 1 && w[0].contains("component class Fine, which the board does not have"), "{w:?}");
    }

    /// A looser rule for one pair class comes before the rule for every pair, for the pairs in it.
    #[test]
    fn a_rule_for_a_pair_class_is_followed_for_the_pairs_in_it() {
        use coppercraft_model::pcb::{DiffPair, Item, Kind as K, Layer, Net, NetId, PairClass};
        let track = |id: u64, net: u32, y: i64| Item { id: coppercraft_model::Id(id), origin: None, net: Some(NetId(net)), kind: K::Track { layer: Layer::Copper(0), a: pt(0, y), b: pt(5_000_000, y), width: 100_000 } }.into();
        let mut rules = vec![rule("Class", "InDifferentialPairClass('MGT')", "InAnyDifferentialPair"), rule("Any", "InAnyDifferentialPair", "InAnyDifferentialPair")];
        rules[0].set("GAP", "0.1mm");
        rules[1].set("GAP", "0.3mm");
        rules[1].set("PRIORITY", "2");
        let mut b = Board { rules, items: vec![track(1, 0, 0), track(2, 2, 300_000)], ..Default::default() };
        b.nets = ["A_P", "A_N", "B_P", "B_N"].map(|n| Net { name: n.into() }).to_vec();
        b.pairs = ["A", "B"].map(|n| DiffPair { name: n.into(), positive: format!("{n}_P"), negative: format!("{n}_N") }).to_vec();
        b.pair_classes = vec![PairClass { name: "MGT".into(), pairs: vec!["A".into(), "B".into()] }];
        let near = |b: &Board| check(b).iter().filter(|v| v.kind == Kind::Clearance).count();
        assert_eq!(near(&b), 0);
        b.pair_classes[0].pairs.clear();
        assert_eq!(near(&b), 1);
    }
}
