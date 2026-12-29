//! The text of KiCad's custom rules file (`.kicad_dru`), changed rule by rule: comments and rules
//! that are not read here keep their place and their bytes.

use super::form::{Atom, Entry, Held, Names, Values, What};
use crate::dru::condition_name;
use crate::sexpr::{Doc, Ref, fmt_num, node};
use crate::util::mm;
use coppercraft_model::pcb::RuleKind;
use std::ops::Range;

/// A rule of the file, or what is between two.
#[derive(Debug, Clone, PartialEq)]
struct Part {
    text: String,
    rule: Option<Of>,
}

/// Which rule a part is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Of {
    /// The one with this place among the rules of the file as it was.
    File(usize),
    /// One that is new.
    New(usize),
}

/// The text of a custom rules file.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Custom {
    parts: Vec<Part>,
}

/// The kinds of rule that KiCad's settings and custom rules have.
pub(super) const KINDS: [RuleKind; 15] = [
    RuleKind::Clearance, RuleKind::Width, RuleKind::RoutingVias, RuleKind::DiffPairsRouting, RuleKind::HoleSize, RuleKind::MinimumAnnularRing, RuleKind::HoleToHoleClearance,
    RuleKind::ComponentClearance, RuleKind::BoardOutlineClearance, RuleKind::SilkToSilkClearance, RuleKind::SilkToSolderMaskClearance, RuleKind::PolygonConnect,
    RuleKind::SolderMaskExpansion, RuleKind::MinimumSolderMaskSliver, RuleKind::PasteMaskExpansion,
];

/// KiCad's name for what a kind of rule limits, and our keys of its least, preferred and largest value.
pub(super) fn limits(kind: &RuleKind) -> Option<(&'static str, [&'static str; 3])> {
    Some(match kind {
        RuleKind::Clearance => ("clearance", ["GAP", "", ""]),
        RuleKind::Width => ("track_width", ["MINLIMIT", "PREFEREDWIDTH", "MAXLIMIT"]),
        RuleKind::RoutingVias => ("via_diameter", ["MINWIDTH", "WIDTH", "MAXWIDTH"]),
        RuleKind::HoleSize => ("hole_size", ["MINLIMIT", "", "MAXLIMIT"]),
        RuleKind::MinimumAnnularRing => ("annular_width", ["MINIMUMRING", "", ""]),
        RuleKind::HoleToHoleClearance => ("hole_to_hole", ["GAP", "", ""]),
        RuleKind::ComponentClearance => ("courtyard_clearance", ["GAP", "", ""]),
        RuleKind::BoardOutlineClearance => ("edge_clearance", ["GAP", "", ""]),
        // KiCad has one constraint for both.
        RuleKind::SilkToSilkClearance => ("silk_clearance", ["SILKTOSILKCLEARANCE", "", ""]),
        RuleKind::SilkToSolderMaskClearance => ("silk_clearance", ["MINSILKSCREENTOMASKGAP", "", ""]),
        _ => return None,
    })
}

const WORDS: [&str; 3] = ["min", "opt", "max"];

/// A length as our rules mean it: those in mil are off by a nanometre or two.
pub(super) fn tidy(nm: i64) -> f64 {
    let round = (nm + 5 * nm.signum()) / 10 * 10;
    mm(if round.abs_diff(nm) <= 2 { round } else { nm })
}

fn said(v: Option<&Held>) -> Option<String> {
    match v? {
        Held::Length(l) => Some(format!("{}mm", fmt_num(tidy(*l)))),
        Held::Text(_) => None,
    }
}

/// `text` with other words in some places of it.
fn splice(text: &str, mut edits: Vec<(Range<usize>, String)>) -> String {
    edits.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
    let mut out = text.to_string();
    edits.into_iter().for_each(|(r, new)| out.replace_range(r, &new));
    out
}

/// `r` with the white space before it.
fn led(text: &str, r: Range<usize>) -> Range<usize> {
    text[..r.start].trim_end().len()..r.end
}

/// The one rule that `doc` holds.
fn only(doc: &Doc) -> Option<Ref<'_>> {
    doc.roots().find(|r| r.head() == "rule")
}

/// Whether a constraint called `word` is part of the limit `what`: a clearance is one for holes too.
fn part_of(what: &str, word: &str) -> bool {
    word == what || what == "clearance" && word == "hole_clearance"
}

/// Whether a condition can hold this name: KiCad reads `${` as a variable, and `*` as any text.
pub(super) fn sayable(name: &str) -> bool {
    !name.contains("${") && !name.contains('*')
}

/// The condition `text` with other names where one of the `words` asks for a name.
fn requoted(text: &str, words: &[&str], new: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, from)) = rest.split_once('\'') {
        let Some((name, after)) = from.split_once('\'') else { break };
        let of = before.rsplit('.').next().unwrap_or("").trim_start().to_lowercase();
        let other = words.iter().any(|w| of.starts_with(w)).then(|| new(name)).flatten();
        out += &format!("{before}'{}'", other.as_deref().unwrap_or(name));
        rest = after;
    }
    out + rest
}

/// The condition `text` with the net class `old` called `new`.
fn reclassed(text: &str, old: &str, new: &str) -> String {
    let is = |n: &str| [old, &condition_name(old)].iter().any(|o| n.eq_ignore_ascii_case(o));
    requoted(text, &["netclass", "hasnetclass", "hasexactnetclass"], |n| is(n).then(|| new.to_string()))
}

/// Whether the condition of a rule names the net class `name`.
pub(super) fn names_class(rule: Ref, name: &str) -> bool {
    rule.find("condition").and_then(|c| c.children().nth(1)?.text().map(|t| reclassed(&t, name, "") != *t)).unwrap_or(false)
}

/// The test `a` of KiCad's object `who`.
fn test(who: &str, (what, is): &Atom, net: &dyn Fn(&str) -> String) -> Result<String, String> {
    let quoted = |s: &str| if s.contains("${") { Err(format!("KiCad would take the ${{ in the name {s} for a variable")) } else { Ok(format!("'{}'", condition_name(s))) };
    let exact = |s: &str| if s.contains(['*', '?']) { Err(format!("KiCad would take the name {s} for a pattern")) } else { quoted(s) };
    let by = if *is { "==" } else { "!=" };
    Ok(match what {
        What::Class(c) if *is => format!("{who}.hasNetclass({})", exact(c)?),
        What::ClassLike(c) if *is => format!("{who}.hasNetclass({})", quoted(c)?),
        What::Class(_) | What::ClassLike(_) => return Err("this version writes no KiCad rule for what is not in a net class".into()),
        What::Net(n) => format!("{who}.NetName {by} {}", exact(&net(n))?),
        What::NetLike(n) => format!("{who}.NetName {by} {}", quoted(n)?),
        What::Via => format!("{who}.Type {by} 'Via'"),
        What::Pad => format!("{who}.Type {by} 'Pad'"),
        What::Track => format!("{who}.Type {by} 'Track'"),
        What::Zone => format!("{who}.Type {by} 'Zone'"),
        What::Layer(_) => return Err("this version writes KiCad rules for one layer for track widths only".into()),
        What::Other(o) => return Err(format!("its scope has no like in KiCad's rules ({o})")),
    })
}

/// One of our rules as KiCad's custom rules, those that decide first in front, or why there is none.
/// `net` gives KiCad's name of a net, and `old` the rule it was, which can have a severity.
pub(super) fn written(rule: &[Entry], names: &Names, net: &dyn Fn(&str) -> String, old: Option<&str>) -> Result<Vec<String>, String> {
    let first = rule.first().ok_or("it has no scope")?;
    let (what, keys) = limits(&first.kind).filter(|(w, _)| *w != "silk_clearance").ok_or("KiCad's custom rules have no such kind of rule that this version writes")?;
    if !first.on() {
        return Err("it is off, and KiCad's rules are always on".into());
    }
    let mut limit: String = keys.iter().zip(WORDS).filter(|(k, _)| !k.is_empty()).filter_map(|(k, w)| Some(format!(" ({w} {})", said(first.values.get(*k))?))).collect();
    if limit.is_empty() {
        if keys[1..].iter().any(|k| !k.is_empty()) {
            return Err("it has none of the limits that KiCad's rules have".into());
        }
        limit = " (min 0mm)".into();
    }
    if first.kind == RuleKind::ComponentClearance && rule.iter().any(|e| e.scopes.iter().any(|s| !s.is_empty())) {
        return Err("KiCad's rule for it would not be read again for less than the whole board".into());
    }
    // The tests of each way it fits, with the layers that go with them.
    let mut ways: Vec<(Vec<String>, Vec<usize>)> = vec![];
    for e in rule {
        let layers: Vec<usize> = e.scopes[0].iter().filter_map(|a| if let (What::Layer(l), true) = a { Some(*l) } else { None }).collect();
        let layers = if e.kind == RuleKind::Width && layers.len() == 1 { layers } else { vec![] };
        let mut tests = vec![];
        for (who, scope) in ["A", "B"].iter().zip(&e.scopes) {
            for a in scope.iter().filter(|a| layers.is_empty() || !matches!(a.0, What::Layer(_))) {
                tests.push(test(who, a, net)?);
            }
        }
        match ways.iter_mut().find(|(t, l)| *t == tests && !l.is_empty() && !layers.is_empty()) {
            Some((_, l)) => l.extend(layers),
            None => ways.push((tests, layers)),
        }
    }
    let last = names.copper.len().saturating_sub(1);
    let on = |l: usize| format!("\n\t(layer \"{}\")", names.copper.get(l).map_or("", |c| &c.0));
    let severity = old.and_then(|o| { let doc = Doc::parse_many(o).ok()?; Some(format!("\n\t{}", only(&doc)?.find("severity")?.raw())) }).unwrap_or_default();
    let holes = if what == "clearance" { format!("\n\t(constraint hole_clearance{limit})") } else { String::new() };
    let one = |layer: &str, tests: &str| {
        let condition = if tests.is_empty() { String::new() } else { format!("\n\t{}", node("condition").str(tests).to_text().trim_end()) };
        format!("{}{layer}{severity}\n\t(constraint {what}{limit}){holes}{condition})", node("rule").str(&first.name).to_text().trim_end().trim_end_matches(')'))
    };
    // KiCad reads `||` and `&&` in one condition in an order that not all know.
    if ways.len() > 1 && ways.iter().all(|(t, l)| t.len() == 1 && l.is_empty()) {
        return Ok(vec![one("", &ways.iter().map(|w| &*w.0[0]).collect::<Vec<_>>().join(" || "))]);
    }
    Ok(ways.iter().flat_map(|(tests, layers)| {
        let tests = tests.join(" && ");
        let mut layers = layers.clone();
        layers.sort_unstable();
        match &layers[..] {
            [] => vec![one("", &tests)],
            [0, l] if *l == last && last > 1 => vec![one("\n\t(layer outer)", &tests)],
            l => l.iter().map(|l| one(&on(*l), &tests)).collect(),
        }
    }).collect())
}

impl Custom {
    pub fn read(text: &str) -> Result<Custom, String> {
        let doc = Doc::parse_many(text)?;
        let (mut parts, mut done) = (vec![], 0);
        for (i, r) in doc.roots().filter(|r| r.head() == "rule").enumerate() {
            let at = r.range();
            parts.push(Part { text: text[done..at.start].into(), rule: None });
            parts.push(Part { text: text[at.clone()].into(), rule: Some(Of::File(i)) });
            done = at.end;
        }
        parts.push(Part { text: text[done..].into(), rule: None });
        Ok(Custom { parts })
    }

    pub fn text(&self) -> String {
        self.parts.iter().map(|p| p.text.as_str()).collect()
    }

    /// The rules in the order of the file.
    pub fn rules(&self) -> Vec<Of> {
        self.parts.iter().filter_map(|p| p.rule).collect()
    }

    fn at(&self, of: Of) -> Option<usize> {
        self.parts.iter().position(|p| p.rule == Some(of))
    }

    pub fn raw(&self, of: Of) -> Option<&str> {
        self.at(of).map(|i| &*self.parts[i].text)
    }

    pub fn name_of(&self, of: Of) -> String {
        let doc = self.raw(of).and_then(|t| Doc::parse_many(t).ok());
        doc.and_then(|d| only(&d).map(|r| r.word(0).into_owned())).unwrap_or_default()
    }

    fn edit(&mut self, of: Of, f: impl Fn(&str, Ref) -> Vec<(Range<usize>, String)>) {
        let Some(i) = self.at(of) else { return };
        let Ok(doc) = Doc::parse_many(self.parts[i].text.clone()) else { return };
        let Some(rule) = only(&doc) else { return };
        self.parts[i].text = splice(doc.text(), f(doc.text(), rule));
    }

    /// Gives the limits of `kind` in a rule new values, where `was` and `now` say another one.
    pub fn limit(&mut self, of: Of, kind: &RuleKind, was: &Values, now: &Values) {
        let Some((what, keys)) = limits(kind) else { return };
        self.edit(of, |text, rule| {
            rule.find_all("constraint").filter(|c| part_of(what, &c.word(0))).flat_map(|c| keys.iter().zip(WORDS).filter(|(k, _)| !k.is_empty() && !super::form::unlike(&only_key(was, k), &only_key(now, k)).is_empty()).filter_map(move |(k, word)| {
                let new = said(now.get(*k)).or_else(|| (keys[1..] == ["", ""]).then(|| "0mm".into()));
                Some(match (c.find(word), new) {
                    (Some(old), Some(new)) => (old.children().nth(1)?.range(), new),
                    (Some(old), None) => (led(text, old.range()), String::new()),
                    (None, Some(new)) => (c.range().end - 1..c.range().end - 1, format!(" ({word} {new})")),
                    (None, None) => return None,
                })
            })).collect()
        });
    }

    /// Puts another text in the place of a rule, when `kind` is all that it limits. Else it is as it was.
    pub fn replace(&mut self, of: Of, kind: &RuleKind, text: &str) -> bool {
        let Some(at) = self.at(of) else { return false };
        let alone = Doc::parse_many(self.parts[at].text.clone()).is_ok_and(|d| only(&d).is_some_and(|r| limits(kind).is_some_and(|(what, _)| r.find_all("constraint").all(|c| part_of(what, &c.word(0))))));
        if alone {
            self.parts[at].text = text.into();
        }
        alone
    }

    /// Gives a rule another name.
    pub fn name(&mut self, of: Of, name: &str) {
        self.edit(of, |_, rule| rule.children().nth(1).map(|n| (n.range(), quoted(name))).into_iter().collect());
    }

    /// Takes the limit of `kind` out of a rule, and the rule with its last one.
    pub fn drop(&mut self, of: Of, kind: &RuleKind) {
        let Some((what, _)) = limits(kind) else { return };
        let Some(i) = self.at(of) else { return };
        let Ok(doc) = Doc::parse_many(self.parts[i].text.clone()) else { return };
        if only(&doc).is_some_and(|r| r.find_all("constraint").any(|c| !part_of(what, &c.word(0)))) {
            self.edit(of, |text, r| r.find_all("constraint").filter(|c| part_of(what, &c.word(0))).map(|c| (led(text, c.range()), String::new())).collect());
            return;
        }
        self.parts.remove(i);
        // Its line goes with it, but no comment before it.
        let before = &mut self.parts[i - 1].text;
        let line = before.rfind('\n').filter(|l| before[*l..].trim().is_empty());
        if let Some(l) = line {
            before.truncate(l);
        }
        if before.ends_with('\r') {
            before.pop();
        }
        let after = self.parts.remove(i).text;
        self.parts[i - 1].text += &after;
    }

    /// Whether a rule limits what a rule of `kind` does.
    pub fn limits(&self, of: Of, kind: &RuleKind) -> bool {
        let Some((what, _)) = limits(kind) else { return false };
        self.raw(of).and_then(|t| Doc::parse_many(t).ok()).is_some_and(|d| only(&d).is_some_and(|r| r.find_all("constraint").any(|c| part_of(what, &c.word(0)))))
    }

    /// The place in front of rule `of` and of the comments that are on the lines before it.
    fn in_front(&mut self, of: Of) -> Option<usize> {
        let at = self.at(of)?;
        let text = &self.parts[at.checked_sub(1)?].text;
        let mut cut = text.len();
        for line in text.split_inclusive('\n').rev() {
            let comment = line.trim_start().starts_with('#');
            if !comment && !(line.trim().is_empty() && !line.ends_with('\n')) {
                break;
            }
            cut -= line.len();
        }
        if !text[cut..].contains('#') {
            return Some(at);
        }
        let comments = self.parts[at - 1].text.split_off(cut);
        self.parts.insert(at, Part { text: comments, rule: None });
        Some(at)
    }

    /// Puts new rules, those that decide first in front, before what decides after them: `below`, or
    /// else in front of what is `above` them. The last rule of the file decides first, and the new
    /// ones decide after each of those that are `over` them.
    pub fn add(&mut self, rules: &[(Of, String)], below: Option<Of>, above: Option<Of>, over: &[Of]) {
        if self.parts.iter().all(|p| p.text.trim().is_empty()) {
            self.parts = vec![Part { text: "(version 1)\n".into(), rule: None }];
        }
        let line = if self.parts[0].text.contains("\r\n") { "\r\n" } else { "\n" };
        let new = rules.iter().rev().map(|(of, text)| (*of, text.replace('\n', line)));
        let top = over.iter().copied().filter_map(|o| Some((self.at(o)?, o))).min_by_key(|o| o.0).map(|o| o.1);
        let top = top.and_then(|t| self.in_front(t));
        let after = below.and_then(|b| self.at(b)).map(|i| i + 1).filter(|at| top.is_none_or(|t| *at <= t));
        let before = above.and_then(|a| self.at(a)).into_iter().chain(top).min();
        match (after, before) {
            (Some(at), _) => {
                let new: Vec<Part> = new.flat_map(|(of, text)| [Part { text: line.into(), rule: None }, Part { text, rule: Some(of) }]).collect();
                self.parts.splice(at..at, new);
            }
            (None, Some(at)) => {
                let new: Vec<Part> = new.flat_map(|(of, text)| [Part { text, rule: Some(of) }, Part { text: line.into(), rule: None }]).collect();
                self.parts.splice(at..at, new);
            }
            (None, None) => for (of, text) in new {
                let last = self.parts.last().is_none_or(|p| p.text.ends_with('\n') || p.text.is_empty() && self.parts.len() == 1);
                let gap = if last { String::new() } else { line.into() };
                self.parts.extend([Part { text: gap, rule: None }, Part { text, rule: Some(of) }, Part { text: line.into(), rule: None }]);
            },
        }
    }

    /// Puts these rules into this order, those that decide first in front, in the places they have.
    pub fn order(&mut self, rules: &[Of]) {
        let mut at: Vec<usize> = rules.iter().filter_map(|r| self.at(*r)).collect();
        at.sort_unstable();
        let new: Vec<Part> = rules.iter().rev().filter_map(|r| Some(self.parts[self.at(*r)?].clone())).collect();
        at.into_iter().zip(new).for_each(|(i, p)| self.parts[i] = p);
    }

    /// Gives the copper layers that a rule names their other KiCad names, all at once.
    pub fn relayer(&mut self, of: Of, names: &[(String, String)]) {
        let new = |n: &str| names.iter().find(|(old, _)| n.eq_ignore_ascii_case(old)).map(|(_, new)| new.clone());
        self.edit(of, |_, rule| {
            let mut out = vec![];
            if let Some(l) = rule.find("layer").and_then(|l| l.children().nth(1))
                && let Some(to) = l.text().and_then(|t| new(&t))
            {
                out.push((l.range(), if l.raw().starts_with('"') { quoted(&to) } else { to }));
            }
            if let Some(c) = rule.find("condition").and_then(|c| c.children().nth(1)) {
                let text = c.text().unwrap_or_default().into_owned();
                let to = requoted(&text, &["layer", "existsonlayer"], new);
                if to != text {
                    out.push((c.range(), quoted(&to)));
                }
            }
            out
        });
    }

    /// Calls the net class `old` by its `new` name in every condition. When a condition cannot hold
    /// that name, its text stays, and these are the rules with it.
    pub fn rename(&mut self, old: &str, new: &str) -> Vec<Of> {
        let mut left = vec![];
        for of in self.rules() {
            if !sayable(new) {
                if self.raw(of).and_then(|t| Doc::parse_many(t).ok()).is_some_and(|d| only(&d).is_some_and(|r| names_class(r, old))) {
                    left.push(of);
                }
                continue;
            }
            self.edit(of, |_, rule| {
                let Some(c) = rule.find("condition").and_then(|c| c.children().nth(1)) else { return vec![] };
                let text = c.text().unwrap_or_default().into_owned();
                let out = reclassed(&text, old, &condition_name(new));
                if out == text { vec![] } else { vec![(c.range(), quoted(&out))] }
            });
        }
        left
    }
}

fn quoted(s: &str) -> String {
    let one = node("x").str(s).to_text();
    one.trim().trim_start_matches("(x").trim_end_matches(')').trim().to_string()
}

fn only_key(v: &Values, k: &str) -> Values {
    v.get_key_value(k).map(|(k, v)| (k.clone(), v.clone())).into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::form::entries;
    use coppercraft_model::pcb::Rule;

    const FILE: &str = "(version 1)\n# first\n(rule \"a\"\n   (constraint track_width (min 0.10mm) (max 1mm))   # why\n   (condition \"A.NetClass == 'HV'\"))\n\n# second\n(rule b (constraint clearance (min 8mil)) (constraint hole_size (min 0.3mm)))\n";

    fn after(f: impl Fn(&mut Custom)) -> String {
        let mut c = Custom::read(FILE).unwrap();
        assert_eq!(c.text(), FILE);
        f(&mut c);
        Doc::parse_many(c.text()).unwrap();
        c.text()
    }

    fn values(v: &[(&str, i64)]) -> Values {
        v.iter().map(|(k, v)| (k.to_string(), Held::Length(*v))).collect()
    }

    #[test]
    fn only_the_rule_that_is_changed_differs() {
        let (was, now) = (values(&[("MINLIMIT", 100_000), ("MAXLIMIT", 1_000_000)]), values(&[("MINLIMIT", 100_001), ("PREFEREDWIDTH", 250_000)]));
        assert_eq!(after(|c| c.limit(Of::File(0), &RuleKind::Width, &was, &now)), FILE.replace("(min 0.10mm) (max 1mm)", "(min 0.10mm) (opt 0.25mm)"));
        assert_eq!(after(|c| c.limit(Of::File(1), &RuleKind::Clearance, &values(&[("GAP", 203_200)]), &values(&[]))), FILE.replace("8mil", "0mm"));
        assert_eq!(after(|c| c.name(Of::File(1), "b \"2\"")), FILE.replace("rule b", "rule \"b \\\"2\\\"\""));
        assert_eq!(after(|c| c.drop(Of::File(1), &RuleKind::Clearance)), FILE.replace(" (constraint clearance (min 8mil))", ""));
        assert_eq!(after(|c| c.drop(Of::File(0), &RuleKind::Width)), format!("(version 1)\n# first{}", &FILE[FILE.find("\n\n# second").unwrap()..]));
        assert_eq!(after(|c| { c.rename("hv", "New"); }), FILE.replace("'HV'", "'New'"));
        let b = "(rule b (constraint clearance (min 8mil)) (constraint hole_size (min 0.3mm)))";
        let a = &FILE[FILE.find("(rule \"a\"").unwrap()..FILE.find("\n\n# second").unwrap()];
        assert_eq!(after(|c| c.order(&[Of::File(0), Of::File(1)])), FILE.replace(a, "@").replace(b, a).replace('@', b));
        assert_eq!(after(|c| c.order(&[Of::File(1), Of::File(0)])), FILE);
        let new = [(Of::New(0), "(rule 0)".to_string()), (Of::New(1), "(rule 1)".to_string())];
        assert_eq!(after(|c| c.add(&new, Some(Of::File(1)), None, &[])), format!("{FILE}(rule 1)\n(rule 0)\n"));
        assert_eq!(after(|c| c.add(&new, None, Some(Of::File(1)), &[])), FILE.replace("(rule b", "(rule 1)\n(rule 0)\n(rule b"));
        assert_eq!(after(|c| c.add(&new, None, None, &[])), format!("{FILE}(rule 1)\n(rule 0)\n"));
        // Under a rule that stays on top, and above the comment that is on it.
        assert_eq!(after(|c| c.add(&new, None, None, &[Of::File(1)])), FILE.replace("# second", "(rule 1)\n(rule 0)\n# second"));
        assert_eq!(after(|c| c.add(&new, Some(Of::File(1)), None, &[Of::File(1)])), FILE.replace("# second", "(rule 1)\n(rule 0)\n# second"));
        let mut none = Custom::default();
        none.add(&new[..1], None, None, &[]);
        assert_eq!(none.text(), "(version 1)\n(rule 0)\n");
    }

    #[test]
    fn a_rule_is_written_as_kicad_has_it() {
        let names = Names { copper: ["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"].map(|l| (l.to_string(), l.to_string())).to_vec(), renamed: vec![] };
        let of = |kind: RuleKind, a: &str, b: &str, key: &str| {
            let mut r = Rule::new(kind, "r", 1);
            r.set_scope1(a);
            if r.kind().is_binary() { r.set_scope2(b) }
            r.set(key, "7.874mil");
            written(&entries([&r].into_iter(), &names), &names, &|n| format!("/{n}"), None).map(|v| v.join("\n"))
        };
        let gap = |a: &str, b: &str| of(RuleKind::Clearance, a, b, "GAP").map(|t| t.replace("\n\t(constraint hole_clearance (min 0.2mm))", ""));
        let rule = |text: &str| Ok(format!("(rule \"r\"{text})"));
        assert_eq!(gap("All", "All"), rule("\n\t(constraint clearance (min 0.2mm))"));
        assert_eq!(gap("InNetClass('HV') and not IsVia", "InNet('A')"), rule("\n\t(constraint clearance (min 0.2mm))\n\t(condition \"A.Type != 'Via' && A.hasNetclass('HV') && B.NetName == '/A'\")").map(|t| t.replace("A.Type != 'Via' && A.hasNetclass('HV')", "A.hasNetclass('HV') && A.Type != 'Via'")));
        assert_eq!(gap("IsPad or IsVia", "All"), rule("\n\t(constraint clearance (min 0.2mm))\n\t(condition \"A.Type == 'Via' || A.Type == 'Pad'\")"));
        assert_eq!(gap("IsPad or IsVia", "IsPad").unwrap().matches("(rule").count(), 2);
        assert_eq!(of(RuleKind::Width, "OnLayer('Top Layer') or OnLayer('Bottom Layer')", "", "MAXLIMIT"), rule("\n\t(layer outer)\n\t(constraint track_width (max 0.2mm))"));
        assert_eq!(of(RuleKind::Width, "OnLayer('In2.Cu')", "", "MINLIMIT"), rule("\n\t(layer \"In2.Cu\")\n\t(constraint track_width (min 0.2mm))"));
        assert!(gap("not InNetClass('HV')", "All").is_err() && gap("InNetClass('${X}')", "All").is_err() && gap("OnTopLayer", "All").is_err() && gap("InNet('A*')", "All").is_err());
        assert_eq!(of(RuleKind::Clearance, "InNetClass('H''V')", "All", "GAP"), rule("\n\t(constraint clearance (min 0.2mm))\n\t(constraint hole_clearance (min 0.2mm))\n\t(condition \"A.hasNetclass('H?V')\")"));
        assert!(of(RuleKind::Width, "All", "", "GAP").is_err() && of(RuleKind::AcuteAngle, "All", "", "MINIMUM").is_err());
    }
}
