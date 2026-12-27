//! Tables on a KiCad sheet: a text frame for each cell that is not covered by another.

use super::schematic::{Sx, text_frame};
use crate::import::{child_text, p2};
use crate::sexpr::Node;
use coppercraft_model::sch::{Kind, Style};

impl Sx<'_> {
    /// The table `n`: each cell that another does not cover becomes a text frame.
    pub(super) fn table(&mut self, n: &Node) {
        let on = |head: &str, name: &str| child_text(n.find(head).unwrap_or(n), name) == Some("yes");
        let lines = [on("border", "external"), on("border", "header"), on("separators", "rows"), on("separators", "cols")];
        if lines.iter().any(|&b| b) && !lines.iter().all(|&b| b) {
            self.notes.note("a table with only some of its lines is drawn with all of them", "");
        }
        let border = lines.iter().any(|&b| b);
        for c in n.find("cells").into_iter().flat_map(|cells| cells.find_all("table_cell")) {
            let span = |i: usize| c.find("span").and_then(|s| s.arg(i)).and_then(|v| v.parse::<u32>().ok()).unwrap_or(1);
            if span(0) == 0 && span(1) == 0 {
                continue;
            }
            let text = self.resolve(c.arg(0).unwrap_or(""), "");
            let (at, size) = (self.point(p2(c, "at")), p2(c, "size"));
            let frame = text_frame(c, at, size, text, border);
            self.push(c, Kind::TextFrame(frame), Style::default());
        }
    }
}
