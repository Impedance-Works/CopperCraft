//! A variant as the project stores it: by part, not by name, so renaming or annotating changes
//! nothing. [`crate::Variant`] is the same by designator, for one board or for the sheets.

use crate::{Id, Param, Variant};
use serde::{Deserialize, Serialize};

/// Which part a variant entry is about. `was` is its name when the entry was made, only for
/// messages.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PartRef {
    /// A name on its own, as variants were first written: resolved when the project is opened.
    Legacy(String),
    /// A schematic part, by [`crate::pcb::Component::part`]'s key; a key with no sheet symbols
    /// (`17`) is that drawn part in every channel.
    Part {
        part: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        was: String,
    },
    /// A part that is only on a board.
    BoardPart {
        board_part: Id,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        was: String,
    },
    /// A name no part was found for: it applies to nothing.
    Name { name: String },
}

impl PartRef {
    /// The same part, whatever it was called when each was written.
    pub fn same_part(&self, other: &PartRef) -> bool {
        match (self, other) {
            (PartRef::Part { part: a, .. }, PartRef::Part { part: b, .. }) => a == b,
            (PartRef::BoardPart { board_part: a, .. }, PartRef::BoardPart { board_part: b, .. }) => a == b,
            _ => self == other,
        }
    }

    /// The name it had when the entry was made.
    pub fn was(&self) -> &str {
        match self {
            PartRef::Legacy(n) | PartRef::Name { name: n } => n,
            PartRef::Part { was, .. } | PartRef::BoardPart { was, .. } => was,
        }
    }
}

/// Whether an entry for `entry` is about the schematic part with key `key`. A sheet symbol's step
/// also covers its repeats (`12` covers `12:3`).
pub fn covers(entry: &str, key: &str) -> bool {
    let (path, item) = entry.rsplit_once('/').map_or((None, entry), |(p, i)| (Some(p), i));
    let (of, id) = key.rsplit_once('/').map_or((None, key), |(p, i)| (Some(p), i));
    item == id
        && match (path, of) {
            // A bare item id is every channel.
            (None, _) => true,
            (Some(a), Some(b)) => a.split('/').count() == b.split('/').count() && a.split('/').zip(b.split('/')).all(|(a, b)| a == b || b.strip_prefix(a).is_some_and(|r| r.starts_with(':'))),
            (Some(_), None) => false,
        }
}

/// Whether a part's key goes through one of these item ids: its own or a sheet symbol's.
pub fn key_names(key: &str, ids: impl Fn(u64) -> bool) -> bool {
    key.split('/').any(|step| step.split(':').next().and_then(|id| id.parse().ok()).is_some_and(&ids))
}

/// The key with each item id in it replaced: the part's own and the sheet symbols', whose channel
/// numbers stay.
pub fn map_key(key: &str, mut id: impl FnMut(u64) -> Id) -> String {
    let step = |step: &str| {
        let (of, channel) = step.split_at(step.find(':').unwrap_or(step.len()));
        of.parse().map_or_else(|_| step.to_string(), |of| format!("{}{channel}", id(of).0))
    };
    key.split('/').map(step).collect::<Vec<_>>().join("/")
}

/// A design variant: which parts are not fitted, which are not in the bill of materials or the
/// position files or not on the board, and parameter overrides.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct StoredVariant {
    pub name: String,
    #[serde(default)]
    pub not_fitted: Vec<PartRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_in_bom: Vec<PartRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_in_pos_files: Vec<PartRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_on_board: Vec<PartRef>,
    #[serde(default)]
    pub overrides: Vec<(PartRef, Param)>,
    /// The variant the editors show and the BOM and pick and place build when none is named.
    /// At most one variant is active; none means the base design (everything fitted).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub active: bool,
}

impl StoredVariant {
    /// Entries whose key goes through one of these item ids become the name they were made with,
    /// which opening the project resolves again: after a merge two parts can have had one id.
    pub fn by_name(&mut self, ids: impl Fn(u64) -> bool) {
        for r in self.not_fitted.iter_mut().chain(self.not_in_bom.iter_mut()).chain(self.not_in_pos_files.iter_mut()).chain(self.not_on_board.iter_mut()).chain(self.overrides.iter_mut().map(|(r, _)| r)) {
            if let PartRef::Part { part, was } = r && !was.is_empty() && key_names(part, &ids) {
                *r = PartRef::Legacy(std::mem::take(was));
            }
        }
    }

    /// The variant by the names its entries were made with, for listing what was written. What is
    /// fitted is `coppercraft_connect::variants::view`.
    pub fn as_written(&self) -> Variant {
        let names = |r: &PartRef| r.was().to_string();
        Variant { name: self.name.clone(), not_fitted: self.not_fitted.iter().map(names).collect(), not_in_bom: self.not_in_bom.iter().map(names).collect(), not_in_pos_files: self.not_in_pos_files.iter().map(names).collect(), not_on_board: self.not_on_board.iter().map(names).collect(), overrides: self.overrides.iter().map(|(r, q)| (r.was().to_string(), q.clone())).collect(), active: self.active }
    }
}

/// A variant written by name, to be resolved (`coppercraft_connect::variants::load`).
impl From<Variant> for StoredVariant {
    fn from(v: Variant) -> Self {
        StoredVariant { name: v.name, not_fitted: v.not_fitted.into_iter().map(PartRef::Legacy).collect(), not_in_bom: v.not_in_bom.into_iter().map(PartRef::Legacy).collect(), not_in_pos_files: v.not_in_pos_files.into_iter().map(PartRef::Legacy).collect(), not_on_board: v.not_on_board.into_iter().map(PartRef::Legacy).collect(), overrides: v.overrides.into_iter().map(|(n, q)| (PartRef::Legacy(n), q)).collect(), active: v.active }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_covers_its_repeats_and_a_bare_id_every_channel() {
        for (entry, key, yes) in [("17", "17", true), ("17", "12:2/17", true), ("12/17", "12:2/17", true), ("12:2/17", "12:2/17", true), ("12:2/17", "12/17", false), ("12/17", "13/17", false), ("12/17", "17", false), ("12/17", "12/18", false), ("1/17", "12/17", false), ("12/3/17", "12:1/3:2/17", true)] {
            assert_eq!(covers(entry, key), yes, "{entry} {key}");
        }
    }

    #[test]
    fn a_name_written_before_reads_as_a_name_and_entries_keep_their_shape() {
        let text = r#"{"name":"Lite","not_fitted":[{"part":"17"},{"part":"12/17","was":"R1"},{"board_part":4},{"name":"R7"},"R9"],"overrides":[[{"part":"23","was":"R2"},{"name":"Value","value":"4k7"}]]}"#;
        let v: StoredVariant = serde_json::from_str(text).unwrap();
        assert!(matches!(&v.not_fitted[..], [PartRef::Part { .. }, PartRef::Part { .. }, PartRef::BoardPart { .. }, PartRef::Name { .. }, PartRef::Legacy(_)]));
        assert_eq!(serde_json::to_string(&v).unwrap(), text);
    }
}
