//! Footprint names that built-in parts had before they got their manufacturer's own pads. A sheet
//! or a board made then still says the former name, and the part is still the one it means.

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
}
