//! Dimensions drawn on the board.

use super::board::Cx;
use super::graphic::Frame;
use super::layers::names;
use crate::import::{child_text, num, xy_list};
use crate::sexpr::Node;
use coppercraft_model::dimension::{DimFormat, DimKind, DimUnit, Dimension};
use coppercraft_model::geom::{Coord, Point, mm};
use coppercraft_model::pcb::{Item, Kind};

fn number(n: Option<&Node>, name: &str) -> Option<f64> {
    n.and_then(|n| child_text(n, name)).and_then(|v| v.parse().ok())
}

impl Cx<'_> {
    pub fn dimension(&mut self, n: &Node, frame: &Frame, who: &str) -> Option<Item> {
        let uuid = child_text(n, "uuid").unwrap_or("").to_string();
        let name = names(n).first().map(ToString::to_string)?;
        let Some(layer) = self.layer(&name) else {
            self.notes.note(&format!("dimensions on the KiCad layer {name}, which has no layer here, are left out"), who);
            return None;
        };
        let layer = frame.layer(layer);
        let points: Vec<Point> = xy_list(n).into_iter().map(|p| frame.from_board(p)).collect();
        let [a, b] = points[..] else {
            self.notes.note("a dimension with no two ends is left out", who);
            return None;
        };
        let text = n.find("gr_text");
        let label = text.and_then(|t| t.find("at")).map(|t| frame.from_board((num(t, 0), num(t, 1))));
        let kind = child_text(n, "type").unwrap_or("aligned");
        let mut d = match kind {
            "orthogonal" => Dimension { angle: frame.angle(number(Some(n), "orientation").unwrap_or(0.0) * 90.0), ..Dimension::new(DimKind::Linear, layer, vec![a, b]) },
            "radial" => Dimension { label_at: label, ..Dimension::new(DimKind::Radial, layer, vec![a, b]) },
            "leader" => Dimension::new(DimKind::Leader, layer, [Some(a), Some(b), label].into_iter().flatten().collect()),
            "center" => Dimension::new(DimKind::Center, layer, vec![a, b]),
            _ => Dimension::new(DimKind::Aligned, layer, vec![a, b]),
        };
        if matches!(kind, "aligned" | "orthogonal") {
            // KiCad measures the height to the right of the direction from the first end; a part on
            // the bottom has its own Y the other way round.
            let height = mm(number(Some(n), "height").unwrap_or(0.0));
            d.offset = if frame.place.mirror { height } else { -height };
        }
        let format = n.find("format");
        let given = |what: &str| format.and_then(|f| child_text(f, what)).unwrap_or("").to_string();
        if format.is_some() {
            (d.prefix, d.suffix) = (given("prefix"), given("suffix"));
        }
        d.unit = match given("units").as_str() {
            "0" => DimUnit::In,
            "1" => DimUnit::Mil,
            _ => DimUnit::Mm,
        };
        d.format = match given("units_format").as_str() {
            "1" => DimFormat::Unit,
            "2" => DimFormat::Brackets,
            _ => DimFormat::Plain,
        };
        // Above 5 the number of places goes with the unit.
        d.precision = match number(format, "precision").unwrap_or(4.0) as u8 {
            p @ 0..=5 => p,
            p => (p - 4).min(5),
        };
        d.text = match kind {
            "leader" => text.and_then(|t| t.arg(0)).unwrap_or("").to_string(),
            _ => given("override_value"),
        };
        let height = text.and_then(|t| t.find("effects")).and_then(|e| e.find("font")).and_then(|f| f.find("size")).map(|s| mm(num(s, 0)));
        d.text_height = height.unwrap_or(d.text_height);
        d.line_width = number(n.find("style"), "thickness").map_or(d.line_width, mm);
        if let (true, Some(label)) = (matches!(kind, "aligned" | "orthogonal"), label) && moved(&d, a, b, label) {
            let of = if who.is_empty() { text.and_then(|t| t.arg(0)).unwrap_or("") } else { who };
            self.notes.note("a dimension's text is in the middle of its line, not where it was put", of);
        }
        Some(self.item(&uuid, Kind::Dimension(d), None))
    }
}

/// Whether the text of a dimension from `a` to `b` is away from the middle of its line.
fn moved(d: &Dimension, a: Point, b: Point, label: Point) -> bool {
    let (ux, uy) = if d.kind == DimKind::Linear {
        (d.angle.to_radians().cos(), d.angle.to_radians().sin())
    } else {
        let length = a.distance(b).max(1.0);
        ((b.x - a.x) as f64 / length, (b.y - a.y) as f64 / length)
    };
    let on = |p: Point| (p.x - a.x) as f64 * ux + (p.y - a.y) as f64 * uy;
    let across = |p: Point| (p.y - a.y) as f64 * ux - (p.x - a.x) as f64 * uy;
    let near: Coord = 4 * d.text_height;
    (on(label) - on(b) / 2.0).abs() > near as f64 || (across(label) - d.offset as f64).abs() > near as f64
}
