//! What a person reads for a layer. The only place that gives the silkscreen layers their shown
//! names: design files, layer ids and other tools' files say "Top Overlay" (`TopOverlay`, as Altium
//! does), and so may a command, a rule or a script.

use crate::pcb::{Layer, StackKind, StackLayer};

/// Each silkscreen layer: as it is stored, as its id is spelt, and as it is shown.
const SILK: [(&str, &str, &str); 2] = [("Top Overlay", "TopOverlay", "Top Silkscreen"), ("Bottom Overlay", "BottomOverlay", "Bottom Silkscreen")];

/// The shown name for the stored name of a layer; any other name is shown as it is.
pub fn shown(name: &str) -> &str {
    SILK.iter().find(|(stored, id, _)| name == *stored || name == *id).map_or(name, |(.., shown)| shown)
}

/// A saved message that names layers, in today's words.
pub fn shown_in(text: &str) -> String {
    SILK.iter().fold(text.to_string(), |t, (stored, _, shown)| t.replace(stored, shown))
}

impl Layer {
    /// The name of the layer on a board with `copper` copper layers.
    pub fn title(self, copper: usize) -> String {
        match self {
            Layer::Copper(0) => "Top Layer".into(),
            Layer::Copper(n) if n as usize + 1 >= copper => "Bottom Layer".into(),
            Layer::Copper(n) => format!("Mid-Layer {n}"),
            Layer::Plane(n) => format!("Internal Plane {}", n + 1),
            Layer::Mechanical(n) => format!("Mechanical {n}"),
            Layer::TopOverlay | Layer::BottomOverlay => self.word(),
            Layer::TopPaste => "Top Paste".into(),
            Layer::BottomPaste => "Bottom Paste".into(),
            Layer::TopSolder => "Top Solder".into(),
            Layer::BottomSolder => "Bottom Solder".into(),
            Layer::KeepOut => "Keep-Out Layer".into(),
            Layer::DrillGuide => "Drill Guide".into(),
            Layer::DrillDrawing => "Drill Drawing".into(),
            Layer::MultiLayer => "Multi-Layer".into(),
        }
    }

    /// The layer in a message that knows no board: its id, or the shown name of a silkscreen layer.
    pub fn word(self) -> String {
        shown(&format!("{self:?}")).to_string()
    }
}

impl StackLayer {
    /// The name to show for this row of the stack: a name the user gave it stays as it is.
    pub fn shown(&self) -> &str {
        if self.kind == StackKind::Overlay { shown(&self.name) } else { &self.name }
    }

    /// Whether `name` is this row's, by its stored or its shown name.
    pub fn is_named(&self, name: &str) -> bool {
        [self.name.as_str(), self.shown()].iter().any(|n| n.eq_ignore_ascii_case(name.trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_silkscreen_layers_are_shown_under_another_name() {
        assert_eq!([Layer::TopOverlay, Layer::BottomOverlay].map(|l| l.title(2)), ["Top Silkscreen", "Bottom Silkscreen"]);
        assert_eq!([Layer::TopOverlay, Layer::TopPaste, Layer::Mechanical(3)].map(Layer::word), ["Top Silkscreen", "TopPaste", "Mechanical(3)"]);
        assert_eq!(["Top Overlay", "Overlay", "Top Paste", "My Top Overlay"].map(shown), ["Top Silkscreen", "Overlay", "Top Paste", "My Top Overlay"]);
        // The id and the file keep the old word.
        assert_eq!(serde_json::to_string(&Layer::TopOverlay).unwrap(), "\"top_overlay\"");

        let row = |name: &str, kind| StackLayer { layer: None, name: name.into(), kind, thickness: 0, material: String::new(), dielectric_constant: None, ply: None, altium: None };
        let top = row("Top Overlay", StackKind::Overlay);
        assert!(top.shown() == "Top Silkscreen" && top.is_named("top silkscreen") && top.is_named("Top Overlay"));
        // Names a user gave: a silkscreen row of another name, and a copper layer called Top Overlay.
        assert_eq!(row("White ink", StackKind::Overlay).shown(), "White ink");
        assert_eq!(row("Top Overlay", StackKind::Signal).shown(), "Top Overlay");
    }
}
