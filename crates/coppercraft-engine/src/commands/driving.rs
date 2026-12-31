//! Driving dimensions: a linear dimension from a board outline edge to a part's centre. Setting
//! its value moves the part on the same side of the edge, and moving the part by hand makes the
//! dimension follow it.

use super::dim_object::{mech1, place, report, split, Look};
use super::Len;
use crate::{Command, Error, Result, Session, params};
use coppercraft_model::dimension::{DimKind, Dimension, Drive, DriveAxis};
use coppercraft_model::geom::{Coord, pt, to_mm};
use coppercraft_model::{Id, Project, Shared, pcb};
use serde::Deserialize;
use serde_json::{Value, json};

pub(super) fn all() -> Vec<&'static Command> {
    vec![&PCB_PLACE_DRIVING_DIMENSION, &PCB_DIMENSION_LIST]
}

/// Which name for the part or direction was given: one of `a` or `b`, refusing two different ones.
fn one_of(a: &Option<String>, b: &Option<String>, what: &str) -> Result<String> {
    match (a.as_deref(), b.as_deref()) {
        (Some(x), Some(y)) if !x.eq_ignore_ascii_case(y) => Err(Error::Refused(format!("give `{what}` once, not two different ones ({x} and {y})"))),
        (Some(x), _) | (_, Some(x)) => Ok(x.trim().to_string()),
        _ => Err(Error::Refused(format!("name the {what} to measure from"))),
    }
}

fn axis_of(direction: &Option<String>, axis: &Option<String>) -> Result<DriveAxis> {
    let name = one_of(direction, axis, "direction (horizontal or vertical)")?;
    DriveAxis::parse(&name).ok_or_else(|| Error::Refused(format!("direction `{name}` is not one (use horizontal or vertical)")))
}

/// The outline edge `edge` names: an index, or left/right for a horizontal dimension and
/// bottom/top for a vertical one.
fn edge_index(b: &pcb::Board, axis: DriveAxis, edge: &Value) -> Result<usize> {
    if b.outline.is_empty() {
        return Err(Error::Refused("the board has no outline (Design > Board Shape first)".into()));
    }
    let index = match edge {
        Value::Number(n) => n.as_u64().and_then(|n| usize::try_from(n).ok()),
        Value::String(s) => {
            let s = s.trim().to_ascii_lowercase();
            if let Ok(i) = s.parse::<usize>() {
                Some(i)
            } else {
                let side = match (axis, s.as_str()) {
                    (DriveAxis::Horizontal, "left" | "minx" | "low") => (true, false),
                    (DriveAxis::Horizontal, "right" | "maxx" | "high") => (true, true),
                    (DriveAxis::Vertical, "bottom" | "miny" | "low") => (false, false),
                    (DriveAxis::Vertical, "top" | "maxy" | "high") => (false, true),
                    (DriveAxis::Horizontal, "top" | "bottom") => return Err(Error::Refused(format!("the {s} edge has no horizontal distance: give a left or right edge, or use direction vertical"))),
                    (DriveAxis::Vertical, "left" | "right") => return Err(Error::Refused(format!("the {s} edge has no vertical distance: give a top or bottom edge, or use direction horizontal"))),
                    _ => return Err(Error::Refused(format!("edge `{s}` is not one (use an outline edge index, or left/right for horizontal and top/bottom for vertical)"))),
                };
                let mut chosen: Option<(Coord, usize)> = None;
                for (i, e) in b.outline.iter().enumerate() {
                    let pcb::Edge::Line { a, b } = e else { continue };
                    let at = match (axis, side.0) {
                        (DriveAxis::Horizontal, true) if a.x == b.x => a.x,
                        (DriveAxis::Vertical, false) if a.y == b.y => a.y,
                        _ => continue,
                    };
                    if chosen.is_none_or(|(c, _)| if side.1 { at > c } else { at < c }) {
                        chosen = Some((at, i));
                    }
                }
                chosen.map(|(_, i)| i)
            }
        }
        _ => None,
    };
    let Some(i) = index.filter(|&i| i < b.outline.len()) else {
        return Err(Error::Refused(format!("the outline has edges 0 to {}: pick one, or left/right/top/bottom", b.outline.len().saturating_sub(1))));
    };
    match &b.outline[i] {
        pcb::Edge::Line { a, b } if axis == DriveAxis::Horizontal && a.x == b.x => Ok(i),
        pcb::Edge::Line { a, b } if axis == DriveAxis::Vertical && a.y == b.y => Ok(i),
        pcb::Edge::Line { .. } if axis == DriveAxis::Horizontal => Err(Error::Refused(format!("outline edge {i} is not vertical: a horizontal driving dimension needs a vertical edge (pick another edge or use direction vertical)"))),
        pcb::Edge::Line { .. } => Err(Error::Refused(format!("outline edge {i} is not horizontal: a vertical driving dimension needs a horizontal edge (pick another edge or use direction horizontal)"))),
        pcb::Edge::Arc { .. } => Err(Error::Refused(format!("outline edge {i} is a round arc: pick a straight edge for a driving dimension"))),
    }
}

fn find_part<'a>(b: &'a pcb::Board, name: &str) -> Result<&'a pcb::Component> {
    b.components.iter().find(|c| c.designator.eq_ignore_ascii_case(name)).map(|c| &**c).ok_or_else(|| {
        Error::Refused(format!("no part {name} on the board (pcb.update_from_schematic places its parts, or inspect.list shows the designators)"))
    })
}

fn drive_json(out: &mut Value, d: &Dimension, designator: Option<&str>) {
    if let Some(drive) = &d.drive {
        out["driving"] = json!(true);
        out["component"] = json!(drive.component.0);
        out["part"] = json!(designator);
        out["designator"] = json!(designator);
        out["axis"] = json!(drive.axis.name());
        out["edge"] = json!(drive.edge);
    }
}

#[derive(Deserialize)]
struct PlaceDrive {
    #[serde(default)]
    board: usize,
    part: Option<String>,
    designator: Option<String>,
    direction: Option<String>,
    axis: Option<String>,
    #[serde(alias = "edge_index", alias = "segment", alias = "outline_edge")]
    edge: Value,
    offset: Option<Len>,
}

cmd!(PCB_PLACE_DRIVING_DIMENSION, "pcb.place.dimension.driving_dimension", "Driving Dimension", "Place a dimension that holds the horizontal or vertical distance from a straight board edge to a part's centre: name the `part` (or `designator`), the `direction` (horizontal or vertical) and the outline `edge` (its index, or left/right for horizontal and top/bottom for vertical). It measures the part's centre to the nearest edge line in that direction. Setting its value (pcb.dimension.set) moves the part on the same side of the edge; moving the part by hand makes the dimension show the new distance. Same label settings as pcb.place.dimension. Returns its `value`, `distance`, `axis`, `edge` and `id`.", edits: true,
    example: json!({"board": 0, "part": "R1", "direction": "horizontal", "edge": "left"}),
    run: |s, v| {
        let (a, look): (PlaceDrive, Look) = split("pcb.place.dimension.driving_dimension", v)?;
        let name = one_of(&a.part, &a.designator, "part (its designator)")?;
        let axis = axis_of(&a.direction, &a.axis)?;
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        let part = find_part(b, &name)?;
        let (component, centre, designator) = (part.id, part.placement.at, part.designator.clone());
        let edge = edge_index(b, axis, &a.edge)?;
        let drive = Drive { component, axis, edge };
        let coord = drive.edge_coord(&b.outline).map_err(Error::Refused)?;
        let distance = (axis.coord(centre) - coord).abs();
        if distance == 0 {
            return Err(Error::Refused(format!("{designator} is on that edge, so there is no distance to hold: move it inside the board first (edit.move), or pick another edge")));
        }
        let (p0, p1) = match axis {
            DriveAxis::Horizontal => (pt(coord, centre.y), centre),
            DriveAxis::Vertical => (pt(centre.x, coord), centre),
        };
        let mut d = Dimension::new(DimKind::Linear, mech1(), vec![p0, p1]);
        d.angle = if axis == DriveAxis::Horizontal { 0.0 } else { 90.0 };
        d.drive = Some(drive);
        if let Some(o) = a.offset {
            d.offset = o.0;
        }
        let mut out = place(s, a.board, d, look)?;
        out["distance"] = json!(to_mm(distance));
        out["driving"] = json!(true);
        out["component"] = json!(component.0);
        out["part"] = json!(designator.clone());
        out["designator"] = json!(designator);
        out["axis"] = json!(axis.name());
        out["edge"] = json!(edge);
        Ok(out)
    });

/// Set the distance of driving dimension `id` to `value`, moving its part on the same side of the
/// edge. Refuses a broken dimension, a locked part or another driving dimension that would break.
pub(super) fn set_value(s: &mut Session, board: usize, id: u64, d: Dimension, value: Coord) -> Result<Value> {
    if value <= 0 {
        return Err(Error::Refused("the distance must be more than 0: give a positive length such as \"10mm\"".into()));
    }
    let b = s.project.boards.get(board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {board}")))?;
    let Some(drive) = d.drive.clone() else { return Err(Error::Refused(format!("dimension {id} is not driving"))) };
    let part = b.components.iter().find(|c| c.id == drive.component).ok_or_else(|| Error::Refused("its part is gone: delete the dimension or update the PCB from the schematic".into()))?;
    let (designator, locked, centre) = (part.designator.clone(), part.locked, part.placement.at);
    if let Some(why) = d.drive_broken(b) {
        return Err(Error::Refused(format!("dimension {id} cannot move {designator}: {why}")));
    }
    if locked {
        return Err(Error::Refused(format!("{designator} is locked: unlock it first with pcb.unlock {{\"designators\": [\"{designator}\"]}}")));
    }
    let edge = drive.edge_coord(&b.outline).map_err(Error::Refused)?;
    let current = drive.axis.coord(centre);
    let side = if current >= edge { 1 } else { -1 };
    let target = edge + side * value;
    for it in &b.items {
        if it.id.0 == id {
            continue;
        }
        let pcb::Kind::Dimension(other) = &it.kind else { continue };
        let Some(od) = &other.drive else { continue };
        if od.component != drive.component || od.axis != drive.axis || other.drive_broken(b).is_some() || other.points.len() < 2 {
            continue;
        }
        let other_at = drive.axis.coord(other.points[1]);
        if (other_at - target).abs() > 1_000 {
            return Err(Error::Refused(format!("{designator} has another driving {} dimension (id {}) holding {}, so both cannot hold: delete one with edit.delete {{\"items\": [{{\"in\": \"board\", \"board\": {board}, \"id\": {}}}]}}, or move the part by hand, then set the value again", drive.axis.name(), it.id.0, other.label(), it.id.0)));
        }
    }
    let b = super::board_mut(s, board)?;
    let c = b.components.iter_mut().find(|c| c.id == drive.component).ok_or_else(|| Error::Refused(format!("no part {designator} on the board")))?;
    match drive.axis {
        DriveAxis::Horizontal => c.placement.at.x = target,
        DriveAxis::Vertical => c.placement.at.y = target,
    }
    if let Some(it) = b.items.iter_mut().find(|i| i.id.0 == id) {
        it.kind = pcb::Kind::Dimension(d);
    }
    b.sync_driving_dimensions(drive.component);
    let b = s.project.boards.get(board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {board}")))?;
    let Some(pcb::Kind::Dimension(now)) = b.items.iter().find(|i| i.id.0 == id).map(|i| &i.kind) else {
        return Err(Error::Refused(format!("no dimension {id} on board {board}")));
    };
    if let Some(p) = now.problem() {
        return Err(Error::Refused(p));
    }
    let mut out = Value::Object(report(now));
    drive_json(&mut out, now, Some(&designator));
    Ok(out)
}

fn dimension_row(id: Id, d: &Dimension, b: &pcb::Board, issue: Option<&str>) -> Value {
    let mut m = report(d);
    m.insert("id".into(), json!(id.0));
    m.insert("driving".into(), json!(d.is_driving()));
    if let Some(drive) = &d.drive {
        let part = b.components.iter().find(|c| c.id == drive.component);
        m.insert("component".into(), json!(drive.component.0));
        m.insert("part".into(), json!(part.map(|c| c.designator.clone())));
        m.insert("designator".into(), json!(part.map(|c| c.designator.clone())));
        m.insert("axis".into(), json!(drive.axis.name()));
        m.insert("edge".into(), json!(drive.edge));
        if let Some(v) = d.values().first() {
            m.insert("distance".into(), json!(to_mm(v.round() as i64)));
        }
    }
    if let Some(why) = issue {
        m.insert("problem".into(), json!(why));
    }
    Value::Object(m)
}

cmd!(PCB_DIMENSION_LIST, "pcb.dimension.list", "List Dimensions", "List a board's dimensions: each one's `id`, kind, `value`, and for a driving dimension its `part`, `axis`, `edge` and `distance`. A broken driving dimension (its part or edge is gone) or an impossible one (its part is locked, or another driving dimension cannot both hold) also has a `problem` that says what to do.", edits: false, effect: Reads,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize }
        let a: A = params("pcb.dimension.list", v)?;
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        let issues: std::collections::BTreeMap<Id, String> = b.driving_issues().into_iter().collect();
        let rows: Vec<Value> = b.items.iter().filter_map(|it| match &it.kind {
            pcb::Kind::Dimension(d) => Some(dimension_row(it.id, d, b, issues.get(&it.id).map(String::as_str))),
            _ => None,
        }).collect();
        let bad = issues.len();
        Ok(json!({"dimensions": rows, "problems": bad}))
    });

#[cfg(test)]
thread_local! {
    static SYNCS: std::cell::Cell<usize> = std::cell::Cell::new(0);
}

#[cfg(test)]
fn sync_count() -> usize {
    SYNCS.with(|c| c.get())
}

fn sync(b: &mut pcb::Board, id: Id) {
    #[cfg(test)]
    SYNCS.with(|c| c.set(c.get() + 1));
    b.sync_driving_dimensions(id);
}

/// Keep every driving dimension of a moved part showing its new distance.
pub(crate) fn after_edit(before: &Project, after: &mut Project, _result: &mut Value) {
    for b in &mut after.boards {
        let Some(old) = before.boards.iter().find(|o| o.id == b.id && !Shared::same(o, b)) else { continue };
        let mut watched: Vec<Id> = b.items.iter().filter_map(|it| match &it.kind {
            pcb::Kind::Dimension(d) => d.drive.as_ref().map(|x| x.component),
            _ => None,
        }).collect();
        watched.sort_by_key(|id| id.0);
        watched.dedup();
        for id in watched {
            let Some(before_at) = old.components.iter().find(|c| c.id == id).map(|c| c.placement.at) else { continue };
            if b.components.iter().find(|c| c.id == id).is_some_and(|c| c.placement.at != before_at) {
                sync(b, id);
            }
        }
    }
}


#[cfg(test)]
mod tests {
    use super::sync_count;
    use crate::Session;
    use coppercraft_model::dimension::DimKind;
    use coppercraft_model::geom::{mm, pt};
    use coppercraft_model::pcb::Kind;
    use serde_json::{Value, json};

    fn board() -> Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["50mm", "30mm"]})).unwrap();
        s.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": ["10mm", "15mm"], "designator": "R1"})).unwrap();
        s
    }

    fn part_id(s: &Session) -> u64 {
        s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap().id.0
    }

    fn at(s: &Session) -> (i64, i64) {
        let at = s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap().placement.at;
        (at.x, at.y)
    }

    fn dims(s: &Session) -> Vec<(u64, coppercraft_model::dimension::Dimension)> {
        s.project.boards[0].items.iter().filter_map(|i| match &i.kind {
            Kind::Dimension(d) => Some((i.id.0, d.clone())),
            _ => None,
        }).collect()
    }

    fn check(s: &Session) -> Value {
        let v = s.run("design.check", json!({"board": 0})).unwrap();
        v["checks"].as_array().unwrap().iter().find(|c| c["name"] == "dimensions").unwrap().clone()
    }

    #[test]
    fn a_driving_dimension_measures_from_an_edge_to_the_part_and_reports_it() {
        let mut s = board();
        let r = s.run("pcb.place.dimension.driving_dimension", json!({"board": 0, "part": "R1", "direction": "horizontal", "edge": "left"})).unwrap();
        assert_eq!((r["value"].as_str(), r["distance"].as_f64()), (Some("10.00 mm"), Some(10.0)), "{r}");
        assert_eq!((r["axis"].as_str(), r["part"].as_str(), r["driving"].as_bool()), (Some("horizontal"), Some("R1"), Some(true)), "{r}");
        let d = dims(&s).into_iter().next().unwrap().1;
        assert_eq!((d.kind, d.angle, d.drive.as_ref().unwrap().edge), (DimKind::Linear, 0.0, 3));

        let v = s.run("pcb.place.dimension.driving_dimension", json!({"board": 0, "designator": "R1", "direction": "vertical", "edge": 2})).unwrap();
        assert_eq!((v["value"].as_str(), v["distance"].as_f64()), (Some("15.00 mm"), Some(15.0)), "{v}");
        assert_eq!((v["axis"].as_str(), v["edge"].as_u64()), (Some("vertical"), Some(2)), "{v}");
        // Named edges and index agree; a wrong kind of edge says how to fix it.
        let e = s.run("pcb.place.dimension.driving_dimension", json!({"board": 0, "part": "R1", "direction": "horizontal", "edge": "top"})).unwrap_err().to_string();
        assert!(e.contains("left or right") || e.contains("vertical"), "{e}");
        let e = s.run("pcb.place.dimension.driving_dimension", json!({"board": 0, "part": "R9", "direction": "horizontal", "edge": 3})).unwrap_err().to_string();
        assert!(e.contains("no part R9"), "{e}");
    }

    #[test]
    fn setting_the_value_moves_the_part_on_the_same_side_and_undo_redoes_it() {
        let mut s = board();
        let id = s.run("pcb.place.dimension.driving_dimension", json!({"board": 0, "part": "R1", "direction": "horizontal", "edge": "left"})).unwrap()["id"].as_u64().unwrap();
        let r = s.run("pcb.dimension.set", json!({"board": 0, "id": id, "value": "25mm"})).unwrap();
        assert_eq!((r["value"].as_str(), at(&s).0), (Some("25.00 mm"), mm(25.0)), "{r}");
        assert_eq!(dims(&s)[0].1.points[1].x, mm(25.0), "the dimension follows its part");
        // Undo and redo take both the part and the dimension with them.
        assert!(s.undo().is_some());
        assert_eq!((at(&s).0, dims(&s)[0].1.label()), (mm(10.0), "10.00 mm".to_string()));
        assert!(s.redo().is_some());
        assert_eq!((at(&s).0, dims(&s)[0].1.label()), (mm(25.0), "25.00 mm".to_string()));
        // From the right edge the part stays on its left side: 50 - 10 = 40, not 60.
        let r2 = s.run("pcb.place.dimension.driving_dimension", json!({"board": 0, "part": "R1", "direction": "horizontal", "edge": "right"})).unwrap();
        assert_eq!((r2["value"].as_str(), r2["distance"].as_f64()), (Some("25.00 mm"), Some(25.0)), "{r2}");
        // Two fixed targets on one axis cannot both hold unless they agree: delete the first.
        s.run("edit.delete", json!({"items": [{"in": "board", "board": 0, "id": id}]})).unwrap();
        s.run("pcb.dimension.set", json!({"board": 0, "id": r2["id"], "value": "10mm"})).unwrap();
        assert_eq!(at(&s).0, mm(40.0), "still left of the right edge");
        s.run("pcb.dimension.set", json!({"board": 0, "id": r2["id"], "value": "5mm"})).unwrap();
        assert_eq!(at(&s).0, mm(45.0));
    }

    #[test]
    fn a_driving_dimension_is_saved_and_opened_and_raises_the_board_format() {
        let mut s = board();
        let mut bare = crate::session();
        bare.run("pcb.board.add", json!({"name": "P"})).unwrap();
        bare.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["50mm", "30mm"]})).unwrap();
        assert!(coppercraft_model::file::write_board(&bare.project.boards[0]).unwrap().starts_with(r#"{"format":"ccpcb 1","#));
        let plain = coppercraft_model::file::write_board(&s.project.boards[0]).unwrap();
        assert!(!plain.contains("\"drive\"") && !plain.starts_with(r#"{"format":"ccpcb 6","#), "{plain}");
        let id = s.run("pcb.place.dimension.driving_dimension", json!({"board": 0, "part": "R1", "direction": "horizontal", "edge": "left"})).unwrap()["id"].as_u64().unwrap();
        let text = coppercraft_model::file::write_board(&s.project.boards[0]).unwrap();
        assert!(text.starts_with(r#"{"format":"ccpcb 6","#) && text.contains("\"drive\""), "{text}");
        let back = coppercraft_model::file::read_board(&text).unwrap();
        assert_eq!(back.items.len(), 1);
        let dir = std::env::temp_dir().join(format!("coppercraft-driving-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        s.run("project.save", json!({"path": dir.join("d.ccprj")})).unwrap();
        let mut t = crate::session();
        t.run("project.open", json!({"path": dir.join("d.ccprj")})).unwrap();
        let r = t.run("pcb.dimension.list", json!({"board": 0})).unwrap();
        assert_eq!(r["dimensions"][0]["id"].as_u64(), Some(id), "{r}");
        assert_eq!(r["dimensions"][0]["value"], "10.00 mm");
        t.run("pcb.dimension.set", json!({"board": 0, "id": id, "value": "15mm"})).unwrap();
        assert_eq!(t.project.boards[0].components[0].placement.at.x, mm(15.0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_dimension_is_reported_and_setting_it_is_refused() {
        let mut s = board();
        let id = s.run("pcb.place.dimension.driving_dimension", json!({"board": 0, "part": "R1", "direction": "horizontal", "edge": "left"})).unwrap()["id"].as_u64().unwrap();
        let comp = part_id(&s);
        s.run("edit.delete", json!({"items": [{"in": "board", "board": 0, "id": comp}]})).unwrap();
        let list = s.run("pcb.dimension.list", json!({"board": 0})).unwrap();
        let problem = list["dimensions"][0]["problem"].as_str().unwrap().to_string();
        assert_eq!(list["problems"].as_u64(), Some(1), "{list}");
        assert!(problem.contains("part") && problem.contains("gone") && problem.contains("delete"), "{problem}");
        let c = check(&s);
        assert_eq!((c["ok"].as_bool(), c["count"].as_u64()), (Some(false), Some(1)), "{c}");
        let e = s.run("pcb.dimension.set", json!({"board": 0, "id": id, "value": "20mm"})).unwrap_err().to_string();
        assert!(e.contains("part") && e.contains("gone") && e.contains("delete"), "{e}");

        // The edge gone too: clear the outline.
        let mut s = board();
        let id = s.run("pcb.place.dimension.driving_dimension", json!({"board": 0, "part": "R1", "direction": "horizontal", "edge": "left"})).unwrap()["id"].as_u64().unwrap();
        s.project.boards[0].outline.clear();
        let list = s.run("pcb.dimension.list", json!({"board": 0})).unwrap();
        assert!(list["dimensions"][0]["problem"].as_str().unwrap().contains("no outline"), "{list}");
        assert_eq!(check(&s)["count"].as_u64(), Some(1));
        let e = s.run("pcb.dimension.set", json!({"board": 0, "id": id, "value": "20mm"})).unwrap_err().to_string();
        assert!(e.contains("outline"), "{e}");
    }

    #[test]
    fn a_locked_part_is_impossible_and_setting_the_dimension_says_to_unlock_it() {
        let mut s = board();
        let id = s.run("pcb.place.dimension.driving_dimension", json!({"board": 0, "part": "R1", "direction": "horizontal", "edge": "left"})).unwrap()["id"].as_u64().unwrap();
        s.run("pcb.lock", json!({"board": 0, "designators": ["R1"]})).unwrap();
        let list = s.run("pcb.dimension.list", json!({"board": 0})).unwrap();
        let problem = list["dimensions"][0]["problem"].as_str().unwrap().to_string();
        assert!(problem.contains("R1") && problem.contains("locked") && problem.contains("pcb.unlock"), "{problem}");
        let c = check(&s);
        assert_eq!((c["ok"].as_bool(), c["count"].as_u64()), (Some(false), Some(1)), "{c}");
        let e = s.run("pcb.dimension.set", json!({"board": 0, "id": id, "value": "20mm"})).unwrap_err().to_string();
        assert!(e.contains("R1 is locked") && e.contains("pcb.unlock"), "{e}");
        assert_eq!(at(&s).0, mm(10.0), "a refused change leaves the part where it was");
        s.run("pcb.unlock", json!({"board": 0, "designators": ["R1"]})).unwrap();
        s.run("pcb.dimension.set", json!({"board": 0, "id": id, "value": "20mm"})).unwrap();
        assert_eq!(at(&s).0, mm(20.0));
    }

    #[test]
    fn two_driving_dimensions_that_cannot_both_hold_are_reported_and_setting_is_refused() {
        let mut s = board();
        let a = s.run("pcb.place.dimension.driving_dimension", json!({"board": 0, "part": "R1", "direction": "horizontal", "edge": "left"})).unwrap()["id"].as_u64().unwrap();
        let b = s.run("pcb.place.dimension.driving_dimension", json!({"board": 0, "part": "R1", "direction": "horizontal", "edge": "right"})).unwrap()["id"].as_u64().unwrap();
        // Both hold the part where it is now; moving it to satisfy a new value would break the other.
        assert_eq!(s.run("pcb.dimension.list", json!({"board": 0})).unwrap()["problems"].as_u64(), Some(0));
        let e = s.run("pcb.dimension.set", json!({"board": 0, "id": a, "value": "12mm"})).unwrap_err().to_string();
        assert!(e.contains("cannot both hold") && e.contains("edit.delete") && e.contains(&b.to_string()), "{e}");
        assert_eq!(at(&s).0, mm(10.0), "nothing moved");
        // Make the second hold a different position, as an edited file can, so the list and check show it.
        let Some(Kind::Dimension(d)) = s.project.boards[0].items.iter_mut().find(|i| i.id.0 == b).map(|i| &mut i.kind) else { panic!("no second dimension") };
        d.points[1].x = mm(20.0);
        let list = s.run("pcb.dimension.list", json!({"board": 0})).unwrap();
        assert_eq!(list["problems"].as_u64(), Some(2), "{list}");
        for row in list["dimensions"].as_array().unwrap() {
            let why = row["problem"].as_str().unwrap();
            assert!(why.contains("both cannot hold") && why.contains("delete one"), "{why}");
        }
        let c = check(&s);
        assert_eq!((c["ok"].as_bool(), c["count"].as_u64()), (Some(false), Some(2)), "{c}");
    }

    #[test]
    fn moving_the_part_by_hand_makes_the_dimension_show_the_new_distance() {
        let mut s = board();
        let id = s.run("pcb.place.dimension.driving_dimension", json!({"board": 0, "part": "R1", "direction": "horizontal", "edge": "left"})).unwrap()["id"].as_u64().unwrap();
        let comp = part_id(&s);
        s.run("edit.move", json!({"items": [{"in": "board", "board": 0, "id": comp}], "dx": "5mm", "dy": "3mm"})).unwrap();
        assert_eq!(at(&s), (mm(15.0), mm(18.0)));
        let list = s.run("pcb.dimension.list", json!({"board": 0})).unwrap();
        assert_eq!(list["dimensions"][0]["value"], "15.00 mm", "{list}");
        assert_eq!(list["dimensions"][0]["distance"].as_f64(), Some(15.0), "{list}");
        assert_eq!(dims(&s)[0].1.points[1], pt(mm(15.0), mm(18.0)));
        // Setting the value still moves it from its new place, and the dimension measures the same.
        let r = s.run("pcb.dimension.set", json!({"board": 0, "id": id, "value": "30mm"})).unwrap();
        assert_eq!((r["value"].as_str(), at(&s).0), (Some("30.00 mm"), mm(30.0)), "{r}");
    }

    #[test]
    fn editing_a_board_without_driving_dimensions_does_not_sync_a_moved_part() {
        let mut s = board();
        let before = sync_count();
        let comp = part_id(&s);
        s.run("edit.move", json!({"items": [{"in": "board", "board": 0, "id": comp}], "dx": "1mm", "dy": 0})).unwrap();
        assert_eq!(sync_count(), before, "no driving dimension needs keeping");
        s.run("pcb.place.dimension.driving_dimension", json!({"board": 0, "part": "R1", "direction": "horizontal", "edge": "left"})).unwrap();
        s.run("edit.move", json!({"items": [{"in": "board", "board": 0, "id": comp}], "dx": "1mm", "dy": 0})).unwrap();
        assert_eq!(sync_count(), before + 1, "a driving dimension still follows its part");
    }
}
