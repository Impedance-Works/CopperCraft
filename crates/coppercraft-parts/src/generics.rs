//! The generic parts: one entry for each kind of part, over the library parts that its packages
//! and pinouts place. `generics.txt` holds the list.

mod diodes;
mod parts;
#[cfg(test)]
mod tests;

pub(crate) use parts::all as parts;
pub use parts::later;

use std::collections::HashMap;
use std::sync::OnceLock;

/// A kind of part a person asks for by name, such as a resistor or an NPN transistor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Generic {
    pub kind: String,
    pub name: String,
    pub words: Vec<String>,
    pub choices: Vec<Choice>,
    /// The part to place when the pinout is left for later, if the table gives one.
    pub later: Option<String>,
}

/// One package and pinout of a generic part, and the library part it places.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub package: String,
    pub part: String,
    /// Parts this choice used to place. Saved projects hold them, so they still count as this choice.
    pub older: Vec<String>,
    /// Empty when the package has only one pinout and the line names none.
    pub pinout: String,
    /// Empty when the line names no datasheet.
    pub source: String,
}

struct Table {
    generics: Vec<Generic>,
    by_name: HashMap<String, usize>,
    by_part: HashMap<String, (usize, Option<usize>)>,
}

fn table() -> &'static Table {
    static CACHE: OnceLock<Table> = OnceLock::new();
    CACHE.get_or_init(|| parse(include_str!("generics.txt")))
}

/// `parts` is the part to place, then any older ids of the same choice.
fn choice(package: &str, parts: &str, pinout: &str, source: &str) -> Choice {
    let mut ids = parts.split(',').map(|s| s.trim().to_string());
    Choice { package: package.into(), part: ids.next().unwrap_or_default(), older: ids.collect(), pinout: pinout.into(), source: source.into() }
}

fn parse(text: &str) -> Table {
    let mut generics: Vec<Generic> = vec![];
    let mut kind = String::new();
    let mut current: Option<usize> = None;
    for (i, raw) in text.lines().enumerate() {
        let n = i + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[') {
            let Some(name) = inner.strip_suffix(']').map(str::trim).filter(|s| !s.is_empty()) else {
                panic!("generics.txt line {n}: cannot read `{raw}`");
            };
            kind = name.to_string();
            current = None;
            continue;
        }
        if kind.is_empty() {
            panic!("generics.txt line {n}: no [Kind] above `{raw}`");
        }
        if line.contains('|') {
            let Some(at) = current else { panic!("generics.txt line {n}: choice before a part name") };
            let fields: Vec<&str> = line.split('|').map(str::trim).collect();
            let g = &mut generics[at];
            match fields.as_slice() {
                [package, part] if !package.is_empty() && !part.is_empty() => {
                    if package.eq_ignore_ascii_case("later") {
                        if g.later.is_some() {
                            panic!("generics.txt line {n}: more than one later line");
                        }
                        g.later = Some(part.to_string());
                    } else {
                        g.choices.push(choice(package, part, "", ""));
                    }
                }
                [package, part, pinout, source] if !package.is_empty() && !part.is_empty() => {
                    g.choices.push(choice(package, part, pinout, source));
                }
                _ => panic!("generics.txt line {n}: cannot read `{raw}`"),
            }
        } else {
            let (name, words) = line.split_once(';').map_or((line, ""), |(a, b)| (a.trim(), b.trim()));
            if name.is_empty() {
                panic!("generics.txt line {n}: cannot read `{raw}`");
            }
            generics.push(Generic {
                kind: kind.clone(),
                name: name.to_string(),
                words: words.split_whitespace().map(str::to_string).collect(),
                choices: vec![],
                later: None,
            });
            current = Some(generics.len() - 1);
        }
    }
    let mut by_name = HashMap::new();
    let mut by_part = HashMap::new();
    for (i, g) in generics.iter().enumerate() {
        by_name.entry(g.name.to_lowercase()).or_insert(i);
        for (j, c) in g.choices.iter().enumerate() {
            for id in std::iter::once(&c.part).chain(&c.older) {
                by_part.entry(id.to_lowercase()).or_insert((i, Some(j)));
            }
        }
        if let Some(id) = &g.later {
            by_part.entry(id.to_lowercase()).or_insert((i, None));
        }
    }
    Table { generics, by_name, by_part }
}

/// Every generic part, in table order.
pub fn all() -> &'static [Generic] {
    &table().generics
}

/// The generic part named `name`, ignoring case.
pub fn by_name(name: &str) -> Option<&'static Generic> {
    let t = table();
    t.by_name.get(&name.to_lowercase()).map(|&i| &t.generics[i])
}

/// The generic part that library part `id` belongs to, ignoring case, and the choice it is; a
/// choose-later part gives the generic and no choice.
pub fn of_part(id: &str) -> Option<(&'static Generic, Option<&'static Choice>)> {
    let t = table();
    let &(g, c) = t.by_part.get(&id.to_lowercase())?;
    let generic = &t.generics[g];
    Some((generic, c.map(|j| &generic.choices[j])))
}

/// What kind of transistor `part` is, read from its symbol: the generic whose drawing and pin names
/// it has ("N-channel MOSFET"), or "FET" when only its pins say so (gate, drain and source).
pub fn transistor_kind(part: &crate::Part) -> Option<&'static str> {
    if part.category() != "Transistor" {
        return None;
    }
    let names = |p: &crate::Part| p.symbol.pins.iter().map(|q| q.name.to_ascii_uppercase()).collect::<Vec<_>>();
    let pins = names(part);
    let same = later().iter().find(|l| l.prefix == "Q" && l.symbol.shapes == part.symbol.shapes && names(l) == pins);
    let fet = || ["G", "D", "S"].iter().all(|n| pins.iter().any(|p| p == n)).then_some("FET");
    same.and_then(|l| of_part(&l.id)).map(|(g, _)| g.name.as_str()).or_else(fet)
}

/// A plain single-value part: no MPN, and an id of `RES-`, `CAP-` or `LED-` then a size and a
/// value, such as `RES-1210-10k`. It still loads and places by id, and shows under All libraries,
/// but the Generic parts view does not list it on its own.
pub fn is_single_value(part: &crate::Part) -> bool {
    if !part.mpn.trim().is_empty() {
        return false;
    }
    let rest = ["RES-", "CAP-", "LED-"].into_iter().find_map(|p| part.id.strip_prefix(p));
    let Some((size, value)) = rest.and_then(|r| r.split_once('-')) else { return false };
    !size.is_empty() && size.chars().all(|c| c.is_ascii_digit()) && !value.is_empty()
}

fn searchable(g: &Generic) -> String {
    let mut s = format!("{} {} {}", g.name, g.kind, g.words.join(" ")).to_lowercase();
    for c in &g.choices {
        s.push(' ');
        s.push_str(&c.package.to_lowercase());
        s.push(' ');
        s.push_str(&c.part.to_lowercase());
        for id in &c.older {
            s.push(' ');
            s.push_str(&id.to_lowercase());
        }
    }
    if let Some(l) = &g.later {
        s.push(' ');
        s.push_str(&l.to_lowercase());
    }
    s
}

/// The generic parts where every word of `query` is found in the name, kind, search words, a
/// package or a part id, ignoring case. Matches in the name come first, each group in table order.
/// An empty query gives every generic part.
pub fn search(query: &str) -> Vec<&'static Generic> {
    let words: Vec<String> = query.to_lowercase().split_whitespace().map(str::to_string).collect();
    let (mut named, mut rest) = (vec![], vec![]);
    for g in all() {
        let name = g.name.to_lowercase();
        let hay = searchable(g);
        if words.iter().all(|w| hay.contains(w.as_str())) {
            if words.iter().all(|w| name.contains(w.as_str())) { named.push(g) } else { rest.push(g) }
        }
    }
    named.extend(rest);
    named
}

fn compact(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).flat_map(|c| c.to_lowercase()).collect()
}

fn leading(package: &str, query: &str) -> bool {
    let q: Vec<char> = compact(query).chars().collect();
    if q.is_empty() {
        return false;
    }
    let chars: Vec<char> = package.chars().flat_map(|c| c.to_lowercase()).collect();
    let (mut qi, mut i) = (0, 0);
    while i < chars.len() && qi < q.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        if chars[i] != q[qi] {
            return false;
        }
        qi += 1;
        i += 1;
    }
    qi == q.len() && matches!(chars.get(i), Some(' ' | '\t' | '\n' | '\r' | ',' | '(' | ')' | '[' | ']' | '{' | '}'))
}

/// Whether `package` is `query`, ignoring case and spaces, or starts with it at a boundary.
pub fn package_matches(package: &str, query: &str) -> bool {
    compact(package) == compact(query) || leading(package, query)
}

fn pinout_key(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace() && *c != ',').flat_map(|c| c.to_lowercase()).collect()
}

fn options(items: &[String]) -> String {
    let shown = items.iter().take(12).map(|s| format!("`{s}`")).collect::<Vec<_>>().join(", ");
    if items.len() > 12 { format!("{shown} (and {} more)", items.len() - 12) } else { shown }
}

/// The library part to place for `package` and `pinout`, or a sentence saying what to choose.
/// A package with more than one pinout needs the pinout; never one picked for the user.
pub fn choose<'a>(generic: &'a Generic, package: &str, pinout: &str) -> Result<&'a Choice, String> {
    let name = &generic.name;
    let mut groups: Vec<(&str, Vec<&Choice>)> = vec![];
    for c in &generic.choices {
        match groups.iter_mut().find(|(p, _)| *p == c.package.as_str()) {
            Some((_, lines)) => lines.push(c),
            None => groups.push((c.package.as_str(), vec![c])),
        }
    }
    let all_packages: Vec<String> = groups.iter().map(|(p, _)| (*p).to_string()).collect();
    if package.trim().is_empty() {
        return Err(format!("{name}: say which package you want; choose one of: {}", options(&all_packages)));
    }
    let exact: Vec<_> = groups.iter().filter(|(p, _)| compact(p) == compact(package)).collect();
    let matched: Vec<_> = if exact.is_empty() { groups.iter().filter(|(p, _)| leading(p, package)).collect() } else { exact };
    if matched.is_empty() {
        return Err(format!("{name} has no package `{}`; choose one of: {}", package.trim(), options(&all_packages)));
    }
    if matched.len() > 1 {
        let packages: Vec<String> = matched.iter().map(|(p, _)| (*p).to_string()).collect();
        return Err(format!("{name}: `{}` could be more than one package; choose one of: {}", package.trim(), options(&packages)));
    }
    let (pkg, lines) = matched[0];
    let pinouts = |list: &[&Choice]| list.iter().map(|c| c.pinout.clone()).collect::<Vec<_>>();
    if lines.len() > 1 && pinout.trim().is_empty() {
        return Err(format!("{name} {pkg}: the pinout depends on the part you will buy; give the pinout: {}", options(&pinouts(lines))));
    }
    if pinout.trim().is_empty() {
        return Ok(lines[0]);
    }
    let key = pinout_key(pinout);
    let hits: Vec<&Choice> = lines.iter().copied().filter(|c| pinout_key(&c.pinout) == key).collect();
    if hits.is_empty() && lines.iter().all(|c| c.pinout.is_empty()) {
        return Err(format!("{name} {pkg} has one pinout, so there is none to choose: leave `pinout` out"));
    }
    match hits.as_slice() {
        [one] => Ok(one),
        [] => Err(format!("{name} {pkg}: no pinout `{}`; give one of: {}", pinout.trim(), options(&pinouts(lines)))),
        _ => Err(format!("{name} {pkg}: pinout `{}` fits more than one part; choose one of: {}", pinout.trim(), options(&pinouts(&hits)))),
    }
}
