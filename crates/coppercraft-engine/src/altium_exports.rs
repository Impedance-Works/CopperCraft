//! What was made here and went to Altium's files with an export. Altium gives a via, track or text
//! no id that a later file could be searched for, so one that was moved there is known only by
//! where the export had put it. The new objects of the last exports are kept beside the copy of
//! the files the design was imported from, as an import reads them, with their ids here.

use crate::altium_merge::{board_pairs, number, one_net_a_name, renumber, sheet_pairs};
use crate::altium_names::{Names, as_exported, rename};
use crate::altium_saved::Saved;
use crate::altium_twins::{find, same_item};
use crate::altium_whole;
use crate::Session;
use crate::commands::add_existing::each_id;
use coppercraft_altium_import::kept::{DIR, linked};
use coppercraft_altium_import::{import, on_grid, writeback::is_replaced};
use coppercraft_model::altium_link::EXPORTS;
use coppercraft_model::file::{read_board, read_sheet, write_board, write_sheet};
use coppercraft_model::geom::Point;
use coppercraft_model::pcb::{Board, COMPONENT_HEIGHT, Component, KeepOutKinds, Kind, NetId};
use coppercraft_model::{AltiumLink, Id, Param, Project, Shared, param, sch};
use coppercraft_vcs::{pcb_object, sch_object};
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Parts an export drew, by id, as they were here then.
pub type Drawn = HashMap<Id, sch::Component>;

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
/// No design has ids from here on: a record beside a project that has is not one of ours.
const NO_ID: u64 = 1 << 48;
/// Of how many exports of each design the whole is kept, on the computer that made them.
const WHOLE_KEPT: usize = 5;
/// The session of an export that was made on another computer, in [`Export::unsaved`].
const ELSEWHERE: &str = "elsewhere";

/// One export.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Export {
    /// The files it wrote, as in an [`AltiumLink`].
    files: BTreeMap<String, String>,
    /// When, in milliseconds since 1970, so that everyone lets go of the same ones.
    #[serde(default)]
    at: u64,
    /// In a record beside a project: the project had all that was sent when it was put there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    all_saved: bool,
    /// These files were seen where Altium's are.
    taken: bool,
    /// The ids that are ours; other objects in the documents have ids of their own.
    ours: Vec<u64>,
    /// The documents, with only what was new in them.
    sheets: Vec<String>,
    boards: Vec<String>,
    /// The parts it drew, as they were here: new ones, and those put in the place of another.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    drawn: Vec<Value>,
    /// The designs it is of, as [`holder`] names them: two copies of one import share its folder.
    /// Empty when an older CopperCraft remembered it, which did not say.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    by: BTreeSet<String>,
    /// The files of [`Self::by`] that did not have what was sent when they were last written, each
    /// with the session that sent it: closed without a save, that work is only in Altium's files.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    unsaved: BTreeMap<String, String>,
    /// What of it a file of [`Self::unsaved`] has had since: work that another session got back.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    seen: BTreeSet<u64>,
    /// What the file of the design had another way, when that is not all of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    saved: Option<Saved>,
    /// The whole of it was kept, so that it is lost when it is not there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    whole: bool,
    /// Where the whole of it is kept, and what its documents are called now.
    #[serde(skip)]
    dir: PathBuf,
    #[serde(skip)]
    names: Names,
    /// What is in the design though its file did not have it when this was sent, for `saved`.
    #[serde(skip)]
    back: HashSet<Id>,
    /// It has only what [`Self::shared_with`] left.
    #[serde(skip)]
    partly: bool,
    /// Documents here that are beside another one in Altium's files: not what is there of this export.
    #[serde(skip)]
    aside: Vec<Id>,
}

/// What a comparison with Altium's files starts from. See [`start_from`].
pub struct Start {
    /// The id in the base of each object of Altium's files.
    pub ids: HashMap<u64, u64>,
    pub asks: Vec<(Id, Id)>,
    pub drawn: Drawn,
    /// The documents changed in Altium that may come from an export or not, by their place in its
    /// files, the boards after the sheets and then the project file. True when something says that it comes from the last.
    pub unsure: Vec<(usize, bool)>,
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
    let held = coppercraft_model::file::sha256_hex(&serde_json::to_vec(&e.record()).unwrap_or_default());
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
    serde_json::from_slice(&text).ok().filter(|e: &Export| e.ours.iter().all(|i| *i < NO_ID))
}

/// The record of `e`, as it is put beside a project.
fn packed(e: &Export) -> Option<Vec<u8>> {
    let mut gz = GzEncoder::new(vec![], Compression::fast());
    gz.write_all(&serde_json::to_vec(&e.record()).ok()?).ok()?;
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
        (called == name(of, &e)).then(|| (file, e.record()))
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

/// Take the exports beside the project `file`, which `p` was read from, into `store`: others who
/// have the project made them. `edited` says that `p` is not as it is in that file. What to say when
/// they could not be written there: without them there, a reload does not know what the others made.
pub fn adopt(link: &AltiumLink, store: &Path, file: &Path, p: &Project, edited: bool) -> Option<String> {
    let own = key(&link.files);
    let e = merge(link, store, &beside(&folder_of(file), |of| of == own), &holder_at(file), p, edited).1.err()?;
    Some(format!("what others exported from these Altium files could not be kept on this computer ({e}): an object made there and then moved in Altium may be there twice when the files are loaded again. Free some space on the disk (or check that {} can be written to), then open the project again", link.folder(store).display()))
}

fn folder_of(file: &Path) -> PathBuf {
    file.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new(".")).to_path_buf()
}

/// All that are known now, and whether `store` has them.
fn merge(link: &AltiumLink, store: &Path, there: &[(PathBuf, Export)], who: &str, p: &Project, edited: bool) -> (Vec<Export>, Result<(), String>) {
    let was = stored(link, store);
    if !link.folder(store).is_dir() {
        return (was, Ok(()));
    }
    let mut all = was.clone();
    for (_, e) in there {
        match all.iter_mut().find(|a| a.files == e.files) {
            Some(a) => {
                (a.taken, a.at) = (a.taken | e.taken, a.at.max(e.at));
                if a.unsaved.get(who).is_some_and(|s| s == ELSEWHERE) && !edited && e.is_all_in(p) {
                    a.unsaved.remove(who);
                }
            }
            None => all.push(e.adopted(who, p, edited)),
        }
    }
    newest(&mut all);
    let marks = |v: &[Export]| v.iter().map(|e| (e.files.clone(), e.at, e.taken, e.unsaved.len())).collect::<Vec<_>>();
    let saved = if marks(&all) != marks(&was) { save(link, store, &all) } else { Ok(()) };
    (all, saved)
}

/// Put the exports of the project `file`, just written from `p`, beside it, for whoever gets the
/// project. Without them an object made here and moved in Altium is asked about there. Of the same
/// state of the Altium files, records older than the [`KEPT`] newest are removed: no one reads them
/// any more. Two projects can be in one folder: only its own are put there.
pub fn share(link: &AltiumLink, store: &Path, file: &Path, p: &Project) {
    let (dir, who) = (folder_of(file), holder_at(file));
    if linked(&dir.join(DIR)) {
        return;
    }
    let own = key(&link.files);
    let there = beside(&dir, |of| of == own);
    // One that came while the project was open is not of what is open.
    // Beside the project is where they are put next, so a `store` that cannot take them is no loss here.
    let all = merge(link, store, &there, &who, p, true).0;
    for e in all.iter().filter(|e| e.held_by(&who)) {
        let all_saved = e.by.contains(&who) && !e.unsaved.contains_key(&who) || there.iter().any(|(_, old)| old.files == e.files && old.all_saved);
        let e = Export { all_saved, ..e.record() };
        let file = dir.join(DIR).join(name(&own, &e));
        // What cannot be written there is asked about on the other computer.
        if there.iter().all(|(path, _)| *path != file) && let Some(bytes) = packed(&e) && coppercraft_model::file::write_atomic(&file, &bytes).is_err() {
            continue;
        }
        // The same export as it was before it was saved or seen in Altium, or as another made it earlier.
        for (path, _) in there.iter().filter(|(path, old)| *path != file && old.says_no_more_than(&e)) {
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
    all.iter_mut().for_each(|e| e.dir = link.folder(store));
    let there = |e: &Export| AltiumLink { files: e.files.clone(), ..link.clone() }.differs(&link.path).is_empty();
    if let Some(e) = all.iter_mut().rev().find(|e| there(e)).filter(|e| !e.taken) {
        e.taken = true;
        // Not written, the question of `asks` comes up once more.
        let _ = save(link, store, &all);
    }
    all
}

/// What is wrong with what is kept of the exports of the design behind `link`, for the user.
pub fn damaged(link: &AltiumLink, store: &Path) -> Option<String> {
    let all = file(link, store);
    let bad = match std::fs::read(&all) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => Some(all),
        Ok(t) => match serde_json::from_slice::<Vec<Export>>(&t) {
            Err(_) => Some(all),
            Ok(v) if v.iter().any(|e| e.wrote().is_none()) => Some(all),
            Ok(v) => v.iter().filter(|e| e.whole).find_map(|e| altium_whole::damaged(&link.folder(store), &e.files)),
        },
    }?;
    Some(format!("what CopperCraft kept of an export of this design is damaged ({}), so it cannot tell all that was sent with it: what was sent and changed again in Altium may be asked about, and an object made here and moved there can be there twice. Compare the design with Altium's files after a load. The next export.altium keeps a new copy", bad.display()))
}

/// Which design a session has open: its file, or what no other has while it was not saved, and
/// the session, until it opens another.
pub struct Holder {
    file: String,
    session: String,
}

/// The [`Holder`] of what `s` has open.
pub fn holder(s: &Session) -> Holder {
    let session = format!("{}#{}", s.unsaved_autosave.display(), s.project_replacement());
    Holder { file: s.path.as_ref().map_or_else(|| session.clone(), |p| holder_at(p)), session }
}

fn holder_at(path: &Path) -> String {
    let file = coppercraft_model::file::locate(path).unwrap_or_else(|_| path.into());
    file.canonicalize().unwrap_or(file).to_string_lossy().into_owned()
}

/// `p`, the design of `was`, is saved as `path` now: its exports are of that file too, and those of
/// a design that was there before are not.
pub fn saved_as(p: &Project, link: &AltiumLink, store: &Path, was: &Holder, path: &Path) -> Result<(), String> {
    let now = holder_at(path);
    let mut all = exports(link, store);
    let mut changed = false;
    for e in all.iter_mut().filter(|e| !e.by.is_empty()) {
        if !e.by.contains(&was.file) {
            changed |= e.by.remove(&now);
        } else if e.is_of(was) {
            changed |= e.by.insert(now.clone()) | e.unsaved.remove(&now).is_some();
        } else if let Some(by) = e.unsaved.get(&was.file).cloned() {
            let has = e.shared_ids(p);
            changed |= e.by.insert(now.clone()) | (e.unsaved.insert(now.clone(), by.clone()) != Some(by)) | has.iter().any(|i| !e.seen.contains(&i.0));
            e.seen.extend(has.iter().map(|i| i.0));
            if let Some(s) = e.saved.as_mut().filter(|s| s.of.contains(&was.file)) {
                changed |= s.of.insert(now.clone());
            }
        }
        if e.by.is_empty() {
            // Not empty, which would make it everyone's.
            e.by.insert(String::new());
        }
    }
    if changed { save(link, store, &all) } else { Ok(()) }
}

/// The exports that `p`, the design `who`, can come back from, its own last. Of one that another
/// copy of the design sent, or that was sent from work which was never saved, only what `p` has
/// too is known here: what else was sent comes in as made in Altium, and was not deleted here.
pub fn exports_of(p: &Project, who: &Holder, link: &AltiumLink, store: &Path) -> Vec<Export> {
    let (own, others): (Vec<_>, Vec<_>) = exports(link, store).into_iter().partition(|e| e.is_of(who));
    others.into_iter().filter_map(|e| e.shared_with(p, who)).chain(own).collect()
}

/// Whether the files `now` are just what another design than `who` sent: then they do not come from
/// the last one of `known`, its exports as [`exports_of`] has them.
pub fn of_another(known: &[Export], now: &BTreeMap<String, String>, who: &Holder, link: &AltiumLink, store: &Path) -> bool {
    let all = exports(link, store);
    let sent = |own: bool| all.iter().any(|e| e.held_by(&who.file) == own && e.files == *now);
    known.last().is_some_and(|e| !e.partly) && sent(false) && !sent(true)
}

/// Remember what is in the Altium files at `main`, which an export of `p`, the design `who`,
/// just wrote: whole, and what of it is new. `saved` is what the file of the design has, when that is not all of it.
pub fn remember(p: &Project, who: &Holder, saved: Option<&Project>, link: &AltiumLink, store: &Path, main: &Path) -> Result<(), String> {
    let mut known = p.clone();
    known.sheets.retain(|s| s.imported > 0);
    known.boards.retain(|b| b.imported > 0);
    known.sheets.iter_mut().for_each(|s| s.items.retain(|i| i.origin.is_some() && !drawn_again(i)));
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
    let mut there = import(main).map_err(|e| e.to_string())?.project;
    let sent = p;
    let mut p = p.clone();
    as_exported(&mut p, &there, None, false)?;
    let p = &p;
    let mut next = p.next_id.max(1);
    each_id(&mut p.clone(), &mut |i| next = next.max(i.0 + 1));
    let files = there.altium.take().map(|l| l.files).unwrap_or_default();
    let dir = link.folder(store);
    altium_whole::keep(&dir, &files, p, there.clone(), next)?;
    let mut ids: HashMap<u64, u64> = HashMap::new();
    ids.extend(sheet_pairs(&known, &there).into_iter().map(|(i, j)| (there.sheets[j].id.0, known.sheets[i].id.0)));
    ids.extend(board_pairs(&known, &there).into_iter().map(|(i, j)| (there.boards[j].id.0, known.boards[i].id.0)));
    find(p, &known, &there, &mut ids);
    let ours: Vec<u64> = ids.values().copied().collect();
    let new = |i: &&Shared<sch::Item>| matches!(i.kind, sch::Kind::Component(_)) && (i.origin.is_none() || drawn_again(i));
    let drawn = p.sheets.iter().flat_map(|s| &s.items).filter(new).map(|i| serde_json::to_value(i).map_err(|e| e.to_string())).collect::<Result<_, _>>()?;
    only(&mut there, |i| ids.contains_key(&i.0));
    renumber(&mut there, &mut ids, &mut next);
    let text = |e: coppercraft_model::file::Error| e.to_string();
    let mut all = exports(link, store);
    let mut by: BTreeSet<String> = all.iter().filter(|e| e.files == files && e.by.contains(&who.file)).flat_map(|e| e.by.clone()).collect();
    by.insert(who.file.clone());
    let unsaved = if saved.is_none() { BTreeMap::new() } else { by.iter().map(|f| (f.clone(), who.session.clone())).collect() };
    // After all that are known, also where a clock is behind.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    let export = Export {
        at: all.iter().map(|e| e.at.saturating_add(1)).fold(now, u64::max),
        files,
        taken: false,
        saved: saved.map(|s| Saved::new(&who.file, sent, s, &ours)),
        ours,
        sheets: there.sheets.iter().map(|s| write_sheet(s).map_err(text)).collect::<Result<_, _>>()?,
        boards: there.boards.iter().map(|b| write_board(b).map_err(text)).collect::<Result<_, _>>()?,
        drawn,
        by,
        unsaved,
        whole: true,
        ..Default::default()
    };
    all.retain(|e| e.files != export.files);
    all.push(export);
    newest(&mut all);
    let mut later: HashMap<String, usize> = HashMap::new();
    for e in all.iter_mut().rev() {
        let mut one_of_the_last = false;
        for who in &e.by {
            let n = later.entry(who.clone()).or_default();
            *n += 1;
            one_of_the_last |= *n <= WHOLE_KEPT;
        }
        e.whole &= one_of_the_last;
    }
    altium_whole::only(&dir, all.iter().filter(|e| e.whole).map(|e| &e.files));
    save(link, store, &all)
}

/// Whether an export draws the part anew, as it was put in the place of another here.
pub(crate) fn drawn_again(i: &sch::Item) -> bool {
    matches!(&i.kind, sch::Kind::Component(c) if is_replaced(c))
}

/// What was deleted here after the save and is still in the files, as an export does not take each
/// kind of object out of them, is the one of the design that has it: `own` says which that is, and
/// `ids` which it is in `base`.
fn still_there(base: &mut Project, ours: &Project, ids: &mut HashMap<u64, u64>, own: &HashMap<u64, u64>) {
    let [here, has] = [ours, &*base].map(ids_of);
    let told: HashSet<u64> = ids.values().copied().collect();
    let to: HashMap<u64, u64> = ids.iter().filter_map(|(t, b)| own.get(t).filter(|o| !here.contains(b) && has.contains(b) && has.contains(*o) && !told.contains(*o)).map(|o| (*b, *o))).collect();
    if to.is_empty() {
        return;
    }
    let twice: HashSet<u64> = to.values().copied().collect();
    let docs: HashSet<Id> = base.sheets.iter().map(|s| s.id).chain(base.boards.iter().map(|b| b.id)).collect();
    drop_objects(base, |i| docs.contains(&i) || !twice.contains(&i.0));
    number(base, |i| Id(to.get(&i).copied().unwrap_or(i)));
    ids.values_mut().for_each(|b| *b = to.get(b).copied().unwrap_or(*b));
}

fn ids_of(p: &Project) -> HashSet<u64> {
    let mut out = HashSet::new();
    each_id(&mut p.clone(), &mut |i| { out.insert(i.0); });
    out
}

fn drop_objects(p: &mut Project, keep: impl Fn(Id) -> bool) {
    p.sheets.iter_mut().for_each(|s| s.items.retain(|i| keep(i.id)));
    for b in &mut p.boards {
        b.items.retain(|i| keep(i.id));
        b.shelved.retain(|i| keep(i.id));
        b.components.retain(|c| keep(c.id));
    }
}

/// Leave in `p` only the documents and objects for which `keep` holds.
fn only(p: &mut Project, keep: impl Fn(Id) -> bool) {
    p.sheets.retain(|s| keep(s.id));
    p.boards.retain(|b| keep(b.id));
    drop_objects(p, keep);
    for b in &mut p.boards {
        b.arrays.clear();
        b.unions.clear();
        b.tunings.clear();
        b.tables.clear();
    }
}

impl Export {
    /// One more than any id of ours it has.
    pub(crate) fn next(&self) -> u64 {
        self.ours.iter().max().map_or(1, |i| i.saturating_add(1))
    }

    /// How many bytes its record is, unpacked.
    fn size(&self) -> usize {
        serde_json::to_vec(&self.record()).map_or(0, |t| t.len())
    }

    /// What goes beside a project: nothing of this computer.
    fn record(&self) -> Export {
        Export { files: self.files.clone(), at: self.at, all_saved: self.all_saved, taken: self.taken, ours: self.ours.clone(), sheets: self.sheets.clone(), boards: self.boards.clone(), drawn: self.drawn.clone(), ..Default::default() }
    }

    fn says_no_more_than(&self, other: &Export) -> bool {
        (&self.files, &self.ours, &self.sheets, &self.boards, &self.drawn) == (&other.files, &other.ours, &other.sheets, &other.boards, &other.drawn) && self.at <= other.at && self.taken <= other.taken && self.all_saved <= other.all_saved
    }

    /// Whether `p`, as it is in its file, comes from a design that had all this record has: its
    /// ids go on after those, and some of it is there.
    fn is_all_in(&self, p: &Project) -> bool {
        self.all_saved && p.next_id >= self.next() && !self.shared_ids(p).is_empty()
    }

    /// This record, for the project `who` that it is beside. What of it `p` does not have may never
    /// have been saved, so it is not known to be deleted there unless `p` had it all.
    fn adopted(&self, who: &str, p: &Project, edited: bool) -> Export {
        let mut e = Export { by: [who.to_string()].into(), ..self.record() };
        if edited || !self.is_all_in(p) {
            e.unsaved.insert(who.into(), ELSEWHERE.into());
            e.seen = self.shared_ids(p).iter().map(|i| i.0).collect();
        }
        e
    }

    fn held_by(&self, who: &str) -> bool {
        self.by.is_empty() || self.by.contains(who)
    }

    /// Whether what `who` has open comes from all that was sent.
    fn is_of(&self, who: &Holder) -> bool {
        self.held_by(&who.file) && self.unsaved.get(&who.file).is_none_or(|s| *s == who.session)
    }

    /// What `p` has as this export sent it, by id, kind and place.
    fn shared_ids(&self, p: &Project) -> HashSet<Id> {
        self.wrote().map(|(sent, _)| placed(&sent).intersection(&placed(p)).map(|x| x.0).collect()).unwrap_or_default()
    }

    /// Only what `p`, the design `who`, has or had as this export sent it, and what its file had
    /// then. None when there is nothing.
    fn shared_with(&self, p: &Project, who: &Holder) -> Option<Export> {
        let (mut sent, _) = self.wrote()?;
        let docs = |p: &Project| p.sheets.iter().map(|s| (s.id, s.file.clone())).chain(p.boards.iter().map(|b| (b.id, b.file.clone()))).collect::<HashSet<_>>();
        let mut back = self.shared_ids(p);
        back.extend(self.seen.iter().map(|i| Id(*i)));
        let saved = self.saved.as_ref().filter(|s| s.of.contains(&who.file));
        if back.is_empty() && saved.is_none() {
            return None;
        }
        back.extend(docs(&sent).intersection(&docs(p)).map(|x| x.0));
        let mut keep = back.clone();
        keep.extend(saved.iter().flat_map(|s| &s.had).map(|i| Id(*i)));
        only(&mut sent, |i| keep.contains(&i));
        let sheets = sent.sheets.iter().map(|s| write_sheet(s).ok()).collect::<Option<_>>()?;
        let boards = sent.boards.iter().map(|b| write_board(b).ok()).collect::<Option<_>>()?;
        let drawn = self.drawn.iter().filter(|v| serde_json::from_value::<sch::Item>((*v).clone()).is_ok_and(|i| keep.contains(&i.id))).cloned().collect();
        // Its folder has the whole of it, with edits that `p` does not have: to start from only
        // when it is known what `p` had in their place.
        let dir = if saved.is_some() { self.dir.clone() } else { PathBuf::new() };
        Some(Export { ours: self.ours.iter().copied().filter(|i| keep.contains(&Id(*i))).collect(), sheets, boards, drawn, dir, back, partly: true, saved: saved.cloned(), ..self.clone() })
    }

    /// The documents it wrote, with only what was new in them, and whether they were seen where
    /// Altium's are.
    pub(crate) fn wrote(&self) -> Option<(Project, bool)> {
        let sheets = self.sheets.iter().map(|s| Some(read_sheet(s).ok()?.into())).collect::<Option<_>>()?;
        let boards = self.boards.iter().map(|b| Some(read_board(b).ok()?.into())).collect::<Option<_>>()?;
        Some((Project { sheets, boards, altium: Some(AltiumLink { files: self.files.clone(), ..Default::default() }), ..Default::default() }, self.taken))
    }

    /// With its documents under other names.
    pub(crate) fn renamed(&self, to: &Names) -> Export {
        let mut out = Export { names: to.clone(), saved: self.saved.as_ref().map(|s| s.renamed(to)), ..self.clone() };
        // One that cannot be read is left as it is, for `project` to say so.
        if let Some((mut p, _)) = self.wrote().filter(|_| !to.is_empty()) {
            rename(&mut p, to);
            if let (Ok(sheets), Ok(boards)) = (p.sheets.iter().map(|s| write_sheet(s)).collect(), p.boards.iter().map(|b| write_board(b)).collect()) {
                (out.sheets, out.boards) = (sheets, boards);
            }
        }
        out
    }

    /// This without the documents in `aside`.
    pub(crate) fn without(self, aside: &[Id]) -> Export {
        Export { aside: aside.to_vec(), ..self }
    }

    fn others(&self, mut p: Project) -> Project {
        p.sheets.retain(|s| !self.aside.contains(&s.id));
        p.boards.retain(|b| !self.aside.contains(&b.id));
        p
    }

    /// All it wrote, as a design with our ids. None when an older CopperCraft remembered it.
    fn whole(&self, ours: &Project, next: &mut u64) -> Option<Project> {
        let mut p = altium_whole::read(&self.dir, &self.files, next)?;
        rename(&mut p, &self.names);
        items_of_parts(&mut p, ours, next);
        coppercraft_connect::variants::load(&mut p);
        p.boards.iter_mut().for_each(|b| one_net_a_name(b));
        Some(self.others(p))
    }

    /// What was new, as a design with the ids of `ours`. Its other ids are new ones from `next`.
    fn project(&self, ours: &Project, next: &mut u64) -> Option<Project> {
        let mut p = Project::default();
        for s in &self.sheets {
            p.sheets.push(read_sheet(s).ok()?.into());
        }
        for b in &self.boards {
            p.boards.push(read_board(b).ok()?.into());
        }
        *next = self.ours.iter().map(|i| i.saturating_add(1)).fold(*next, u64::max);
        renumber(&mut p, &mut self.ours.iter().map(|i| (*i, *i)).collect(), next);
        items_of_parts(&mut p, ours, next);
        Some(self.others(p))
    }
}

/// Give what is in the footprints of `p` the ids it has in `ours`, where need be by its place in its part. A
/// footprint placed by an older CopperCraft had the ids of its library, which are other things too:
/// what is not in `ours` gets a new one when something else has its id.
fn items_of_parts(p: &mut Project, ours: &Project, next: &mut u64) {
    let mut taken = HashSet::new();
    each_id(&mut ours.clone(), &mut |i| { taken.insert(*i); });
    p.sheets.iter().flat_map(|s| &s.items).for_each(|i| { taken.insert(i.id); });
    p.boards.iter().flat_map(|b| b.items.iter().chain(&b.shelved).map(|i| i.id).chain(b.components.iter().map(|c| c.id))).for_each(|i| { taken.insert(i); });
    let here: HashMap<Id, &Shared<Component>> = ours.boards.iter().flat_map(|b| &b.components).map(|c| (c.id, c)).collect();
    let kinds = |c: &Component| c.footprint.items.iter().map(|i| pcb_object(&i.kind)).collect::<Vec<_>>();
    for b in &mut p.boards {
        let b = &mut **b;
        for c in &mut b.components {
            let like = here.get(&c.id);
            let own: HashSet<Id> = like.iter().flat_map(|o| &o.footprint.items).map(|i| i.id).collect();
            let by_place = like.filter(|o| kinds(o) == kinds(c) && !c.footprint.items.iter().all(|i| own.contains(&i.id)));
            let was: Vec<Id> = c.footprint.items.iter().map(|i| i.id).collect();
            for (k, i) in c.footprint.items.iter_mut().enumerate() {
                if let Some(o) = by_place {
                    i.id = o.footprint.items[k].id;
                } else if !own.contains(&i.id) && !taken.insert(i.id) {
                    (i.id, *next) = (Id(*next), *next + 1);
                }
            }
            KeepOutKinds::follow(&mut b.keepout_kinds, c.id, &was, &c.footprint.items);
        }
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

/// The objects of a design, each with where it is: its document, by its id in `ids`, and its place there.
fn spots(p: &Project, ids: &HashMap<u64, u64>) -> Vec<(Id, String)> {
    let spot = |doc: Id, kind: &str, at: Option<Point>| at.map(|at| format!("{kind} in {} at {} {}", ids.get(&doc.0).unwrap_or(&doc.0), on_grid(at.x), on_grid(at.y)));
    let sheets = p.sheets.iter().flat_map(|s| s.items.iter().map(move |i| (s.id, i))).filter(|(_, i)| !matches!(i.kind, sch::Kind::Component(_)));
    let boards = p.boards.iter().flat_map(|b| b.items.iter().chain(&b.shelved).map(move |i| (b.id, i)));
    let sheets = sheets.filter_map(|(d, i)| Some((i.id, spot(d, sch_object(&i.kind), i.kind.anchor())?)));
    sheets.chain(boards.filter_map(|(d, i)| Some((i.id, spot(d, pcb_object(&i.kind), i.kind.anchor())?)))).collect()
}

/// [`spots`], and the parts with what they are called.
fn placed(p: &Project) -> HashSet<(Id, String)> {
    let mut out: HashSet<_> = spots(p, &HashMap::new()).into_iter().collect();
    let at = |doc: Id, what: &str, at: Point| format!("{what} in {} at {} {}", doc.0, on_grid(at.x), on_grid(at.y));
    for s in &p.sheets {
        out.extend(s.items.iter().filter_map(|i| if let sch::Kind::Component(c) = &i.kind { Some((i.id, at(s.id, &c.designator, c.placement.at))) } else { None }));
    }
    for b in &p.boards {
        out.extend(b.components.iter().map(|c| (c.id, at(b.id, &c.designator, c.placement.at))));
    }
    out
}

/// The objects that are still here of `sent`, the last export, and not `known` to be in Altium's
/// files, each with a new one there that it may be: one like it elsewhere, or another in its place.
fn alike(ours: &Project, sent: &Project, theirs: &Project, ids: &HashMap<u64, u64>, known: impl Fn(Id) -> bool) -> Vec<(Id, Id)> {
    let mut here = HashSet::new();
    each_id(&mut ours.clone(), &mut |i| { here.insert(*i); });
    let mut asks: Vec<(Id, Id)> = vec![];
    for [sent, theirs] in [[shapes(sent), shapes(theirs)], [spots(sent, ids), spots(theirs, ids)]] {
        let mut new: HashMap<String, Vec<Id>> = HashMap::new();
        for (i, s) in theirs.into_iter().filter(|(i, _)| !ids.contains_key(&i.0)) {
            new.entry(s).or_default().push(i);
        }
        for (i, s) in sent {
            if here.contains(&i) && !known(i) && !asks.iter().any(|a| a.0 == i) && let Some(like) = new.get_mut(&s) {
                // Each gets one of its own, as long as there are enough.
                asks.push((i, if like.len() > 1 { like.remove(0) } else { like[0] }));
            }
        }
    }
    asks
}

/// Make `base` what Altium was given, by the export that `theirs` comes from: each document that
/// certainly does is as that export wrote it, and any other gets its new objects. `same` gives each
/// object of `theirs` its id in `base`. `from` says whether `theirs` comes from the last export,
/// for when that cannot be told. The `asks` are the objects for which it must be told, each with
/// the id of what it may be in `theirs`, as [`alike`] has it. `drawn` are the parts that export drew, as they were here.
pub fn start_from(all: &[Export], from: Option<bool>, ours: &Project, base: &mut Project, theirs: &Project, same: impl Fn(&Project) -> HashMap<u64, u64>, next: &mut u64) -> Start {
    let mut ids = same(base);
    let Some(read) = all.iter().map(|e| e.project(ours, next)).collect::<Option<Vec<Project>>>().filter(|r| !r.is_empty()) else { return Start { ids, asks: vec![], drawn: Drawn::new(), unsure: vec![] } };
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
    let (mut given, mut likely) = (None, HashSet::new());
    let range = if from.is_some() { last } else { all.len() };
    for k in if from == Some(true) { last..all.len() } else { 0..range }.rev() {
        let whole = all[k].whole(ours, next);
        let seen = whole.as_ref().map(|w| altium_whole::seen_in(base, w, theirs)).unwrap_or_default();
        if k == last {
            likely = seen.keys().copied().collect();
        }
        let seen: HashSet<Id> = seen.into_iter().filter(|s| s.1).map(|s| s.0).collect();
        if from == Some(true) || all[k].taken || files(k) || !seen.is_empty() || objects(k) {
            given = Some((k, whole, seen));
            break;
        }
    }
    let put = Put { ours, theirs, link: ours.altium.as_ref().map(|l| &l.files) };
    let mut drawn = Drawn::new();
    let mut sure = HashSet::new();
    if let Some((k, whole, seen)) = &given {
        if let Some(w) = whole {
            as_sent(base, w, ours);
        }
        let was = base.clone();
        let items = all[*k].drawn.iter().filter_map(|v| serde_json::from_value::<sch::Item>(v.clone()).ok());
        drawn = items.filter_map(|i| if let sch::Kind::Component(c) = i.kind { Some((i.id, c)) } else { None }).collect();
        let mut new = read[*k].clone();
        put.only_there(&mut new, &all[*k]);
        add(&new, ours, base, &mut drawn);
        if let Some(w) = whole {
            sure = put.whole(base, w, &all[*k], seen, from == Some(true));
        }
        ids = found(&new, &was, &same(base));
        // Of an export that all of the design is from, nothing is to be put back.
        if let Some(s) = all[*k].saved.as_ref().filter(|_| all[*k].partly) {
            let docs = theirs.sheets.len() + theirs.boards.len();
            let sheets = sheet_pairs(base, theirs).into_iter().filter(|x| sure.contains(&x.1)).map(|x| base.sheets[x.0].id);
            let boards = board_pairs(base, theirs).into_iter().filter(|x| sure.contains(&(theirs.sheets.len() + x.1))).map(|x| base.boards[x.0].id);
            let certain: HashSet<Id> = sheets.chain(boards).collect();
            let gone = s.put_back(base, &mut drawn, |i| certain.contains(&i), sure.contains(&docs), &all[*k].back);
            // Something new here can have the same id.
            ids.retain(|_, i| !gone.contains(i));
            still_there(base, ours, &mut ids, &same(&was));
        }
    }
    let likely = put.places(&read[last], |id| likely.contains(&id));
    let unsure = put.edited().filter(|j| from.is_none() && !sure.contains(j)).map(|j| (j, likely.contains(&j))).collect();
    let given = given.map(|g| g.0);
    let mut asks = vec![];
    if from.is_none() && given != Some(last) {
        let told: HashSet<u64> = given.map(|k| all[k].ours.iter().copied().collect()).unwrap_or_default();
        let there: HashSet<u64> = found(&read[last], base, &ids).values().copied().collect();
        asks = alike(ours, &read[last], theirs, &ids, |i| told.contains(&i.0) || there.contains(&i.0));
    }
    Start { ids, asks, drawn, unsure }
}

/// Give each part of `base` that was deleted here after the export `w` the id it had then: what that
/// says of it, as in a variant, is of the same part.
fn as_sent(base: &mut Project, w: &Project, ours: &Project) {
    let [here, has] = [ours, &*base].map(ids_of);
    let on_sheet = |s: &sch::Sheet| s.items.iter().filter_map(|i| if let sch::Kind::Component(c) = &i.kind { Some((c.unique_id.clone(), i.id.0)) } else { None }).collect::<Vec<_>>();
    let on_board = |b: &Board| b.components.iter().map(|c| (c.unique_id.clone(), c.id.0)).collect::<Vec<_>>();
    let mut parts: Vec<_> = sheet_pairs(w, base).into_iter().map(|(i, j)| (on_sheet(&w.sheets[i]), on_sheet(&base.sheets[j]))).collect();
    parts.extend(board_pairs(w, base).into_iter().map(|(i, j)| (on_board(&w.boards[i]), on_board(&base.boards[j]))));
    let mut to = HashMap::new();
    for (sent, now) in parts {
        let one = |v: &[(String, u64)], u: &str| Some(v.iter().filter(|x| x.0 == u).map(|x| x.1).collect::<Vec<_>>()).filter(|v| v.len() == 1).map(|v| v[0]);
        for (u, i) in now.iter().filter(|x| !x.0.is_empty() && !here.contains(&x.1)) {
            if let Some(then) = one(&sent, u).filter(|t| one(&now, u).is_some() && !here.contains(t) && !has.contains(t)) {
                to.insert(*i, then);
            }
        }
    }
    if !to.is_empty() {
        number(base, |i| Id(to.get(&i).copied().unwrap_or(i)));
    }
}

/// Which documents of an export are in Altium's files.
struct Put<'a> {
    ours: &'a Project,
    theirs: &'a Project,
    /// The files as they were imported.
    link: Option<&'a BTreeMap<String, String>>,
}

impl Put<'_> {
    /// The hash of the document of Altium's called `file`, or of its project file.
    fn hash(&self, file: Option<&str>) -> Option<&String> {
        let link = self.theirs.altium.as_ref()?;
        let main = || link.path.file_name().and_then(|n| n.to_str());
        link.files.get(file.map_or_else(main, |f| self.theirs.altium_key(f))?)
    }

    /// Whether that file is not as it was imported.
    fn is_new(&self, file: Option<&str>) -> bool {
        self.hash(file).is_none_or(|h| !self.link.is_some_and(|l| l.values().any(|x| x == h)))
    }

    /// The places of the documents that are not as they were imported: the boards after the sheets,
    /// and then the project file.
    fn edited(&self) -> impl Iterator<Item = usize> {
        let files = self.theirs.sheets.iter().map(|s| &s.file).chain(self.theirs.boards.iter().map(|b| &b.file));
        files.map(|f| Some(f.as_str())).chain([None]).enumerate().filter(|(_, f)| self.is_new(*f)).map(|(j, _)| j)
    }

    /// The places of the documents of `p` for which `is` holds, as [`Self::edited`] has them.
    fn places(&self, p: &Project, is: impl Fn(Id) -> bool) -> HashSet<usize> {
        let sheets = sheet_pairs(p, self.theirs).into_iter().filter(|x| is(p.sheets[x.0].id)).map(|x| x.1);
        sheets.chain(board_pairs(p, self.theirs).into_iter().filter(|x| is(p.boards[x.0].id)).map(|x| self.theirs.sheets.len() + x.1)).collect()
    }

    /// Leave in `new`, of the export `e`, the documents that can have been put with Altium's: not
    /// one that is there as it was imported, and none that is not there though the project file is
    /// as it was.
    fn only_there(&self, new: &mut Project, e: &Export) {
        let wrote = |f: Option<&str>| self.hash(f).is_some_and(|h| e.files.values().any(|x| x == h));
        let there = |f: Option<&str>| self.is_new(f) || wrote(f);
        let listed = there(None);
        let (s, b): (HashMap<_, _>, HashMap<_, _>) = (sheet_pairs(new, self.theirs).into_iter().collect(), board_pairs(new, self.theirs).into_iter().collect());
        let known = |id: Id| self.ours.sheets.iter().any(|s| s.id == id && s.imported > 0) || self.ours.boards.iter().any(|b| b.id == id && b.imported > 0);
        let mut n = 0..;
        new.sheets.retain(|x| n.next().and_then(|k| s.get(&k)).map_or(listed || known(x.id), |j| there(Some(&self.theirs.sheets[*j].file))));
        let mut n = 0..;
        new.boards.retain(|x| n.next().and_then(|k| b.get(&k)).map_or(listed || known(x.id), |j| there(Some(&self.theirs.boards[*j].file))));
    }

    /// Put each document of `w`, all that the export `e` wrote, in `base` that one of Altium's
    /// certainly comes from: `seen` in it, or by its file. `all` says that every one does. Returns
    /// their places, as [`Self::edited`] has them.
    fn whole(&self, base: &mut Project, w: &Project, e: &Export, seen: &HashSet<Id>, all: bool) -> HashSet<usize> {
        let sure = |f: Option<&str>, id: Id| self.is_new(f) && (all || e.taken || seen.contains(&id) || self.hash(f).is_some_and(|h| e.files.values().any(|x| x == h)));
        let mut out = HashSet::new();
        for (i, j) in sheet_pairs(w, self.theirs) {
            let (s, t) = (&w.sheets[i], &self.theirs.sheets[j]);
            if sure(Some(&t.file), s.id) && s.imported == t.imported {
                match base.sheets.iter_mut().find(|b| b.id == s.id) {
                    Some(b) => *b = s.clone(),
                    None => base.sheets.push(s.clone()),
                }
                out.insert(j);
            }
        }
        let sheets = self.theirs.sheets.iter().enumerate().filter(|(j, _)| out.contains(j)).map(|(_, t)| &t.file);
        let sheets: HashSet<&String> = sheets.collect();
        let sheets: HashSet<String> = w.sheets.iter().filter(|s| sheets.contains(&s.file)).flat_map(|s| &s.items).map(|i| i.id.0.to_string()).collect();
        for (i, j) in board_pairs(w, self.theirs) {
            let (s, t) = (&w.boards[i], &self.theirs.boards[j]);
            let was = base.boards.iter().find(|b| b.id == s.id).cloned();
            if sure(Some(&t.file), s.id) && s.imported == t.imported {
                match base.boards.iter_mut().find(|b| b.id == s.id) {
                    Some(b) => *b = s.clone(),
                    None => base.boards.push(s.clone()),
                }
                out.insert(self.theirs.sheets.len() + j);
            } else if let Some(b) = base.boards.iter_mut().find(|b| b.id == s.id) {
                // The part of a sheet that is used several times is at the end of a path.
                from_sheets(b, s, |part| part.rsplit('/').next().is_some_and(|i| sheets.contains(i)));
            }
            if let (Some(was), Some(b)) = (was, base.boards.iter_mut().find(|b| b.id == s.id)) {
                self.not_updated(b, &was);
            }
        }
        if sure(None, Id(0)) {
            (base.name, base.params, base.variants, base.harness_types) = (w.name.clone(), w.params.clone(), w.variants.clone(), w.harness_types.clone());
            out.insert(self.theirs.sheets.len() + self.theirs.boards.len());
        }
        out
    }

    /// A value changed on a sheet and sent before the board here was updated from it: the board has
    /// the one that `was` in the base, so that is the one to start from, and not a change made here.
    fn not_updated(&self, b: &mut Board, was: &Board) {
        let Some(ours) = self.ours.boards.iter().find(|o| o.id == b.id) else { return };
        let on_sheets: HashMap<String, &Vec<Param>> = self.ours.sheets.iter().flat_map(|s| &s.items).filter_map(|i| if let sch::Kind::Component(c) = &i.kind { Some((i.id.0.to_string(), &c.params)) } else { None }).collect();
        for c in &mut b.components {
            let (Some(o), Some(was)) = (ours.components.iter().find(|x| x.id == c.id), was.components.iter().find(|x| x.id == c.id)) else { continue };
            let Some(sheet) = o.part.rsplit('/').next().and_then(|i| on_sheets.get(i)) else { continue };
            let names: BTreeSet<&String> = was.params.iter().chain(&c.params).chain(*sheet).map(|p| &p.name).filter(|n| *n != COMPONENT_HEIGHT && *n != "Comment").collect();
            let here = |n: &str| param(&o.params, n);
            let behind: Vec<String> = names.into_iter().filter(|n| here(n) == param(&was.params, n) && here(n) != param(sheet, n) && here(n) != param(&c.params, n)).cloned().collect();
            for n in behind {
                let at = c.params.iter().position(|p| p.name == n);
                match (at, was.params.iter().find(|p| p.name == n)) {
                    (Some(k), Some(p)) => c.params[k] = p.clone(),
                    (Some(k), None) => _ = c.params.remove(k),
                    (None, Some(p)) => c.params.push(p.clone()),
                    (None, None) => {}
                }
            }
        }
    }
}

/// Give the parts of `b`, from a board file that is as it was, what the board `w` has of the sheets
/// sent with it: a PcbDoc holds only a part's comment and height. `sent` says which parts were.
pub(crate) fn from_sheets(b: &mut Board, w: &Board, sent: impl Fn(&str) -> bool) {
    let own = |p: &&Param| p.name == COMPONENT_HEIGHT || p.name == "Comment";
    for c in &mut b.components {
        let Some(new) = w.components.iter().find(|x| x.id == c.id && sent(&x.part)) else { continue };
        let params: Vec<Param> = c.params.iter().filter(own).chain(new.params.iter().filter(|p| !own(p))).cloned().collect();
        if c.params != params {
            c.params = params;
        }
    }
}

/// Put what is in `e` into `base`. One whose id is another kind of thing in `ours` was undone here.
/// A part that was put in the place of another takes its place there too, unless the file still has
/// the other: then it is not one of `drawn`.
fn add(e: &Project, ours: &Project, base: &mut Project, drawn: &mut Drawn) {
    let mut kinds: HashMap<Id, &'static str> = ours.sheets.iter().flat_map(|s| &s.items).map(|i| (i.id, sch_object(&i.kind))).collect();
    for b in &ours.boards {
        kinds.extend(b.items.iter().chain(&b.shelved).map(|i| (i.id, pcb_object(&i.kind))));
        kinds.extend(b.components.iter().map(|c| (c.id, "component")));
    }
    let same = |i: Id, kind: &str| kinds.get(&i).is_none_or(|k| *k == kind);
    for s in &e.sheets {
        match base.sheets.iter_mut().find(|b| b.id == s.id) {
            Some(b) => {
                let at: HashMap<Id, usize> = b.items.iter().enumerate().map(|(k, i)| (i.id, k)).collect();
                for i in s.items.iter().filter(|i| same(i.id, sch_object(&i.kind))) {
                    match at.get(&i.id) {
                        None => b.items.push(i.clone()),
                        Some(k) if same_item(&b.items[*k], i, &[]) => { drawn.remove(&i.id); }
                        Some(k) => b.items[*k] = i.clone(),
                    }
                }
            }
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
