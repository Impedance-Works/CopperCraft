//! In-memory save baselines used by the editor's per-document markers.

use crate::Session;
use coppercraft_model::Project;
use coppercraft_parts::Part;

#[derive(Clone, Default)]
pub struct Baseline {
    // A copy shares its documents: taking one copies little, and an unchanged document compares by pointer.
    pub(crate) project: Project,
    revision: u64,
}

impl Baseline {
    fn capture(&mut self, project: Option<&Project>) {
        self.project = project.cloned().unwrap_or_default();
        self.revision = self.revision.wrapping_add(1);
    }
}

#[derive(Default)]
pub struct DocumentChanges {
    pub sheets: Vec<bool>,
    pub boards: Vec<bool>,
    /// (symbol, footprint) flags in open part order.
    pub parts: Vec<(bool, bool)>,
}

impl Session {
    /// Compare subsequent edits against the documents loaded into this editor.
    pub fn track_document_saves(&mut self) {
        self.document_baseline.get_or_insert_with(Baseline::default);
        self.record_saved_documents();
        self.saved_parts.extend(self.editing.iter().map(|part| (part.id.clone(), part.clone())));
    }

    /// Whether `track_document_saves` was called, as the editor does.
    pub fn tracks_document_saves(&self) -> bool {
        self.document_baseline.is_some()
    }

    pub fn record_saved_documents(&mut self) {
        if let Some(base) = &mut self.document_baseline {
            base.capture(Some(&self.project));
        }
    }

    pub fn restore_document_baseline(&mut self, saved: Option<&Project>) {
        if let Some(base) = &mut self.document_baseline {
            base.capture(saved);
        }
    }

    pub fn record_saved_part(&mut self, part: &Part) {
        self.saved_parts.insert(part.id.clone(), part.clone());
        if let Some(base) = &mut self.document_baseline {
            base.revision = base.revision.wrapping_add(1);
        }
    }

    /// Change the saved copy an open part is compared with, as when another save changed its footprint.
    pub fn update_saved_part(&mut self, id: &str, change: impl FnOnce(&mut Part)) {
        if let Some(mut part) = self.saved_parts.remove(id) {
            change(&mut part);
            self.record_saved_part(&part);
        }
    }

    /// The copy an open part is compared with: what it was when opened or last saved.
    pub fn saved_part(&self, id: &str) -> Option<&Part> {
        self.document_baseline.as_ref()?;
        self.saved_parts.get(id)
    }

    /// The open parts with edits that no library file has yet. A session that does not track
    /// saves (`track_document_saves`) cannot tell, so every open part counts.
    pub fn edited_parts(&self) -> Vec<&Part> {
        if self.document_baseline.is_none() { return self.editing.iter().collect() }
        self.unsaved_parts()
    }

    /// The open parts that differ from what was opened or last saved, in any session.
    pub fn unsaved_parts(&self) -> Vec<&Part> {
        self.editing.iter().filter(|part| self.saved_parts.get(&part.id) != Some(part)).collect()
    }

    /// (symbol, footprint) flags of the edits in each open part, in any session.
    pub fn part_changes(&self) -> Vec<(bool, bool)> {
        self.editing.iter().map(|part| match self.saved_parts.get(&part.id) {
            Some(saved) if saved == part => (false, false),
            Some(saved) => {
                let symbol = saved.symbol != part.symbol || saved.units != part.units;
                let footprint = saved.footprint != part.footprint;
                if symbol || footprint { (symbol, footprint) } else { (true, true) }
            }
            None => (true, true),
        }).collect()
    }

    /// Did `was`, the open parts of before, get an edit no library file has? Opening a part
    /// or a footprint and closing it again are none.
    pub(crate) fn part_edited_since(&self, was: &[Part]) -> bool {
        self.editing != was && if self.tracks_document_saves() { self.edited_parts().into_iter().any(|p| !was.contains(p)) } else { true }
    }

    /// Stable until a model edit, successful save, or replacement changes a marker.
    pub fn document_change_revision(&self) -> (u64, u64) {
        // An import is unsaved from the start, which its command says after the project is in.
        let unfiled = u64::from(self.path.is_none() && self.dirty);
        (self.edits, self.document_baseline.as_ref().map_or(0, |base| base.revision.wrapping_mul(2) + unfiled))
    }

    pub fn document_changes(&self) -> DocumentChanges {
        let Some(base) = &self.document_baseline else { return DocumentChanges::default() };
        let sheets = self.project.sheets.iter().map(|sheet| base.project.sheets.iter().find(|s| s.id == sheet.id) != Some(sheet) || self.never_filed(sheet.id)).collect();
        let boards = self.project.boards.iter().map(|board| base.project.boards.iter().find(|b| b.id == board.id) != Some(board) || self.never_filed(board.id)).collect();
        DocumentChanges { sheets, boards, parts: self.part_changes() }
    }
}
