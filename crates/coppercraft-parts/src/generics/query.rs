//! Reading a search into the package and value that it names for each kind of part.

use super::{Generic, all, compact, package_matches, searchable};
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

fn token_value(g: &Generic, kind: Kind, tokens: &[String], lower: &[String], i: usize) -> Option<String> {
    match kind {
        Kind::Colour => mpn::is_led_colour(&lower[i]).then(|| tokens[i].clone()),
        _ => {
            if !numeric_value(kind, &tokens[i]) {
                return None;
            }
            let bare = tokens[i].parse::<f64>().is_ok();
            if bare && !lower.iter().enumerate().any(|(j, w)| j != i && names(g, w)) {
                return None;
            }
            Some(tokens[i].clone())
        }
    }
}

fn number_word(w: &str) -> bool {
    !w.is_empty() && w.chars().all(|c| c.is_ascii_digit() || c == '.') && w.chars().any(|c| c.is_ascii_digit())
}

/// A unit of a value on its own, such as `k` or `nF`. `mm` is a length, not a value.
fn unit_word(w: &str) -> bool {
    let base = w.strip_prefix(['p', 'n', 'u', 'µ', 'm', 'k', 'K', 'M']).unwrap_or(w);
    !w.is_empty() && ["", "r", "R", "f", "F", "h", "H", "Ω"].contains(&base)
}

/// The words of `query`, with a number and the unit after it as one: `10 k` reads as `10k`.
fn joined(query: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for w in query.split_whitespace() {
        match out.last_mut() {
            Some(last) if number_word(last) && unit_word(w) => last.push_str(w),
            _ => out.push(w.to_string()),
        }
    }
    out
}

/// The ways to read `query`, best first: its words, and whether a single letter must be a word of
/// its own. `mosfet n` is the N-channel one, but the last letter can also be a name half typed.
fn readings(query: &str) -> Vec<(Vec<String>, bool)> {
    let (words, plain) = (joined(query), query.split_whitespace().map(str::to_string).collect());
    let mut out = vec![(words.clone(), false), (plain, false)];
    if words.len() > 1 {
        out.insert(0, (words, true));
    }
    out
}

/// Whether `query` is the rows and columns or the size of `package`: `2x5` of `2.54 mm, 2 x 5`.
fn rows_match(package: &str, query: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    query.split_once('x').is_some_and(|(r, c)| digits(r) && digits(c))
        && package.split(',').any(|p| compact(p).trim_end_matches("mm") == query)
}

/// Whether a word of `hay` starts with the letter `word`, or is just that when `whole`. Longer
/// words are found anywhere.
fn has_word(hay: &str, word: &str, whole: bool) -> bool {
    if word.chars().count() != 1 {
        return hay.contains(word);
    }
    hay.split(|c: char| !c.is_alphanumeric()).any(|w| if whole { w == word } else { w.starts_with(word) })
}

/// What `query` names for `g`; nothing when it does not fit or names no package and no value.
pub fn named(g: &'static Generic, query: &str) -> Option<Found> {
    readings(query).iter().find_map(|(words, whole)| one(g, words, *whole)).filter(|f| f.package.is_some() || f.value.is_some())
}

fn one(g: &'static Generic, tokens: &[String], whole: bool) -> Option<Found> {
    let lower: Vec<String> = tokens.iter().map(|t| t.to_lowercase()).collect();
    let hay = searchable(g);
    let packages = package_names(g);
    let mut package_candidates: Vec<&str> = vec![];
    let mut value: Option<String> = None;
    let mut real = false;
    for (i, w) in lower.iter().enumerate() {
        let hits: Vec<&str> = packages.iter().copied().filter(|p| package_matches(p, w) || rows_match(p, w)).collect();
        if !hits.is_empty() {
            real = true;
            if hits.len() == 1 && !package_candidates.contains(&hits[0]) {
                package_candidates.push(hits[0]);
            }
            continue;
        }
        if let Some(kind) = value_kind(g)
            && let Some(v) = token_value(g, kind, tokens, &lower, i)
        {
            value.get_or_insert(v);
            real = true;
            continue;
        }
        if has_word(&hay, w, whole) {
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
    if query.trim().is_empty() {
        return all().iter().map(|g| Found { generic: g, package: None, value: None }).collect();
    }
    let read = |(words, whole): &(Vec<String>, bool)| Some(fitting(words, *whole)).filter(|f| !f.is_empty());
    readings(query).iter().find_map(read).unwrap_or_default()
}

fn fitting(words: &[String], whole: bool) -> Vec<Found> {
    let in_name = |g: &Generic| words.iter().all(|w| g.name.to_lowercase().contains(&w.to_lowercase()));
    let (mut named, rest): (Vec<Found>, Vec<Found>) = all().iter().filter_map(|g| one(g, words, whole)).partition(|f| in_name(f.generic));
    named.extend(rest);
    named
}
