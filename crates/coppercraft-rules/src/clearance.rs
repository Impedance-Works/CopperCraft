//! The gap the Clearance rules ask between two objects, on different nets or on one. DRC, the
//! router and pours all take it from here, so copper one of them places is copper the others accept.

use crate::kind::RuleKind;
use crate::query::{ObjectInfo, ObjectKind};
use crate::rule::{Rule, parse_bool};
use crate::set::of_kind;
use crate::units::{checked_nm, parse_length};

/// Which nets a Clearance rule is between (`NETSCOPE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Between {
    /// Different nets, or any two.
    Nets,
    /// The two nets of one differential pair (`SameDiffPairs`).
    Pair,
    /// Two objects of one net (`SameNet`, `SameNetOnly`).
    SameNet,
}

impl Between {
    pub(crate) fn of(rule: &Rule) -> Between {
        let s = rule.get("NETSCOPE").unwrap_or("").trim().to_ascii_lowercase();
        if s.starts_with("samenet") {
            Between::SameNet
        } else if s.starts_with("samediffpair") {
            Between::Pair
        } else {
            Between::Nets
        }
    }
}

/// A Clearance rule's `GAP`, and the gaps its `OBJECTCLEARANCES` table gives pairs of object
/// types instead: `ClearanceObj_THPad-ClearanceObj_Poly:118504`, in 1/10000 mil.
#[derive(Debug, Clone, Default)]
pub(crate) struct Gaps {
    gap: Option<i64>,
    types: Vec<(String, String, i64)>,
    /// `IGNOREPADTOPADCLEARANCEINFOOTPRINT`.
    skips_own_pads: bool,
}

impl Gaps {
    pub(crate) fn of(rule: &Rule) -> Gaps {
        let types = rule.get("OBJECTCLEARANCES").unwrap_or("").split(';').filter_map(|entry| {
            let (pair, gap) = entry.split_once(':')?;
            let (a, b) = pair.split_once('-')?;
            let name = |s: &str| s.trim().trim_start_matches("ClearanceObj_").to_ascii_lowercase();
            let gap = gap.trim().parse::<f64>().map_or_else(|_| parse_length(gap), |v| checked_nm(v * 2.54))?;
            Some((name(a), name(b), gap))
        }).collect();
        Gaps { gap: rule.length("GAP").map(|l| l.0), types, skips_own_pads: rule.get("IGNOREPADTOPADCLEARANCEINFOOTPRINT").and_then(parse_bool) == Some(true) }
    }

    fn between(&self, a: &str, b: &str) -> Option<i64> {
        self.types.iter().find(|(x, y, _)| (x == a && y == b) || (x == b && y == a)).map(|t| t.2)
    }

    fn widest(&self) -> i64 {
        self.types.iter().map(|t| t.2).chain(self.gap).max().unwrap_or(0)
    }
}

/// What an `OBJECTCLEARANCES` table calls an object.
fn type_name(o: &dyn ObjectInfo) -> &'static str {
    match o.kind() {
        ObjectKind::Track => "track",
        ObjectKind::Arc => "arc",
        ObjectKind::Pad if o.has_hole() => "thpad",
        ObjectKind::Pad => "smdpad",
        ObjectKind::Via => "via",
        ObjectKind::Fill => "fill",
        ObjectKind::Polygon => "poly",
        ObjectKind::Region => "region",
        ObjectKind::Text => "text",
        ObjectKind::Component | ObjectKind::ComponentBody | ObjectKind::Other => "",
    }
}

/// The enabled Clearance rules, best priority first.
#[derive(Debug, Clone)]
pub struct Clearances<'a>(Vec<&'a Rule>);

impl<'a> Clearances<'a> {
    pub fn of(rules: &'a [Rule]) -> Clearances<'a> {
        Clearances(of_kind(rules, &RuleKind::Clearance))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The largest gap any of the rules asks: nothing further apart can break one.
    pub fn reach(&self) -> i64 {
        self.0.iter().map(|r| r.gaps().widest()).max().unwrap_or(0).max(0)
    }

    /// Only the rules that `a` can be one side of.
    pub fn facing(&self, a: &dyn ObjectInfo) -> Clearances<'a> {
        Clearances(self.0.iter().copied().filter(|r| {
            let (s1, s2) = r.queries();
            [s1, s2].iter().any(|q| q.known(a) != Some(false))
        }).collect())
    }

    /// The one gap every pair of objects gets, when the rules say the same for all of them.
    pub fn uniform(&self) -> Option<i64> {
        let first = self.0.first()?;
        let (s1, s2) = first.queries();
        (first.between() == Between::Nets && s1.is_all() && s2.is_all() && first.gaps().types.iter().all(|t| (t.0 == "hole" || t.1 == "hole") && t.2 == 0)).then_some(first.gaps().gap)?
    }

    fn find(&self, a: &dyn ObjectInfo, b: &dyn ObjectInfo, ok: impl Fn(&Rule) -> bool) -> Option<(&'a Rule, i64)> {
        let rule = self.0.iter().copied().find(|r| ok(r) && holds(r, a, b) && r.applies(a, Some(b)))?;
        Some((rule, gap(rule, a, b)?))
    }

    /// The rule Altium applies between `a` and `b`, the best priority one whose scopes match
    /// either way round, with the gap it asks for objects of their types.
    pub fn between(&self, a: &dyn ObjectInfo, b: &dyn ObjectInfo) -> Option<(&'a Rule, i64)> {
        self.find(a, b, |_| true)
    }

    /// [`between`](Self::between) for two objects on one net, which only rules for one net or
    /// any net hold between.
    pub fn between_same_net(&self, a: &dyn ObjectInfo, b: &dyn ObjectInfo) -> Option<(&'a Rule, i64)> {
        self.find(a, b, |r| r.between() == Between::SameNet || (r.between() == Between::Nets && any_net(r)))
    }

    /// The gap to leave between `a` and `b`: that of [`Clearances::between`], or more when a rule
    /// of better priority may apply but its scope asks something the objects cannot answer. With
    /// `hole`, the gap to the hole of `b`, which a table can name too.
    pub fn at_least(&self, a: &dyn ObjectInfo, b: &dyn ObjectInfo, hole: bool) -> Option<i64> {
        let mut most = None;
        for r in self.0.iter().filter(|r| holds(r, a, b)) {
            let (s1, s2) = r.queries();
            let ways = [(a, b), (b, a)].map(|(a, b)| match (s1.known(a), s2.known(b)) {
                (Some(false), _) | (_, Some(false)) => Some(false),
                (Some(_), Some(_)) => Some(true),
                _ => None,
            });
            if ways == [Some(false); 2] {
                continue;
            }
            most = most.max(gap(r, a, b));
            if hole {
                most = most.max(r.gaps().between(type_name(a), "hole"));
            }
            if ways.contains(&Some(true)) {
                break;
            }
        }
        most
    }
}

fn any_net(rule: &Rule) -> bool {
    rule.get("NETSCOPE").is_some_and(|s| s.trim().eq_ignore_ascii_case("AnyNet"))
}

/// Whether the rule holds between the nets of `a` and `b`.
fn holds(rule: &Rule, a: &dyn ObjectInfo, b: &dyn ObjectInfo) -> bool {
    let same = a.net().is_some() && a.net() == b.net();
    match rule.between() {
        Between::SameNet => same,
        Between::Pair => !same && a.diff_pair().is_some() && a.diff_pair() == b.diff_pair(),
        Between::Nets => true,
    }
}

/// The gap `rule` asks between `a` and `b`. Two pads of one part need none when the rule says to
/// ignore pad to pad clearances within a footprint.
fn gap(rule: &Rule, a: &dyn ObjectInfo, b: &dyn ObjectInfo) -> Option<i64> {
    let pads = a.kind() == ObjectKind::Pad && b.kind() == ObjectKind::Pad;
    if pads && a.component().is_some() && a.component() == b.component() && rule.gaps().skips_own_pads {
        return Some(0);
    }
    rule.gaps().between(type_name(a), type_name(b)).or(rule.gaps().gap)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Expr;

    /// An object on a net, maybe of a pair, that cannot say which room it is in.
    struct Obj(ObjectKind, &'static str, Option<&'static str>);

    impl ObjectInfo for Obj {
        fn kind(&self) -> ObjectKind {
            self.0
        }
        fn net(&self) -> Option<&str> {
            Some(self.1)
        }
        fn diff_pair(&self) -> Option<&str> {
            self.2
        }
        fn polygon(&self) -> Option<&str> {
            (self.0 == ObjectKind::Polygon).then_some("GND")
        }
        fn unknown(&self, e: &Expr) -> bool {
            matches!(e, Expr::Call(crate::Func::InRoom, _))
        }
    }

    fn rule(priority: i64, nets: &str, gap: &str, a: &str, b: &str) -> Rule {
        let mut r = Rule::new(RuleKind::Clearance, nets, priority);
        r.set("NETSCOPE", nets);
        r.set("GAP", gap);
        r.set_scope1(a);
        r.set_scope2(b);
        r
    }

    #[test]
    fn rules_for_one_net_or_one_pair_do_not_hold_between_other_nets() {
        let rules = [rule(1, "SameNetOnly", "9mil", "All", "All"), rule(2, "SameDiffPairs", "4mil", "All", "All"), rule(3, "DifferentNets", "6mil", "All", "All")];
        let all = Clearances::of(&rules);
        let (p, n, other) = (Obj(ObjectKind::Track, "D_P", Some("D")), Obj(ObjectKind::Track, "D_N", Some("D")), Obj(ObjectKind::Track, "X", None));
        assert_eq!(all.between(&p, &n).map(|r| r.1), Some(101_600));
        assert_eq!(all.between(&p, &other).map(|r| r.1), Some(152_400));
        assert_eq!(all.between(&other, &other).map(|r| r.1), Some(228_600));
        assert_eq!(all.between_same_net(&other, &other).map(|r| r.1), Some(228_600));
        assert_eq!(all.between_same_net(&p, &n), None);
        assert_eq!((all.uniform(), all.reach()), (None, 228_600));
        assert_eq!(Clearances::of(&rules[2..]).uniform(), Some(152_400));
        assert_eq!(Clearances::of(&rules[2..]).between_same_net(&other, &other), None);
    }

    #[test]
    fn a_table_gives_its_pairs_their_own_gap_either_way_round() {
        let mut r = rule(1, "DifferentNets", "8.1mil", "All", "All");
        r.set("OBJECTCLEARANCES", "ClearanceObj_Via-ClearanceObj_Poly:192900;ClearanceObj_Via-ClearanceObj_Fill:1e300;ClearanceObj_Track-ClearanceObj_Hole:0;nonsense");
        let rules = [r];
        let all = Clearances::of(&rules);
        let [via, poly, track, fill] = [ObjectKind::Via, ObjectKind::Polygon, ObjectKind::Track, ObjectKind::Fill].map(|k| Obj(k, "N", None));
        // 19.29 mil and 8.1 mil; a value too large for an integer is left out rather than clamped.
        assert_eq!([(&via, &poly), (&poly, &via), (&via, &track), (&via, &fill)].map(|(a, b)| all.between(a, b).map(|r| r.1)), [Some(489_966), Some(489_966), Some(205_740), Some(205_740)]);
        assert_eq!((all.uniform(), all.reach()), (None, 489_966));
    }

    #[test]
    fn a_scope_nobody_can_answer_counts_only_when_it_asks_for_more() {
        let rules = [rule(1, "DifferentNets", "20mil", "InRoom('A') and IsTrack", "InPoly"), rule(2, "DifferentNets", "1mil", "InRoom('A')", "All"), rule(3, "DifferentNets", "6mil", "All", "All")];
        let all = Clearances::of(&rules);
        let [via, poly, track] = [ObjectKind::Via, ObjectKind::Polygon, ObjectKind::Track].map(|k| Obj(k, "N", None));
        assert_eq!(all.at_least(&poly, &track, false), Some(508_000));
        assert_eq!(all.at_least(&poly, &via, false), Some(152_400), "it is not a track, whatever room it is in");
        assert_eq!(all.at_least(&track, &via, false), Some(152_400));
        assert_eq!(all.facing(&via).reach(), 152_400);
    }
}
