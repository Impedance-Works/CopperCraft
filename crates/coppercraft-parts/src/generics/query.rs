//! Reading a search into the package and value that it names for each kind of part.

use super::{Generic, all, package_matches, searchable};
use crate::mpn;

/// A generic part that fits a search, with the package and value the search names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub generic: &'static Generic,
    pub package: Option<String>,
    pub value: Option<String>,
}

#[derive(Clone, Copy)]
enum Kind {
    Resistance,
    Capacitance,
    Inductance,
    Colour,
}

fn value_kind(g: &Generic) -> Option<Kind> {
    match g.name.as_str() {
        "Resistor" => Some(Kind::Resistance),
        "Capacitor" => Some(Kind::Capacitance),
        "Inductor" => Some(Kind::Inductance),
        "LED" => Some(Kind::Colour),
        _ => None,
    }
}

fn package_names(g: &Generic) -> Vec<&str> {
    let mut out: Vec<&str> = vec![];
    for c in &g.choices {
        if !out.contains(&c.package.as_str()) {
            out.push(c.package.as_str());
        }
    }
    out
}

fn allowed_chars(kind: Kind, word: &str) -> bool {
    word.chars().all(|c| match kind {
        Kind::Resistance => c.is_ascii_digit() || c == '.' || matches!(c, 'r' | 'R' | 'k' | 'K' | 'm' | 'M' | 'Ω'),
        Kind::Capacitance => c.is_ascii_digit() || c == '.' || matches!(c, 'p' | 'n' | 'u' | 'µ' | 'm' | 'f' | 'F'),
        Kind::Inductance => c.is_ascii_digit() || c == '.' || matches!(c, 'n' | 'u' | 'µ' | 'm' | 'h' | 'H'),
        Kind::Colour => false,
    })
}

fn numeric_value(kind: Kind, word: &str) -> bool {
    if !allowed_chars(kind, word) {
        return false;
    }
    let unit = match kind {
        Kind::Resistance => 'r',
        Kind::Capacitance => 'f',
        Kind::Inductance => 'h',
        Kind::Colour => return false,
    };
    mpn::parse_value(word, unit).is_some_and(|v| v.is_finite())
}

fn names(g: &Generic, word: &str) -> bool {
    g.name.to_lowercase().contains(word)
        || g.kind.to_lowercase().contains(word)
        || g.words.iter().any(|w| w.to_lowercase().contains(word))
}

fn spec_word(word: &str) -> bool {
    if ["x7r", "x5r", "c0g", "np0", "y5v"].contains(&word) {
        return true;
    }
    let Some(num) = word.strip_suffix('%').or_else(|| word.strip_suffix('v')) else { return false };
    !num.is_empty() && num.parse::<f64>().is_ok()
}

fn token_value(g: &Generic, kind: Kind, tokens: &[&str], lower: &[String], i: usize) -> Option<String> {
    match kind {
        Kind::Colour => if mpn::is_led_colour(&lower[i]) { Some(tokens[i].to_string()) } else { None },
        _ => {
            if !numeric_value(kind, tokens[i]) {
                return None;
            }
            let bare = tokens[i].parse::<f64>().is_ok();
            if bare && !lower.iter().enumerate().any(|(j, w)| j != i && names(g, w)) {
                return None;
            }
            Some(tokens[i].to_string())
        }
    }
}

fn one(g: &'static Generic, tokens: &[&str], lower: &[String]) -> Option<Found> {
    let hay = searchable(g);
    let packages = package_names(g);
    let mut package_candidates: Vec<&str> = vec![];
    let mut value: Option<String> = None;
    let mut real = false;
    for (i, w) in lower.iter().enumerate() {
        let hits: Vec<&str> = packages.iter().copied().filter(|p| package_matches(p, w)).collect();
        if !hits.is_empty() {
            real = true;
            if hits.len() == 1 && !package_candidates.contains(&hits[0]) {
                package_candidates.push(hits[0]);
            }
            continue;
        }
        if let Some(kind) = value_kind(g)
            && let Some(v) = token_value(g, kind, tokens, lower, i)
        {
            value.get_or_insert(v);
            real = true;
            continue;
        }
        if hay.contains(w.as_str()) {
            real = true;
            continue;
        }
        if !spec_word(w) {
            return None;
        }
    }
    if !real {
        return None;
    }
    let package = if package_candidates.len() == 1 { Some(package_candidates[0].to_string()) } else { None };
    Some(Found { generic: g, package, value })
}

/// The generic parts that fit `query`, with the package and value it names for each, name matches
/// first and each group in table order. An empty query gives every generic part.
pub fn find(query: &str) -> Vec<Found> {
    let tokens: Vec<&str> = query.split_whitespace().collect();
    if tokens.is_empty() {
        return all().iter().map(|g| Found { generic: g, package: None, value: None }).collect();
    }
    let lower: Vec<String> = tokens.iter().map(|t| t.to_lowercase()).collect();
    let (mut named, mut rest) = (vec![], vec![]);
    for g in all() {
        let Some(found) = one(g, &tokens, &lower) else { continue };
        let name = g.name.to_lowercase();
        if lower.iter().all(|w| name.contains(w.as_str())) {
            named.push(found);
        } else {
            rest.push(found);
        }
    }
    named.extend(rest);
    named
}
