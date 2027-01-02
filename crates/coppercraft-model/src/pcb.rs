//! Boards. Coordinates are nanometres in board space, Y up.

use crate::flip::Flip;
use crate::layer_name::same_words;
use crate::{Id, Origin, Param};
use coppercraft_geom::{Arc, BoardPlacement, Coord, Point, Polygon};
use coppercraft_rules::query::{names_net, rename_nets};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// A board layer. Copper layers are numbered from the top: `Copper(0)` is the top layer and
/// `Copper(n - 1)` the bottom, so stacks of any depth need no renumbering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layer {
    Copper(u8),
    /// Internal plane layers, kept apart from signal layers as Altium does.
    Plane(u8),
    TopOverlay,
    BottomOverlay,
    TopPaste,
    BottomPaste,
    TopSolder,
    BottomSolder,
    Mechanical(u8),
    KeepOut,
    DrillGuide,
    DrillDrawing,
    /// Every copper layer at once (through-hole pads, vias).
    MultiLayer,
}

impl Layer {
    /// Footprint courtyards (the area a part needs, body or pads plus 0.25 mm) live on Mechanical 15,
    /// as in Altium's IPC footprint wizard. It pairs with Mechanical 16: a part on the bottom
    /// shows its courtyard there, unless the board has pairs of its own ([`Board::layer_pairs`]).
    pub const COURTYARD: Layer = Layer::Mechanical(15);
    /// The courtyard layer of bottom-side parts.
    pub const BOTTOM_COURTYARD: Layer = Layer::Mechanical(16);
    /// A line on Mechanical 14 in a footprint marks where the board edge goes (the front of an
    /// edge connector such as USB-C): such a part may overhang the outline.
    pub const BOARD_EDGE: Layer = Layer::Mechanical(14);
    /// Panel V-score lines (straight score cuts between boards) live on Mechanical 9 (13 is the
    /// assembly layer that KiCad's F.Fab imports to).
    pub const VSCORE: Layer = Layer::Mechanical(9);
    /// Marks that go into the board outline (profile) Gerber beside the outline itself, such as
    /// the V-score lines and "V-CUT" text JLCPCB asks for there; Mechanical 10.
    pub const OUTLINE_MARKS: Layer = Layer::Mechanical(10);

    /// The same layer seen from the other side of the board ([`Board::flip`], or its number of
    /// copper layers where only copper matters). Whatever flips with a part goes through this:
    /// both outer copper layers swap, the inner ones, and the paired mechanical layers.
    pub fn other_side(self, flip: impl Into<Flip>) -> Layer {
        let flip = flip.into();
        let last = flip.copper().max(2) as u8 - 1;
        match self {
            Layer::Copper(n) => Layer::Copper(last - n.min(last)),
            Layer::TopOverlay => Layer::BottomOverlay,
            Layer::BottomOverlay => Layer::TopOverlay,
            Layer::TopPaste => Layer::BottomPaste,
            Layer::BottomPaste => Layer::TopPaste,
            Layer::TopSolder => Layer::BottomSolder,
            Layer::BottomSolder => Layer::TopSolder,
            l => flip.paired(l),
        }
    }

    /// Either courtyard layer. A footprint imported from a file that drew a bottom part's
    /// courtyard unpaired holds it on the other one.
    pub fn is_courtyard(self) -> bool {
        matches!(self, Layer::COURTYARD | Layer::BOTTOM_COURTYARD)
    }

    pub fn is_copper(self) -> bool {
        matches!(self, Layer::Copper(_) | Layer::Plane(_) | Layer::MultiLayer)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StackKind {
    Signal,
    Plane,
    Dielectric,
    SolderMask,
    Overlay,
    Paste,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StackLayer {
    /// The layer, for copper, mask, paste and overlay entries; none for dielectrics.
    pub layer: Option<Layer>,
    pub name: String,
    pub kind: StackKind,
    pub thickness: Coord,
    #[serde(default)]
    pub material: String,
    #[serde(default)]
    pub dielectric_constant: Option<f64>,
    /// Core or prepreg, for a dielectric that says which.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ply: Option<Ply>,
    /// Altium's own number for a copper layer of an imported board (1 top, 2 to 31 the signal
    /// layers inside, 32 bottom, 39 on the planes). Its rules name layers by it, and it need not
    /// follow the order of the stack: see [`crate::copper::rule_layers`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub altium: Option<u8>,
}

/// What a dielectric is made as: a cured core, or prepreg that bonds the layers in the press.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ply {
    Core,
    Prepreg,
}

impl Ply {
    /// From a layer's name or material, when it says (`FR-4 core`, `Prepreg 1`).
    pub fn of(text: &str) -> Option<Ply> {
        let t = text.to_ascii_lowercase();
        if t.contains("prepreg") { Some(Ply::Prepreg) } else if t.contains("core") { Some(Ply::Core) } else { None }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct LayerStack {
    /// Top to bottom.
    pub layers: Vec<StackLayer>,
}

/// The solder mask on each side of a board whose stack lists no mask layers.
pub const DEFAULT_MASK: Coord = 10_000;

impl LayerStack {
    pub fn has_masks(&self) -> bool {
        self.layers.iter().any(|l| l.kind == StackKind::SolderMask)
    }

    /// Finished thickness: every layer, plus [`DEFAULT_MASK`] a side when none is solder mask.
    pub fn thickness(&self) -> Coord {
        self.layers.iter().map(|l| l.thickness).sum::<Coord>() + if self.has_masks() || self.layers.is_empty() { 0 } else { 2 * DEFAULT_MASK }
    }

    /// Take Altium's layer numbers over from `old`, the stack this one replaces: the outer layers
    /// keep theirs, and so does an inner one that is still in its place.
    pub fn keep_altium(&mut self, old: &LayerStack) {
        let copper = |l: &&StackLayer| matches!(l.kind, StackKind::Signal | StackKind::Plane);
        let was: Vec<Option<u8>> = old.layers.iter().filter(copper).map(|l| l.altium).collect();
        let last = self.copper_count().saturating_sub(1);
        for (i, l) in self.layers.iter_mut().filter(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane)).enumerate() {
            l.altium = if i == last { was.last() } else { was.get(i).filter(|_| i + 1 < was.len()) }.copied().flatten();
        }
    }

    pub fn copper_count(&self) -> usize {
        self.layers.iter().filter(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane)).count()
    }
}

/// The published stackup a board's stack was set from, so that it can say so later.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ChosenStackup {
    pub id: String,
    pub name: String,
    /// Empty for a portable stackup, which is no particular fab's.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fab: String,
    /// The page it was read from, and the day.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub read: String,
    /// The dielectrics, counted from the top, whose Dk nobody publishes: an assumed value.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assumed: Vec<usize>,
    /// Edited since: no longer what the page gives.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub changed: bool,
}

impl ChosenStackup {
    /// Whether the dielectric in row `i` of `stack` has an assumed Dk.
    pub fn assumes(&self, stack: &LayerStack, i: usize) -> bool {
        let dielectric = |l: &StackLayer| l.kind == StackKind::Dielectric;
        stack.layers.get(i).is_some_and(dielectric) && self.assumed.contains(&stack.layers[..i].iter().filter(|l| dielectric(l)).count())
    }
}

/// A board edge piece: the outline and cutouts are chains of lines and arcs, kept exact.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "edge", rename_all = "snake_case")]
pub enum Edge {
    Line { a: Point, b: Point },
    Arc { arc: Arc },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NetId(pub u32);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Net {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetClass {
    pub name: String,
    pub nets: Vec<String>,
}

/// A component class (Design > Classes): parts by designator, for rule scopes such as
/// `InComponentClass('Power')` and for the room of the same name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComponentClass {
    pub name: String,
    pub components: Vec<String>,
}

/// A differential pair: two nets routed side by side (Design > Differential Pairs Editor).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiffPair {
    pub name: String,
    pub positive: String,
    pub negative: String,
}

/// A differential pair class: pairs by name, for rule scopes such as
/// `InDifferentialPairClass('USB')`. Read from an Altium board.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PairClass {
    pub name: String,
    pub pairs: Vec<String>,
}

/// A pad class: pads of parts by full name (`U1-3`), for rule scopes such as
/// `InPadClass('Thermal')`. Read from an Altium board.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PadClass {
    pub name: String,
    pub pads: Vec<String>,
}

/// A polygon class: pours by name, for rule scopes such as `InPolygonClass('ToEdge')`. Read from
/// an Altium board.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PolygonClass {
    pub name: String,
    pub polygons: Vec<String>,
}

/// PCB constraints added by the previous schematic update. Existing PCB entries stay
/// PCB-owned even when a schematic directive also requests them.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SchematicConstraints {
    pub pairs: Vec<DiffPair>,
    pub members: Vec<NetClass>,
}

impl SchematicConstraints {
    pub fn is_empty(&self) -> bool {
        self.pairs.is_empty() && self.members.is_empty()
    }
}

/// Design > Board Options: the user origin the editor measures from, and the snap grid and
/// units it uses for this board.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct BoardOptions {
    #[serde(default)]
    pub origin: Point,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid: Option<Coord>,
    /// Display units, `true` for millimetres; none follows the app's preference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mm: Option<bool>,
    /// Tools > Place Hidden Origin: the origin is used but its marker is not drawn.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Board Planning Mode: split lines across the board shape, each dividing the region it
    /// crosses in two ([`crate::planning`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub splits: Vec<SplitLine>,
    /// Board Planning Mode: names given to regions, each found by a point inside it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub regions: Vec<RegionName>,
    /// The font new text and designators take (Preferences > PCB Editor > Defaults in Altium).
    #[serde(default, skip_serializing_if = "TextFont::is_default")]
    pub text_font: TextFont,
    /// Altium's "Stop when N violations found": how many the check lists (0: all). None is
    /// [`DEFAULT_MAX_VIOLATIONS`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_violations: Option<usize>,
    /// Layers not shown when the board is opened (an Altium board brings its own list).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_layers: Vec<Layer>,
    /// Design rule violations accepted with a reason.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waivers: Vec<DrcWaiver>,
}

/// One accepted design rule violation, exactly as DRC reported it: a change in its objects or its
/// measured value no longer matches.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrcWaiver {
    /// The kind of violation, such as `clearance`.
    pub kind: String,
    /// Its objects in words, sorted: `R1.2`, `item 17`.
    #[serde(default)]
    pub items: Vec<String>,
    pub message: String,
    pub reason: String,
}

impl DrcWaiver {
    /// Whether this waiver accepts a violation of `kind`, with its `items` sorted as DRC lists
    /// them, and its `message`.
    pub fn accepts(&self, kind: &str, items: &[String], message: &str) -> bool {
        self.kind == kind && self.items == items && same_words(&self.message) == same_words(message)
    }
}

pub const DEFAULT_MAX_VIOLATIONS: usize = 500;

/// A straight split line from board edge to board edge.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SplitLine {
    pub id: Id,
    pub a: Point,
    pub b: Point,
}

/// A board region's name, kept with a point inside the region so it follows the region when
/// other split lines come and go.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegionName {
    pub at: Point,
    pub name: String,
}

/// A design rule: a lossless Altium rule record (its `KEY=VALUE` pairs in order). Typed values,
/// scope queries and priority resolution live in [`coppercraft_rules`].
pub use coppercraft_rules::{Rule, RuleKind};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PadShape {
    Round,
    Rect,
    Octagon,
    /// Corner radius as a percentage of the smaller side's half.
    RoundRect(u8),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hole {
    pub diameter: Coord,
    /// Slot length when the hole is a slot.
    pub slot: Option<Coord>,
    pub plated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pad {
    pub name: String,
    pub at: Point,
    pub angle: f64,
    pub layer: Layer,
    pub shape: PadShape,
    pub size: Point,
    /// Different shape or size on the bottom side, when the pad has one.
    #[serde(default)]
    pub bottom: Option<(PadShape, Point)>,
    /// Different shape or size on the inner copper layers of a through-hole pad (Altium's
    /// Top-Middle-Bottom stack), when the pad has one; unset is the same as the top.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mid: Option<(PadShape, Point)>,
    /// Manual solder mask and paste expansions; unset follows the board rules.
    #[serde(default, skip_serializing_if = "Expansion::is_empty")]
    pub expansion: Expansion,
    pub hole: Option<Hole>,
    pub net: Option<NetId>,
}

impl Pad {
    /// The same geometry and place, with the name and net left out.
    pub fn same_geometry(&self, other: &Pad) -> bool {
        self.at == other.at
            && self.angle == other.angle
            && self.layer == other.layer
            && self.shape == other.shape
            && self.size == other.size
            && self.bottom == other.bottom
            && self.mid == other.mid
            && self.expansion == other.expansion
            && self.hole == other.hole
    }

    /// Swap the top and bottom sides, as when the board's sides become a bottom part's own. The
    /// inner layers keep their copper.
    pub fn swap_sides(&mut self) {
        self.expansion.tented = self.expansion.tented.swapped();
        let Some(bottom) = &mut self.bottom else { return };
        let mid = self.mid.unwrap_or((self.shape, self.size));
        std::mem::swap(&mut self.shape, &mut bottom.0);
        std::mem::swap(&mut self.size, &mut bottom.1);
        self.mid = (mid != (self.shape, self.size)).then_some(mid);
    }
}

/// The top and bottom of the board, or of a footprint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Sides {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub top: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bottom: bool,
}

impl Sides {
    pub fn is_none(&self) -> bool {
        *self == Sides::default()
    }
    /// As seen from the other side of the board.
    pub fn swapped(self) -> Sides {
        Sides { top: self.bottom, bottom: self.top }
    }
    /// Side `side` of the board (0 top, 1 bottom) for sides held by something on it, `mirror` when
    /// that is on the bottom.
    pub fn on(self, side: usize, mirror: bool) -> bool {
        if (side == 0) != mirror { self.top } else { self.bottom }
    }
}

/// A pad's own mask and paste expansions (negative paste shrinks the stencil opening).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Expansion {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<Coord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paste: Option<Coord>,
    /// Sides where solder mask covers the pad: no opening, whatever the expansion.
    #[serde(default, skip_serializing_if = "Sides::is_none")]
    pub tented: Sides,
}

impl Expansion {
    pub fn is_empty(&self) -> bool {
        *self == Expansion::default()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Via {
    pub at: Point,
    pub diameter: Coord,
    pub hole: Coord,
    pub from: Layer,
    pub to: Layer,
    #[serde(default, skip_serializing_if = "ViaMask::is_tented")]
    pub mask: ViaMask,
}

/// A via's solder mask openings: none (tented) unless it says otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ViaMask {
    /// Sides where the mask leaves the via bare.
    #[serde(default, skip_serializing_if = "Sides::is_none")]
    pub open: Sides,
    /// How far the opening reaches past the via's pad; unset follows the board rules.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expansion: Option<Coord>,
    /// How the fab closes the via up, by IPC-4761; unset leaves it to the mask alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protection: Option<ViaProtection>,
}

/// The ways of closing a via up in IPC-4761, named as Gerber names them: "a" is done from one side,
/// "b" from both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ViaProtection { Ia, Ib, IIa, IIb, IIIa, IIIb, IVa, IVb, V, VIa, VIb, VII }

impl ViaProtection {
    pub const ALL: [ViaProtection; 12] = { use ViaProtection::*; [Ia, Ib, IIa, IIb, IIIa, IIIb, IVa, IVb, V, VIa, VIb, VII] };

    /// As in Gerber and in the file: "Ia", "VII".
    pub fn code(self) -> &'static str {
        match self {
            ViaProtection::Ia => "Ia",
            ViaProtection::Ib => "Ib",
            ViaProtection::IIa => "IIa",
            ViaProtection::IIb => "IIb",
            ViaProtection::IIIa => "IIIa",
            ViaProtection::IIIb => "IIIb",
            ViaProtection::IVa => "IVa",
            ViaProtection::IVb => "IVb",
            ViaProtection::V => "V",
            ViaProtection::VIa => "VIa",
            ViaProtection::VIb => "VIb",
            ViaProtection::VII => "VII",
        }
    }

    /// What it is in words: "Tented, one side", "Filled and capped".
    pub fn words(self) -> &'static str {
        match self {
            ViaProtection::Ia => "Tented, one side",
            ViaProtection::Ib => "Tented, both sides",
            ViaProtection::IIa => "Tented and covered, one side",
            ViaProtection::IIb => "Tented and covered, both sides",
            ViaProtection::IIIa => "Plugged, one side",
            ViaProtection::IIIb => "Plugged, both sides",
            ViaProtection::IVa => "Plugged and covered, one side",
            ViaProtection::IVb => "Plugged and covered, both sides",
            ViaProtection::V => "Filled",
            ViaProtection::VIa => "Filled and covered, one side",
            ViaProtection::VIb => "Filled and covered, both sides",
            ViaProtection::VII => "Filled and capped",
        }
    }

    /// Read forgivingly: "VII", "type vii", "IPC-4761 Type VI-b", "ib".
    pub fn parse(s: &str) -> Option<ViaProtection> {
        let s = s.trim().to_ascii_lowercase().replace("ipc-4761", "").replace("type", "").replace(['-', ' ', '_'], "");
        Self::ALL.into_iter().find(|p| p.code().eq_ignore_ascii_case(&s))
    }

    /// The solder mask openings it needs, nearest to `open`: covered on both sides or on just one.
    /// The types without a cover leave the mask as it is.
    pub fn openings(self, open: Sides) -> Sides {
        use ViaProtection::*;
        match self {
            Ib | IIb | IVb | VIb => Sides::default(),
            Ia | IIa | IVa | VIa if open.top == open.bottom => Sides { top: false, bottom: true },
            _ => open,
        }
    }
}

impl ViaMask {
    /// Covered on both sides, as a new via is.
    pub fn is_tented(&self) -> bool {
        *self == ViaMask::default()
    }
}

impl Via {
    /// The via seen from the other side of the board, `side` giving each layer's opposite: the ends
    /// swap too, so `from` stays above `to`.
    pub fn flipped(&self, side: impl Fn(Layer) -> Layer) -> Via {
        Via { from: side(self.to), to: side(self.from), mask: ViaMask { open: self.mask.open.swapped(), ..self.mask }, ..self.clone() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegionKind {
    Copper,
    Cutout,
    BoardCutout,
    KeepOut,
    /// Copper of the region's net where a track meets a pad or via (Tools > Teardrops); made and
    /// removed by `pcb.teardrops`, checked and plotted like any copper region.
    Teardrop,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Text {
    pub layer: Layer,
    pub at: Point,
    pub text: String,
    pub height: Coord,
    /// Width of each character, for text set wider or narrower than it is high. None is its height.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<Coord>,
    pub stroke: Coord,
    pub angle: f64,
    pub mirror: bool,
    /// Stroke (the default, as Altium) or a TrueType font drawn as filled outlines.
    #[serde(default, skip_serializing_if = "TextFont::is_default")]
    pub font: TextFont,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_box: Option<TextBox>,
    /// `at` is on the first line's baseline, where its ink starts, not the corner of the font
    /// cell. Means something for TrueType text only; set by imports of text placed so.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on_baseline: bool,
}

impl Text {
    /// How wide each of its characters is: its width when given, else its height.
    pub fn wide(&self) -> Coord {
        self.width.unwrap_or(self.height)
    }
}

/// The box of a text that has one in Altium, from its `at` along and up from the text's angle.
/// Altium wraps the text in it, and only there shows several lines, or special strings among other
/// words. The box and the text as typed are kept for an export back; drawing wraps to its width.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextBox {
    pub width: Coord,
    pub height: Coord,
    /// Altium's place of the text in the box: 1 to 3 at the left, 4 to 6 in the middle and 7 to 9 at
    /// the right, each from the top down.
    pub justify: u8,
}

/// The bundled TrueType families, in the order lists show them: the four every version has, then
/// by name. Their files are in `coppercraft_shapes::ttf`.
pub const FONT_FAMILIES: [&str; 39] = [
    "Inter", "JetBrains Mono", "Liberation Sans", "Liberation Serif", // drawn by every version
    "Architects Daughter", "Audiowide", "Barlow", "Barlow Condensed", "Bebas Neue", "Black Ops One",
    "Comic Neue", "Courier Prime", "EB Garamond", "Electrolize", "Exo 2", "Fira Code",
    "Fira Sans", "IBM Plex Mono", "Michroma", "Montserrat", "Open Sans", "Oswald",
    "Pacifico", "Permanent Marker", "Pixelify Sans", "Poppins", "Press Start 2P", "Rajdhani",
    "Roboto", "Roboto Condensed", "Roboto Mono", "Roboto Slab", "Saira", "Saira Stencil One",
    "Share Tech Mono", "Silkscreen", "Space Mono", "Stardos Stencil", "VT323",
];

/// How many of [`FONT_FAMILIES`], from the first, version 0.2.1 draws. It draws the others in Inter.
pub(crate) const FIRST_FAMILIES: usize = 4;

/// How a board text is drawn, as Altium's Text Properties: the single-line Stroke font, whose
/// line width is the text's `stroke`, or a TrueType font, filled as outlines on the canvas, in
/// Gerber, PDF and 3D. Families are the bundled ones ([`FONT_FAMILIES`]); an unknown
/// name draws in the first.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TextFont {
    #[default]
    Stroke,
    /// The Stroke font with Altium's spacing, about one text height a character, so that text
    /// imported from Altium covers what it did there.
    StrokeAltium,
    TrueType {
        family: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        bold: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        italic: bool,
    },
}

impl TextFont {
    pub fn is_stroke(&self) -> bool {
        matches!(self, TextFont::Stroke | TextFont::StrokeAltium)
    }

    /// The default font, which files leave out.
    pub fn is_default(&self) -> bool {
        matches!(self, TextFont::Stroke)
    }

    /// Stroke text set at Altium's spacing rather than each character's own width.
    pub fn altium_spacing(&self) -> bool {
        matches!(self, TextFont::StrokeAltium)
    }

    /// One line for lists and Find Similar: `stroke` (what Stroke is called there), or the family
    /// with " Bold" and " Italic".
    pub fn label(&self, stroke: &str) -> String {
        match self {
            TextFont::Stroke => stroke.to_string(),
            TextFont::StrokeAltium => format!("{stroke} (Altium spacing)"),
            TextFont::TrueType { family, bold, italic } => format!("{family}{}{}", if *bold { " Bold" } else { "" }, if *italic { " Italic" } else { "" }),
        }
    }

    /// Reads [`TextFont::label`] back: "Default", "Stroke" or empty is Stroke, and a family may
    /// end in " Bold", " Italic" or both. The family is not checked here.
    pub fn from_label(text: &str) -> TextFont {
        let mut t = text.trim().to_string();
        if let Some(name) = t.to_ascii_lowercase().strip_suffix(" (altium spacing)")
            && (name == "stroke" || name == "default")
        {
            return TextFont::StrokeAltium;
        }
        let mut strip = |w: &str| match t.to_ascii_lowercase().strip_suffix(w) {
            Some(rest) => {
                t.truncate(rest.len());
                true
            }
            None => false,
        };
        let italic = strip(" italic");
        let bold = strip(" bold");
        if t.is_empty() || t.eq_ignore_ascii_case("default") || t.eq_ignore_ascii_case("stroke") {
            return TextFont::Stroke;
        }
        TextFont::TrueType { family: t, bold, italic }
    }
}

#[cfg(test)]
mod text_font_tests {
    use super::TextFont;

    #[test]
    fn labels_read_back() {
        let f = TextFont::TrueType { family: "Inter".into(), bold: true, italic: true };
        assert_eq!(f.label("Default"), "Inter Bold Italic");
        assert_eq!(TextFont::from_label("Inter Bold Italic"), f);
        assert_eq!(TextFont::from_label(" Default "), TextFont::Stroke);
        assert_eq!(TextFont::from_label(&TextFont::StrokeAltium.label("Stroke")), TextFont::StrokeAltium);
        assert_eq!(TextFont::from_label("liberation sans"), TextFont::TrueType { family: "liberation sans".into(), bold: false, italic: false });
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Body {
    /// The 3D model in [`crate::Project::models`], if the body carries one.
    pub model: Option<Id>,
    pub layer: Layer,
    pub outline: Vec<Point>,
    pub standoff: Coord,
    pub height: Coord,
    #[serde(default)]
    pub params: Vec<Param>,
    /// Where the model sits on the footprint, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<ModelPlacement>,
    /// The STEP file of a model that is not embedded: in a library, each model after the part's
    /// own (a path as the part's), and on a board a `${VAR}` path, which is never embedded.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
}

impl Body {
    /// A body on Mechanical 13 with no height of its own, for a model to stand on.
    pub fn for_model(outline: Vec<Point>, placement: Option<ModelPlacement>) -> Body {
        Body { model: None, layer: Layer::Mechanical(13), outline, standoff: 0, height: 0, params: vec![], placement, file: String::new(), origin: None }
    }

    /// Does it hold a 3D model, embedded or by its file?
    pub fn has_model(&self) -> bool {
        self.model.is_some() || !self.file.is_empty()
    }

    /// Where its model sits: with no placement of its own, on the footprint's origin at the
    /// body's standoff.
    pub fn model_place(&self) -> ModelPlacement {
        self.placement.unwrap_or(ModelPlacement { dz: self.standoff, ..Default::default() })
    }
}

/// A 3D model's place in its footprint's frame: the model is sized by `scale` along its own axes,
/// turned by `rotation` about X, then Y, then Z, turned by `angle` about Z on the board (degrees,
/// counter-clockwise), and its origin put at `offset`, `dz` above the body's layer.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ModelPlacement {
    pub offset: Point,
    pub angle: f64,
    pub rotation: [f64; 3],
    pub dz: Coord,
    #[serde(default = "actual_size", skip_serializing_if = "ModelPlacement::is_actual_size")]
    pub scale: [f64; 3],
}

fn actual_size() -> [f64; 3] {
    [1.0; 3]
}

impl ModelPlacement {
    fn is_actual_size(scale: &[f64; 3]) -> bool {
        *scale == actual_size()
    }

    pub fn scaled(&self) -> bool {
        !Self::is_actual_size(&self.scale)
    }
}

impl Default for ModelPlacement {
    fn default() -> Self {
        ModelPlacement { offset: Point::default(), angle: 0.0, rotation: [0.0; 3], dz: 0, scale: actual_size() }
    }
}

/// A copper pour: its outline and rules, and the fill last computed for it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pour {
    pub name: String,
    pub layer: Layer,
    pub outline: Vec<Point>,
    pub net: Option<NetId>,
    pub order: u32,
    pub remove_islands: bool,
    /// This pour's own settings; anything unset follows the board rules.
    #[serde(default, skip_serializing_if = "PourSettings::is_empty")]
    pub settings: PourSettings,
    #[serde(default)]
    pub fill: crate::Shared<Vec<Polygon>>,
    /// A hash of what `fill` was poured from (outline, rules, nearby copper) and of the fill
    /// itself, set by coppercraft-pour when it pours. 0 for a fill made elsewhere (an import). A pour
    /// whose hash no longer matches is out of date, found without pouring it again.
    #[serde(default, skip_serializing_if = "is_unset")]
    pub poured: u64,
}

fn is_unset(h: &u64) -> bool {
    *h == 0
}

/// How a pour's pads connect: Altium's polygon connect styles.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "style", rename_all = "snake_case")]
pub enum PourConnect {
    Direct,
    /// Thermal spokes; `angle` 0 puts them on the pad's axes, 45 on its diagonals.
    Relief { spokes: u8, angle: f64, width: Coord, air_gap: Coord },
    None,
}

/// Per-pour overrides of the board's pour rules.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct PourSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clearance: Option<Coord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_clearance: Option<Coord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pads: Option<PourConnect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vias: Option<PourConnect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_width: Option<Coord>,
    /// Pieces of copper smaller than this are left out, joined to the net or not (nm²; Altium's
    /// Remove Islands Less Than). Not on an internal plane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_island: Option<i64>,
    /// `remove_islands` holds without a net too, where all copper is dead: such a pour stays empty.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remove_dead: bool,
}

impl PourSettings {
    pub fn is_empty(&self) -> bool {
        *self == PourSettings::default()
    }
}

/// One board primitive. Inside a footprint, coordinates are in the footprint's frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Kind {
    Track { layer: Layer, a: Point, b: Point, width: Coord },
    Arc { layer: Layer, arc: Arc, width: Coord },
    Via(Via),
    Pad(Pad),
    Fill { layer: Layer, a: Point, b: Point, angle: f64 },
    Region { layer: Layer, polygon: Polygon, kind: RegionKind },
    Text(Text),
    Pour(Pour),
    /// A dimension (Place > Dimension): the points it measures and how it writes the value; it
    /// draws itself from them ([`crate::dimension::Dimension::shapes`]).
    Dimension(crate::dimension::Dimension),
}

impl Kind {
    /// Every layer it is drawn on: a via has two.
    pub fn layers(&self) -> [Option<Layer>; 2] {
        match self {
            Kind::Track { layer, .. } | Kind::Arc { layer, .. } | Kind::Fill { layer, .. } | Kind::Region { layer, .. } => [Some(*layer), None],
            Kind::Via(v) => [Some(v.from), Some(v.to)],
            Kind::Pad(p) => [Some(p.layer), None],
            Kind::Text(t) => [Some(t.layer), None],
            Kind::Pour(p) => [Some(p.layer), None],
            Kind::Dimension(d) => [Some(d.layer), None],
        }
    }

    /// The same layers, to change.
    pub fn layers_mut(&mut self) -> Vec<&mut Layer> {
        match self {
            Kind::Track { layer, .. } | Kind::Arc { layer, .. } | Kind::Fill { layer, .. } | Kind::Region { layer, .. } => vec![layer],
            Kind::Via(v) => vec![&mut v.from, &mut v.to],
            Kind::Pad(p) => vec![&mut p.layer],
            Kind::Text(t) => vec![&mut t.layer],
            Kind::Pour(p) => vec![&mut p.layer],
            Kind::Dimension(d) => vec![&mut d.layer],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net: Option<NetId>,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Footprint {
    pub name: String,
    pub description: String,
    pub items: Vec<Item>,
    #[serde(default)]
    pub bodies: Vec<Body>,
}

impl Footprint {
    /// The names of its pads. Unnamed pads are mechanical and are left out.
    pub fn pad_names(&self) -> BTreeSet<&str> {
        self.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some(p.name.as_str()) } else { None }).filter(|n| !n.is_empty()).collect()
    }

    /// The pin each pad is for, by pad name, where `pins` are all the pin numbers of the part. The
    /// same name first; a pin and a pad that are left over and differ only in capitals (a5 and A5)
    /// go together when no other pin or pad left over could be meant.
    pub fn pins_of_pads<'a>(&'a self, pins: impl IntoIterator<Item = &'a str>) -> BTreeMap<&'a str, &'a str> {
        let (pins, pads): (BTreeSet<&str>, _) = (pins.into_iter().collect(), self.pad_names());
        let mut out: BTreeMap<&str, &str> = pads.intersection(&pins).map(|n| (*n, *n)).collect();
        let mut left: BTreeMap<String, (Vec<&str>, Vec<&str>)> = BTreeMap::new();
        for pad in pads.difference(&pins) { left.entry(pad.to_lowercase()).or_default().0.push(pad) }
        for pin in pins.difference(&pads) { left.entry(pin.to_lowercase()).or_default().1.push(pin) }
        out.extend(left.values().filter_map(|(pads, pins)| match (&pads[..], &pins[..]) { ([pad], [pin]) => Some((*pad, *pin)), _ => None }));
        out
    }

    /// Whether every pin has a pad and every named pad a pin.
    pub fn fits(&self, pins: &BTreeSet<&str>) -> bool {
        let pads = self.pad_names();
        pads == *pins || pads.len() == pins.len() && self.pins_of_pads(pins.iter().copied()).len() == pads.len()
    }

    /// The pins of a library part that have no pad. An unnamed pad does for a pin with no number.
    pub fn pins_without_pad<'a>(&'a self, pins: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
        let mut missing = self.unpaired(pins).0;
        if self.items.iter().any(|i| matches!(&i.kind, Kind::Pad(p) if p.name.is_empty())) {
            missing.retain(|n| !n.is_empty());
        }
        missing
    }

    /// Pin numbers with no pad, and named pads with no pin, by [`Footprint::pins_of_pads`].
    pub fn unpaired<'a>(&'a self, pins: impl IntoIterator<Item = &'a str>) -> (Vec<&'a str>, Vec<&'a str>) {
        let pins: BTreeSet<&str> = pins.into_iter().collect();
        let of = self.pins_of_pads(pins.iter().copied());
        let paired: BTreeSet<&str> = of.values().copied().collect();
        (pins.difference(&paired).copied().collect(), self.pad_names().into_iter().filter(|p| !of.contains_key(p)).collect())
    }

    /// The body that carries the part's own model: the one with a model placement (an imported
    /// body keeps it without the model), else the first, else one added with `outline`. A body
    /// that names a file has a further model.
    pub fn carrier(&mut self, outline: impl FnOnce(&Footprint) -> Vec<Point>) -> usize {
        let free = |b: &Body| b.file.is_empty();
        self.bodies.iter().position(|b| free(b) && b.placement.is_some()).or_else(|| self.bodies.iter().position(free)).unwrap_or_else(|| {
            let outline = outline(self);
            self.bodies.push(Body::for_model(outline, None));
            self.bodies.len() - 1
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Component {
    pub id: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
    pub designator: String,
    /// Altium's: mirror means the bottom side, flipped top to bottom before it turns.
    pub placement: BoardPlacement,
    pub footprint: Footprint,
    pub params: Vec<Param>,
    pub unique_id: String,
    pub locked: bool,
    /// Which schematic part this is: the sheet symbols that lead to its sheet and its item id
    /// (`12/40:3/17`, or `17` on a top sheet). Update PCB and import set it; it is empty on a
    /// part that is only on the board. Unlike the designator it never changes under a renumber.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub part: String,
}

/// The board-part parameter that holds its schematic part's Type when it is not Standard
/// (`Net Tie`, `Jumper`, ...). Update PCB writes it.
pub const COMPONENT_KIND: &str = "ComponentKind";

/// The parameter that leaves a part out of pick and place files when it is `No`.
pub const PICK_AND_PLACE: &str = "Pick and Place";

/// The board-part parameter that holds the part's Height in Altium, in mil as its file has it
/// (`0mil` when it gives none). Component Clearance uses it for a part with no 3D body. Not
/// `ComponentHeight`: libraries use that name for a parameter of their own.
pub const COMPONENT_HEIGHT: &str = "AltiumHeight";

impl Component {
    pub fn bottom(&self) -> bool {
        self.placement.mirror
    }

    /// The board layer that `layer` of this part's footprint is on ([`Layer::other_side`]).
    pub fn board_layer(&self, layer: Layer, flip: impl Into<Flip>) -> Layer {
        if self.bottom() { layer.other_side(flip) } else { layer }
    }

    /// A net tie joins the nets on its pads on purpose, so copper inside it may touch across them.
    pub fn is_net_tie(&self) -> bool {
        self.kind().is_some_and(crate::sch::PartType::is_net_tie)
    }

    /// Its schematic part's Type, when that is not Standard.
    pub fn kind(&self) -> Option<crate::sch::PartType> {
        crate::param(&self.params, COMPONENT_KIND).and_then(crate::sch::PartType::named)
    }

    /// Whether this part goes in pick and place files: false when its Pick and Place parameter is `No`.
    pub fn in_pick_and_place(&self) -> bool {
        crate::param(&self.params, PICK_AND_PLACE).is_none_or(|v| !v.trim().eq_ignore_ascii_case("no"))
    }
}

impl Board {
    /// An empty board as pcb.board.add makes it: two layers and the starter rules.
    pub fn new(id: Id, name: &str) -> Board {
        let copper = |i: u8, name: &str| StackLayer { layer: Some(Layer::Copper(i)), name: name.into(), kind: StackKind::Signal, thickness: 35_000, material: "Copper".into(), dielectric_constant: None, ply: None, altium: None };
        let core = StackLayer { layer: None, name: "Core".into(), kind: StackKind::Dielectric, thickness: 1_510_000, material: "FR-4".into(), dielectric_constant: Some(4.5), ply: None, altium: None };
        Board { id, name: name.into(), file: format!("{name}.PcbDoc"), stack: LayerStack { layers: vec![copper(0, "Top Layer"), core, copper(1, "Bottom Layer")] }, rules: crate::rules::RuleSet::starter().rules, ..Default::default() }
    }

    /// Whether the boards agree in everything but their parts and copper, copying neither.
    pub fn same_but_parts(&self, o: &Board) -> bool {
        // Every field is named, so that a new one cannot be left out.
        macro_rules! same {
            ($($f:ident)*) => {{
                let Board { components: _, items: _, $($f: _),* } = self;
                true $(&& self.$f == o.$f)*
            }};
        }
        same!(id name file stack stackup layer_pairs mechanical_names outline cutouts nets classes component_classes pairs pair_classes pad_classes polygon_classes schematic_constraints options rules fab arrays copied unions tunings silk_over_mask stripped keepout_kinds own_settings locked shelved tables impedance imported not_held)
    }

    /// The board with none of its parts and copper, not even for a moment: a copy of a big one takes long.
    pub fn bare(&self) -> Board {
        Board {
            components: vec![], items: vec![], shelved: vec![], id: self.id, name: self.name.clone(), file: self.file.clone(), stack: self.stack.clone(),
            stackup: self.stackup.clone(), layer_pairs: self.layer_pairs.clone(), mechanical_names: self.mechanical_names.clone(), outline: self.outline.clone(), cutouts: self.cutouts.clone(), nets: self.nets.clone(),
            classes: self.classes.clone(), component_classes: self.component_classes.clone(), pairs: self.pairs.clone(), pair_classes: self.pair_classes.clone(),
            pad_classes: self.pad_classes.clone(), polygon_classes: self.polygon_classes.clone(), schematic_constraints: self.schematic_constraints.clone(),
            options: self.options.clone(), rules: self.rules.clone(), fab: self.fab.clone(), arrays: self.arrays.clone(), copied: self.copied.clone(),
            unions: self.unions.clone(), tunings: self.tunings.clone(), silk_over_mask: self.silk_over_mask, stripped: self.stripped.clone(), keepout_kinds: self.keepout_kinds.clone(), own_settings: self.own_settings.clone(), locked: self.locked.clone(), tables: self.tables.clone(),
            impedance: self.impedance.clone(), imported: self.imported, not_held: self.not_held.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Board {
    pub id: Id,
    pub name: String,
    pub file: String,
    pub stack: LayerStack,
    /// Where the stack came from, when it was picked from the published ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stackup: Option<ChosenStackup>,
    /// The mechanical layers a flipped part swaps, as the Altium file of an imported board pairs
    /// them. None is the usual pair, the courtyards ([`Layer::COURTYARD`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layer_pairs: Vec<(u8, u8)>,
    /// Names of mechanical layers that are not their usual `Mechanical n`, by layer number.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub mechanical_names: BTreeMap<u8, String>,
    pub outline: Vec<Edge>,
    #[serde(default)]
    pub cutouts: Vec<Vec<Edge>>,
    pub nets: Vec<Net>,
    #[serde(default)]
    pub classes: Vec<NetClass>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub component_classes: Vec<ComponentClass>,
    /// Pairs defined in the Differential Pairs Editor; nets named like a pair (_P/_N) count too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pairs: Vec<DiffPair>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pair_classes: Vec<PairClass>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pad_classes: Vec<PadClass>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub polygon_classes: Vec<PolygonClass>,
    #[serde(default, skip_serializing_if = "SchematicConstraints::is_empty")]
    pub schematic_constraints: SchematicConstraints,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<BoardOptions>,
    #[serde(default)]
    pub rules: Vec<Rule>,
    pub components: Vec<crate::Shared<Component>>,
    /// Free primitives: routing, vias, pours, board graphics.
    pub items: Vec<crate::Shared<Item>>,
    /// Surface finish and colours for the fab; none means [`FabSpec::default`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fab: Option<FabSpec>,
    /// Embedded board arrays: this board is a panel of copies of other boards ([`crate::panel`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arrays: Vec<EmbeddedBoard>,
    /// On a flattened panel, which nets and parts are copies. Never saved.
    #[serde(skip)]
    pub copied: crate::panel::Copied,
    /// Unions (Tools > Convert > Create Union): objects that are selected and moved together.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unions: Vec<Union>,
    /// Length tuning patterns, each owning some of the tracks and arcs in `items`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tunings: Vec<crate::tuning::Tuning>,
    /// Silkscreen prints over solder mask openings instead of being cut away from them (KiCad's
    /// `subtractmaskfromsilk` off). CopperCraft and Altium boards cut it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub silk_over_mask: bool,
    /// Tools > Remove Unused Pad Shapes: inner layers where vias and through-hole pads have no pad.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stripped: Vec<Stripped>,
    /// Keepouts that keep out only some kinds of object. One not named here keeps out everything.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keepout_kinds: Vec<KeepOutKinds>,
    /// Tracks whose Altium file has settings for them alone. One not named here has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub own_settings: Vec<OwnSettings>,
    /// Board objects that are locked. One not named here is unlocked.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locked: Vec<Locked>,
    /// Polygon pours put aside by Tools > Polygon Pours > Shelve: not drawn, plotted or checked
    /// until restored. They keep their outline, net and settings but no fill.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shelved: Vec<crate::Shared<Item>>,
    /// Fab drawing tables (Place > Drill Table, Layer Stack Table): drawn from the board's holes
    /// or stack whenever it is shown or plotted, so they never go stale.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tables: Vec<FabTable>,
    /// Impedance profiles (Layer Stack Manager > Impedance): targets solved to a width and gap
    /// per layer from the stack, which Width and DiffPairsRouting rules can refer to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub impedance: Vec<crate::impedance::ImpedanceProfile>,
    /// The Altium importer's revision that read this board (0 for one not imported, or imported
    /// before it was recorded). Write-back refuses an old one.
    #[serde(default, skip_serializing_if = "crate::file::is_zero")]
    pub imported: u32,
    /// What the pads and vias of its Altium file have that this model has no place for, in the
    /// importer's words. Files for a fab can be wrong there, so DRC and every such file say so.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_held: Vec<String>,
}

/// The [`Board::imported`] revision from which a via in a bottom-side part has its footprint's
/// layers, like the part's other copper. Before, it had the board's.
pub const VIA_REV: u32 = 7;

/// The [`Board::imported`] revision from which keepouts on copper layers are read as keepouts.
/// Before, they were copper.
pub const KEEPOUT_REV: u32 = 8;

/// The [`Board::imported`] revision from which solder mask openings are read as Altium has them:
/// tented vias and pads. Before, every via was covered and every pad open.
pub const MASK_REV: u32 = 9;

/// The [`Board::imported`] from which through-hole pads have the inner copper the Altium file gives
/// them, and pads their copper where it is there.
pub const PADS_REV: u32 = 13;

/// The [`Board::imported`] revision from which text and the copper of parts drawn on an internal
/// plane are read as the gaps they make in Altium, not as copper.
pub const PLANE_VOID_REV: u32 = 29;

impl Board {
    /// Whether text or the copper a part draws is on an internal plane, as an import before
    /// [`PLANE_VOID_REV`] left them.
    pub fn plane_art_as_copper(&self) -> bool {
        let drawn = |k: &Kind| match k {
            Kind::Track { layer, .. } | Kind::Arc { layer, .. } | Kind::Fill { layer, .. } => matches!(layer, Layer::Plane(_)),
            Kind::Region { layer, kind: RegionKind::Copper | RegionKind::Teardrop, .. } => matches!(layer, Layer::Plane(_)),
            Kind::Text(t) => matches!(t.layer, Layer::Plane(_)),
            _ => false,
        };
        self.items.iter().any(|i| matches!(&i.kind, Kind::Text(_)) && drawn(&i.kind))
            || self.components.iter().any(|c| c.footprint.items.iter().any(|i| drawn(&i.kind)))
    }
}

/// A table on a fab drawing layer that fills itself from the board.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FabTable {
    pub id: Id,
    pub kind: TableKind,
    pub layer: Layer,
    /// The table's top left corner.
    pub at: Point,
    /// Text height; rows and columns size from it.
    pub height: Coord,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TableKind {
    /// Each hole size: plated or not, slot or round, and how many.
    Drill,
    /// The stack top to bottom: layer, kind, material, thickness and Dk.
    LayerStack,
}

/// A union: free primitives and components (by id) that select as one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Union {
    pub id: Id,
    pub members: Vec<Id>,
}

/// Inner layers that a via, free pad (`id`) or component pad (`id` of the component and the
/// `pad` name) has no pad shape on, because nothing connects to it there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stripped {
    pub id: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pad: Option<String>,
    pub layers: Vec<Layer>,
}

/// A keepout (`id`) that keeps out only `kinds` of object, as Altium's Keepout Restrictions say. DRC,
/// pours and the router all go by it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeepOutKinds {
    pub id: Id,
    pub kinds: Vec<KeptOut>,
    /// Whose keepout `id` is: a footprint keeps its library's item ids, so several parts and the
    /// board itself may have one with the same id.
    #[serde(default, skip_serializing_if = "KeepOutOwner::is_unknown")]
    pub owner: KeepOutOwner,
}

impl KeepOutKinds {
    /// The kinds `all` records for the keepout `item` of part `component`'s footprint, or for a free
    /// one of the board; none for one that keeps out everything.
    pub fn find(all: &[Self], component: Option<Id>, item: Id) -> Option<&[KeptOut]> {
        let owner = KeepOutOwner::of(component);
        all.iter().find(|k| k.id == item && k.owner == owner).map(|k| &*k.kinds)
    }

    /// Part `component`'s footprint items had the ids `was` and are now `now`, in the same order:
    /// its entries go along.
    pub fn follow(all: &mut [Self], component: Id, was: &[Id], now: &[Item]) {
        for k in all.iter_mut().filter(|k| k.owner == KeepOutOwner::Component(component)) {
            if let Some(i) = was.iter().position(|i| *i == k.id).and_then(|n| now.get(n)) {
                k.id = i.id;
            }
        }
    }

    /// Part `component` is getting the footprint `new` for `old`, whose items have ids of their
    /// own. A keepout keeps its kinds when the new footprint has the same one, by shape and layer
    /// (the same in order, of several alike): any other keeps everything out.
    pub fn footprint_replaced(all: &mut Vec<Self>, component: Id, old: &Footprint, new: &Footprint) {
        fn alike<'a>(f: &'a Footprint, kind: &'a Kind) -> impl Iterator<Item = Id> + 'a {
            f.items.iter().filter(move |i| i.kind == *kind).map(|i| i.id)
        }
        all.retain_mut(|k| {
            if k.owner != KeepOutOwner::Component(component) {
                return true;
            }
            let now = old.items.iter().find(|i| i.id == k.id).and_then(|was| alike(new, &was.kind).nth(alike(old, &was.kind).position(|i| i == k.id)?));
            if let Some(id) = now {
                k.id = id;
            }
            now.is_some()
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeepOutOwner {
    /// Not said, as by versions before 0.3. Reading a board gives the entry to the keepout with its
    /// id, or to each part when they are the same keepout in copies of one footprint, and drops it
    /// otherwise ([`Board::own_keepout_kinds`]).
    #[default]
    Unknown,
    /// A free object of the board.
    Board,
    /// The footprint of the part with this id.
    Component(Id),
}

impl KeepOutOwner {
    fn is_unknown(&self) -> bool {
        *self == Self::Unknown
    }

    /// The owner of an item of the part with id `component`, or of the board with none.
    pub fn of(component: Option<Id>) -> Self {
        component.map_or(Self::Board, Self::Component)
    }
}

/// Whether a keepout that keeps out `kinds` of object only (none for all) keeps out `kind`.
pub fn keeps_out(kinds: Option<&[KeptOut]>, kind: KeptOut) -> bool {
    kinds.is_none_or(|kinds| kinds.contains(&kind))
}

/// A track (`id`) with settings of its own in its Altium file that this model does not hold, such as
/// an opening in the solder mask. They stay in the file, for its whole length, so it is never made
/// one with another track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OwnSettings {
    pub id: Id,
}

/// A board object (`id`) that is locked: moves and edits leave it where it is. Tracks, arcs, vias,
/// fills and pours can be locked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Locked {
    pub id: Id,
}

/// A kind of object a keepout can keep out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeptOut {
    Via,
    Track,
    Copper,
    SmdPad,
    /// A pad with a hole.
    ThroughPad,
}

/// Altium's Embedded Board Array: copies of another board of the project in a grid on a panel.
/// The copies are drawn from that board as it is now; outputs flatten them ([`crate::panel::flatten`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EmbeddedBoard {
    pub id: Id,
    /// The child board, by file (`USB.ccpcb`) or name, in the same project.
    pub child: String,
    /// Where the first copy's origin goes on the panel (the bottom-left copy).
    pub at: Point,
    pub rows: u32,
    pub cols: u32,
    /// Origin to origin distance between neighbouring copies, x across columns and y across rows.
    pub spacing: Point,
    /// Degrees counter-clockwise, about each copy's own origin.
    #[serde(default)]
    pub rotation: f64,
    /// Copies flipped to the bottom side (not built yet: flattening refuses it).
    #[serde(default)]
    pub mirror: bool,
}

/// What the fab is asked for beyond the layer stack (whose layers give thickness and copper).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FabSpec {
    pub finish: String,
    pub mask: String,
    pub silk: String,
    /// The fab rules template the design rules came from, if any; design.check reports against it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<FabRules>,
}

/// A fab rules template as imported (`templates/rules`): its name, where its numbers come from,
/// and the silkscreen limits that are not design rules.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FabRules {
    pub name: String,
    pub source: String,
    pub checked: String,
    /// Smallest silkscreen line width and text height the fab prints; 0 means no limit.
    pub silk_min_width: Coord,
    pub silk_min_text_height: Coord,
}

impl Default for FabSpec {
    fn default() -> Self {
        FabSpec { finish: "HASL lead-free".into(), mask: "Green".into(), silk: "White".into(), rules: None }
    }
}

impl Item {
    /// Whether it keeps copper out: a keepout region, or anything drawn on the KeepOut layer.
    pub fn is_keepout(&self) -> bool {
        match &self.kind {
            Kind::Region { kind: RegionKind::KeepOut, .. } => true,
            Kind::Track { layer, .. } | Kind::Arc { layer, .. } | Kind::Fill { layer, .. } | Kind::Region { layer, .. } => *layer == Layer::KeepOut,
            Kind::Pour(p) => p.layer == Layer::KeepOut,
            _ => false,
        }
    }

    /// Every net number of the object: its own, and a pad's or pour's.
    pub fn each_net(&mut self, mut f: impl FnMut(&mut Option<NetId>)) {
        f(&mut self.net);
        match &mut self.kind {
            Kind::Pad(p) => f(&mut p.net),
            Kind::Pour(p) => f(&mut p.net),
            _ => {}
        }
    }
}

impl Board {
    /// Whether board object `id` is locked. In a loop over objects, ask [`Board::locked_ids`] once.
    pub fn is_locked(&self, id: Id) -> bool {
        self.locked.iter().any(|l| l.id == id)
    }

    /// The ids of the locked board objects.
    pub fn locked_ids(&self) -> HashSet<Id> {
        self.locked.iter().map(|l| l.id).collect()
    }

    /// Lock board object `id`, or unlock it.
    pub fn set_locked(&mut self, id: Id, on: bool) {
        self.set_locked_all(&[id], on);
    }

    /// Lock or unlock every object of `ids` in one pass.
    pub fn set_locked_all(&mut self, ids: &[Id], on: bool) {
        let ids: HashSet<Id> = ids.iter().copied().collect();
        self.locked.retain(|l| !ids.contains(&l.id));
        if on {
            self.locked.extend(ids.into_iter().map(|id| Locked { id }));
        }
        self.locked.sort_by_key(|l| l.id);
    }

    /// The locks of objects still on the board, in id order: what a file holds. A lock whose
    /// object was deleted is left out.
    pub fn live_locks(&self) -> Vec<Locked> {
        if self.locked.is_empty() {
            return vec![];
        }
        let placed = self.components.iter().flat_map(|c| &c.footprint.items);
        let here: HashSet<Id> = self.items.iter().chain(&self.shelved).map(|i| i.id).chain(placed.map(|i| i.id)).collect();
        let mut live: Vec<Locked> = self.locked.iter().filter(|l| here.contains(&l.id)).cloned().collect();
        live.sort_by_key(|l| l.id);
        live
    }

    /// Every net number on the board: free items, shelved pours and footprint primitives.
    pub fn each_net(&mut self, mut f: impl FnMut(&mut Option<NetId>)) {
        let items = self.items.iter_mut().chain(self.shelved.iter_mut()).map(|i| &mut **i).chain(self.components.iter_mut().flat_map(|c| c.footprint.items.iter_mut()));
        items.for_each(|i| i.each_net(&mut f));
    }

    /// The nets nothing on the board uses: no item, class or differential pair is on them, and no
    /// rule names them.
    pub fn idle_nets(&self) -> Vec<&str> {
        let items = self.items.iter().chain(&self.shelved).map(|i| &**i).chain(self.components.iter().flat_map(|c| &c.footprint.items));
        let used: BTreeSet<NetId> = items.flat_map(|i| [i.net, match &i.kind { Kind::Pad(p) => p.net, Kind::Pour(p) => p.net, _ => None }]).flatten().collect();
        let own = &self.schematic_constraints;
        let mut named: BTreeSet<&String> = self.classes.iter().chain(&own.members).flat_map(|c| &c.nets).collect();
        named.extend(self.pairs.iter().chain(&own.pairs).flat_map(|p| [&p.positive, &p.negative]));
        (0..).zip(&self.nets).filter(|(i, n)| !used.contains(&NetId(*i)) && !named.contains(&n.name) && !self.rules.iter().any(|r| names_net(r.scope1(), &n.name) || names_net(r.scope2(), &n.name))).map(|(_, n)| n.name.as_str()).collect()
    }

    /// Take nets off the board, and out of classes and differential pairs. What was on them is on
    /// no net after; the other nets get new numbers.
    pub fn remove_nets(&mut self, names: &BTreeSet<String>) {
        let mut k = 0;
        let map: Vec<Option<NetId>> = self.nets.iter().map(|n| (!names.contains(&n.name)).then(|| { k += 1; NetId(k - 1) })).collect();
        self.each_net(|n| *n = n.and_then(|x| map.get(x.0 as usize).copied().flatten()));
        self.nets.retain(|n| !names.contains(&n.name));
        for c in self.classes.iter_mut().chain(self.schematic_constraints.members.iter_mut()) {
            c.nets.retain(|n| !names.contains(n));
        }
        self.schematic_constraints.members.retain(|c| !c.nets.is_empty());
        let keep = |p: &DiffPair| !names.contains(&p.positive) && !names.contains(&p.negative);
        self.pairs.retain(keep);
        self.schematic_constraints.pairs.retain(keep);
    }

    /// Give nets their new names (old to new) in classes, differential pairs and rule scopes. All
    /// change at once, so two may swap.
    pub fn rename_constraints(&mut self, to: &BTreeMap<String, String>) {
        for c in self.classes.iter_mut().chain(self.schematic_constraints.members.iter_mut()).filter(|c| c.nets.iter().any(|n| to.contains_key(n))) {
            let mut seen = BTreeSet::new();
            c.nets = c.nets.iter().map(|n| to.get(n).unwrap_or(n).clone()).filter(|n| seen.insert(n.clone())).collect();
        }
        for n in self.pairs.iter_mut().chain(self.schematic_constraints.pairs.iter_mut()).flat_map(|p| [&mut p.positive, &mut p.negative]) {
            if let Some(new) = to.get(n) { *n = new.clone() }
        }
        // Queries ignore case; an exact match comes first.
        let new = |n: &str| to.get(n).or_else(|| to.iter().find(|(o, _)| o.eq_ignore_ascii_case(n)).map(|(_, m)| m)).cloned();
        for r in &mut self.rules {
            if let Some(q) = rename_nets(r.scope1(), new) { r.set_scope1(&q) }
            if let Some(q) = rename_nets(r.scope2(), new) { r.set_scope2(&q) }
        }
    }

    pub fn net(&self, name: &str) -> Option<NetId> {
        self.nets.iter().position(|n| n.name == name).map(|i| NetId(i as u32))
    }
    /// The inner layers Remove Unused Pad Shapes took the pad off for a via or free pad (`id`),
    /// or a component's pad (the component's `id` and the pad's name).
    pub fn stripped_layers(&self, id: Id, pad: Option<&str>) -> &[Layer] {
        self.stripped.iter().find(|s| s.id == id && s.pad.as_deref() == pad).map_or(&[], |s| &s.layers)
    }

    /// How many vias and pads that are still on the board have pad shapes removed.
    pub fn stripped_count(&self) -> usize {
        let here: HashSet<Id> = self.items.iter().map(|i| i.id).chain(self.components.iter().flat_map(|c| std::iter::once(c.id).chain(c.footprint.items.iter().map(|i| i.id)))).collect();
        self.stripped.iter().filter(|s| !s.layers.is_empty() && here.contains(&s.id)).count()
    }

    pub fn net_name(&self, id: NetId) -> Option<&str> {
        self.nets.get(id.0 as usize).map(|n| n.name.as_str())
    }

    /// The kinds of object the keepout `item` keeps out, of the footprint of part `component` or a
    /// free one of the board; none for one that keeps out everything.
    pub fn kept_out(&self, component: Option<Id>, item: Id) -> Option<&[KeptOut]> {
        KeepOutKinds::find(&self.keepout_kinds, component, item)
    }

    /// Every keepout of the board and its parts, with its owner.
    fn keepouts(&self) -> impl Iterator<Item = (KeepOutOwner, &Item)> {
        let free = self.items.iter().chain(&self.shelved).map(|i| (KeepOutOwner::Board, &**i));
        let parts = self.components.iter().flat_map(|c| c.footprint.items.iter().map(|i| (KeepOutOwner::Component(c.id), i)));
        free.chain(parts).filter(|(_, i)| i.is_keepout())
    }

    /// Give each [`KeepOutKinds`] that names no owner the keepout with its id, or each of them when
    /// they are the same keepout in copies of one footprint. One that different keepouts have is
    /// dropped, so each of them keeps everything out, and its id is returned.
    pub fn own_keepout_kinds(&mut self) -> Vec<Id> {
        let mut dropped = vec![];
        if self.keepout_kinds.iter().all(|k| k.owner != KeepOutOwner::Unknown) {
            return dropped;
        }
        let entries = std::mem::take(&mut self.keepout_kinds);
        let mut having: HashMap<Id, Vec<(KeepOutOwner, &Kind)>> = HashMap::new();
        for (owner, i) in self.keepouts() {
            having.entry(i.id).or_default().push((owner, &i.kind));
        }
        let footprints: HashMap<KeepOutOwner, &str> = self.components.iter().map(|c| (KeepOutOwner::Component(c.id), c.footprint.name.as_str())).collect();
        let mut owned = vec![];
        for k in entries {
            if k.owner != KeepOutOwner::Unknown {
                owned.push(k);
                continue;
            }
            let Some(all @ [(owner, kind), others @ ..]) = having.get(&k.id).map(Vec::as_slice) else { continue };
            let copies = footprints.get(owner).is_some_and(|name| others.iter().all(|(o, other)| footprints.get(o) == Some(name) && other == kind));
            if others.is_empty() || copies {
                owned.extend(all.iter().map(|&(owner, _)| KeepOutKinds { owner, ..k.clone() }));
            } else {
                dropped.push(k.id);
            }
        }
        self.keepout_kinds = owned;
        dropped
    }

    /// Drop the [`KeepOutKinds`] of keepouts that are no longer there.
    pub fn prune_keepout_kinds(&mut self) {
        if self.keepout_kinds.is_empty() {
            return;
        }
        let there: HashSet<(KeepOutOwner, Id)> = self.keepouts().map(|(o, i)| (o, i.id)).collect();
        self.keepout_kinds.retain(|k| there.contains(&(k.owner, k.id)));
    }

    /// The stack's finished thickness ([`LayerStack::thickness`]).
    pub fn thickness(&self) -> Coord {
        self.stack.thickness()
    }
}
