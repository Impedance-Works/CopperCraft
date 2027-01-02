//! Schematic sheets. Coordinates are nanometres in sheet space, Y up, origin bottom left.

use crate::{Id, Origin, Param};
use coppercraft_geom::{Arc, Point, Placement};
use crate::sch_look::{TEXT_H, text_height};
use serde::{Deserialize, Serialize};

mod style;
mod directives;
mod font_width;
mod graphics;
mod parts;
mod net_objects;
mod pin_names;
mod part_labels;
mod text_metrics;
mod overlaps;
pub use style::*;
pub use directives::*;
pub use graphics::*;
pub use parts::*;
pub use net_objects::*;
pub use pin_names::*;
pub use part_labels::*;
pub use text_metrics::*;
pub use overlaps::*;

impl Sheet {
    /// An empty sheet as sch.sheet.add makes it: A4 landscape with the usual template.
    pub fn new(id: Id, name: &str, file: String) -> Sheet {
        use crate::frame::{NEW, Orientation, PAPERS, paper_size};
        Sheet { id, name: name.into(), file, size: paper_size(&PAPERS[0], Orientation::Landscape), template: NEW.into(), ..Default::default() }
    }
    /// Whether the sheet came from an Altium or KiCad file, told from what a saved project already
    /// holds: the Altium importer's revision, or an object's origin in either program's file. A
    /// sheet made in CopperCraft has neither.
    pub fn is_imported(&self) -> bool {
        self.imported > 0 || self.items.iter().any(|i| i.origin.as_ref().is_some_and(|o| o.is_altium() || o.is_kicad()))
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Sheet {
    pub id: Id,
    pub name: String,
    /// The source file name, e.g. "Power_Sheet5.SchDoc".
    pub file: String,
    /// Width and height of the drawing area.
    pub size: Point,
    pub items: Vec<crate::Shared<Item>>,
    #[serde(default)]
    pub params: Vec<Param>,
    /// The sheet template drawing its border and title block ([`crate::frame`]); empty for the
    /// default.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub template: String,
    /// The sheet's system font, which pin names and numbers are drawn in (Altium's Document
    /// Options > System Font); the default is the schematic's stroke look.
    #[serde(default, skip_serializing_if = "Font::is_default")]
    pub system_font: Font,
    /// Show the ports' cross references (Reports > Port Cross Reference), worked out when drawn.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub port_xrefs: bool,
    /// Zone counts, margin width and border colour that replace the template's own.
    #[serde(default, skip_serializing_if = "SheetFrame::is_default")]
    pub frame: SheetFrame,
    /// Which revision of the Altium importer made this sheet, 0 for one it did not make (or one
    /// made before revisions). Write-back refuses a sheet whose importer read less than it now
    /// writes.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub imported: u32,
    /// Guide lines the cursor can snap to (Altium's Snap Guides), kept sorted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guides: Vec<Guide>,
    /// On a device sheet, what its file had for each object that came from the file, by the
    /// object's id here: Update Schematics in Sheet finds the object again by it, and tells a
    /// value set here from one the file changed.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub device_items: std::collections::BTreeMap<Id, DeviceItem>,
    /// The unit Altium shows the sheet in, by Altium's number (0 mil, 1 mm, 4 its default of
    /// 10 mil). It decides how near a wire must end to a pin to connect. `None` for a sheet made
    /// here or imported before this was read: the export then goes by where things are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_unit: Option<u8>,
}

/// One object of a device sheet as its file had it when the sheet was last read.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DeviceItem {
    /// The object's id in the file.
    pub id: Id,
    /// The rest is a component's, as in the file: its parameters, footprints, description, type
    /// and pin numbers in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<Param>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub footprints: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "PartAttrs::is_default")]
    pub attrs: PartAttrs,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<String>,
}

/// A guide line across a sheet: a vertical line at x or a horizontal line at y.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Guide {
    /// True for a vertical line (at `at` on x), false for a horizontal one (at `at` on y).
    pub vertical: bool,
    pub at: crate::geom::Coord,
}

/// Per-sheet overrides of the frame the template draws (Altium's Page Options: X Region
/// Count, Y Region Count, Margin Width and the border colour). Zero or `None` keeps the
/// template's value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SheetFrame {
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub x_zones: u32,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub y_zones: u32,
    /// The zone strip between the outer line and the drawing border, nanometres.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub margin: i64,
    /// 0xRRGGBB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_color: Option<u32>,
    /// The paper's colour, 0xRRGGBB (Altium's Sheet Color); `None` is the usual cream.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet_color: Option<u32>,
    /// Leave out the border lines (Altium's Show Border, off).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_border: bool,
    /// Leave out the zone ticks, numbers and letters (Altium's Show Reference Zones, off).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_zones: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
    /// The colours and line style the object was drawn with; the default draws it in the
    /// schematic's own colours.
    #[serde(default, skip_serializing_if = "Style::is_default")]
    pub style: Style,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Kind {
    Component(Component),
    Wire { points: Vec<Point>, #[serde(default, skip_serializing_if = "LineStyle::is_default")] style: LineStyle },
    Bus { points: Vec<Point>, #[serde(default, skip_serializing_if = "LineStyle::is_default")] style: LineStyle },
    BusEntry { a: Point, b: Point },
    Junction { at: Point },
    NetLabel(Label),
    PowerPort(PowerPort),
    Port(Port),
    SheetSymbol(SheetSymbol),
    NoErc {
        at: Point,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        violation: Option<String>,
    },
    Text(Text),
    Shape(Shape),
    HarnessConnector(HarnessConnector),
    /// A thick wire carrying several named signals between harness connectors.
    SignalHarness {
        points: Vec<Point>,
        /// The harness name, like a net label on it. Same-named harnesses are one harness.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        name: String,
        /// None is Altium's Medium.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<LineWidth>,
    },
    /// A box of word-wrapped text (Altium's Text Frame); a note is a yellow one with a folded corner.
    TextFrame(TextFrame),
    /// Altium's Parameter Set directive: parameters for the net of the wire it touches at `at`.
    /// A `ClassName` parameter puts that net in the PCB net class of that name.
    ParameterSet(ParameterSet),
    /// Altium's Compile Mask: objects wholly inside the box are left out of the netlist and ERC.
    CompileMask { a: Point, b: Point },
    /// Altium's Blanket: an area whose parameter set (`ClassName`, `DifferentialPairs`, `Impedance`)
    /// applies to every net with a wire or label inside it.
    Blanket(Blanket),
    /// A picture (Altium's Image): the PNG lives in the project's image store under `hash`.
    Image(Image),
}

impl Kind {
    /// Altium's name for the object kind, as Properties, Find Similar and the object lists show it.
    pub fn title(&self) -> &'static str {
        match self {
            Kind::Component(_) => "Component",
            Kind::Wire { .. } => "Wire",
            Kind::Bus { .. } => "Bus",
            Kind::BusEntry { .. } => "Bus Entry",
            Kind::Junction { .. } => "Junction",
            Kind::NetLabel(_) => "Net Label",
            Kind::PowerPort(_) => "Power Port",
            Kind::Port(_) => "Port",
            Kind::SheetSymbol(_) => "Sheet Symbol",
            Kind::NoErc { .. } => "No ERC",
            Kind::Text(_) => "Text",
            Kind::Shape(sh) => match sh {
                Shape::Line { .. } => "Line",
                Shape::Polyline { .. } | Shape::ArrowLine { .. } => "Polyline",
                Shape::Polygon { .. } => "Polygon",
                Shape::Rect { .. } => "Rectangle",
                Shape::RoundRect { .. } => "Round Rectangle",
                Shape::Arc { .. } => "Arc",
                Shape::Ellipse { .. } => "Ellipse",
                Shape::Bezier { .. } => "Bezier",
                Shape::Text(_) => "Text",
            },
            Kind::HarnessConnector(_) => "Harness Connector",
            Kind::SignalHarness { .. } => "Signal Harness",
            Kind::TextFrame(f) if f.note => "Note",
            Kind::TextFrame(_) => "Text Frame",
            Kind::ParameterSet(_) => "Parameter Set",
            Kind::CompileMask { .. } => "Compile Mask",
            Kind::Blanket(_) => "Blanket",
            Kind::Image(_) => "Image",
        }
    }

    /// The points of a wire, bus, signal harness, bus entry, line or polyline; `None` for anything else.
    pub fn path(&self) -> Option<Vec<Point>> {
        match self {
            Kind::Wire { points, .. } | Kind::Bus { points, .. } | Kind::SignalHarness { points, .. } => Some(points.clone()),
            Kind::BusEntry { a, b } => Some(vec![*a, *b]),
            Kind::Shape(Shape::Line { a, b, .. }) => Some(vec![*a, *b]),
            Kind::Shape(Shape::Polyline { points, .. } | Shape::ArrowLine { points, .. }) => Some(points.clone()),
            _ => None,
        }
    }
}

/// The compile masks of `sheet`.
pub fn masks(sheet: &Sheet) -> Vec<coppercraft_geom::Rect> {
    sheet.items.iter().filter_map(|i| if let Kind::CompileMask { a, b } = i.kind { Some(coppercraft_geom::Rect::new(a, b)) } else { None }).collect()
}

/// The ids of the items wholly inside a compile mask on `sheet`, which the netlist and ERC skip.
pub fn masked(sheet: &Sheet) -> std::collections::HashSet<Id> {
    let masks = masks(sheet);
    if masks.is_empty() {
        return Default::default();
    }
    let inside = |pts: &[Point]| !pts.is_empty() && masks.iter().any(|m| pts.iter().all(|&p| m.contains(p)));
    sheet
        .items
        .iter()
        .filter(|i| match &i.kind {
            Kind::Component(c) => {
                let mut pts: Vec<Point> = c.symbol.pins.iter().filter(|p| p.part == 0 || p.part == c.part).map(|p| c.placement.apply(p.hot())).collect();
                pts.push(c.placement.at);
                inside(&pts)
            }
            Kind::Wire { points, .. } | Kind::Bus { points, .. } | Kind::SignalHarness { points, .. } => inside(points),
            Kind::BusEntry { a, b } => inside(&[*a, *b]),
            Kind::Junction { at } | Kind::NoErc { at, .. } => inside(&[*at]),
            Kind::NetLabel(l) => inside(&[l.at]),
            Kind::PowerPort(p) => inside(&[p.at]),
            Kind::Port(p) => inside(&[p.at]),
            Kind::ParameterSet(p) => inside(&[p.at]),
            Kind::SheetSymbol(x) => inside(&[x.at, coppercraft_geom::pt(x.at.x + x.size.x, x.at.y - x.size.y)]),
            Kind::HarnessConnector(x) => inside(&[x.at, coppercraft_geom::pt(x.at.x + x.size.x, x.at.y - x.size.y)]),
            Kind::Text(_) | Kind::Shape(_) | Kind::TextFrame(_) | Kind::CompileMask { .. } | Kind::Blanket(_) | Kind::Image(_) => false,
        })
        .map(|i| i.id)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_geom::pt;

    #[test]
    fn a_compile_mask_checks_only_the_pins_of_this_unit() {
        let pin = |part, at| Pin { number: "1".into(), name: String::new(), at, length: 0, angle: 0.0, electrical: PinType::Passive, hidden: false, hide_number: false, hide_name: false, part, number_size: 0, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None };
        let component = |part| Component {
            designator: "U1".into(), part, part_count: 2, placement: Default::default(),
            symbol: Symbol { pins: vec![pin(1, pt(100, 100)), pin(2, pt(2000, 2000))], ..Default::default() },
            lib_ref: "OPAMP".into(), description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default(),
        };
        let sheet = |part| Sheet {
            items: vec![
                Item { id: Id(1), origin: None, style: Default::default(), kind: Kind::Component(component(part)) }.into(),
                Item { id: Id(2), origin: None, style: Default::default(), kind: Kind::CompileMask { a: pt(0, 0), b: pt(1000, 1000) } }.into(),
            ],
            ..Default::default()
        };
        assert!(masked(&sheet(1)).contains(&Id(1)), "this unit's pins and origin are inside the mask");
        assert!(!masked(&sheet(2)).contains(&Id(1)), "the other unit's pin is outside the mask");
    }

    #[test]
    fn port_shapes_follow_the_io_type_and_style() {
        let mut p = Port { at: pt(0, 0), width: 1000, height: 200, io: PortIo::Input, ..Default::default() };
        // Input points right: a pentagon whose tip is the right end.
        let s = p.shape();
        assert_eq!((s.len(), s.iter().map(|q| q.x).max()), (5, Some(1000)));
        assert!(s.contains(&pt(1000, 0)) && !s.contains(&pt(0, 0)));
        p.io = PortIo::Bidirectional;
        assert_eq!(p.shape().len(), 6);
        p.io = PortIo::Unspecified;
        assert_eq!(p.shape().len(), 4);
        // An explicit style wins over the I/O type, and an off sheet connector points right.
        p.style = PortStyle::Left;
        assert!(p.shape().contains(&pt(0, 0)));
        p.style = PortStyle::Auto;
        p.io = PortIo::OffSheet;
        assert!(p.shape().contains(&pt(1000, 0)));
        // Vertical ports turn up, and right aligned text ends before the tip.
        p.vertical = true;
        assert!(p.shape().contains(&pt(0, 1000)));
        p.align = PortAlign::Right;
        let (at, angle, anchor) = p.text_place(10);
        assert_eq!((angle, anchor, at.x), (90.0, 1.0, 0));
        assert_eq!(at.y, 1000 - 10 - 100);
    }

    #[test]
    fn a_bus_and_a_harness_turn_a_port_like_a_wire() {
        let points = vec![pt(-100, 0), pt(0, 0)];
        for line in [
            Kind::Wire { points: points.clone(), style: Default::default() },
            Kind::Bus { points: points.clone(), style: Default::default() },
            Kind::SignalHarness { points: points.clone(), name: String::new(), width: None },
        ] {
            let port = Port { at: pt(0, 0), name: "P".into(), io: PortIo::Output, width: 1000, height: 200, ..Default::default() };
            let items = [Kind::Port(port), line].into_iter().enumerate();
            let items = items.map(|(i, kind)| Item { id: Id(i as u64 + 1), origin: None, style: Default::default(), kind }.into()).collect();
            let sheet = Sheet { items, ..Default::default() };
            assert_eq!(crate::contact::port_wire_ends(&sheet).get(&Id(1)), Some(&true), "{}", sheet.items[1].kind.title());
        }
    }

    #[test]
    fn automatic_port_arrows_point_by_the_end_their_wire_meets() {
        let (w, h) = (1000, 200);
        let (left, right) = ((pt(-100, 0), pt(0, 0)), (pt(w, 0), pt(w + 100, 0)));
        let shape = |io, style, wires: &[(Point, Point)]| {
            let mut items: Vec<Item> = vec![Item {
                id: Id(1), origin: None, style: Default::default(),
                kind: Kind::Port(Port { at: pt(0, 0), name: "P".into(), io, width: w, height: h, style, ..Default::default() }),
            }];
            items.extend(wires.iter().enumerate().map(|(i, &(a, b))| Item {
                id: Id(i as u64 + 2), origin: None, style: Default::default(),
                kind: Kind::Wire { points: vec![a, b], style: Default::default() },
            }));
            let sheet = Sheet { items: items.into_iter().map(Into::into).collect(), ..Default::default() };
            let Kind::Port(p) = &sheet.items[0].kind else { unreachable!() };
            let wire_end = crate::contact::port_wire_ends(&sheet).get(&Id(1)).copied();
            let s = p.shape_with(wire_end);
            ((s.contains(&pt(0, 0)), s.contains(&pt(w, 0))), p.style_code())
        };
        // (is the `at` end pointed, is the far end pointed), and the Altium style code, for no
        // wire, a wire at `at`, a wire at the far end, and wires at both ends. A saved Altium
        // style still follows the I/O type alone, not the wire, so the file stays as it was.
        for (io, none, first, far, both) in [
            (PortIo::Input, ((false, true), 2), ((true, false), 2), ((false, true), 2), ((false, true), 2)),
            (PortIo::Output, ((true, false), 1), ((false, true), 1), ((true, false), 1), ((true, false), 1)),
        ] {
            assert_eq!(shape(io, PortStyle::Auto, &[]), none, "{io:?} with no wire");
            assert_eq!(shape(io, PortStyle::Auto, &[left]), first, "{io:?} wired at its `at` end");
            assert_eq!(shape(io, PortStyle::Auto, &[right]), far, "{io:?} wired at its far end");
            assert_eq!(shape(io, PortStyle::Auto, &[left, right]), both, "{io:?} wired at both ends");
        }
        // A style from Altium or KiCad is never Automatic, and its points ignore any wire.
        for io in [PortIo::Input, PortIo::Output] {
            for (style, pointed) in [
                (PortStyle::None, ((false, false), 0)),
                (PortStyle::Left, ((true, false), 1)),
                (PortStyle::Right, ((false, true), 2)),
                (PortStyle::LeftRight, ((true, true), 3)),
            ] {
                let cases: [&[(Point, Point)]; 4] = [&[], &[left], &[right], &[left, right]];
                for wires in cases {
                    assert_eq!(shape(io, style, wires), pointed, "{io:?} {style:?} with wires {wires:?}");
                }
            }
        }
    }

    fn wires(ws: &[(Point, Point)]) -> Sheet {
        let items = ws.iter().enumerate().map(|(i, (a, b))| Item { id: Id(i as u64 + 1), origin: None, style: Default::default(), kind: Kind::Wire { points: vec![*a, *b], style: Default::default() } }).map(Into::into).collect();
        Sheet { items, ..Default::default() }
    }

    #[test]
    fn directional_entry_profiles_share_the_same_edge_connection() {
        let symbol = SheetSymbol { at: pt(10_000_000, 20_000_000), size: pt(5_000_000, 5_000_000), ..Default::default() };
        let offset = 2_500_000;
        for (side, at, inward) in [
            (Side::Left, symbol.at - pt(0, offset), pt(1, 0)),
            (Side::Right, symbol.at + pt(symbol.size.x, -offset), pt(-1, 0)),
            (Side::Top, symbol.at + pt(offset, 0), pt(0, -1)),
            (Side::Bottom, symbol.at + pt(offset, -symbol.size.y), pt(0, 1)),
        ] {
            for (io, outside_tip, inside_tip, corners) in [
                (PortIo::Unspecified, false, false, 4),
                (PortIo::Input, false, true, 5),
                (PortIo::Output, true, false, 5),
                (PortIo::Bidirectional, true, true, 6),
            ] {
                let entry = SheetEntry { side, offset, io, ..Default::default() };
                let drawing = entry_look(&symbol, &entry, 1_000_000);
                let polygon = drawing.outline();
                let depth = |p: Point| (p - at).dot(inward);
                assert_eq!(polygon.len(), corners);
                assert_eq!(polygon.iter().map(|p| depth(*p)).min(), Some(0));
                assert_eq!(polygon.contains(&at), outside_tip);
                let back = polygon.iter().map(|p| depth(*p)).max().unwrap();
                assert_eq!(polygon.iter().filter(|p| depth(**p) == back).count(), if inside_tip { 1 } else { 2 });
            }
        }
    }

    #[test]
    fn a_side_labelled_parts_designator_and_value_keep_a_gap() {
        let mil = |x: i64, y: i64| pt(x * 25_400, y * 25_400);
        let pin = |n: &str, at, angle| Pin { number: n.into(), name: n.into(), at, length: 100 * 25_400, angle, electrical: PinType::Passive, hidden: false, hide_number: false, hide_name: false, part: 0, number_size: 0, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None };
        let symbol = Symbol { pins: vec![pin("1", mil(-100, 0), 180.0), pin("2", mil(100, 0), 0.0)], shapes: vec![Shape::Rect { a: mil(-100, 40), b: mil(100, -40), width: 254_000, filled: false }], ..Default::default() };
        let mut c = Component { designator: "C10".into(), part: 1, part_count: 1, placement: Default::default(), symbol, lib_ref: "CAP".into(), description: String::new(), params: vec![Param { name: "Comment".into(), value: "100n".into() }], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default() };
        c.placement.rotation = 90.0;
        let (d, v) = component_labels(&c);
        let v = v.expect("a value");
        assert!(label_rect(&d).min.y - label_rect(&v).max.y >= 500_000);
        let mut sheet = Sheet::default();
        sheet.items.push(Item { id: Id(1), origin: None, style: Default::default(), kind: Kind::Component(c) }.into());
        assert!(text_overlaps(&sheet).is_empty());
    }

    /// A chip with pins on every side, all wired: its name goes to the corner beside the top or
    /// bottom pins, touching nothing, rather than among the nets on its right (#809).
    #[test]
    fn a_crowded_chips_name_stands_at_a_corner_of_its_body() {
        let mil = |x: i64, y: i64| pt(x * 25_400, y * 25_400);
        let pin = |n: usize, at, angle| Pin { number: n.to_string(), name: String::new(), at, length: 200 * 25_400, angle, electrical: PinType::Passive, hidden: false, hide_number: false, hide_name: false, part: 0, number_size: 0, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None };
        let pins = vec![pin(1, mil(0, 500), 90.0), pin(2, mil(100, 500), 90.0), pin(3, mil(0, -500), 270.0), pin(4, mil(600, 0), 0.0), pin(5, mil(-600, 0), 180.0)];
        let ends: Vec<Point> = pins.iter().map(Pin::hot).collect();
        let symbol = Symbol { pins, shapes: vec![Shape::Rect { a: mil(-600, 500), b: mil(600, -500), width: 254_000, filled: false }], ..Default::default() };
        let c = Component { designator: "U1".into(), part: 1, part_count: 1, placement: Default::default(), symbol, lib_ref: "HUB".into(), description: String::new(), params: vec![Param { name: "Comment".into(), value: "USB2514B".into() }], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default() };
        // Upright wires from the top and bottom pins, and long level ones either side.
        let mut sheet = wires(&[(ends[0], ends[0] + mil(0, 400)), (ends[1], ends[1] + mil(0, 400)), (ends[2], ends[2] - mil(0, 400)), (ends[3], ends[3] + mil(2000, 0)), (ends[4], ends[4] - mil(2000, 0))]);
        sheet.items.push(Item { id: Id(99), origin: None, style: Default::default(), kind: Kind::Component(c.clone()) }.into());
        let Some(Kind::Component(on_sheet)) = sheet.items.last().map(|i| &i.kind) else { unreachable!() };
        let (d, k) = component_labels_in(&sheet, on_sheet);
        let (d, k, body) = (label_rect(&d), label_rect(&k.expect("a comment")), body_box(&c));
        for r in [d, k] {
            assert!(r.min.x >= body.min.x && r.max.x <= body.max.x, "over or under the body: {r:?}");
            assert!((0..200 * 25_400).contains(&(r.min.y - body.max.y).max(body.min.y - r.max.y)), "close to it: {r:?}");
        }
        assert!(text_overlaps(&sheet).is_empty(), "{:?}", text_overlaps(&sheet));
    }

    #[test]
    fn indexed_text_overlaps_match_the_single_query_scan() {
        let label = |text: &str, x| Label { at: pt(x, 0), text: text.into(), angle: 0.0, size: TEXT_H, justify: Default::default(), font: Default::default() };
        let a = label("A", -150_000);
        let row = a.rect().centre().y;
        let mut sheet = wires(&[(pt(-300_000_000, row), pt(300_000_000, row)), (pt(-500_000, row), pt(500_000, row))]);
        for (i, label) in [a, label("AB", 0), label("Away", 140_000_000)].into_iter().enumerate() {
            sheet.items.push(Item { id: Id(10 + i as u64), origin: None, style: Default::default(), kind: Kind::NetLabel(label) }.into());
        }
        let texts = sheet_texts(&sheet);
        let mut expected = Vec::new();
        for t in &texts {
            let mut seen = std::collections::BTreeSet::new();
            for hit in text_hits(&sheet, &texts, t) {
                if (!texts.iter().any(|other| other.what == hit) || t.what <= hit) && seen.insert(hit.clone()) {
                    expected.push((t.item, hit));
                }
            }
        }
        assert!(expected.iter().any(|(_, h)| h == "net label AB"));
        assert!(expected.iter().any(|(_, h)| h == "a wire"));
        let indexed: Vec<_> = text_overlaps(&sheet).into_iter().map(|(t, h, _)| (t.item, h)).collect();
        assert_eq!(indexed, expected);
    }

    #[test]
    fn junctions_find_tees_on_long_wires_and_either_side_of_the_origin() {
        const M: i64 = 254_000;
        // A wire long enough to span many grid cells, with tees part way along, one on each side
        // of zero, and one exactly on a cell edge.
        let long = (pt(-40_000 * M, 0), pt(40_000 * M, 0));
        let s = wires(&[long, (pt(-1_234 * M, 0), pt(-1_234 * M, 500 * M)), (pt(800 * M, 0), pt(800 * M, -500 * M)), (pt(SHEET_GRID_CELL * 3, 0), pt(SHEET_GRID_CELL * 3, 100 * M))]);
        let mut got = junction_points(&s);
        let mut expected = vec![pt(-1_234 * M, 0), pt(800 * M, 0), pt(SHEET_GRID_CELL * 3, 0)];
        got.sort_by_key(|p| p.x);
        expected.sort_by_key(|p| p.x);
        assert_eq!(got, expected);
        // A corner of two wires is not a junction; a third wire at the corner makes one.
        let corner = wires(&[(pt(0, 0), pt(100 * M, 0)), (pt(100 * M, 0), pt(100 * M, 100 * M))]);
        assert!(junction_points(&corner).is_empty());
        let three = wires(&[(pt(0, 0), pt(100 * M, 0)), (pt(100 * M, 0), pt(100 * M, 100 * M)), (pt(100 * M, 0), pt(200 * M, 0))]);
        assert_eq!(junction_points(&three), vec![pt(100 * M, 0)]);
    }

    #[test]
    fn buckets_meet_what_a_full_scan_meets() {
        let r = |x0: i64, y0: i64, x1: i64, y1: i64| coppercraft_geom::Rect::new(pt(x0, y0), pt(x1, y1));
        let c = SHEET_GRID_CELL;
        let boxes = vec![(1, r(0, 0, c / 2, c / 2)), (2, r(-3 * c, -3 * c, -2 * c, -2 * c)), (3, r(-100 * c, 5 * c, 100 * c, 5 * c + 2)), (4, coppercraft_geom::Rect::EMPTY)];
        let b = coppercraft_geom::RectGrid::from_entries(c, boxes.clone());
        let queries = [r(c / 4, c / 4, c, c), r(-2 * c - 5, -2 * c - 5, -c, -c), r(50 * c, 5 * c, 50 * c + 10, 5 * c + 1), r(c / 2, 0, c, c), r(-1000 * c, -1000 * c, 1000 * c, 1000 * c), r(7 * c, 7 * c, 8 * c, 8 * c)];
        for q in queries {
            for skip in 0..5 {
                let full = boxes.iter().any(|(o, x)| *o != skip && rects_meet(q, *x));
                assert_eq!(b.any_candidate(q, |id, bounds| id != skip && rects_meet(q, bounds)), full, "{q:?} skipping {skip}");
            }
        }
    }
}

#[cfg(test)]
mod port_width_tests {
    use super::Port;

    #[test]
    fn a_port_is_as_long_as_its_name_needs() {
        const MIL: i64 = 25_400;
        assert_eq!(Port::fit_width("A"), 400 * MIL);
        assert_eq!(Port::fit_width("Port1"), 600 * MIL);
        assert_eq!(Port::fit_width("SPI_CLOCK_OUT"), 1200 * MIL);
    }
}
