//! Which of the options given to a command its params type does not know. serde skips them without
//! a word, so they are found by asking the type itself: it refuses a field that is given twice or
//! given a value of the wrong shape, and takes anything under a name it does not know. Nothing
//! here lists what any command takes.

use serde::Deserializer;
use serde::de::{DeserializeOwned, Visitor};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::OnceLock;

/// An option the command has no use for.
#[derive(Debug, PartialEq)]
pub struct Unknown {
    /// Where it was given, such as `items[0].bord`.
    pub path: String,
    /// The option that was probably meant.
    pub meant: Option<String>,
}

/// Names that commands use, to suggest from. It only words the message and tells a struct inside
/// the params from a map of free names.
static NAMES: OnceLock<BTreeSet<String>> = OnceLock::new();

/// Take the option names the commands show in their examples and help.
pub(crate) fn learn<'a>(commands: impl Iterator<Item = (Value, &'a str)>) {
    NAMES.get_or_init(|| {
        let mut names = BTreeSet::new();
        for (example, help) in commands {
            keys(&example, &mut names);
            names.extend(help.split(|c: char| !(c.is_ascii_lowercase() || c == '_')).filter(|w| w.len() > 1).map(String::from));
        }
        names
    });
}

fn keys(v: &Value, out: &mut BTreeSet<String>) {
    match v {
        Value::Object(o) => o.iter().for_each(|(k, v)| {
            out.insert(k.clone());
            keys(v, out);
        }),
        Value::Array(a) => a.iter().for_each(|v| keys(v, out)),
        _ => {}
    }
}

#[derive(Clone)]
enum Step { Key(String), Index(usize) }

/// How a copy of the params differs from them, at one place.
enum Change<'a> {
    /// The field there, given a second time.
    Twice(&'a str),
    /// The field there (added if it is not), with a value no field expects.
    Garbage(&'a str),
    /// `true` in place of what is there.
    True,
}

/// `v` as JSON text with `change` made at `at`. Text, because a `Value` cannot hold a field twice.
fn write(v: &Value, at: Option<&[Step]>, change: &Change, out: &mut String) {
    const GARBAGE: &str = "[[[{}]]]";
    let here = at.is_some_and(<[Step]>::is_empty);
    if here && matches!(change, Change::True) { return out.push_str("true") }
    let inside = |step: &dyn Fn(&Step) -> bool| at.and_then(|p| p.split_first()).filter(|(s, _)| step(s)).map(|(_, rest)| rest);
    match v {
        Value::Object(o) => {
            out.push('{');
            for (k, v) in o {
                let name = json!(k).to_string();
                let garbage = here && matches!(change, Change::Garbage(g) if g == k);
                let times = if here && matches!(change, Change::Twice(t) if t == k) { 2 } else { 1 };
                for _ in 0..times {
                    out.push_str(&name);
                    out.push(':');
                    if garbage { out.push_str(GARBAGE) } else { write(v, inside(&|s| matches!(s, Step::Key(s) if s == k)), change, out) }
                    out.push(',');
                }
            }
            if let (true, Change::Garbage(g)) = (here, change) && !o.contains_key(*g) {
                out.push_str(&format!("{}:{GARBAGE},", json!(g)));
            }
            if out.ends_with(',') { out.pop(); }
            out.push('}');
        }
        Value::Array(a) => {
            out.push('[');
            for (i, v) in a.iter().enumerate() {
                if i > 0 { out.push(',') }
                write(v, inside(&|s| matches!(s, Step::Index(s) if *s == i)), change, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

struct Probe<'a> {
    root: &'a Value,
    fields: Vec<&'static str>,
    /// Objects of the same shape at the same place in lists are only looked at once.
    seen: BTreeSet<String>,
    found: Vec<Unknown>,
}

impl Probe<'_> {
    fn takes<T: DeserializeOwned>(&self, at: &[Step], change: &Change) -> bool {
        let mut text = String::new();
        write(self.root, Some(at), change, &mut text);
        serde_json::from_str::<T>(&text).is_ok()
    }

    /// Whether the type reads this name at this place.
    fn knows<T: DeserializeOwned>(&self, at: &[Step], given: bool, name: &str) -> bool {
        given && !self.takes::<T>(at, &Change::Twice(name)) || !self.takes::<T>(at, &Change::Garbage(name))
    }

    fn names(&self) -> impl Iterator<Item = &str> {
        self.fields.iter().copied().chain(NAMES.get().into_iter().flatten().map(String::as_str))
    }

    fn walk<T: DeserializeOwned>(&mut self, v: &Value, at: &mut Vec<Step>) {
        match v {
            Value::Array(a) => {
                for (i, v) in a.iter().enumerate() {
                    at.push(Step::Index(i));
                    self.walk::<T>(v, at);
                    at.pop();
                }
            }
            Value::Object(o) => {
                let shape: String = at.iter().map(|s| match s { Step::Key(k) => k.as_str(), Step::Index(_) => "[]" }).chain(o.iter().flat_map(|(k, v)| {
                    let tag = v.as_str().filter(|_| matches!(k.as_str(), "in" | "kind" | "type")).unwrap_or_default();
                    [k.as_str(), tag]
                })).collect::<Vec<_>>().join("\u{1}");
                // A value that may be anything (such as the params of another command) is left alone.
                if !self.seen.insert(shape) || !at.is_empty() && self.takes::<T>(at, &Change::True) { return }
                // A map of typed values refuses a new name too, so it has no unknown ones.
                if self.takes::<T>(at, &Change::Garbage("\u{1}")) {
                    let unknown: Vec<&String> = o.keys().filter(|k| !self.knows::<T>(at, true, k)).collect();
                    // A map of anything takes every name: a struct reads at least one.
                    if !unknown.is_empty() && (at.is_empty() || unknown.len() < o.len() || self.names().any(|n| !o.contains_key(n) && self.knows::<T>(at, false, n))) {
                        for k in unknown {
                            let meant = self.closest::<T>(at, o, k);
                            self.found.push(Unknown { path: path(at, k), meant });
                        }
                    }
                }
                for (k, v) in o {
                    at.push(Step::Key(k.clone()));
                    self.walk::<T>(v, at);
                    at.pop();
                }
            }
            _ => {}
        }
    }

    /// The name the type reads here that is nearest to `wrong`, if one is near.
    fn closest<T: DeserializeOwned>(&self, at: &[Step], o: &serde_json::Map<String, Value>, wrong: &str) -> Option<String> {
        let mut near: Vec<(usize, &str)> = self.names().filter(|n| !o.contains_key(*n)).filter_map(|n| Some((distance(wrong, n)?, n))).collect();
        near.sort();
        near.into_iter().find(|(_, n)| self.knows::<T>(at, false, n)).map(|(_, n)| n.to_string())
    }
}

fn path(at: &[Step], key: &str) -> String {
    let mut out = String::new();
    for s in at.iter().chain([&Step::Key(key.into())]) {
        match s {
            Step::Key(k) => out += &format!("{}{k}", if out.is_empty() { "" } else { "." }),
            Step::Index(i) => out += &format!("[{i}]"),
        }
    }
    out
}

/// What is said of an option that a command does not read.
pub(crate) fn refusal(command: &str, option: &str, meant: Option<&str>) -> String {
    let hint = meant.map_or_else(|| ". `coppercraft-cli commands --json` shows what it takes".to_string(), |m| format!(": did you mean \"{m}\"?"));
    format!("no option \"{option}\" for {command}{hint}")
}

/// Refuse every key of the object `given` that `known` does not hold, `prefix` being where it sits in the params.
pub fn refuse_unknown(command: &str, prefix: &str, given: &Value, known: &[&str]) -> Result<(), crate::Error> {
    let Some(o) = given.as_object().filter(|_| !known.is_empty()) else { return Ok(()) };
    let mut wrong = vec![];
    for k in o.keys() {
        if known.contains(&k.as_str()) {
            continue;
        }
        let near = known.iter().filter_map(|n| Some((distance(k.as_str(), n)?, *n))).min().map(|(_, n)| format!("{prefix}{n}"));
        wrong.push(refusal(command, &format!("{prefix}{k}"), near.as_deref()));
    }
    if wrong.is_empty() { Ok(()) } else { Err(crate::Error::Refused(wrong.join("; "))) }
}

/// serde's error about `v`, with the option a slip of the hand was probably meant to be.
pub(crate) fn explain(command: &str, v: &Value, msg: String) -> crate::Error {
    let quoted: Vec<String> = msg.split('`').skip(1).step_by(2).map(String::from).collect();
    let nearest = |wrong: &str, of: &mut dyn Iterator<Item = &str>| of.filter_map(|n| Some((distance(wrong, n)?, n.to_string()))).min().map(|n| n.1);
    // A type that refuses unknown fields by itself lists the ones it has.
    if msg.starts_with("unknown field `") && let Some((wrong, has)) = quoted.split_first() {
        return crate::Error::Refused(refusal(command, wrong, nearest(wrong, &mut has.iter().map(String::as_str)).as_deref()));
    }
    let mut msg = msg;
    if msg.starts_with("missing field `") && let (Some(field), Some(given)) = (quoted.first(), v.as_object()) && let Some(wrote) = nearest(field, &mut given.keys().map(String::as_str)) && wrote != *field {
        msg = format!("{msg} (you wrote \"{wrote}\": did you mean \"{field}\"?)");
    }
    crate::Error::Params { command: command.into(), msg }
}

/// How many letters apart two names are (a swap of neighbours is one), if few enough to be a slip
/// of the hand. Capitals, `_` and `-` count for nothing.
pub(crate) fn distance(a: &str, b: &str) -> Option<usize> {
    let plain = |s: &str| s.chars().filter(|c| !matches!(c, '_' | '-')).flat_map(char::to_lowercase).collect::<Vec<_>>();
    let (a, b) = (plain(a), plain(b));
    let mut rows = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            rows[i][j] = if i == 0 || j == 0 {
                i + j
            } else {
                let step = (rows[i - 1][j] + 1).min(rows[i][j - 1] + 1).min(rows[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]));
                if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] { step.min(rows[i - 2][j - 2] + 1) } else { step }
            };
        }
    }
    let d = rows[a.len()][b.len()];
    // One name inside the other, as `widths` or `net` for `net_name`.
    let part = a.len().min(b.len()) >= 3 && (a.starts_with(&b) || b.starts_with(&a));
    (d <= (a.len().max(b.len()) / 4).clamp(1, 2) || part).then_some(d)
}

/// The fields of the struct `T`, when serde says them (a struct with a flattened part does not).
fn fields<T: DeserializeOwned>() -> Vec<&'static str> {
    struct Ask<'a>(&'a mut Vec<&'static str>);
    impl<'de> Deserializer<'de> for Ask<'_> {
        type Error = serde::de::value::Error;
        fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Self::Error> {
            Err(serde::de::Error::custom(""))
        }
        fn deserialize_struct<V: Visitor<'de>>(self, _: &'static str, fields: &'static [&'static str], v: V) -> Result<V::Value, Self::Error> {
            self.0.extend(fields);
            self.deserialize_any(v)
        }
        serde::forward_to_deserialize_any! { bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option unit unit_struct newtype_struct seq tuple tuple_struct map enum identifier ignored_any }
    }
    let mut out = vec![];
    let _ = T::deserialize(Ask(&mut out));
    out
}

thread_local! {
    /// The fields of the types read since [`fields_read`] began, while it runs.
    static READ: RefCell<Option<Vec<&'static str>>> = const { RefCell::new(None) };
}

/// Run `f`, and say which options the params types it read have. For tests that hold a written
/// list of a command's parameters to the command.
pub fn fields_read<R>(f: impl FnOnce() -> R) -> (R, Vec<&'static str>) {
    READ.set(Some(vec![]));
    let out = f();
    (out, READ.take().unwrap_or_default())
}

/// The options in `v` that `T` does not read. `v` must be one that `T` accepts.
pub fn unknown<T: DeserializeOwned>(v: &Value) -> Vec<Unknown> {
    READ.with_borrow_mut(|r| if let Some(r) = r { r.extend(fields::<T>()) });
    if v.as_object().is_none_or(|o| o.is_empty()) { return vec![] }
    let mut p = Probe { root: v, fields: fields::<T>(), seen: Default::default(), found: vec![] };
    p.walk::<T>(v, &mut vec![]);
    p.found
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;
    use std::collections::BTreeMap;

    #[derive(Deserialize)]
    #[allow(dead_code)]
    struct Item { board: usize, #[serde(alias = "name")] layer: Option<String> }
    #[derive(Deserialize)]
    #[serde(tag = "in", rename_all = "snake_case")]
    #[allow(dead_code)]
    enum Sel { Sheet { sheet: usize }, Board { board: usize } }
    #[derive(Deserialize)]
    #[allow(dead_code)]
    struct Shared { grid: Option<u32>, #[serde(default)] keep: bool }
    #[derive(Deserialize)]
    #[allow(dead_code)]
    struct A {
        width: Option<u32>,
        #[serde(default)] items: Vec<Item>,
        #[serde(default)] picked: Vec<Sel>,
        #[serde(default)] pins: BTreeMap<String, Value>,
        #[serde(default)] levels: BTreeMap<String, String>,
        #[serde(default)] params: Value,
        one: Option<Item>,
        #[serde(flatten)] shared: Shared,
    }

    fn found(v: Value) -> Vec<(String, Option<String>)> {
        serde_json::from_value::<A>(v.clone()).map(|_| ()).unwrap();
        unknown::<A>(&v).into_iter().map(|u| (u.path, u.meant)).collect()
    }

    #[test]
    fn what_the_type_reads_is_not_reported() {
        let all = json!({"width": 1, "grid": 2, "keep": true, "items": [{"board": 0, "name": "x"}, {"board": 1, "layer": null}],
            "picked": [{"in": "sheet", "sheet": 0}, {"in": "board", "board": 0}], "pins": {"R1.1": 1, "width": 2},
            "levels": {"a": "b"}, "params": {"anything": {"at": 1}}, "one": {"board": 0}});
        assert_eq!(found(all), []);
    }

    #[test]
    fn a_misspelled_option_is_reported_at_any_depth() {
        learn([(json!({"width": 1, "grid": 1, "items": [{"board": 0, "layer": "a"}]}), "keep")].into_iter());
        let at = |p: &str, m: &str| (p.to_string(), Some(m.to_string()));
        assert_eq!(found(json!({"widht": 1})), [at("widht", "width")]);
        assert_eq!(found(json!({"gird": 1, "width": 1})), [at("gird", "grid")]);
        assert_eq!(found(json!({"items": [{"board": 0}, {"board": 0, "layr": "a"}]})), [at("items[1].layr", "layer")]);
        assert_eq!(found(json!({"one": {"board": 0, "Layer": "a"}})), [at("one.Layer", "layer")]);
        assert_eq!(found(json!({"picked": [{"in": "board", "board": 0, "sheet": 1}]}))[0].0, "picked[0].sheet");
        assert_eq!(found(json!({"zzz": 1})), [("zzz".to_string(), None)]);
    }
}
