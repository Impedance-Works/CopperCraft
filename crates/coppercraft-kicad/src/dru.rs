//! Design rules as KiCad custom rules (`.kicad_dru`). Altium scopes translate when they use the
//! simple forms (`InNet`, `InNetClass`, `IsVia`, `IsPad`, `IsTrack`, `InPoly`, `OnLayer`, joined by `and`, `or`, `not`);
//! a rule that cannot be written is returned in `unmapped`, never dropped silently.

use crate::layers::LayerMap;
use crate::sexpr::{Doc, Node};
use crate::util::mm;
use coppercraft_model::pcb::{Board, KeptOut, Kind, Layer, RegionKind, Rule, RuleKind};
use coppercraft_model::rules::query::{Expr, Func, Query};
use std::collections::{HashMap, HashSet};

pub struct Dru {
    pub text: String,
    /// Rules with no KiCad equivalent, each with the reason.
    pub unmapped: Vec<String>,
    /// What a keepout could not be written with, in plain words.
    pub warnings: Vec<String>,
}

/// A custom rule CopperCraft wrote for a net-specific board keepout.
#[derive(Debug, Clone)]
pub(crate) struct KeepoutRule {
    /// Its place among the rules of the file.
    pub index: usize,
    /// The named rule area it applies to.
    pub area: String,
    /// The net its condition excludes, as written in KiCad's condition.
    pub net: String,
    /// The kinds it disallows; empty for all of them.
    pub kinds: Vec<KeptOut>,
    /// The one copper layer it is for, or none for every copper layer.
    pub layer: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct KeepoutRules {
    pub rules: HashMap<String, KeepoutRule>,
    /// The place of each rule a keepout area used, so the rule is not read as a design rule too.
    pub used: HashSet<usize>,
}

/// The kinds of object a custom rule's `(constraint disallow ...)` names, in the model's order, or
/// None when one of the words is unknown. Empty means all five kinds.
fn disallowed_kinds(tokens: &[&str]) -> Option<Vec<KeptOut>> {
    let mut kinds = vec![];
    for t in tokens {
        match *t {
            "via" => kinds.push(KeptOut::Via),
            "track" => kinds.push(KeptOut::Track),
            "pad" => kinds.extend([KeptOut::SmdPad, KeptOut::ThroughPad]),
            "zone" => kinds.push(KeptOut::Copper),
            _ => return None,
        }
    }
    if kinds.is_empty() {
        return None;
    }
    let mut ordered = vec![];
    for k in [KeptOut::Via, KeptOut::Track, KeptOut::Copper, KeptOut::SmdPad, KeptOut::ThroughPad] {
        if kinds.contains(&k) {
            ordered.push(k);
        }
    }
    if ordered.len() == 5 {
        ordered.clear();
    }
    Some(ordered)
}

/// The words a rule area's custom rule disallows for `kept`.
fn kept_tokens(kept: &[KeptOut]) -> Vec<&'static str> {
    let mut out = vec![];
    if kept.contains(&KeptOut::Track) {
        out.push("track");
    }
    if kept.contains(&KeptOut::Via) {
        out.push("via");
    }
    if kept.iter().any(|k| matches!(k, KeptOut::SmdPad | KeptOut::ThroughPad)) {
        out.push("pad");
    }
    if kept.contains(&KeptOut::Copper) {
        out.push("zone");
    }
    out
}

/// Reads `node` as one of the custom rules CopperCraft writes for a net-specific keepout, when it
/// is exactly that shape. Anything else is left for the design-rule reader.
pub(crate) fn keepout_rule(node: &Node, index: usize) -> Option<KeepoutRule> {
    let rule_name = node.arg(0)?;
    let id = rule_name.strip_prefix("CopperCraft keepout ")?;
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let Node::List(children) = node else { return None };
    let (mut conditions, mut constraints, mut layers) = (0, 0, 0);
    for child in children.iter().skip(1) {
        if let Node::List(_) = child {
            match child.head()? {
                "condition" => conditions += 1,
                "constraint" => constraints += 1,
                "layer" => layers += 1,
                _ => return None,
            }
        }
    }
    if conditions != 1 || constraints != 1 || layers > 1 {
        return None;
    }
    let layer = match node.find("layer") {
        Some(l) => {
            let name = l.arg(0)?;
            if l.arg(1).is_some() || name.is_empty() {
                return None;
            }
            Some(name.to_string())
        }
        None => None,
    };
    let cond = node.find("condition")?.arg(0)?.trim();
    let rest = cond.strip_prefix("A.intersectsArea('")?;
    let (area, rest) = rest.split_once("')")?;
    let rest = rest.trim_start().strip_prefix("&&")?.trim_start();
    let rest = rest.strip_prefix("A.NetName != '")?;
    let (net, rest) = rest.split_once('\'')?;
    let expected = format!("{}{id}", crate::pcb::KEEPOUT_AREA_PREFIX);
    if net.is_empty() || !rest.trim().is_empty() || area != expected {
        return None;
    }
    let c = node.find("constraint")?;
    if c.arg(0)? != "disallow" {
        return None;
    }
    let Node::List(items) = c else { return None };
    let mut tokens = vec![];
    for item in items.iter().skip(2) {
        match item {
            Node::Atom(t) => tokens.push(t.as_str()),
            _ => return None,
        }
    }
    let kinds = disallowed_kinds(&tokens)?;
    Some(KeepoutRule { index, area: area.to_string(), net: net.to_string(), kinds, layer })
}

/// The exporter-shaped keepout custom rules of a `.kicad_dru` text.
pub(crate) fn keepout_rules(text: Option<&str>) -> KeepoutRules {
    let mut out = KeepoutRules::default();
    let Some(text) = text else { return out };
    let Ok(doc) = Doc::parse_many(text) else { return out };
    let roots: Vec<Node> = doc.roots().map(|r| r.to_node()).collect();
    for (i, r) in roots.iter().filter(|r| r.head() == Some("rule")).enumerate() {
        if let Some(rule) = keepout_rule(r, i) {
            out.rules.insert(rule.area.clone(), rule);
        }
    }
    out
}

/// The custom rules a board's net-specific keepouts need, appended to `text`.
fn keepout_rules_for(b: &Board, names: &HashMap<String, String>, text: &mut String, warnings: &mut Vec<String>) {
    let lm = LayerMap::new(b);
    for it in &b.items {
        let Kind::Region { layer, kind: RegionKind::KeepOut, .. } = &it.kind else { continue };
        let Some(net_id) = it.net else { continue };
        let kept = lm.kept_out(None, it.id, RegionKind::KeepOut);
        let tokens = kept_tokens(kept);
        if tokens.is_empty() {
            continue;
        }
        let Some(raw) = b.net_name(net_id) else {
            warnings.push(format!("keepout {} lets a net through that is not on the board, so it is written as a keepout for every net", it.id.0));
            continue;
        };
        let net_name = names.get(raw).cloned().unwrap_or_else(|| raw.to_string());
        if !crate::pcb::keepout_rule_net_ok(&net_name) {
            warnings.push(format!("keepout {} lets net `{net_name}` through, whose name a KiCad custom rule cannot match safely, so it is written as a keepout for every net", it.id.0));
            continue;
        }
        if kept.iter().any(|k| matches!(k, KeptOut::SmdPad | KeptOut::ThroughPad)) && !(kept.contains(&KeptOut::SmdPad) && kept.contains(&KeptOut::ThroughPad)) {
            warnings.push(format!("keepout {} keeps out only one kind of pad, which KiCad's custom rules cannot tell apart; KiCad keeps out every pad there", it.id.0));
        }
        let area = crate::pcb::keepout_area_name(it.id);
        let rule_name = crate::pcb::keepout_rule_name(it.id);
        text.push_str(&format!("(rule \"{}\"\n", quote(&rule_name)));
        if (*layer).is_copper() && *layer != Layer::MultiLayer {
            text.push_str(&format!("\t(layer \"{}\")\n", lm.name(*layer, false)));
        }
        let cond = format!("A.intersectsArea('{}') && A.NetName != '{}'", condition_name(&area), condition_name(&net_name));
        text.push_str(&format!("\t(condition \"{}\")\n", cond.replace('\\', "\\\\").replace('"', "\\\"")));
        text.push_str(&format!("\t(constraint disallow {})\n)\n", tokens.join(" ")));
    }
    let mut named: HashSet<String> = HashSet::new();
    for c in &b.components {
        for it in &c.footprint.items {
            if it.net.is_some() && matches!(&it.kind, Kind::Region { kind: RegionKind::KeepOut, .. }) && named.insert(c.designator.clone()) {
                warnings.push(format!("the keepout of {} has a net exception, which KiCad's board files cannot hold inside a footprint, so it keeps out every net there", c.designator));
            }
        }
    }
}

/// Rule kinds carried elsewhere in the export (net classes, project minimums, zones, board setup).
fn carried_elsewhere(k: &RuleKind) -> bool {
    matches!(k, RuleKind::PolygonConnect | RuleKind::SolderMaskExpansion | RuleKind::PasteMaskExpansion)
}

fn layer_name(altium: &str, b: &Board) -> Option<String> {
    let key = altium.to_lowercase().replace(' ', "");
    match key.as_str() {
        "toplayer" => return Some("F.Cu".into()),
        "bottomlayer" => return Some("B.Cu".into()),
        _ => {}
    }
    let _ = b;
    None
}

/// A name in a single-quoted condition: KiCad has no escape there, and `?` matches any one character.
pub(crate) fn condition_name(name: &str) -> String {
    name.replace(['\'', '"'], "?")
}

/// One side of a scope as a KiCad condition on `who` (`A` or `B`), or why not. None is everything.
fn scope(src: &str, who: &str, b: &Board, names: &HashMap<String, String>) -> Result<Option<String>, String> {
    let query = Query::parse(src).map_err(|e| format!("scope `{src}`: {e}"))?;
    said(&query.expr, who, b, names).map_err(|what| format!("{what} in scope `{src}` has no KiCad condition"))
}

/// [`scope`] for a part of one. The error names what KiCad has no words for.
fn said(e: &Expr, who: &str, b: &Board, names: &HashMap<String, String>) -> Result<Option<String>, String> {
    // KiCad reads `${` as a variable, which nothing undoes.
    let is = |what: &str, value: &str| match value.contains("${") {
        true => Err(format!("the name `{value}`")),
        false => Ok(Some(format!("{who}.{what} == '{}'", condition_name(value)))),
    };
    match e {
        Expr::Const(true) | Expr::Call(Func::All, _) => Ok(None),
        Expr::Call(Func::InNetClass, a) if a.len() == 1 => is("NetClass", &a[0]),
        Expr::Call(Func::InNet, a) if a.len() == 1 => is("NetName", names.get(&a[0]).unwrap_or(&a[0])),
        Expr::Call(Func::OnLayer, a) if a.len() == 1 => is("Layer", &layer_name(&a[0], b).ok_or_else(|| format!("layer `{}`", a[0]))?),
        Expr::Call(Func::IsVia, _) => is("Type", "Via"),
        Expr::Call(Func::IsPad, _) => is("Type", "Pad"),
        Expr::Call(Func::IsTrack, _) => is("Type", "Track"),
        Expr::Call(Func::InPolygon, a) if a.is_empty() => is("Type", "Zone"),
        // KiCad's tracks are arcs too, so what is not a track here may be one there. To KiCad a via is on
        // the top layer only, so a rule for what is not there would pass it by.
        Expr::Not(x) if matches!(**x, Expr::Call(ref f, _) if !matches!(f, Func::IsTrack | Func::OnLayer)) => {
            Ok(Some(said(x, who, b, names)?.ok_or("`not All`")?.replacen(" == ", " != ", 1)))
        }
        Expr::And(x, y) => Ok(match (said(x, who, b, names)?, said(y, who, b, names)?) {
            (Some(x), Some(y)) => Some(format!("{x} && {y}")),
            (x, y) => x.or(y),
        }),
        Expr::Or(x, y) => Ok(match (said(x, who, b, names)?, said(y, who, b, names)?) {
            (Some(x), Some(y)) => Some(format!("({x} || {y})")),
            _ => None,
        }),
        Expr::Call(f, _) => Err(format!("`{f:?}`")),
        Expr::Unsupported(what) => Err(format!("`{what}`")),
        Expr::Cmp(what, ..) => Err(format!("a comparison of `{what}`")),
        Expr::Not(_) => Err("this `not`".into()),
        Expr::Const(false) | Expr::Xor(..) => Err("`xor`".into()),
    }
}

/// The conditions of both sides of a rule's scope, or why KiCad has none for it.
fn conditions(r: &Rule, b: &Board, names: &HashMap<String, String>) -> Result<Vec<String>, String> {
    let one = scope(r.scope1(), "A", b, names)?;
    let two = if r.kind().is_binary() { scope(r.scope2(), "B", b, names)? } else { None };
    Ok([one, two].into_iter().flatten().collect())
}

/// Whether [`build`] can say this rule in KiCad's words.
pub(crate) fn has_words_for(r: &Rule, b: &Board, names: &HashMap<String, String>) -> bool {
    constraints(r, b).is_some() && conditions(r, b, names).is_ok()
}

fn len(r: &Rule, key: &str) -> Option<f64> {
    r.length(key).map(|l| mm(l.0))
}

/// The `(constraint ...)` clauses a rule maps to, or None when its kind has no equivalent.
fn constraints(r: &Rule, b: &Board) -> Option<Vec<String>> {
    let c = |name: &str, parts: &[(&str, Option<f64>)]| {
        let inner: Vec<String> = parts.iter().filter_map(|(k, v)| v.map(|v| format!("({k} {v}mm)"))).collect();
        (!inner.is_empty()).then(|| format!("(constraint {name} {})", inner.join(" ")))
    };
    let list: Vec<Option<String>> = match r.kind() {
        // A bare hole is kept from copper as far as copper is; KiCad asks another constraint for it.
        RuleKind::Clearance => ["clearance", "hole_clearance"].iter().map(|k| c(k, &[("min", len(r, "GAP"))])).collect(),
        RuleKind::Width => vec![c("track_width", &[("min", len(r, "MINLIMIT")), ("opt", len(r, "PREFEREDWIDTH")), ("max", len(r, "MAXLIMIT"))])],
        RuleKind::RoutingVias => vec![
            c("via_diameter", &[("min", len(r, "MINWIDTH")), ("max", len(r, "MAXWIDTH"))]),
            c("hole_size", &[("min", len(r, "MINHOLEWIDTH")), ("max", len(r, "MAXHOLEWIDTH"))]),
        ],
        RuleKind::HoleSize => vec![c("hole_size", &[("min", len(r, "MINLIMIT")), ("max", len(r, "MAXLIMIT"))])],
        RuleKind::MinimumAnnularRing => vec![c("annular_width", &[("min", r.length("MINIMUMRING").map(|l| mm(crate::pro::ring_limit(b, l.0))))])],
        RuleKind::HoleToHoleClearance => vec![c("hole_to_hole", &[("min", len(r, "GAP"))])],
        RuleKind::SilkToSilkClearance => vec![c("silk_clearance", &[("min", len(r, "SILKTOSILKCLEARANCE"))])],
        RuleKind::BoardOutlineClearance => vec![c("edge_clearance", &[("min", len(r, "GAP"))])],
        _ => return None,
    };
    let v: Vec<String> = list.into_iter().flatten().collect();
    (!v.is_empty()).then_some(v)
}

fn quote(s: &str) -> String {
    s.replace('"', "'")
}

pub fn build(b: &Board, names: &HashMap<String, String>) -> Dru {
    let mut text = String::from("(version 1)\n");
    let mut unmapped = vec![];
    let mut warnings = vec![];
    // KiCad checks the last rule in the file first and stops at the first that matches, so the
    // rule that wins here (priority 1, and the first of a tie) goes last.
    let mut rules: Vec<&Rule> = b.rules.iter().filter(|r| r.enabled()).collect();
    rules.sort_by_key(|r| r.priority());
    let mut written: Vec<RuleKind> = vec![];
    for r in rules.into_iter().rev() {
        let kind = r.kind();
        if carried_elsewhere(&kind) {
            continue;
        }
        let name = if r.name().is_empty() { kind.name().to_string() } else { r.name().to_string() };
        let Some(cs) = constraints(r, b) else {
            unmapped.push(format!("{name} ({}): no KiCad rule of this kind", kind.name()));
            continue;
        };
        let cond = match conditions(r, b, names) {
            Ok(cond) => cond,
            Err(e) => {
                unmapped.push(format!("{name} ({}): {e}", kind.name()));
                continue;
            }
        };
        // A board-wide clearance, width or via size is the project default already (net class),
        // unless it outranks a narrower rule, which KiCad would otherwise let win.
        if cond.is_empty() && !written.contains(&kind) && matches!(kind, RuleKind::Clearance | RuleKind::Width | RuleKind::RoutingVias) {
            continue;
        }
        text.push_str(&format!("(rule \"{}\"\n", quote(&name)));
        if !cond.is_empty() {
            let cond = cond.join(" && ").replace('\\', "\\\\").replace('"', "\\\"");
            text.push_str(&format!("\t(condition \"{cond}\")\n"));
        }
        for c in cs {
            text.push_str(&format!("\t{c}\n"));
        }
        text.push_str(")\n");
        written.push(kind);
    }
    keepout_rules_for(b, names, &mut text, &mut warnings);
    Dru { text, unmapped, warnings }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_in_a_scope_name_become_wildcards() {
        let b = Board::default();
        let empty = HashMap::new();
        let at = |src: &str, names: &HashMap<String, String>| scope(src, "A", &b, names).unwrap();
        assert_eq!(at("InNet('Net-(U1-Q'')')", &empty).as_deref(), Some("A.NetName == 'Net-(U1-Q?)'"));
        assert_eq!(at("InNetClass('High''\"Speed')", &empty).as_deref(), Some("A.NetClass == 'High??Speed'"));
        assert_eq!(at("InNet('SIG')", &empty).as_deref(), Some("A.NetName == 'SIG'"));
        let renamed = HashMap::from([("Q".to_string(), "Net-(U1-Q')".to_string())]);
        assert_eq!(at("InNet('Q')", &renamed).as_deref(), Some("A.NetName == 'Net-(U1-Q?)'"));
    }

    #[test]
    fn scopes_with_or_not_and_pours_are_said() {
        let at = |src: &str| scope(src, "B", &Board::default(), &HashMap::new());
        assert_eq!(at("(InNetClass('Fast') or InNetClass('Power')) and iswire").unwrap().as_deref(), Some("(B.NetClass == 'Fast' || B.NetClass == 'Power') && B.Type == 'Track'"));
        assert_eq!(at("not InNetClass('a and b')").unwrap().as_deref(), Some("B.NetClass != 'a and b'"));
        assert_eq!(at("inPoly").unwrap().as_deref(), Some("B.Type == 'Zone'"));
        assert_eq!(at("IsVia or All").unwrap(), None);
        for no in ["not IsTrack", "not OnLayer('Top Layer')", "IsVia and not OnLayer('Bottom Layer')", "not (IsVia or IsPad)", "not All", "InRoom('R')", "IsVia xor IsPad", "InNet('A"] {
            assert!(at(no).is_err(), "{no}");
        }
    }
}
