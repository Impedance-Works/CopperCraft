//! The icons of [`coppercraft_ui::icons`], and those of the document types, whose pictures are the
//! app's own.

pub use coppercraft_ui::icons::*;

use egui::{Color32, Painter, Rect, pos2};
use std::collections::HashMap;

/// Document type icons, in colour, from `assets/doctypes` (made by `scripts/doctype_icons.py`, which
/// also makes the Finder `.icns` of each). Names: project, schematic, pcb, panel, outjob, rules,
/// sheet, library and import (an Altium or KiCad document).
const DOC_PNGS: [(&str, &[u8]); 9] = [
    ("project", include_bytes!("../../assets/doctypes/png/project.png")),
    ("schematic", include_bytes!("../../assets/doctypes/png/schematic.png")),
    ("pcb", include_bytes!("../../assets/doctypes/png/pcb.png")),
    ("panel", include_bytes!("../../assets/doctypes/png/panel.png")),
    ("outjob", include_bytes!("../../assets/doctypes/png/outjob.png")),
    ("rules", include_bytes!("../../assets/doctypes/png/rules.png")),
    ("sheet", include_bytes!("../../assets/doctypes/png/sheet.png")),
    ("library", include_bytes!("../../assets/doctypes/png/library.png")),
    ("import", include_bytes!("../../assets/doctypes/png/import.png")),
];

/// The document icon for a file name or bare extension: `USB.ccpcb` or `ccpcb` gives "pcb".
/// A board that is a panel (it has embedded board arrays) should use "panel" instead.
pub fn doc_type(file: &str) -> &'static str {
    let ext = file.rsplit('.').next().unwrap_or(file).to_ascii_lowercase();
    match ext.as_str() {
        "ccprj" => "project",
        "ccsch" => "schematic",
        "ccpcb" => "pcb",
        "ccpanel" => "panel",
        "ccoutjob" | "outjob" => "outjob",
        "ccrules" => "rules",
        "ccsheet" => "sheet",
        "cclib" => "library",
        _ => "import",
    }
}

/// Paints document icon `name` (see [`doc_type`]) filling `r`; 16 x 16 points is the usual size.
pub fn doc(p: &Painter, r: Rect, name: &str) {
    use std::cell::RefCell;
    thread_local!(static TEX: RefCell<HashMap<&'static str, egui::TextureHandle>> = RefCell::new(HashMap::new()));
    let Some(&(key, png)) = DOC_PNGS.iter().find(|(n, _)| *n == name).or(DOC_PNGS.last()) else { return };
    let id = TEX.with(|t| {
        t.borrow_mut()
            .entry(key)
            .or_insert_with(|| {
                let img = image::load_from_memory(png).map(|i| i.to_rgba8()).unwrap_or_default();
                let size = [img.width() as usize, img.height() as usize];
                p.ctx().load_texture(format!("doc-{key}"), egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()), egui::TextureOptions::LINEAR)
            })
            .id()
    });
    p.image(id, r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::outline::{Node, Ui};

    #[test]
    fn every_active_bar_tool_has_its_own_icon() {
        let ui = Ui::load();
        let mut wrong = vec![];
        let mut seen: HashMap<String, &Node> = HashMap::new();
        for tool in [&ui.sch_bar, &ui.pcb_bar, &ui.plan_bar].into_iter().flatten().flat_map(|g| &g.children).filter(|n| !n.separator) {
            let name = tool.attr("icon").unwrap_or_default();
            let Some(drawing) = drawing(name) else {
                wrong.push(format!("{} has no drawing called {name:?}", tool.label));
                continue;
            };
            // One tool can be in two bars, under a command of each editor.
            let same = |a: &str, b: &str| a.trim_end_matches("...") == b.trim_end_matches("...") || [["String", "Text String"], ["Part...", "Component..."]].iter().any(|s| s.contains(&a) && s.contains(&b));
            match seen.get(&drawing) {
                Some(other) if other.command != tool.command && !same(&other.label, &tool.label) => wrong.push(format!("{} and {} share {name:?}", other.label, tool.label)),
                _ => drop(seen.insert(drawing, tool)),
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
