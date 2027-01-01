//! What was made here and went to Altium's files with an export. Altium gives a via, track or text
//! no id that a later file could be searched for, so one that was moved there is known only by
//! where the export had put it. The new objects of the last exports are kept beside the copy of
//! the files the design was imported from, as an import reads them, with their ids here.

use crate::altium_merge::{Obj, board_pairs, match_up, renumber, sheet_pairs};
use crate::altium_names::{Names, as_exported, rename};
use crate::altium_twins::find;
use crate::commands::add_existing::each_id;
use coppercraft_altium_import::{import, kept::linked};
use coppercraft_altium_import::kept::DIR;
use coppercraft_model::altium_link::EXPORTS;
use coppercraft_model::file::{read_board, read_sheet, write_board, write_sheet};
use coppercraft_model::pcb::{Kind, NetId};
use coppercraft_model::{AltiumLink, Id, Project, sch};
use coppercraft_vcs::{pcb_object, sch_object};
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// How many exports of one import are remembered, by all who have the project: the newest ones.
pub(crate) const KEPT: usize = 20;
/// The hashes of the files that exports wrote on this computer, the last ones last, in the store,
/// and how many of them.
const WRITTEN: &str = "written.json";
const WRITTEN_KEPT: usize = 5000;
const MADE: &str = "made.json";
const MADE_KEPT: usize = 5000;
/// A record beside a project may come from anyone: how large one may be unpacked, how large all of
/// them together, and how many are read. What is over is left out, which only means that an object
/// moved in Altium may be asked about there.
const RECORD_MAX: usize = 32 << 20;
const ALL_MAX: usize = 128 << 20;
const COUNT_MAX: usize = 100;
/// The ids from here on are of objects in the whole sheets of an export that are not of the
/// design: whoever reads them gives them ids of its own.
const APART: u64 = 1 << 48;

/// One export.
#[derive(Clone, Serialize, Deserialize)]
pub struct Export {
    /// The files it wrote, as in an [`AltiumLink`].
    files: BTreeMap<String, String>,
    /// When, in milliseconds since 1970, so that everyone lets go of the same ones.
    #[serde(default)]
    at: u64,
    /// These files were seen where Altium's are.
    taken: bool,
    /// The ids that are ours; other objects in the documents have ids of their own.
    ours: Vec<u64>,
    /// The documents, with only what was new in them.
    sheets: Vec<String>,
    boards: Vec<String>,
    /// The sheets as the export left them, with the ids things have here. Boards are written whole.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    whole_sheets: Vec<String>,
}

fn file(link: &AltiumLink, store: &Path) -> PathBuf {
    link.folder(store).join(EXPORTS)
}

fn save(link: &AltiumLink, store: &Path, all: &[Export]) -> Result<(), String> {
    let text = serde_json::to_vec(all).map_err(|e| e.to_string())?;
    coppercraft_model::file::write_atomic(&file(link, store), &text).map_err(|e| e.to_string())
}

fn stored(link: &AltiumLink, store: &Path) -> Vec<Export> {
    std::fs::read(file(link, store)).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default()
}

/// The key of a state of the Altium files, as in the name of its folder in the store.
fn key(files: &BTreeMap<String, String>) -> String {
    AltiumLink { files: files.clone(), ..Default::default() }.folder(Path::new("")).to_string_lossy().into_owned()
}

/// The name beside a project of the export `e`, made from the state `of` of the Altium files. What
/// it holds is in the name, so that two people never make one file with different bytes.
fn name(of: &str, e: &Export) -> String {
    let held = coppercraft_model::file::sha256_hex(&serde_json::to_vec(e).unwrap_or_default());
    format!("export-{of}-{}-{}.json.gz", key(&e.files), &held[..16])
}

/// What the record at `file` holds. `left` is how much may still be unpacked.
fn record(file: &Path, left: &mut usize) -> Option<Export> {
    if linked(file) || file.parent().is_some_and(linked) {
        return None;
    }
    let mut text = vec![];
    let packed = std::io::BufReader::new(std::fs::File::open(file).ok()?);
    let most = RECORD_MAX.min(*left);
    let read = GzDecoder::new(packed).take(most as u64 + 1).read_to_end(&mut text);
    *left = left.saturating_sub(text.len());
    read.ok().filter(|_| text.len() <= most)?;
    serde_json::from_slice(&text).ok()
}

/// The record of `e`, as it is put beside a project.
fn packed(e: &Export) -> Option<Vec<u8>> {
    let mut gz = GzEncoder::new(vec![], Compression::fast());
    gz.write_all(&serde_json::to_vec(e).ok()?).ok()?;
    gz.finish().ok()
}

/// The exports kept beside a project in `dir`, one file each, so that git joins those of two
/// people, and the state each was made from: those of the states `wanted` takes, which the names
/// tell before anything is read. Only files that are ours by name and by what they hold.
fn beside(dir: &Path, wanted: impl Fn(&str) -> bool) -> Vec<(PathBuf, Export)> {
    let mut names: Vec<String> = std::fs::read_dir(dir.join(DIR)).into_iter().flatten().flatten().filter_map(|f| f.file_name().into_string().ok()).filter(|n| n.strip_prefix("export-").and_then(|n| n.split('-').next()).is_some_and(&wanted)).collect();
    names.sort();
    let mut left = ALL_MAX;
    names.into_iter().take(COUNT_MAX).filter_map(|called| {
        let file = dir.join(DIR).join(&called);
        let e = record(&file, &mut left)?;
        let of = called.strip_prefix("export-")?.split('-').next()?;
        (called == name(of, &e)).then_some((file, e))
    }).collect()
}

/// Leave the newest [`KEPT`] exports, the last one last.
/// Those of earlier versions have no time and stay in their order.
fn newest(all: &mut Vec<Export>) {
    all.sort_by_key(|e| e.at);
    all.drain(..all.len().saturating_sub(KEPT));
    let mut total: usize = all.iter().map(Export::size).sum();
    while total > ALL_MAX && all.len() > 1 {
        total -= all.remove(0).size();
    }
}

/// Take the exports beside the project in `dir` into `store`: others who have the project made
/// them. What to say when they could not be written there: without them there, a reload does not know
/// what the others made.
pub fn adopt(link: &AltiumLink, store: &Path, dir: &Path) -> Option<String> {
    let own = key(&link.files);
    let e = merge(link, store, &beside(dir, |of| of == own)).1.err()?;
    Some(format!("what others exported from these Altium files could not be kept on this computer ({e}): an object made there and then moved in Altium may be there twice when the files are loaded again. Free some space on the disk (or check that {} can be written to), then open the project again", link.folder(store).display()))
}

/// All that are known now, and whether `store` has them.
fn merge(link: &AltiumLink, store: &Path, there: &[(PathBuf, Export)]) -> (Vec<Export>, Result<(), String>) {
    let was = stored(link, store);
    if !link.folder(store).is_dir() {
        return (was, Ok(()));
    }
    let mut all = was.clone();
    for (_, e) in there {
        match all.iter_mut().find(|a| a.files == e.files) {
            Some(a) => (a.taken, a.at) = (a.taken | e.taken, a.at.max(e.at)),
            None => all.push(e.clone()),
        }
    }
    newest(&mut all);
    let marks = |v: &[Export]| v.iter().map(|e| (e.files.clone(), e.at, e.taken)).collect::<Vec<_>>();
    let saved = if marks(&all) != marks(&was) { save(link, store, &all) } else { Ok(()) };
    (all, saved)
}

/// Put the exports in `store` beside the project in `dir`, for whoever gets the project. Without
/// them an object made here and moved in Altium is asked about there. Of the same state of the
/// Altium files, records older than the [`KEPT`] newest are removed: no one reads them any more.
pub fn share(link: &AltiumLink, store: &Path, dir: &Path) {
    if linked(&dir.join(DIR)) {
        return;
    }
    let own = key(&link.files);
    let there = beside(dir, |of| of == own);
    // Beside the project is where they are put next, so a `store` that cannot take them is no loss here.
    let all = merge(link, store, &there).0;
    for e in &all {
        let file = dir.join(DIR).join(name(&own, e));
        // What cannot be written there is asked about on the other computer.
        if there.iter().all(|(path, _)| *path != file) && let Some(bytes) = packed(e) && coppercraft_model::file::write_atomic(&file, &bytes).is_err() {
            continue;
        }
        // The same export as it was before it was seen in Altium, or as another made it earlier.
        for (path, _) in there.iter().filter(|(path, old)| *path != file && old.says_no_more_than(e)) {
            let _ = std::fs::remove_file(path);
        }
    }
    if all.len() == KEPT {
        for (file, _) in there.iter().filter(|(_, old)| !all.iter().any(|e| e.files == old.files)) {
            let _ = std::fs::remove_file(file);
        }
    }
}

fn hashes(store: &Path) -> Vec<String> {
    std::fs::read(store.join(WRITTEN)).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default()
}

/// Remember that an export wrote `files` into `dir`, so that the next one may write over them.
/// Where that fails, the next one asks.
pub fn remember_written(store: &Path, dir: &Path, files: &[String]) {
    let new: Vec<String> = files.iter().filter_map(|f| hash_of(&dir.join(f))).collect();
    let mut all = hashes(store);
    all.retain(|h| !new.contains(h));
    all.extend(new);
    all.drain(..all.len().saturating_sub(WRITTEN_KEPT));
    if let Ok(text) = serde_json::to_vec(&all) {
        let _ = coppercraft_model::file::write_atomic(&store.join(WRITTEN), &text);
    }
}

/// The files exports wrote, by [`mark`], as remembered in `store`.
pub fn made(store: &Path) -> Vec<String> {
    std::fs::read(store.join(MADE)).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default()
}

/// Remember the files an export wrote. Where that fails, a later export there may be refused.
pub fn remember_made(store: &Path, marks: &[String]) {
    let mut all = made(store);
    all.retain(|m| !marks.contains(m));
    all.extend_from_slice(marks);
    all.drain(..all.len().saturating_sub(MADE_KEPT));
    if let Ok(text) = serde_json::to_vec(&all) {
        let _ = coppercraft_model::file::write_atomic(&store.join(MADE), &text);
    }
}

/// What tells this very file from any other that holds the same: where it is on the disk, when it
/// was written and what it holds. `None` where the system does not say.
pub fn mark(file: &Path) -> Option<String> {
    let m = file.symlink_metadata().ok().filter(|m| m.is_file())?;
    #[cfg(unix)]
    let which = {
        use std::os::unix::fs::MetadataExt;
        format!("{}:{}:{}.{}", m.dev(), m.ino(), m.mtime(), m.mtime_nsec())
    };
    #[cfg(not(unix))]
    let which = format!("{:?}:{:?}", m.created().ok()?, m.modified().ok()?);
    Some(format!("{which}:{}:{}", m.len(), hash_of(file)?))
}

/// The hash of the file, as a link has it.
pub fn hash_of(file: &Path) -> Option<String> {
    AltiumLink::now(file, &[]).files.into_values().next()
}

/// The hashes of what exports wrote: here, and by others who have the project in `dir`. The
/// records beside the project are read only as far as it takes to find all of `wanted`.
pub fn written(link: &AltiumLink, store: Option<&Path>, dir: Option<&Path>, wanted: &[&String]) -> HashSet<String> {
    let files = |e: Export| e.files.into_values();
    let mut all: HashSet<String> = store.map(|s| stored(link, s)).unwrap_or_default().into_iter().flat_map(files).chain(store.map(hashes).unwrap_or_default()).collect();
    let own = key(&link.files);
    for this_state in [true, false] {
        if wanted.iter().all(|h| all.contains(*h)) {
            break;
        }
        all.extend(dir.map(|d| beside(d, |of| (of == own) == this_state)).unwrap_or_default().into_iter().flat_map(|(_, e)| files(e)));
    }
    all
}

/// The exports remembered for the design behind `link`, the last one last. One whose files are now
/// where Altium's are is marked: what Altium saves there later comes from it.
pub fn exports(link: &AltiumLink, store: &Path) -> Vec<Export> {
    let mut all = stored(link, store);
    let there = |e: &Export| AltiumLink { files: e.files.clone(), ..link.clone() }.differs(&link.path).is_empty();
    if let Some(e) = all.iter_mut().rev().find(|e| there(e)).filter(|e| !e.taken) {
        e.taken = true;
        // Not written, the question of `asks` comes up once more.
        let _ = save(link, store, &all);
    }
    all
}

/// Remember what is new in `p` and is in the Altium files at `main`, which an export just wrote.
pub fn remember(p: &Project, link: &AltiumLink, store: &Path, main: &Path) -> Result<(), String> {
    let mut known = p.clone();
    known.sheets.retain(|s| s.imported > 0);
    known.boards.retain(|b| b.imported > 0);
    known.sheets.iter_mut().for_each(|s| s.items.retain(|i| i.origin.is_some()));
    for b in &mut known.boards {
        b.items.retain(|i| i.origin.is_some());
        b.shelved.retain(|i| i.origin.is_some());
        b.components.retain(|c| c.origin.is_some());
    }
    let as_it_was = || AltiumLink { path: main.into(), ..link.clone() }.differs(main).is_empty();
    // Nothing is kept beside a design with sheets outside its folder, so only what is new is.
    let nothing_new = known.sheets == p.sheets && known.boards == p.boards;
    if link.kept(store).is_none() || nothing_new && (!link.away.is_empty() || as_it_was()) {
        return Ok(());
    }
    let mut whole = import(main).map_err(|e| e.to_string())?.project;
    let mut there = whole.clone();
    let mut p = p.clone();
    as_exported(&mut p, &there, None)?;
    let p = &p;
    let mut ids: HashMap<u64, u64> = HashMap::new();
    ids.extend(sheet_pairs(&known, &there).into_iter().map(|(i, j)| (there.sheets[j].id.0, known.sheets[i].id.0)));
    ids.extend(board_pairs(&known, &there).into_iter().map(|(i, j)| (there.boards[j].id.0, known.boards[i].id.0)));
    find(p, &known, &there, &mut ids);
    let ours: Vec<u64> = ids.values().copied().collect();
    only(&mut there, |i| ids.contains_key(&i.0));
    let mut next = p.next_id.max(1);
    each_id(&mut p.clone(), &mut |i| next = next.max(i.0 + 1));
    let mut apart = APART;
    let mut wids = ids_here(p, &whole);
    renumber(&mut whole, &mut wids, &mut apart);
    renumber(&mut there, &mut ids, &mut next);
    let text = |e: coppercraft_model::file::Error| e.to_string();
    let mut all = exports(link, store);
    // After all that are known, also where a clock is behind.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    let export = Export {
        at: all.iter().map(|e| e.at.saturating_add(1)).fold(now, u64::max),
        files: there.altium.take().map(|l| l.files).unwrap_or_default(),
        taken: false,
        ours,
        sheets: there.sheets.iter().map(|s| write_sheet(s).map_err(text)).collect::<Result<_, _>>()?,
        boards: there.boards.iter().map(|b| write_board(b).map_err(text)).collect::<Result<_, _>>()?,
        whole_sheets: whole.sheets.iter().map(|s| write_sheet(s).map_err(text)).collect::<Result<_, _>>()?,
    }
    .fitting(RECORD_MAX);
    all.retain(|e| e.files != export.files);
    all.push(export);
    newest(&mut all);
    save(link, store, &all)
}

/// The id in `p` of each object on the sheets of `there`, which an export of `p` just wrote, as
/// far as it can be told by what it is and where.
fn ids_here(p: &Project, there: &Project) -> HashMap<u64, u64> {
    let mut ids = HashMap::new();
    find(p, &Project::default(), there, &mut ids);
    // What could not be written as it is here is found by what is beside it.
    let used: HashSet<u64> = ids.values().copied().collect();
    let found = ids.clone();
    for (i, j) in sheet_pairs(p, there) {
        let mine = p.sheets[i].items.iter().map(|i| Obj { id: i.id, key: Some(i.id.0).filter(|i| used.contains(i)).map(|i| i.to_string()), same: 0, kind: sch_object(&i.kind) }).collect::<Vec<_>>();
        let its = there.sheets[j].items.iter().map(|i| Obj { id: i.id, key: found.get(&i.id.0).map(u64::to_string), same: 1, kind: sch_object(&i.kind) }).collect::<Vec<_>>();
        match_up(&mine, &its, true, &mut ids);
    }
    ids
}

/// Leave in `p` only the documents and objects for which `keep` holds.
fn only(p: &mut Project, keep: impl Fn(Id) -> bool) {
    p.sheets.retain(|s| keep(s.id));
    p.boards.retain(|b| keep(b.id));
    p.sheets.iter_mut().for_each(|s| s.items.retain(|i| keep(i.id)));
    for b in &mut p.boards {
        b.items.retain(|i| keep(i.id));
        b.shelved.retain(|i| keep(i.id));
        b.components.retain(|c| keep(c.id));
        b.arrays.clear();
        b.unions.clear();
        b.tunings.clear();
        b.tables.clear();
    }
}

impl Export {
    /// How many bytes its record is, unpacked.
    fn size(&self) -> usize {
        serde_json::to_vec(self).map_or(0, |t| t.len())
    }

    /// Without the whole sheets where they would make a record larger than `most`, which
    /// nothing reads: what is new is still remembered.
    fn fitting(mut self, most: usize) -> Export {
        if self.size() > most {
            self.whole_sheets.clear();
        }
        self
    }

    fn says_no_more_than(&self, other: &Export) -> bool {
        (&self.files, &self.ours, &self.sheets, &self.boards) == (&other.files, &other.ours, &other.sheets, &other.boards) && self.at <= other.at && self.taken <= other.taken
    }

    /// The documents it wrote, with only what was new in them, and whether they were seen where
    /// Altium's are.
    pub(crate) fn wrote(&self) -> Option<(Project, bool)> {
        let sheets = self.sheets.iter().map(|s| Some(read_sheet(s).ok()?.into())).collect::<Option<_>>()?;
        let boards = self.boards.iter().map(|b| Some(read_board(b).ok()?.into())).collect::<Option<_>>()?;
        Some((Project { sheets, boards, altium: Some(AltiumLink { files: self.files.clone(), ..Default::default() }), ..Default::default() }, self.taken))
    }

    /// The sheets as the export wrote them, or none when an older CopperCraft kept only what was
    /// new.
    fn whole(&self) -> Option<Project> {
        let sheets = self.whole_sheets.iter().map(|s| Some(read_sheet(s).ok()?.into())).collect::<Option<Vec<_>>>()?;
        (!sheets.is_empty()).then(|| Project { sheets, ..Default::default() })
    }

    /// With its documents under other names.
    pub(crate) fn renamed(&self, to: &Names) -> Export {
        let mut out = self.clone();
        // One that cannot be read is left as it is, for `project` to say so.
        if let Some((mut p, _)) = self.wrote().filter(|_| !to.is_empty()) {
            rename(&mut p, to);
            if let (Ok(sheets), Ok(boards)) = (p.sheets.iter().map(|s| write_sheet(s)).collect(), p.boards.iter().map(|b| write_board(b)).collect()) {
                (out.sheets, out.boards) = (sheets, boards);
            }
        }
        if let Some(mut p) = self.whole().filter(|_| !to.is_empty()) {
            rename(&mut p, to);
            if let Ok(sheets) = p.sheets.iter().map(|s| write_sheet(s)).collect() {
                out.whole_sheets = sheets;
            }
        }
        out
    }

    /// What was new, as a design. Its other ids are new ones from `next`.
    fn project(&self, next: &mut u64) -> Option<Project> {
        let mut p = Project::default();
        for s in &self.sheets {
            p.sheets.push(read_sheet(s).ok()?.into());
        }
        for b in &self.boards {
            p.boards.push(read_board(b).ok()?.into());
        }
        *next = self.ours.iter().map(|i| i.saturating_add(1)).fold(*next, u64::max);
        renumber(&mut p, &mut self.ours.iter().map(|i| (*i, *i)).collect(), next);
        Some(p)
    }
}

/// The objects of a design, each with what it is without its place.
fn shapes(p: &Project) -> Vec<(Id, String)> {
    fn plain(v: Value) -> Value {
        match v {
            Value::Object(m) => m.into_iter().filter(|(k, _)| !matches!(k.as_str(), "x" | "y" | "fill" | "poured")).map(|(k, v)| (k, plain(v))).collect(),
            Value::Array(a) => a.into_iter().map(plain).collect(),
            v => v,
        }
    }
    let mut out = vec![];
    for i in p.sheets.iter().flat_map(|s| &s.items).filter(|i| !matches!(i.kind, sch::Kind::Component(_))) {
        out.push((i.id, format!("{} {}", sch_object(&i.kind), plain(serde_json::to_value(&i.kind).unwrap_or_default()))));
    }
    for b in &p.boards {
        for i in b.items.iter().chain(&b.shelved) {
            let mut i = (**i).clone();
            let mut nets = vec![];
            i.each_net(|n| nets.push(n.take().and_then(|n: NetId| b.net_name(n)).map(str::to_string)));
            if let Kind::Pour(p) = &mut i.kind {
                p.fill = Default::default();
            }
            out.push((i.id, format!("{} {nets:?} {}", pcb_object(&i.kind), plain(serde_json::to_value(&i.kind).unwrap_or_default()))));
        }
    }
    out
}

/// Add the new objects of the export that `theirs` comes from to `base`, which then has what Altium
/// was given. `same` gives each object of `theirs` its id in `base`. `from` says whether `theirs`
/// comes from the last export, for when that cannot be told. The ids of the objects for which it
/// must be told are returned, each with the id of the like of it in `theirs`: exported, not where
/// they were, and one like them is elsewhere.
pub fn start_from(all: &[Export], from: Option<bool>, ours: &Project, base: &mut Project, theirs: &Project, same: impl Fn(&Project) -> HashMap<u64, u64>, next: &mut u64) -> (HashMap<u64, u64>, Vec<(Id, Id)>) {
    let mut ids = same(base);
    let Some(read) = all.iter().map(|e| e.project(next)).collect::<Option<Vec<Project>>>().filter(|r| !r.is_empty()) else { return (ids, vec![]) };
    let last = all.len() - 1;
    // What of an export is just where it was put.
    let found = |e: &Project, base: &Project, ids: &HashMap<u64, u64>| {
        let mut e = e.clone();
        let used: HashSet<u64> = ids.values().copied().collect();
        let docs: HashSet<Id> = e.sheets.iter().map(|s| s.id).chain(e.boards.iter().map(|b| b.id)).collect();
        only(&mut e, |i| docs.contains(&i) || !used.contains(&i.0));
        let mut more = ids.clone();
        find(&e, base, theirs, &mut more);
        more
    };
    let files = |k: usize| theirs.altium.as_ref().is_some_and(|now| all[k].files.iter().any(|(f, h)| {
        now.files.get(f) == Some(h) && ours.altium.as_ref().is_none_or(|l| l.files.get(f) != Some(h)) && all[..k].iter().all(|e| e.files.get(f) != Some(h))
    }));
    let objects = |k: usize| {
        let old: HashSet<u64> = all[..k].iter().flat_map(|e| &e.ours).copied().chain(ids.values().copied()).collect();
        found(&read[k], base, &ids).values().any(|i| !old.contains(i))
    };
    let given = match from {
        Some(true) => Some(last),
        _ => (0..if from.is_some() { last } else { all.len() }).rev().find(|k| all[*k].taken || files(*k) || objects(*k)),
    };
    if let Some(k) = given {
        // When Altium's files are the export's, each sheet it changed starts from what it wrote: a
        // part it could not redraw stays as the file has it, and only a change made here since
        // the export is one here.
        let whole = all[k].taken || files(k) || from == Some(true);
        let mut e = read[k].clone();
        if let Some(mut w) = all[k].whole().filter(|_| whole) {
            let mut own = HashMap::new();
            each_id(&mut w, &mut |i| if i.0 < APART { own.insert(i.0, i.0); });
            renumber(&mut w, &mut own, next);
            let changed = |file: &str| {
                let Some(link) = ours.altium.as_ref() else { return true };
                let Some(key) = ours.altium_key(file) else { return true };
                all[k].files.get(key) != link.files.get(key)
            };
            for s in w.sheets.iter().filter(|s| changed(&s.file)) {
                e.sheets.retain(|x| x.id != s.id);
                match base.sheets.iter_mut().find(|b| b.id == s.id) {
                    Some(b) => *b = s.clone(),
                    None => base.sheets.push(s.clone()),
                }
            }
        }
        let was = base.clone();
        add(&e, ours, base);
        ids = found(&e, &was, &same(base));
    }
    let mut asks = vec![];
    if from.is_none() && given != Some(last) {
        let told: HashSet<u64> = given.map(|k| all[k].ours.iter().copied().collect()).unwrap_or_default();
        let there: HashSet<u64> = found(&read[last], base, &ids).values().copied().collect();
        let mut here = HashSet::new();
        each_id(&mut ours.clone(), &mut |i| { here.insert(i.0); });
        let mut new: HashMap<String, Vec<Id>> = HashMap::new();
        for (i, s) in shapes(theirs).into_iter().filter(|(i, _)| !ids.contains_key(&i.0)) {
            new.entry(s).or_default().push(i);
        }
        for (i, s) in shapes(&read[last]) {
            if here.contains(&i.0) && !told.contains(&i.0) && !there.contains(&i.0) && let Some(like) = new.get_mut(&s) {
                // Each gets one of its own, as long as there are enough.
                asks.push((i, if like.len() > 1 { like.remove(0) } else { like[0] }));
            }
        }
    }
    (ids, asks)
}

/// Put what is in `e` into `base`. One whose id is another kind of thing in `ours` was undone here.
fn add(e: &Project, ours: &Project, base: &mut Project) {
    let mut kinds: HashMap<Id, &'static str> = ours.sheets.iter().flat_map(|s| &s.items).map(|i| (i.id, sch_object(&i.kind))).collect();
    for b in &ours.boards {
        kinds.extend(b.items.iter().chain(&b.shelved).map(|i| (i.id, pcb_object(&i.kind))));
        kinds.extend(b.components.iter().map(|c| (c.id, "component")));
    }
    let same = |i: Id, kind: &str| kinds.get(&i).is_none_or(|k| *k == kind);
    for s in &e.sheets {
        match base.sheets.iter_mut().find(|b| b.id == s.id) {
            Some(b) => b.items.extend(s.items.iter().filter(|i| same(i.id, sch_object(&i.kind))).cloned()),
            None => base.sheets.push(s.clone()),
        }
    }
    for x in &e.boards {
        let Some(b) = base.boards.iter_mut().find(|b| b.id == x.id) else {
            base.boards.push(x.clone());
            continue;
        };
        let mut x = (**x).clone();
        let mut to = vec![];
        for n in &x.nets {
            to.push(b.net(&n.name).unwrap_or_else(|| {
                b.nets.push(n.clone());
                NetId(b.nets.len() as u32 - 1)
            }));
        }
        x.each_net(|n| *n = n.and_then(|n| to.get(n.0 as usize).copied()));
        b.items.extend(x.items.into_iter().filter(|i| same(i.id, pcb_object(&i.kind))));
        b.shelved.extend(x.shelved.into_iter().filter(|i| same(i.id, pcb_object(&i.kind))));
        b.components.extend(x.components.into_iter().filter(|c| same(c.id, "component")));
    }
}

#[cfg(test)]
mod tests {
    use super::Export;

    /// A record too large to be read back keeps what was new and drops the whole sheets.
    #[test]
    fn a_record_too_large_keeps_what_is_new() {
        let e = Export { files: Default::default(), at: 1, taken: false, ours: vec![7], sheets: vec!["new".into()], boards: vec![], whole_sheets: vec!["w".repeat(1000)] };
        let size = e.size();
        assert_eq!(e.clone().fitting(size).whole_sheets.len(), 1);
        let cut = e.fitting(size - 1);
        assert!(cut.whole().is_none() && cut.sheets == ["new"] && cut.size() < 200, "{}", cut.size());
    }
}
