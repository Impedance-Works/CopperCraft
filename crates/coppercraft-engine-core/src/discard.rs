//! Putting sheets and boards back to how they were saved, and what goes out of step when only
//! some of them are: the history says which documents each step changed together.

use crate::{Error, Result, Session};
use coppercraft_model::{Id, Project, Shared, file, pcb, sch};
use std::collections::BTreeSet;

/// The command that discards. Its result is what was saved, so nothing tidies up after it.
pub const DISCARD: &str = "project.discard_changes";

#[derive(PartialEq)]
enum Doc<'a> {
    Sheet(&'a Shared<sch::Sheet>),
    Board(&'a Shared<pcb::Board>),
}

impl Doc<'_> {
    fn name(&self) -> &str {
        match self {
            Doc::Sheet(s) => &s.name,
            Doc::Board(b) => &b.name,
        }
    }

    fn has_work(&self) -> bool {
        match self {
            Doc::Sheet(s) => !s.items.is_empty(),
            Doc::Board(b) => !(b.components.is_empty() && b.items.is_empty() && b.arrays.is_empty() && b.shelved.is_empty() && b.cutouts.is_empty()),
        }
    }
}

fn doc(p: &Project, id: Id) -> Option<Doc<'_>> {
    p.sheets.iter().find(|s| s.id == id).map(Doc::Sheet).or_else(|| p.boards.iter().find(|b| b.id == id).map(Doc::Board))
}

fn ids(p: &Project) -> impl Iterator<Item = Id> + '_ {
    p.sheets.iter().map(|s| s.id).chain(p.boards.iter().map(|b| b.id))
}

/// Whether the project itself has something else, not its documents.
fn rest_differs(a: &Project, b: &Project) -> bool {
    a.name != b.name || a.params != b.params || a.variants != b.variants || a.harness_types != b.harness_types
}

/// The boards with a change order that only one of the two states has.
fn ordered(a: &Project, b: &Project) -> BTreeSet<Id> {
    let only = |a: &Project, b: &Project| a.change_orders.iter().filter(|o| !o.undone && !b.change_orders.iter().any(|x| x.id == o.id && !x.undone)).map(|o| o.board).collect::<Vec<_>>();
    if Shared::same(&a.change_orders, &b.change_orders) { return BTreeSet::new() }
    only(a, b).into_iter().chain(only(b, a)).collect()
}

/// What discarding the changes of some documents means for the rest of the project.
#[derive(Default, Debug)]
pub struct DiscardPlan {
    /// Documents changed in the same steps, still unsaved: they are out of step if they stay.
    pub with: Vec<Id>,
    /// Those that were never saved and are not empty: discarding takes them out of the project.
    pub removes: Vec<Id>,
    /// Parameters, variants or harness types changed in the same steps. They stay.
    pub project: bool,
}

impl Session {
    /// The names of these documents, for a message.
    pub fn doc_names(&self, ids: &[Id]) -> String {
        ids.iter().filter_map(|&id| doc(&self.project, id)).map(|d| d.name().to_string()).collect::<Vec<_>>().join(", ")
    }

    /// Whether the document is something that no file has, though it is as it came: an imported
    /// design, an example or a copy, before its first save.
    pub(crate) fn never_filed(&self, id: Id) -> bool {
        self.path.is_none() && self.dirty && doc(&self.project, id).is_some_and(|d| d.has_work())
    }

    /// A recovery could not read the project's saved file: the empty baseline does not say what it held.
    pub fn set_document_baseline_unreadable(&mut self, unreadable: bool) {
        self.document_baseline_unreadable = unreadable;
    }

    /// The project as it was last read or saved: nothing, when no file has it yet. A session that
    /// does not track saves reads it.
    fn saved_project(&self) -> Result<Project> {
        let Some(path) = &self.path else { return Ok(Project::default()) };
        if let Some(base) = self.document_baseline.as_ref().filter(|_| !self.document_baseline_unreadable) {
            return Ok(base.project.clone());
        }
        let mut p = file::open(path).map_err(|e| Error::Refused(format!("nothing was discarded: {} cannot be read ({e}). Save to keep what is open here", path.display())))?;
        coppercraft_connect::variants::load(&mut p);
        Ok(p)
    }

    /// The files of these documents still hold what was read from them or saved to them.
    fn files_as_saved(&self, ids: &[Id], saved: &Project) -> Result<()> {
        let Some(path) = &self.path else { return Ok(()) };
        let changed: Vec<_> = self.on_disk.changed().iter().map(|f| file::place(f)).collect();
        for &id in ids {
            let Some(was) = doc(saved, id) else { continue };
            let lone = || path.extension().is_some_and(|e| e != file::PROJECT_EXT).then(|| file::place(path));
            let found = file::doc_file(&self.project, path, id).map(|f| f.path).or_else(lone);
            let why = match &found {
                None => format!("the file of {} cannot be found", was.name()),
                Some(f) if !f.is_file() => format!("the file of {}, {}, is gone", was.name(), f.display()),
                Some(f) if changed.contains(f) => format!("{} was changed by another program or git since {} was opened", f.display(), was.name()),
                Some(_) => continue,
            };
            return Err(Error::Refused(format!("nothing was discarded: {why}. Save to keep what is open here, or open the project again to get what is on disk")));
        }
        Ok(())
    }

    /// What discarding the changes of `chosen` takes along. Refused when they cannot be put back.
    pub fn discard_plan(&self, chosen: &[Id]) -> Result<DiscardPlan> {
        let saved = self.saved_project()?;
        let states: Vec<&Project> = self.undo.iter().map(|u| &u.1).chain([&self.project]).chain(self.redo.iter().rev().map(|r| &r.1)).collect();
        let now = self.undo.len();
        let changed = |id: Id| doc(&self.project, id) != doc(&saved, id);
        let every: BTreeSet<Id> = ids(&self.project).chain(ids(&saved)).filter(|&id| changed(id)).collect();
        let (mut all, mut project, mut at) = (chosen.to_vec(), false, 0);
        while let Some(&id) = all.get(at) {
            at += 1;
            let is_saved = |k: &usize| doc(states[*k], id) == doc(&saved, id);
            let mut with = BTreeSet::new();
            // Back to where it was as saved, or on to there after an undo past the save.
            match (0..=now).rev().find(is_saved).map(|k| (k, now)).or_else(|| (now..states.len()).find(is_saved).map(|k| (now, k))) {
                Some((from, to)) => {
                    for (a, b) in states[from..=to].windows(2).map(|w| (w[0], w[1])) {
                        let boards = ordered(a, b);
                        if doc(a, id) != doc(b, id) {
                            with.extend(every.iter().filter(|&&y| doc(a, y) != doc(b, y)));
                            project |= rest_differs(a, b);
                        }
                        // Update PCB and Update Schematics tie the board to what the sheets had.
                        if boards.contains(&id) {
                            with.extend(every.iter().filter(|&&y| matches!(doc(&self.project, y), Some(Doc::Sheet(_)))));
                        } else if matches!(doc(&self.project, id), Some(Doc::Sheet(_))) {
                            with.extend(boards.iter().filter(|&b| every.contains(b)));
                        }
                    }
                }
                // It came with an import or a copy: a board without its sheet has parts from nowhere.
                None if self.path.is_none() => {
                    let works = |y: &&Id| matches!(doc(&self.project, **y), Some(b @ Doc::Board(_)) if b.has_work());
                    if matches!(doc(&self.project, id), Some(Doc::Sheet(_))) {
                        with.extend(every.iter().filter(works));
                    }
                }
                // Longer ago than the history goes: nothing says what belongs together.
                None => {
                    with.clone_from(&every);
                    project = true;
                }
            }
            all.extend(with.into_iter().filter(|y| !all.contains(y)).collect::<Vec<_>>());
        }
        if let Some(gone) = all.iter().find(|&&id| doc(&self.project, id).is_none()).and_then(|&id| doc(&saved, id)) {
            return Err(Error::Refused(format!("nothing was discarded: {} was taken out of the project in the same step as these changes. Undo that first (edit.undo), or save", gone.name())));
        }
        self.files_as_saved(&all, &saved)?;
        Ok(DiscardPlan {
            removes: all.iter().copied().filter(|&id| doc(&saved, id).is_none() && doc(&self.project, id).is_some_and(|d| d.has_work())).collect(),
            with: all.split_off(chosen.len()),
            project: project && rest_differs(&self.project, &saved),
        })
    }

    /// Put these documents back as they were saved. One that never was leaves the project.
    pub fn discard_documents(&mut self, chosen: &[Id]) -> Result<()> {
        let saved = self.saved_project()?;
        let p = &mut self.project;
        p.sheets.retain_mut(|s| !chosen.contains(&s.id) || saved.sheets.iter().find(|x| x.id == s.id).map(|x| s.clone_from(x)).is_some());
        p.boards.retain_mut(|b| !chosen.contains(&b.id) || saved.boards.iter().find(|x| x.id == b.id).map(|x| b.clone_from(x)).is_some());
        // The boards' change orders go back too: those made since leave, and one undone since is
        // not undone. Undo brings back both.
        let theirs = saved.change_orders.iter().filter(|o| chosen.contains(&o.board));
        let mut orders: Vec<_> = p.change_orders.iter().filter(|o| !chosen.contains(&o.board)).chain(theirs).cloned().collect();
        orders.sort_by_key(|o| o.id);
        if *p.change_orders != orders {
            p.change_orders = orders.into();
        }
        self.project_generation = self.project_generation.wrapping_add(1);
        self.selection.clear();
        Ok(())
    }

    /// After a discard: nothing is unsaved when the project is what its files hold again.
    pub fn settle_dirty(&mut self) {
        let Some(saved) = self.document_baseline.as_ref().map(|b| &b.project).filter(|_| self.path.is_some()) else { return };
        let mut now = self.project.clone();
        // What a save does not take from here, or leaves out when no document has it.
        (now.stamp, now.templates, now.left, now.next_id) = (saved.stamp.clone(), saved.templates.clone(), saved.left.clone(), saved.next_id);
        (now.models, now.images) = (saved.models.clone(), saved.images.clone());
        self.dirty = now != *saved || !self.edited_parts().is_empty();
    }
}
