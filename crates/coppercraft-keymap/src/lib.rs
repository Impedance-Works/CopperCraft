//! Altium-compatible keyboard shortcut engine. Toolkit-free: strokes are plain data.

use serde::Deserialize;
use std::{fmt, str::FromStr};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("invalid keymap TOML: {0}")]
    Toml(String),
    #[error("invalid stroke {0:?}")]
    Stroke(String),
    #[error("unknown context {0:?}")]
    Context(String),
}

/// Where a binding is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Context {
    #[default]
    Any,
    Schematic,
    Pcb,
}

/// Whether a binding needs a tool running: `Active` bindings apply only while an object is being
/// dragged or placed (X mirrors, Space rotates), `Idle` ones only when nothing is, `Always` ones
/// at any time. Two bindings clash only if they can be live together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum When {
    #[default]
    Always,
    Idle,
    Active,
}

impl When {
    pub fn name(self) -> &'static str {
        match self {
            When::Always => "always",
            When::Idle => "idle",
            When::Active => "active",
        }
    }

    /// Whether a binding of this kind is live while a tool is `active`.
    pub fn live(self, active: bool) -> bool {
        match self {
            When::Always => true,
            When::Idle => !active,
            When::Active => active,
        }
    }

    pub fn overlaps(self, other: When) -> bool {
        self == other || self == When::Always || other == When::Always
    }
}

/// A key name normalised to uppercase with whitespace removed ("Page Up" -> "PAGEUP").
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key(String);

impl Key {
    /// Punctuation keys have one spelling, the symbol: egui calls the key "Comma" and a keymap may
    /// write either, and both must be the same key.
    pub fn new(name: &str) -> Key {
        let name = name.split_whitespace().collect::<String>().to_uppercase();
        // The plus key stays spelled PLUS: a "+" key would end its stroke text with the separator and
        // break chords such as "Ctrl+Plus,W" when they are saved and read back.
        let symbol = match name.as_str() {
            "+" => return Key("PLUS".into()),
            "COMMA" => ",",
            "PERIOD" => ".",
            "MINUS" => "-",
            "EQUALS" => "=",
            "SEMICOLON" => ";",
            "COLON" => ":",
            "SLASH" => "/",
            "BACKSLASH" => "\\",
            "OPENBRACKET" => "[",
            "CLOSEBRACKET" => "]",
            "BACKTICK" => "`",
            "QUOTE" => "'",
            "PIPE" => "|",
            "QUESTIONMARK" => "?",
            "EXCLAMATIONMARK" => "!",
            _ => return Key(name),
        };
        Key(symbol.into())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Stroke {
    pub key: Key,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Stroke {
    pub fn new(key: &str) -> Stroke {
        Stroke { key: Key::new(key), ctrl: false, shift: false, alt: false }
    }
}

impl FromStr for Stroke {
    type Err = Error;
    fn from_str(s: &str) -> Result<Stroke, Error> {
        let bad = || Error::Stroke(s.to_string());
        let s = s.trim();
        // A trailing "+" is the plus key itself ("Ctrl++").
        let (mods, key) = match s.strip_suffix('+') {
            Some("") => ("", "+"),
            Some(m) => (m.strip_suffix('+').ok_or_else(bad)?, "+"),
            None => s.rsplit_once('+').unwrap_or(("", s)),
        };
        let mut out = Stroke::new(key);
        if out.key.0.is_empty() {
            return Err(bad());
        }
        for m in mods.split('+').filter(|m| !m.is_empty()) {
            match m.trim().to_lowercase().as_str() {
                "ctrl" | "control" => out.ctrl = true,
                "shift" => out.shift = true,
                "alt" => out.alt = true,
                _ => return Err(bad()),
            }
        }
        Ok(out)
    }
}

impl fmt::Display for Stroke {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [(self.ctrl, "Ctrl+"), (self.shift, "Shift+"), (self.alt, "Alt+")] {
            if on {
                f.write_str(name)?;
            }
        }
        f.write_str(&self.key.0)
    }
}

/// Parse "P,W" or "Ctrl+,": a comma separates strokes except when it is the key itself
/// (right after a "+", or a whole stroke on its own).
pub fn parse_chord(text: &str) -> Result<Vec<Stroke>, Error> {
    let chars: Vec<char> = text.chars().collect();
    let (mut parts, mut cur) = (Vec::new(), String::new());
    for (i, &c) in chars.iter().enumerate() {
        let key_comma = c == ',' && (cur.ends_with('+') || (cur.is_empty() && chars.get(i + 1).is_none_or(|n| *n == ',')));
        if c == ',' && !key_comma {
            parts.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    parts.push(cur);
    parts.iter().map(|p| p.parse()).collect()
}

/// A chord as text, strokes joined by commas ("P,W", "Ctrl+Shift+L").
pub fn chord_text(keys: &[Stroke]) -> String {
    keys.iter().map(|s| s.to_string()).collect::<Vec<_>>().join(",")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub keys: Vec<Stroke>,
    pub command: String,
    pub context: Context,
    pub when: When,
}

#[derive(Debug, Clone, Default)]
pub struct Keymap {
    pub bindings: Vec<Binding>,
}

#[derive(Deserialize)]
struct RawFile {
    #[serde(default)]
    bind: Vec<RawBind>,
}

#[derive(Deserialize)]
struct RawBind {
    keys: String,
    command: String,
    #[serde(default)]
    context: Context,
    #[serde(default)]
    when: When,
}

impl Context {
    pub fn name(self) -> &'static str {
        match self {
            Context::Any => "any",
            Context::Schematic => "schematic",
            Context::Pcb => "pcb",
        }
    }

    /// Two contexts are live at the same time when they are equal or either one is `Any`.
    pub fn overlaps(self, other: Context) -> bool {
        self == other || self == Context::Any || other == Context::Any
    }
}

impl Keymap {
    /// The keymap as TOML text that `from_toml` reads back to an equal keymap.
    pub fn to_toml(&self) -> String {
        let mut out = String::new();
        for b in &self.bindings {
            // Stroke text never needs escaping except the quote and backslash keys.
            let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
            out.push_str(&format!("[[bind]]\nkeys = \"{}\"\ncommand = \"{}\"\n", esc(&chord_text(&b.keys)), esc(&b.command)));
            if b.context != Context::Any {
                out.push_str(&format!("context = \"{}\"\n", b.context.name()));
            }
            if b.when != When::Always {
                out.push_str(&format!("when = \"{}\"\n", b.when.name()));
            }
            out.push('\n');
        }
        out
    }

    /// Bindings that would clash with `keys` in `ctx`: the same chord, or one chord a prefix of the
    /// other (the shorter one would fire before the longer could be typed). `skip` is an index to ignore.
    pub fn conflicts(&self, keys: &[Stroke], ctx: Context, when: When, skip: Option<usize>) -> Vec<usize> {
        let mut out = Vec::new();
        for (i, b) in self.bindings.iter().enumerate() {
            if Some(i) != skip && b.context.overlaps(ctx) && b.when.overlaps(when) && (b.keys.starts_with(keys) || keys.starts_with(&b.keys)) {
                out.push(i);
            }
        }
        out
    }

    pub fn from_toml(src: &str) -> Result<Keymap, Error> {
        let raw: RawFile = toml::from_str(src).map_err(|e| Error::Toml(e.to_string()))?;
        let bindings = raw
            .bind
            .into_iter()
            .map(|b| {
                let keys = parse_chord(&b.keys)?;
                Ok(Binding { keys, command: b.command, context: b.context, when: b.when })
            })
            .collect::<Result<_, Error>>()?;
        Ok(Keymap { bindings })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Command(String),
    /// A prefix matched; the list holds the valid next keys for a hint popup.
    Pending(Vec<String>),
    NoMatch,
}

#[derive(Debug, Clone, Default)]
pub struct ChordState {
    pending: Vec<Stroke>,
}

impl ChordState {
    pub fn is_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Feed a stroke while no tool is active (see `press_in`).
    pub fn press(&mut self, keymap: &Keymap, stroke: Stroke, ctx: Context) -> Outcome {
        self.press_in(keymap, stroke, ctx, false)
    }

    /// Feed a stroke; `active` is true while an object is being dragged or placed.
    pub fn press_in(&mut self, keymap: &Keymap, stroke: Stroke, ctx: Context, active: bool) -> Outcome {
        if self.is_pending() && stroke == Stroke::new("Esc") {
            self.pending.clear();
            return Outcome::NoMatch;
        }
        self.pending.push(stroke);
        let n = self.pending.len();
        let cands = || {
            keymap
                .bindings
                .iter()
                .filter(|b| (b.context == Context::Any || b.context == ctx) && b.when.live(active) && b.keys.starts_with(&self.pending))
        };
        let exact = cands()
            .filter(|b| b.keys.len() == n)
            .max_by_key(|b| b.context == ctx && ctx != Context::Any)
            .map(|b| b.command.clone());
        let out = if let Some(cmd) = exact {
            Outcome::Command(cmd)
        } else {
            let mut next: Vec<String> = Vec::new();
            for b in cands() {
                let k = b.keys[n].to_string();
                if !next.contains(&k) {
                    next.push(k);
                }
            }
            if next.is_empty() {
                Outcome::NoMatch
            } else {
                return Outcome::Pending(next);
            }
        };
        self.pending.clear();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALTIUM: &str = include_str!("../../../apps/coppercraft/keymap/altium.toml");

    fn s(x: &str) -> Stroke {
        x.parse().unwrap()
    }

    #[test]
    fn parse_strokes() {
        let st = s("Ctrl+Q");
        assert!(st.ctrl && !st.shift && st.key.as_str() == "Q");
        let st = s("Shift+Space");
        assert!(st.shift && st.key.as_str() == "SPACE");
        assert_eq!(s("p"), Stroke::new("P"));
        assert_eq!(s("*").key.as_str(), "*");
        assert_eq!(s("Page Up").key.as_str(), "PAGEUP");
        assert!(s("Ctrl++").ctrl);
        assert!("Foo+Q".parse::<Stroke>().is_err());
        assert!("".parse::<Stroke>().is_err());
        assert_eq!(s("Ctrl+Shift+s").to_string(), "Ctrl+Shift+S");
    }

    #[test]
    fn parse_toml() {
        let km = Keymap::from_toml("[[bind]]\nkeys = \"P,W\"\ncommand = \"x\"\ncontext = \"pcb\"\n[[bind]]\nkeys=\"F2\"\ncommand=\"y\"").unwrap();
        assert_eq!(km.bindings[0].keys, vec![s("P"), s("W")]);
        assert_eq!(km.bindings[0].context, Context::Pcb);
        assert_eq!(km.bindings[1].context, Context::Any);
        assert!(Keymap::from_toml("[[bind]]\nkeys=\"Bogus+Q\"\ncommand=\"y\"").is_err());
        assert!(Keymap::from_toml("[[bind]]\nkeys=\"Q\"\ncommand=\"y\"\ncontext=\"nope\"").is_err());
    }

    #[test]
    fn chords() {
        let km = Keymap::from_toml(ALTIUM).unwrap();
        let mut cs = ChordState::default();
        match cs.press(&km, s("P"), Context::Schematic) {
            Outcome::Pending(next) => {
                assert!(["W", "N", "O"].iter().all(|k| next.iter().any(|n| n == k)), "{next:?}");
                assert!(!next.contains(&"G".to_string()), "pcb-only key leaked: {next:?}");
            }
            o => panic!("{o:?}"),
        }
        assert_eq!(cs.press(&km, s("W"), Context::Schematic), Outcome::Command("sch.place.wire".into()));
        assert!(!cs.is_pending());
        cs.press(&km, s("T"), Context::Pcb);
        cs.press(&km, s("D"), Context::Pcb);
        assert_eq!(cs.press(&km, s("R"), Context::Pcb), Outcome::Command("pcb.drc.run".into()));
        assert_eq!(cs.press(&km, s("Ctrl+S"), Context::Pcb), Outcome::Command("app.save".into()));
    }

    #[test]
    fn context_precedence_and_cancel() {
        let km = Keymap::from_toml(
            "[[bind]]\nkeys=\"Q\"\ncommand=\"any\"\n[[bind]]\nkeys=\"Q\"\ncommand=\"pcb\"\ncontext=\"pcb\"\n[[bind]]\nkeys=\"A,B\"\ncommand=\"ab\"",
        )
        .unwrap();
        let mut cs = ChordState::default();
        assert_eq!(cs.press(&km, s("Q"), Context::Pcb), Outcome::Command("pcb".into()));
        assert_eq!(cs.press(&km, s("Q"), Context::Schematic), Outcome::Command("any".into()));
        assert_eq!(cs.press(&km, s("A"), Context::Pcb), Outcome::Pending(vec!["B".into()]));
        assert_eq!(cs.press(&km, s("Esc"), Context::Pcb), Outcome::NoMatch);
        assert!(!cs.is_pending());
        cs.press(&km, s("A"), Context::Pcb);
        assert_eq!(cs.press(&km, s("Z"), Context::Pcb), Outcome::NoMatch);
        assert!(!cs.is_pending());
        assert_eq!(cs.press(&km, s("B"), Context::Pcb), Outcome::NoMatch);
    }

    #[test]
    fn toml_round_trip_keeps_every_binding() {
        for src in [ALTIUM, include_str!("../../../apps/coppercraft/keymap/kicad.toml")] {
            let km = Keymap::from_toml(src).unwrap();
            let again = Keymap::from_toml(&km.to_toml()).unwrap();
            assert_eq!(km.bindings, again.bindings);
        }
        let odd = Keymap::from_toml("[[bind]]\nkeys = \"Ctrl+,\"\ncommand = \"a\"\n[[bind]]\nkeys = \"\\\\\"\ncommand = \"b\"\n[[bind]]\nkeys = \"Ctrl++\"\ncommand = \"c\"\ncontext = \"pcb\"").unwrap();
        assert_eq!(Keymap::from_toml(&odd.to_toml()).unwrap().bindings, odd.bindings);
        // The plus and comma keys keep both strokes of a chord through save and load, however they are spelled.
        for spelled in ["Ctrl+Plus,W", "Ctrl+Comma,W", "Ctrl+,,W", "W,Ctrl+Plus", "Ctrl+Alt+K,Ctrl+,"] {
            let km = Keymap::from_toml(&format!("[[bind]]\nkeys = \"{spelled}\"\ncommand = \"a\"")).unwrap();
            assert_eq!(km.bindings[0].keys.len(), 2, "{spelled}");
            let again = Keymap::from_toml(&km.to_toml()).unwrap();
            assert_eq!(again.bindings, km.bindings, "{spelled}");
        }
        assert_eq!("Ctrl++".parse::<Stroke>().unwrap(), "Ctrl+Plus".parse::<Stroke>().unwrap());
    }

    #[test]
    fn conflicts_see_same_chords_prefixes_and_overlapping_contexts() {
        let km = Keymap::from_toml("[[bind]]\nkeys=\"P,W\"\ncommand=\"a\"\ncontext=\"schematic\"\n[[bind]]\nkeys=\"Q\"\ncommand=\"b\"\n[[bind]]\nkeys=\"Z\"\ncommand=\"c\"\ncontext=\"pcb\"").unwrap();
        assert_eq!(km.conflicts(&[s("P"), s("W")], Context::Schematic, When::Always, None), vec![0]);
        assert_eq!(km.conflicts(&[s("P")], Context::Schematic, When::Always, None), vec![0]);
        assert!(km.conflicts(&[s("P")], Context::Pcb, When::Always, None).is_empty());
        assert_eq!(km.conflicts(&[s("Q")], Context::Pcb, When::Always, None), vec![1]);
        assert!(km.conflicts(&[s("Q")], Context::Pcb, When::Always, Some(1)).is_empty());
        assert!(km.conflicts(&[s("Z")], Context::Schematic, When::Always, None).is_empty());
    }

    #[test]
    fn altium_file_is_consistent() {
        let km = Keymap::from_toml(ALTIUM).unwrap();
        let b = &km.bindings;
        for (i, x) in b.iter().enumerate() {
            for y in &b[i + 1..] {
                if x.context != y.context || !x.when.overlaps(y.when) {
                    continue;
                }
                assert!(x.keys != y.keys, "duplicate {:?} in {:?}", x.keys, x.context);
                assert!(!y.keys.starts_with(&x.keys) && !x.keys.starts_with(&y.keys), "prefix clash {:?} / {:?}", x.keys, y.keys);
            }
        }
    }

    #[test]
    fn active_bindings_only_apply_while_a_tool_runs() {
        let km = Keymap::from_toml(
            "[[bind]]\nkeys=\"X\"\ncommand=\"mirror\"\nwhen=\"active\"\n[[bind]]\nkeys=\"X,A\"\ncommand=\"deselect\"\nwhen=\"idle\"\n[[bind]]\nkeys=\"Q\"\ncommand=\"q\"\n",
        )
        .unwrap();
        let mut cs = ChordState::default();
        assert_eq!(cs.press_in(&km, s("X"), Context::Pcb, true), Outcome::Command("mirror".into()));
        assert_eq!(cs.press_in(&km, s("X"), Context::Pcb, false), Outcome::Pending(vec!["A".into()]));
        assert_eq!(cs.press_in(&km, s("A"), Context::Pcb, false), Outcome::Command("deselect".into()));
        assert_eq!(cs.press_in(&km, s("Q"), Context::Pcb, true), Outcome::Command("q".into()));
        // The same keys only clash where both can be live.
        let x = [s("X")];
        assert_eq!(km.conflicts(&x, Context::Pcb, When::Active, None), vec![0]);
        assert_eq!(km.conflicts(&x, Context::Pcb, When::Idle, None), vec![1]);
        assert_eq!(km.conflicts(&[s("X"), s("A")], Context::Pcb, When::Idle, None), vec![1]);
        assert_eq!(km.conflicts(&x, Context::Pcb, When::Always, None), vec![0, 1]);
        let back = Keymap::from_toml(&km.to_toml()).unwrap();
        assert_eq!(back.bindings, km.bindings);
    }
}
