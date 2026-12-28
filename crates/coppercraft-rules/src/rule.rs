//! One rule: its ordered `KEY=VALUE` properties are the source of truth, so a rule read from a
//! file is written back exactly. Typed accessors read from and write into those properties.

use std::sync::OnceLock;

use crate::clearance::{Between, Gaps};
use crate::kind::RuleKind;
use crate::query::{ObjectInfo, Query};
use crate::values::RuleValues;

/// A design rule.
#[derive(Debug, Clone)]
pub struct Rule {
    props: Vec<(String, String)>,
    compiled: OnceLock<Compiled>,
}

/// What rule lookups read on every object pair, parsed once and reset by any edit.
#[derive(Debug, Clone)]
struct Compiled {
    queries: (Query, Query),
    kind: RuleKind,
    enabled: bool,
    priority: i64,
    between: Between,
    gaps: Gaps,
}

impl PartialEq for Rule {
    fn eq(&self, other: &Rule) -> bool {
        self.props == other.props
    }
}

/// Keys every rule carries, in the order Altium writes them.
pub const COMMON_KEYS: &[&str] = &[
    "SELECTION",
    "LAYER",
    "LOCKED",
    "POLYGONOUTLINE",
    "USERROUTED",
    "UNIONINDEX",
    "RULEKIND",
    "NETSCOPE",
    "LAYERKIND",
    "SCOPE1EXPRESSION",
    "SCOPE2EXPRESSION",
    "NAME",
    "ENABLED",
    "PRIORITY",
    "COMMENT",
    "UNIQUEID",
    "DEFINEDBYLOGICALDOCUMENT",
];

/// Altium booleans are `TRUE` / `FALSE`.
pub fn parse_bool(s: &str) -> Option<bool> {
    match s.trim().to_ascii_uppercase().as_str() {
        "TRUE" | "T" | "1" => Some(true),
        "FALSE" | "F" | "0" => Some(false),
        _ => None,
    }
}

pub fn fmt_bool(b: bool) -> &'static str {
    if b { "TRUE" } else { "FALSE" }
}

impl Rule {
    /// A new rule with Altium's common keys and scopes `All`.
    pub fn new(kind: RuleKind, name: &str, priority: i64) -> Rule {
        let binary = kind.is_binary();
        let pairs: Vec<(String, String)> = COMMON_KEYS
            .iter()
            .map(|k| {
                let v = match *k {
                    "SELECTION" | "LOCKED" | "POLYGONOUTLINE" | "DEFINEDBYLOGICALDOCUMENT" => "FALSE".to_string(),
                    "USERROUTED" => "TRUE".to_string(),
                    "LAYER" => "UNKNOWN".to_string(),
                    "UNIONINDEX" => "0".to_string(),
                    "RULEKIND" => kind.name().to_string(),
                    "NETSCOPE" => "DifferentNets".to_string(),
                    "LAYERKIND" => "SameLayer".to_string(),
                    "SCOPE1EXPRESSION" => "All".to_string(),
                    "SCOPE2EXPRESSION" => if binary { "All" } else { "" }.to_string(),
                    "NAME" => name.to_string(),
                    "ENABLED" => "TRUE".to_string(),
                    "PRIORITY" => priority.to_string(),
                    "UNIQUEID" => new_unique_id(name, priority),
                    _ => String::new(),
                };
                ((*k).to_string(), v)
            })
            .collect();
        Rule::from_props(&pairs)
    }

    /// From the ordered pairs of a `.RUL` line or a PcbDoc Rules6 record.
    pub fn from_props(pairs: &[(String, String)]) -> Rule {
        Rule { props: pairs.to_vec(), compiled: OnceLock::new() }
    }

    /// The pairs, in order, exactly as read plus any edits.
    pub fn props(&self) -> &[(String, String)] {
        &self.props
    }

    pub fn to_props(&self) -> Vec<(String, String)> {
        self.props.clone()
    }

    /// Value of `key` (case-insensitive). Prefers the `%UTF8%KEY` variant when present.
    pub fn get(&self, key: &str) -> Option<&str> {
        let utf = |k: &str| k.len() == key.len() + 6 && k.as_bytes()[..6].eq_ignore_ascii_case(b"%UTF8%") && k.as_bytes()[6..].eq_ignore_ascii_case(key.as_bytes());
        self.props
            .iter()
            .find(|(k, _)| utf(k))
            .or_else(|| self.props.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)))
            .map(|(_, v)| v.as_str())
    }

    /// Set `key`, in place if it exists (and its `%UTF8%` twin), else appended.
    pub fn set(&mut self, key: &str, value: impl Into<String>) {
        let value = value.into();
        let utf = format!("%UTF8%{key}");
        let mut found = false;
        for (k, v) in &mut self.props {
            if k.eq_ignore_ascii_case(key) || k.eq_ignore_ascii_case(&utf) {
                *v = value.clone();
                found = true;
            }
        }
        if !found {
            self.props.push((key.to_string(), value));
        }
        self.compiled = OnceLock::new();
    }

    /// The prefixes this kind of rule may have before the keys of its values for pads and vias apart.
    pub fn apart(&self) -> &'static [&'static str] {
        match self.kind() {
            RuleKind::PlaneConnect => crate::values::PlaneConnect::APART,
            RuleKind::PolygonConnect => crate::values::PolygonConnect::APART,
            _ => &[],
        }
    }

    /// Whether this is a connect rule with values for pads and vias apart.
    pub fn is_apart(&self) -> bool {
        self.props.iter().any(|(k, _)| self.apart().iter().any(|p| k.starts_with(p)))
    }

    /// This rule without its values for pads and vias apart.
    pub fn plain(&self) -> Rule {
        let mut r = self.clone();
        r.props.retain(|(k, _)| !self.apart().iter().any(|p| k.starts_with(p)));
        r.compiled = OnceLock::new();
        r
    }

    /// Set `key`. One of a Width rule's overall limits is for every layer, so the rule's own
    /// widths for single layers take it too. Returns those it replaces that were neither the old
    /// limit nor the new one, by key. A plane or polygon connect rule's values for pads and
    /// vias apart take a value for all.
    pub fn set_everywhere(&mut self, key: &str, value: &str) -> Vec<(String, String)> {
        let nm = |v: &str| crate::units::parse_length(v);
        let same = [self.get(key).and_then(nm), nm(value)];
        self.set(key, value);
        for own in self.apart().iter().map(|p| format!("{p}{key}")) {
            if self.get(&own).is_some() {
                self.set(&own, value);
            }
        }
        let end = match key {
            "MINLIMIT" => "_MINWIDTH",
            "PREFEREDWIDTH" => "_PREFWIDTH",
            "MAXLIMIT" => "_MAXWIDTH",
            _ => return vec![],
        };
        let mut lost = vec![];
        if self.kind() == RuleKind::Width {
            for (k, v) in self.props.iter_mut().filter(|(k, _)| k.ends_with(end)) {
                let was = std::mem::replace(v, value.to_string());
                // A size written in mil may be a few nanometres off the same one in mm.
                if nm(&was).is_some_and(|w| same.iter().flatten().all(|v| (v - w).abs() > 50)) {
                    lost.push((k.clone(), was));
                }
            }
        }
        lost
    }

    pub fn remove(&mut self, key: &str) {
        self.props.retain(|(k, _)| !k.eq_ignore_ascii_case(key));
        self.compiled = OnceLock::new();
    }

    /// A length property (`GAP`, `MINLIMIT`, ...), parsed.
    pub fn length(&self, key: &str) -> Option<crate::units::Length> {
        self.get(key).and_then(crate::units::parse_length).map(crate::units::Length)
    }

    /// Give a Clearance rule one gap for every pair of objects: `GAP`, Altium's second copy of
    /// it, and an empty table by object type: Altium always writes that key.
    pub fn set_gap(&mut self, gap: &str) {
        self.set("GAP", gap);
        self.set("GENERICCLEARANCE", gap);
        if self.get("OBJECTCLEARANCES").is_some() {
            self.set("OBJECTCLEARANCES", "");
        }
    }

    pub fn kind(&self) -> RuleKind {
        self.compiled().kind.clone()
    }

    pub fn name(&self) -> &str {
        self.get("NAME").unwrap_or("")
    }

    pub fn set_name(&mut self, v: &str) {
        self.set("NAME", v);
    }

    /// Missing `ENABLED` counts as enabled.
    pub fn enabled(&self) -> bool {
        self.compiled().enabled
    }

    pub fn set_enabled(&mut self, v: bool) {
        self.set("ENABLED", fmt_bool(v));
    }

    /// 1 is the highest priority. Missing or bad values sort last.
    pub fn priority(&self) -> i64 {
        self.compiled().priority
    }

    pub fn set_priority(&mut self, v: i64) {
        self.set("PRIORITY", v.to_string());
    }

    pub fn comment(&self) -> &str {
        self.get("COMMENT").unwrap_or("")
    }

    pub fn set_comment(&mut self, v: &str) {
        self.set("COMMENT", v);
    }

    pub fn unique_id(&self) -> &str {
        self.get("UNIQUEID").unwrap_or("")
    }

    pub fn set_unique_id(&mut self, v: &str) {
        self.set("UNIQUEID", v);
    }

    pub fn scope1(&self) -> &str {
        self.get("SCOPE1EXPRESSION").unwrap_or("")
    }

    pub fn set_scope1(&mut self, v: &str) {
        self.set("SCOPE1EXPRESSION", v);
    }

    /// Second object scope; only meaningful for binary rules.
    pub fn scope2(&self) -> &str {
        self.get("SCOPE2EXPRESSION").unwrap_or("")
    }

    pub fn set_scope2(&mut self, v: &str) {
        self.set("SCOPE2EXPRESSION", v);
    }

    /// This rule as an Altium file has it: `All` for a scope that is empty here. Altium writes it
    /// as the second scope of a rule for one object too, and KiCad skips a rule without it.
    pub fn with_scopes(mut self) -> Rule {
        for key in ["SCOPE1EXPRESSION", "SCOPE2EXPRESSION"] {
            if self.get(key).is_none_or(|v| v.trim().is_empty()) {
                self.set(key, "All");
            }
        }
        self
    }

    /// Typed values for this rule's kind.
    pub fn values(&self) -> RuleValues {
        RuleValues::read(self)
    }

    /// Write typed values. Keys whose current text already means the same value are untouched.
    pub fn set_values(&mut self, v: &RuleValues) {
        v.write(self);
    }

    /// Compiled scopes (parsed once, reset by any edit).
    pub fn queries(&self) -> &(Query, Query) {
        &self.compiled().queries
    }

    /// [`Rule::kind`] without a copy, for lookups.
    pub(crate) fn is_kind(&self, kind: &RuleKind) -> bool {
        &self.compiled().kind == kind
    }

    /// Which nets a Clearance rule is between.
    pub(crate) fn between(&self) -> Between {
        self.compiled().between
    }

    /// A Clearance rule's gaps by object type.
    pub(crate) fn gaps(&self) -> &Gaps {
        &self.compiled().gaps
    }

    fn compiled(&self) -> &Compiled {
        self.compiled.get_or_init(|| Compiled {
            queries: (Query::parse_lenient(self.scope1()), Query::parse_lenient(self.scope2())),
            kind: RuleKind::parse(self.get("RULEKIND").unwrap_or("")),
            enabled: self.get("ENABLED").and_then(parse_bool).unwrap_or(true),
            priority: self.get("PRIORITY").and_then(|s| s.trim().parse().ok()).unwrap_or(i64::MAX),
            between: Between::of(self),
            gaps: Gaps::of(self),
        })
    }

    /// Warnings from parsing the scopes (unsupported functions, syntax errors).
    pub fn warnings(&self) -> Vec<String> {
        let (a, b) = self.queries();
        a.warnings.iter().chain(&b.warnings).map(|w| format!("rule {:?}: {w}", self.name())).collect()
    }

    /// Does the rule apply? Unary rules test `a` against scope 1. Binary rules test both
    /// orders; with no `b`, either scope matching `a` counts.
    pub fn applies(&self, a: &dyn ObjectInfo, b: Option<&dyn ObjectInfo>) -> bool {
        let (s1, s2) = self.queries();
        if !self.kind().is_binary() {
            return s1.matches(a);
        }
        match b {
            Some(b) => (s1.matches(a) && s2.matches(b)) || (s1.matches(b) && s2.matches(a)),
            None => s1.matches(a) || s2.matches(a),
        }
    }
}

/// An 8 letter id in Altium's style, derived from name and priority (deterministic).
fn new_unique_id(name: &str, priority: i64) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in name.bytes().chain(priority.to_le_bytes()) {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    (0..8)
        .map(|i| {
            let c = ((h >> (i * 5)) & 31) as u8 % 26;
            (b'A' + c) as char
        })
        .collect()
}
