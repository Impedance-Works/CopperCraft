//! Placed components, their symbols and pins.

use super::*;
use crate::pcb::TextFont;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Component {
    pub designator: String,
    /// Which part of a multi-part component this is, from 1.
    pub part: u32,
    pub part_count: u32,
    pub placement: Placement,
    pub symbol: Symbol,
    /// Name of the symbol or part in its library ("LibReference" in Altium).
    pub lib_ref: String,
    pub description: String,
    pub params: Vec<Param>,
    /// Footprint names this part may use; the first is current.
    pub footprints: Vec<String>,
    /// Ties the schematic part to its board component (Altium's UniqueId).
    pub unique_id: String,
    /// Which parameters draw on the sheet and where (Altium's visible parameters). None is the
    /// automatic layout: designator above, comment below. With a list, exactly those draw.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown: Option<Vec<crate::params::ParamText>>,
    /// Altium's part Type and the lock on its position.
    #[serde(default, skip_serializing_if = "PartAttrs::is_default")]
    pub attrs: PartAttrs,
}

/// What kind of part a component is, as Altium's component Type: it decides how the BOM and the
/// board treat it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartType {
    #[default]
    Standard,
    Mechanical,
    Graphical,
    /// A net tie that is also a line in the BOM (Altium: Net Tie (in BOM)).
    NetTieInBom,
    NetTie,
    StandardNoBom,
    Jumper,
}

impl PartType {
    pub const ALL: [PartType; 7] = [PartType::Standard, PartType::Mechanical, PartType::Graphical, PartType::NetTieInBom, PartType::NetTie, PartType::StandardNoBom, PartType::Jumper];

    /// Is a part of this type listed in the BOM? Altium leaves out Graphical, Net Tie and
    /// Standard (No BOM) parts, and lists Mechanical ones (a heatsink is bought, though it has
    /// no pads).
    pub fn in_bom(self) -> bool {
        !matches!(self, PartType::Graphical | PartType::NetTie | PartType::StandardNoBom)
    }

    /// Does Update PCB put a part of this type on the board? Not Graphical and Mechanical ones,
    /// which Altium too adds to neither side; one already on the board stays there.
    pub fn on_board(self) -> bool {
        !matches!(self, PartType::Graphical | PartType::Mechanical)
    }

    /// Does the part join the nets on its pads on purpose? The board check then lets the copper
    /// inside its footprint touch across those nets.
    pub fn is_net_tie(self) -> bool {
        matches!(self, PartType::NetTie | PartType::NetTieInBom)
    }

    /// The type whose name is `text`, as the Properties panel spells it (case and spacing free).
    pub fn named(text: &str) -> Option<PartType> {
        let plain = |t: &str| t.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase();
        PartType::ALL.into_iter().find(|t| plain(t.label()) == plain(text))
    }

    pub fn label(self) -> &'static str {
        match self {
            PartType::Standard => "Standard",
            PartType::Mechanical => "Mechanical",
            PartType::Graphical => "Graphical",
            PartType::NetTieInBom => "Net Tie (in BOM)",
            PartType::NetTie => "Net Tie",
            PartType::StandardNoBom => "Standard (No BOM)",
            PartType::Jumper => "Jumper",
        }
    }
}

/// The Properties-panel attributes of a placed component that do not draw: its Type, whether
/// its position is locked against moves, and its Design Item ID.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PartAttrs {
    #[serde(default)]
    pub kind: PartType,
    #[serde(default)]
    pub locked: bool,
    /// Altium's Design Item ID: the part's id in its source library. Empty means it is the
    /// library reference.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub design_item_id: String,
    /// The library the placed part came from: "Project", "Built-in", or a linked library's name.
    /// Empty in older projects, which take the project's own copy over a linked one.
    #[serde(default, skip_serializing_if = "str::is_empty")]
    pub library: Box<str>,
    /// What the part is in the other channels of a sheet used more than once, where each use has
    /// its own designator, as in KiCad: by the key of the part there (the sheet symbols above it
    /// and the part, by item id, as `12/40/7`). Without an entry a channel's part is named after the
    /// drawn one.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub channels: std::collections::BTreeMap<String, ChannelPart>,
}

/// A part in one channel of a repeated sheet.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ChannelPart {
    pub designator: String,
    /// Which part of a multi-part component it is there, from 1.
    pub part: u32,
}

impl Component {
    /// The Design Item ID: the one set on the part, else its library reference.
    pub fn design_item_id(&self) -> &str {
        if self.attrs.design_item_id.is_empty() { &self.lib_ref } else { &self.attrs.design_item_id }
    }
}

impl PartAttrs {
    pub fn is_default(&self) -> bool {
        *self == PartAttrs::default()
    }
}

/// A symbol drawn in its own frame: pins and graphics before the component's placement.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Symbol {
    pub pins: Vec<Pin>,
    pub shapes: Vec<Shape>,
    /// How each shape was drawn, by position in `shapes`; shapes past the end (or all of them,
    /// when empty) are drawn in the symbol colours.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub styles: Vec<Style>,
    /// The pins of Altium's other display modes, kept only when the modes do not agree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modes: Option<DisplayModes>,
}

/// The pin numbers of a symbol's display modes: 0 is Normal, 1 is Alternate 1 and so on. The pins
/// of the mode that is shown are the symbol's own.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct DisplayModes {
    pub shown: u32,
    /// Each other mode and its pins, in order. Pairs, not a map: a sheet item cannot be read back
    /// with numbers as keys.
    pub others: Vec<(u32, Vec<String>)>,
}

impl Symbol {
    /// The style of shape `i`.
    pub fn style(&self, i: usize) -> Style {
        self.styles.get(i).copied().unwrap_or_default()
    }

    /// Remove shape `i`, and its style.
    pub fn remove_shape(&mut self, i: usize) -> Shape {
        if i < self.styles.len() {
            self.styles.remove(i);
        }
        self.shapes.remove(i)
    }
}

/// A symbol pin. As in Altium, `at` is where the pin meets the body and the electrical end is
/// `length` further along `angle`: see [`Pin::hot`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pin {
    pub number: String,
    pub name: String,
    /// The electrical end, where wires connect, in the symbol's frame.
    pub at: Point,
    pub length: i64,
    /// Direction from the electrical end towards the body, degrees (0 = the body is to the right).
    pub angle: f64,
    pub electrical: PinType,
    pub hidden: bool,
    /// Altium's per-pin switches for printing the number and the name beside the pin.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_number: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_name: bool,
    /// Which part of a multi-part symbol; 0 means every part.
    pub part: u32,
    /// Altium's custom font sizes for this pin's number and name; 0 is the sheet's system font.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub number_size: i64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub name_size: i64,
    /// The fonts of this pin's number and name; `None` is the sheet's system font.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number_font: Option<TextFont>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_font: Option<TextFont>,
    /// Altium's "Connect To" net of a hidden pin (its HiddenNetName parameter). None is no such
    /// setting, and the pin's own name is used. Altium keeps the text on a shown pin too, where it
    /// does nothing, so it is kept for export whatever `hidden` says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden_net: Option<String>,
    /// KiCad's "unconnected" pin: with KiCad's net rules it stays alone, whatever is drawn to it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_connect: bool,
    /// The name in the library of a KiCad pin that is set to another of its functions, whose name
    /// is then `name`. KiCad names nets by this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_name: Option<String>,
}

impl Pin {
    /// The net a hidden pin joins by name on a sheet: its Connect To net, else its own name. A pin
    /// named only digits (often just its number) makes no net by its name on a sheet made here;
    /// an imported sheet keeps Altium's rule, which `imported` chooses. None for a shown pin and
    /// for a hidden pin with neither, which connects to nothing.
    pub fn power_net_on(&self, imported: bool) -> Option<&str> {
        if !self.hidden || self.no_connect {
            return None;
        }
        if let Some(net) = self.hidden_net.as_deref() {
            return (!net.is_empty()).then_some(net);
        }
        let digits = !self.name.is_empty() && self.name.chars().all(|c| c.is_ascii_digit());
        (!digits || imported).then_some(self.name.as_str()).filter(|n| !n.is_empty())
    }
    /// Whether this hidden pin joins no net on a sheet made here but would join every other of its
    /// name in Altium or KiCad. A new file for either shows it, which keeps it apart.
    pub fn joins_only_elsewhere(&self) -> bool {
        self.power_net_on(false).is_none() && self.power_net_on(true).is_some()
    }
    /// The net a hidden pin joins by name, as Altium's rule has it: its Connect To net, else its own
    /// name. None for a shown pin and for a hidden pin with neither, which connects to nothing.
    pub fn power_net(&self) -> Option<&str> {
        self.power_net_on(true)
    }
    /// How high its name is drawn: its own size, else that of `font`, the sheet's system font.
    pub fn name_height(&self, font: &Font) -> i64 {
        if self.name_size > 0 { self.name_size } else { font.height() }
    }
    /// How high its number is drawn, as [`Self::name_height`].
    pub fn number_height(&self, font: &Font) -> i64 {
        if self.number_size > 0 { self.number_size } else { font.height() }
    }
    /// The font its name is drawn in: its own, else `font`'s (the sheet's system font).
    pub fn name_face<'a>(&'a self, font: &'a Font) -> &'a TextFont {
        self.name_font.as_ref().unwrap_or(&font.face)
    }
    /// The font its number is drawn in, as [`Self::name_face`].
    pub fn number_face<'a>(&'a self, font: &'a Font) -> &'a TextFont {
        self.number_font.as_ref().unwrap_or(&font.face)
    }
    /// The connection point, in the symbol frame.
    pub fn hot(&self) -> Point {
        Point::polar(self.at, self.length, self.angle)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinType {
    Input,
    Io,
    Output,
    OpenCollector,
    #[default]
    Passive,
    HiZ,
    OpenEmitter,
    Power,
    /// The output of a supply (a regulator's VOUT): it sources a power net.
    PowerOutput,
}
