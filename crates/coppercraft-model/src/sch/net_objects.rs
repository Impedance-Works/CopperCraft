//! Objects that name or carry nets: labels, power ports, ports, sheet symbols and harnesses.

use super::*;

/// A box that ends a signal harness and fans it out into named entries (Altium's Harness Connector).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HarnessConnector {
    /// Top-left corner, like a sheet symbol.
    pub at: Point,
    pub size: Point,
    /// The harness type it carries ([`HarnessType::name`]), e.g. "SPI".
    pub type_name: String,
    /// The side the signal harness leaves from; the entries sit on the opposite side.
    pub side: Side,
    pub entries: Vec<HarnessEntry>,
    /// Where the harness leaves the exit edge: the distance from its top (left/right exits) or
    /// its left end (top/bottom exits). None is the middle of the edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HarnessEntry {
    /// The signal's name; it joins the same-named entry on the connectors the harness joins.
    pub name: String,
    /// Distance from the connector's top (left/right entries) or left edge (top/bottom).
    pub offset: i64,
}

/// A named bundle of signals, e.g. SPI = SCK, MOSI, MISO, CS.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct HarnessType {
    pub name: String,
    pub signals: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Label {
    pub at: Point,
    pub text: String,
    pub angle: f64,
    /// Text height; 0 is the default ([`TEXT_H`]).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub size: i64,
    /// The font: `Stroke` is the schematic's default look, or a bundled TrueType family.
    #[serde(default, skip_serializing_if = "crate::pcb::TextFont::is_default")]
    pub font: crate::pcb::TextFont,
    /// Which point of the text sits on `at` (Altium's Justification).
    #[serde(default, skip_serializing_if = "is_bottom_left")]
    pub justify: Justify,
}

pub(crate) fn is_bottom_left(j: &Justify) -> bool {
    *j == Justify::BottomLeft
}

impl Label {
    /// The height the label's text is drawn at.
    pub fn height(&self) -> i64 {
        if self.size > 0 { self.size } else { TEXT_H }
    }

    /// How the text is drawn so it always reads left to right or bottom to top, as in Altium:
    /// the angle it is drawn at (0 or 90) and its anchor as fractions of its width and height.
    /// A label turned 180 (or 270) keeps its anchor point and runs to the left (or down)
    /// from it, so a label on a left-facing pin stays clear of the part.
    pub fn readable(&self) -> (f64, (f64, f64)) {
        let a = self.angle.rem_euclid(360.0);
        let (x, y) = justify_anchor(self.justify);
        if (a - 180.0).abs() < 1.0 {
            (0.0, (1.0 - x, y))
        } else if (a - 270.0).abs() < 1.0 {
            (90.0, (1.0 - x, y))
        } else {
            (a, (x, y))
        }
    }

    /// Where the bottom of the text's line box (descenders included) sits. A TrueType face
    /// stands it on the connection point, as Altium does (imported labels are these). The
    /// default stroke font lifts it just over half a wire's width, so that underscores, which
    /// reach the bottom of the box, stay clear of the wire. The canvas and the PDF both place
    /// labels from here and from [`Self::baseline`]. Text justified by its middle or top is
    /// centred on, or hangs from, the point itself.
    pub fn box_bottom(&self) -> Point {
        if self.readable().1.1 > 0.0 {
            return self.at;
        }
        let gap = if self.font.is_stroke() { 190_500 } else { 0 };
        self.at + Point { x: 0, y: gap }.rotated(self.readable().0)
    }

    /// Where the text's baseline sits, a descent above [`Self::box_bottom`].
    pub fn baseline(&self) -> Point {
        if self.readable().1.1 > 0.0 {
            return self.at;
        }
        let (angle, anchor) = self.readable();
        text_baseline(self.box_bottom(), anchor, self.height(), angle)
    }

    /// The box the label's text covers, down to its connection point.
    pub fn rect(&self) -> coppercraft_geom::Rect {
        let (angle, anchor) = self.readable();
        let mut r = text_rect_font(&self.font, &parse_overbar(&self.text).0, self.baseline(), anchor, self.height(), angle);
        r.add(self.at);
        r
    }

    /// The line under a net label that sits on a bare pin: from its connection point
    /// along the text's reading direction for its width, or `None` when justified by
    /// its middle or top. Left and right anchors run forward and back from the point.
    pub fn underline(&self) -> Option<[Point; 2]> {
        self.underline_of((text_ems(&parse_overbar(&self.text).0) * EM * self.height() as f64) as i64)
    }

    /// [`Label::underline`] for text drawn `w` wide, where the drawn width is known.
    pub fn underline_of(&self, w: i64) -> Option<[Point; 2]> {
        let (angle, anchor) = self.readable();
        if anchor.1 > 0.0 {
            return None;
        }
        let at = |x: f64| self.at + Point { x: (x * w as f64).round() as i64, y: 0 }.rotated(angle);
        Some([at(-anchor.0), at(1.0 - anchor.0)])
    }
}

pub(super) fn is_zero(v: &i64) -> bool {
    *v == 0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerStyle {
    Circle,
    Arrow,
    #[default]
    Bar,
    Wave,
    PowerGround,
    SignalGround,
    Earth,
    GostArrow,
    GostPowerGround,
    GostEarth,
    GostBar,
}

impl PowerStyle {
    /// Every style in the order Altium's SchDoc STYLE number counts them.
    pub const ALL: [PowerStyle; 11] = [
        PowerStyle::Circle,
        PowerStyle::Arrow,
        PowerStyle::Bar,
        PowerStyle::Wave,
        PowerStyle::PowerGround,
        PowerStyle::SignalGround,
        PowerStyle::Earth,
        PowerStyle::GostArrow,
        PowerStyle::GostPowerGround,
        PowerStyle::GostEarth,
        PowerStyle::GostBar,
    ];

    /// The name the Style dropdown shows.
    pub fn label(self) -> &'static str {
        match self {
            PowerStyle::Circle => "Circle",
            PowerStyle::Arrow => "Arrow",
            PowerStyle::Bar => "Bar",
            PowerStyle::Wave => "Wave",
            PowerStyle::PowerGround => "Power Ground",
            PowerStyle::SignalGround => "Signal Ground",
            PowerStyle::Earth => "Earth",
            PowerStyle::GostArrow => "GOST Arrow",
            PowerStyle::GostPowerGround => "GOST Power Ground",
            PowerStyle::GostEarth => "GOST Earth",
            PowerStyle::GostBar => "GOST Bar",
        }
    }

    /// The `style` value commands and files use.
    pub fn key(self) -> &'static str {
        match self {
            PowerStyle::Circle => "circle",
            PowerStyle::Arrow => "arrow",
            PowerStyle::Bar => "bar",
            PowerStyle::Wave => "wave",
            PowerStyle::PowerGround => "power_ground",
            PowerStyle::SignalGround => "signal_ground",
            PowerStyle::Earth => "earth",
            PowerStyle::GostArrow => "gost_arrow",
            PowerStyle::GostPowerGround => "gost_power_ground",
            PowerStyle::GostEarth => "gost_earth",
            PowerStyle::GostBar => "gost_bar",
        }
    }

    /// Whether the symbol hangs below its connection point (a ground) rather than standing above it.
    pub fn is_ground(self) -> bool {
        matches!(self, PowerStyle::PowerGround | PowerStyle::SignalGround | PowerStyle::Earth | PowerStyle::GostPowerGround | PowerStyle::GostEarth)
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PowerPort {
    pub at: Point,
    pub net: String,
    pub style: PowerStyle,
    pub angle: f64,
    pub show_net: bool,
    /// Where the net name sits, as a move from its usual spot (`sch.labels.tidy` sets it).
    #[serde(default, skip_serializing_if = "label_unmoved")]
    pub label: Point,
    /// The font of its text.
    #[serde(default, skip_serializing_if = "Font::is_default")]
    pub font: Font,
}

fn label_unmoved(p: &Point) -> bool {
    *p == Point::ZERO
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortIo {
    #[default]
    Unspecified,
    Output,
    Input,
    Bidirectional,
    /// An off sheet connector: joins the same-named connector on every other sheet, even in a hierarchical design.
    OffSheet,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Port {
    pub at: Point,
    pub name: String,
    pub io: PortIo,
    pub width: i64,
    pub height: i64,
    /// Horizontal ports connect at either end; vertical ones at top or bottom.
    pub vertical: bool,
    /// The font of its text.
    #[serde(default, skip_serializing_if = "Font::is_default")]
    pub font: Font,
    /// Which ends are pointed. Automatic follows the I/O type and the wire at its end.
    #[serde(default, skip_serializing_if = "PortStyle::is_auto")]
    pub style: PortStyle,
    /// Where the name sits inside the box.
    #[serde(default, skip_serializing_if = "PortAlign::is_center")]
    pub align: PortAlign,
    /// The name's colour, 0xRRGGBB; `None` is the usual one. The border and fill colours are the
    /// item's [`Style`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_color: Option<u32>,
}

/// The ends of a port or off sheet connector that are drawn as arrow points (Altium's port Style).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortStyle {
    /// Input points at the wire it is on and output away from it; with no wire or one on both
    /// ends input and an off sheet connector point right, and output points left. Bidirectional
    /// points both ways and unspecified neither.
    #[default]
    Auto,
    None,
    Left,
    Right,
    LeftRight,
}

impl PortStyle {
    pub fn is_auto(&self) -> bool {
        *self == PortStyle::Auto
    }
}

/// Where a port's name sits inside its box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortAlign {
    Left,
    #[default]
    Center,
    Right,
}

impl PortAlign {
    pub fn is_center(&self) -> bool {
        *self == PortAlign::Center
    }
}

impl PortAlign {
    /// Altium's ALIGNMENT value: 0 Center, 1 Left, 2 Right (a record without one is Center).
    pub fn from_code(n: i64) -> Self {
        match n {
            1 => Self::Left,
            2 => Self::Right,
            _ => Self::Center,
        }
    }

    pub fn code(self) -> i64 {
        match self {
            Self::Center => 0,
            Self::Left => 1,
            Self::Right => 2,
        }
    }
}

impl Port {
    /// A port just long enough for its name (about 70 mil a character at the 100 mil text size, plus
    /// the ends), at least 400 mil, rounded up to 100 mil so its far end lands on the grid.
    pub fn fit_width(name: &str) -> i64 {
        ((parse_overbar(name).0.chars().count() as i64 * 70 + 299) / 100 * 100).max(400) * 25_400
    }

    /// Altium's port STYLE value: 0 none, 1 point left, 2 point right, 3 both, plus 4 for a vertical port.
    pub fn style_code(&self) -> i64 {
        let (l, r) = self.points();
        l as i64 | (r as i64) << 1 | if self.vertical { 4 } else { 0 }
    }

    /// The style with Automatic resolved from the I/O type, without a wire to go by: (point at
    /// the left end, point at the right end).
    pub fn points(&self) -> (bool, bool) {
        self.points_with(None)
    }

    /// The ends that are pointed, Automatic resolved from the I/O type and `wire_end`: `Some(true)`
    /// when a wire meets only the `at` end, `Some(false)` when only the far end, and `None` when
    /// no wire or one on both ends. An automatic input points at its wire and an output away from it.
    pub fn points_with(&self, wire_end: Option<bool>) -> (bool, bool) {
        match self.style {
            PortStyle::None => (false, false),
            PortStyle::Left => (true, false),
            PortStyle::Right => (false, true),
            PortStyle::LeftRight => (true, true),
            PortStyle::Auto => match self.io {
                PortIo::Input => match wire_end {
                    Some(true) => (true, false),
                    _ => (false, true),
                },
                PortIo::Output => match wire_end {
                    Some(true) => (false, true),
                    _ => (true, false),
                },
                PortIo::OffSheet => (false, true),
                PortIo::Bidirectional => (true, true),
                PortIo::Unspecified => (false, false),
            },
        }
    }

    /// The outline in sheet coordinates: a box with the pointed ends the style asks for, and
    /// turned up for a vertical port.
    pub fn shape(&self) -> Vec<Point> {
        self.shape_with(None)
    }

    /// [`Self::shape`] with `wire_end` as [`Self::points_with`] takes it.
    pub fn shape_with(&self, wire_end: Option<bool>) -> Vec<Point> {
        let (w, h) = (self.width, self.height / 2);
        let d = h.min(w / 2);
        let (l, r) = self.points_with(wire_end);
        let mut v: Vec<(i64, i64)> = vec![];
        if l { v.extend([(0, 0), (d, h)]) } else { v.extend([(0, h)]) }
        if r { v.extend([(w - d, h), (w, 0), (w - d, -h)]) } else { v.extend([(w, h), (w, -h)]) }
        if l { v.push((d, -h)) } else { v.push((0, -h)) }
        v.into_iter().map(|(x, y)| self.at + if self.vertical { Point { x: -y, y: x } } else { Point { x, y } }).collect()
    }

    /// Where the name is drawn: its anchor point, the angle and the horizontal anchor (0 left, 1 right).
    pub fn text_place(&self, gap: i64) -> (Point, f64, f64) {
        self.text_place_with(None, gap)
    }

    /// [`Self::text_place`] with `wire_end` as [`Self::points_with`] takes it.
    pub fn text_place_with(&self, wire_end: Option<bool>, gap: i64) -> (Point, f64, f64) {
        let d = (self.height / 2).min(self.width / 2);
        let (l, r) = self.points_with(wire_end);
        let (x, anchor) = match self.align {
            PortAlign::Left => (gap + if l { d } else { 0 }, 0.0),
            PortAlign::Center => (self.width / 2, 0.5),
            PortAlign::Right => (self.width - gap - if r { d } else { 0 }, 1.0),
        };
        let at = self.at + if self.vertical { Point { x: 0, y: x } } else { Point { x, y: 0 } };
        (at, if self.vertical { 90.0 } else { 0.0 }, anchor)
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SheetSymbol {
    /// Top-left corner, as Altium places them.
    pub at: Point,
    pub size: Point,
    pub name: String,
    pub file: String,
    pub entries: Vec<SheetEntry>,
    /// The fonts of its name and file name.
    #[serde(default, skip_serializing_if = "Font::is_default")]
    pub name_font: Font,
    #[serde(default, skip_serializing_if = "Font::is_default")]
    pub file_font: Font,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    #[default]
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SheetEntry {
    pub name: String,
    pub side: Side,
    /// Distance from the symbol's top (left/right sides) or left edge (top/bottom).
    pub offset: i64,
    pub io: PortIo,
    /// The font of its text.
    #[serde(default, skip_serializing_if = "Font::is_default")]
    pub font: Font,
}

/// Draw a connector on the symbol edge and position its name just inside the symbol,
/// clear of the connector outline.
pub struct EntryLook {
    outline: [Point; 6],
    corners: usize,
    pub text_at: Point,
    pub angle: f64,
    pub anchor: (f64, f64),
}

impl EntryLook {
    pub fn outline(&self) -> &[Point] {
        &self.outline[..self.corners]
    }
}

pub fn entry_look(ss: &SheetSymbol, e: &SheetEntry, text_h: i64) -> EntryLook {
    let (x, y) = (ss.at.x, ss.at.y);
    // Edge point, inward direction, and whether the name runs along y.
    let (edge, inward) = match e.side {
        Side::Left => (Point { x, y: y - e.offset }, (1, 0)),
        Side::Right => (Point { x: x + ss.size.x, y: y - e.offset }, (-1, 0)),
        Side::Top => (Point { x: x + e.offset, y }, (0, -1)),
        Side::Bottom => (Point { x: x + e.offset, y: y - ss.size.y }, (0, 1)),
    };
    let len = (text_h * 4 / 5).max(1_270_000);
    let half = (text_h / 4).max(381_000);
    let along = |l: i64, s: i64| Point { x: edge.x + inward.0 * l - inward.1 * s, y: edge.y + inward.1 * l + inward.0 * s };
    let pad = 762_000;
    let text_at = along(len + pad, 0);
    let (angle, anchor) = match e.side {
        Side::Left => (0.0, (0.0, 0.5)),
        Side::Right => (0.0, (1.0, 0.5)),
        Side::Top => (90.0, (1.0, 0.5)),
        Side::Bottom => (90.0, (0.0, 0.5)),
    };
    let tip = len / 3;
    let (profile, corners) = match e.io {
        PortIo::Input => ([(0, -half), (len - tip, -half), (len, 0), (len - tip, half), (0, half), (0, 0)], 5),
        PortIo::Output => ([(0, 0), (tip, -half), (len, -half), (len, half), (tip, half), (0, 0)], 5),
        PortIo::Bidirectional => ([(0, 0), (tip, -half), (len - tip, -half), (len, 0), (len - tip, half), (tip, half)], 6),
        PortIo::Unspecified | PortIo::OffSheet => ([(0, -half), (len, -half), (len, half), (0, half), (0, 0), (0, 0)], 4),
    };
    EntryLook { outline: profile.map(|(depth, across)| along(depth, across)), corners, text_at, angle, anchor }
}
