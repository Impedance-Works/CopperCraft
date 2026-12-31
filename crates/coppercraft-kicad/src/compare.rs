//! Compares two KiCad projects object by object and field by field, on the parsed files.
//!
//! An object is a list with a `uuid`, or one KiCad names (a library symbol, a property, a pad, a
//! rule, a net class). Objects are matched by uuid or name, and what is left by kind and place, so
//! an object that was only given a new id is told apart from one that is new.

use crate::sexpr::{Doc, Ref, fmt_num};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    /// Only the second project has it.
    Added,
    /// Only the first project has it.
    Removed,
    Changed,
}

impl What {
    pub fn word(self) -> &'static str {
        match self {
            What::Added => "added",
            What::Removed => "removed",
            What::Changed => "changed",
        }
    }
}

/// One difference. `field` is empty when a whole object or file was added or removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub file: String,
    pub object: String,
    pub what: What,
    pub field: String,
    pub was: String,
    pub now: String,
}

/// The longest value that is shown in full.
const LONG: usize = 160;

/// Lists that are objects though they may have no uuid: KiCad tells them apart by name.
const NAMED: [&str; 6] = ["symbol", "property", "pad", "lib_symbols", "rule", "lib"];

fn short(s: &str) -> String {
    match s.char_indices().nth(LONG) {
        Some((at, _)) => format!("{}... ({} characters)", &s[..at], s.chars().count()),
        None => s.to_string(),
    }
}

/// The node on one line, with numbers written one way. `drop` leaves out the object's own id.
fn text(r: Ref) -> String {
    if !r.is_list() {
        let raw = r.raw();
        if raw.starts_with('"') {
            return raw.to_string();
        }
        return raw.parse::<f64>().ok().filter(|v| v.is_finite()).map_or_else(|| raw.to_string(), fmt_num);
    }
    let parts: Vec<String> = r.children().map(text).collect();
    format!("({})", parts.join(" "))
}

fn uuid(r: Ref) -> Option<String> {
    let id = r.find("uuid").or_else(|| r.find("tstamp"))?;
    Some(id.word(0).into_owned())
}

fn is_object(r: Ref) -> bool {
    r.is_list() && (NAMED.contains(&r.head()) || uuid(r).is_some())
}

fn property<'a>(r: Ref<'a>, name: &str) -> Option<String> {
    r.find_all("property").find(|p| p.word(0) == name).map(|p| p.word(1).into_owned())
}

/// What the object is called, for those that have a name.
fn name(r: Ref) -> String {
    match r.head() {
        // A part on a sheet or board is called by its designator, one in a library by its own name.
        head @ ("footprint" | "symbol") if head == "footprint" || r.find("lib_id").is_some() => property(r, "Reference")
            .or_else(|| r.find_all("fp_text").find(|t| t.word(0) == "reference").map(|t| t.word(1).into_owned()))
            .unwrap_or_else(|| r.word(0).into_owned()),
        "lib" => r.value("name").unwrap_or_default().into_owned(),
        _ => r.arg(0).filter(|a| !a.is_list()).map_or_else(String::new, |a| a.text().unwrap_or_default().into_owned()),
    }
}

/// Where the object is: what it is matched by when its id is new.
fn place(r: Ref) -> String {
    ["at", "start", "mid", "end", "center", "pts", "xy", "layer", "layers"].iter().flat_map(|h| r.find_all(h)).map(text).collect()
}

/// The key that finds the object in the other file.
fn key(r: Ref) -> (String, String) {
    let id = uuid(r).unwrap_or_else(|| format!("name {}", if r.head() == "lib_symbols" { String::new() } else { name(r) }));
    (r.head().to_string(), id)
}

fn label(r: Ref) -> String {
    let at = r.find("at").or_else(|| r.find("start")).map(|p| format!(" at {} {}", p.word(0), p.word(1))).unwrap_or_default();
    let id = uuid(r).map(|u| format!(" [{u}]")).unwrap_or_default();
    let called = name(r);
    let called = if called.is_empty() { called } else { format!(" {}", short(&called)) };
    format!("{}{called}{at}{id}", r.head())
}

/// The object without its id and the objects in it: what it is matched by when both else fail.
fn own_text(r: Ref) -> String {
    r.children().filter(|c| !(c.is_list() && matches!(c.head(), "uuid" | "tstamp"))).map(text).collect()
}

/// The things of a list that are not objects of their own, by name: the bare words together under "".
fn fields<'a>(r: Ref<'a>) -> BTreeMap<String, Vec<Ref<'a>>> {
    let mut out: BTreeMap<String, Vec<Ref>> = BTreeMap::new();
    for c in r.children().skip(1).filter(|c| !is_object(*c)) {
        out.entry(if c.is_list() { c.head().to_string() } else { String::new() }).or_default().push(c);
    }
    out
}

struct Report<'a> {
    file: &'a str,
    out: &'a mut Vec<Change>,
}

impl Report<'_> {
    fn say(&mut self, object: &str, what: What, field: &str, was: &str, now: &str) {
        self.out.push(Change { file: self.file.into(), object: object.into(), what, field: field.into(), was: short(was), now: short(now) });
    }

    /// Compare two lists' fields, going into a list that is there once on each side.
    fn fields(&mut self, object: &str, path: &str, a: Ref, b: Ref) {
        let (x, y) = (fields(a), fields(b));
        let names: BTreeSet<&String> = x.keys().chain(y.keys()).collect();
        for n in names {
            let (p, q) = (x.get(n).map_or(&[][..], Vec::as_slice), y.get(n).map_or(&[][..], Vec::as_slice));
            let join = |v: &[Ref]| v.iter().map(|r| text(*r)).collect::<Vec<_>>().join(" ");
            let (was, now) = (join(p), join(q));
            if was == now {
                continue;
            }
            let word = if n.is_empty() { "words" } else { n };
            let at = if path.is_empty() { word.to_string() } else { format!("{path}/{word}") };
            match (p, q) {
                ([p], [q]) if p.is_list() && q.is_list() && p.lists().next().is_some() && q.lists().next().is_some() => self.fields(object, &at, *p, *q),
                _ => self.say(object, What::Changed, &at, &was, &now),
            }
        }
    }

    /// Compare two objects and the objects in them.
    fn object(&mut self, object: &str, a: Ref, b: Ref) {
        self.fields(object, "", a, b);
        for (p, q) in pair(a, b) {
            let inside = |r: Ref| if object.is_empty() { label(r) } else { format!("{object} / {}", label(r)) };
            match (p, q) {
                (Some(p), Some(q)) => self.object(&inside(p), p, q),
                (Some(p), None) => self.say(&inside(p), What::Removed, "", "", ""),
                (None, Some(q)) => self.say(&inside(q), What::Added, "", "", ""),
                (None, None) => {}
            }
        }
    }
}

type Pair<'a> = (Option<Ref<'a>>, Option<Ref<'a>>);

/// Match the objects in two lists, in the order of the first, then what only the second has.
fn pair<'a>(a: Ref<'a>, b: Ref<'a>) -> Vec<Pair<'a>> {
    let ours: Vec<Ref> = a.children().filter(|c| is_object(*c)).collect();
    let theirs: Vec<Ref> = b.children().filter(|c| is_object(*c)).collect();
    let mut matched: Vec<Option<usize>> = vec![None; ours.len()];
    let mut used = vec![false; theirs.len()];
    type By = fn(Ref) -> String;
    let passes: [By; 3] = [
        |r| format!("{:?}", key(r)),
        |r| format!("{} {}", r.head(), own_text(r)),
        |r| {
            let at = place(r);
            format!("{} {} {at}", r.head(), if NAMED.contains(&r.head()) || at.is_empty() { name(r) } else { String::new() })
        },
    ];
    for by in passes {
        let mut free: HashMap<String, VecDeque<usize>> = HashMap::new();
        for (j, r) in theirs.iter().enumerate().filter(|(j, _)| !used[*j]) {
            free.entry(by(*r)).or_default().push_back(j);
        }
        for (i, r) in ours.iter().enumerate() {
            if matched[i].is_none() && let Some(j) = free.get_mut(&by(*r)).and_then(VecDeque::pop_front) {
                (matched[i], used[j]) = (Some(j), true);
            }
        }
    }
    let mut out: Vec<Pair> = ours.iter().zip(&matched).map(|(r, m)| (Some(*r), m.map(|j| theirs[j]))).collect();
    out.extend(theirs.iter().zip(&used).filter(|(_, u)| !**u).map(|(r, _)| (None, Some(*r))));
    out
}

/// The elements of an array of named objects, as the net classes of a project are.
fn by_name(v: &[Value]) -> Option<BTreeMap<&str, &Value>> {
    let named: BTreeMap<&str, &Value> = v.iter().filter_map(|e| Some((e.get("name")?.as_str()?, e))).collect();
    (named.len() == v.len()).then_some(named)
}

fn json(r: &mut Report, path: &str, a: &Value, b: &Value) {
    let join = |k: &str| if path.is_empty() { k.to_string() } else { format!("{path}/{k}") };
    let mut entries = |x: BTreeMap<&str, &Value>, y: BTreeMap<&str, &Value>, list: bool| {
        let names: BTreeSet<&str> = x.keys().chain(y.keys()).copied().collect();
        for k in names {
            let at = if list { format!("{path}[{k}]") } else { join(k) };
            match (x.get(k), y.get(k)) {
                (Some(p), Some(q)) => json(r, &at, p, q),
                (Some(p), None) => r.say(&at, What::Removed, "", &p.to_string(), ""),
                (None, Some(q)) => r.say(&at, What::Added, "", "", &q.to_string()),
                (None, None) => {}
            }
        }
    };
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            entries(x.iter().map(|(k, v)| (k.as_str(), v)).collect(), y.iter().map(|(k, v)| (k.as_str(), v)).collect(), false);
        }
        (Value::Array(x), Value::Array(y)) if x != y && by_name(x).is_some() && by_name(y).is_some() => {
            entries(by_name(x).unwrap_or_default(), by_name(y).unwrap_or_default(), true);
        }
        _ => {
            let same = match (a.as_f64(), b.as_f64()) {
                (Some(x), Some(y)) => x == y,
                _ => a == b,
            };
            if !same {
                let (object, field) = path.rsplit_once('/').unwrap_or(("", path));
                r.say(object, What::Changed, field, &a.to_string(), &b.to_string());
            }
        }
    }
}

/// Compare the texts of one file of each project. `file` is what the changes call it.
pub fn compare_texts(file: &str, a: &str, b: &str) -> Result<Vec<Change>, String> {
    let mut out = vec![];
    if a == b {
        return Ok(out);
    }
    let mut r = Report { file, out: &mut out };
    let read = |e: String| format!("{file}: {e}");
    if file.ends_with(".kicad_pro") {
        let parse = |t: &str| serde_json::from_str::<Value>(t).map_err(|e| read(e.to_string()));
        json(&mut r, "", &parse(a)?, &parse(b)?);
    } else {
        // The rules are many lists with comments; the rest are one. Both read as one list here.
        let whole = |t: &str| if file.ends_with(".kicad_dru") {
            let rules = Doc::parse_many(t).map_err(read)?;
            let lists: Vec<&str> = rules.roots().map(Ref::raw).collect();
            Doc::parse(format!("(rules {})", lists.join("\n"))).map_err(read)
        } else {
            Doc::parse(t).map_err(read)
        };
        let (a, b) = (whole(a)?, whole(b)?);
        r.object("", a.root(), b.root());
    }
    Ok(out)
}

const KINDS: [&str; 7] = ["kicad_pro", "kicad_sch", "kicad_pcb", "kicad_dru", "kicad_sym", "kicad_mod", "kicad_wks"];

const TABLES: [&str; 3] = ["sym-lib-table", "fp-lib-table", "design-block-lib-table"];

fn is_table(p: &Path) -> bool {
    p.file_name().and_then(|n| n.to_str()).is_some_and(|n| TABLES.contains(&n))
}

fn is_kicad(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| KINDS.contains(&e)) || is_table(p)
}

fn collect(dir: &Path, under: &str, depth: usize, out: &mut Vec<(String, PathBuf)>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("could not list {}: {e}", dir.display()))?;
    for entry in entries.filter_map(Result::ok) {
        let (path, name) = (entry.path(), entry.file_name().to_string_lossy().into_owned());
        let kind = entry.file_type().map_err(|e| format!("could not read {}: {e}", path.display()))?;
        if name.starts_with('.') || name.ends_with("-backups") || name.starts_with("_autosave-") {
            continue;
        }
        if kind.is_dir() && depth < 6 {
            collect(&path, &format!("{under}{name}/"), depth + 1, out)?;
        } else if kind.is_file() && is_kicad(&path) {
            out.push((format!("{under}{name}"), path));
        }
    }
    Ok(())
}

/// The files of a project: each by the name it is matched by, the project's own name taken out.
fn files(at: &Path) -> Result<BTreeMap<String, (String, PathBuf)>, String> {
    let help = "give a KiCad project's folder or its .kicad_pro";
    if !at.exists() {
        return Err(format!("{} is not there: {help}", at.display()));
    }
    let (dir, mut stem) = if at.is_dir() {
        (at.to_path_buf(), None)
    } else {
        let dir = at.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
        (dir.to_path_buf(), at.file_stem().map(|s| s.to_string_lossy().into_owned()))
    };
    let mut all = vec![];
    collect(&dir, "", 0, &mut all)?;
    if stem.is_none() {
        let mut projects = all.iter().filter_map(|(n, _)| n.strip_suffix(".kicad_pro")).filter(|n| !n.contains('/'));
        stem = match (projects.next(), projects.next()) {
            (Some(one), None) => Some(one.to_string()),
            _ => None,
        };
    }
    if all.is_empty() {
        return Err(format!("{} has no KiCad files: {help}", dir.display()));
    }
    let matched = |n: &str| match &stem {
        Some(s) => match n.strip_prefix(s.as_str()).filter(|rest| rest.starts_with(['.', '-'])) {
            Some(rest) => format!("*{rest}"),
            None => n.to_string(),
        },
        None => n.to_string(),
    };
    Ok(all.into_iter().map(|(n, p)| (matched(&n), (n, p))).collect())
}

/// The kind a file compared alone is matched by: a library table by its whole name, the rest by
/// their extension.
fn direct_kind(p: &Path) -> String {
    if is_table(p) {
        p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    } else {
        p.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default()
    }
}

/// Every difference between two KiCad projects, each given as its folder or its `.kicad_pro`. Two
/// files of one other kind (two boards, two sheets) are compared alone. Equal projects give none.
pub fn compare(a: &Path, b: &Path) -> Result<Vec<Change>, String> {
    let read = |p: &Path| crate::util::read_text(p);
    let single = |p: &Path| p.is_file() && is_kicad(p) && p.extension().is_none_or(|e| e != "kicad_pro");
    if single(a) && single(b) {
        let (ka, kb) = (direct_kind(a), direct_kind(b));
        if ka == kb {
            let file = a.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            return compare_texts(&file, &read(a)?, &read(b)?);
        }
        if is_table(a) && is_table(b) {
            return Err(format!(
                "cannot compare {ka} with {kb}: they are different kinds of library table; compare matching tables ({ka} with {ka}, or {kb} with {kb})"
            ));
        }
    }
    let (x, y) = (files(a)?, files(b)?);
    let names: BTreeSet<&String> = x.keys().chain(y.keys()).collect();
    let mut out = vec![];
    let whole = |file: &str, what| Change { file: file.into(), object: "the file".into(), what, field: String::new(), was: String::new(), now: String::new() };
    for n in names {
        match (x.get(n), y.get(n)) {
            (Some((file, p)), Some((_, q))) => out.extend(compare_texts(file, &read(p)?, &read(q)?)?),
            (Some((file, _)), None) => out.push(whole(file, What::Removed)),
            (None, Some((file, _))) => out.push(whole(file, What::Added)),
            (None, None) => {}
        }
    }
    Ok(out)
}
