//! Properties of one dimension object: its points, how far its line sits, and how it writes the
//! value (unit, decimals, format, prefix, suffix, text). Every edit runs pcb.dimension.set, which
//! measures again and refuses what it could not draw.

use super::len_text;
use crate::shell::props::{Ed, Field, Of, board};
use coppercraft_model::dimension::{DimKind, Dimension};
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::pcb;
use serde_json::{Value, json};

/// The name of point `i` of a `kind` dimension with `n` points.
fn point_name(kind: DimKind, i: usize, n: usize) -> String {
    match (kind, i) {
        (DimKind::Linear | DimKind::Aligned, 0) => "Start".into(),
        (DimKind::Linear | DimKind::Aligned, _) => "End".into(),
        (DimKind::Angular, 0) | (DimKind::Radial | DimKind::Diameter | DimKind::Center, 0) => "Center".into(),
        (DimKind::Angular, i) => format!("Leg {i}"),
        (DimKind::Radial | DimKind::Diameter | DimKind::Center, _) => "Edge".into(),
        (DimKind::Leader, 0) => "Arrow Tip".into(),
        (DimKind::Leader, i) if i + 1 == n => "Text Point".into(),
        (DimKind::Leader, i) => format!("Bend {i}"),
        (DimKind::Baseline, 0) => "Base".into(),
        (DimKind::Baseline, i) => format!("Point {i}"),
        (DimKind::Datum, 0) => "Datum".into(),
        (DimKind::Ordinate, 0) => "Origin".into(),
        (DimKind::Datum | DimKind::Ordinate, i) => format!("Point {i}"),
        (DimKind::Coordinate, 0) => "Point".into(),
        (DimKind::Coordinate, _) => "Origin".into(),
    }
}

/// What `offset` means for a `kind` dimension, if it has one.
fn offset_name(kind: DimKind) -> Option<&'static str> {
    match kind {
        DimKind::Linear | DimKind::Aligned | DimKind::Baseline | DimKind::Datum | DimKind::Ordinate => Some("Offset"),
        DimKind::Angular => Some("Arc Radius"),
        DimKind::Center => Some("Arm Length"),
        _ => None,
    }
}

const UNITS: &[(&str, &str)] = &[("mm", "\"mm\""), ("cm", "\"cm\""), ("mil", "\"mil\""), ("in", "\"in\"")];
const DECIMALS: &[(&str, &str)] = &[("0", "0"), ("1", "1"), ("2", "2"), ("3", "3"), ("4", "4"), ("5", "5"), ("6", "6")];

/// The rows of a dimension.
pub(in crate::shell) fn fields(d: &Dimension, layer: &dyn Fn(pcb::Layer) -> String, mm: bool) -> Vec<Field> {
    let len = |c: Coord| len_text(c, mm);
    let mut out = vec![];
    let mut f = |section: &'static str, label: &str, prop: &str, ed: Ed, now: String| out.push(Field { section, label: label.into(), prop: prop.into(), ed, now });
    let g = "General";
    let label = d.label();
    f(g, "Value", "", Ed::Info, if label.is_empty() { "-".into() } else { label });
    f(g, "Layer", "layer", Ed::From(Of::Drawing), layer(d.layer));
    for (i, p) in d.points.iter().enumerate() {
        let name = point_name(d.kind, i, d.points.len());
        f("Location", &format!("{name} X"), &format!("p{i}x"), Ed::Len, len(p.x));
        f("Location", &format!("{name} Y"), &format!("p{i}y"), Ed::Len, len(p.y));
    }
    if matches!(d.kind, DimKind::Linear | DimKind::Baseline | DimKind::Datum | DimKind::Ordinate) {
        f("Location", "Direction", "angle", Ed::Deg, board::deg(d.angle));
    }
    if let Some(name) = offset_name(d.kind) {
        f("Location", name, "offset", Ed::Len, len(d.offset));
    }
    if d.kind == DimKind::Baseline {
        f("Location", "Step", "step", Ed::Len, len(d.step));
    }
    let g = "Shape";
    f(g, "Text Height", "text_height", Ed::Len, len(d.text_height));
    f(g, "Line Width", "line_width", Ed::Len, len(d.line_width));
    if !matches!(d.kind, DimKind::Leader | DimKind::Center) {
        if d.kind != DimKind::Angular {
            f(g, "Unit", "unit", Ed::Pick(UNITS), json!(d.unit.name()).to_string());
        }
        f(g, "Decimals", "precision", Ed::Pick(DECIMALS), d.precision.to_string());
        f(g, "Format", "format", Ed::Pick(&[("25.4", "\"plain\""), ("25.4 mm", "\"unit\""), ("25.4 (mm)", "\"brackets\"")]), json!(d.format.name()).to_string());
        f(g, "Prefix", "prefix", Ed::Text, d.prefix.clone());
        f(g, "Suffix", "suffix", Ed::Text, d.suffix.clone());
    }
    if !matches!(d.kind, DimKind::Center | DimKind::Datum | DimKind::Ordinate | DimKind::Coordinate) {
        f(g, if d.kind == DimKind::Leader { "Text" } else { "Override Text" }, "text", Ed::Text, d.text.clone());
    }
    out
}

/// The parameters of pcb.dimension.set for one row. A half of a point ("p1x") keeps the other half
/// of `points` as it is.
pub(in crate::shell) fn change(prop: &str, value: &Value, points: &[(&'static str, Point)]) -> Value {
    let half = prop.strip_prefix('p').and_then(|p| p.split_at_checked(p.len().saturating_sub(1))).and_then(|(i, axis)| Some((i.parse::<usize>().ok()?, axis)));
    match half.and_then(|(i, axis)| Some((i, axis, points.get(i)?.1))) {
        Some((i, axis, p)) => json!({"point": [i, if axis == "x" { json!([value, p.y]) } else { json!([p.x, value]) }]}),
        None => json!({prop: value}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_are_named_for_their_kind() {
        assert_eq!(point_name(DimKind::Linear, 1, 2), "End");
        assert_eq!(point_name(DimKind::Angular, 2, 3), "Leg 2");
        assert_eq!(point_name(DimKind::Leader, 1, 3), "Bend 1");
        assert_eq!(point_name(DimKind::Leader, 2, 3), "Text Point");
        assert_eq!(offset_name(DimKind::Angular), Some("Arc Radius"));
        assert_eq!(offset_name(DimKind::Radial), None);
    }
}
