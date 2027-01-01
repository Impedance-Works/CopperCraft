//! Contribute Part: send finished parts to a library shared in git. The commit is built from the
//! branch as the repository has it now and holds only what [`clean`] lets through, so the
//! checkout, the pin and the project stay as they are, and so does everything others have sent.
//! A check works out the whole send and gives it a digest; a send does the same again and goes
//! on only when it comes to the digest that was shown.

mod address;
pub(super) mod clean;
mod remote;
mod step;
mod words;

use super::carry::Named;
use super::choosefp::pairing;
use super::libs::{self, git, is_folder, refuse};
use super::library::part_diff;
use crate::{Command, Result, Session, params};
use address::Address;
use clean::{Clean, Pool, Source, clean};
use coppercraft_model::file::sha256_hex;
use coppercraft_model::{LibraryPin, pcb};
use coppercraft_parts::{Part, cclib};
use remote::{Pushed, Remote, Trouble};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use words::Name;

pub fn all() -> Vec<&'static Command> {
    vec![&CHECK, &SEND]
}

#[derive(Deserialize)]
struct Ask {
    parts: Vec<String>,
    library: String,
    #[serde(default)]
    file: Option<String>,
    #[serde(default)]
    branch: Option<String>,
    #[serde(default)]
    project_name_ok: bool,
    #[serde(default)]
    lines: bool,
    /// The address of the library, for a check, when the user said yes to it.
    #[serde(default)]
    approve_address: String,
    /// Of the check that was shown, for a send.
    #[serde(default)]
    digest: Option<String>,
}

/// Something that stops the parts from being sent. `kind` is for a program, `text` says what is
/// wrong and what to do.
struct Problem {
    part: String,
    kind: &'static str,
    text: String,
}

/// The library as the repository has it now: its files with their modes, and what the .cclib
/// files the pin covers hold.
struct Theirs {
    remote: Remote,
    files: BTreeMap<String, String>,
    libraries: BTreeMap<String, cclib::Contents>,
}

/// Everything a send does, worked out before anything is written.
#[derive(Default)]
struct Plan {
    branch: String,
    /// The .cclib file in the repository.
    file: String,
    problems: Vec<Problem>,
    warnings: Vec<String>,
    /// Texts a person has to look at: part (empty for a branch or file name), what, text, why.
    doubtful: Vec<[String; 4]>,
    rows: Vec<Value>,
    left_out: Vec<String>,
    sent: Vec<String>,
    already: Vec<String>,
    lines: Vec<String>,
    /// Where the project's name is sent because the user said it may be: part, what, text.
    named: Vec<[String; 3]>,
    author: String,
    signed: bool,
    /// Where it is pushed to, as it may be shown.
    url: String,
    /// What a yes to its address is remembered by.
    key: String,
    /// The branch's newest commit; empty for a branch that is new.
    head: String,
    /// Path in the repository and the whole new content.
    write: Vec<(String, Vec<u8>)>,
}

impl Plan {
    fn stop(&mut self, part: &str, kind: &'static str, text: String) {
        self.problems.push(Problem { part: part.into(), kind, text });
    }

    fn ready(&self) -> bool {
        self.problems.is_empty() && !self.sent.is_empty()
    }

    /// Stands for everything a send does. Two that differ in any of it have different ones.
    fn digest(&self, library: &str, name_ok: bool) -> String {
        let files: Vec<_> = self.write.iter().map(|(path, bytes)| (path, sha256_hex(bytes))).collect();
        let all = json!([1, library, self.url, self.key, self.branch, self.head, self.message(), self.author, self.signed, name_ok, self.named, self.sent, files]);
        sha256_hex(all.to_string().as_bytes())
    }

    /// Hold a text to the rules, once.
    fn hold(&mut self, part: &str, what: &str, text: &str, names: &Names) {
        let shown: String = text.chars().take(80).collect();
        if let Some(why) = clean::problem(what, text) {
            self.stop(part, "private", format!("its {what} {why} (\"{shown}\"); change it, then send it again"));
        }
        self.doubt(part, what, text);
        if let Some(n) = names.look.iter().find(|n| n.is_in(text)) {
            if names.ok {
                self.warnings.push(format!("{part}: this project's name \"{}\" is sent in its {what} (\"{shown}\")", n.shown));
                self.named.push([part.into(), what.into(), text.into()]);
            } else {
                self.stop(part, "project_name", format!("its {what} holds this project's name \"{}\" (\"{shown}\"); change it, or if the user says it is an ordinary word there, check again with `project_name_ok: true`", n.shown));
            }
        }
    }

    /// Point out what may be a price or a place, where only a person can tell.
    fn doubt(&mut self, part: &str, what: &str, text: &str) {
        if words::private(text).is_some() { return }
        if let Some(why) = words::doubt(text) {
            self.warnings.push(format!("{}its {what} {why} (\"{text}\"); it is sent as it is", if part.is_empty() { String::new() } else { format!("{part}: ") }));
            self.doubtful.push([part.into(), what.into(), text.into(), why.into()]);
        }
    }

    fn message(&self) -> String {
        let ids = self.sent.join(", ");
        if ids.len() <= 60 { format!("Add {ids}") } else { format!("Add {} parts\n\n{ids}", self.sent.len()) }
    }
}

/// The two forms of a number that was written and read again can differ in the last digit.
fn canon<T: serde::Serialize>(v: &T) -> Value {
    fn walk(v: &mut Value) {
        match v {
            Value::Number(n) if n.is_f64() => *v = json!((n.as_f64().unwrap_or(0.0) * 1e6).round() / 1e6),
            Value::Array(a) => a.iter_mut().for_each(walk),
            Value::Object(o) => o.values_mut().for_each(walk),
            _ => {}
        }
    }
    let mut v = serde_json::to_value(v).unwrap_or_default();
    walk(&mut v);
    v
}

fn folder_of(file: &str) -> &str {
    file.rsplit_once('/').map_or("", |(d, _)| d)
}

fn beside(file: &str, path: &str) -> String {
    let dir = folder_of(file);
    if dir.is_empty() { path.to_string() } else { format!("{dir}/{path}") }
}

impl Theirs {
    fn read(remote: Remote, pin: &LibraryPin) -> Result<Theirs> {
        let list = remote.list().map_err(refuse)?;
        let files: BTreeMap<String, String> = list.split_terminator('\0').filter_map(|l| l.split_once('\t')).map(|(about, path)| (path.to_string(), about.split(' ').next().unwrap_or("").to_string())).collect();
        let prefix = pin.path.trim_end_matches('/');
        let inside = |f: &str| if is_folder(&pin.path) { f.ends_with(".cclib") && (prefix == "." || f.starts_with(&format!("{prefix}/"))) } else { f == pin.path };
        let mut libraries = BTreeMap::new();
        for f in files.keys().filter(|f| inside(f)) {
            let text = remote.bytes(f).map_err(refuse)?;
            let held = String::from_utf8(text).map_err(|e| e.to_string()).and_then(|t| cclib::parse_all(&t).map_err(|e| e.to_string())).map_err(|e| refuse(format!("`{f}` in library {} cannot be read ({e}), so nothing can be added to it; ask whoever looks after the library to repair it, or update CopperCraft", pin.name)))?;
            libraries.insert(f.clone(), held);
        }
        Ok(Theirs { remote, files, libraries })
    }
}

/// The .cclib file of the repository that new parts go into.
fn target(pin: &LibraryPin, file: Option<&str>, theirs: Option<&Theirs>, first: Option<&Part>) -> Result<String> {
    if !is_folder(&pin.path) {
        return Ok(pin.path.clone());
    }
    let prefix = pin.path.trim_end_matches('/');
    let whole = |f: &str| if prefix == "." { f.to_string() } else { format!("{prefix}/{f}") };
    let have: Vec<(&String, &cclib::Contents)> = theirs.iter().flat_map(|t| &t.libraries).collect();
    if let Some(f) = file.filter(|f| !f.is_empty()) {
        libs::check_path(f)?;
        if is_folder(f) {
            return Err(refuse(format!("`file` must be a .cclib file in the library (such as caps.cclib), not {f}")));
        }
        let f = whole(f);
        return Ok(have.iter().find(|(h, _)| h.eq_ignore_ascii_case(&f)).map_or(f, |(h, _)| h.to_string()));
    }
    if have.len() < 2 {
        return Ok(have.first().map_or_else(|| whole("parts.cclib"), |(f, _)| f.to_string()));
    }
    // The file that holds the parts of this kind, by their designator letters.
    let kind = first.map_or("", |p| p.prefix.as_str());
    let mut counts: Vec<(usize, &String)> = have.iter().map(|(f, c)| (c.parts.iter().filter(|p| p.prefix.eq_ignore_ascii_case(kind)).count(), *f)).collect();
    counts.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
    if counts[0].0 > counts[1].0 {
        return Ok(counts[0].1.clone());
    }
    let names: Vec<&str> = have.iter().map(|(f, _)| f.strip_prefix(&format!("{prefix}/")).unwrap_or(f)).collect();
    Err(refuse(format!("library {} has several files; give `file`, the one the part goes into: {}", pin.name, names.join(", "))))
}

/// The names of the open project, which a sent text may not hold unless the user said it may.
struct Names {
    look: Vec<Name>,
    ok: bool,
}

impl Names {
    fn of(s: &Session, ok: bool, warnings: &mut Vec<String>) -> Names {
        let stem = s.path.as_deref().and_then(Path::file_stem).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut look = vec![];
        for name in BTreeSet::from([s.project.name.trim(), stem.trim()]) {
            match Name::new(name) {
                Ok(n) => look.extend(n),
                Err(short) => warnings.push(format!("this project's name \"{short}\" is too short to look for, so check yourself that no text below holds it")),
            }
        }
        Names { look, ok }
    }

    /// The branch and the file name are seen by everyone too.
    fn hold(&self, out: &mut Plan, what: &str, text: &str) -> Result<()> {
        if let Some(why) = words::private(text) {
            return Err(refuse(format!("the {what} name \"{text}\" {why}; give another `{what}`")));
        }
        out.doubt("", what, text);
        if let Some(n) = self.look.iter().find(|n| n.is_in(text)) {
            if !self.ok {
                return Err(refuse(format!("the {what} name \"{text}\" holds this project's name \"{}\"; give another `{what}`, or if the user says it is an ordinary word there, check again with `project_name_ok: true`", n.shown)));
            }
            out.warnings.push(format!("this project's name \"{}\" is sent in the {what} name {text}", n.shown));
            out.named.push([String::new(), what.into(), text.into()]);
        }
        Ok(())
    }
}

/// The part as its library has it, or the reason it cannot be sent as it is.
fn chosen(s: &Session, id: &str) -> Result<(Part, Option<String>)> {
    super::footprint::needs_part(id)?;
    let open = s.editing.iter().find(|p| p.id.eq_ignore_ascii_case(id));
    let Some(p) = s.library.get(id).or(open) else {
        return Err(refuse(format!("no library part `{id}`; library.search finds the ids")));
    };
    let unsaved = open.is_some_and(|o| s.library.get(id).is_none_or(|p| p != o));
    Ok((p.clone(), unsaved.then(|| "it is open with changes that are not saved; save it first (part.save)".into())))
}

fn clean_mine(s: &Session, p: &Part, pool: &mut Pool) -> Clean {
    let dir = super::part_3d::library_dir(s, p);
    clean(p, pool, &|from| match from {
        Source::File(path) => super::part_3d::read_model(dir.as_deref(), path).map(|(b, _)| b).map_err(|e| e.to_string()),
        Source::Embedded(id) => s.project.models.iter().find(|m| m.id == id).map(|m| m.step.to_vec()).ok_or_else(|| "the model is not in this project".into()),
    })
}

/// Look at the parts and work out the send. `theirs` is None when the library cannot be reached.
fn plan(s: &Session, a: &Ask, pin: &LibraryPin, url: &str, theirs: Option<&Theirs>) -> Result<Plan> {
    let mut out = Plan { url: url.into(), ..Default::default() };
    if let Some(Theirs { remote: r, .. }) = theirs {
        (out.author, out.signed) = r.author();
        (out.branch, out.head) = (r.branch.clone(), r.head.clone());
    }
    let mut pool = Pool::default();
    let names = Names::of(s, a.project_name_ok, &mut out.warnings);
    let mut ids: Vec<&String> = a.parts.iter().collect();
    ids.sort();
    ids.dedup();
    if ids.is_empty() {
        return Err(refuse("give `parts`, the ids of the library parts to send".into()));
    }
    let mut mine: Vec<Part> = vec![];
    for id in ids {
        let (part, unsaved) = chosen(s, id)?;
        if let Some(why) = unsaved { out.stop(id, "unsaved", why) }
        let c = clean_mine(s, &part, &mut pool);
        look(&mut out, &c, part.verified.is_some(), &names);
        out.left_out.extend(c.left_out.iter().map(|l| format!("{id}: {l}")));
        mine.push(c.part);
    }
    if let Some(b) = a.branch.as_deref().filter(|b| !b.is_empty()) { names.hold(&mut out, "branch", b)? }
    let Some(theirs) = theirs else {
        out.sent = mine.iter().map(|p| p.id.clone()).collect();
        return Ok(out);
    };
    out.file = target(pin, a.file.as_deref(), Some(theirs), mine.first())?;
    if !theirs.files.contains_key(&out.file) { let f = out.file.clone(); names.hold(&mut out, "file", &f)? }
    let their = |file: &str, p: &Part, pool: &mut Pool| {
        let file = file.to_string();
        clean(p, pool, &move |from| match from {
            Source::File(path) => theirs.remote.bytes(&beside(&file, path)),
            Source::Embedded(_) => Err("not in the library".into()),
        }).part
    };
    let mut new: Vec<Part> = vec![];
    for (at, p) in mine.into_iter().enumerate() {
        let held = theirs.libraries.iter().flat_map(|(f, c)| c.parts.iter().map(move |q| (f, q)));
        if let Some((f, q)) = held.clone().find(|(_, q)| q.id.eq_ignore_ascii_case(&p.id)) {
            let bare = |p: &Part| canon(&Part { id: p.id.to_lowercase(), ..p.clone() });
            let c = their(f, q, &mut pool);
            let same = bare(&c) == bare(&p);
            out.rows[at]["in_library"] = json!(if same { "same" } else { "different" });
            if same {
                out.rows[at]["sent"] = json!([]);
                out.already.push(p.id.clone());
            } else {
                let what = part_diff(&c, &p).join(", ");
                let fix = if s.pinned.get(&p.id).is_some_and(|(l, _)| *l == pin.name) { "library.commit shares changes to a part of the library itself" } else { "keep the one there (library.update brings it in), or give yours another name (part.rename) if it is a different part" };
                out.stop(&p.id, "different_part", format!("library {} already has a part {} that differs ({what}), and it is never replaced from here; {fix}", pin.name, q.id));
            }
            continue;
        }
        out.rows[at]["in_library"] = json!("no");
        if let Some((_, q)) = held.clone().find(|(_, q)| !p.mpn.trim().is_empty() && q.mpn.trim().eq_ignore_ascii_case(p.mpn.trim())) {
            out.rows[at]["same_number"] = json!(q.id);
            out.warnings.push(format!("{}: library {} has {} with the same manufacturer's part number {}; send yours only if it is meant to be a second one", p.id, pin.name, q.id, p.mpn));
        }
        new.push(p);
    }
    // One name is one footprint in a library file: the same drawing is shared, another refused.
    let kept: Vec<&pcb::Footprint> = theirs.libraries.get(&out.file).into_iter().flat_map(|c| c.all_footprints()).collect();
    let mut shared: Vec<Option<&pcb::Footprint>> = vec![];
    for (n, p) in new.iter().enumerate() {
        let name = &p.footprint.name;
        let named = |f: &pcb::Footprint| !name.is_empty() && f.name.eq_ignore_ascii_case(name);
        let drawn = canon(&p.footprint);
        let mut alike = kept.iter().filter(|f| named(f)).peekable();
        let taken = alike.peek().is_some();
        let same = alike.find(|f| canon(&their(&out.file, &Part { footprint: (**f).clone(), ..Part::default() }, &mut pool).footprint) == drawn).copied();
        if let Some(q) = new[..n].iter().find(|q| named(&q.footprint) && canon(&q.footprint) != drawn) {
            out.stop(&p.id, "different_footprint", format!("it and {} each have a footprint named {name}, drawn differently; choose one of them for both (part.footprint.use), or give one another name (footprint.rename)", q.id));
        } else if taken && same.is_none() {
            out.stop(&p.id, "different_footprint", format!("library {} already has a footprint {name} that is drawn differently, and it is never replaced from here; choose that one for the part (part.footprint.use), or give yours another name (footprint.rename)", pin.name));
        }
        shared.push(same);
    }
    let folder = folder_of(&out.file);
    let libraries = theirs.files.keys().filter(|f| f.ends_with(".cclib") && folder_of(f) == folder);
    let taken = Named::of(libraries.map(|f| cclib::parse_all(std::str::from_utf8(&theirs.remote.bytes(f).ok()?).ok()?).ok()));
    let mut paths = Paths { theirs, taken, file: out.file.clone(), pool: &pool, named: BTreeMap::new(), write: vec![] };
    let mut add = vec![];
    for (mut p, same) in new.into_iter().zip(shared) {
        let stem = if p.footprint.name.is_empty() { p.id.clone() } else { p.footprint.name.clone() };
        p.model3d = paths.place(&p.model3d, &stem);
        match same {
            Some(f) => p.footprint = f.clone(),
            None => for b in &mut p.footprint.bodies { b.file = paths.place(&b.file, &stem) },
        }
        out.sent.push(p.id.clone());
        add.push(p);
    }
    out.write = paths.write;
    if !add.is_empty() && !out.problems.iter().any(|p| p.kind == "different_footprint") {
        if theirs.files.get(&out.file).is_some_and(|mode| !mode.starts_with("100")) {
            return Err(refuse(format!("`{}` in library {} is not an ordinary file; pin the .cclib file itself", out.file, pin.name)));
        }
        let text = if theirs.files.contains_key(&out.file) { theirs.remote.bytes(&out.file).map_err(refuse)? } else { vec![] };
        let text = String::from_utf8(text).map_err(|e| refuse(format!("cannot add to `{}`: {e}", out.file)))?;
        let (text, lines) = cclib::add_to_text(&text, &add).map_err(|e| refuse(format!("cannot add to `{}`: {e}", out.file)))?;
        list_sent(&mut out, &lines, &names);
        out.lines = lines;
        out.write.insert(0, (out.file.clone(), text.into_bytes()));
    }
    Ok(out)
}

/// Put in each part's row the texts of the lines that go out for it, which end with its own line.
/// A text that was not looked at with the part, such as the name its model has there, is now.
fn list_sent(out: &mut Plan, lines: &[String], names: &Names) {
    for of in lines.split_inclusive(|l| l.starts_with("{\"part\":")) {
        let texts = clean::texts(of);
        let Some(id) = texts.iter().find(|t| t.0 == "part name").map(|t| t.1.clone()) else { continue };
        let Some(row) = out.rows.iter().position(|r| r["part"] == id.as_str()) else { continue };
        let before = std::mem::replace(&mut out.rows[row]["sent"], json!(texts));
        for (what, text) in &texts {
            if !before.as_array().is_some_and(|b| b.contains(&json!([what, text]))) { out.hold(&id, what, text, names) }
        }
    }
}

/// Where the 3D models go in the repository: `models/<footprint>.step` beside the library file.
struct Paths<'a> {
    theirs: &'a Theirs,
    /// What the libraries in that folder call their models.
    taken: Named,
    file: String,
    pool: &'a Pool,
    /// Model path in a cleaned part -> path for the library.
    named: BTreeMap<String, String>,
    write: Vec<(String, Vec<u8>)>,
}

impl Paths<'_> {
    fn place(&mut self, path: &str, stem: &str) -> String {
        let Some(bytes) = self.pool.of(path) else { return path.to_string() };
        if let Some(p) = self.named.get(path) {
            return p.clone();
        }
        let stem: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || "._-+".contains(c) { c } else { '-' }).collect();
        let stem = self.taken.stem(stem.trim_start_matches('.'), bytes);
        for n in 1.. {
            let name = format!("models/{stem}{}.step", if n == 1 { String::new() } else { format!("-{n}") });
            let at = beside(&self.file, &name);
            // Any case: two names that differ only in case are one file on many computers.
            if let Some(there) = self.theirs.files.keys().find(|f| f.eq_ignore_ascii_case(&at)) {
                let same = self.theirs.remote.bytes(there).is_ok_and(|b| b == *bytes || step::clean(&b).is_ok_and(|b| b == *bytes));
                if !same { continue }
                let there = there[folder_of(&self.file).len()..].trim_start_matches('/').to_string();
                self.named.insert(path.into(), there.clone());
                return there;
            }
            if self.taken.has(&name) || self.write.iter().any(|(f, _)| f.eq_ignore_ascii_case(&at)) { continue }
            self.write.push((at, bytes.clone()));
            self.named.insert(path.into(), name.clone());
            return name;
        }
        unreachable!("a free name")
    }
}

/// What the part itself lacks, and what in it may not be sent.
fn look(out: &mut Plan, c: &Clean, checked: bool, names: &Names) {
    let p = &c.part;
    let pins: BTreeSet<&str> = p.pins().map(|n| n.number.as_str()).collect();
    let pads = p.footprint.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Pad(_))).count();
    let (no_pad, no_pin) = pairing(pins.iter().copied(), &p.footprint);
    if p.symbol_only() {
        out.stop(&p.id, "no_footprint", "it has no footprint; choose one (part.footprint.use) and send it again".into());
    } else if !no_pad.is_empty() {
        out.stop(&p.id, "pins_without_pad", format!("footprint {} has no pad for pin {}; choose a footprint that fits (part.footprint.use) or correct the pads", p.footprint.name, no_pad.join(", ")));
    }
    for why in &c.models {
        out.stop(&p.id, "model", format!("its 3D model cannot be sent: {why}. Attach it again, or take it off the part (part.model.set)"));
    }
    out.warnings.extend(c.warnings.iter().map(|w| format!("{}: {w}", p.id)));
    let sent: Vec<(String, String)> = clean::texts(&clean::lines(p)).into_iter().filter(|(what, text)| !clean::stand_in(what, text)).collect();
    for (what, text) in &sent { out.hold(&p.id, what, text, names) }
    out.rows.push(json!({
        "part": p.id, "mpn": p.mpn, "pins": pins.len(), "footprint": p.footprint.name, "pads": pads, "pins_without_pad": no_pad, "pads_without_pin": no_pin, "datasheet": p.datasheet,
        "model": p.models().next().is_some(), "verified": checked, "in_library": "not_checked", "sent": sent,
    }));
}

/// A branch name as asked for, if it is one that can be made.
fn branch_of(asked: Option<&str>) -> Result<Option<&str>> {
    let Some(b) = asked.filter(|b| !b.is_empty()) else { return Ok(None) };
    let special = b.eq_ignore_ascii_case("HEAD") || b.starts_with('-') || b.starts_with("refs/");
    if special || git(None, &["check-ref-format", &format!("refs/heads/{b}")]).is_err() {
        let plain = b.replace(|c: char| !c.is_ascii_alphanumeric(), "");
        return Err(refuse(format!("`{b}` is not a `branch` name; use one such as add-{plain}")));
    }
    Ok(Some(b))
}

/// Where a library of the project is, as it may be shown, and whether the user agreed on this
/// computer that it may be used. This contacts nobody.
pub fn address(s: &Session, library: &str) -> Result<(String, bool)> {
    let at = Address::of(&libs::pin_of(s, library)?)?;
    let known = at.known(s);
    Ok((at.shown, known))
}

/// The user gave this address to library.add, so it may be used from now on.
pub(super) fn added(s: &Session, pin: &LibraryPin) {
    // One that cannot be read or noted is asked about by the first check.
    let _ = Address::of(pin).and_then(|at| at.approve(s));
}

/// The address of `pin` once the user agreed to it: a project can name any. `again` tells how to
/// give their yes, where `approve` can.
pub(super) fn agreed(s: &Session, pin: &LibraryPin, approve: Option<&str>, again: &str) -> Result<Address> {
    let at = Address::of(pin)?;
    if approve == Some(&at.shown) { at.approve(s)? }
    if at.known(s) { return Ok(at) }
    let how = if approve.is_some() { again } else { "run library.contribute.check first" };
    Err(refuse(format!("library {} is at \"{}\", which nobody has agreed to use on this computer. Nothing was contacted: the address came with the project, and git may give that server a saved sign-in. Show the user the address, and if they know it and say yes, {how} with `approve_address` set to exactly that text", pin.name, at.shown)))
}

/// The library as it is now and what a send would do to it. Without the library, a plan that says
/// it cannot be reached.
fn survey(s: &Session, a: &Ask, pin: &LibraryPin, at: Address) -> Result<(Plan, Option<Theirs>)> {
    let (url, key) = (at.shown.clone(), at.key.clone());
    match Remote::open(at, branch_of(a.branch.as_deref())?, &s.cache.join(&pin.name), libs::LIMIT) {
        Ok(remote) => {
            let theirs = Theirs::read(remote, pin)?;
            Ok((Plan { key, ..plan(s, a, pin, &url, Some(&theirs))? }, Some(theirs)))
        }
        Err(Trouble::Unreachable(why)) => {
            let mut p = plan(s, a, pin, &url, None)?;
            p.stop("", "unreachable", format!("library {} at {why}, then check again", pin.name));
            Ok((p, None))
        }
        Err(Trouble::Refused(why)) => Err(refuse(format!("library {}: {why}", pin.name))),
    }
}

fn library_of(s: &Session, a: &Ask) -> Result<LibraryPin> {
    let pin = libs::pin_of(s, &a.library)?;
    libs::check_name(&pin.name)?;
    libs::check_path(&pin.path)?;
    Ok(pin)
}

cmd!(CHECK, "library.contribute.check", "Check Parts to Contribute", "Look at library parts before sharing them with library.contribute. It reads the library from its repository with git and changes nothing in the project or the library. The repository's address comes from the project, so an address that was not added or agreed to on this computer is refused before anything is contacted: show it to the user, and when they say yes give exactly that address as `approve_address`. It is then remembered on this computer. Only the Agents panel of the open window asks the person itself: from a script, coppercraft-cli or an MCP client nothing else does, so ask before giving `approve_address`. Each answer of the repository may take 30 seconds. `parts` are library part ids and `library` the name of a git library the project lists. `ready` says whether they can be sent; `problems` lists what stops them (no footprint, a pin with no pad, unsaved changes, a 3D model that cannot be read or cleaned, a text with a private link, a file location, a price or this project's name, a different part or footprint of the same name in the library, a library that cannot be reached), each with the fix. `parts` has a row for each: pins, pads, datasheet link as it is sent (it is not opened), `verified` (whether it was checked here: it is always sent as not verified), whether the library has it, and in `sent` every text that would leave this computer, exactly as it goes out. `left_out` names what stays here, `files` what the commit would write, `commit` its message, author and branch, `url` where it goes, `project_name_in` where this project's name is sent because `project_name_ok` was given, `doubtful` the texts that may hold a price, an email address or a folder and need a look. `digest` stands for all of that: show the user the result, and give the digest to library.contribute when they agree. `lines: true` adds the exact lines that go into the library file.", edits: false, effect: Files,
    example: json!({"parts": ["TLV9061IDBVR"], "library": "team-parts", "approve_address": "https://git.example.com/team/parts.git"}),
    run: |s, v| {
        let a: Ask = params("library.contribute.check", v)?;
        let pin = library_of(s, &a)?;
        let at = agreed(s, &pin, Some(&a.approve_address), "check again")?;
        let (p, _) = survey(s, &a, &pin, at)?;
        let mut out = json!({
            "ready": p.ready(), "library": pin.name, "url": p.url, "file": p.file, "parts": p.rows, "already_there": p.already, "warnings": p.warnings, "left_out": p.left_out,
            "problems": p.problems.iter().map(|x| json!({"part": x.part, "kind": x.kind, "text": x.text})).collect::<Vec<_>>(),
            "files": p.write.iter().map(|(f, b)| json!({"path": f, "bytes": b.len()})).collect::<Vec<_>>(),
            "commit": {"message": p.message(), "author": p.author, "branch": p.branch, "signed": p.signed},
            "project_name_in": p.named.iter().map(|[part, what, text]| json!({"part": part, "what": what, "text": text})).collect::<Vec<_>>(),
            "doubtful": p.doubtful.iter().map(|[part, what, text, why]| json!({"part": part, "what": what, "text": text, "why": why})).collect::<Vec<_>>(),
            "digest": p.ready().then(|| p.digest(&pin.name, a.project_name_ok)),
        });
        if a.lines { out["lines"] = json!(p.lines) }
        Ok(out)
    });

cmd!(SEND, "library.contribute", "Contribute Part", "Send finished library parts to a library shared in git, for everyone who uses it. Run library.contribute.check first with the same params, show the user what it returns, and after their yes give its `digest` here: only what was shown is sent, and anything that changed since is refused with nothing sent. `parts` are library part ids, `library` the name of a git library the project lists (library.add adds one). Only the symbol, footprint, 3D model, name, manufacturer and part number, description, electrical values and datasheet link are sent. Prices, supplier numbers, notes, other parameters, file locations, the project's name and who checked the part stay here, so a part is always sent as not verified. The parts go in one commit on top of the repository's newest one, on `branch` (default its default branch; a new name makes a branch, for a library where changes are reviewed first). A folder library may need `file`, the .cclib the parts go into. Nothing in the library is ever replaced: a part it already has is skipped, a different one with the same id or footprint name is refused. The commit shows your git name and email. The project, its pins and the local checkout do not change; library.update brings the sent part into a project. Refused, with nothing sent, when a part is not ready, the repository cannot be reached or you may not push to it.", edits: false, effect: Files,
    example: json!({"parts": ["TLV9061IDBVR"], "library": "team-parts", "digest": "the digest library.contribute.check gave"}),
    run: |s, v| {
        let a: Ask = params("library.contribute", v)?;
        let pin = library_of(s, &a)?;
        let (p, rev) = send(s, &a, &pin)?;
        Ok(json!({
            "library": pin.name, "url": p.url, "branch": p.branch, "rev": rev, "file": p.file, "sent": p.sent, "already_there": p.already, "warnings": p.warnings, "left_out": p.left_out, "message": p.message(),
            "files": p.write.iter().map(|(f, _)| f).collect::<Vec<_>>(), "next": "library.update {name, apply: true} brings the parts into a project that lists the library. Here, where the project has its own copy, add use_library: true to use the shared one",
        }))
    });

fn send(s: &Session, a: &Ask, pin: &LibraryPin) -> Result<(Plan, String)> {
    let none = |e: String| refuse(format!("nothing was sent: {}", e.trim_start_matches("refused: ")));
    let (p, theirs) = agreed(s, pin, None, "").and_then(|at| survey(s, a, pin, at)).map_err(|e| none(e.to_string()))?;
    if !p.problems.is_empty() {
        return Err(none(p.problems.iter().map(|x| if x.part.is_empty() { x.text.clone() } else { format!("{}: {}", x.part, x.text) }).collect::<Vec<_>>().join("; ")));
    }
    if p.sent.is_empty() {
        return Err(none(format!("library {} already has {}", pin.name, p.already.join(", "))));
    }
    let Some(shown) = a.digest.as_deref() else {
        return Err(none("run library.contribute.check with the same params, show the user what it returns, and after their yes give its `digest`".into()));
    };
    if shown != p.digest(&pin.name, a.project_name_ok) {
        return Err(none("what would be sent is not what was checked, because the parts, the library, who sends them or the params changed since; check again (library.contribute.check) and look at what is sent now".into()));
    }
    let Some(Theirs { remote, files, .. }) = theirs else { return Err(none("the library was not read".into())) };
    let mode = |path: &str| files.get(path).cloned().unwrap_or_else(|| "100644".into());
    let rev = remote.commit(&p.write, mode, &p.message(), &p.author).map_err(|e| none(format!("cannot write the commit: {e}")))?;
    match remote.push(&rev) {
        Ok(()) => Ok((p, rev)),
        Err(Pushed::Moved) => Err(none(format!("someone else added to library {} at the same moment; check again (library.contribute.check) and look at what is sent now", pin.name))),
        Err(Pushed::Refused(e)) => Err(none(format!("cannot push to {} on {} ({e}); check that you may write to it, or give `branch` a new name if that branch only takes reviewed changes", p.branch, pin.name))),
        Err(Pushed::Unknown(e)) => Err(refuse(format!("library {} stopped answering while the parts were sent ({e}). It cannot be told whether they arrived; check again when it answers (library.contribute.check says whether it has them)", pin.name))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_open_part_is_found_whatever_the_case_of_its_id() {
        let mut s = crate::session();
        let mut open = s.library.get("RES-0603").unwrap().clone();
        open.description = "edited".into();
        s.editing.push(open);
        let (_, unsaved) = chosen(&s, "res-0603").unwrap();
        assert!(unsaved.as_deref().is_some_and(|w| w.contains("part.save")), "an open edit is not sent as saved");
        let mut fresh = s.library.get("RES-0603").unwrap().clone();
        fresh.id = "NEW".into();
        fresh.description = "new".into();
        s.editing.push(fresh);
        let (p, unsaved) = chosen(&s, "new").unwrap();
        assert_eq!((p.id.as_str(), p.description.as_str(), unsaved.is_some()), ("NEW", "new", true));
    }
}
