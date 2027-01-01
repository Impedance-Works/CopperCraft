//! Footprints on their own. A footprint belongs to a library file and parts link to it by name,
//! as an Altium schematic library component links to a footprint in a PCB library: one can be
//! made, opened, renamed and deleted with no part, and saving one changes every part that links
//! to it.
//!
//! In memory a part still carries the footprint it links to (cclib.rs). An open footprint is an
//! entry in `Session::editing` with the id `footprint:NAME` and no symbol, so the pad, graphic
//! and body commands of the part editor draw it (`{"part": "footprint:NAME"}`).

use super::choosefp;
use crate::{Command, Error, Result, Session, params};
use coppercraft_model::{pcb, sch};
use coppercraft_parts::{Part, cclib};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub fn all() -> Vec<&'static Command> {
    vec![&FOOTPRINT_LIST, &FOOTPRINT_NEW, &FOOTPRINT_OPEN, &FOOTPRINT_SAVE, &FOOTPRINT_RENAME, &FOOTPRINT_DELETE, &PART_FOOTPRINT_COPY]
}

pub use coppercraft_engine_core::footprints::{Alone, bare, id_of, is_footprint};
use coppercraft_engine_core::MovedModels;
use coppercraft_engine_core::footprints::{same_file, stand_in};

/// Refuse a command about pins, symbols or part fields on a footprint open on its own.
pub(super) fn needs_part(id: &str) -> Result<()> {
    if is_footprint(id) {
        return Err(Error::Refused(format!("`{id}` is a footprint open on its own, with no symbol, pins or part fields; do this on a part that uses it (footprint.list names them), or rename the footprint with footprint.rename")));
    }
    Ok(())
}

/// One footprint of a loaded library, and the parts that link to it.
#[derive(Debug, Clone)]
struct Entry {
    /// "Built-in", "Project", or the library's name in the project.
    library: String,
    file: Option<PathBuf>,
    footprint: pcb::Footprint,
    parts: Vec<String>,
}

impl Entry {
    fn pads(&self) -> usize {
        self.footprint.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Pad(_))).count()
    }
    fn built_in(&self) -> bool {
        self.library == "Built-in"
    }
}

/// An [`Entry`] that copies nothing, for a list that is drawn often.
pub struct Listed<'a> {
    pub library: &'a str,
    pub file: Option<&'a Path>,
    pub footprint: &'a pcb::Footprint,
    pub parts: Vec<&'a str>,
}

/// Every footprint of the loaded libraries whose name `want` accepts, by name then library. Two
/// in one library with the same name and other pads are two entries.
fn entries(s: &Session, want: impl Fn(&str) -> bool) -> Vec<Entry> {
    listed(s, s.project_lib_path().as_deref(), true, want).into_iter().map(|e| Entry { library: e.library.into(), file: e.file.map(Path::to_path_buf), footprint: e.footprint.clone(), parts: e.parts.into_iter().map(String::from).collect() }).collect()
}

/// As [`entries`], borrowed from the session. `own` is the project's library file
/// (`project_lib_path`); the built-in library is left out unless `built_in`.
pub fn listed<'a>(s: &'a Session, own: Option<&'a Path>, built_in: bool, want: impl Fn(&str) -> bool) -> Vec<Listed<'a>> {
    let mut out: Vec<Listed> = vec![];
    let mut at: HashMap<(&str, Option<&Path>, String), Vec<usize>> = Default::default();
    let base = s.library.base.min(s.library.parts.len());
    let parts = s.library.parts.iter().enumerate().skip(if built_in { 0 } else { base }).map(|(i, p)| {
        let (library, file) = match s.pinned.get(&p.id) {
            _ if i < base => ("Built-in", None),
            Some((lib, file)) if !s.project_parts.contains(&p.id) => (lib.as_str(), Some(file.as_path())),
            _ => ("Project", own),
        };
        (library, file, &p.footprint, Some(p.id.as_str()))
    });
    let alone = s.footprints.iter().map(|f| (f.library.as_str(), f.file.as_deref(), &f.part.footprint, None));
    for (library, file, footprint, part) in parts.chain(alone) {
        if footprint.name.is_empty() || !want(&footprint.name) { continue }
        let same = at.entry((library, file, footprint.name.to_lowercase())).or_default();
        let k = match same.iter().find(|&&k| out[k].footprint == footprint) {
            Some(&k) => k,
            None => {
                same.push(out.len());
                out.push(Listed { library, file, footprint, parts: vec![] });
                out.len() - 1
            }
        };
        out[k].parts.extend(part);
    }
    out.sort_by_cached_key(|e| (e.footprint.name.to_lowercase(), e.library, e.file));
    out
}

/// The parts that a footprint can be taken from, by its name in lower case: those that link to
/// it, after stand-ins for footprints on their own. Only names (lower case) that `want` accepts.
pub(super) fn by_name(s: &Session, want: impl Fn(&str) -> bool) -> HashMap<String, Vec<&Part>> {
    let mut out: HashMap<String, Vec<&Part>> = HashMap::new();
    let mut ids = HashSet::new();
    // The last part with an id is the one the id means.
    for p in s.library.parts.iter().rev().filter(|p| ids.insert(p.id.to_lowercase())) {
        let name = p.footprint.name.to_lowercase();
        if !name.is_empty() && want(&name) { out.entry(name).or_default().push(p) }
    }
    for p in s.footprints.iter().map(|f| &f.part) {
        let name = p.footprint.name.to_lowercase();
        if want(&name) && s.footprint_source(&p.id).is_some_and(|q| std::ptr::eq(p, q)) { out.entry(name).or_default().push(p) }
    }
    out.values_mut().for_each(|v| v.reverse());
    out
}

/// `parts` in groups that have the same pads.
pub(super) fn by_pads<'a>(parts: &[&'a Part]) -> Vec<Vec<&'a Part>> {
    let mut out: Vec<Vec<&Part>> = vec![];
    for p in parts {
        match out.iter_mut().find(|g| choosefp::same_pads(&g[0].footprint, &p.footprint)) {
            Some(g) => g.push(p),
            None => out.push(vec![p]),
        }
    }
    out
}

/// What `name` means: a library part's id, or a footprint's name.
pub(super) enum Named<'a> {
    None,
    One(&'a Part),
    /// Several footprints have the name, with different pads: a part for each.
    Several(Vec<String>),
}

pub(super) fn named<'a>(s: &'a Session, name: &str) -> Named<'a> {
    if let Some(p) = s.footprint_source(name) { return Named::One(p) }
    let key = name.to_lowercase();
    let found = by_name(s, |n| n == key).remove(&key).unwrap_or_default();
    match (by_pads(&found), found.last()) {
        (g, _) if g.len() > 1 => Named::Several(g.iter().map(|g| g[g.len() - 1].id.clone()).collect()),
        (_, Some(p)) => Named::One(p),
        _ => Named::None,
    }
}

/// The footprint `name` means, refused when that could be several with different pads.
pub(super) fn one<'a>(s: &'a Session, name: &str) -> Result<Option<&'a Part>> {
    match named(s, name) {
        Named::None => Ok(None),
        Named::One(p) => Ok(Some(p)),
        Named::Several(ids) => Err(Error::Refused(format!("{} footprints named {name} have different pads: give the id of a part that has the one you want, instead of the name ({})", ids.len(), few(&ids)))),
    }
}

/// Up to six names, then how many more.
pub(super) fn few(names: &[String]) -> String {
    let more = names.len().saturating_sub(6);
    format!("{}{}", names[..names.len() - more].join(", "), if more > 0 { format!(" and {more} more") } else { String::new() })
}

/// Which footprint a command means: `footprint`, narrowed by `library` and by a `part` that links to it.
#[derive(Deserialize)]
struct Which { footprint: String, library: Option<String>, part: Option<String> }

/// The one footprint `w` names. A name that means several is refused with the choices, never guessed.
fn find(s: &Session, w: &Which) -> Result<Entry> {
    let name = bare(w.footprint.trim());
    let mut found = entries(s, |n| n.eq_ignore_ascii_case(name));
    if found.is_empty() {
        return Err(Error::Refused(format!("no library has a footprint `{name}`; footprint.list {{\"query\": ...}} finds them, footprint.new starts one")));
    }
    let all = found.clone();
    if let Some(l) = &w.library {
        found.retain(|e| e.library.eq_ignore_ascii_case(l) || e.file.as_deref().is_some_and(|f| same_file(f, Path::new(l))));
    }
    if let Some(p) = &w.part {
        found.retain(|e| e.parts.iter().any(|q| q.eq_ignore_ascii_case(p)));
    }
    // The built-in one gives way to a copy that can be edited.
    if found.iter().any(|e| !e.built_in()) && w.library.is_none() {
        let editable: Vec<pcb::Footprint> = found.iter().filter(|e| !e.built_in()).map(|e| e.footprint.clone()).collect();
        found.retain(|e| !e.built_in() || !editable.contains(&e.footprint));
    }
    if found.len() == 1 {
        return Ok(found.remove(0));
    }
    let list = |v: &[Entry]| v.iter().map(|e| format!("in {} with {} pads, used by {}", e.library, e.pads(), if e.parts.is_empty() { "no part".into() } else { few(&e.parts) })).collect::<Vec<_>>().join("; ");
    Err(Error::Refused(if found.is_empty() {
        format!("no footprint `{name}` matches that `library` and `part`; there is one {}", list(&all))
    } else {
        format!("there are {} footprints named {name}: {}. Say which with `library`, or with `part`, a part that uses it", found.len(), list(&found))
    }))
}

/// A library part with the footprint `name` that `library` holds, or a stand-in when none has it.
pub(super) fn in_library(s: &Session, name: &str, library: &str) -> Result<Part> {
    let e = find(s, &Which { footprint: name.into(), library: Some(library.into()), part: None })?;
    let from = e.parts.iter().rev().filter_map(|id| s.library.get(id)).find(|p| p.footprint == e.footprint);
    Ok(from.cloned().unwrap_or_else(|| stand_in(e.footprint)))
}

/// The library file an entry is changed in.
fn file_of(e: &Entry) -> Result<PathBuf> {
    if e.built_in() {
        return Err(Error::Refused(format!("{} is built in and cannot change; footprint.open makes an editable copy of it", e.footprint.name)));
    }
    e.file.clone().ok_or_else(|| Error::Refused("save the project first (project.save {\"path\": \"design.ccprj\"}); its footprints are kept in <project>.cclib beside it".into()))
}

pub(super) fn read(path: &Path) -> Result<cclib::Contents> {
    if !path.exists() { return Ok(Default::default()) }
    cclib::read(path).map_err(|e| Error::Refused(format!("cannot read {}: {e}", path.display())))
}

pub(super) fn write(s: &Session, path: &Path, c: &mut cclib::Contents) -> Result<MovedModels> {
    super::carry::Carry::new(s, path).write(c)
}

/// A project library's record of a built-in part it uses: a built-in never changes.
fn record_of_builtin(p: &Part) -> bool {
    coppercraft_parts::starter().contains(p)
}

/// The footprint part `id` of `parts` links to, when it is named `name`.
pub(super) fn linked<'a>(parts: &'a [Part], id: &str, name: &str) -> Option<&'a pcb::Footprint> {
    parts.iter().find(|p| p.id.eq_ignore_ascii_case(id)).map(|p| &p.footprint).filter(|f| f.name.eq_ignore_ascii_case(name))
}

/// Write `part`, and the parts that `shared` its footprint, into the library at `path`. The
/// footprint it had there stays, though no part names it any more; that name is returned too.
pub(super) fn write_part(s: &Session, path: &Path, part: &Part, shared: &[Part]) -> Result<(MovedModels, Option<String>)> {
    let mut c = read(path)?;
    let name = &part.footprint.name;
    let had = linked(&c.parts, &part.id, name).cloned();
    c.footprints.retain(|f| !f.name.eq_ignore_ascii_case(name) || had.as_ref().is_some_and(|h| h != f));
    let old = c.parts.iter().find(|p| p.id == part.id).map(|p| p.footprint.clone());
    for p in std::iter::once(part).chain(shared) {
        c.parts.retain(|q| q.id != p.id);
        c.parts.push(p.clone());
    }
    let left = old.filter(|f| !f.name.is_empty() && !f.name.eq_ignore_ascii_case(name) && !c.all_footprints().any(|g| g.name.eq_ignore_ascii_case(&f.name))
        && !coppercraft_parts::starter().iter().any(|p| p.footprint == *f));
    c.footprints.extend(left.clone());
    Ok((write(s, path, &mut c)?, left.map(|f| f.name)))
}

/// Add footprints to the library at `path` (made if missing), but none whose name it has.
pub(super) fn add_to(s: &mut Session, path: &Path, footprints: Vec<pcb::Footprint>) -> Result<()> {
    let mut c = read(path)?;
    let had = c.footprints.len();
    for f in footprints {
        if !c.all_footprints().any(|g| g.name.eq_ignore_ascii_case(&f.name)) {
            c.footprints.push(f);
        }
    }
    if c.footprints.len() > had {
        let moved = write(s, path, &mut c)?;
        s.follow_models(moved);
    }
    Ok(())
}

/// Refuse to link open part `id` to `footprint` when the library it saves to has another one of
/// that name: saving would change that one, and every part that uses it.
pub(super) fn check_link(s: &Session, id: &str, footprint: &pcb::Footprint) -> Result<()> {
    if footprint.name.is_empty() { return Ok(()) }
    let Some(path) = super::part_fp::save_path(s, id).filter(|p| p.is_file()) else { return Ok(()) };
    let c = read(&path)?;
    // Its own, that no other part uses, is replaced as asked.
    let others = || c.parts.iter().filter(|p| !p.id.eq_ignore_ascii_case(id));
    let mut same = others().map(|p| &p.footprint).chain(&c.footprints).filter(|f| f.name.eq_ignore_ascii_case(&footprint.name)).peekable();
    if same.peek().is_none() || same.any(|f| f == footprint) { return Ok(()) }
    let users: Vec<String> = others().filter(|p| p.footprint.name.eq_ignore_ascii_case(&footprint.name)).map(|p| p.id.clone()).collect();
    let (by, from) = if users.is_empty() { ("no part".to_string(), id_of(&footprint.name)) } else { (few(&users), users[0].clone()) };
    Err(Error::Refused(format!("{} already has another footprint named {}, used by {by}, and linking to this one would replace it there. Use that one (\"from\": \"{from}\"), or rename it first (footprint.rename {{\"footprint\": \"{}\", \"to\": a new name}})", path.display(), footprint.name, footprint.name)))
}

/// Load what was just written to library `path`: `changed` are its parts that differ now.
pub(super) fn reload(s: &mut Session, path: &Path, changed: &[Part]) {
    if s.project_lib_path().is_some_and(|own| same_file(&own, path)) {
        for p in changed.iter().filter(|p| s.project_parts.contains(&p.id)).cloned().collect::<Vec<_>>() {
            s.add_project_part(p);
        }
        s.set_project_footprints(path);
    } else {
        s.load_project_parts();
    }
}

/// The open parts and footprints that save to library `path`, by place in `editing`.
pub(super) fn open_from(s: &Session, path: &Path) -> Vec<usize> {
    (0..s.editing.len()).filter(|&i| super::part_fp::save_path(s, &s.editing[i].id).is_some_and(|p| same_file(&p, path))).collect()
}

fn summary(p: &Part) -> Value {
    json!({"footprint": p.footprint.name, "part": p.id, "pads": p.footprint.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Pad(_))).count()})
}

fn check_name(name: &str) -> Result<()> {
    if name.is_empty() || name.contains(['/', '\\', '~', '"']) || is_footprint(name) {
        return Err(Error::Refused("give the footprint a name without slashes, quotes or ~, such as \"SOT23-WIDE\"".into()));
    }
    Ok(())
}

/// Refuse a name that a library footprint or an open one has.
fn check_free(s: &Session, name: &str) -> Result<()> {
    check_name(name)?;
    if let Some(e) = entries(s, |n| n.eq_ignore_ascii_case(name)).first() {
        return Err(Error::Refused(format!("there is a footprint {} already (in {}); choose another name, or open that one with footprint.open", e.footprint.name, e.library)));
    }
    if let Some(p) = s.editing.iter().find(|p| p.footprint.name.eq_ignore_ascii_case(name)) {
        return Err(Error::Refused(format!("`{}`, open and not saved, has a footprint named {} already; choose another name", p.id, p.footprint.name)));
    }
    Ok(())
}

cmd!(FOOTPRINT_LIST, "footprint.list", "Footprints", "List the footprints of the loaded libraries, each with the `library` it is in (\"Built-in\", \"Project\", or a library's name), its pad count and the `parts` that link to it (none for a footprint on its own). `query` keeps the names that contain it, `library` one library, `limit` (default 50) how many are listed; `count` is how many match.", edits: false, effect: Reads,
    example: json!({"query": "SOT", "library": "Built-in", "limit": 50}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] query: String, library: Option<String>, limit: Option<usize> }
        let a: A = params("footprint.list", v)?;
        let query = a.query.trim().to_lowercase();
        let mut found = entries(s, |n| n.to_lowercase().contains(&query));
        found.retain(|e| a.library.as_ref().is_none_or(|l| e.library.eq_ignore_ascii_case(l)));
        let list: Vec<Value> = found.iter().take(a.limit.unwrap_or(50)).map(|e| json!({"footprint": e.footprint.name, "library": e.library, "pads": e.pads(), "parts": e.parts, "description": e.footprint.description})).collect();
        Ok(json!({"count": found.len(), "footprints": list}))
    });

cmd!(FOOTPRINT_NEW, "footprint.new", "New Footprint", "Start a new, empty footprint that belongs to no part. It opens in the footprint editor under the id `footprint:NAME`: draw it with the part.pad, part.graphic and part.body commands, or part.footprint.generate, giving that id as `part`, then footprint.save. It goes into the project's own library, or `library` (the name of a library the project lists). Parts link to it afterwards with part.footprint.use.", edits: true,
    example: json!({"name": "SOT23-WIDE", "description": "SOT-23 with longer pads"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { name: String, #[serde(default)] description: String, library: Option<String> }
        let a: A = params("footprint.new", v)?;
        let name = a.name.trim();
        check_free(s, name)?;
        let file = match a.library.as_deref().filter(|l| !l.eq_ignore_ascii_case("Project")) {
            None => None,
            Some(l) => Some(library_file(s, l)?),
        };
        let part = stand_in(pcb::Footprint { name: name.into(), description: a.description, ..Default::default() });
        s.part_files.remove(&part.id);
        if let Some(f) = &file {
            s.record_part_file(&part.id, f);
        }
        s.footprint_base.insert(part.id.clone(), None);
        let out = summary(&part);
        s.editing.push(part);
        Ok(out)
    });

/// The one .cclib of the library the project lists as `name`.
fn library_file(s: &Session, name: &str) -> Result<PathBuf> {
    let mut files: Vec<&PathBuf> = s.pinned.values().filter(|(l, _)| l.eq_ignore_ascii_case(name)).map(|(_, f)| f).chain(s.footprints.iter().filter(|f| f.library.eq_ignore_ascii_case(name)).filter_map(|f| f.file.as_ref())).collect();
    files.sort();
    files.dedup();
    match files[..] {
        [one] => Ok(one.clone()),
        [] => {
            let names: Vec<&str> = s.project.libraries.iter().map(|l| l.name.as_str()).filter(|n| *n != "project").collect();
            Err(Error::Refused(format!("no library `{name}` with parts or footprints is loaded; the project lists {}. Leave out `library` for the project's own", if names.is_empty() { "none".into() } else { names.join(", ") })))
        }
        _ => Err(Error::Refused(format!("library `{name}` is {} files; open a footprint of the right one instead, or leave out `library` for the project's own", files.len()))),
    }
}

cmd!(FOOTPRINT_OPEN, "footprint.open", "Edit Footprint", "Open a library footprint in the footprint editor by itself, under the id `footprint:NAME`, which the part.pad, part.graphic and part.body commands take as `part`. `library`, or `part` (a part that links to it), says which when several have the name. A footprint of that name already open from the same library opens its tab (`already_open`); one from another library gets its own tab and id (`footprint:NAME#2`, then `#3`, and so on) and saves there. `parts` in the answer are the parts that link to it: footprint.save changes them all. A built-in footprint opens as a copy for the project's library named `as` (default NAME-EDIT). Nothing changes until footprint.save; part.close closes it.", edits: true,
    example: json!({"footprint": "R_0603_1608Metric", "library": "Built-in", "part": "RES-0603", "as": "R_0603-WIDE"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(flatten)] which: Which, #[serde(rename = "as")] new_name: Option<String> }
        let mut a: A = params("footprint.open", v)?;
        let open = |s: &Session, name: &str| s.editing.iter().find(|p| is_footprint(&p.id) && p.footprint.name.eq_ignore_ascii_case(name)).map(summary);
        let open_at = |s: &Session, name: &str, file: Option<&Path>, footprint: &pcb::Footprint| {
            s.editing.iter().position(|p| {
                is_footprint(&p.id) && p.footprint.name.eq_ignore_ascii_case(name)
                    && s.footprint_base.get(&p.id).is_some_and(|b| b.as_ref() == Some(footprint))
                    && match (super::part_fp::save_path(s, &p.id), file) {
                        (Some(a), Some(b)) => same_file(&a, b),
                        (None, None) => true,
                        _ => false,
                    }
            })
        };
        if a.new_name.is_none() && a.which.library.is_none() && a.which.part.is_none()
            && let Some(mut out) = open(s, bare(a.which.footprint.trim()))
        {
            out["already_open"] = json!(true);
            return Ok(out);
        }
        let mut e = find(s, &a.which)?;
        let mut note = None;
        if e.built_in() && a.new_name.is_none() {
            let copy = format!("{}-EDIT", e.footprint.name);
            if entries(s, |n| n.eq_ignore_ascii_case(&copy)).is_empty() && open(s, &copy).is_none() {
                a.new_name = Some(copy);
            } else {
                note = Some(format!("{} is built in and your edited copy {copy} is there already, so that one is open; give `as` to start another", e.footprint.name));
                if let Some(mut out) = open(s, &copy) {
                    (out["already_open"], out["note"]) = (json!(true), json!(note));
                    return Ok(out);
                }
                e = find(s, &Which { footprint: copy, library: None, part: None })?;
            }
        }
        if let Some(name) = a.new_name.as_deref().map(str::trim) {
            check_free(s, name)?;
            let mut part = stand_in(e.footprint.clone());
            (part.id, part.footprint.name) = (id_of(name), name.to_string());
            s.part_files.remove(&part.id);
            // A copy of a library's footprint goes into that library, a built-in's into the project's.
            if let Some(f) = &e.file {
                s.record_part_file(&part.id, f);
            }
            s.footprint_base.insert(part.id.clone(), None);
            let mut out = summary(&part);
            (out["copy_of"], out["parts"]) = (json!(e.footprint.name), json!([]));
            s.editing.push(part);
            return Ok(out);
        }
        let target = e.file.clone().or_else(|| s.project_lib_path());
        if let Some(i) = open_at(s, &e.footprint.name, target.as_deref(), &e.footprint) {
            let mut out = summary(&s.editing[i]);
            out["already_open"] = json!(true);
            return Ok(out);
        }
        // Two open copies of one saved footprint would overwrite each other.
        let same_place = |p: &coppercraft_parts::Part| match (super::part_fp::save_path(s, &p.id), target.as_deref()) {
            (Some(a), Some(b)) => same_file(&a, b),
            (None, None) => true,
            _ => false,
        };
        if let Some(open) = s.editing.iter().find(|p| is_footprint(&p.id) && p.footprint.name.eq_ignore_ascii_case(&e.footprint.name) && same_place(p)) {
            return Err(Error::Refused(format!("{} is open and changed in its library since; save or close that one first (part.close {{\"part\": \"{}\"}})", e.footprint.name, open.id)));
        }
        let base = id_of(&e.footprint.name);
        let mut part = stand_in(e.footprint.clone());
        if s.editing.iter().any(|p| p.id.eq_ignore_ascii_case(&base)) {
            part.id = (2..).map(|n| format!("{base}#{n}")).find(|id| s.editing.iter().all(|p| !p.id.eq_ignore_ascii_case(id))).expect("a free footprint tab id");
        }
        s.part_files.remove(&part.id);
        if let Some(f) = &e.file {
            s.record_part_file(&part.id, f);
        }
        s.footprint_base.insert(part.id.clone(), Some(e.footprint.clone()));
        let mut out = summary(&part);
        (out["library"], out["parts"]) = (json!(e.library), json!(e.parts));
        if let Some(n) = note {
            out["note"] = json!(n);
        }
        s.record_saved_part(&part);
        s.editing.push(part);
        Ok(out)
    });

/// The open footprint `w` names: by tab id, else by name from `library` or `part`, else the one
/// open footprint with that name.
fn save_id(s: &Session, w: &Which) -> Result<String> {
    let raw = w.footprint.trim();
    let wanted = bare(raw);
    if is_footprint(raw) {
        let id = id_of(wanted);
        return Ok(s.editing.iter().find(|p| p.id.eq_ignore_ascii_case(&id)).map_or(id, |p| p.id.clone()));
    }
    if w.library.is_some() || w.part.is_some() {
        let path = file_of(&find(s, w)?)?;
        if let Some(p) = open_from(s, &path).into_iter().map(|i| &s.editing[i]).find(|p| is_footprint(&p.id) && p.footprint.name.eq_ignore_ascii_case(wanted)) {
            return Ok(p.id.clone());
        }
        return Err(Error::Refused(format!("footprint {wanted} from that library is not open; open it with footprint.open first")));
    }
    let as_id = id_of(wanted);
    if s.editing.iter().any(|p| p.id.eq_ignore_ascii_case(&as_id) && is_footprint(&p.id)) {
        return Ok(as_id);
    }
    let mut open: Vec<String> = s.editing.iter().filter(|p| is_footprint(&p.id) && p.footprint.name.eq_ignore_ascii_case(wanted)).map(|p| p.id.clone()).collect();
    open.sort_unstable();
    match open.as_slice() {
        [one] => Ok(one.clone()),
        [] => Ok(as_id),
        many => Err(Error::Refused(format!("{} open footprints are called {wanted}: give one as `footprint` ({}) or say which with `library` or `part`", many.len(), few(many)))),
    }
}

cmd!(FOOTPRINT_SAVE, "footprint.save", "Save Footprint", "Save an open footprint (`footprint`, its name or tab id) into the library it belongs to. When two open footprints have the same name, give its tab id (such as `footprint:NAME#2`), or say which with `library` or `part` (a part that links to it). Every part that links to it takes the saved copy and turns Unverified (`parts_updated`). Components on a board keep theirs until pcb.tools.update_footprint_from_library (`placed` lists them). Refused when the library's copy changed since this one was opened; `replace: true` saves over it.", edits: false, effect: Files,
    example: json!({"footprint": "SOT23-WIDE", "replace": false}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(flatten)] which: Which, #[serde(default)] replace: bool }
        let a: A = params("footprint.save", v)?;
        let id = save_id(s, &a.which)?;
        save(s, &id, a.replace)
    });

/// Save the open footprint `id`; see footprint.save.
pub(super) fn save(s: &mut Session, id: &str, replace: bool) -> Result<Value> {
    let Some(part) = s.editing.iter().find(|p| p.id.eq_ignore_ascii_case(id)).cloned() else {
        let open: Vec<String> = s.editing.iter().filter(|p| is_footprint(&p.id)).map(|p| p.footprint.name.clone()).collect();
        return Err(Error::Refused(format!("footprint `{}` is not open ({}); open it with footprint.open first", bare(id), if open.is_empty() { "none is".into() } else { format!("open: {}", few(&open)) })));
    };
    let new = part.footprint.clone();
    let path = super::part_fp::save_path(s, &part.id).ok_or_else(|| Error::Refused("save the project first (project.save {\"path\": \"design.ccprj\"}); its footprints are kept in <project>.cclib beside it".into()))?;
    let pinned = super::libs::pinned_write_destination(s, &path)?;
    let mut c = read(&path)?;
    let named = |f: &pcb::Footprint| f.name.eq_ignore_ascii_case(&new.name);
    let there = c.parts.iter().filter(|p| !record_of_builtin(p)).map(|p| &p.footprint).chain(&c.footprints).filter(|f| named(f)).cloned().collect::<Vec<_>>();
    // None: every footprint of the name is this one (after a crash, or when told to replace).
    let old = match s.footprint_base.get(&part.id) {
        _ if replace || there.is_empty() => None,
        Some(None) => return Err(Error::Refused(format!("{} has got a footprint named {} since this one was started; send \"replace\": true to save over it and change its parts, or close this one", path.display(), new.name))),
        Some(Some(old)) if there.contains(old) => Some(old.clone()),
        Some(Some(_)) => return Err(Error::Refused(format!("{} changed in {} since it was opened; send \"replace\": true to save over that, or close this one and open it again", new.name, path.display()))),
        None => None,
    };
    let is_old = |f: &pcb::Footprint| old.as_ref().map_or_else(|| named(f), |o| f == o);
    let mut links = 0;
    let mut changed = vec![];
    for p in &mut c.parts {
        if !is_old(&p.footprint) || record_of_builtin(p) { continue }
        links += 1;
        if p.footprint == new { continue }
        p.footprint = new.clone();
        p.verified = None;
        p.checked_against.clear();
        changed.push(p.clone());
    }
    c.footprints.retain(|f| !is_old(f));
    if links == 0 {
        c.footprints.push(new.clone());
    }
    let moved = write(s, &path, &mut c)?;
    reload(s, &path, &changed);
    // Open parts that link to it follow, unless their own copy has edits.
    let mut kept = vec![];
    for i in open_from(s, &path) {
        let p = &mut s.editing[i];
        if p.id == part.id || !named(&p.footprint) || !changed.iter().any(|q| q.id == p.id) { continue }
        if p.footprint != new && !there.contains(&p.footprint) {
            kept.push(p.id.clone());
            continue;
        }
        p.footprint = new.clone();
        p.verified = None;
        p.checked_against.clear();
        let (id, footprint) = (p.id.clone(), new.clone());
        s.update_saved_part(&id, |q| {
            q.footprint = footprint;
            q.verified = None;
            q.checked_against.clear();
        });
    }
    s.footprint_base.insert(part.id.clone(), Some(new.clone()));
    s.record_saved_part(&part);
    s.follow_models(moved);
    crate::autosave::parts_changed(s);
    let placed: Vec<Value> = super::part_fp::placed(s, &new.name).into_iter().map(|(b, d)| json!({"board": b, "designator": d})).collect();
    let mut out = summary(&part);
    out["path"] = json!(path);
    out["parts_updated"] = json!(changed.iter().map(|p| &p.id).collect::<Vec<_>>());
    out["placed"] = json!(placed);
    if !placed.is_empty() {
        out["next"] = json!("pcb.tools.update_footprint_from_library brings the placed components up to date");
    }
    if let Some(lib) = pinned {
        out["library"] = json!(lib);
        out["review"] = json!(format!("git -C {} diff, then commit and push to share the change", path.parent().map(|d| d.display().to_string()).unwrap_or_default()));
    }
    let mut warnings = vec![];
    if out["pads"] == 0 {
        warnings.push(format!("{} has no pads; add them with part.pad.add {{\"part\": \"{}\"}}", new.name, part.id));
    }
    if !kept.is_empty() {
        warnings.push(format!("{} open with other edits to this footprint, which saving there would put back: close {} without saving, or save {} on purpose", if kept.len() == 1 { format!("{} is", kept[0]) } else { format!("{} are", few(&kept)) }, if kept.len() == 1 { "it" } else { "them" }, if kept.len() == 1 { "it" } else { "them" }));
    }
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    Ok(out)
}

/// The id of the open footprint that `which` (the params of `footprint.rename`) names, if it is open.
pub fn open_id(s: &Session, which: &Value) -> Option<String> {
    let w: Which = params("footprint.open", which.clone()).ok()?;
    let i = unsaved(s, &w.footprint).or_else(|| {
        let path = file_of(&find(s, &w).ok()?).ok()?;
        open_from(s, &path).into_iter().find(|&i| is_footprint(&s.editing[i].id) && s.editing[i].footprint.name.eq_ignore_ascii_case(bare(w.footprint.trim())))
    })?;
    Some(s.editing[i].id.clone())
}

/// Give the footprint open on its own at `editing[i]` the name `to`, with all that goes by its id.
fn rename_open(s: &mut Session, i: usize, to: &str) {
    let p = &mut s.editing[i];
    // A new name is free everywhere. With only its capitals changed it keeps its `#2`.
    let old = id_of(&p.footprint.name);
    let twin = if p.footprint.name.eq_ignore_ascii_case(to) { p.id.get(old.len()..).unwrap_or_default() } else { "" };
    let id = id_of(to) + twin;
    let was = std::mem::replace(&mut p.id, id.clone());
    p.footprint.name = to.into();
    s.update_saved_part(&was, |q| (q.id, q.footprint.name) = (id.clone(), to.into()));
    if let Some(f) = s.part_files.get(&was).cloned() { s.part_files.insert(id.clone(), f); }
    if let Some(mut b) = s.footprint_base.get(&was).cloned() {
        if let Some(f) = &mut b { f.name = to.into() }
        s.footprint_base.insert(id, b);
    }
}

/// The place in `editing` of the footprint `name` that is open and was never saved.
fn unsaved(s: &Session, name: &str) -> Option<usize> {
    let i = s.editing.iter().position(|p| p.id.eq_ignore_ascii_case(&id_of(bare(name.trim()))))?;
    matches!(s.footprint_base.get(&s.editing[i].id), Some(None)).then_some(i)
}

cmd!(FOOTPRINT_RENAME, "footprint.rename", "Rename Footprint", "Rename a library footprint to `to`. Every part that links to it keeps its link (`parts`), and so do the components placed from them on the sheets and boards of this project (`placed`). Say which with `library` or `part` when several have the name. The library file is written at once: undo puts back the project, not the library. One that is open and was never saved only changes its name in the editor.", edits: true,
    example: json!({"footprint": "SOT23-WIDE", "to": "SOT23-HAND", "library": "Project", "part": "SOT23-WIDE-PART"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(flatten)] which: Which, to: String }
        let a: A = params("footprint.rename", v)?;
        if let Some(i) = unsaved(s, &a.which.footprint) {
            let (old, to) = (s.editing[i].footprint.name.clone(), a.to.trim());
            if to.eq_ignore_ascii_case(&old) { check_name(to)? } else { check_free(s, to)? }
            rename_open(s, i, to);
            return Ok(json!({"footprint": to, "was": old, "parts": [], "placed": []}));
        }
        let e = find(s, &a.which)?;
        let path = file_of(&e)?;
        let (old, to) = (e.footprint.name.clone(), a.to.trim().to_string());
        if to.eq_ignore_ascii_case(&old) { check_name(&to)? } else { check_free(s, &to)? }
        super::libs::pinned_write_destination(s, &path)?;
        let mut c = read(&path)?;
        let mut changed = vec![];
        for p in c.parts.iter_mut().filter(|p| p.footprint == e.footprint && !record_of_builtin(p)) {
            p.footprint.name = to.clone();
            changed.push(p.clone());
        }
        let mut found = !changed.is_empty();
        for f in c.footprints.iter_mut().filter(|f| **f == e.footprint) {
            f.name = to.clone();
            found = true;
        }
        if !found {
            return Err(Error::Refused(format!("{old} is not in {} any more, or changed there; save the project or reopen it, then try again", path.display())));
        }
        let moved = write(s, &path, &mut c)?;
        // What is open follows, with any edits it has.
        for i in open_from(s, &path) {
            let p = &mut s.editing[i];
            let linked = changed.iter().any(|q| q.id == p.id);
            if !p.footprint.name.eq_ignore_ascii_case(&old) || !(linked || is_footprint(&p.id)) { continue }
            if linked {
                p.footprint.name = to.clone();
                let id = p.id.clone();
                s.update_saved_part(&id, |q| q.footprint.name = to.clone());
            } else {
                rename_open(s, i, &to);
            }
        }
        reload(s, &path, &changed);
        s.follow_models(moved);
        // And what was placed from it.
        let links = |id: &str| id.eq_ignore_ascii_case(&id_of(&old)) || changed.iter().any(|p| p.id.eq_ignore_ascii_case(id));
        let mut placed: Vec<String> = vec![];
        for sheet in &mut s.project.sheets {
            // Look first: a sheet with none of them is left as it is.
            if !sheet.items.iter().any(|i| matches!(&i.kind, sch::Kind::Component(c) if links(choosefp::chosen_id(c).unwrap_or(&c.lib_ref)))) { continue }
            for item in &mut sheet.items {
                let sch::Kind::Component(c) = &mut item.kind else { continue };
                if !links(choosefp::chosen_id(c).unwrap_or(&c.lib_ref)) { continue }
                if choosefp::rename(c, &old, &to) && !placed.contains(&c.designator) { placed.push(c.designator.clone()) }
            }
        }
        let on_board: Vec<String> = placed.iter().flat_map(|d| coppercraft_connect::channels::names(&s.project, d)).collect();
        for b in &mut s.project.boards {
            for i in 0..b.components.len() {
                let c = &b.components[i];
                if on_board.contains(&c.designator) && c.footprint.name.eq_ignore_ascii_case(&old) {
                    b.components[i].footprint.name = to.clone();
                }
            }
        }
        placed.sort();
        Ok(json!({"footprint": to, "was": old, "library": e.library, "parts": changed.iter().map(|p| &p.id).collect::<Vec<_>>(), "placed": placed}))
    });

cmd!(FOOTPRINT_DELETE, "footprint.delete", "Delete Footprint", "Delete a footprint that nothing uses from its library. Refused, naming them, while parts link to it or placed components were given it; give those another footprint first (part.footprint.use, sch.tools.footprint_manager.set). Say which with `library` when several have the name. The library file is written at once and undo does not bring the footprint back.", edits: false, effect: Files,
    example: json!({"footprint": "SOT23-WIDE", "library": "Project"}),
    run: |s, v| {
        let w: Which = params("footprint.delete", v)?;
        if let Some(i) = unsaved(s, &w.footprint) {
            let p = &s.editing[i];
            return Err(Error::Refused(format!("{} is open and not saved, so no library has it yet; part.close {{\"part\": \"{}\"}} drops it", p.footprint.name, p.id)));
        }
        let e = find(s, &w)?;
        let name = &e.footprint.name;
        let path = file_of(&e)?;
        super::libs::pinned_write_destination(s, &path)?;
        let mut c = read(&path)?;
        // The file may hold parts that were never loaded.
        let users: Vec<String> = c.parts.iter().filter(|p| p.footprint == e.footprint).map(|p| p.id.clone()).collect();
        if !users.is_empty() {
            return Err(Error::Refused(format!("{name} is used by {}: give {} another footprint first (part.open, part.footprint.use, part.save)", few(&users), if users.len() == 1 { "it" } else { "them" })));
        }
        let mut chosen: Vec<String> = s.project.sch_components().filter(|(_, c)| choosefp::chosen_id(c).is_some_and(|id| id.eq_ignore_ascii_case(&id_of(name)))).map(|(_, c)| c.designator.clone()).collect();
        chosen.sort();
        chosen.dedup();
        if !chosen.is_empty() {
            return Err(Error::Refused(format!("{name} was chosen for {} on the schematic: choose another footprint there first (sch.tools.footprint_manager.set)", few(&chosen))));
        }
        let editing: Vec<String> = open_from(s, &path).into_iter().map(|i| &s.editing[i]).filter(|p| p.footprint.name.eq_ignore_ascii_case(name)).map(|p| p.id.clone()).collect();
        if let Some(id) = editing.first() {
            return Err(Error::Refused(format!("{name} is open in the editor ({}): close it first (part.close {{\"part\": \"{id}\"}})", few(&editing))));
        }
        let had = c.footprints.len();
        c.footprints.retain(|f| *f != e.footprint);
        if c.footprints.len() == had {
            return Err(Error::Refused(format!("{name} is not in {} any more, or changed there; save the project or reopen it, then try again", path.display())));
        }
        let moved = write(s, &path, &mut c)?;
        reload(s, &path, &[]);
        s.follow_models(moved);
        Ok(json!({"deleted": name, "library": e.library, "path": path}))
    });

cmd!(PART_FOOTPRINT_COPY, "part.footprint.copy", "Make a Copy for This Part Only", "Give a part its own copy of the footprint it links to, named `name` (default the footprint's name with the part's id after it), so that edits to it change no other part. The pads stay as they are, so the part's verification does too. A part that is not open is opened. The footprint it had stays in the library. `edits: true` takes the shared footprint as it is drawn now in its own editor (footprint.open), not saved, and closes that one: the way to keep those edits for this part alone. Save with part.save.", edits: true,
    example: json!({"part": "RES-0603-WIDE", "name": "R_0603-WIDE", "edits": false}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, name: Option<String>, #[serde(default)] edits: bool }
        let a: A = params("part.footprint.copy", v)?;
        needs_part(&a.part)?;
        if !s.editing.iter().any(|p| p.id.eq_ignore_ascii_case(&a.part))
            && let Some(id) = s.library.get(&a.part).map(|p| p.id.clone()).filter(|id| s.project_parts.contains(id) || s.pinned.contains_key(id))
        {
            s.run_within("part.open", json!({"part": id}))?;
        }
        let p = super::part::open_part(s, &a.part)?;
        if p.symbol_only() {
            return Err(Error::Refused(format!("`{}` has no footprint to copy; choose one with part.footprint.use", p.id)));
        }
        let (id, old) = (p.id.clone(), p.footprint.name.clone());
        let name = match a.name.as_deref().map(str::trim) {
            Some(n) => { check_free(s, n)?; n.to_string() }
            None => {
                let base = format!("{old}-{id}").replace(['/', '\\', '~', '"'], "-");
                let base = if is_footprint(&base) { bare(&base).to_string() } else { base };
                std::iter::once(base.clone()).chain((2..).map(|k| format!("{base}-{k}"))).find(|n| check_free(s, n).is_ok()).expect("a free name")
            }
        };
        let drawn = if a.edits {
            let shared = s.editing.iter().find(|q| is_footprint(&q.id) && q.footprint.name.eq_ignore_ascii_case(&old)).filter(|q| {
                super::part_fp::save_path(s, &q.id).zip(super::part_fp::save_path(s, &id)).is_none_or(|(a, b)| same_file(&a, &b))
            });
            let shared = shared.ok_or_else(|| Error::Refused(format!("{old} is not open on its own, so it has no edits to take; leave out `edits`, or open it with footprint.open {{\"footprint\": \"{old}\", \"part\": \"{id}\"}}")))?;
            Some((shared.id.clone(), shared.footprint.clone()))
        } else {
            None
        };
        let p = super::part::open_part(s, &id)?;
        if let Some(f) = drawn.as_ref().map(|(_, f)| f.clone()).filter(|f| *f != p.footprint) {
            p.footprint = f;
            p.verified = None;
            p.checked_against.clear();
        }
        p.footprint.name = name;
        let mut out = super::part::summary(p);
        if let Some((shared, _)) = drawn {
            s.editing.retain(|q| q.id != shared);
            crate::autosave::parts_changed(s);
        }
        out["copy_of"] = json!(old);
        Ok(out)
    });
