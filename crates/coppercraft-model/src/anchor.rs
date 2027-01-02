//! The one point that says where an object is.

use crate::{pcb, sch};
use coppercraft_geom::Point;

impl pcb::Kind {
    /// Where it is, in one point: `None` for an outline without corners.
    pub fn anchor(&self) -> Option<Point> {
        match self {
            Self::Track { a, .. } | Self::Fill { a, .. } => Some(*a),
            Self::Arc { arc, .. } => Some(arc.centre),
            Self::Via(v) => Some(v.at),
            Self::Pad(p) => Some(p.at),
            Self::Region { polygon, .. } => polygon.outline.first().copied(),
            Self::Text(t) => Some(t.at),
            Self::Pour(p) => p.outline.first().copied(),
            Self::Dimension(d) => Some(d.anchor()),
        }
    }
}

impl sch::Kind {
    /// Where it is, in one point: `None` for a line without points.
    pub fn anchor(&self) -> Option<Point> {
        match self {
            Self::Component(c) => Some(c.placement.at),
            Self::Wire { points, .. } | Self::Bus { points, .. } | Self::SignalHarness { points, .. } => points.first().copied(),
            Self::BusEntry { a, .. } | Self::CompileMask { a, .. } => Some(*a),
            Self::Junction { at } | Self::NoErc { at, .. } => Some(*at),
            Self::NetLabel(l) => Some(l.at),
            Self::PowerPort(p) => Some(p.at),
            Self::Port(p) => Some(p.at),
            Self::SheetSymbol(s) => Some(s.at),
            Self::HarnessConnector(c) => Some(c.at),
            Self::Text(t) => Some(t.at),
            Self::Shape(s) => Some(s.bbox().min),
            Self::TextFrame(f) => Some(f.a),
            Self::ParameterSet(p) => Some(p.at),
            Self::Blanket(b) => b.points.first().copied(),
            Self::Image(m) => Some(m.a),
        }
    }
}
