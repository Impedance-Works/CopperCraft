//! `.cclib`: a library in one file. Line 1 is the header `{"format":"cclib 1"}`, then one line
//! per object: every distinct symbol (`{"symbol":{"id":..,"symbol":{..}}}`), every distinct
//! footprint, then every part. A part line names its symbol, footprint and units by id, so two
//! hundred 0603 resistors share one footprint line. Objects are sorted by id within their kind,
//! keys are in a fixed order, lines end in LF and so does the file: saving twice gives the same
//! bytes, and changing a shared footprint changes one line.
//!
//! In memory a [`Part`] keeps its own symbol and footprint, so nothing else changes; sharing
//! happens only here. Footprints are shared by name (`R_0603_1608Metric`); a footprint of the
//! same name with different geometry (a part that was edited alone) gets `name~<hash>` for its
//! id. Symbols are shared when identical and take the smallest part id that uses them.
//!
//! A footprint line may stand alone: a footprint belongs to the library, not to a part, so one
//! that no part names is kept. [`read`] gives those beside the parts, and [`save`] and
//! [`merge_into`], which are only told about parts, keep the ones the file has.

use crate::{Error, Part};
use coppercraft_model::pcb::Footprint;
use coppercraft_model::sch::Symbol;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;

pub const FORMAT: &str = "cclib 1";
pub const EXT: &str = "cclib";

fn hash(s: &str) -> String {
    Sha256::digest(s.as_bytes()).iter().take(4).map(|b| format!("{b:02x}")).collect()
}

fn js<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string(v).expect("library objects serialize")
}

/// The ids shared objects get: one id per distinct content, stable while the content's group is.
struct Interner {
    /// content text -> id
    ids: BTreeMap<String, String>,
    /// id -> content text, in sorted order for output
    out: BTreeMap<String, String>,
}

impl Interner {
    /// `names` are (content, preferred id) pairs; for each preferred id the most used content
    /// takes it and the others get `id~hash`.
    fn new(names: Vec<(String, String)>) -> Interner {
        let mut by_name: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
        for (content, name) in names {
            *by_name.entry(name).or_default().entry(content).or_default() += 1;
        }
        let (mut ids, mut out) = (BTreeMap::new(), BTreeMap::new());
        for (name, contents) in by_name {
            // Most used first; ties go to the smaller hash so the choice does not depend on part order.
            let mut v: Vec<(String, usize)> = contents.into_iter().collect();
            v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| hash(&a.0).cmp(&hash(&b.0))));
            for (i, (content, _)) in v.into_iter().enumerate() {
                let id = if i == 0 { name.clone() } else { format!("{name}~{}", hash(&content)) };
                ids.insert(content.clone(), id.clone());
                out.insert(id, content);
            }
        }
        Interner { ids, out }
    }
}

/// What a library file holds.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Contents {
    pub parts: Vec<Part>,
    /// The footprints no part names.
    pub footprints: Vec<Footprint>,
}

impl Contents {
    /// The path of every 3D model named in the file, to change.
    pub fn models_mut(&mut self) -> impl Iterator<Item = &mut String> {
        let alone = self.footprints.iter_mut().flat_map(|f| &mut f.bodies).map(|b| &mut b.file).filter(|f| !f.is_empty());
        self.parts.iter_mut().flat_map(Part::models_mut).chain(alone)
    }

    /// Every footprint in the file, once for each part that names it and once for each that stands alone.
    pub fn all_footprints(&self) -> impl Iterator<Item = &Footprint> {
        self.parts.iter().map(|p| &p.footprint).chain(&self.footprints)
    }
}

/// The text of a library holding `parts` (sorted by id; a later part replaces an earlier one with the same id).
pub fn to_text(parts: &[Part]) -> String {
    text_with(parts, &[])
}

/// The text of a library holding `parts`, and `footprints` whether or not a part names them.
pub fn text_with(parts: &[Part], footprints: &[Footprint]) -> String {
    let mut by_id: BTreeMap<&str, &Part> = BTreeMap::new();
    for p in parts {
        by_id.insert(p.id.as_str(), p);
    }
    // Symbols: identical content shares one id, named after the smallest part id using it.
    let mut sym_names: Vec<(String, String)> = vec![];
    let mut first_user: BTreeMap<String, String> = BTreeMap::new();
    for p in by_id.values() {
        for (i, s) in std::iter::once(&p.symbol).chain(p.units.iter()).enumerate() {
            let c = js(s);
            let e = first_user.entry(c.clone()).or_insert_with(|| if i == 0 { p.id.clone() } else { format!("{}.{i}", p.id) });
            sym_names.push((c, e.clone()));
        }
    }
    let syms = Interner::new(sym_names);
    let fps = Interner::new(by_id.values().map(|p| &p.footprint).chain(footprints).map(|f| (js(f), if f.name.is_empty() { "footprint".to_string() } else { f.name.clone() })).collect());
    let mut s = format!("{{\"format\":\"{FORMAT}\"}}\n");
    for (id, c) in &syms.out {
        s += &format!("{{\"symbol\":{{\"id\":{},\"symbol\":{c}}}}}\n", js(id));
    }
    for (id, c) in &fps.out {
        s += &format!("{{\"footprint\":{{\"id\":{},\"footprint\":{c}}}}}\n", js(id));
    }
    for p in by_id.values() {
        s += &part_line(p, &fps.ids[&js(&p.footprint)], |y| syms.ids[&js(y)].clone());
    }
    s
}

/// The line of `p`, which names its footprint and symbols by the ids given.
fn part_line(p: &Part, footprint: &str, symbol: impl Fn(&Symbol) -> String) -> String {
    let mut v = serde_json::to_value(p).expect("parts serialize");
    let o = v.as_object_mut().unwrap();
    o.insert("symbol".into(), json!(symbol(&p.symbol)));
    o.insert("footprint".into(), json!(footprint));
    if !p.units.is_empty() {
        o.insert("units".into(), json!(p.units.iter().map(symbol).collect::<Vec<_>>()));
    }
    format!("{{\"part\":{v}}}\n")
}

/// The text of a library with `parts` added, and the lines that were added. Every line the library
/// has stays as it is, byte for byte, and new ones end the way its lines do: an identical symbol or footprint is named, not repeated.
/// Refused when it already has a part with one of their ids. An empty `text` is a new library.
pub fn add_to_text(text: &str, parts: &[Part]) -> Result<(String, Vec<String>), Error> {
    let head = format!("{{\"format\":\"{FORMAT}\"}}\n");
    let text = if text.trim().is_empty() { head.as_str() } else { text };
    let have = parse(text)?;
    let end = if text.lines().next().is_some_and(|l| text[l.len()..].starts_with("\r\n")) { "\r\n" } else { "\n" };
    // Each line with its place in the order: symbols, footprints, parts, by id. The header has none.
    let mut lines: Vec<(Option<(u8, String)>, String)> = vec![];
    let (mut symbols, mut footprints): (BTreeMap<String, String>, BTreeMap<String, String>) = Default::default();
    for line in text.split_inclusive('\n') {
        let v: Value = serde_json::from_str(line).unwrap_or_default();
        let id = |kind: &str| v[kind]["id"].as_str().map(str::to_string);
        let key = if let Some(id) = id("symbol") {
            symbols.entry(js(&serde_json::from_value::<Symbol>(v["symbol"]["symbol"].clone())?)).or_insert_with(|| id.clone());
            Some((0, id))
        } else if let Some(id) = id("footprint") {
            footprints.entry(js(&serde_json::from_value::<Footprint>(v["footprint"]["footprint"].clone())?)).or_insert_with(|| id.clone());
            Some((1, id))
        } else {
            id("part").map(|id| (2, id))
        };
        lines.push((key, if line.ends_with('\n') { line.into() } else { format!("{line}{end}") }));
    }
    let mut added = vec![];
    let mut put = |key: (u8, String), line: String| {
        let line = format!("{}{end}", line.trim_end());
        added.push(line.trim_end().to_string());
        let at = lines.iter().position(|(k, _)| k.as_ref().is_some_and(|k| *k > key)).unwrap_or(lines.len());
        lines.insert(at, (Some(key), line));
    };
    // A name that another content has takes `~hash`, as a new file does.
    let name = |ids: &mut BTreeMap<String, String>, content: &str, wanted: &str| {
        let id = if ids.values().any(|i| i == wanted) { format!("{wanted}~{}", hash(content)) } else { wanted.to_string() };
        ids.insert(content.to_string(), id.clone());
        id
    };
    let mut sorted: Vec<&Part> = parts.iter().collect();
    sorted.sort_by(|a, b| a.id.cmp(&b.id));
    for (n, p) in sorted.iter().enumerate() {
        if have.iter().any(|q| q.id == p.id) || n > 0 && sorted[n - 1].id == p.id {
            return Err(Error::Format { found: format!("a second part {}", p.id) });
        }
        for (i, y) in std::iter::once(&p.symbol).chain(&p.units).enumerate() {
            let c = js(y);
            if !symbols.contains_key(&c) {
                let id = name(&mut symbols, &c, &if i == 0 { p.id.clone() } else { format!("{}.{i}", p.id) });
                put((0, id.clone()), format!("{{\"symbol\":{{\"id\":{},\"symbol\":{c}}}}}\n", js(&id)));
            }
        }
        let c = js(&p.footprint);
        if !footprints.contains_key(&c) {
            let id = name(&mut footprints, &c, if p.footprint.name.is_empty() { "footprint" } else { &p.footprint.name });
            put((1, id.clone()), format!("{{\"footprint\":{{\"id\":{},\"footprint\":{c}}}}}\n", js(&id)));
        }
        put((2, p.id.clone()), part_line(p, &footprints[&c], |y| symbols[&js(y)].clone()));
    }
    let out: String = lines.into_iter().map(|(_, l)| l).collect();
    let n = parse(&out)?.len();
    if n != have.len() + parts.len() {
        return Err(Error::Format { found: format!("{n} parts where {} were expected", have.len() + parts.len()) });
    }
    Ok((out, added))
}

fn bad(line: usize, msg: impl std::fmt::Display) -> Error {
    Error::Format { found: format!("line {line}: {msg}") }
}

/// Read a library's text into parts, sorted by id.
pub fn parse(text: &str) -> Result<Vec<Part>, Error> {
    Ok(parse_all(text)?.parts)
}

/// Read a library's text: its parts, sorted by id, and the footprints no part names.
pub fn parse_all(text: &str) -> Result<Contents, Error> {
    let mut lines = text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty());
    let (_, head) = lines.next().ok_or_else(|| Error::Format { found: "an empty file".into() })?;
    let h: Value = serde_json::from_str(head)?;
    let f = h.get("format").and_then(Value::as_str).unwrap_or("");
    if f != FORMAT {
        return Err(Error::Format { found: f.to_string() });
    }
    let (mut syms, mut fps): (BTreeMap<String, Symbol>, BTreeMap<String, Footprint>) = Default::default();
    let (mut sym_at, mut fp_at): (BTreeMap<String, usize>, BTreeMap<String, usize>) = Default::default();
    let mut raw = vec![];
    for (n, l) in lines {
        let v: Value = serde_json::from_str(l)?;
        let o = v.as_object().filter(|o| o.len() == 1).ok_or_else(|| bad(n + 1, "expected a one-key object"))?;
        let (kind, body) = o.iter().next().unwrap();
        match kind.as_str() {
            "symbol" => {
                let id = body["id"].as_str().ok_or_else(|| bad(n + 1, "a symbol with no id"))?.to_string();
                if let Some(was) = sym_at.insert(id.clone(), n + 1) {
                    return Err(bad(n + 1, format!("a second symbol `{id}`, which line {was} also has")));
                }
                syms.insert(id, serde_json::from_value(body["symbol"].clone())?);
            }
            "footprint" => {
                let id = body["id"].as_str().ok_or_else(|| bad(n + 1, "a footprint with no id"))?.to_string();
                if let Some(was) = fp_at.insert(id.clone(), n + 1) {
                    return Err(bad(n + 1, format!("a second footprint `{id}`, which line {was} also has")));
                }
                fps.insert(id, serde_json::from_value(body["footprint"].clone())?);
            }
            "part" if !body.is_object() => return Err(bad(n + 1, "a part that is not an object with an id, a symbol and a footprint: get a new copy of the library, or remove the line")),
            "part" => raw.push((n + 1, body.clone())),
            other => return Err(bad(n + 1, format!("unknown kind `{other}`"))),
        }
    }
    let mut parts = vec![];
    let mut named = std::collections::BTreeSet::new();
    for (n, mut v) in raw {
        let o = v.as_object_mut().unwrap();
        let sid = o.get("symbol").and_then(Value::as_str).unwrap_or("").to_string();
        let fid = o.get("footprint").and_then(Value::as_str).unwrap_or("").to_string();
        let id = o.get("id").and_then(Value::as_str).unwrap_or("?").to_string();
        let sym = syms.get(&sid).ok_or_else(|| bad(n, format!("part {id} uses symbol `{sid}`, which is not in the file")))?;
        let fp = fps.get(&fid).ok_or_else(|| bad(n, format!("part {id} uses footprint `{fid}`, which is not in the file")))?;
        let units: Vec<Value> = match o.remove("units") {
            Some(Value::Array(a)) => a.iter().map(|u| u.as_str().and_then(|u| syms.get(u)).map(|s| serde_json::to_value(s).unwrap()).ok_or_else(|| bad(n, format!("part {id} has a unit symbol that is not in the file")))).collect::<Result<_, _>>()?,
            _ => vec![],
        };
        o.insert("symbol".into(), serde_json::to_value(sym)?);
        o.insert("footprint".into(), serde_json::to_value(fp)?);
        if !units.is_empty() {
            o.insert("units".into(), Value::Array(units));
        }
        parts.push(serde_json::from_value::<Part>(v)?);
        named.insert(fid);
    }
    parts.sort_by(|a, b| a.id.cmp(&b.id));
    // A blank footprint is what a part without one has: on its own it is nothing.
    let footprints = fps.into_iter().filter(|(id, f)| !named.contains(id) && !f.name.is_empty()).map(|(_, f)| f).collect();
    Ok(Contents { parts, footprints })
}

pub fn load(path: &Path) -> Result<Vec<Part>, Error> {
    parse(&std::fs::read_to_string(path)?)
}

/// Read a library file: its parts and the footprints no part names.
pub fn read(path: &Path) -> Result<Contents, Error> {
    parse_all(&std::fs::read_to_string(path)?)
}

/// Write a library file holding `parts`, keeping the footprints of an older one that no part names.
pub fn save(path: &Path, parts: &[Part]) -> Result<(), Error> {
    write(path, parts, &read(path).unwrap_or_default().footprints)
}

/// Write a library file holding exactly `parts` and `footprints`, replacing any older one
/// (through a temporary name, so a crash leaves the old file).
pub fn write(path: &Path, parts: &[Part], footprints: &[Footprint]) -> Result<(), Error> {
    use std::io::Write;

    let parent = path.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."));
    // A name that says whose it is, so it is not taken for a user's file if it is left behind.
    let prefix = format!(".{}.tmp", path.file_name().unwrap_or_default().to_string_lossy());
    // A temporary file is private to its owner unless told otherwise; the system's umask still applies.
    #[cfg(unix)]
    let mut tmp = tempfile::Builder::new().prefix(&prefix).permissions(std::os::unix::fs::PermissionsExt::from_mode(0o666)).tempfile_in(parent)?;
    #[cfg(not(unix))]
    let mut tmp = tempfile::Builder::new().prefix(&prefix).tempfile_in(parent)?;
    if let Ok(metadata) = path.metadata() {
        tmp.as_file().set_permissions(metadata.permissions())?;
    }
    tmp.write_all(text_with(parts, footprints).as_bytes())?;
    tmp.persist(path).map_err(|error| error.error)?;
    Ok(())
}

/// Add `parts` to the library file at `path` (made if missing), replacing parts with the same id.
pub fn merge_into(path: &Path, parts: impl IntoIterator<Item = Part>) -> Result<(), Error> {
    let mut all = if path.exists() { load(path)? } else { vec![] };
    for p in parts {
        all.retain(|q| q.id != p.id);
        all.push(p);
    }
    save(path, &all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_that_is_no_object_is_refused_with_its_number() {
        for kind in ["part", "symbol", "footprint"] {
            for body in ["5", "null", "[]", "\"R1\""] {
                let said = parse(&format!("{{\"format\":\"{FORMAT}\"}}\n{{\"{kind}\":{body}}}\n")).unwrap_err().to_string();
                assert!(said.contains("line 2") && said.contains(kind), "{kind} {body}: {said}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_library_has_the_permissions_of_other_files_and_keeps_its_own() {
        use std::os::unix::fs::PermissionsExt;

        let folder = tempfile::tempdir().unwrap();
        let mode = |path: &Path| path.metadata().unwrap().permissions().mode() & 0o777;
        let (library, other) = (folder.path().join("parts.cclib"), folder.path().join("board.ccpcb"));
        std::fs::write(&other, "").unwrap();
        save(&library, &[]).unwrap();
        assert_eq!(mode(&library), mode(&other), "a new library opens for the same people as any other new file");

        std::fs::set_permissions(&library, std::fs::Permissions::from_mode(0o640)).unwrap();
        save(&library, &[]).unwrap();
        assert_eq!(mode(&library), 0o640, "a replaced library keeps its permissions");
    }

    #[cfg(unix)]
    #[test]
    fn saving_does_not_open_a_predictable_temporary_path() {
        let folder = tempfile::tempdir().unwrap();
        let library = folder.path().join("parts.cclib");
        let other = folder.path().join("keep.txt");
        std::fs::write(&other, "unchanged").unwrap();
        std::os::unix::fs::symlink(&other, library.with_extension("cclib.tmp")).unwrap();

        save(&library, &[]).unwrap();

        assert_eq!(std::fs::read_to_string(other).unwrap(), "unchanged");
        assert!(load(&library).unwrap().is_empty());
    }

    /// The built-ins plus five more 0402 resistors on the shared footprint.
    fn lib() -> Vec<Part> {
        let mut parts = crate::builtin();
        let r = parts.iter().find(|p| p.id == "RES-0402").unwrap().clone();
        parts.extend((1..=5).map(|i| Part { id: format!("RES-0402-{i}"), ..r.clone() }));
        parts
    }

    #[test]
    fn round_trip_gives_identical_bytes_and_parts() {
        let parts = lib();
        let text = to_text(&parts);
        let back = parse(&text).unwrap();
        assert_eq!(to_text(&back), text, "saving twice gives the same bytes");
        let mut want = parts.clone();
        want.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(back, want);
        assert!(text.ends_with('\n') && !text.contains('\r'));
    }

    #[test]
    fn identical_footprints_share_one_line() {
        let parts = lib();
        let text = to_text(&parts);
        let fp_lines = text.lines().filter(|l| l.starts_with("{\"footprint\"")).count();
        let part_lines = text.lines().filter(|l| l.starts_with("{\"part\"")).count();
        assert_eq!(part_lines, parts.len());
        assert!(fp_lines < part_lines, "{fp_lines} footprint lines for {part_lines} parts");
        // Many copies of one part under different ids add part lines only.
        let mut many = parts.clone();
        let r = parts.iter().find(|p| p.id == "RES-0402").unwrap().clone();
        for i in 0..200 {
            many.push(Part { id: format!("RX-{i}"), ..r.clone() });
        }
        let more = to_text(&many);
        assert_eq!(more.lines().filter(|l| l.starts_with("{\"footprint\"")).count(), fp_lines);
        assert_eq!(more.lines().filter(|l| l.starts_with("{\"symbol\"")).count(), text.lines().filter(|l| l.starts_with("{\"symbol\"")).count());
    }

    #[test]
    fn changing_a_shared_footprint_changes_one_line_of_the_file() {
        let parts = lib();
        let before = to_text(&parts);
        let name = "R_0402_1005Metric";
        let mut changed = parts.clone();
        let mut users = 0;
        for p in changed.iter_mut().filter(|p| p.footprint.name == name) {
            p.footprint.description.push_str(" edited");
            users += 1;
        }
        assert!(users > 1, "several parts use {name}");
        let after = to_text(&changed);
        let (a, b): (Vec<_>, Vec<_>) = (before.lines().collect(), after.lines().collect());
        assert_eq!(a.len(), b.len());
        let diff = a.iter().zip(&b).filter(|(x, y)| x != y).count();
        assert_eq!(diff, 1, "one shared footprint line changes, not the {users} parts using it");
    }

    #[test]
    fn a_footprint_edited_on_one_part_forks_under_a_new_id() {
        let mut parts = lib();
        let before = to_text(&parts);
        let p = parts.iter_mut().find(|p| p.footprint.name == "R_0402_1005Metric").unwrap();
        p.footprint.description.push_str(" only here");
        let after = to_text(&parts);
        assert_eq!(after.lines().count(), before.lines().count() + 1);
        assert_eq!(parse(&after).unwrap().len(), parts.len());
    }

    #[test]
    fn a_footprint_no_part_names_stays_in_the_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("parts.cclib");
        let part = lib().remove(0);
        let alone = Footprint { name: "ALONE".into(), ..part.footprint.clone() };
        write(&path, &[], std::slice::from_ref(&alone)).unwrap();
        // Writers that only know about parts keep it, and saving again changes nothing.
        merge_into(&path, [part.clone()]).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        save(&path, std::slice::from_ref(&part)).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        let c = read(&path).unwrap();
        assert_eq!((c.parts.len(), c.footprints), (1, vec![alone.clone()]));
        // Once a part names it, it is that part's line, not a second one.
        merge_into(&path, [Part { footprint: alone, ..part }]).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().filter(|l| l.starts_with("{\"footprint\"")).count(), 1);
        assert!(read(&path).unwrap().footprints.is_empty());
    }

    #[test]
    fn adding_parts_keeps_every_line_there_is() {
        let parts = lib();
        // What one writer sorts and names is what the other does.
        assert_eq!(add_to_text("", &parts).unwrap().0, to_text(&parts));
        let (some, rest) = parts.split_at(parts.len() / 2);
        let before = to_text(some);
        let (after, added) = add_to_text(&before, rest).unwrap();
        assert_eq!(after.lines().filter(|l| !added.iter().any(|a| a == l)).collect::<Vec<_>>(), before.lines().collect::<Vec<_>>());
        let mut want = parts.clone();
        want.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(parse(&after).unwrap(), want);
        assert!(add_to_text(&after, &rest[..1]).is_err(), "never replaces a part");
    }

    #[test]
    fn a_library_with_windows_line_endings_keeps_them() {
        let parts = lib();
        let (some, rest) = parts.split_at(parts.len() / 2);
        let before = to_text(some).replace('\n', "\r\n");
        let (after, added) = add_to_text(&before, rest).unwrap();
        let kept: String = after.split_inclusive('\n').filter(|l| !added.iter().any(|a| a == l.trim_end())).collect();
        assert!(kept == before && added.iter().all(|a| !a.contains('\r')));
        assert_eq!(after, add_to_text(&to_text(some), rest).unwrap().0.replace('\n', "\r\n"));
    }

    #[test]
    fn a_second_line_with_the_same_symbol_or_footprint_id_is_refused() {
        let text = to_text(&lib());
        let head = text.lines().next().unwrap();
        for (kind, field) in [("symbol", "pins"), ("footprint", "items")] {
            let line = text.lines().find(|l| l.starts_with(&format!("{{\"{kind}\":"))).unwrap();
            let mut other: Value = serde_json::from_str(line).unwrap();
            other[kind][kind][field] = Value::Array(vec![]);
            let twice = format!("{head}\n{line}\n{other}\n");
            let said = parse(&twice).unwrap_err().to_string();
            assert!(said.contains("line 3") && said.contains(kind), "{kind}: {said}");
        }
    }

    #[test]
    fn multi_unit_parts_and_broken_references() {
        let parts = lib();
        let text = to_text(&parts);
        assert_eq!(parse(&text).unwrap().iter().map(|p| p.units.len()).sum::<usize>(), parts.iter().map(|p| p.units.len()).sum::<usize>());
        let broken: String = text.lines().filter(|l| !l.starts_with("{\"footprint\"")).collect::<Vec<_>>().join("\n");
        assert!(parse(&broken).unwrap_err().to_string().contains("not in the file"));
    }
}
