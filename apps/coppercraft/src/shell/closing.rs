//! Closing tabs with unsaved changes: the question, which names the documents, and Don't Save,
//! which puts them back to how they were saved.

use super::recovery::{After, Choice, ask, automated};
use super::{DocKey, DocKind, Shell};
use coppercraft_engine::{DISCARD, autosave};
use coppercraft_model::Id;
use serde_json::{Value, json};

/// The second question, after Don't Save.
pub(super) struct Sure {
    text: String,
    /// The documents to discard if the answer is yes. None when it cannot be done.
    docs: Option<Vec<Id>>,
}

impl Shell {
    /// Close these tabs once a field being typed in has given up its text: it may change them.
    pub(super) fn close_after_typing(&mut self, docs: Vec<DocKey>) {
        self.end_edit_next_frame();
        self.rec.typed = Some(docs);
    }

    /// Once a frame, after everything else is drawn.
    pub(super) fn close_typed(&mut self, ctx: &egui::Context) {
        if self.rec.typed.is_none() {
            return;
        }
        if self.edit_ending() {
            return ctx.request_repaint();
        }
        if let Some(docs) = self.rec.typed.take() {
            self.dt_close_now(docs);
        }
    }

    /// The sheet or board whose changes go when tab `i` closes with `keys`. A layer stack is part
    /// of its board, which its own tab still shows if that stays open.
    fn closing_design(&self, i: usize, keys: &[DocKey]) -> Option<Id> {
        match self.docs[i].key {
            DocKey::Design(_, id) => Some(Id(id)),
            DocKey::Stack(board) => {
                let own = DocKey::Design(DocKind::Pcb, board);
                (keys.contains(&own) || !self.docs.iter().any(|d| d.key == own)).then_some(Id(board))
            }
            _ => None,
        }
    }

    /// The tabs among `keys` that have changes nothing else open shows, by their place.
    pub(super) fn closing_changed(&mut self, keys: &[DocKey]) -> Vec<usize> {
        self.update_document_changes();
        (0..self.docs.len()).filter(|&i| {
            let doc = &self.docs[i];
            keys.contains(&doc.key) && self.dt_is_dirty(doc) && (doc.sheet().is_none() && doc.board().is_none() && !self.st_is(i) || self.closing_design(i, keys).is_some())
        }).collect()
    }

    fn closing_ids(&mut self, keys: &[DocKey]) -> Vec<Id> {
        let mut ids: Vec<Id> = self.closing_changed(keys).into_iter().filter_map(|i| self.closing_design(i, keys)).collect();
        ids.sort();
        ids.dedup();
        ids
    }

    /// Ask about the changes in the tabs `keys`, which are to close.
    pub(super) fn ask_closing(&mut self, ctx: &egui::Context, keys: &[DocKey]) -> Option<Choice> {
        if let Some(sure) = &self.rec.sure {
            let buttons: &[_] = if sure.docs.is_some() { &[("Keep Open", Choice::Cancel), ("Discard", Choice::DontSave)] } else { &[("Keep Open", Choice::Cancel)] };
            return ask(ctx, "Discard changes?", &sure.text, buttons);
        }
        let text = self.closing_text(keys);
        ask(ctx, "Save changes?", &text, &[("Save", Choice::Save), ("Don't Save", Choice::DontSave), ("Cancel", Choice::Cancel)])
    }

    pub(super) fn closing_text(&mut self, keys: &[DocKey]) -> String {
        let ids = self.closing_ids(keys);
        let mut names: Vec<String> = self.closing_changed(keys).into_iter().map(|i| self.docs[i].name.clone()).collect();
        names.dedup();
        let mut text = format!("{} {} changes that are not saved. Save them before closing?", names.join(", "), if names.len() == 1 { "has" } else { "have" });
        if !ids.is_empty() {
            let p = &self.session.project;
            let all = p.sheets.iter().map(|s| s.id).zip(&self.document_changes.sheets).chain(p.boards.iter().map(|b| b.id).zip(&self.document_changes.boards));
            let others: Vec<Id> = all.filter(|(id, changed)| **changed && !ids.contains(id)).map(|x| x.0).collect();
            text += "\n\nSave writes the whole project";
            if !others.is_empty() {
                text += &format!(", so the changes in {} too", self.session.doc_names(&others));
            }
            text += ". Don't Save puts back what was last saved; Undo brings the changes back.";
        }
        if let Some(problem) = &self.rec.problem {
            text = format!("Not saved: {problem}\n\n{text}");
        }
        text
    }

    /// Don't Save: discard the changes in the tabs `keys` and close them, or say what else that
    /// means first.
    pub(super) fn dont_save_tabs(&mut self, keys: Vec<DocKey>) {
        if self.job_refuses("Discard") {
            return self.not_saved();
        }
        let agreed = self.rec.sure.take().and_then(|s| s.docs);
        let mut ids = agreed.clone().unwrap_or_else(|| self.closing_ids(&keys));
        let plan = match self.session.discard_plan(&ids) {
            Ok(plan) => plan,
            Err(e) => {
                self.rec.sure = Some(Sure { text: e.to_string(), docs: None });
                return;
            }
        };
        if agreed.is_none() {
            let mut text = vec![];
            if !plan.with.is_empty() {
                text.push(format!("{} changed together with {}, as Update PCB, annotation or a rename does. Discarding only some of them leaves the design out of step, so Discard puts all of them back.", self.session.doc_names(&ids), self.session.doc_names(&plan.with)));
            }
            if !plan.removes.is_empty() {
                text.push(format!("Never saved: {}. Discard takes it out of the project, with everything on it.", self.session.doc_names(&plan.removes)));
            }
            if plan.project {
                text.push("The project's parameters, variants or harness types changed in the same steps. Those stay as they are now.".into());
            }
            ids.extend(plan.with);
            if !text.is_empty() {
                text.push("Undo brings the changes back.".into());
                self.rec.sure = Some(Sure { text: text.join("\n\n"), docs: Some(ids) });
                return;
            }
        }
        // A part with a tab that stays open keeps the side which that one shows.
        let (mut symbols, mut footprints) = (vec![], vec![]);
        for i in self.closing_changed(&keys) {
            if let DocKey::Part(kind, key) = &self.docs[i].key
                && let Some(id) = self.part_id_of(*key)
                && self.docs.iter().any(|d| matches!(&d.key, DocKey::Part(_, other) if other == key) && !keys.contains(&d.key))
                && self.session.saved_part(id).is_some()
            {
                if *kind == DocKind::Schematic { symbols.push(id.to_string()) } else { footprints.push(id.to_string()) }
            }
        }
        if !(ids.is_empty() && symbols.is_empty() && footprints.is_empty()) {
            let documents: Vec<Value> = ids.iter().map(|id| json!(id.0)).collect();
            if self.engine(DISCARD, json!({"documents": documents, "remove_unsaved": true, "symbols": symbols, "footprints": footprints})).is_none() {
                self.rec.sure = Some(Sure { text: self.messages.last().cloned().unwrap_or_default(), docs: None });
                return;
            }
        }
        self.rec.closing = None;
        self.dt_finish_close(keys);
        self.session.settle_dirty();
        // The last autosave has what was discarded, and may have other work that is still unsaved.
        if !automated() {
            if self.session.dirty || !self.session.edited_parts().is_empty() {
                if let Err(e) = autosave::write(&self.session) {
                    self.messages.push(e);
                }
            } else {
                autosave::clear(&self.session);
            }
        }
    }

    /// The tabs that wait for an answer, if it is tabs that do.
    pub(super) fn closing_tabs(&self) -> Option<Vec<DocKey>> {
        match &self.rec.closing {
            Some(After::Tabs(keys)) => Some(keys.clone()),
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "closing_tests.rs"]
mod tests;
