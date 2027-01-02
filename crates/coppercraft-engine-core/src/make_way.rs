//! Saving beside somebody else's work: another session added documents to the project on disk that
//! this one never had. A save keeps them, and what is new here takes ids and names of its own.

use crate::Session;
use coppercraft_connect::child_sheet;
use coppercraft_model::sch::Kind;
use coppercraft_model::{Id, Project, file, panel, pcb};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

/// How far past the ids in use the new ones start: the window can go on handing out ids while a
/// copy of its session saves (see [`Session::take_save`]).
const ROOM: u64 = 1000;

/// What a save changed in the design to make way.
#[derive(Clone, Default)]
pub struct Way {
    /// Documents and models: the id each had, and has now.
    ids: BTreeMap<Id, Id>,
    next_id: u64,
    /// The documents that keep their name whatever others are called.
    known: BTreeSet<Id>,
    sheet_names: HashSet<String>,
    board_names: HashSet<String>,
}

/// What becomes of the documents on disk when the design here is saved over them, by file name.
#[derive(Debug, Default, PartialEq)]
pub struct Fate {
    /// The `.ccprj`, when what it holds besides the lists of documents, models and pictures
    /// changed on disk (parameters, variants, libraries...): written over.
    pub project: Option<String>,
    /// Changed since they were read here, and written over.
    pub replaced: Vec<String>,
    /// Changed, and removed here with their files.
    pub trashed: Vec<String>,
    /// Taken out of the project; the files stay.
    pub out: Vec<String>,
    /// Added by somebody else, never open here: they stay in the project.
    pub kept: Vec<String>,
    /// The work was recovered from an autosave that does not say what the files held: `project`
    /// and `replaced` are all there are, and none is known to have changed.
    pub unsure: bool,
}

impl Fate {
    /// What the `.ccprj` holds itself, for messages.
    pub const PROJECT_HOLDS: &str = "parameters, variants, libraries or other project settings";

    /// Why a save asks when it is [`Fate::unsure`], for messages.
    pub const UNSURE: &str = "This work was recovered from an autosave that an older version of CopperCraft wrote, or a damaged one, so CopperCraft cannot tell whether the project's files changed since.";

    /// In words: "replaces Main.ccsch with what is open here; keeps ...".
    pub fn text(&self) -> String {
        let part = |files: &[String], before: &str, after: &str| (!files.is_empty()).then(|| format!("{before} {}{after}", files.join(", ")));
        if self.unsure {
            return [
                Some("replaces the project's files with what is open here".to_string()),
                part(&self.trashed, "moves", " to the Trash, as asked when it was removed here"),
                part(&self.out, "takes", " out of the project (the files stay)"),
                part(&self.kept, "keeps", " in the project, though it is not open here (open the project again to see it)"),
            ].into_iter().flatten().collect::<Vec<_>>().join("; ");
        }
        let project = self.project.as_ref().map(|f| format!("replaces the {} in {f}, which changed on disk, with those open here", Self::PROJECT_HOLDS));
        [
            project,
            part(&self.replaced, "replaces", " with what is open here"),
            part(&self.trashed, "moves", " to the Trash, as asked when it was removed here"),
            part(&self.out, "takes", " out of the project, which the project on disk has and the design open here does not (the files stay)"),
            part(&self.kept, "keeps", " in the project, added there since it was opened here (open the project again to see it)"),
        ].into_iter().flatten().collect::<Vec<_>>().join("; ")
    }
}

/// A new name and file for a document whose name or file is in `taken` (lower case): `name 2`,
/// `name 3`... with the file named after it. None when both are free.
pub fn rename(name: &str, file: &str, ext: &str, taken: &HashSet<String>) -> Option<(String, String)> {
    let free = |n: &str, f: &str| !taken.contains(&n.to_lowercase()) && !taken.contains(&f.to_lowercase());
    if free(name, file) {
        return None;
    }
    (2..).map(|k| format!("{name} {k}")).map(|n| (format!("{n}.{ext}"), n)).find(|(f, n)| free(n, f)).map(|(f, n)| (n, f))
}

/// The ending of `file`, for a new name of the same document.
fn ending<'a>(file: &'a str, or: &'a str) -> &'a str {
    file.rsplit_once('.').map_or(or, |f| f.1)
}

impl Way {
    /// Make way in `p`, the design or a state of it to undo to. Returns what was renamed.
    fn apply(&self, p: &mut Project) -> Vec<(String, String)> {
        let new = |id: Id| self.ids.get(&id).copied();
        for s in &mut p.sheets {
            if let Some(id) = new(s.id) { s.id = id }
        }
        for b in &mut p.boards {
            if let Some(id) = new(b.id) { b.id = id }
            // Documents and parts are shared with the undo steps until they change: touch no other.
            let moves = |c: &pcb::Component| c.footprint.bodies.iter().any(|x| x.model.and_then(new).is_some());
            for k in (0..b.components.len()).filter(|k| moves(&b.components[*k])).collect::<Vec<_>>() {
                for x in &mut b.components[k].footprint.bodies {
                    x.model = x.model.map(|m| new(m).unwrap_or(m));
                }
            }
        }
        if let Some(l) = &mut p.kicad {
            l.board = l.board.map(|id| new(id).unwrap_or(id));
        }
        if p.models.iter().any(|m| new(m.id).is_some()) {
            p.models.iter_mut().for_each(|m| m.id = new(m.id).unwrap_or(m.id));
        }
        if p.change_orders.iter().any(|o| new(o.board).is_some()) {
            p.change_orders.iter_mut().for_each(|o| o.board = new(o.board).unwrap_or(o.board));
        }
        p.doomed.iter_mut().for_each(|d| d.id = new(d.id).unwrap_or(d.id));
        p.left.renumber(&self.ids);
        p.next_id = p.next_id.max(self.next_id);
        self.rename_sheets(p).into_iter().chain(self.rename_boards(p)).collect()
    }

    fn rename_sheets(&self, p: &mut Project) -> Vec<(String, String)> {
        let clash: Vec<usize> = p.sheets.iter().enumerate().filter(|(_, s)| !self.known.contains(&s.id) && rename(&s.name, &s.file, "", &self.sheet_names).is_some()).map(|(i, _)| i).collect();
        let mut done = vec![];
        for i in clash {
            // Its sheet symbols find it by name: look before it changes.
            let mut symbols = vec![];
            for (k, sheet) in p.sheets.iter().enumerate() {
                symbols.extend(sheet.items.iter().enumerate().filter(|(_, x)| matches!(&x.kind, Kind::SheetSymbol(s) if child_sheet(p, s) == Some(i))).map(|(n, _)| (k, n)));
            }
            let taken = p.sheets.iter().flat_map(|s| [s.name.to_lowercase(), s.file.to_lowercase()]).chain(self.sheet_names.iter().cloned()).collect();
            let sheet = &mut p.sheets[i];
            let Some((name, file)) = rename(&sheet.name, &sheet.file, ending(&sheet.file, file::SHEET_EXT), &taken) else { continue };
            done.push((std::mem::replace(&mut sheet.name, name.clone()), name));
            sheet.file.clone_from(&file);
            for (k, n) in symbols {
                if let Kind::SheetSymbol(s) = &mut p.sheets[k].items[n].kind { s.file.clone_from(&file) }
            }
        }
        done
    }

    fn rename_boards(&self, p: &mut Project) -> Vec<(String, String)> {
        let clash: Vec<usize> = p.boards.iter().enumerate().filter(|(_, b)| !self.known.contains(&b.id) && rename(&b.name, &b.file, "", &self.board_names).is_some()).map(|(i, _)| i).collect();
        let mut done = vec![];
        for i in clash {
            let mut panels = vec![];
            for (k, board) in p.boards.iter().enumerate() {
                panels.extend(board.arrays.iter().enumerate().filter(|(_, a)| panel::child(p, a).is_ok_and(|c| c.0 == i)).map(|(n, _)| (k, n)));
            }
            let taken = p.boards.iter().flat_map(|b| [b.name.to_lowercase(), b.file.to_lowercase()]).chain(self.board_names.iter().cloned()).collect();
            let board = &mut p.boards[i];
            let Some((name, file)) = rename(&board.name, &board.file, ending(&board.file, file::BOARD_EXT), &taken) else { continue };
            done.push((std::mem::replace(&mut board.name, name.clone()), name));
            board.file.clone_from(&file);
            for (k, n) in panels {
                p.boards[k].arrays[n].child.clone_from(&file);
            }
        }
        done
    }
}

impl Session {
    /// Before a save to `path`, the project's own file: give what is new here ids and names that no
    /// document has which the save keeps. Returns what was renamed.
    pub fn make_way(&mut self, path: &Path) -> Vec<(String, String)> {
        self.way = None;
        let keeps = file::keeps(&self.project, path);
        if keeps.docs.is_empty() {
            return vec![];
        }
        let docs: BTreeSet<Id> = keeps.docs.iter().map(|d| d.id).collect();
        let states = || std::iter::once(&self.project).chain(self.undo.iter().chain(&self.redo).map(|s| &s.1));
        let mut clash = BTreeSet::new();
        for p in states() {
            clash.extend(p.sheets.iter().map(|s| s.id).chain(p.boards.iter().map(|b| b.id)).filter(|id| docs.contains(id)));
            clash.extend(p.models.iter().filter(|m| keeps.models.iter().any(|(id, path)| *id == m.id && *path != file::model_path(m))).map(|m| m.id));
        }
        let top = docs.iter().map(|id| id.0 + 1).max().unwrap_or(0);
        let mut next_id = states().map(|p| p.next_id).fold(keeps.next_id.max(top), u64::max);
        if !clash.is_empty() {
            next_id += ROOM;
        }
        let ids = clash.into_iter().map(|id| { next_id += 1; (id, Id(next_id - 1)) }).collect();
        let dir = file::locate(path).ok().and_then(|h| h.parent().map(Path::to_path_buf)).unwrap_or_default();
        let known = self.project.left.known(&dir).into_iter().flatten().map(|e| e.id).collect();
        self.way = Some(Way { ids, next_id, known, sheet_names: keeps.sheet_names.into_iter().collect(), board_names: keeps.board_names.into_iter().collect() });
        self.follow_way()
    }

    /// Make the way of the last save in the design and in the states undo and redo go to.
    pub(crate) fn follow_way(&mut self) -> Vec<(String, String)> {
        let Some(way) = self.way.take() else { return vec![] };
        for step in self.undo.iter_mut().chain(&mut self.redo) {
            way.apply(&mut step.1);
        }
        let renamed = way.apply(&mut self.project);
        if !way.ids.is_empty() {
            self.project_generation = self.project_generation.wrapping_add(1);
        }
        self.way = Some(way);
        renamed
    }

    /// The save went through and what came after it did not, so the design of before, `was`, is put
    /// back: it still goes with the files as they are now.
    pub fn put_back(&mut self, mut was: Project) {
        if self.project.left.same_place(&was.left) {
            if let Some(way) = &self.way {
                way.apply(&mut was);
            }
            was.left.clone_from(&self.project.left);
        }
        self.project = was;
    }

    /// What a save over the project's files does to those that something else changed or added.
    pub fn fate_on_disk(&self) -> Fate {
        let Some(path) = self.path.as_deref() else { return Fate::default() };
        let name = |f: &std::path::PathBuf| f.file_name().map(|n| n.to_string_lossy().into_owned());
        let out = file::unlisted_by_save(&self.project, path);
        let header = file::locate(path).unwrap_or_default();
        let changed: Vec<_> = self.on_disk.changed().into_iter().filter(|f| *f != header && !out.contains(f)).collect();
        let (trashed, replaced): (Vec<_>, Vec<_>) = changed.into_iter().partition(|f| self.project.doomed.iter().any(|d| d.file == file::place(f)));
        let names = |files: &[std::path::PathBuf]| files.iter().filter_map(name).collect::<Vec<_>>();
        Fate { project: self.on_disk.project_changed().and_then(|f| name(&f.to_path_buf())), replaced: names(&replaced), trashed: names(&trashed), out: names(&out), kept: names(&file::kept_files(&self.project, path)), unsure: self.on_disk.unsure() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_renamed_board_stays_the_kicad_board() {
        let old = Id(1);
        let mut p = Project::new("Demo");
        p.boards.push(pcb::Board::new(old, "Main").into());
        p.kicad = Some(coppercraft_model::KicadLink { board: Some(old), ..Default::default() });
        let way = Way { ids: [(old, Id(2))].into_iter().collect(), next_id: 3, ..Default::default() };
        way.apply(&mut p);
        assert_eq!(p.boards[0].id, Id(2));
        assert_eq!(p.kicad.as_ref().and_then(|l| l.board), Some(Id(2)));
    }
}
