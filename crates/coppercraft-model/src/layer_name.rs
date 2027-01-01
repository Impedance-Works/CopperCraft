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

/// A DRC message as waivers compare it: today's layer names, and a net named once. Results used to
/// say "Pad R1-2, net GND on GND"; they say "Pad R1-2 on net GND" now, and a waiver saved with the
/// old words still holds.
pub fn same_words(message: &str) -> String {
    let mut text = shown_in(message).replace(" on net ", " on ");
    let mut from = 0;
    while let Some(i) = text[from..].find(", net ").map(|i| i + from) {
        let name = i + ", net ".len();
        let end = text[name..].find([' ', ',', ';']).map_or(text.len(), |e| e + name);
        let mut net = text[name..end].trim_end_matches([':', '.']);
        // A bracket the name did not open closes what is around it: "(Via 4, net GND)".
        while net.ends_with(')') && net.matches(')').count() > net.matches('(').count() {
            net = net[..net.len() - 1].trim_end_matches([':', '.']);
        }
        let net = net.to_string();
        let end = name + net.len();
        let rest = format!("{}{}", &text[..i], &text[end..]);
        let ends = |at: usize| rest[at..].chars().next().is_none_or(|c| [' ', ',', ';', ':', ')', '.'].contains(&c));
        let said = |lead: &str| {
            let word = format!("{lead}{net}");
            rest.match_indices(&word).any(|(at, _)| ends(at + word.len()))
        };
        if !net.is_empty() && (said("net ") || said(" on ") || said("(")) {
            text = rest;
            from = i;
        } else {
            from = end;
        }
    }
    text
}

/// The query functions whose one argument names a layer (from `query.rs`).
const LAYER_FUNCS: [&str; 2] = ["OnLayer", "Layer"];

/// The closing quote of the quoted string at `at`, with a doubled quote taken as one.
fn quote_end(b: &[char], at: usize) -> Option<usize> {
    let q = b[at];
    let mut i = at + 1;
    while i < b.len() {
        if b[i] == q {
            if b.get(i + 1) == Some(&q) {
                i += 2;
            } else {
                return Some(i);
            }
        } else {
            i += 1;
        }
    }
    None
}

/// After a function name at `at`: the quote positions of its argument when it is a quoted string.
fn layer_arg(b: &[char], at: usize) -> Option<(usize, usize)> {
    let mut i = at;
    while b.get(i).is_some_and(|c| c.is_whitespace()) {
        i += 1;
    }
    if b.get(i) != Some(&'(') {
        return None;
    }
    i += 1;
    while b.get(i).is_some_and(|c| c.is_whitespace()) {
        i += 1;
    }
    if !matches!(b.get(i).copied(), Some('\'' | '"')) {
        return None;
    }
    Some((i, quote_end(b, i)?))
}

/// Rename the whole quoted argument of every layer function when it is one of the silkscreen names
/// `rename` knows, ignoring case; other strings and the rest of the query stay as they are.
fn scope_names(text: &str, rename: impl Fn(&str) -> Option<&'static str>) -> String {
    let b: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == '\'' || c == '"' {
            let Some(end) = quote_end(&b, i) else {
                out.extend(b[i..].iter());
                break;
            };
            out.extend(b[i..=end].iter());
            i = end + 1;
        } else if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < b.len() && (b[i].is_alphanumeric() || b[i] == '_') {
                i += 1;
            }
            let word: String = b[start..i].iter().collect();
            if LAYER_FUNCS.iter().any(|f| f.eq_ignore_ascii_case(&word)) && let Some((q, end)) = layer_arg(&b, i) {
                let arg: String = b[q + 1..end].iter().collect();
                if let Some(to) = rename(&arg) {
                    out.extend(b[start..=q].iter());
                    out.push_str(to);
                    out.push(b[end]);
                    i = end + 1;
                    continue;
                }
            }
            out.push_str(&word);
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

/// A rule scope typed with the shown silkscreen names, as it is stored.
pub fn stored_in(text: &str) -> String {
    scope_names(text, |name| SILK.iter().find(|(_, _, shown)| shown.eq_ignore_ascii_case(name)).map(|(stored, ..)| *stored))
}

/// A rule scope stored with the old silkscreen names, as it is shown.
pub fn shown_in_scope(text: &str) -> String {
    scope_names(text, |name| SILK.iter().find(|(stored, ..)| stored.eq_ignore_ascii_case(name)).map(|(.., shown)| *shown))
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
    fn a_waiver_saved_with_the_old_words_still_matches_and_another_net_does_not() {
        let same = |a: &str, b: &str| same_words(a) == same_words(b);
        let (old, new) = ("Relief (PolygonConnect): Pad R1-2 on GND joins pour \"GND\" directly", "Relief (PolygonConnect): Pad R1-2 on net GND joins pour \"GND\" directly");
        assert!(same(old, new) && !same(old, &new.replace("net GND", "net VCC")));
        let (old, new) = ("Width (Width): Track 7 (Top Overlay), net GND on GND is 0.1 mm wide", "Width (Width): Track 7 (Top Silkscreen) on net GND is 0.1 mm wide");
        assert!(same(old, new) && !same(old, &new.replace("0.1", "0.2")));
        // A net said nowhere else stays part of the message: another net is another violation.
        let gap = "Clearance: Via 4, net GND and Track 9, net VCC are 0.1 mm apart";
        assert_eq!(same_words(gap), gap);
        assert!(!same(gap, "Clearance: Via 4, net GND and Track 9, net VIN are 0.1 mm apart"));
    }

    #[test]
    fn a_waiver_for_a_net_with_a_dot_or_parentheses_still_matches() {
        let same = |a: &str, b: &str| same_words(a) == same_words(b);
        let (old, new) = (
            "UnConnectedPin (UnConnectedPin): Track (0mm,0mm)-(5mm,0mm) on Top Layer, net 3.3V is on 3.3V but no track, via or pour reaches it",
            "UnConnectedPin (UnConnectedPin): Track (0mm,0mm)-(5mm,0mm) on Top Layer is on net 3.3V but no track, via or pour reaches it",
        );
        assert!(same(old, new), "{:?} vs {:?}", same_words(old), same_words(new));
        let (old, new) = (
            "UnConnectedPin (UnConnectedPin): Track (0mm,0mm)-(5mm,0mm) on Top Layer, net Net-(R1-Pad1) is on Net-(R1-Pad1) but no track, via or pour reaches it",
            "UnConnectedPin (UnConnectedPin): Track (0mm,0mm)-(5mm,0mm) on Top Layer is on net Net-(R1-Pad1) but no track, via or pour reaches it",
        );
        assert!(same(old, new), "{:?} vs {:?}", same_words(old), same_words(new));
        assert!(!same(old, &new.replace("Net-(R1-Pad1)", "Net-(R1-Pad2)")));
        assert_eq!(same_words("short (Pad R1-2, net GND) on GND"), "short (Pad R1-2) on GND");
    }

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

    #[test]
    fn a_scope_changes_silkscreen_names_only_in_a_layer_function() {
        // Shown to stored, in any case and with either quote.
        for (typed, stored) in [
            ("OnLayer('Top Silkscreen')", "OnLayer('Top Overlay')"),
            ("onlayer(\"top silkscreen\")", "onlayer(\"Top Overlay\")"),
            ("Layer('Bottom Silkscreen')", "Layer('Bottom Overlay')"),
            ("OnLayer('Top Silkscreen parts')", "OnLayer('Top Silkscreen parts')"),
            ("InComponentClass('Top Silkscreen')", "InComponentClass('Top Silkscreen')"),
            ("InComponentClass('Top Silkscreen parts')", "InComponentClass('Top Silkscreen parts')"),
            ("OnLayer('Top Silkscreen') Or OnLayer('Bottom Silkscreen')", "OnLayer('Top Overlay') Or OnLayer('Bottom Overlay')"),
            ("InNet('A') And IsText", "InNet('A') And IsText"),
            ("All", "All"),
        ] {
            assert_eq!(stored_in(typed), stored, "{typed}");
        }
        // Stored to shown, under the same rules.
        for (stored, typed) in [
            ("OnLayer('Top Overlay')", "OnLayer('Top Silkscreen')"),
            ("onlayer(\"bottom overlay\")", "onlayer(\"Bottom Silkscreen\")"),
            ("InComponentClass('Top Overlay')", "InComponentClass('Top Overlay')"),
            ("OnLayer('Top Overlay') And OnLayer('Bottom Overlay')", "OnLayer('Top Silkscreen') And OnLayer('Bottom Silkscreen')"),
            ("InNet('A') Or IsVia", "InNet('A') Or IsVia"),
        ] {
            assert_eq!(shown_in_scope(stored), typed, "{stored}");
        }
    }
}
