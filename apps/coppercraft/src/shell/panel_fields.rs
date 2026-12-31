//! The not-yet-built fields of every panel and dialog, from `ui/panel_fields.txt` (Altium's
//! sections and fields in Altium's order). A panel calls [`draw`] with its kind after its own
//! fields; each unbuilt field shows greyed with a Soon pill, or not at all in a release. Flip a `-` to `+` in the file when the
//! field lands.

use super::soon;
use super::{DocKind, Shell};
use coppercraft_engine::Sel;
use coppercraft_model::{pcb, sch};
use std::sync::OnceLock;

/// Every kind the data file may name.
#[cfg(test)]
pub const KINDS: &[&str] = &[
    "sch.document", "sch.component", "sch.wire", "sch.net_label", "sch.port", "sch.power_port", "sch.sheet_symbol", "sch.sheet_entry", "sch.text",
    "pcb.board", "pcb.component", "pcb.track", "pcb.arc", "pcb.via", "pcb.pad", "pcb.polygon", "pcb.region", "pcb.text",
    "part.symbol", "part.footprint", "part.pin", "part.pad", "part.graphic",
    "panel.projects", "panel.messages", "panel.navigator", "panel.components", "panel.pcb", "panel.pcb_filter", "panel.sch_filter", "panel.layer_stack_manager", "panel.storage_manager", "panel.differences",
    "prefs.general", "prefs.autosave", "prefs.keys", "prefs.pcb",
    "prefs.schematic.general", "prefs.schematic.graphical_editing", "prefs.schematic.compiler", "prefs.schematic.autofocus",
    "prefs.schematic.library_autozoom", "prefs.schematic.grids", "prefs.schematic.break_wire", "prefs.schematic.defaults",
];

/// One kind: sections of (field, built).
pub struct Kind {
    pub name: String,
    pub sections: Vec<(String, Vec<(String, bool)>)>,
}

pub fn parse(src: &str) -> Result<Vec<Kind>, String> {
    let mut out: Vec<Kind> = vec![];
    for (n, line) in src.lines().enumerate() {
        let line = line.trim();
        let at = || format!("panel_fields.txt line {}", n + 1);
        if line.is_empty() {
            continue;
        }
        if let Some(name) = line.strip_prefix('[') {
            let name = name.strip_suffix(']').ok_or_else(|| format!("{}: missing ]", at()))?;
            out.push(Kind { name: name.into(), sections: vec![] });
        } else if let Some(title) = line.strip_prefix("# ") {
            // "# " followed by text is a section only inside a kind; before the first kind it is a comment.
            if let Some(k) = out.last_mut() {
                k.sections.push((title.into(), vec![]));
            }
        } else if line.starts_with('#') {
        } else if let Some((mark, label)) = line.split_once(' ').filter(|(m, _)| *m == "+" || *m == "-") {
            let k = out.last_mut().ok_or_else(|| format!("{}: field before any [kind]", at()))?;
            if k.sections.is_empty() {
                k.sections.push((String::new(), vec![]));
            }
            k.sections.last_mut().unwrap().1.push((label.trim().into(), mark == "+"));
        } else {
            return Err(format!("{}: expected [kind], # Section, + Field or - Field, got `{line}`", at()));
        }
    }
    Ok(out)
}

/// Every kind; in a release without the unbuilt fields and the sections that had no other.
fn kinds() -> &'static [Kind] {
    static ALL: OnceLock<Vec<Kind>> = OnceLock::new();
    static BUILT: OnceLock<Vec<Kind>> = OnceLock::new();
    let all = || parse(include_str!("../../ui/panel_fields.txt")).unwrap_or_default();
    if soon::shown() {
        return ALL.get_or_init(all);
    }
    BUILT.get_or_init(|| {
        let mut kinds = all();
        for k in &mut kinds {
            k.sections.iter_mut().for_each(|s| s.1.retain(|f| f.1));
            k.sections.retain(|s| !s.1.is_empty());
        }
        kinds
    })
}

/// One kind's sections and fields, for a panel that draws them itself in order.
pub fn kind(name: &str) -> Option<&'static Kind> {
    kinds().iter().find(|k| k.name == name)
}

/// Draw the soon fields of `kind` (a name in [`KINDS`]).
pub fn draw(ui: &mut egui::Ui, kind: &str) {
    let Some(k) = kinds().iter().find(|k| k.name == kind) else { return };
    for (title, fields) in &k.sections {
        if fields.iter().all(|f| f.1) {
            continue;
        }
        ui.add_space(2.0);
        if !title.is_empty() {
            soon::section(ui, title);
        }
        for (label, _) in fields.iter().filter(|f| !f.1) {
            soon::field_row(ui, label);
        }
    }
}

/// The unbuilt entries of one section of a panel, for a context menu: `(label)` each.
pub fn soon_entries(kind: &str, section: &str) -> Vec<&'static str> {
    let Some(k) = kinds().iter().find(|k| k.name == kind) else { return vec![] };
    k.sections.iter().filter(|s| s.0 == section).flat_map(|s| &s.1).filter(|f| !f.1).map(|f| f.0.as_str()).collect()
}

impl Shell {
    /// The Properties kind for what is selected: one object, else the document or board.
    pub(super) fn properties_kind(&self) -> Option<&'static str> {
        // An Export Set tab has no sheet or board options: Properties shows its selected output.
        if self.oj_is(self.active) {
            return None;
        }
        if self.has_picked_text() {
            return None;
        }
        if self.selected_sheet_entry().is_some() {
            return Some("sch.sheet_entry");
        }
        let p = &self.session.project;
        match self.session.selection.as_slice() {
            [] => Some(if self.kind() == DocKind::Schematic { "sch.document" } else { "pcb.board" }),
            [Sel::Sheet { sheet, id }] => p.sheets.get(*sheet)?.items.iter().find(|i| i.id.0 == *id).and_then(|i| match &i.kind {
                sch::Kind::Component(_) => Some("sch.component"),
                sch::Kind::Wire { .. } => Some("sch.wire"),
                sch::Kind::NetLabel(_) => Some("sch.net_label"),
                sch::Kind::Port(_) => Some("sch.port"),
                sch::Kind::PowerPort(_) => Some("sch.power_port"),
                sch::Kind::SheetSymbol(_) => Some("sch.sheet_symbol"),
                sch::Kind::Text(_) | sch::Kind::TextFrame(_) => Some("sch.text"),
                _ => None,
            }),
            [Sel::Board { board, id }] => {
                let b = p.boards.get(*board)?;
                if b.components.iter().any(|c| c.id.0 == *id) {
                    return Some("pcb.component");
                }
                b.items.iter().find(|i| i.id.0 == *id).and_then(|i| match &i.kind {
                    pcb::Kind::Track { .. } => Some("pcb.track"),
                    pcb::Kind::Arc { .. } => Some("pcb.arc"),
                    pcb::Kind::Via(_) => Some("pcb.via"),
                    pcb::Kind::Pad(_) => Some("pcb.pad"),
                    pcb::Kind::Pour(_) => Some("pcb.polygon"),
                    pcb::Kind::Region { .. } | pcb::Kind::Fill { .. } => Some("pcb.region"),
                    pcb::Kind::Text(_) => Some("pcb.text"),
                    pcb::Kind::Dimension(_) => None,
                })
            }
            _ => None,
        }
    }

    /// Soon fields under a docked panel, by its command id.
    pub(super) fn soon_fields(&self, ui: &mut egui::Ui, panel: &str) {
        let kind = match panel {
            "view.panel.properties" if self.tool == super::tools::Tool::Select && self.st.tool.is_none() => self.properties_kind(),
            "view.panel.messages" => Some("panel.messages"),
            "view.panel.navigator" => Some("panel.navigator"),
            "view.panel.components" => Some("panel.components"),
            "view.panel.pcb" => Some("panel.pcb"),
            "view.panel.pcb_filter" => Some("panel.pcb_filter"),
            "view.panel.sch_filter" => Some("panel.sch_filter"),
            "view.panel.storage_manager" => Some("panel.storage_manager"),
            "view.panel.differences" => Some("panel.differences"),
            _ => None,
        };
        match kind {
            Some(k) if k.starts_with("panel.") => {
                let parts = self::kind(k).into_iter().flat_map(|k| &k.sections);
                let parts: Vec<(&str, Vec<&str>)> = parts.map(|(title, f)| (title.as_str(), f.iter().filter(|f| !f.1).map(|f| f.0.as_str()).collect())).filter(|p: &(_, Vec<_>)| !p.1.is_empty()).collect();
                super::panel_parts::coming_soon(ui, k, &parts);
            }
            // Properties draws these itself, under Coming soon (`props::coming_soon`).
            Some(k) if k.starts_with("pcb.") || k.starts_with("sch.") => {}
            Some(k) => draw(ui, k),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_data_file_parses_and_names_known_kinds() {
        let all = parse(include_str!("../../ui/panel_fields.txt")).expect("parses");
        for k in &all {
            assert!(KINDS.contains(&k.name.as_str()), "unknown kind {}", k.name);
            assert!(k.sections.iter().any(|s| !s.1.is_empty()), "{} has no fields", k.name);
        }
        for k in KINDS {
            assert_eq!(all.iter().filter(|x| x.name == *k).count(), 1, "{k} must appear exactly once");
        }
        assert!(all.iter().flat_map(|k| &k.sections).flat_map(|s| &s.1).any(|f| !f.1), "some soon field");
    }

    #[test]
    fn bad_lines_are_refused() {
        assert!(parse("[a]\n* x\n").is_err());
        assert!(parse("- x\n").is_err());
    }
}
