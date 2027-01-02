//! Editing one vertex of a wire, bus or signal harness, or one point of a drawing shape or
//! blanket, as dragging a selected object's point grip does in Altium.

use super::{P, sheet_mut};
use crate::{Command, Error, params};
use coppercraft_model::geom::{Point, distance_to_segment, pt};
use coppercraft_model::sch;
use serde::Deserialize;
use serde_json::json;

#[derive(Clone, Copy, PartialEq)]
enum LineKind {
    Wire,
    Bus,
    Harness,
}

pub fn all() -> Vec<&'static Command> {
    vec![&SCH_WIRE_VERTEX]
}

cmd!(SCH_WIRE_VERTEX, "sch.wire.vertex", "Edit Wire Vertex", "Edit one vertex of wire, bus or harness `id`, or one point of a line, polyline, polygon, bezier or blanket, on `sheet`: move vertex `index` (or the vertex nearest `at`) `to` a point or `by` an offset, `delete` it, `split` segment `index` (from vertex `index` to the next, or the segment nearest `at`) with a new vertex at `to`, or with `segment` move segment `index` (or the one nearest `at`) `by` an offset, square to it when it is level or upright, its neighbours stretching to follow and a new corner keeping an end that moves off where it was. With nothing to do it lists the vertices. A line, polyline, polygon, bezier or blanket moves only that one point; `split`, `delete` and `segment` are for wires, buses and harnesses, and a polygon or blanket must keep three different points. Segment edits keep existing connections or refuse the move.", edits: true,
    example: json!({"sheet": 0, "id": 7, "index": 1, "to": ["1500mil", "1200mil"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] sheet: usize, id: u64, index: Option<usize>, at: Option<P>, to: Option<P>, by: Option<P>, #[serde(default)] delete: bool, #[serde(default)] split: bool, #[serde(default)] segment: bool }
        let a: A = params("sch.wire.vertex", v)?;
        let sheet = a.sheet;
        let items = &mut sheet_mut(s, sheet)?.items;
        let index = items.iter().position(|item| item.id.0 == a.id)
            .ok_or_else(|| Error::Refused(format!("no object #{} on sheet {sheet} (inspect the sheet for object ids)", a.id)))?;
        let (before, at_and_after) = items.split_at_mut(index);
        let (item, after) = at_and_after.split_first_mut().expect("found wire index");
        if let Some(mut points) = point_list(&item.kind) {
            let n = points.len();
            let list = |p: &[Point]| json!({"id": a.id, "points": p.iter().map(|q| [q.x, q.y]).collect::<Vec<_>>()});
            if n == 0 {
                return Err(Error::Refused(format!("#{} has no points to edit", a.id)));
            }
            if a.segment || a.split || a.delete {
                return Err(Error::Refused(format!("#{} is a {}; `split`, `delete` and `segment` are for wires, buses and harnesses only: move one point with `index` or `at` and `to` or `by`", a.id, item.kind.title().to_lowercase())));
            }
            let i = match (a.index, a.at) {
                (Some(i), _) if i < n => i,
                (Some(i), _) => return Err(Error::Refused(format!("#{} has {n} points (0 to {}), not {i}", a.id, n.saturating_sub(1)))),
                (None, Some(p)) => {
                    let p = p.pt();
                    (0..n).min_by(|&x, &y| points[x].distance(p).total_cmp(&points[y].distance(p))).unwrap_or(0)
                }
                (None, None) => return Ok(list(&points)),
            };
            let to = match (a.to, a.by) {
                (Some(t), _) => t.pt(),
                (None, Some(b)) => points[i] + b.pt(),
                (None, None) => return Err(Error::Refused("say where the point goes: `to` a point or `by` an offset".into())),
            };
            points[i] = to;
            if matches!(&item.kind, sch::Kind::Shape(sch::Shape::Polygon { .. }) | sch::Kind::Blanket(_)) && points.iter().collect::<std::collections::HashSet<_>>().len() < 3 {
                return Err(Error::Refused(format!("#{} would have fewer than three different points after moving that point", a.id)));
            }
            set_points(&mut item.kind, &points);
            return Ok(list(&points));
        }
        let (kind, points) = match &mut item.kind {
            sch::Kind::Wire { points, .. } => (LineKind::Wire, points),
            sch::Kind::Bus { points, .. } => (LineKind::Bus, points),
            sch::Kind::SignalHarness { points, .. } => (LineKind::Harness, points),
            _ => return Err(Error::Refused(format!("#{} is not a wire, bus, harness, line, polyline, polygon, bezier or blanket; edit.move moves a whole object and sch.resize resizes a box", a.id))),
        };
        let n = points.len();
        if n < 2 {
            return Err(Error::Refused(format!("#{} has fewer than two vertices; replace it before editing", a.id)));
        }
        let list = |p: &[Point]| json!({"id": a.id, "points": p.iter().map(|q| [q.x, q.y]).collect::<Vec<_>>()});
        // The segment `index` names, or the one nearest `at`.
        let segment = || match (a.index, a.at) {
            (Some(i), _) if i < n - 1 => Ok(i),
            (Some(i), _) => Err(Error::Refused(format!("#{} has segments 0 to {}, not {i}", a.id, n - 2))),
            (None, Some(p)) => {
                let away = |i: usize| distance_to_segment(p.pt(), points[i], points[i + 1]);
                Ok((0..n - 1).min_by(|&x, &y| away(x).total_cmp(&away(y))).unwrap_or(0))
            }
            (None, None) => Err(Error::Refused(format!("say which segment of #{}: `index` 0 to {} (from that vertex to the next) or `at` a point on it", a.id, n - 2))),
        };
        if a.segment {
            let by = a.by.ok_or_else(|| Error::Refused("say how far the segment goes: `by` an offset".into()))?.pt();
            let i = segment()?;
            let mut moved = points.clone();
            move_segment(&mut moved, i, by);
            moved.dedup();
            if changes_connections(kind, points, &moved, before.iter().chain(after.iter()).map(|i| &**i)) {
                return Err(Error::Refused("moving this segment would disconnect or join an existing junction or terminal".into()));
            }
            *points = moved;
            return Ok(list(points));
        }
        let i = match (a.index, a.at) {
            _ if a.split && !a.delete => segment()?,
            (Some(i), _) if i < n => i,
            (Some(i), _) => return Err(Error::Refused(format!("#{} has vertices 0 to {}, not {i}", a.id, n.saturating_sub(1)))),
            (None, Some(p)) => {
                let p = p.pt();
                (0..n).min_by(|&x, &y| points[x].distance(p).total_cmp(&points[y].distance(p))).unwrap_or(0)
            }
            (None, None) => return Ok(list(points)),
        };
        if a.delete {
            if n <= 2 {
                return Err(Error::Refused(format!("#{} has only two vertices; delete the whole wire instead", a.id)));
            }
            points.remove(i);
        } else if a.split {
            let to = a.to.ok_or_else(|| Error::Refused("split needs `to`: where the new vertex goes".into()))?.pt();
            points.insert(i + 1, to);
        } else {
            let to = match (a.to, a.by) {
                (Some(t), _) => t.pt(),
                (None, Some(b)) => points[i] + b.pt(),
                (None, None) => return Err(Error::Refused("say where the vertex goes: `to` a point or `by` an offset (or `delete`, `split`)".into())),
            };
            points[i] = to;
        }
        // Drop a vertex that now sits on its neighbour, so no zero-length segment is left.
        points.dedup();
        if points.len() < 2 {
            return Err(Error::Refused(format!("that would leave #{} with no length; delete it instead", a.id)));
        }
        Ok(list(points))
    });

/// The points of a line, polyline, polygon, bezier or blanket, or None for another object.
fn point_list(kind: &sch::Kind) -> Option<Vec<Point>> {
    match kind {
        sch::Kind::Shape(sch::Shape::Line { a, b, .. }) => Some(vec![*a, *b]),
        sch::Kind::Shape(sch::Shape::Polyline { points, .. } | sch::Shape::ArrowLine { points, .. } | sch::Shape::Polygon { points, .. } | sch::Shape::Bezier { points, .. }) => Some(points.clone()),
        sch::Kind::Blanket(blanket) => Some(blanket.points.clone()),
        _ => None,
    }
}

/// Put `new` into a kind [`point_list`] reads.
fn set_points(kind: &mut sch::Kind, new: &[Point]) {
    match kind {
        sch::Kind::Shape(sch::Shape::Line { a, b, .. }) => {
            if let [p, q] = new {
                (*a, *b) = (*p, *q);
            }
        }
        sch::Kind::Shape(sch::Shape::Polyline { points, .. } | sch::Shape::ArrowLine { points, .. } | sch::Shape::Polygon { points, .. } | sch::Shape::Bezier { points, .. }) => *points = new.to_vec(),
        sch::Kind::Blanket(blanket) => blanket.points = new.to_vec(),
        _ => {}
    }
}

/// Check fixed attachment points using the same geometry as netlist and harness compilation.
fn changes_connections<'a>(
    kind: LineKind, old: &[Point], moved: &[Point], items: impl Iterator<Item = &'a sch::Item>,
) -> bool {
    let touches = |at, points: &[Point]| points.windows(2)
        .any(|segment| distance_to_segment(at, segment[0], segment[1]) < 1.0);
    let changed = |at| touches(at, old) != touches(at, moved);
    let changes_end = |points: &[Point]| points.first().into_iter().chain(points.last()).any(|&at| changed(at));
    items.into_iter().any(|item| match &item.kind {
        sch::Kind::Wire { points, .. } if kind == LineKind::Wire => changes_end(points),
        sch::Kind::Bus { points, .. } if kind == LineKind::Bus => changes_end(points),
        sch::Kind::SignalHarness { points, .. } if kind == LineKind::Harness => changes_end(points),
        sch::Kind::Component(component) if kind == LineKind::Wire => component.symbol.pins.iter()
            .filter(|pin| pin.part == 0 || pin.part == component.part)
            .map(|pin| component.placement.apply(pin.hot()))
            .any(changed),
        sch::Kind::Port(port) => coppercraft_connect::port_ends(port).into_iter().any(changed),
        sch::Kind::PowerPort(port) if kind == LineKind::Wire => changed(port.at),
        sch::Kind::NetLabel(label) if kind != LineKind::Bus => changed(label.at),
        sch::Kind::Junction { at } if kind == LineKind::Wire => changed(*at),
        sch::Kind::ParameterSet(parameters) if kind == LineKind::Wire => changed(parameters.at),
        sch::Kind::HarnessConnector(connector) => match kind {
            LineKind::Wire => connector.entries.iter()
                .any(|entry| changed(coppercraft_connect::harness::entry_point(connector, entry))),
            LineKind::Harness => changed(coppercraft_connect::harness::exit_point(connector)),
            LineKind::Bus => false,
        },
        sch::Kind::SheetSymbol(symbol) => symbol.entries.iter()
            .any(|entry| changed(coppercraft_connect::entry_point(symbol, entry))),
        sch::Kind::BusEntry { a, .. } if kind == LineKind::Wire => changed(*a),
        sch::Kind::BusEntry { b, .. } if kind == LineKind::Bus => changed(*b),
        _ => false,
    })
}

/// Move segment `i` of `points` by `by`: square to it when it is level or upright, an open end
/// getting a new corner so it stays where it was (on a pin or another wire).
fn move_segment(points: &mut Vec<Point>, mut i: usize, by: Point) {
    let (a, b) = (points[i], points[i + 1]);
    let by = if a.y == b.y { pt(0, by.y) } else if a.x == b.x { pt(by.x, 0) } else { by };
    if by == pt(0, 0) {
        return;
    }
    if i + 2 == points.len() {
        points.push(b);
    }
    if i == 0 {
        points.insert(0, a);
        i = 1;
    }
    points[i] = points[i] + by;
    points[i + 1] = points[i + 1] + by;
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::geom::{mil, pt};
    use coppercraft_model::sch;
    use serde_json::json;

    #[test]
    fn a_wire_vertex_moves_splits_and_goes_without_moving_the_rest() {
        let mut s = crate::session_with(coppercraft_model::Project::default());
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        let id = s.run("sch.place.wire", json!({"sheet": 0, "points": [["1000mil", "1000mil"], ["2000mil", "1000mil"]]})).unwrap()["id"].as_u64().unwrap();
        let pts = |s: &Session| s.project.sheets[0].items.iter().find_map(|i| match &i.kind { coppercraft_model::sch::Kind::Wire { points, .. } if i.id.0 == id => Some(points.clone()), _ => None }).unwrap();
        s.run("sch.wire.vertex", json!({"sheet": 0, "id": id, "at": ["1990mil", "1010mil"], "by": ["0mil", "500mil"]})).unwrap();
        assert_eq!(pts(&s), vec![pt(mil(1000.0), mil(1000.0)), pt(mil(2000.0), mil(1500.0))]);
        s.run("sch.wire.vertex", json!({"sheet": 0, "id": id, "index": 0, "split": true, "to": ["2000mil", "1000mil"]})).unwrap();
        assert_eq!(pts(&s).len(), 3);
        s.run("sch.wire.vertex", json!({"sheet": 0, "id": id, "index": 1, "delete": true})).unwrap();
        assert_eq!(pts(&s), vec![pt(mil(1000.0), mil(1000.0)), pt(mil(2000.0), mil(1500.0))]);
        let e = s.run("sch.wire.vertex", json!({"sheet": 0, "id": id, "index": 0, "delete": true})).unwrap_err().to_string();
        assert!(e.contains("only two vertices"), "{e}");
        let e = s.run("sch.wire.vertex", json!({"sheet": 0, "id": id, "index": 0, "to": ["2000mil", "1500mil"]})).unwrap_err().to_string();
        assert!(e.contains("no length"), "{e}");
        assert_eq!(pts(&s).len(), 2, "a refused edit changes nothing");
        // A split has to say which segment (#820): by its index, or by a point near it.
        let e = s.run("sch.wire.vertex", json!({"sheet": 0, "id": id, "split": true, "to": ["1500mil", "1000mil"]})).unwrap_err().to_string();
        assert!(e.contains("`index`") && e.contains("`at`"), "{e}");
        s.run("sch.wire.vertex", json!({"sheet": 0, "id": id, "split": true, "at": ["1900mil", "1450mil"], "to": ["2000mil", "1000mil"]})).unwrap();
        assert_eq!(pts(&s), vec![pt(mil(1000.0), mil(1000.0)), pt(mil(2000.0), mil(1000.0)), pt(mil(2000.0), mil(1500.0))], "`at` near the last vertex still splits the segment it is on");
        assert_eq!(s.run("sch.wire.vertex", json!({"sheet": 0, "id": id})).unwrap()["points"].as_array().unwrap().len(), 3, "with nothing to do it lists the vertices");
    }

    #[test]
    fn a_segment_drag_keeps_a_branched_net_connected_when_refused() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        for (designator, x, y) in [("R1", "1000mil", "1000mil"), ("R2", "3000mil", "1000mil"), ("R3", "2000mil", "2000mil")] {
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [x, y], "designator": designator})).unwrap();
        }
        let trunk = s.run("sch.place.wire", json!({"sheet": 0, "points": [["800mil", "1000mil"], ["2800mil", "1000mil"]]})).unwrap();
        s.run("sch.place.wire", json!({"sheet": 0, "points": [["1800mil", "1000mil"], ["1800mil", "2000mil"]]})).unwrap();
        let before = coppercraft_connect::netlist(&s.project);
        let net = before.net_of("R1", "1").unwrap();
        assert_eq!(before.net_of("R2", "1"), Some(net));
        assert_eq!(before.net_of("R3", "1"), Some(net));

        let request = json!({"sheet": 0, "id": trunk["id"], "segment": true, "index": 0, "by": [0, "500mil"]});
        assert!(s.run("sch.wire.vertex", request).unwrap_err().to_string().contains("would disconnect"));
        let after = coppercraft_connect::netlist(&s.project);
        assert_eq!(after, before);
    }

    #[test]
    fn a_segment_drag_keeps_a_pin_joined_along_the_wires_side() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "2000mil"], "designator": "R1"})).unwrap();
        let pin = s.project.sheets[0].items.iter().find_map(|i| match &i.kind {
            sch::Kind::Component(c) => c.symbol.pins.first().map(|p| c.placement.apply(p.hot())),
            _ => None,
        }).expect("R1 has a pin");
        let wire = s.run("sch.place.wire", json!({"sheet": 0, "points": [[pin.x - mil(5.0), pin.y], [pin.x + mil(5.0), pin.y]]})).unwrap();
        let before = coppercraft_connect::netlist(&s.project);
        let request = json!({"sheet": 0, "id": wire["id"], "segment": true, "index": 0, "by": [0, "1mm"]});
        let e = s.run("sch.wire.vertex", request).unwrap_err().to_string();
        assert!(e.contains("would disconnect"), "{e}");
        assert_eq!(coppercraft_connect::netlist(&s.project), before);
    }

    #[test]
    fn a_segment_drag_does_not_join_a_separate_wire() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        let trunk = s.run("sch.place.wire", json!({"sheet": 0, "points": [["800mil", "1000mil"], ["2800mil", "1000mil"]]})).unwrap();
        s.run("sch.place.wire", json!({"sheet": 0, "points": [["1800mil", "1500mil"], ["1800mil", "2000mil"]]})).unwrap();
        let before = s.project.clone();
        let request = json!({"id": trunk["id"], "segment": true, "index": 0, "by": [0, "500mil"]});
        assert!(s.run("sch.wire.vertex", request).is_err());
        assert_eq!(s.project, before);
    }

    #[test]
    fn a_segment_drag_keeps_bus_endpoints_and_wire_directives_attached() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        let bus = s.run("sch.place.bus", json!({"sheet": 0, "points": [["500mil", "3000mil"], ["2500mil", "3000mil"]]})).unwrap();
        s.run("sch.place.bus", json!({"sheet": 0, "points": [["1500mil", "3000mil"], ["1500mil", "3500mil"]]})).unwrap();
        let wire = s.run("sch.place.wire", json!({"sheet": 0, "points": [["500mil", "1000mil"], ["2500mil", "1000mil"]]})).unwrap();
        s.run("sch.place.directives.parameter_set", json!({"sheet": 0, "at": ["1500mil", "1000mil"], "params": {"ClassName": "Inputs"}})).unwrap();
        let before = s.project.clone();
        for id in [&bus["id"], &wire["id"]] {
            let request = json!({"id": id, "segment": true, "index": 0, "by": [0, "100mil"]});
            assert!(s.run("sch.wire.vertex", request).unwrap_err().to_string().contains("would disconnect"));
            assert_eq!(s.project, before);
        }
    }

    fn place(s: &mut Session, command: &str, points: serde_json::Value) -> u64 {
        s.run(command, json!({"sheet": 0, "points": points})).unwrap()["id"].as_u64().unwrap()
    }

    fn shape_points(s: &Session, id: u64) -> Vec<coppercraft_model::geom::Point> {
        s.project.sheets[0].items.iter().find(|i| i.id.0 == id).map(|i| match &i.kind {
            sch::Kind::Shape(sch::Shape::Line { a, b, .. }) => vec![*a, *b],
            sch::Kind::Shape(sch::Shape::Polyline { points, .. } | sch::Shape::ArrowLine { points, .. } | sch::Shape::Polygon { points, .. } | sch::Shape::Bezier { points, .. }) => points.clone(),
            sch::Kind::Blanket(blanket) => blanket.points.clone(),
            _ => vec![],
        }).unwrap()
    }

    #[test]
    fn a_shape_or_blanket_point_moves_alone_and_undoes() {
        let mut s = crate::session_with(coppercraft_model::Project::default());
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        let kinds = [
            (place(&mut s, "sch.place.drawing_tools.line", json!([[0, 0], [1000, 0]])), 2),
            (place(&mut s, "sch.place.drawing_tools.line", json!([[0, 0], [1000, 0], [1000, 1000]])), 3),
            (place(&mut s, "sch.place.drawing_tools.polygon", json!([[0, 0], [1000, 0], [500, 1000]])), 3),
            (place(&mut s, "sch.place.drawing_tools.bezier", json!([[0, 0], [300, 600], [600, 600], [1000, 0]])), 4),
            (place(&mut s, "sch.place.directives.blanket", json!([[0, 0], [1000, 0], [1000, 1000], [0, 1000]])), 4),
        ];
        for (id, n) in kinds {
            let before = s.project.clone();
            let was = shape_points(&s, id);
            assert_eq!(was.len(), n);
            let to = pt(123_000, 456_000);
            s.run("sch.wire.vertex", json!({"sheet": 0, "id": id, "index": 1, "to": [to.x, to.y]})).unwrap();
            let mut want = was;
            want[1] = to;
            assert_eq!(shape_points(&s, id), want, "only point 1 of #{id} moves");
            s.undo();
            assert_eq!(s.project, before, "one undo puts the point back");
        }
    }

    #[test]
    fn a_shape_or_blanket_point_refuses_bad_moves_and_other_edits() {
        let mut s = crate::session_with(coppercraft_model::Project::default());
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        let poly = place(&mut s, "sch.place.drawing_tools.polygon", json!([[0, 0], [1000, 0], [500, 1000]]));
        let blanket = place(&mut s, "sch.place.directives.blanket", json!([[0, 0], [1000, 0], [500, 1000]]));
        let line = place(&mut s, "sch.place.drawing_tools.line", json!([[0, 0], [1000, 0]]));
        let before = s.project.clone();
        let refuse = |s: &mut Session, request: serde_json::Value, want: &str| {
            let e = s.run("sch.wire.vertex", request).unwrap_err().to_string();
            assert!(e.contains(want), "{e}");
        };
        refuse(&mut s, json!({"sheet": 0, "id": poly, "index": 3, "to": [0, 0]}), "3 points");
        refuse(&mut s, json!({"sheet": 0, "id": poly, "index": 1, "to": [0, 0]}), "fewer than three different points");
        refuse(&mut s, json!({"sheet": 0, "id": blanket, "index": 1, "to": [0, 0]}), "fewer than three different points");
        refuse(&mut s, json!({"sheet": 0, "id": poly, "split": true, "index": 0, "to": [500, 0]}), "for wires, buses and harnesses only");
        refuse(&mut s, json!({"sheet": 0, "id": blanket, "delete": true, "index": 1}), "for wires, buses and harnesses only");
        refuse(&mut s, json!({"sheet": 0, "id": line, "segment": true, "index": 0, "by": [0, 1000]}), "for wires, buses and harnesses only");
        assert_eq!(s.project, before, "a refused edit changes nothing");
    }

    #[test]
    fn a_wire_segment_moves_square_to_itself_and_its_ends_stay_put() {
        let mut s = crate::session_with(coppercraft_model::Project::default());
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        let m = |x: f64, y: f64| pt(mil(x), mil(y));
        let id = s.run("sch.place.wire", json!({"sheet": 0, "points": [["0mil", "0mil"], ["1000mil", "0mil"], ["1000mil", "1000mil"], ["2000mil", "1000mil"]]})).unwrap()["id"].as_u64().unwrap();
        let pts = |s: &Session| s.project.sheets[0].items.iter().find_map(|i| match &i.kind { coppercraft_model::sch::Kind::Wire { points, .. } if i.id.0 == id => Some(points.clone()), _ => None }).unwrap();
        // The middle (upright) segment goes sideways only; its neighbours stretch.
        s.run("sch.wire.vertex", json!({"sheet": 0, "id": id, "segment": true, "at": ["1010mil", "500mil"], "by": ["300mil", "200mil"]})).unwrap();
        assert_eq!(pts(&s), vec![m(0.0, 0.0), m(1300.0, 0.0), m(1300.0, 1000.0), m(2000.0, 1000.0)]);
        // The first (level) segment goes up; a new corner keeps the start on its pin.
        s.run("sch.wire.vertex", json!({"sheet": 0, "id": id, "segment": true, "index": 0, "by": ["50mil", "-200mil"]})).unwrap();
        assert_eq!(pts(&s), vec![m(0.0, 0.0), m(0.0, -200.0), m(1300.0, -200.0), m(1300.0, 1000.0), m(2000.0, 1000.0)]);
        let e = s.run("sch.wire.vertex", json!({"sheet": 0, "id": id, "segment": true, "index": 9, "by": ["0mil", "100mil"]})).unwrap_err().to_string();
        assert!(e.contains("segments 0 to 3"), "{e}");
    }
}
