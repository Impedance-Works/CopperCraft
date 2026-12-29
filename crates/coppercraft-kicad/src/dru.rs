//! Design rules as KiCad custom rules (`.kicad_dru`). Altium scopes translate when they use the
//! simple forms (`InNet`, `InNetClass`, `IsVia`, `IsPad`, `IsTrack`, `OnLayer`, joined by `and`);
//! a rule that cannot be written is returned in `unmapped`, never dropped silently.

use crate::util::mm;
use coppercraft_model::pcb::{Board, Rule, RuleKind};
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
fn condition_name(name: &str) -> String {
    name.replace(['\'', '"'], "?")
}

/// One side of a scope as a KiCad condition on `who` (`A` or `B`), or why not.
fn scope(src: &str, who: &str, b: &Board, names: &HashMap<String, String>) -> Result<Option<String>, String> {
    let s = src.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("all") {
        return Ok(None);
    }
    let mut parts = vec![];
    for atom in s.split(" and ").flat_map(|p| p.split(" And ")).flat_map(|p| p.split(" AND ")) {
        let a = atom.trim();
        let lower = a.to_lowercase();
        let arg = || a.split_once('(').and_then(|(_, r)| r.rsplit_once(')')).map(|(x, _)| x.trim().trim_matches('\'').to_string());
        parts.push(match lower.as_str() {
            l if l.starts_with("innetclass(") => format!("{who}.NetClass == '{}'", condition_name(&arg().ok_or("bad InNetClass")?)),
            l if l.starts_with("innet(") => {
                let net = arg().ok_or("bad InNet")?;
                let net = names.get(&net).cloned().unwrap_or(net);
                format!("{who}.NetName == '{}'", condition_name(&net))
            }
            "isvia" => format!("{who}.Type == 'Via'"),
            "ispad" => format!("{who}.Type == 'Pad'"),
            "istrack" => format!("{who}.Type == 'Track'"),
            l if l.starts_with("onlayer(") => format!("{who}.Layer == '{}'", layer_name(&arg().ok_or("bad OnLayer")?, b).ok_or_else(|| format!("layer in `{a}` has no KiCad name"))?),
            _ => return Err(format!("scope `{a}` has no KiCad condition")),
        });
    }
    Ok(Some(parts.join(" && ")))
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
        RuleKind::Clearance => vec![c("clearance", &[("min", len(r, "GAP"))])],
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
        let (a, bb) = match (scope(r.scope1(), "A", b, names), if kind.is_binary() { scope(r.scope2(), "B", b, names) } else { Ok(None) }) {
            (Ok(a), Ok(bb)) => (a, bb),
            (Err(e), _) | (_, Err(e)) => {
                unmapped.push(format!("{name} ({}): {e}", kind.name()));
                continue;
            }
        };
        let cond: Vec<String> = [a, bb].into_iter().flatten().collect();
        // A board-wide clearance, width or via size is the project default already (net class),
        // unless it outranks a narrower rule, which KiCad would otherwise let win.
        if cond.is_empty() && !written.contains(&kind) && matches!(kind, RuleKind::Clearance | RuleKind::Width | RuleKind::RoutingVias) {
            continue;
        }
        text.push_str(&format!("(rule \"{}\"\n", quote(&name)));
        if !cond.is_empty() {
            text.push_str(&format!("\t(condition \"{}\")\n", cond.join(" && ")));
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
        assert_eq!(at("InNet(Net-(U1-Q'))", &empty).as_deref(), Some("A.NetName == 'Net-(U1-Q?)'"));
        assert_eq!(at("InNetClass(High'\"Speed)", &empty).as_deref(), Some("A.NetClass == 'High??Speed'"));
        assert_eq!(at("InNet(SIG)", &empty).as_deref(), Some("A.NetName == 'SIG'"));
        let renamed = HashMap::from([("Q".to_string(), "Net-(U1-Q')".to_string())]);
        assert_eq!(at("InNet(Q)", &renamed).as_deref(), Some("A.NetName == 'Net-(U1-Q?)'"));
    }
}
