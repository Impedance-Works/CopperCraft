//! Net classes and design rules, from the project's settings, the board's setup and the custom
//! rules file.

use super::board::Cx;
use super::nets::unescaped;
use super::notes::Notes;
use super::own::Made as Own;
use super::pattern::Pattern;
use super::stack::setup;
use crate::import::child_text;
use crate::sexpr::{Doc, Node};
use coppercraft_model::copper::name;
use coppercraft_model::pcb::{Layer, Net, NetClass, PadClass, Rule, RuleKind};
use coppercraft_model::rules::{Expr, Func, RuleSet};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};

/// A net class: its values are millimetres, and none where the class leaves them to the default.
struct Class {
    name: String,
    order: f64,
    values: Value,
    nets: Vec<String>,
}

impl Class {
    fn get(&self, key: &str) -> Option<f64> {
        self.values.get(key).and_then(Value::as_f64)
    }
}

fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn mm_text(v: f64) -> String {
    format!("{v}mm")
}

fn rule(kind: RuleKind, name: &str, scope: (&str, &str), values: &[(&str, Option<f64>)]) -> Option<Rule> {
    if values.iter().all(|(_, v)| v.is_none()) {
        return None;
    }
    let mut r = Rule::new(kind, name, 1);
    r.set_scope1(scope.0);
    if r.kind().is_binary() {
        r.set_scope2(scope.1);
    }
    for (k, v) in values {
        if let Some(v) = v {
            r.set(k, mm_text(*v));
        }
    }
    Some(r)
}

/// The clearance rules of the classes. A net in several has the gap of the first that gives one,
/// two nets keep the larger of their gaps, and here the first rule that fits decides.
fn clearances(classes: &[Class], least: f64) -> Vec<Rule> {
    let gap = |c: &Class| c.get("clearance").map(|v| v.max(least));
    let base = classes.iter().find(|c| c.name == "Default").and_then(gap).unwrap_or(0.2_f64.max(least));
    let is = |c: &Class| format!("InNetClass({})", quoted(&c.name));
    let mut own: Vec<(&Class, String, f64)> = vec![];
    let giving: Vec<(&Class, f64)> = classes.iter().filter(|c| c.name != "Default" && !c.nets.is_empty()).filter_map(|c| Some((c, gap(c)?))).collect();
    for (i, (c, g)) in giving.iter().enumerate().filter(|(_, (_, g))| *g != base) {
        let mut scope = is(c);
        for (before, _) in giving[..i].iter().filter(|(b, of)| of != g && b.nets.iter().any(|n| c.nets.binary_search(n).is_ok())) {
            scope += &format!(" and not {}", is(before));
        }
        own.push((c, scope, *g));
    }
    own.sort_by(|a, b| b.2.total_cmp(&a.2));
    let mut out: Vec<Rule> = own.iter().enumerate().filter_map(|(i, (c, scope, g))| {
        // A gap below the default's holds only between nets that all have such a gap.
        let other = if *g > base { "All".into() } else { own[i..].iter().map(|(_, s, _)| if s.contains(" and ") { format!("({s})") } else { s.clone() }).collect::<Vec<_>>().join(" or ") };
        rule(RuleKind::Clearance, &format!("Clearance_{}", c.name), (scope, &other), &[("GAP", Some(*g)), ("GENERICCLEARANCE", Some(*g))])
    }).collect();
    out.extend(rule(RuleKind::Clearance, "Clearance", ("All", "All"), &[("GAP", Some(base)), ("GENERICCLEARANCE", Some(base))]));
    out
}

/// A custom rule's length (`0.2mm`, `8mil`) in millimetres. KiCad has none without a unit.
fn length(t: &str) -> Option<f64> {
    let split = t.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(t.len());
    let v: f64 = t[..split].trim().parse().ok()?;
    let v = v * match t[split..].trim() {
        "mm" => 1.0,
        "mil" | "mils" | "thou" => 0.0254,
        "in" => 25.4,
        "um" => 0.001,
        "" if v == 0.0 => 1.0,
        _ => return None,
    };
    (v.is_finite() && v.abs() <= 10_000.0).then_some(v)
}

/// The scope of one test of a custom rule's condition, with whether it is of the second object.
fn atom(atom: &str) -> Option<(bool, String)> {
    let (who, rest) = atom.split_once('.')?;
    let second = match who {
        "A" => false,
        "B" => true,
        _ => return None,
    };
    let (what, value, not) = match (rest.split_once("!="), rest.split_once("==")) {
        (Some((w, v)), None) => (w.trim(), v, true),
        (None, Some((w, v))) => (w.trim(), v, false),
        (None, None) => rest.strip_suffix(')').and_then(|r| r.split_once('(')).map(|(w, v)| (w, v, false))?,
        _ => return None,
    };
    let value = value.trim().strip_prefix('\'')?.strip_suffix('\'').filter(|v| !v.contains('\''))?;
    let wild = value.contains(['*', '?']);
    let scope = match (what.to_lowercase().as_str(), value.to_lowercase().as_str()) {
        // Every net is in KiCad's class Default, which is no class here.
        ("netclass" | "hasnetclass", v) if not || Pattern::new(v).fits("default") => return None,
        ("netclass" | "hasnetclass", _) if wild => format!("NetClass Like {}", quoted(value)),
        ("netclass" | "hasnetclass", _) => format!("InNetClass({})", quoted(value)),
        ("netname", _) if wild => format!("Net Like {}", quoted(&unescaped(value))),
        ("netname", _) => format!("InNet({})", quoted(&unescaped(value))),
        ("type", "via") => "IsVia".into(),
        ("type", "pad") => "IsPad".into(),
        ("type", "track") => "(IsTrack or IsArc)".into(),
        ("type", "zone") => "IsPolygon".into(),
        _ => return None,
    };
    Some((second, if not { format!("not {scope}") } else { scope }))
}

/// `text` without the brackets around all of it.
fn bare(text: &str) -> &str {
    let text = text.trim();
    let Some(inner) = text.strip_prefix('(').and_then(|t| t.strip_suffix(')')).filter(|t| !t.trim().is_empty()) else { return text };
    let (mut depth, mut name) = (0, false);
    for c in inner.chars() {
        match c {
            '\'' => name = !name,
            '(' if !name => depth += 1,
            ')' if !name && depth == 0 => return text,
            ')' if !name => depth -= 1,
            _ => {}
        }
    }
    if depth == 0 && !name { bare(inner) } else { text }
}

/// A custom rule's condition as pairs of scopes for its first and second object, any of which
/// may fit, or the part of it that has no scope here.
fn condition(text: &str) -> Result<Vec<[String; 2]>, String> {
    let text = bare(text);
    text.split("||").map(|all| {
        let mut scopes: [Vec<String>; 2] = Default::default();
        for a in all.split("&&").map(str::trim).filter(|a| !a.is_empty() || !text.trim().is_empty()) {
            let (second, scope) = atom(a).ok_or_else(|| format!("`{a}` has no scope here"))?;
            scopes[usize::from(second)].push(scope);
        }
        Ok(scopes.map(|s| if s.is_empty() { "All".into() } else { s.join(" and ") }))
    }).collect()
}

/// The scopes of what is on each of the `copper` layers a custom rule names, by KiCad's name or
/// the user's. A scope knows a layer by its place (`Mid-Layer 1`).
fn on_layer(l: &str, copper: &[(String, String)]) -> Option<Vec<String>> {
    let last = copper.len().checked_sub(1)?;
    let layers: Vec<Layer> = (0..copper.len()).map(|i| Layer::Copper(i as u8)).collect();
    let on: Vec<String> = copper.iter().enumerate().filter(|(i, (kicads, users))| match l {
        "outer" => *i == 0 || *i == last,
        "inner" => *i > 0 && *i < last,
        _ => kicads == l || users == l,
    }).filter_map(|(i, _)| Some(format!("OnLayer({})", quoted(&name(&layers, layers[i], false)?)))).collect();
    (!on.is_empty()).then_some(on)
}

/// How a rule made of a custom one stands to the rules below it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Stands {
    /// It goes before them.
    Alone,
    /// What it does not limit is as they say.
    Filled,
    /// It is for what goes through every layer, of which it names some: the larger gap decides.
    Through,
}

/// Both scopes at once.
fn both(a: &str, b: &str) -> String {
    let closed = |s: &str| s.starts_with('(') && s.find(')') == Some(s.len() - 1);
    let part = |s: &str| if s.contains(" or ") && !closed(s) { format!("({s})") } else { s.to_string() };
    match (a, b) {
        ("All", s) | (s, "All") => s.into(),
        _ if a == b => a.into(),
        _ => format!("{} and {}", part(a), part(b)),
    }
}

/// The least, preferred and largest value of the sizes a rule of `kind` limits.
fn sizes(kind: &RuleKind) -> &'static [[&'static str; 3]] {
    match kind {
        RuleKind::Width => &[["MINLIMIT", "PREFEREDWIDTH", "MAXLIMIT"]],
        RuleKind::RoutingVias => &[["MINWIDTH", "WIDTH", "MAXWIDTH"], ["MINHOLEWIDTH", "HOLEWIDTH", "MAXHOLEWIDTH"]],
        RuleKind::HoleSize => &[["MINLIMIT", "", "MAXLIMIT"]],
        _ => &[],
    }
}

/// The values of a rule's `sizes`, in nanometres.
type Sizes = [Option<i64>; 6];

/// `own` with what it leaves out from `below`, and its preferred size within its limits.
fn filled(own: &Sizes, below: &Sizes) -> Sizes {
    let mut out: Sizes = std::array::from_fn(|i| own[i].or(below[i]));
    for s in out.chunks_exact_mut(3) {
        if s[1].is_some() && s[1] < s[0] {
            s[1] = s[0];
        } else if s[2].is_some() && s[1] > s[2] {
            s[1] = s[2];
        }
    }
    out
}

/// The most rules the custom ones can become.
const MOST: usize = 4000;

/// A rule on its way to the board, and what those above it need to know of it.
struct Made {
    rule: Rule,
    /// The custom rule it is of, by its place.
    of: Option<usize>,
    /// The same for all made at once of one rule, and 0 for the board's own.
    group: usize,
    sizes: Sizes,
    /// It holds for no net but these.
    nets: Vec<String>,
    /// The board's own rules it stands before, by their place.
    roots: Vec<usize>,
    /// The sizes of each rule that decides where this one does not.
    before: Vec<Sizes>,
}

impl Made {
    fn new(rule: Rule, of: Option<usize>, group: usize) -> Made {
        fn nets(e: &Expr, out: &mut Vec<String>) {
            match e {
                Expr::And(a, b) => [a, b].into_iter().for_each(|e| nets(e, out)),
                Expr::Call(Func::InNet, net) => out.extend(net.first().map(|n| n.trim().to_ascii_lowercase())),
                _ => {}
            }
        }
        let mut sizes = Sizes::default();
        for (to, key) in sizes.iter_mut().zip(self::sizes(&rule.kind()).as_flattened()).filter(|(_, k)| !k.is_empty()) {
            *to = rule.length(key).map(|l| l.0);
        }
        let mut made = Made { of, group, sizes, nets: vec![], roots: vec![], before: vec![], rule };
        nets(&made.rule.queries().0.expr, &mut made.nets);
        made
    }

    /// Whether nothing can fit both.
    fn apart(&self, o: &Made) -> bool {
        self.nets.iter().any(|a| o.nets.iter().any(|b| a != b))
    }

    /// `rule` also within `scope`, with these sizes.
    fn sized(&self, scope: &str, sizes: &Sizes, roots: Vec<usize>, before: Vec<Sizes>) -> Made {
        let mut rule = self.rule.clone();
        rule.set_scope1(&both(self.rule.scope1(), scope));
        for (i, key) in self::sizes(&rule.kind()).as_flattened().iter().enumerate() {
            if let Some(v) = sizes[i].filter(|_| sizes[i] != self.sizes[i]) {
                rule.set(key, mm_text(v as f64 / 1e6));
            }
        }
        Made { roots, before, ..Made::new(rule, self.of, self.group) }
    }

    /// This rule with the sizes it leaves out from those `below` it, once for each that says them
    /// differently. None when that is more than `room`.
    fn copies(&self, below: &[&Made], room: usize) -> Option<Vec<Made>> {
        let below: Vec<&Made> = below.iter().copied().filter(|o| !self.apart(o)).collect();
        let Some(last) = below.last().filter(|o| o.rule.scope1() == "All") else { return Some(vec![self.sized("All", &self.sizes, vec![], vec![])]) };
        // From the last on: the rule below, the sizes with it, and the sizes of all it may stand for.
        let mut out: Vec<(&Made, Sizes, Vec<Sizes>)> = vec![];
        for group in below.chunk_by(|a, b| a.group == b.group).rev() {
            // Above this rule another can be no different from what is below it: its copies are not needed.
            let same = |o: &&Made| {
                let sizes = filled(&self.sizes, &o.sizes);
                !o.before.is_empty() && o.before.iter().all(|s| filled(&self.sizes, s) == sizes)
            };
            if group[0].group > 0 && !out.is_empty() && group.iter().all(same) {
                for o in group {
                    for (_, _, before) in out.iter_mut().filter(|(c, _, before)| !before.contains(&o.sizes) && c.roots.iter().any(|r| o.roots.contains(r))) {
                        before.push(o.sizes);
                    }
                }
            } else {
                out.extend(group.iter().rev().map(|o| (*o, filled(&self.sizes, &o.sizes), vec![o.sizes])));
            }
            if out.len() > room {
                return None;
            }
        }
        let sizes = filled(&self.sizes, &last.sizes);
        if out.iter().all(|c| c.1 == sizes) {
            let roots: BTreeSet<usize> = out.iter().flat_map(|c| c.0.roots.iter().copied()).collect();
            let before: BTreeSet<Sizes> = out.into_iter().flat_map(|c| c.2).collect();
            return Some(vec![self.sized("All", &sizes, roots.into_iter().collect(), before.into_iter().collect())]);
        }
        Some(out.into_iter().rev().map(|(o, sizes, before)| self.sized(o.rule.scope1(), &sizes, o.roots.clone(), before)).collect())
    }
}

/// Puts one rule of a custom one before those it stands above. False when they become more than `most`.
fn put(r: Made, stands: Stands, told: &mut Vec<Made>, most: usize) -> bool {
    // Nothing gets past a rule for all.
    let (kind, mut open) = (r.rule.kind(), true);
    let reached: Vec<bool> = told.iter().map(|o| {
        let here = open && o.rule.kind() == kind;
        open &= !(here && o.rule.queries().0.is_all() && (!kind.is_binary() || o.rule.queries().1.is_all()));
        here
    }).collect();
    let gap = |r: &Made| r.rule.length("GAP").map_or(0, |l| l.0);
    let below: Vec<&Made> = told.iter().zip(&reached).filter(|(_, here)| **here).map(|(o, _)| o).collect();
    match stands {
        Stands::Filled => {
            let Some(new) = r.copies(&below, most.saturating_sub(told.len())) else { return false };
            told.splice(0..0, new);
        }
        Stands::Through if below.iter().any(|o| gap(o) >= gap(&r)) => {
            let own = gap(&r);
            if told.len() + 2 * below.iter().filter(|o| gap(o) < own).count() > most {
                return false;
            }
            *told = std::mem::take(told).into_iter().zip(reached).flat_map(|(o, here)| {
                let mut out = vec![];
                if here && gap(&o) < own {
                    let two = kind.is_binary();
                    let (a, b) = (o.rule.scope1(), o.rule.scope2());
                    let mut pairs = vec![(a, b)];
                    if two && a != b && r.rule.scope1() != r.rule.scope2() {
                        pairs.push((b, a));
                    }
                    for (a, b) in pairs {
                        let mut rule = r.rule.clone();
                        rule.set_scope1(&both(rule.scope1(), a));
                        if two {
                            rule.set_scope2(&both(rule.scope2(), b));
                        }
                        out.push(Made::new(rule, r.of, r.group));
                    }
                }
                out.push(o);
                out
            }).collect();
        }
        _ => told.insert(0, r),
    }
    told.len() <= most
}

/// The rules of the board: the custom ones in front, each settled with those it stands above and with
/// the place of the custom rule it is of. Then the names of the custom ones left out because all would be too many.
fn settled(custom: Vec<Vec<(Rule, Stands)>>, rules: Vec<Rule>) -> (Vec<(Rule, Option<usize>)>, Vec<String>) {
    let mut told: Vec<Made> = rules.into_iter().enumerate().map(|(i, r)| Made { roots: vec![i], ..Made::new(r, None, 0) }).collect();
    let (most, mut group, mut left) = (told.len() + MOST, 0, vec![]);
    for (of, made) in custom.into_iter().enumerate().rev() {
        let called = made.first().map_or(String::new(), |(r, _)| r.name().to_string());
        let fits = made.into_iter().rev().all(|(r, stands)| {
            group += 1;
            put(Made::new(r, Some(of), group), stands, &mut told, most)
        });
        // One read in part would not be the check its author asked for.
        if !fits {
            told.retain(|o| o.of != Some(of));
            left.push(called);
        }
    }
    (told.into_iter().map(|o| (o.rule, o.of)).collect(), left)
}

/// The rules one custom rule makes, or why it makes none: one read in part would not be the
/// check its author asked for.
fn custom(n: &Node, copper: &[(String, String)]) -> Result<Vec<(Rule, Stands)>, String> {
    let called = n.arg(0).unwrap_or("");
    let pairs = condition(child_text(n, "condition").unwrap_or(""))?;
    let everything = pairs.iter().any(|p| p.iter().all(|s| s == "All"));
    let layer = child_text(n, "layer").map(|l| on_layer(l, copper).ok_or_else(|| format!("the layers `{l}` have no scope here"))).transpose()?.filter(|on| on.len() < copper.len());
    if matches!(child_text(n, "severity"), Some("ignore" | "exclusion")) {
        return Err("it turns a check off".into());
    }
    let mut out = vec![];
    for c in n.find_all("constraint") {
        let of = c.arg(0).unwrap_or("");
        // Our own export says a clearance for holes too: copper is kept from them by the same rule here.
        let same = |o: &&Node| o.arg(0) == Some("clearance") && child_text(o, "min") == child_text(c, "min");
        if of == "hole_clearance" && n.find_all("constraint").any(|o| same(&o)) {
            continue;
        }
        // The kinds, each with the key of its least, preferred and largest value.
        let kinds: &[(RuleKind, [&[&str]; 3])] = match of {
            "clearance" => &[(RuleKind::Clearance, [&["GAP", "GENERICCLEARANCE"], &[], &[]])],
            "track_width" => &[(RuleKind::Width, [&["MINLIMIT"], &["PREFEREDWIDTH"], &["MAXLIMIT"]])],
            "via_diameter" => &[(RuleKind::RoutingVias, [&["MINWIDTH"], &["WIDTH"], &["MAXWIDTH"]])],
            "hole_size" => &[(RuleKind::HoleSize, [&["MINLIMIT"], &[], &["MAXLIMIT"]])],
            "annular_width" => &[(RuleKind::MinimumAnnularRing, [&["MINIMUMRING"], &[], &[]])],
            "hole_to_hole" => &[(RuleKind::HoleToHoleClearance, [&["GAP"], &[], &[]])],
            "silk_clearance" => &[(RuleKind::SilkToSilkClearance, [&["SILKTOSILKCLEARANCE"], &[], &[]]), (RuleKind::SilkToSolderMaskClearance, [&["MINSILKSCREENTOMASKGAP"], &[], &[]])],
            "courtyard_clearance" => &[(RuleKind::ComponentClearance, [&["GAP"], &[], &[]])],
            "edge_clearance" => &[(RuleKind::BoardOutlineClearance, [&["GAP"], &[], &[]])],
            _ => return Err(format!("there is no rule for `{of}` here")),
        };
        let mut values: [Option<f64>; 3] = [None; 3];
        for (i, k) in ["min", "opt", "max"].iter().enumerate() {
            let Some(t) = child_text(c, k) else { continue };
            if kinds.iter().any(|(_, keys)| keys[i].is_empty()) {
                return Err(format!("`{of}` has no `{k}` here"));
            }
            values[i] = Some(length(t).ok_or_else(|| format!("its {of} {k} `{t}` is not a length with a unit this can use; correct it under Board Setup > Custom Rules in KiCad"))?);
        }
        if values.iter().all(Option::is_none) {
            return Err(format!("`{of}` has no limit"));
        }
        // Silk and parts are in no net and on no copper, and are not the first or second object here.
        if matches!(of, "silk_clearance" | "courtyard_clearance") && (!everything || layer.is_some()) {
            return Err(format!("`{of}` is for the whole board here"));
        }
        if layer.is_some() && !matches!(of, "clearance" | "track_width" | "edge_clearance") {
            return Err(format!("`{of}` is not for one layer here"));
        }
        for [a, b] in &pairs {
            for (kind, keys) in kinds {
                let two = of != "edge_clearance" && kind.is_binary();
                if !two && b != "All" {
                    return Err(format!("`{of}` is of one object here"));
                }
                let limits: Vec<(&str, Option<f64>)> = keys.iter().zip(values).flat_map(|(k, v)| k.iter().map(move |k| (*k, v))).collect();
                let mut add = |on: &str, other: &str, stands| {
                    let second = if two { both(b, other) } else { b.clone() };
                    out.extend(rule(kind.clone(), called, (&both(a, on), &second), &limits).map(|r| (r, stands)));
                };
                let stands = if sizes(kind).is_empty() { Stands::Alone } else { Stands::Filled };
                let Some(on) = layer.as_ref().map(|on| on.join(" or ")) else {
                    add("All", "All", stands);
                    continue;
                };
                // What goes through meets what is on the layer there, and its like on every layer.
                let or = format!("{on} or OnMultiLayer");
                add(&on, &or, stands);
                if two && a != b {
                    add(&or, &on, stands);
                }
                if of != "track_width" {
                    add("OnMultiLayer", "OnMultiLayer", Stands::Through);
                }
            }
        }
    }
    Ok(out)
}

/// The checks a project turns off, by KiCad's name, with the kinds of rule that make them here.
pub(crate) const CHECKS: [(&str, &[RuleKind]); 13] = [
    ("clearance", &[RuleKind::Clearance]),
    ("shorting_items", &[RuleKind::ShortCircuit]),
    ("unconnected_items", &[RuleKind::UnRoutedNet]),
    ("track_width", &[RuleKind::Width]),
    ("annular_width", &[RuleKind::MinimumAnnularRing]),
    ("drill_out_of_range", &[RuleKind::HoleSize]),
    ("hole_to_hole", &[RuleKind::HoleToHoleClearance]),
    ("copper_edge_clearance", &[RuleKind::BoardOutlineClearance]),
    ("courtyards_overlap", &[RuleKind::ComponentClearance]),
    ("solder_mask_bridge", &[RuleKind::MinimumSolderMaskSliver]),
    ("silk_overlap", &[RuleKind::SilkToSilkClearance]),
    ("silk_over_copper", &[RuleKind::SilkToSolderMaskClearance]),
    ("starved_thermal", &[RuleKind::PolygonConnect]),
];

/// Turns off the check of the rules whose finding KiCad ignores. They still guide routing and pours.
fn ignored(rules: &mut Vec<(Rule, Option<usize>)>, severities: &Value) {
    let off = |check: &str| severities[check].as_str() == Some("ignore");
    for (_, kinds) in CHECKS.iter().filter(|(check, _)| off(check)) {
        for kind in *kinds {
            if !rules.iter().any(|(r, _)| r.kind() == *kind) {
                rules.push((Rule::new(kind.clone(), &kind.to_string(), 1), None));
            }
            rules.iter_mut().filter(|(r, _)| r.kind() == *kind).for_each(|(r, _)| r.set("DRCCHECK", "FALSE"));
        }
    }
}

/// The board's rules with its net classes and pad classes.
type Told = (Vec<Rule>, Vec<NetClass>, Vec<PadClass>);

/// What of a board the rules are made with, besides the project's settings and its custom rules.
pub(crate) struct Ground<'a> {
    /// The board file's name.
    pub file: &'a str,
    pub nets: &'a [Net],
    /// The copper layers, top to bottom, by KiCad's names and by ours.
    pub copper: Vec<(String, String)>,
    /// `pad_to_mask_clearance`, `solder_mask_min_width` and `pad_to_paste_clearance` of the board's setup.
    pub setup: [f64; 3],
    /// Whether some vias do not go through the whole board.
    pub blind: bool,
}

/// A custom rule: its place in the file, and the rules it is here.
type Read = (usize, Vec<(Rule, Stands)>);

/// The rules, each with the place of the custom rule in its file that it is of, and the net classes.
pub(crate) type Said = (Vec<(Rule, Option<usize>)>, Vec<NetClass>);

/// The rules and net classes these settings and custom rules are for a board, but for what its pads say.
pub(crate) fn said(on: &Ground, settings: &Value, custom: Option<&str>) -> Result<Said, String> {
    on.rules(settings, custom, Own::default(), &mut Notes::default())
}

impl Ground<'_> {
    /// The project's net classes with the nets of this board in each.
    fn classes(&self, settings: &Value, notes: &mut Notes) -> Vec<Class> {
        let net_settings = &settings["net_settings"];
        let mut out: Vec<Class> = net_settings["classes"].as_array().into_iter().flatten().map(|c| Class {
            name: c["name"].as_str().unwrap_or("Default").into(),
            order: c["priority"].as_f64().unwrap_or(0.0),
            values: c.clone(),
            nets: vec![],
        }).collect();
        out.sort_by(|a, b| a.order.total_cmp(&b.order));
        let mut add = |class: &str, found: Vec<String>, notes: &mut Notes| match out.iter_mut().find(|c| c.name == class) {
            Some(c) => c.nets.extend(found),
            None => notes.note("nets are in a net class that the project does not have", class),
        };
        for p in net_settings["netclass_patterns"].as_array().into_iter().flatten() {
            let (Some(text), Some(class)) = (p["pattern"].as_str(), p["netclass"].as_str()) else { continue };
            let pattern = Pattern::new(&unescaped(text));
            if pattern.unknown() && !self.nets.iter().any(|n| n.name == unescaped(text)) {
                notes.note("a net class is given by a regular expression of a kind that is not read; add its nets under Design > Classes", &format!("{class}: {text}"));
            }
            add(class, self.nets.iter().filter(|n| pattern.fits(&n.name)).map(|n| n.name.clone()).collect(), notes);
        }
        // One class to a net in KiCad 9, a list of them in KiCad 10.
        for (net, of) in net_settings["netclass_assignments"].as_object().into_iter().flatten() {
            let net = unescaped(net);
            for class in of.as_array().map_or(vec![of], |of| of.iter().collect()).into_iter().filter_map(Value::as_str) {
                add(class, self.nets.iter().filter(|n| n.name == net).map(|n| n.name.clone()).collect(), notes);
            }
        }
        for c in &mut out {
            c.nets.sort();
            c.nets.dedup();
        }
        out
    }

    fn rules(&self, settings: &Value, rules: Option<&str>, own: Own, notes: &mut Notes) -> Result<Said, String> {
        let design = &settings["board"]["design_settings"]["rules"];
        let least = |key: &str| design[key].as_f64().filter(|v| *v > 0.0);
        let classes = self.classes(settings, notes);
        let default = classes.iter().find(|c| c.name == "Default");
        let (roots, custom): (Vec<usize>, Vec<_>) = self.custom_rules(rules, notes)?.into_iter().unzip();
        if custom.iter().flatten().any(|(_, stands)| *stands == Stands::Through) && self.blind {
            notes.note("a custom rule for some layers is checked between blind or buried vias as between vias through the whole board", "");
        }
        let mut out = clearances(&classes, least("min_clearance").unwrap_or(0.0));
        // A pair's width is by layer in our rule, called as in `coppercraft_model::copper::rule_layers`.
        let pair_widths: Vec<String> = (0..self.copper.len()).map(|p| match p {
            0 => "TOPLAYER_PREFWIDTH".into(),
            p if p + 1 == self.copper.len() => "BOTTOMLAYER_PREFWIDTH".into(),
            p => format!("MIDLAYER{p}_PREFWIDTH"),
        }).collect();
        for c in classes.iter().filter(|c| c.name != "Default" && !c.nets.is_empty()).chain(default) {
            let all = c.name == "Default";
            let scope = if all { "All".to_string() } else { format!("InNetClass({})", quoted(&c.name)) };
            let name = |k: &str| if all { k.to_string() } else { format!("{k}_{}", c.name) };
            let or = |key: &str| c.get(key).or_else(|| default.and_then(|d| d.get(key)));
            if all || c.get("track_width").is_some() {
                out.extend(rule(RuleKind::Width, &name("Width"), (&scope, ""), &[("MINLIMIT", least("min_track_width")), ("PREFEREDWIDTH", or("track_width"))]));
            }
            if all || c.get("via_diameter").is_some() || c.get("via_drill").is_some() {
                // The least hole is in the HoleSize rule, where a custom rule can allow a smaller one.
                let values = [("MINWIDTH", least("min_via_diameter")), ("WIDTH", or("via_diameter")), ("HOLEWIDTH", or("via_drill").or(least("min_through_hole_diameter")))];
                out.extend(rule(RuleKind::RoutingVias, &name("RoutingVias"), (&scope, ""), &values));
            }
            if c.get("diff_pair_width").is_some() || c.get("diff_pair_gap").is_some() {
                let mut values = vec![("MINLIMIT", least("min_track_width")), ("MOSTFREQGAP", or("diff_pair_gap"))];
                values.extend(pair_widths.iter().map(|k| (k.as_str(), or("diff_pair_width"))));
                out.extend(rule(RuleKind::DiffPairsRouting, &name("DiffPairsRouting"), (&scope, ""), &values));
            }
        }
        let whole = ("All", "All");
        // A least value of 0 is a rule too: without one the check would use a default of ours.
        let given = |key: &str| design[key].as_f64();
        out.extend([
            rule(RuleKind::HoleSize, "HoleSize", whole, &[("MINLIMIT", given("min_through_hole_diameter"))]),
            rule(RuleKind::MinimumAnnularRing, "MinimumAnnularRing", whole, &[("MINIMUMRING", given("min_via_annular_width"))]),
            rule(RuleKind::HoleToHoleClearance, "HoleToHoleClearance", whole, &[("GAP", given("min_hole_to_hole"))]),
            rule(RuleKind::SilkToSilkClearance, "SilkToSilkClearance", whole, &[("SILKTOSILKCLEARANCE", given("min_silk_clearance"))]),
            rule(RuleKind::BoardOutlineClearance, "BoardOutlineClearance", whole, &[("GAP", given("min_copper_edge_clearance"))]),
            rule(RuleKind::SolderMaskExpansion, "SolderMaskExpansion", whole, &[("EXPANSION", Some(self.setup[0]))]),
            rule(RuleKind::MinimumSolderMaskSliver, "MinimumSolderMaskSliver", whole, &[("MINSOLDERMASKWIDTH", Some(self.setup[1]))]),
            // Courtyards may touch. Without a rule Altium's default would keep them 10 mil apart.
            rule(RuleKind::ComponentClearance, "ComponentClearance", whole, &[("GAP", Some(0.0))]),
            rule(RuleKind::PasteMaskExpansion, "PasteMaskExpansion", whole, &[("EXPANSION", Some(self.setup[2]))]),
        ].into_iter().flatten());
        if let Some(hole) = least("min_hole_clearance").filter(|h| classes.iter().any(|c| c.get("clearance").is_some_and(|gap| gap < *h))) {
            notes.note("the clearance from copper to holes is not a rule here: copper is checked, and poured again, at the copper clearance from them", &format!("{hole} mm"));
        }
        if let Some(n) = settings["board"]["design_settings"]["drc_exclusions"].as_array().map(Vec::len).filter(|n| *n > 0) {
            notes.note("findings excluded in KiCad are reported again here; waive those you accept (pcb.drc.waive)", &format!("{n} of them"));
        }
        out.extend(own.joins);
        // KiCad always checks these.
        out.extend(RuleSet::starter().rules.into_iter().filter(|r| matches!(r.kind(), RuleKind::ShortCircuit | RuleKind::UnRoutedNet | RuleKind::ModifiedPolygon | RuleKind::PolygonConnect)));
        let (out, left) = settled(custom, out);
        for name in left {
            notes.fab(&format!("a custom rule of {} is not checked here, because with it the custom rules become more than {MOST} rules; join rules that differ only in their nets under Board Setup > Custom Rules in KiCad", self.rules_file()), &name);
        }
        // Our own export says some rules in the project's settings and in the rules file.
        let mut told = HashSet::new();
        // A pad's own clearance goes before every rule in KiCad, custom ones too.
        let mut out: Vec<(Rule, Option<usize>)> = own.clearances.into_iter().map(|r| (r, None)).chain(out).filter(|(r, _)| told.insert(format!("{:?} {:?} {:?}", r.kind(), r.queries(), r.values()))).collect();
        // KiCad compares courtyards and no 3D bodies, and is content with fewer spokes than it makes.
        let spokes = design["min_resolved_spokes"].as_i64().unwrap_or(2);
        for (r, _) in &mut out {
            match r.kind() {
                RuleKind::ComponentClearance => r.set("CHECKBODIES", "FALSE"),
                RuleKind::PolygonConnect => r.set("MINIMUMENTRIES", spokes.to_string()),
                _ => {}
            }
        }
        ignored(&mut out, &settings["board"]["design_settings"]["rule_severities"]);
        let mut places: HashMap<String, i64> = HashMap::new();
        for (r, _) in &mut out {
            let place = places.entry(r.kind().to_string()).or_default();
            *place += 1;
            r.set_priority(*place);
            if r.kind() == RuleKind::HoleSize {
                r.set("ABSOLUTEVALUES", "TRUE");
            }
        }
        let classes = classes.into_iter().filter(|c| c.name != "Default").map(|c| NetClass { name: c.name, nets: c.nets }).collect();
        out.iter_mut().for_each(|(_, of)| *of = of.map(|i| roots[i]));
        Ok((out, classes))
    }

    fn rules_file(&self) -> String {
        format!("{}.kicad_dru", self.file.trim_end_matches(".kicad_pcb"))
    }

    /// The rules of the `.kicad_dru` file with their places there, the one that decides first in front:
    /// it is last there.
    fn custom_rules(&self, text: Option<&str>, notes: &mut Notes) -> Result<Vec<Read>, String> {
        let Some(text) = text else { return Ok(vec![]) };
        let file = self.rules_file();
        let doc = Doc::parse_many(text).map_err(|e| format!("{file} is damaged: {e}; correct it under Board Setup > Custom Rules in KiCad"))?;
        let roots: Vec<Node> = doc.roots().map(|r| r.to_node()).collect();
        for odd in roots.iter().filter(|r| !matches!(r.head(), Some("version" | "rule"))) {
            notes.fab(&format!("{file} has a word where a rule is expected, which is not read here; the rules beside it are used, so check it under Board Setup > Custom Rules in KiCad"), odd.head().unwrap_or("a bare word"));
        }
        if let Some(v) = roots.iter().find(|r| r.head() == Some("version"))
            && v.arg(0).is_none_or(|s| s.parse::<i64>().is_err())
        {
            return Err(format!("{file} is damaged: its version is not a number; restore it from a backup, or correct it under Board Setup > Custom Rules in KiCad"));
        }
        if !roots.is_empty() && !roots.iter().any(|r| r.head() == Some("version")) {
            notes.fab(&format!("{file} has no (version ...), so KiCad ignores its rules and they are not read here; open and save it in KiCad under Board Setup > Custom Rules"), "");
            return Ok(vec![]);
        }
        let mut out = vec![];
        for (i, r) in roots.iter().filter(|r| r.head() == Some("rule")).enumerate() {
            // The custom rules CopperCraft writes for net-specific keepouts are read with their area.
            if crate::dru::keepout_rule(r, i).is_some() {
                continue;
            }
            match custom(r, &self.copper) {
                Ok(rules) => out.push((i, rules)),
                Err(why) => notes.fab(&format!("a custom rule of {file} is not checked here, because {why}"), r.arg(0).unwrap_or("")),
            }
        }
        out.reverse();
        Ok(out)
    }
}

impl Cx<'_> {
    /// The board's rules, net classes and pad classes.
    pub fn rules(&mut self, root: &Node, settings: &Value, rules: Option<&str>) -> Result<Told, String> {
        let least = settings["board"]["design_settings"]["rules"]["min_clearance"].as_f64().filter(|v| *v > 0.0);
        let mut own = self.own_rules(least.unwrap_or(0.0));
        let pads = std::mem::take(&mut own.classes);
        let blind = root.find_all("via").any(|v| matches!(v.arg(0), Some("blind" | "buried" | "micro")));
        let setup = ["pad_to_mask_clearance", "solder_mask_min_width", "pad_to_paste_clearance"].map(|k| setup(root, k).unwrap_or(0.0));
        let on = Ground { file: self.file, nets: &self.nets.list, copper: self.copper.iter().cloned().zip(self.shown.iter().cloned()).collect(), setup, blind };
        let (rules, classes) = on.rules(settings, rules, own, &mut self.notes)?;
        Ok((rules.into_iter().map(|r| r.0).collect(), classes, pads))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::rules::{ObjectInfo, ObjectKind};

    #[test]
    fn conditions_are_read_whole_or_not_at_all() {
        let one = |t: &str| condition(t).unwrap().concat();
        assert_eq!(one("A.NetClass == 'It' && B.Type == 'Via' && A.NetName != 'X'"), ["InNetClass('It') and not InNet('X')", "IsVia"]);
        assert_eq!(one("A.hasNetclass('H*') && A.NetName == '/U?B*'"), ["NetClass Like 'H*' and Net Like '/U?B*'", "All"]);
        assert_eq!(condition("A.Type == 'Track' || B.Type == 'Pad'").unwrap(), [["(IsTrack or IsArc)", "All"], ["All", "IsPad"]]);
        assert_eq!(one(""), ["All", "All"]);
        assert_eq!(one("(A.NetName == 'A')"), ["InNet('A')", "All"]);
        assert_eq!(one("( (A.NetName == 'Net-(R1)' && B.hasNetclass('H')) )"), ["InNet('Net-(R1)')", "InNetClass('H')"]);
        for no in ["A.Type == '*Text'", "A.NetClass == 'D*'", "A.NetClass == 'Default'", "A.NetClass != 'It'", "A.insideArea('x')", "!A.isPlated()", "(A.Type == 'Via') || (A.Type == 'Pad')", "()", "(A.Type == 'Via'", "A.Type == 'Via' &&", "A.Layer == 'F.Cu'", "A.hasExactNetclass('It')"] {
            assert!(condition(no).is_err(), "{no}");
        }
        assert_eq!((length("8mil"), length("0.2 mm"), length("3deg"), length("0.2")), (Some(0.2032), Some(0.2), None, None));
    }

    #[test]
    fn a_custom_rule_is_read_whole_or_not_at_all() {
        let copper = ["F.Cu", "In1.Cu", "B.Cu"].map(|l| (l.to_string(), l.to_string()));
        let read = |t: &str| custom(&Doc::parse_many(format!("(rule r {t})")).unwrap().roots().next().unwrap().to_node(), &copper);
        let scopes = |t: &str| read(t).unwrap().iter().map(|(r, _)| (r.kind(), r.scope1().to_string(), r.scope2().to_string())).collect::<Vec<_>>();
        let on = |a: &str, b: &str| (RuleKind::Clearance, a.to_string(), b.to_string());
        assert_eq!(scopes("(layer inner) (constraint clearance (min 1mm))"), [on("OnLayer('Mid-Layer 1')", "OnLayer('Mid-Layer 1') or OnMultiLayer"), on("OnMultiLayer", "OnMultiLayer")]);
        assert_eq!(scopes("(layer outer) (constraint track_width (min 1mm)) (condition \"A.Type == 'Track'\")")[0].1, "(IsTrack or IsArc) and (OnLayer('Top Layer') or OnLayer('Bottom Layer'))");
        assert_eq!(scopes("(constraint silk_clearance (min 0.1mm))").len(), 2);
        assert_eq!(scopes("(constraint clearance (min 1mm)) (condition \"A.Type == 'Via' || A.Type == 'Pad'\")").len(), 2);
        for no in [
            "(constraint clearance (min 0.2))", "(constraint clearance (min 0.2mm) (max 1mm))", "(constraint clearance (opt 0.2mm))", "(constraint track_width)", "(constraint track_width (min x))", "(constraint disallow via)",
            "(constraint clearance (min 1mm)) (constraint disallow via)", "(constraint track_width (min 1mm)) (condition \"B.Type == 'Via'\")", "(layer \"F.Cu\") (constraint via_diameter (min 1mm))",
            "(layer \"F.SilkS\") (constraint silk_clearance (min 1mm))", "(constraint silk_clearance (min 1mm)) (condition \"A.Type == 'Via'\")", "(severity ignore) (constraint clearance (min 1mm))",
        ] {
            assert!(read(no).is_err(), "{no}");
        }
    }

    fn class(name: &str, gap: Option<f64>, nets: &[&str]) -> Class {
        Class { name: name.into(), order: 0.0, values: serde_json::json!({ "clearance": gap }), nets: nets.iter().map(|n| n.to_string()).collect() }
    }

    fn told(rules: &[Rule]) -> Vec<(&str, &str, i64)> {
        rules.iter().map(|r| (r.scope1(), r.scope2(), r.length("GAP").unwrap().0)).collect()
    }

    #[test]
    fn the_larger_gap_of_two_nets_decides() {
        let rules = clearances(&[class("Default", Some(0.2), &[]), class("Fine", Some(0.1), &["a"]), class("HV", Some(1.0), &["b"]), class("Finer", Some(0.08), &["c"])], 0.09);
        assert_eq!(told(&rules), [
            ("InNetClass('HV')", "All", 1_000_000),
            ("InNetClass('Fine')", "InNetClass('Fine') or InNetClass('Finer')", 100_000),
            ("InNetClass('Finer')", "InNetClass('Finer')", 90_000),
            ("All", "All", 200_000),
        ]);
    }

    #[test]
    fn a_net_in_two_classes_has_the_gap_of_the_first_that_gives_one() {
        let rules = clearances(&[class("None", None, &["a"]), class("First", Some(0.3), &["a"]), class("HV", Some(1.0), &["a", "b"]), class("Default", Some(0.2), &[])], 0.0);
        assert_eq!(told(&rules), [("InNetClass('HV') and not InNetClass('First')", "All", 1_000_000), ("InNetClass('First')", "All", 300_000), ("All", "All", 200_000)]);
    }

    #[test]
    fn an_ignored_check_is_off_and_its_rule_stays() {
        let mut rules = [rule(RuleKind::RoutingVias, "V", ("All", ""), &[("MINWIDTH", Some(0.4)), ("WIDTH", Some(0.6))]).unwrap(), rule(RuleKind::ComponentClearance, "C", ("All", "All"), &[("GAP", Some(0.0))]).unwrap()].map(|r| (r, None)).to_vec();
        ignored(&mut rules, &serde_json::json!({"via_diameter": "ignore", "drill_out_of_range": "ignore", "courtyards_overlap": "ignore", "silk_over_copper": "ignore", "clearance": "error"}));
        assert!(rules[0].0.get("MINWIDTH").is_some() && rules[0].0.get("WIDTH").is_some());
        let off: Vec<_> = rules.iter().filter(|(r, _)| r.get("DRCCHECK") == Some("FALSE")).map(|(r, _)| r.kind()).collect();
        assert_eq!(off, [RuleKind::ComponentClearance, RuleKind::HoleSize, RuleKind::SilkToSolderMaskClearance]);
    }

    /// As `told`, of the custom rules `text` above the clearances of a class HV (1 mm), Fine (0.1 mm) and the default.
    fn above(text: &str) -> Vec<Rule> {
        let copper = ["F.Cu", "In1.Cu", "B.Cu"].map(|l| (l.to_string(), l.to_string()));
        let read = Doc::parse_many(text).unwrap().roots().map(|r| custom(&r.to_node(), &copper).unwrap()).collect();
        let mut below = clearances(&[class("Default", Some(0.2), &[]), class("Fine", Some(0.1), &["a"]), class("HV", Some(1.0), &["b"])], 0.0);
        below.extend(rule(RuleKind::Width, "W", ("InNetClass('HV')", ""), &[("MINLIMIT", Some(0.15)), ("PREFEREDWIDTH", Some(0.6))]));
        below.extend(rule(RuleKind::Width, "W", ("All", ""), &[("MINLIMIT", Some(0.15)), ("PREFEREDWIDTH", Some(0.2))]));
        settled(read, below).0.into_iter().map(|r| r.0).collect()
    }

    #[test]
    fn a_rule_for_one_layer_takes_no_gap_from_what_goes_through_all() {
        let through = |gap: &str| above(&format!("(rule r (layer inner) (constraint clearance (min {gap})))")).iter().filter(|r| r.name() == "r" && !r.scope1().contains("Mid"))
            .map(|r| (r.scope1().to_string(), r.scope2().to_string())).collect::<Vec<_>>();
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(through("0.05mm"), []);
        let fine = "OnMultiLayer and InNetClass('Fine')";
        assert_eq!(through("0.15mm"), [pair(fine, fine)]);
        assert_eq!(through("0.5mm"), [pair(fine, fine), pair("OnMultiLayer", "OnMultiLayer")]);
        assert_eq!(through("2mm"), [pair("OnMultiLayer", "OnMultiLayer")]);
    }

    #[test]
    fn a_custom_rule_keeps_the_limits_it_does_not_give() {
        let widths = |t: &str| above(&format!("(rule r (constraint track_width {t}))")).iter().filter(|r| r.name() == "r").map(|r| {
            let at = |k: &str| r.length(k).map(|l| l.0);
            (r.scope1().to_string(), at("MINLIMIT"), at("PREFEREDWIDTH"), at("MAXLIMIT"))
        }).collect::<Vec<_>>();
        let hv = || "InNetClass('HV')".to_string();
        assert_eq!(widths("(max 0.5mm)"), [(hv(), Some(150_000), Some(500_000), Some(500_000)), ("All".into(), Some(150_000), Some(200_000), Some(500_000))]);
        assert_eq!(widths("(opt 0.3mm)"), [("All".into(), Some(150_000), Some(300_000), None)]);
        assert_eq!(widths("(min 0.1mm) (opt 0.3mm)"), [("All".into(), Some(100_000), Some(300_000), None)]);
    }

    /// What an object gets is what KiCad gives it, taken from the custom rules one by one: the first
    /// that fits, and for what that leaves out the next.
    #[test]
    fn rules_left_out_change_nothing() {
        struct Thing(&'static str, Vec<String>);
        impl ObjectInfo for Thing {
            fn kind(&self) -> ObjectKind {
                ObjectKind::Track
            }
            fn net(&self) -> Option<&str> {
                Some(self.0)
            }
            fn net_classes(&self) -> &[String] {
                &self.1
            }
        }
        let things = ["a", "b", "ab", "c"].iter().flat_map(|n| [vec![], vec!["P"], vec!["Q"], vec!["P", "Q"]].map(|c| Thing(n, c.iter().map(|c| c.to_string()).collect()))).collect::<Vec<_>>();
        let mut seed = 7_u64;
        let mut any = |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        let size = |r: &Rule| Made::new(r.clone(), None, 0).sizes;
        for round in 0..300 {
            let mut limits = |scope: &str, all: bool| {
                let mut one = |some: bool| (some || any(2) == 0).then(|| [0.1, 0.2, 0.3][any(3) as usize]);
                let values = [("MINLIMIT", one(all)), ("PREFEREDWIDTH", one(true)), ("MAXLIMIT", one(false).map(|v| v + 0.1))];
                let from = usize::from(!all && one(false).is_some());
                rule(RuleKind::Width, "r", (scope, ""), &values[from..]).unwrap_or_else(|| rule(RuleKind::Width, "r", (scope, ""), &values).unwrap())
            };
            let base: Vec<Rule> = [("InNetClass('P')", true), ("InNetClass('Q')", true), ("All", true)].iter().map(|(s, all)| limits(s, *all)).collect();
            let custom: Vec<Rule> = (0..7).map(|i| {
                let scope = ["InNet('a')", "InNet('b')", "Net Like 'a*'", "InNetClass('P')", "All", "not InNet('a')"][(round * 7 + i * i + round / 6) % 6];
                limits(scope, false)
            }).collect();
            let (told, left) = settled(custom.iter().map(|r| vec![(r.clone(), Stands::Filled)]).collect(), base.clone());
            assert!(left.is_empty());
            let told: Vec<Rule> = told.into_iter().map(|r| r.0).collect();
            for t in &things {
                let first = |rules: &[Rule]| size(rules.iter().find(|r| r.queries().0.matches(t)).unwrap());
                let should = custom.iter().rev().filter(|r| r.queries().0.matches(t)).fold(first(&base), |below, r| filled(&size(r), &below));
                assert_eq!(first(&told), should, "round {round}: {} {:?}", t.0, t.1);
            }
        }
    }
}
