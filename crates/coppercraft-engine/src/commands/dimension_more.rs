//! Place > Dimension: Datum and Ordinate dimensions, and Place > Coordinate. Each places one
//! dimension object (coppercraft_model::dimension) on a mechanical layer (Mechanical 1, the fab drawing's,
//! unless `layer` says otherwise): it keeps its points and draws itself from them, so moving a
//! point remeasures it. The result lists the `values` it writes and the `ids` of the object.

use super::dim_object::{mech1, place, split};
use super::{Len, P};
use crate::{Command, Error};
use coppercraft_model::dimension::{DimKind, Dimension};
use coppercraft_model::geom::pt;
use serde::Deserialize;
use serde_json::json;

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_PLACE_DATUM, &PCB_PLACE_ORDINATE, &PCB_PLACE_COORDINATE]
}

/// Measuring direction as an angle: along x (the default) or along y.
pub(super) fn axis(d: Option<&str>) -> crate::Result<f64> {
    match d.map(str::to_ascii_lowercase).as_deref() {
        None | Some("horizontal" | "x") => Ok(0.0),
        Some("vertical" | "y") => Ok(90.0),
        Some(x) => Err(Error::Refused(format!("direction `{x}` is not one (use horizontal or vertical)"))),
    }
}

#[derive(Deserialize)]
struct Many {
    #[serde(default)]
    board: usize,
    #[serde(alias = "datum", alias = "origin")]
    base: Option<P>,
    points: Vec<P>,
    direction: Option<String>,
    offset: Option<Len>,
}

/// A Datum or Ordinate dimension from the reference and the points.
fn many(id: &str, kind: DimKind, s: &mut crate::Session, v: serde_json::Value) -> crate::Result<serde_json::Value> {
    let (a, look): (Many, _) = split(id, v)?;
    if a.points.is_empty() {
        return Err(Error::Refused(if kind == DimKind::Datum { "give `points` to measure from the datum".into() } else { "give `points` to mark".into() }));
    }
    let base = a.base.as_ref().map_or(pt(0, 0), |p| p.pt());
    let mut d = Dimension::new(kind, mech1(), std::iter::once(base).chain(a.points.iter().map(|p| p.pt())).collect());
    d.angle = axis(a.direction.as_deref())?;
    if let Some(o) = a.offset {
        d.offset = o.0;
    }
    place(s, a.board, d, look)
}

cmd!(PCB_PLACE_DATUM, "pcb.place.dimension.datum_dimension", "Datum Dimension", "Measure several `points` from one `datum` point along a single dimension line: an extension line from each point, an arrowhead where it meets the line, and its distance from the datum written along the extension line (the datum reads 0). The line is `offset` from the datum (default 3 mm; up for horizontal, left for vertical, negative for the other side). `direction` is horizontal (the default) or vertical. One dimension object that remeasures when a point moves (pcb.dimension.set). Returns the `values` and its `id`.", edits: true,
    example: json!({"board": 0, "datum": [0, 0], "points": [["5mm", "2mm"], ["12mm", "4mm"], ["30mm", 0]]}),
    run: |s, v| many("pcb.place.dimension.datum_dimension", DimKind::Datum, s, v));

cmd!(PCB_PLACE_ORDINATE, "pcb.place.dimension.ordinate_dimension", "Ordinate Dimension", "Give each of `points` its x (horizontal, the default) or y (vertical) distance from `origin` (default the board origin, 0,0): a straight leader from the point out to a common line `offset` beyond the origin (default 3 mm past the furthest point, on the side away from the board), with the value at its end. No dimension line or arrows, as machinists read drawings. One dimension object that remeasures when a point moves (pcb.dimension.set). Returns the `values` and its `id`.", edits: true,
    example: json!({"board": 0, "origin": [0, 0], "points": [["5mm", "3mm"], ["20mm", "8mm"], ["30mm", "8mm"]], "direction": "horizontal"}),
    run: |s, v| many("pcb.place.dimension.ordinate_dimension", DimKind::Ordinate, s, v));

cmd!(PCB_PLACE_COORDINATE, "pcb.place.coordinate", "Coordinate", "Mark a point with its x, y position from `origin` (default the board origin, 0,0): a small cross and the coordinates beside it, in `unit` (mm, mil or in). On Mechanical 1 unless `layer` says otherwise. One dimension object that remeasures when a point moves. Returns the `value` and its `id`.", edits: true,
    example: json!({"board": 0, "at": ["12mm", "5mm"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, at: P, origin: Option<P> }
        let (a, look): (A, _) = split("pcb.place.coordinate", v)?;
        let d = Dimension::new(DimKind::Coordinate, mech1(), vec![a.at.pt(), a.origin.as_ref().map_or(pt(0, 0), |o| o.pt())]);
        place(s, a.board, d, look)
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::pcb::{Kind, Layer};
    use serde_json::json;

    fn board() -> Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s
    }

    fn dims(s: &Session) -> Vec<coppercraft_model::dimension::Dimension> {
        s.project.boards[0].items.iter().filter_map(|i| if let Kind::Dimension(d) = &i.kind { Some(d.clone()) } else { None }).collect()
    }

    #[test]
    fn datum_and_ordinate_are_objects_that_write_each_distance_and_zero_at_the_reference() {
        let mut s = board();
        let r = s.run("pcb.place.dimension.datum_dimension", json!({"board": 0, "datum": [0, 0], "points": [["12mm", "4mm"], ["5mm", "2mm"]]})).unwrap();
        assert_eq!(r["values"], json!(["0", "5.00 mm", "12.00 mm"]));
        assert_eq!(r["ids"].as_array().unwrap().len(), 1, "one object, not loose lines");
        let r = s.run("pcb.place.dimension.ordinate_dimension", json!({"board": 0, "points": [[0, "10mm"], [0, "25mm"]], "direction": "vertical", "unit": "mil", "precision": 0})).unwrap();
        assert_eq!(r["values"], json!(["0", "394 mil", "984 mil"]));
        let all = dims(&s);
        assert_eq!(all.len(), 2);
        assert!(all.iter().all(|d| d.layer == Layer::Mechanical(1) && !d.shapes().is_empty()));
        // Moving a point remeasures it.
        let id = r["id"].clone();
        s.run("pcb.dimension.set", json!({"board": 0, "id": id, "point": [1, [0, "30mm"]]})).unwrap();
        assert_eq!(dims(&s)[1].labels(), ["0", "1181 mil", "984 mil"]);
    }

    #[test]
    fn coordinate_writes_the_position() {
        let mut s = board();
        let r = s.run("pcb.place.coordinate", json!({"board": 0, "at": ["12mm", "5.5mm"]})).unwrap();
        assert_eq!(r["value"], "12.00, 5.50 mm");
        assert_eq!(dims(&s)[0].kind, coppercraft_model::dimension::DimKind::Coordinate);
        let r = s.run("pcb.place.coordinate", json!({"board": 0, "at": ["12mm", "5.5mm"], "origin": ["2mm", "0.5mm"], "unit": "mil", "precision": 0})).unwrap();
        assert_eq!(r["value"], "394, 197 mil");
        let e = s.run("pcb.place.coordinate", json!({"board": 0, "at": [0, 0], "layer": "top"})).unwrap_err().to_string();
        assert!(e.contains("mechanical"), "{e}");
    }
}
