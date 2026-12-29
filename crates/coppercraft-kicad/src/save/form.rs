//! Design rules in a form in which two can be compared, however each is written: a rule for one
//! thing or another is a rule for each.

use crate::dru::condition_name;
use coppercraft_model::pcb::{Rule, RuleKind};
use coppercraft_model::rules::query::{CmpOp, Literal};
use coppercraft_model::rules::{Expr, Func, Query, parse_length};
use std::collections::BTreeMap;

/// One test of a scope.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum What {
    Class(String),
    ClassLike(String),
    Net(String),
    NetLike(String),
    /// A copper layer, by its place from the top.
    Layer(usize),
    Via,
    Pad,
    Track,
    Zone,
    /// What KiCad has no word for.
    Other(String),
}

/// A test, and whether it has to fit.
pub(super) type Atom = (What, bool);

/// The names a board's rules use.
#[derive(Debug, Clone, Default)]
pub(super) struct Names {
    /// The copper layers, top to bottom: KiCad's name and ours.
    pub copper: Vec<(String, String)>,
    /// The net classes that have another name now, with it.
    pub renamed: Vec<(String, String)>,
}

/// The most ways a scope is told in.
const MOST: usize = 64;

impl Names {
    /// The class `c` as it is called now.
    pub fn class(&self, c: &str) -> String {
        self.renamed.iter().find(|(old, _)| old.eq_ignore_ascii_case(c)).map_or(c, |(_, new)| new).to_string()
    }

    fn layer(&self, l: &str) -> What {
        let last = self.copper.len().saturating_sub(1);
        let place = |i: usize| match i {
            0 => "Top Layer".into(),
            i if i == last => "Bottom Layer".into(),
            i => format!("Mid-Layer {i}"),
        };
        (0..self.copper.len()).find(|i| place(*i).eq_ignore_ascii_case(l)).or_else(|| self.copper.iter().position(|(k, u)| k.eq_ignore_ascii_case(l) || u.eq_ignore_ascii_case(l))).map_or_else(|| What::Other(format!("OnLayer('{l}')")), What::Layer)
    }

    /// The ways in which `e` fits, each as the tests that then all hold. None when they are too many.
    fn ways(&self, e: &Expr, is: bool) -> Option<Vec<Vec<Atom>>> {
        let one = |w: What| Some(vec![vec![(w, is)]]);
        let of = |a: &[String]| a.first().map(|a| a.trim().to_string()).unwrap_or_default();
        let any = |a: Vec<Vec<Atom>>, b: Vec<Vec<Atom>>| Some([a, b].concat()).filter(|v| v.len() <= MOST);
        let all = |a: Vec<Vec<Atom>>, b: Vec<Vec<Atom>>| (a.len() * b.len() <= MOST).then(|| a.iter().flat_map(|a| b.iter().map(move |b| [&a[..], b].concat())).collect());
        match e {
            Expr::Const(true) | Expr::Call(Func::All, _) if is => Some(vec![vec![]]),
            Expr::Const(false) if !is => Some(vec![vec![]]),
            Expr::Not(a) => self.ways(a, !is),
            Expr::Or(a, b) if matches!((&**a, &**b), (Expr::Call(Func::IsTrack, _), Expr::Call(Func::IsArc, _)) | (Expr::Call(Func::IsArc, _), Expr::Call(Func::IsTrack, _))) => one(What::Track),
            Expr::And(a, b) if is => all(self.ways(a, is)?, self.ways(b, is)?),
            Expr::Or(a, b) if !is => all(self.ways(a, is)?, self.ways(b, is)?),
            Expr::And(a, b) | Expr::Or(a, b) => any(self.ways(a, is)?, self.ways(b, is)?),
            Expr::Call(Func::InNetClass, a) => one(What::Class(self.class(&of(a)))),
            Expr::Call(Func::InNet, a) => one(What::Net(of(a))),
            Expr::Call(Func::OnLayer, a) => one(self.layer(&of(a))),
            Expr::Call(Func::OnTopLayer, _) => one(What::Layer(0)),
            Expr::Call(Func::OnBottomLayer, _) => one(What::Layer(self.copper.len().saturating_sub(1))),
            Expr::Call(Func::IsVia, _) => one(What::Via),
            Expr::Call(Func::IsPad, _) => one(What::Pad),
            Expr::Call(Func::IsPolygon, _) => one(What::Zone),
            Expr::Cmp(p, op, Literal::Str(s)) => match (p.to_ascii_lowercase().as_str(), op) {
                ("net", CmpOp::Eq | CmpOp::Ne) => Some(vec![vec![(What::Net(s.clone()), is == (*op == CmpOp::Eq))]]),
                ("netclass", CmpOp::Eq | CmpOp::Ne) => Some(vec![vec![(What::Class(self.class(s)), is == (*op == CmpOp::Eq))]]),
                ("net", CmpOp::Like) => one(What::NetLike(s.clone())),
                ("netclass", CmpOp::Like) => one(What::ClassLike(s.clone())),
                _ => one(What::Other(format!("{e:?}"))),
            },
            _ => one(What::Other(format!("{e:?}"))),
        }
    }

    fn scope(&self, q: &Query, text: &str) -> Vec<Vec<Atom>> {
        let ways = self.ways(&q.expr, true).unwrap_or_else(|| vec![vec![(What::Other(text.into()), true)]]);
        if q.is_all() || ways.iter().any(Vec::is_empty) { vec![vec![]] } else { ways }
    }
}

/// A value of a rule. No value, no length and FALSE are one, and are not listed. What FALSE turns off is.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Held {
    Length(i64),
    Text(String),
}

impl Held {
    /// Lengths in mil have four decimals, so those of one size can be this far apart.
    pub fn is(&self, o: &Held) -> bool {
        match (self, o) {
            (Held::Length(a), Held::Length(b)) => a.abs_diff(*b) <= 2,
            (a, b) => a == b,
        }
    }
}

pub(super) type Values = BTreeMap<String, Held>;

/// The names of the values that are not the same in both.
pub(super) fn unlike<'a>(a: &'a Values, b: &'a Values) -> Vec<&'a str> {
    let mut out: Vec<&str> = a.keys().chain(b.keys()).filter(|k| !match (a.get(*k), b.get(*k)) {
        (Some(x), Some(y)) => x.is(y),
        _ => false,
    }).map(String::as_str).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// What a rule of the board says besides its scopes.
pub(super) fn values(r: &Rule) -> Values {
    const SKIP: [&str; 14] = ["SELECTION", "LAYER", "LOCKED", "POLYGONOUTLINE", "USERROUTED", "UNIONINDEX", "RULEKIND", "SCOPE1EXPRESSION", "SCOPE2EXPRESSION", "NAME", "PRIORITY", "UNIQUEID", "DEFINEDBYLOGICALDOCUMENT", "ABSOLUTEVALUES"];
    let mut out = Values::new();
    for (k, _) in r.props() {
        let k = k.to_ascii_uppercase();
        let k = k.strip_prefix("%UTF8%").unwrap_or(&k);
        let v = r.get(k).unwrap_or("").trim();
        let usual = matches!((k, v), ("ENABLED" | "DRCCHECK", "TRUE") | ("NETSCOPE", "DifferentNets") | ("LAYERKIND", "SameLayer"));
        if SKIP.contains(&k) || usual || v.is_empty() || v == "FALSE" && !matches!(k, "ENABLED" | "DRCCHECK") {
            continue;
        }
        let held = match parse_length(v).filter(|_| v.ends_with(|c: char| c.is_ascii_alphabetic())) {
            Some(0) => continue,
            Some(l) => Held::Length(l),
            None => Held::Text(v.into()),
        };
        out.insert(k.into(), held);
    }
    if out.get("GENERICCLEARANCE") == out.get("GAP") {
        out.remove("GENERICCLEARANCE");
    }
    // One width for every layer.
    for end in ["_MINWIDTH", "_PREFWIDTH", "_MAXWIDTH"] {
        let all: Vec<(String, Held)> = out.iter().filter(|(k, _)| k.ends_with(end)).map(|(k, v)| (k.clone(), v.clone())).collect();
        if let Some((_, first)) = all.first().filter(|(_, f)| all.iter().all(|(_, v)| v.is(f))) {
            out.retain(|k, _| !k.ends_with(end));
            out.insert(end.trim_start_matches('_').into(), first.clone());
        }
    }
    out
}

/// A rule for one pair of scopes, told by the tests that all have to fit.
#[derive(Debug, Clone)]
pub(super) struct Entry {
    /// Its place in the list it was made of.
    pub rule: usize,
    pub kind: RuleKind,
    pub name: String,
    pub scopes: [Vec<Atom>; 2],
    /// The same in one order and in small letters.
    plain: [Vec<Atom>; 2],
    pub values: Values,
}

impl Entry {
    pub fn on(&self) -> bool {
        !self.values.contains_key("ENABLED")
    }

    pub fn same_scopes(&self, o: &Entry) -> bool {
        self.plain == o.plain
    }

    pub fn same(&self, o: &Entry) -> bool {
        self.same_scopes(o) && self.name.eq_ignore_ascii_case(&o.name) && unlike(&self.values, &o.values).is_empty()
    }

    /// Whether this one decides wherever `below` could.
    pub fn covers(&self, below: &Entry) -> bool {
        let fits = |a: usize, b: usize| self.plain[a].iter().all(|t| below.plain[b].contains(t));
        self.on() && (fits(0, 0) && fits(1, 1) || self.kind.is_binary() && fits(0, 1) && fits(1, 0))
    }

    /// The net class that the rule is of, and `Default` for one of the whole board.
    pub fn class(&self) -> Option<&str> {
        match &self.scopes[0][..] {
            [] if self.scopes[1].is_empty() => Some("Default"),
            [(What::Class(c), true), ..] => Some(c),
            _ => None,
        }
    }

    /// Whether it is of the rules that a pad gives itself.
    pub fn of_pads(&self) -> bool {
        self.scopes.iter().flatten().any(|(w, _)| matches!(w, What::Other(o) if o.contains("InPadClass")))
    }
}

fn plain(scope: &[Atom]) -> Vec<Atom> {
    let low = |s: &String| s.to_lowercase();
    // A condition has `?` for a quote, so a name with one is the pattern it is read back as.
    let quoted = |s: &String| s.contains(['\'', '"']);
    let mut out: Vec<Atom> = scope.iter().map(|(w, is)| (match w {
        What::Class(s) if quoted(s) => What::ClassLike(condition_name(&low(s))),
        What::Net(s) if quoted(s) => What::NetLike(condition_name(&low(s))),
        What::Class(s) => What::Class(low(s)),
        What::ClassLike(s) => What::ClassLike(low(s)),
        What::Net(s) => What::Net(low(s)),
        What::NetLike(s) => What::NetLike(low(s)),
        w => w.clone(),
    }, *is)).collect();
    out.sort();
    out.dedup();
    out
}

/// The rules in the order in which they decide, each kind in its own.
pub(super) fn entries<'a>(rules: impl Iterator<Item = &'a Rule>, names: &Names) -> Vec<Entry> {
    let mut all: Vec<(usize, &Rule)> = rules.enumerate().collect();
    all.sort_by_key(|(_, r)| (r.kind().to_string(), r.priority()));
    let mut out = vec![];
    for (rule, r) in all {
        let (kind, values) = (r.kind(), values(r));
        let (a, b) = r.queries();
        let second = if kind.is_binary() { names.scope(b, r.scope2()) } else { vec![vec![]] };
        let mut name = r.name().to_string();
        if let Some((old, new)) = names.renamed.iter().find(|(old, _)| name.strip_suffix(old.as_str()).is_some_and(|n| n.ends_with('_'))) {
            name = format!("{}{new}", &name[..name.len() - old.len()]);
        }
        let first = names.scope(a, r.scope1());
        let ways = first.iter().flat_map(|a| second.iter().map(move |b| [a.clone(), b.clone()]));
        let mut all: Vec<Entry> = ways.map(|s| Entry { rule, kind: kind.clone(), name: name.clone(), plain: [plain(&s[0]), plain(&s[1])], scopes: s, values: values.clone() }).collect();
        // The ways in which one rule fits have no order.
        all.sort_by(|a, b| a.plain.cmp(&b.plain));
        out.extend(all);
    }
    out
}

/// Whether nothing is ever left for entry `i`.
pub(super) fn dead(all: &[Entry], i: usize) -> bool {
    all[..i].iter().rev().take_while(|e| e.kind == all[i].kind).any(|e| e.covers(&all[i]))
}

/// What it costs that a rule here is not in the file, and that the file has another one.
const MISSING: usize = 4;

/// Which of `file` each of `here` is, both of one kind, and how far they are from being the same.
/// Rules in another order are not.
pub(super) fn align(here: &[Entry], file: &[Entry]) -> (Vec<Option<usize>>, usize) {
    let (n, m) = (here.len(), file.len());
    let mut out = vec![None; n];
    let start = here.iter().zip(file).take_while(|(a, b)| a.same(b)).count();
    let end = here[start..].iter().rev().zip(file[start..].iter().rev()).take_while(|(a, b)| a.same(b)).count();
    (0..start).for_each(|i| out[i] = Some(i));
    (0..end).for_each(|i| out[n - 1 - i] = Some(m - 1 - i));
    let (a, b) = (start..n - end, start..m - end);
    if a.is_empty() && b.is_empty() {
        return (out, 0);
    }
    // A rule that never decides is no loss, and one more of them no harm.
    let lost: Vec<usize> = a.clone().map(|i| if dead(here, i) { 1 } else { MISSING }).collect();
    let more: Vec<usize> = b.clone().map(|j| if dead(file, j) { 0 } else { MISSING }).collect();
    let pair = |x: &Entry, y: &Entry| {
        let named = usize::from(!x.name.eq_ignore_ascii_case(&y.name));
        let scoped = if x.same_scopes(y) { 0 } else { 3 };
        (scoped == 0 || named == 0).then(|| named + scoped + unlike(&x.values, &y.values).len().min(3))
    };
    let (p, q) = (a.len(), b.len());
    // Too many to try them all, which no board has.
    if p.saturating_mul(q) > 25_000_000 {
        return (out, lost.iter().sum::<usize>() + more.iter().sum::<usize>());
    }
    let mut cost = vec![0_usize; (p + 1) * (q + 1)];
    let at = |i: usize, j: usize| i * (q + 1) + j;
    for i in (0..=p).rev() {
        for j in (0..=q).rev() {
            cost[at(i, j)] = match (i < p, j < q) {
                (false, false) => 0,
                (true, false) => lost[i] + cost[at(i + 1, j)],
                (false, true) => more[j] + cost[at(i, j + 1)],
                (true, true) => {
                    let apart = (lost[i] + cost[at(i + 1, j)]).min(more[j] + cost[at(i, j + 1)]);
                    pair(&here[start + i], &file[start + j]).map_or(apart, |c| apart.min(c + cost[at(i + 1, j + 1)]))
                }
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < p && j < q {
        let now = cost[at(i, j)];
        if pair(&here[start + i], &file[start + j]).is_some_and(|c| c + cost[at(i + 1, j + 1)] == now) {
            out[start + i] = Some(start + j);
            (i, j) = (i + 1, j + 1);
        } else if lost[i] + cost[at(i + 1, j)] == now {
            i += 1;
        } else {
            j += 1;
        }
    }
    (out, cost[0])
}

/// The kinds of rule in either list, and the entries of each there.
pub(super) fn kinds<'a>(a: &'a [Entry], b: &'a [Entry]) -> Vec<(RuleKind, &'a [Entry], &'a [Entry])> {
    let mut out: Vec<RuleKind> = vec![];
    for e in a.iter().chain(b) {
        if !out.contains(&e.kind) {
            out.push(e.kind.clone());
        }
    }
    out.into_iter().map(|k| { let (x, y) = (of(a, &k), of(b, &k)); (k, x, y) }).collect()
}

/// The entries of one kind, which are together.
pub(super) fn of<'a>(all: &'a [Entry], kind: &RuleKind) -> &'a [Entry] {
    let from = all.iter().position(|e| e.kind == *kind).unwrap_or(all.len());
    let len = all[from..].iter().take_while(|e| e.kind == *kind).count();
    &all[from..from + len]
}

/// How far the rules `here` are from those in the file.
pub(super) fn distance(here: &[Entry], file: &[Entry]) -> usize {
    kinds(here, file).into_iter().map(|(_, a, b)| align(a, b).1).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(name: &str, scope: &str, gap: &str) -> Rule {
        let mut r = Rule::new(RuleKind::Clearance, name, 1);
        r.set_scope1(scope);
        r.set_gap(gap);
        r
    }

    fn told(rules: &mut [Rule]) -> Vec<Entry> {
        rules.iter_mut().zip(1..).for_each(|(r, i)| r.set_priority(i));
        let names = Names { copper: ["F.Cu", "In1.Cu", "B.Cu"].map(|l| (l.to_string(), l.to_string())).to_vec(), renamed: vec![("Old".into(), "New".into())] };
        entries(rules.iter(), &names)
    }

    #[test]
    fn one_rule_can_be_told_in_many_ways() {
        let a = told(&mut [rule("r", "InNet('a') or (IsVia and InNetClass('Old'))", "10mil"), rule("Clearance_Old", "not (IsPad or OnTopLayer)", "0mm")]);
        let b = told(&mut [rule("r", "InNetClass('NEW') and IsVia", "0.254mm"), rule("R", "Net = 'A'", "0.254mm"), rule("Clearance_New", "not OnLayer('F.Cu') and not IsPad", "")]);
        assert_eq!(a.iter().map(|e| e.rule).collect::<Vec<_>>(), [0, 0, 1]);
        assert!(a.iter().zip(&b).all(|(a, b)| a.same(b)), "{a:#?}\n{b:#?}");
        assert_eq!(distance(&a, &b), 0);
        assert!(!a[0].same(&told(&mut [rule("r", "InNet('a')", "0.25mm")])[0]));
    }

    #[test]
    fn a_rule_that_never_decides_is_no_harm() {
        let all = told(&mut [rule("a", "InNet('a')", "1mm"), rule("b", "InNet('a') and IsVia", "2mm"), rule("c", "All", "1mm"), rule("d", "IsPad", "1mm")]);
        assert_eq!((0..4).map(|i| dead(&all, i)).collect::<Vec<_>>(), [false, true, false, true]);
        let few = told(&mut [rule("a", "InNet('a')", "1mm"), rule("c", "All", "1mm")]);
        assert_eq!(align(&few, &all), (vec![Some(0), Some(2)], 0));
        assert_eq!(align(&all, &few), (vec![Some(0), None, Some(1), None], 2));
        let swapped = told(&mut [rule("c", "All", "1mm"), rule("a", "InNet('a')", "1mm")]);
        assert!(distance(&few, &swapped) > 0);
    }
}
