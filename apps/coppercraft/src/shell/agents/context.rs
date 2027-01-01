//! What the agent is told about the window with each request: the editor in front, the document and
//! the selection as data, and the editor's rules when it has changed since the last request. The
//! rules are the guides of the MCP server, so an agent on the command line reads the same ones.

use super::super::{Doc, DocKey, DocKind, Shell};
use coppercraft_engine::Sel;
use serde_json::{Value, json};
use std::path::PathBuf;

/// The kind of window the person is working in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Editor {
    Schematic,
    Board,
    Symbol,
    Footprint,
    Library,
}

impl Editor {
    /// Its guide in [`coppercraft_mcp::SKILLS`], and its name in the panel.
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Editor::Schematic => ("schematic", "Schematic"),
            Editor::Board => ("board", "PCB"),
            Editor::Symbol => ("symbol", "Symbol editor"),
            Editor::Footprint => ("footprint", "Footprint editor"),
            Editor::Library => ("library", "Libraries"),
        }
    }

    fn topic(self) -> &'static str {
        self.names().0
    }

    fn label(self) -> &'static str {
        self.names().1
    }
}

impl Shell {
    /// The document in front; none on the Home page.
    fn agents_doc(&self) -> Option<&Doc> {
        self.docs.get(self.active).filter(|_| !self.home.active)
    }

    /// The editor in front; none on the Home page and for output files.
    pub(super) fn agents_editor(&self) -> Option<Editor> {
        if self.pn.libs_open {
            return Some(Editor::Library);
        }
        let d = self.agents_doc()?;
        match &d.key {
            DocKey::Gerber(_) | DocKey::OutputJob(_) => None,
            DocKey::Erc => Some(Editor::Schematic),
            DocKey::Bom | DocKey::Drc(_) | DocKey::Stack(_) => Some(Editor::Board),
            DocKey::Part(..) => Some(if d.kind == DocKind::Pcb { Editor::Footprint } else { Editor::Symbol }),
            DocKey::Design(..) => Some(if d.kind == DocKind::Pcb { Editor::Board } else { Editor::Schematic }),
        }
    }

    /// The person's request as the agent gets it. A running agent hears of another editor here, with
    /// the next request; rules it already has are not sent again.
    pub(super) fn agents_prompt(&mut self, text: &str, files: &[PathBuf]) -> String {
        let (context, editor) = (self.agents_context(files), self.agents_editor());
        let Some(chat) = &mut self.agents.chat else { return format!("{context}\n\n{text}") };
        match editor.filter(|e| chat.told != Some(*e)).and_then(|e| Some((e, coppercraft_mcp::guide(e.topic())?))) {
            Some((e, rules)) => {
                chat.told = Some(e);
                format!("{context}\n\nThe rules for the editor now in front (guide `{}`):\n\n{rules}\nThe user's request:\n\n{text}", e.topic())
            }
            None => format!("{context}\n\n{text}"),
        }
    }

    /// `PCB: Main, 2 selected`: what the agent is told about the window. While it works on a request
    /// sent from another editor, the one it was told of.
    pub(super) fn agents_context_line(&self) -> String {
        let editor = self.agents_editor();
        if self.agents.turn.is_some() && let Some(told) = self.agents.chat.as_ref().and_then(|c| c.told).filter(|t| Some(*t) != editor) {
            return format!("{} until your next message", told.label());
        }
        let doc = match (editor, self.agents_doc()) {
            (Some(Editor::Library), _) => Editor::Library.label().into(),
            (Some(e), Some(d)) => format!("{}: {}", e.label(), d.name),
            (_, Some(d)) => d.name.clone(),
            _ => "No document open".into(),
        };
        match self.session.selection.len() {
            0 => doc,
            n => format!("{doc}, {n} selected"),
        }
    }

    /// What the window shows, as one line of JSON: names in it come from the design.
    pub(super) fn agents_context(&self, files: &[PathBuf]) -> Value {
        let mut c = json!({"window": "CopperCraft"});
        if let Some(e) = self.agents_editor() {
            c["editor"] = json!(e.topic());
        }
        if let Some(d) = self.agents_doc() {
            c["document"] = json!({"name": d.name, "kind": if d.kind == DocKind::Pcb { "board" } else { "schematic" }});
            match &d.key {
                DocKey::Design(..) => c["document"]["index"] = json!(d.sheet().or_else(|| d.board())),
                DocKey::Part(kind, key) => {
                    let id = self.session.editing.iter().find(|p| p.key() == *key).map(|p| p.id.as_str());
                    c["document"] = json!({"part": id, "view": if *kind == DocKind::Pcb { "footprint" } else { "symbol" }});
                }
                _ => {}
            }
        }
        // The first few: the agent can ask for the rest.
        const MOST: usize = 40;
        let sel = &self.session.selection;
        if !sel.is_empty() {
            let of = |board: bool| sel.iter().filter_map(|s| match s {
                Sel::Sheet { id, .. } if !board => Some(*id),
                Sel::Board { id, .. } | Sel::Part { id, .. } if board => Some(*id),
                _ => None,
            }).take(MOST).collect::<Vec<u64>>();
            c["selected"] = json!({"count": sel.len(), "designators": self.selected_designators().into_iter().take(MOST).collect::<Vec<_>>(), "schematic_ids": of(false), "board_ids": of(true)});
        }
        if let Some(m) = self.msg_view.sel.and_then(|no| self.messages.items.iter().find(|m| m.no == no)) {
            c["selected_message"] = json!({"rule": m.rule, "document": m.doc, "text": m.text, "detail": m.detail});
        }
        if !files.is_empty() {
            c["attached_files"] = json!(files);
        }
        c
    }
}
