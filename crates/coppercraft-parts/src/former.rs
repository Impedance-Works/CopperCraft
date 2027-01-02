//! Built-in parts as older versions had them. Some had another footprint name before they got their
//! manufacturer's own pads: a sheet or a board made then still says it, and the part is still the
//! one it means. Some named another document their pads were compared with.

use crate::Part;

/// A built-in part's id, and the name its footprint had.
const FORMER: [(&str, &str); 5] = [("AO3400A", "SOT-23-3"), ("AO3401A", "SOT-23-3"), ("AP2112K-3.3TRG1", "SOT-23-5"), ("MCP1700T-3302E/TT", "SOT-23-3"), ("USBLC6-2SC6", "SOT-23-6")];

impl Part {
    /// Does a sheet or a board that says footprint `name` mean this part's: by its name today, or
    /// by the one it had before? An edited copy answers to its own name only.
    pub fn has_footprint(&self, name: &str) -> bool {
        self.footprint.name.eq_ignore_ascii_case(name)
            || FORMER.iter().any(|(id, old)| *id == self.id && old.eq_ignore_ascii_case(name)) && crate::starter().iter().any(|p| p.id == self.id && p.footprint.name == self.footprint.name)
    }
    /// Is `other` this part but for the note of what its pads were compared with? That note is the
    /// program's own and says nothing new about the part.
    pub fn same_but_note(&self, other: &Part) -> bool {
        self.id == other.id && self.footprint == other.footprint && *self == Part { checked_against: self.checked_against.clone(), footprint_source: self.footprint_source.clone(), ..other.clone() }
    }
}

/// Is `p` a part the program holds, as this version or an older one with the same drawings wrote it?
pub fn is_builtin(p: &Part) -> bool {
    crate::starter().iter().any(|q| q.same_but_note(p))
}
