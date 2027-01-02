//! Design rules: list, create or edit, delete, import and export (Altium .RUL or native .ccrules).

use super::board_mut;
use crate::{Command, Error, Result, Session, params};
use coppercraft_model::layer_name::stored_in;
use coppercraft_model::pcb::{Rule, RuleKind};
use coppercraft_model::rules::{Query, RuleSet, RuleValues, RulFile, checked_nm, format_length, parse_length, values::Field as _};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

pub fn all() -> Vec<&'static Command> {
    vec![&RULES_LIST, &RULES_SET, &RULES_DELETE, &RULES_RESET, &RULES_REPLACE, &RULES_IMPORT, &RULES_EXPORT]
}

/// The native rules file's header line.
pub const CCRULES_HEADER: &str = r#"{"format":"ccrules 1"}"#;

fn board(s: &Session, i: usize) -> Result<&coppercraft_model::pcb::Board> {
    s.project.boards.get(i).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {i}")))
}

/// A relative path is taken from the project's folder (or the working folder when unsaved).
fn resolve(s: &Session, p: &Path) -> PathBuf {
    match (&s.path, p.is_relative()) {
        (Some(proj), true) => super::design::project_dir(proj).join(p),
        _ => p.to_path_buf(),
    }
}

/// One rule as JSON: its common fields, then its own values as Altium keys.
fn rule_json(r: &Rule) -> Value {
    let common = coppercraft_model::rules::rule::COMMON_KEYS;
    // Every rule has a LAYERKIND. For a parallel segment rule it is a setting that rules.set takes.
    let shown = |k: &str| !common.iter().any(|c| c.eq_ignore_ascii_case(k)) || (r.kind() == RuleKind::ParallelSegment && k.eq_ignore_ascii_case("LAYERKIND"));
    let values: Map<String, Value> = r.props().iter().filter(|(k, _)| shown(k)).map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect();
    let mut o = json!({"name": r.name(), "kind": r.kind().to_string(), "enabled": r.enabled(), "priority": r.priority(), "scope1": r.scope1()});
    if r.kind().is_binary() {
        o["scope2"] = json!(r.scope2());
    }
    if !r.comment().is_empty() {
        o["comment"] = json!(r.comment());
    }
    o["values"] = Value::Object(values);
    if !r.warnings().is_empty() {
        o["warnings"] = json!(r.warnings());
    }
    o
}

/// Check a scope query, naming the field and where in it the problem is.
fn check_query(field: &str, q: &str) -> Result<()> {
    Query::parse(q).map(|_| ()).map_err(|e| {
        let caret = format!("{}^", " ".repeat(e.pos.min(q.len())));
        Error::Refused(format!("{field} `{q}` does not parse at character {}: {} (write it like `InNetClass('Power')`, `InNet('GND') and OnLayer('Top Layer')` or `All`)\n  {q}\n  {caret}", e.pos, e.message))
    })
}

/// Whether a key's value is a length: from the kind's typed keys, else as [`written_in_mil`].
fn is_length_key(kind: &RuleKind, key: &str) -> bool {
    if layer_width(key).is_some() {
        return true;
    }
    known_keys(kind).into_iter().find(|(k, _)| *k == key).map_or_else(|| written_in_mil(kind, key), |(_, length)| length)
}

/// Whether a length string for this key is stored in mil, as the Altium defaults write it (else
/// by the key's name). Other lengths are stored as given, so they do not round.
fn written_in_mil(kind: &RuleKind, key: &str) -> bool {
    let defaults = RuleSet::altium_defaults();
    if let Some(v) = defaults.rules.iter().filter(|r| &r.kind() == kind).find_map(|r| r.get(key)) {
        return v.ends_with("mil");
    }
    layer_width(key).is_some() || ["GAP", "WIDTH", "LIMIT", "CLEARANCE", "EXPANSION", "RING", "HOLE", "AIRGAP", "DISTANCE", "HEIGHT", "LENGTH"].iter().any(|w| key.contains(w))
}

/// The layer of a per layer width key (`TOPLAYER_PREFWIDTH`).
fn layer_width(key: &str) -> Option<&str> {
    ["_MINWIDTH", "_PREFWIDTH", "_MAXWIDTH"].iter().find_map(|end| key.strip_suffix(end))
}

/// The keys the checker, router and writers know for a kind of rule, with whether each is a length.
fn known_keys(kind: &RuleKind) -> Vec<(&'static str, bool)> {
    let mut keys = RuleValues::keys(kind);
    match kind {
        RuleKind::Width | RuleKind::DiffPairsRouting => keys.push(("IMPEDANCEPROFILE", false)),
        // The checker also takes these spellings.
        RuleKind::ParallelSegment => keys.extend([("GAP", true), ("LIMIT", true), ("LAYERKIND", false)]),
        _ => {}
    }
    keys
}

/// Refuse a key the kind of rule does not have, so a typo cannot leave a rule that checks
/// nothing. Kinds without typed values take any key; a key the rule already has (from an
/// imported design) can always be changed.
fn check_key(r: &Rule, kind: &RuleKind, key: &str) -> Result<()> {
    let mut known: Vec<String> = known_keys(kind).into_iter().map(|(k, _)| k.to_string()).collect();
    if known.is_empty() && *kind != RuleKind::RoutingLayers {
        return Ok(());
    }
    let common = coppercraft_model::rules::rule::COMMON_KEYS;
    for d in RuleSet::altium_defaults().rules.iter().filter(|d| &d.kind() == kind) {
        for (k, _) in d.props().iter() {
            let k = k.to_ascii_uppercase();
            if !common.iter().any(|c| c.eq_ignore_ascii_case(&k)) && !known.contains(&k) && layer_width(&k).is_none() && !k.ends_with("_V5") {
                known.push(k);
            }
        }
    }
    let widths = matches!(kind, RuleKind::Width | RuleKind::DiffPairsRouting);
    let copper = |l: &str| {
        matches!(l, "TOPLAYER" | "BOTTOMLAYER") || ["MIDLAYER", "INTERNALPLANE"].iter().any(|p| l.strip_prefix(p).is_some_and(|n| n.parse::<u8>().is_ok()))
    };
    if known.iter().any(|k| k == key)
        || widths && layer_width(key).is_some_and(copper)
        || *kind == RuleKind::RoutingLayers && key.ends_with("_V5")
        || r.get(key).is_some() && !common.iter().any(|c| c.eq_ignore_ascii_case(key))
    {
        return Ok(());
    }
    if widths {
        known.push("TOPLAYER_MINWIDTH/_PREFWIDTH/_MAXWIDTH (also BOTTOMLAYER, MIDLAYER1)".into());
    }
    if *kind == RuleKind::RoutingLayers {
        known.push("`<LAYER NAME>_V5` (TOP LAYER_V5)".into());
    }
    Err(Error::Refused(format!("`{key}` is not a value of a {kind} rule: use {}. (scope1, scope2, priority, enabled and comment are params of their own)", known.join(", "))))
}

/// What a new rule of a kind must be given, one of each group: without it the rule would take
/// over from the default and check nothing.
fn required_keys(kind: &RuleKind) -> &'static [&'static [&'static str]] {
    use RuleKind as K;
    match kind {
        K::Clearance | K::BoardOutlineClearance | K::SilkToBoardRegionClearance | K::HoleToHoleClearance => &[&["GAP"]],
        K::Width => &[&["MINLIMIT", "MAXLIMIT", "IMPEDANCEPROFILE"]],
        K::HoleSize => &[&["MINLIMIT", "MAXLIMIT", "MINPERCENT", "MAXPERCENT"]],
        K::RoutingVias => &[&["MINWIDTH", "MAXWIDTH", "MINHOLEWIDTH", "MAXHOLEWIDTH"]],
        K::MinimumAnnularRing => &[&["MINIMUMRING"]],
        K::ComponentClearance => &[&["GAP", "VERTICALGAP"]],
        K::MinimumSolderMaskSliver => &[&["MINSOLDERMASKWIDTH"]],
        K::SilkToSolderMaskClearance => &[&["MINSILKSCREENTOMASKGAP"]],
        K::SilkToSilkClearance => &[&["SILKTOSILKCLEARANCE"]],
        K::SolderMaskExpansion | K::PasteMaskExpansion => &[&["EXPANSION"]],
        K::PlaneClearance => &[&["CLEARANCE"]],
        K::PlaneConnect => &[&["PLANECONNECTSTYLE", "RELIEFEXPANSION", "RELIEFENTRIES", "RELIEFCONDUCTORWIDTH", "RELIEFAIRGAP"]],
        K::PolygonConnect => &[&["CONNECTSTYLE", "RELIEFENTRIES", "RELIEFCONDUCTORWIDTH", "AIRGAPWIDTH"]],
        K::Length => &[&["MINLIMIT", "MAXLIMIT"]],
        K::MatchedLengths => &[&["TOLERANCE", "DELAYTOLERANCE"]],
        K::DaisyChainStubLength | K::MaximumViaCount => &[&["LIMIT"]],
        K::ParallelSegment => &[&["PARALLELGAP", "GAP"], &["PARALLELLIMIT", "LIMIT"]],
        K::Height => &[&["MINHEIGHT", "MAXHEIGHT"]],
        K::SmdToCorner | K::SmdToPlane => &[&["DISTANCE"]],
        K::SmdNeckDown => &[&["PERCENT"]],
        K::AcuteAngle => &[&["MINIMUM"]],
        _ => &[],
    }
}

/// A bare number (nanometres) nearer zero than this is taken for a missing unit. Any size can
/// still be given as a string with its unit.
const SMALLEST_NM: i64 = 10_000;

/// A value from JSON in Altium's text form: lengths to mil (numbers are nanometres), booleans
/// as TRUE/FALSE.
fn value_text(kind: &RuleKind, key: &str, v: &Value) -> Result<String> {
    let length = is_length_key(kind, key);
    if key == "DELAYTOLERANCE" {
        let ps = match v {
            Value::Number(n) => n.as_f64(),
            Value::String(t) => {
                let t = t.trim().to_ascii_lowercase();
                match t.strip_suffix("ns") {
                    Some(ns) => ns.trim().parse::<f64>().ok().map(|x| x * 1000.0),
                    None => t.strip_suffix("ps").unwrap_or(&t).trim().parse().ok(),
                }
            }
            _ => None,
        };
        let ps = ps.filter(|x| x.is_finite() && *x >= 0.0).ok_or_else(|| Error::Refused(format!("{key}: {v} is not a time in picoseconds (write it like 5 or \"5ps\")")))?;
        return Ok(ps.emit());
    }
    Ok(match v {
        Value::Bool(_) if length => return Err(Error::Refused(format!("{key}: give a length like \"0.25mm\" or \"10mil\", not {v}"))),
        Value::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
        Value::Number(n) if length => {
            let v = n.as_f64().unwrap_or(0.0);
            let nm = checked_nm(v).ok_or_else(|| Error::Refused(format!("{key}: {n} is too large for a length in nanometres: use a smaller number, or a string with a unit")))?;
            if v != 0.0 && nm.unsigned_abs() < SMALLEST_NM.unsigned_abs() {
                let um = v / 1000.0;
                return Err(Error::Refused(format!("{key}: a bare number is nanometres, and {n} nm is too small to be meant: write a string with the unit, \"{n}mm\" or \"{n}mil\", or \"{um}um\" if you do mean {n} nm")));
            }
            format_length(nm)
        }
        Value::Number(n) => n.to_string(),
        Value::String(t) if length => {
            let t = t.trim();
            let unit = t.ends_with(|c: char| c.is_ascii_alphabetic());
            match parse_length(t) {
                Some(nm) if unit || nm == 0 => {
                    if written_in_mil(kind, key) { format_length(nm) } else { t.to_string() }
                }
                Some(_) => return Err(Error::Refused(format!("{key}: `{t}` has no unit: write one in the string, like \"0.25mm\" or \"10mil\", or send a plain number for nanometres"))),
                None => return Err(Error::Refused(format!("{key}: `{t}` is not a length (write it like \"0.25mm\" or \"10mil\")"))),
            }
        }
        Value::String(t) => t.clone(),
        other => return Err(Error::Refused(format!("{key}: give a string, number or true/false, not {other}"))),
    })
}

cmd!(RULES_LIST, "rules.list", "Rules", "List a board's design rules: name, kind, priority (1 wins), scope queries and values. The checker uses the highest-priority enabled rule whose scope matches the objects.", edits: false, effect: Reads,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, #[serde(default)] kind: Option<String> }
        let a: A = params("rules.list", v)?;
        let b = board(s, a.board)?;
        let want = a.kind.as_deref().map(RuleKind::parse);
        let mut rules: Vec<&Rule> = b.rules.iter().filter(|r| want.as_ref().is_none_or(|k| &r.kind() == k)).collect();
        rules.sort_by_key(|r| (r.kind().to_string(), r.priority()));
        Ok(json!({"rules": rules.into_iter().map(rule_json).collect::<Vec<_>>()}))
    });

cmd!(RULES_SET, "rules.set", "Set Rule", "Create a design rule or change one, by name. A rule needs a name, `priority` is 1 or more (1 wins), and `values` are Altium keys such as GAP, MINLIMIT, MAXLIMIT, PREFEREDWIDTH; lengths need units (\"0.3mm\"). A new rule must be given its limit, and a key its kind does not have is refused. Scopes are queries like `InNetClass('Power')`; a new scoped rule gets priority 1 so it wins over the board-wide default.", edits: true,
    example: json!({"board": 0, "name": "Power", "kind": "Clearance", "scope1": "InNetClass('Power')", "scope2": "All", "values": {"GAP": "0.3mm"}}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A {
            #[serde(default)] board: usize,
            name: String,
            #[serde(default)] kind: Option<String>,
            #[serde(default)] scope1: Option<String>,
            #[serde(default)] scope2: Option<String>,
            #[serde(default)] priority: Option<i64>,
            #[serde(default)] enabled: Option<bool>,
            #[serde(default)] comment: Option<String>,
            #[serde(default)] values: Map<String, Value>,
            /// rules.list says these of a rule, which may be passed back as it came.
            #[serde(default, rename = "warnings")] _warnings: Option<serde::de::IgnoredAny>,
        }
        let mut a: A = params("rules.set", v)?;
        let name = a.name.trim().to_string();
        if name.is_empty() {
            return Err(Error::Refused("a rule needs a name, such as \"Clearance\"".into()));
        }
        if let Some(p) = a.priority && p < 1 {
            return Err(Error::Refused(format!("priority {p} is not 1 or more: 1 wins, and larger numbers win less")));
        }
        for (field, q) in [("scope1", &mut a.scope1), ("scope2", &mut a.scope2)] {
            if let Some(q) = q {
                check_query(field, q.as_str())?;
                *q = stored_in(q.as_str());
            }
        }
        let b = board_mut(s, a.board)?;
        let existing = b.rules.iter().position(|r| r.name().eq_ignore_ascii_case(&name));
        let kind = match (&a.kind, existing) {
            (Some(k), _) => {
                let k = RuleKind::parse(k);
                if let RuleKind::Other(o) = &k {
                    return Err(Error::Refused(format!("`{o}` is not a rule kind (try Clearance, Width, HoleSize, RoutingVias, MinimumAnnularRing, BoardOutlineClearance, ShortCircuit)")));
                }
                k
            }
            (None, Some(i)) => b.rules[i].kind(),
            (None, None) => return Err(Error::Refused(format!("there is no rule `{name}` yet: give its `kind` (for example Clearance) to create it"))),
        };
        let created = existing.is_none();
        let i = match existing {
            Some(i) if b.rules[i].kind() != kind => return Err(Error::Refused(format!("rule `{name}` is a {} rule, not {kind}: pick another name or delete it first", b.rules[i].kind()))),
            Some(i) => i,
            None => {
                let scoped = a.scope1.as_deref().is_some_and(|q| !q.trim().eq_ignore_ascii_case("all")) || a.scope2.as_deref().is_some_and(|q| !q.trim().eq_ignore_ascii_case("all"));
                let priority = match a.priority {
                    Some(p) => p,
                    None if scoped => 1,
                    None => b.rules.iter().filter(|r| r.kind() == kind).map(Rule::priority).max().unwrap_or(0).saturating_add(1),
                };
                for r in b.rules.iter_mut().filter(|r| r.kind() == kind && r.priority() >= priority) {
                    let p = r.priority();
                    r.set_priority(p.saturating_add(1));
                }
                b.rules.push(Rule::new(kind.clone(), &name, priority));
                b.rules.len() - 1
            }
        };
        if created {
            let given: Vec<String> = a.values.keys().map(|k| k.to_ascii_uppercase()).collect();
            // Misspelt keys are reported first: they name the mistake.
            for key in &given {
                check_key(&b.rules[i], &kind, key)?;
            }
            if let Some(group) = required_keys(&kind).iter().find(|g| !g.iter().any(|k| given.iter().any(|v| v == k))) {
                return Err(Error::Refused(format!("a new {kind} rule needs {} in `values`, or it would check nothing (for example {{\"{}\": ...}})", group.join(" or "), group[0])));
            }
        }
        let r = &mut b.rules[i];
        if let Some(q) = &a.scope1 {
            r.set_scope1(q);
        }
        if let Some(q) = &a.scope2 {
            r.set_scope2(q);
        }
        if !created && let Some(p) = a.priority {
            r.set_priority(p);
        }
        if let Some(e) = a.enabled {
            r.set_enabled(e);
        }
        if let Some(c) = &a.comment {
            r.set_comment(c);
        }
        let (mut replaced, mut warnings) = (false, vec![]);
        let mut gap: Option<String> = None;
        // The limits for every layer first, so a width given for one layer stays.
        let mut values: Vec<(String, &Value)> = a.values.iter().map(|(k, val)| (k.to_ascii_uppercase(), val)).collect();
        values.sort_by_key(|(key, _)| layer_width(key).is_some());
        for (key, val) in values {
            check_key(r, &kind, &key)?;
            // Two names of one setting, stored under Altium's. A rule that came with the other keeps it, in step.
            let layers = kind == RuleKind::ParallelSegment && ["LAYERCHECKING", "LAYERKIND"].contains(&key.as_str());
            let key = if layers { "LAYERKIND".to_string() } else { key };
            let text = value_text(&kind, &key, val)?;
            // GENERICCLEARANCE is Altium's second copy of GAP. Its table by object type wins over
            // both: a new GAP is for every pair, so the table goes.
            if kind == RuleKind::Clearance && ["GAP", "GENERICCLEARANCE"].contains(&key.as_str()) {
                match &gap {
                    Some(g) if parse_length(g) != parse_length(&text) => {
                        return Err(Error::Refused(format!("GAP and GENERICCLEARANCE are two copies of one clearance, but they are {g} and {text} here: give GAP only")));
                    }
                    Some(_) => continue,
                    None => {}
                }
                replaced = r.get("OBJECTCLEARANCES").is_some_and(|t| !t.trim().is_empty());
                r.set_gap(&text);
                gap = Some(text);
                continue;
            }
            if layers && r.get("LAYERCHECKING").is_some() {
                r.set("LAYERCHECKING", &text);
            }
            let lost: Vec<String> = r.set_everywhere(&key, &text).into_iter().filter(|(k, _)| !a.values.keys().any(|g| g.eq_ignore_ascii_case(k))).map(|(k, v)| format!("{k} {v}")).collect();
            if !lost.is_empty() {
                let more = if lost.len() > 3 { format!(" and {} more", lost.len() - 3) } else { String::new() };
                warnings.push(format!("rule `{name}` had other widths of its own for single layers ({}{more}). {key} now applies to every layer: edit.undo brings them back, or give them together with {key} to keep them", lost[..lost.len().min(3)].join(", ")));
            }
        }
        // A MatchedLengths rule is held to one of its two tolerances: the one just given.
        let gave = |key: &str| a.values.keys().any(|k| k.eq_ignore_ascii_case(key));
        if kind == RuleKind::MatchedLengths && !gave("USEDELAYUNITS") && gave("TOLERANCE") != gave("DELAYTOLERANCE") {
            let delay = gave("DELAYTOLERANCE");
            if delay || r.get("USEDELAYUNITS").is_some() {
                r.set("USEDELAYUNITS", if delay { "TRUE" } else { "FALSE" });
            }
        }
        let r = &b.rules[i];
        let mut out = json!({"created": created, "rule": rule_json(r)});
        if replaced && r.get("OBJECTCLEARANCES").is_none_or(|t| t.trim().is_empty()) {
            warnings.push(format!("rule `{}` had its own clearance for some pairs of object types (OBJECTCLEARANCES). GAP now applies to every pair, as in Altium: edit.undo brings them back, or give OBJECTCLEARANCES together with GAP to keep them", r.name()));
        }
        if !warnings.is_empty() {
            out["warnings"] = json!(warnings);
        }
        Ok(out)
    });

cmd!(RULES_DELETE, "rules.delete", "Delete Rule", "Delete a design rule by name. With no rule of a kind left, the checker falls back to its built-in limits.", edits: true,
    example: json!({"board": 0, "name": "Clearance"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, name: String }
        let a: A = params("rules.delete", v)?;
        let b = board_mut(s, a.board)?;
        let before = b.rules.len();
        b.rules.retain(|r| !r.name().eq_ignore_ascii_case(&a.name));
        if b.rules.len() == before {
            let names: Vec<&str> = b.rules.iter().map(Rule::name).collect();
            return Err(Error::Refused(format!("no rule `{}` on board {} (rules.list shows them; there are: {})", a.name, a.board, names.join(", "))));
        }
        Ok(json!({"deleted": a.name}))
    });

cmd!(RULES_RESET, "rules.reset", "Reset Rules", "Replace all of a board's design rules with a preset: `starter` (tuned for common low-cost 2-layer fabs, what new boards get) or `altium` (Altium's own defaults for a new PCB).", edits: true,
    example: json!({"board": 0, "preset": "starter"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, #[serde(default = "starter")] preset: String }
        fn starter() -> String {
            "starter".into()
        }
        let a: A = params("rules.reset", v)?;
        let set = RuleSet::preset(&a.preset).ok_or_else(|| Error::Refused(format!("no rule preset `{}` (use \"starter\" or \"altium\")", a.preset)))?;
        let b = board_mut(s, a.board)?;
        b.rules = set.rules;
        Ok(json!({"preset": a.preset, "rules": b.rules.len()}))
    });

cmd!(RULES_REPLACE, "rules.replace", "Replace Rules", "Replace all of a board's design rules at once (one undo step), as the Rules editor's Apply does. Each rule is its list of Altium `KEY=VALUE` strings, as rules.export writes them in a .ccrules file; every rule needs a NAME and RULEKIND, and names must differ.", edits: true,
    example: json!({"board": 0, "rules": [["RULEKIND=Clearance", "NAME=Clearance", "ENABLED=TRUE", "PRIORITY=1", "SCOPE1EXPRESSION=All", "SCOPE2EXPRESSION=All", "GAP=0.15mm"]]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, rules: Vec<Rule> }
        let mut a: A = params("rules.replace", v)?;
        let mut names = std::collections::HashSet::new();
        for r in &mut a.rules {
            if r.name().is_empty() {
                return Err(Error::Refused(format!("a {} rule has no NAME", r.kind())));
            }
            if r.get("RULEKIND").is_none_or(|k| k.trim().is_empty()) {
                return Err(Error::Refused(format!("rule `{}` has no RULEKIND (such as Clearance, Width or HoleSize)", r.name())));
            }
            if !names.insert(r.name().to_ascii_lowercase()) {
                return Err(Error::Refused(format!("two rules are named `{}`: rule names must be unique", r.name())));
            }
            check_query(&format!("{} scope1", r.name()), r.scope1())?;
            if r.kind().is_binary() {
                check_query(&format!("{} scope2", r.name()), r.scope2())?;
            }
            let (scope1, scope2) = (stored_in(r.scope1()), stored_in(r.scope2()));
            r.set_scope1(&scope1);
            r.set_scope2(&scope2);
        }
        let b = board_mut(s, a.board)?;
        b.rules = a.rules;
        Ok(json!({"rules": b.rules.len()}))
    });

/// Read rules from an Altium `.RUL` export or a native `.ccrules` file.
pub fn read_rules(path: &Path) -> Result<Vec<Rule>> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let err = |e: std::io::Error| Error::Refused(format!("could not read {}: {e}", path.display()));
    match ext.as_str() {
        "rul" => Ok(RulFile::read(path).map_err(err)?.rules().cloned().collect()),
        "ccrules" => {
            let text = std::fs::read_to_string(path).map_err(err)?;
            let mut lines = text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty());
            let head: Value = lines.next().and_then(|(_, l)| serde_json::from_str(l).ok()).unwrap_or(Value::Null);
            if head["format"] != "ccrules 1" {
                return Err(Error::Refused(format!("{} is not a ccrules file (its first line should be {CCRULES_HEADER})", path.display())));
            }
            lines.map(|(n, l)| serde_json::from_str::<Rule>(l).map_err(|e| Error::Refused(format!("{} line {}: {e}", path.display(), n + 1)))).collect()
        }
        _ => Err(Error::Refused(format!("{}: rules files end in .RUL (Altium) or .ccrules", path.display()))),
    }
}

/// Write rules as an Altium `.RUL` or a native `.ccrules` file (by extension).
pub fn write_rules(path: &Path, rules: &[Rule]) -> Result<()> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let err = |e: std::io::Error| Error::Refused(format!("could not write {}: {e}", path.display()));
    match ext.as_str() {
        "rul" => {
            let mut written = Vec::with_capacity(rules.len());
            for rule in rules {
                let r = rule.clone().with_scopes();
                for (k, v) in r.props() {
                    let bad = |c: &char| matches!(*c, '|' | '=' | '\r' | '\n');
                    let (what, ch) = if let Some(c) = k.chars().find(bad) {
                        ("its key", c)
                    } else if let Some(c) = v.chars().find(|c| matches!(*c, '|' | '\r' | '\n')) {
                        ("the value of", c)
                    } else {
                        continue;
                    };
                    return Err(Error::Refused(format!(
                        "cannot write rule `{}` to a .RUL file: {what} {k} contains {ch:?}, which a .RUL line cannot hold (export as .ccrules instead)",
                        r.name()
                    )));
                }
                written.push(r);
            }
            RulFile::from_rules(written).write(path).map_err(err)
        }
        "ccrules" => {
            let mut out = format!("{CCRULES_HEADER}\n");
            for r in rules {
                out.push_str(&serde_json::to_string(r).unwrap_or_default());
                out.push('\n');
            }
            std::fs::write(path, out).map_err(err)
        }
        _ => Err(Error::Refused(format!("{}: name the file .RUL (Altium) or .ccrules", path.display()))),
    }
}

cmd!(RULES_IMPORT, "rules.import", "Import Rules", "Load design rules from an Altium .RUL export or a .ccrules file. A rule with the same name as one on the board replaces it; `replace: true` drops all the board's rules first. Altium rules driven by an impedance profile are matched to the board's profile of the same target.", edits: true,
    example: json!({"board": 0, "path": "rules.ccrules"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, path: PathBuf, #[serde(default)] replace: bool }
        let a: A = params("rules.import", v)?;
        let path = resolve(s, &a.path);
        let mut rules = read_rules(&path)?;
        let b = board_mut(s, a.board)?;
        // Altium's impedance-driven rules name their profile by GUID and target; match them to ours.
        let unresolved = coppercraft_altium_import::impedance::from_altium(&mut rules, &b.impedance);
        if a.replace {
            b.rules.clear();
        }
        let (mut added, mut replaced) = (0, 0);
        for r in rules {
            match b.rules.iter_mut().find(|x| x.name().eq_ignore_ascii_case(r.name())) {
                Some(x) => {
                    *x = r;
                    replaced += 1;
                }
                None => {
                    b.rules.push(r);
                    added += 1;
                }
            }
        }
        let mut warnings: Vec<String> = b.rules.iter().flat_map(|r| r.warnings().iter().map(|w| format!("{}: {w}", r.name())).collect::<Vec<_>>()).collect();
        warnings.extend(unresolved.iter().map(|n| format!("{n}: follows an Altium impedance profile this board has no match for (add one with pcb.impedance.profile, then import again)")));
        Ok(json!({"added": added, "replaced": replaced, "rules": b.rules.len(), "warnings": warnings}))
    });

cmd!(RULES_EXPORT, "rules.export", "Export Rules", "Write a board's design rules to an Altium .RUL file or a .ccrules file (one rule per line), chosen by the extension. In a .RUL, rules that follow an impedance profile also get Altium's profile keys. A .RUL line cannot hold `|` or a line break in a value, so export refuses such a rule and asks for .ccrules.", edits: false, effect: Files,
    example: json!({"board": 0, "path": "rules.ccrules"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, path: PathBuf }
        let a: A = params("rules.export", v)?;
        let path = resolve(s, &a.path);
        let b = board(s, a.board)?;
        let mut rules = b.rules.clone();
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("rul")) {
            coppercraft_altium_import::impedance::to_altium(&mut rules, &b.impedance);
        }
        write_rules(&path, &rules)?;
        Ok(json!({"path": path, "rules": b.rules.len()}))
    });

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn rules_paths_are_relative_to_a_project_opened_as_a_folder() {
        let dir = std::env::temp_dir().join(format!("coppercraft-rules-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Demo")).unwrap();
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("project.save", json!({"path": dir.join("Demo/one.ccprj")})).unwrap();
        let mut t = crate::session();
        t.run("project.open", json!({"path": dir.join("Demo")})).unwrap();
        let r = t.run("rules.export", json!({"path": "r.ccrules"})).unwrap();
        assert!(dir.join("Demo/r.ccrules").is_file() && !dir.join("r.ccrules").exists(), "{r}");
        std::fs::write(dir.join("Demo/in.ccrules"), "{\"format\":\"ccrules 1\"}\n").unwrap();
        let r = t.run("rules.import", json!({"path": "in.ccrules"})).unwrap();
        assert_eq!((&r["added"], &r["replaced"]), (&json!(0), &json!(0)), "the file holds no rules: {r}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
