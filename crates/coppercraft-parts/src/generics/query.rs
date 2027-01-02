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
        "Capacitor" | "Capacitor, polarised" => Some(Kind::Capacitance),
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
    // 4k7 and 0R005 are values, but 1n4148 and 2n7002 are diodes and transistors.
    let after = word.trim_end_matches(|c: char| !c.is_ascii_digit()).rsplit(|c: char| !c.is_ascii_digit()).next().map_or(0, str::len);
    let infix = word.trim_end_matches(|c: char| !c.is_ascii_digit()).contains(|c: char| c.is_alphabetic());
    let most = if matches!(kind, Kind::Resistance) { 3 } else { 2 };
    (!infix || after <= most) && mpn::parse_value(word, unit).is_some_and(|v| v.is_finite())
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
        Kind::Colour => mpn::is_led_colour(&lower[i]).then(|| tokens[i].to_string()),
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

fn number_word(w: &str) -> bool {
    !w.is_empty() && w.chars().all(|c| c.is_ascii_digit() || c == '.') && w.chars().any(|c| c.is_ascii_digit())
}

fn unit_word(w: &str) -> bool {
    let units = ['p', 'n', 'u', 'µ', 'm', 'r', 'R', 'k', 'K', 'M', 'f', 'F', 'h', 'H'];
    w.chars().count() <= 2
        && w.chars().next().is_some_and(|c| units.contains(&c))
        && w.chars().all(|c| units.contains(&c) || c == 'Ω')
}

/// Split `query` into words, joining a number and the unit after it: `10 k` reads as `10k`.
fn split_words(query: &str) -> Vec<String> {
    let mut out = vec![];
    let mut it = query.split_whitespace().peekable();
    while let Some(w) = it.next() {
        if number_word(w) && it.peek().is_some_and(|u| unit_word(u)) {
            out.push(format!("{w}{}", it.next().unwrap()));
        } else {
            out.push(w.to_string());
        }
    }
    out
}

fn rows_cols(query: &str) -> bool {
    let mut parts = query.split('x');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(r), Some(c), None) => !r.is_empty() && !c.is_empty() && r.chars().all(|ch| ch.is_ascii_digit()) && c.chars().all(|ch| ch.is_ascii_digit()),
        _ => false,
    }
}

fn package_hit(package: &str, query: &str) -> bool {
    if package_matches(package, query) {
        return true;
    }
    let q: String = query.chars().filter(|c| !c.is_whitespace()).flat_map(|c| c.to_lowercase()).collect();
    if !rows_cols(&q) {
        return false;
    }
    let p: String = package.chars().filter(|c| !c.is_whitespace()).flat_map(|c| c.to_lowercase()).collect();
    p.ends_with(&q)
}

fn has_word(hay: &str, word: &str) -> bool {
    if word.chars().count() != 1 {
        return hay.contains(word);
    }
    hay.match_indices(word).any(|(i, _)| {
        hay[..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric())
            && hay[i + word.len()..].chars().next().is_none_or(|c| !c.is_alphanumeric())
    })
}

/// What `query` names for `g`; nothing when it does not fit or names no package and no value.
pub fn named(g: &'static Generic, query: &str) -> Option<Found> {
    let words = split_words(query);
    let tokens: Vec<&str> = words.iter().map(String::as_str).collect();
    let lower: Vec<String> = words.iter().map(|t| t.to_lowercase()).collect();
    one(g, &tokens, &lower).filter(|f| f.package.is_some() || f.value.is_some())
}

fn one(g: &'static Generic, tokens: &[&str], lower: &[String]) -> Option<Found> {
    let hay = searchable(g);
    let packages = package_names(g);
    let mut package_candidates: Vec<&str> = vec![];
    let mut value: Option<String> = None;
    let mut real = false;
    for (i, w) in lower.iter().enumerate() {
        let hits: Vec<&str> = packages.iter().copied().filter(|p| package_hit(p, w)).collect();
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
        if has_word(&hay, w) {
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
    let words = split_words(query);
    let tokens: Vec<&str> = words.iter().map(String::as_str).collect();
    if tokens.is_empty() {
        return all().iter().map(|g| Found { generic: g, package: None, value: None }).collect();
    }
    let lower: Vec<String> = words.iter().map(|t| t.to_lowercase()).collect();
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
