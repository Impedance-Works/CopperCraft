//! From files on disk to a [`Comparison`]: one document, or a project with all it names.

use super::record::{Format, PACKED, Rec, Value};
use super::summary::{Change, Comparison, Example};
use super::{pcb, prj, sch};
use crate::ole::Compound;
use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

/// One side of a comparison.
#[derive(Default)]
pub(super) struct Side {
    /// Records by table, owners before what they own.
    pub tables: Vec<(&'static str, Vec<Rec>)>,
    /// Streams nothing here can parse.
    pub raw: Vec<(String, Vec<u8>)>,
    /// Every stream of the file, with the bytes of records in its storage (0 for none).
    pub streams: BTreeMap<String, usize>,
}

impl Side {
    pub fn table(&self, name: &str) -> &[Rec] {
        self.tables.iter().find(|t| t.0 == name).map_or(&[], |t| t.1.as_slice())
    }
}

/// A file inside a record, by its size and a hash: what it holds, and apart from that its
/// compressed form.
pub(super) fn contents(rec: &mut Rec, packed: &[u8], plain: Option<&[u8]>) {
    let print = |b: &[u8]| {
        let mut h = DefaultHasher::new();
        b.hash(&mut h);
        Value::Text(format!("{} bytes, hash {:016x}", b.len(), h.finish()))
    };
    rec.put("contents", print(plain.unwrap_or(packed)));
    if plain.is_some() {
        rec.put(format!("contents{PACKED}"), print(packed));
    }
}

fn extension(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

fn base(p: &str) -> String {
    p.rsplit(['/', '\\']).next().unwrap_or(p).to_ascii_lowercase()
}

/// Compare two documents of the same kind.
pub fn document(a: &Path, b: &Path) -> crate::Result<Comparison> {
    let mut out = Comparison::default();
    add_document(&mut out, a, b)?;
    Ok(out)
}

fn add_document(out: &mut Comparison, a: &Path, b: &Path) -> crate::Result<()> {
    let file = a.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (x, y) = (std::fs::read(a)?, std::fs::read(b)?);
    let ole = |bytes: &[u8]| bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]);
    match extension(a).as_str() {
        "schdoc" if ole(&x) && ole(&y) => {
            let read = |bytes: &[u8]| Compound::from_bytes(bytes).map(|c| with_streams(sch::read(&c), &c));
            out.sides(&file, &read(&x)?, &read(&y)?, Format::Sheet);
        }
        "pcbdoc" if ole(&x) && ole(&y) => {
            let read = |bytes: &[u8]| Compound::from_bytes(bytes).map(|c| with_streams(pcb::read(&c), &c));
            out.sides(&file, &read(&x)?, &read(&y)?, Format::Board);
        }
        "prjpcb" => out.sides(&file, &prj::read(&x), &prj::read(&y), Format::Project),
        ext => {
            let kind = format!("File .{ext}");
            let tally = out.kinds.entry(kind.clone()).or_default();
            (tally.before, tally.after) = (tally.before + 1, tally.after + 1);
            if x == y {
                tally.same += 1;
            } else {
                tally.differ += 1;
                let show = |b: &[u8]| format!("{} bytes", b.len());
                out.add(&kind, "bytes (not parsed)", Change::Changed, None, 1, || Example { file: file.clone(), object: String::new(), before: show(&x), after: show(&y) });
            }
        }
    }
    Ok(())
}

/// Note every stream, so that one only the other side has is reported. A `Header` counts for as
/// much as the `Data` beside it: with no records it says nothing.
fn with_streams(mut side: Side, c: &Compound) -> Side {
    for s in &c.streams {
        let holds = match s.path.strip_suffix("/Header") {
            Some(storage) => c.stream(&format!("{storage}/Data")).map_or(s.data.iter().filter(|b| **b != 0).count(), <[u8]>::len),
            None => s.data.len(),
        };
        side.streams.insert(s.path.clone(), holds);
    }
    // The unreadable end of a stream is reported like a stream of its own.
    for (path, data) in &side.raw {
        side.streams.entry(path.clone()).or_insert(data.len());
    }
    side
}

/// Folders Altium fills by itself.
const GENERATED: &[&str] = &["history", "project logs for ", "project outputs for ", "__previews"];

fn generated(path: &str) -> bool {
    path.to_ascii_lowercase().split(['/', '\\']).rev().skip(1).any(|d| GENERATED.iter().any(|g| d.starts_with(g)))
}

/// Compare two projects: the project files, and every document the first one names. The second
/// may keep its documents in other folders: they are found by file name.
pub fn project(a: &Path, b: &Path) -> crate::Result<Comparison> {
    let mut out = Comparison::default();
    add_document(&mut out, a, b)?;
    let folder = |p: &Path| p.parent().map(Path::to_path_buf).unwrap_or_default();
    let (left, right) = (folder(a), folder(b));
    let (in_a, in_b) = (by_name(&left), by_name(&right));
    let names = |p: &Path| std::fs::read(p).map(|b| prj::documents(&b));
    let (docs_a, docs_b) = (names(a)?, names(b)?);
    for doc in &docs_a {
        let direct = left.join(doc.replace('\\', "/"));
        let Some(x) = Some(direct).filter(|p| p.is_file()).or_else(|| in_a.get(&base(doc)).cloned()) else {
            out.absent.push(doc.clone());
            continue;
        };
        match in_b.get(&base(doc)) {
            Some(y) => add_document(&mut out, &x, y)?,
            None => {
                let harmless = generated(doc).then_some("generated folder");
                out.add(&format!("File .{}", extension(&x)), "", Change::MissingRecord, harmless, 1, || Example { file: doc.clone(), object: String::new(), before: String::new(), after: String::new() });
            }
        }
    }
    for doc in docs_b.iter().filter(|d| !docs_a.iter().any(|x| base(x) == base(d))) {
        out.add(&format!("File .{}", extension(Path::new(&base(doc)))), "", Change::ExtraRecord, None, 1, || Example { file: doc.clone(), object: String::new(), before: String::new(), after: String::new() });
    }
    Ok(out)
}

/// Every file under `dir` by its name in lower case, the least deep first.
fn by_name(dir: &Path) -> HashMap<String, PathBuf> {
    let mut out = HashMap::new();
    let mut level = vec![dir.to_path_buf()];
    while !level.is_empty() {
        let mut next = vec![];
        for e in level.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => next.push(e.path()),
                Ok(t) if t.is_file() => {
                    out.entry(e.file_name().to_string_lossy().to_ascii_lowercase()).or_insert_with(|| e.path());
                }
                _ => {}
            }
        }
        level = next;
    }
    out
}
