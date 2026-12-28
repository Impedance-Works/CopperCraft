//! Changes in a JSON text, as KiCad's project file is: the rest of it keeps its bytes.

use serde_json::{Map, Value};
use std::ops::Range;

/// A step from a value to one in it.
#[derive(Debug, Clone, Copy)]
pub(super) enum Step<'a> {
    Key(&'a str),
    At(usize),
}

/// A JSON text, and what it says.
#[derive(Debug, Clone)]
pub(super) struct Json {
    text: String,
    value: Value,
}

/// A member of an object or element of a list: where it starts, with its name, and its value.
struct Member {
    name: String,
    from: usize,
    value: Range<usize>,
}

impl Json {
    pub fn new(text: &str) -> Result<Json, String> {
        let value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
        Ok(Json { text: text.into(), value })
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn value(&self) -> &Value {
        &self.value
    }

    /// Says `new` at the end of `path`. Objects that are missing on the way are made.
    pub fn put(&mut self, path: &[Step], new: &Value) {
        let same = |old: &Value| old == new || old.as_f64().is_some_and(|o| Some(o) == new.as_f64());
        if get(&self.value, path).is_some_and(same) {
            return;
        }
        let mut at = self.root();
        for (i, step) in path.iter().enumerate() {
            let members = self.members(at.start);
            if let Some(m) = found(&members, step) {
                at = m.value.clone();
                continue;
            }
            let mut value = new.clone();
            for s in path[i + 1..].iter().rev() {
                value = match s {
                    Step::Key(k) => Value::Object(Map::from_iter([(k.to_string(), value)])),
                    Step::At(_) => Value::Array(vec![value]),
                };
            }
            let whole = match step {
                Step::Key(k) if self.text[at.clone()].starts_with('{') => return self.insert(at, &members, Some(k), &value),
                Step::At(_) if self.text[at.clone()].starts_with('[') => return self.insert(at, &members, None, &value),
                Step::Key(k) => Value::Object(Map::from_iter([(k.to_string(), value)])),
                Step::At(_) => Value::Array(vec![value]),
            };
            let written = self.written(&whole, &self.line(at.start));
            return self.splice(at, &written);
        }
        let written = self.written(new, &self.line(at.start));
        self.splice(at, &written);
    }

    /// Takes out what is at the end of `path`.
    pub fn cut(&mut self, path: &[Step]) {
        let Some((last, before)) = path.split_last() else { return };
        let mut at = self.root();
        for step in before {
            let Some(next) = found(&self.members(at.start), step).map(|m| m.value.clone()) else { return };
            at = next;
        }
        let members = self.members(at.start);
        let Some(i) = members.iter().rposition(|m| is(m, last, &members)) else { return };
        let out = match (i.checked_sub(1).map(|b| &members[b]), members.get(i + 1)) {
            (Some(before), _) => before.value.end..members[i].value.end,
            (None, Some(after)) => members[0].from..after.from,
            (None, None) => at.start + 1..at.end - 1,
        };
        self.splice(out, "");
    }

    fn splice(&mut self, at: Range<usize>, new: &str) {
        self.text.replace_range(at, new);
        self.value = serde_json::from_str(self.text.trim_start_matches('\u{feff}')).unwrap_or_default();
    }

    fn insert(&mut self, at: Range<usize>, members: &[Member], key: Option<&str>, value: &Value) {
        let quoted = |k: &str| Value::from(k).to_string();
        let Some(first) = members.first() else {
            let whole = key.map_or_else(|| Value::Array(vec![value.clone()]), |k| Value::Object(Map::from_iter([(k.to_string(), value.clone())])));
            let written = self.written(&whole, &self.line(at.start));
            return self.splice(at, &written);
        };
        let gap = self.text[at.start + 1..first.from].to_string();
        let said = self.written(value, &gap);
        let colon = if gap.contains('\n') || self.text[first.from..first.value.start].ends_with(' ') { ": " } else { ":" };
        let new = key.map_or_else(|| said.clone(), |k| format!("{}{colon}{said}", quoted(k)));
        // KiCad keeps the names in order.
        let sorted = members.is_sorted_by(|a, b| a.name <= b.name);
        let place = key.filter(|_| sorted).map_or(members.len(), |k| members.partition_point(|m| *m.name < *k));
        match place.checked_sub(1) {
            Some(i) => self.splice(members[i].value.end..members[i].value.end, &format!(",{gap}{new}")),
            None => self.splice(first.from..first.from, &format!("{new},{gap}")),
        }
    }

    /// The line break and the space that the line with `at` starts with.
    fn line(&self, at: usize) -> String {
        if !self.text.trim().contains('\n') {
            return String::new();
        }
        let from = self.text[..at].rfind('\n').map_or(0, |i| i + 1);
        let space: String = self.text[from..at].chars().take_while(|c| matches!(c, ' ' | '\t')).collect();
        format!("{}{space}", if self.text[..from].ends_with("\r\n") { "\r\n" } else { "\n" })
    }

    /// `value` as it is written at a line that starts with `line`.
    fn written(&self, value: &Value, line: &str) -> String {
        if !line.contains('\n') {
            return value.to_string();
        }
        let text = format!("{value:#}");
        let text = if line.contains('\t') { text.lines().map(|l| { let n = l.len() - l.trim_start_matches(' ').len(); format!("{}{}", "\t".repeat(n / 2), &l[n..]) }).collect::<Vec<_>>().join("\n") } else { text };
        text.replace('\n', line)
    }

    fn space(&self, i: usize) -> usize {
        let b = self.text.as_bytes();
        i + b[i..].iter().take_while(|c| c.is_ascii_whitespace()).count()
    }

    fn root(&self) -> Range<usize> {
        let from = self.space(if self.text.starts_with('\u{feff}') { 3 } else { 0 });
        from..self.end(from)
    }

    /// Where the value that starts at `from` ends.
    fn end(&self, from: usize) -> usize {
        let b = self.text.as_bytes();
        let (mut i, mut depth) = (from, 0_usize);
        while i < b.len() {
            match b[i] {
                b'"' => {
                    i += 1;
                    while i < b.len() && b[i] != b'"' {
                        i += if b[i] == b'\\' { 2 } else { 1 };
                    }
                }
                b'{' | b'[' => depth += 1,
                b'}' | b']' => depth = depth.saturating_sub(1),
                _ => while b.get(i + 1).is_some_and(|c| !c.is_ascii_whitespace() && !matches!(c, b',' | b'}' | b']' | b'{' | b'[' | b'"')) { i += 1 },
            }
            i += 1;
            if depth == 0 {
                return i;
            }
            while b.get(i).is_some_and(|c| c.is_ascii_whitespace() || matches!(c, b',' | b':')) {
                i += 1;
            }
        }
        b.len()
    }

    /// What is in the object or list that starts at `from`.
    fn members(&self, from: usize) -> Vec<Member> {
        let b = self.text.as_bytes();
        let (mut out, mut i) = (vec![], self.space(from + 1));
        if !matches!(b[from], b'{' | b'[') {
            return out;
        }
        while i < b.len() && !matches!(b[i], b'}' | b']') {
            let start = i;
            let mut name = String::new();
            if b[from] == b'{' {
                let end = self.end(i);
                name = serde_json::from_str(&self.text[i..end]).unwrap_or_default();
                i = self.space(self.space(end) + 1);
            }
            let end = self.end(i);
            out.push(Member { name, from: start, value: i..end });
            i = self.space(end);
            if b.get(i) == Some(&b',') {
                i = self.space(i + 1);
            }
        }
        out
    }
}

fn is(m: &Member, step: &Step, all: &[Member]) -> bool {
    match step {
        Step::Key(k) => m.name == *k,
        Step::At(i) => all.get(*i).is_some_and(|o| o.from == m.from),
    }
}

/// The member at `step`; of two with one name the last counts.
fn found<'a>(members: &'a [Member], step: &Step) -> Option<&'a Member> {
    members.iter().rev().find(|m| is(m, step, members))
}

pub(super) fn get<'a>(v: &'a Value, path: &[Step]) -> Option<&'a Value> {
    path.iter().try_fold(v, |v, s| match s {
        Step::Key(k) => v.get(k),
        Step::At(i) => v.get(i),
    })
}

#[cfg(test)]
mod tests {
    use super::Step::{At, Key};
    use super::*;
    use serde_json::json;

    const FILE: &str = "{\n  \"b\": {\n    \"min\": 0.20,\n    \"odd\":   [1, 2.50]\n  },\n  \"none\": null,\n  \"o\": {},\n  \"r\": [\n    {\n      \"n\": \"x}\\\"\"\n    },\n    {\n      \"n\": \"y\"\n    }\n  ]\n}\n";

    fn after(f: impl Fn(&mut Json)) -> String {
        let mut j = Json::new(FILE).unwrap();
        f(&mut j);
        assert_eq!(*j.value(), serde_json::from_str::<Value>(j.text()).unwrap());
        j.text().into()
    }

    #[test]
    fn only_what_is_said_anew_changes() {
        assert_eq!(after(|j| j.put(&[Key("b"), Key("min")], &json!(0.2))), FILE);
        assert_eq!(after(|j| j.put(&[Key("b"), Key("min")], &json!(1.0))), FILE.replace("0.20", "1.0"));
        assert_eq!(after(|j| j.put(&[Key("b"), Key("a/b")], &json!(1))), FILE.replace("\"min\"", "\"a/b\": 1,\n    \"min\""));
        assert_eq!(after(|j| j.put(&[Key("b"), Key("na")], &json!(["z"]))), FILE.replace("0.20,", "0.20,\n    \"na\": [\n      \"z\"\n    ],"));
        assert_eq!(after(|j| j.put(&[Key("o"), Key("p"), Key("q")], &json!(true))), FILE.replace("{},", "{\n    \"p\": {\n      \"q\": true\n    }\n  },"));
        assert_eq!(after(|j| j.put(&[Key("none"), Key("p")], &json!(2))), FILE.replace("null", "{\n    \"p\": 2\n  }"));
        assert_eq!(after(|j| j.put(&[Key("r"), At(1), Key("n")], &json!("z"))), FILE.replace("\"y\"", "\"z\""));
        assert_eq!(after(|j| j.put(&[Key("r"), At(2)], &json!({"n": "z"}))), FILE.replace("\"y\"\n    }", "\"y\"\n    },\n    {\n      \"n\": \"z\"\n    }"));
    }

    #[test]
    fn a_member_goes_with_its_comma() {
        assert_eq!(after(|j| j.cut(&[Key("b"), Key("min")])), FILE.replace("\"min\": 0.20,\n    ", ""));
        assert_eq!(after(|j| j.cut(&[Key("b"), Key("odd")])), FILE.replace(",\n    \"odd\":   [1, 2.50]", ""));
        assert_eq!(after(|j| j.cut(&[Key("r"), At(0), Key("n")])), FILE.replace("{\n      \"n\": \"x}\\\"\"\n    }", "{}"));
        assert_eq!(after(|j| j.cut(&[Key("r"), At(5)])), FILE);
        assert_eq!(after(|j| j.cut(&[Key("not"), Key("there")])), FILE);
    }

    #[test]
    fn a_file_on_one_line_stays_on_it() {
        let mut j = Json::new("{\"a\":{\"b\":1},\"l\":[1,2]}").unwrap();
        j.put(&[Key("a"), Key("c")], &json!({"d": [1, 2]}));
        j.put(&[Key("l"), At(2)], &json!(3));
        j.cut(&[Key("a"), Key("b")]);
        assert_eq!(j.text(), "{\"a\":{\"c\":{\"d\":[1,2]}},\"l\":[1,2,3]}");
    }

    #[test]
    fn tabs_stay_tabs() {
        let mut j = Json::new("{\r\n\t\"a\": 1\r\n}").unwrap();
        j.put(&[Key("c")], &json!({"d": 1}));
        assert_eq!(j.text(), "{\r\n\t\"a\": 1,\r\n\t\"c\": {\r\n\t\t\"d\": 1\r\n\t}\r\n}");
    }
}
