//! Design rules as KiCad custom rules (`.kicad_dru`). Altium scopes translate when they use the
//! simple forms (`InNet`, `InNetClass`, `IsVia`, `IsPad`, `IsTrack`, `InPoly`, `OnLayer`, joined by `and`, `or`, `not`);
//! a rule that cannot be written is returned in `unmapped`, never dropped silently.

use crate::util::mm;
use coppercraft_model::pcb::{Board, Rule, RuleKind};
use coppercraft_model::rules::query::{Expr, Func, Query};
use std::collections::HashMap;

pub struct Dru {
    pub text: String,
    /// Rules with no KiCad equivalent, each with the reason.
    pub unmapped: Vec<String>,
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
    Dru { text, unmapped }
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
