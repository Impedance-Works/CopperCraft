//! Place > Dimension as dimension objects: Linear, Aligned, Angular, Radial, Diameter, Leader,
//! Baseline and Center each place one [`Dimension`] item on a mechanical layer (Mechanical 1 unless
//! `layer` says otherwise). It keeps the points it measures and how it writes the value, and draws
//! its lines, arrows and text from them, so moving a point (pcb.dimension.set) or the whole
//! dimension (edit.move, edit.rotate) keeps the value right. Gerber, the fab drawing and the canvas
//! draw it on its layer. Datum, Ordinate and Coordinate are objects too (commands/dimension_more.rs).

use super::board::{LayerArg, layer, push};
use super::{Len, P};
use crate::{Command, Error, Session, params};
use coppercraft_model::dimension::{DimFormat, DimKind, DimUnit, Dimension};
use coppercraft_model::geom::{Point, mm, pt, to_mm};
use coppercraft_model::pcb;
use serde::Deserialize;
use serde_json::{Map, Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_PLACE_DIMENSION, &PCB_PLACE_ALIGNED, &PCB_PLACE_ANGULAR, &PCB_PLACE_RADIAL, &PCB_PLACE_DIAMETER, &PCB_PLACE_LEADER, &PCB_PLACE_BASELINE, &PCB_PLACE_CENTER, &PCB_DIMENSION_SET]
}

/// How a dimension writes its value and where it goes; every kind takes these.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(super) struct Look {
    layer: Option<LayerArg>,
    unit: Option<String>,
    precision: Option<u8>,
    format: Option<String>,
    prefix: Option<String>,
    suffix: Option<String>,
    text_height: Option<Len>,
    line_width: Option<Len>,
    text: Option<String>,
}

const LOOK: [&str; 9] = ["layer", "unit", "precision", "format", "prefix", "suffix", "text_height", "line_width", "text"];

/// Split the params into the kind's own (parsed as `T`, unknown keys refused) and the [`Look`].
pub(super) fn split<T: serde::de::DeserializeOwned>(id: &str, v: Value) -> crate::Result<(T, Look)> {
    let mut m = match v {
        Value::Object(m) => m,
        Value::Null => Map::new(),
        _ => return Err(Error::Refused(format!("{id} takes an object of params"))),
    };
    let look: Map<String, Value> = LOOK.iter().filter_map(|k| m.remove(*k).map(|x| (k.to_string(), x))).collect();
    let look = params(id, Value::Object(look))?;
    Ok((params(id, Value::Object(m))?, look))
}

/// Apply `look` to `d`, refusing copper layers, unknown units or formats.
fn apply(s: &Session, board: usize, d: &mut Dimension, look: Look) -> crate::Result<()> {
    let b = s.project.boards.get(board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {board}")))?;
    if let Some(l) = &look.layer {
        let l = layer(b, l)?;
        if matches!(l, pcb::Layer::Copper(_) | pcb::Layer::Plane(_) | pcb::Layer::MultiLayer) {
            return Err(Error::Refused("a dimension on copper would be etched: put it on a mechanical layer (\"mechanical1\") or a silkscreen layer".into()));
        }
        d.layer = l;
    }
    if let Some(u) = look.unit {
        d.unit = DimUnit::parse(&u).ok_or_else(|| Error::Refused(format!("unit `{u}` is not one (use mm, mil or in)")))?;
    }
    if let Some(f) = look.format {
        d.format = DimFormat::parse(&f).ok_or_else(|| Error::Refused(format!("format `{f}` is not one (use plain for the number alone, unit for `25.40 mm` or brackets for `25.40 (mm)`)")))?;
    }
    if let Some(p) = look.precision {
        if p > 6 {
            return Err(Error::Refused(format!("precision {p} is more decimals than a drawing can show: give 0 to 6")));
        }
        d.precision = p;
    }
    if let Some(p) = look.prefix {
        d.prefix = p;
    }
    if let Some(x) = look.suffix {
        d.suffix = x;
    }
    if let Some(h) = look.text_height {
        d.text_height = h.0;
    }
    if let Some(w) = look.line_width {
        d.line_width = w.0;
    }
    if let Some(t) = look.text {
        d.text = t;
    }
    Ok(())
}

/// What a dimension says about itself in a result.
pub(super) fn report(d: &Dimension) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("kind".into(), json!(d.kind.name()));
    m.insert("value".into(), json!(d.label()));
    if d.kind == DimKind::Baseline {
        m.insert("values".into(), json!(d.labels()));
    }
    if matches!(d.kind, DimKind::Datum | DimKind::Ordinate) {
        m.insert("values".into(), json!(d.labels()));
    }
    if matches!(d.kind, DimKind::Datum | DimKind::Ordinate | DimKind::Coordinate) {
        return m;
    }
    if let Some(v) = d.values().first() {
        let key = match d.kind {
            DimKind::Angular => "degrees",
            DimKind::Radial => "radius_mm",
            DimKind::Diameter => "diameter_mm",
            _ => "length_mm",
        };
        m.insert(key.into(), json!(if d.kind == DimKind::Angular { *v } else { to_mm(v.round() as i64) }));
    }
    m
}

/// Place `d` after applying `look`; refuses what cannot be drawn.
pub(super) fn place(s: &mut Session, board: usize, mut d: Dimension, look: Look) -> crate::Result<Value> {
    apply(s, board, &mut d, look)?;
    if let Some(p) = d.problem() {
        return Err(Error::Refused(p));
    }
    let mut m = report(&d);
    let id = push(s, board, None, pcb::Kind::Dimension(d))?["id"].clone();
    m.insert("id".into(), id.clone());
    m.insert("ids".into(), json!([id]));
    Ok(Value::Object(m))
}

pub(super) fn mech1() -> pcb::Layer {
    pcb::Layer::Mechanical(1)
}

cmd!(PCB_PLACE_DIMENSION, "pcb.place.dimension", "Linear Dimension", "Measure from `a` to `b` and place a dimension on a mechanical layer (Mechanical 1 unless `layer` says otherwise) for the fab drawing: extension lines, a dimension line with arrowheads and the value. It is one object that keeps its points, so it measures again when they move. `direction` is \"horizontal\", \"vertical\" or \"aligned\" (along a to b; the default is horizontal or vertical when a and b line up, else aligned). `offset` moves the dimension line off the first point: up for horizontal, left for vertical, left of a-to-b for aligned (negative for the other side; default 3 mm). `unit` is mm, mil or in; `precision` the decimals; `format` plain, unit or brackets; `prefix`, `suffix` and `text` (written instead of the value) change the label. Returns the measured `value` and the dimension's `id`.", edits: true,
    example: json!({"board": 0, "a": [0, 0], "b": ["25mm", 0], "offset": "-3mm", "direction": "horizontal"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, a: P, b: P, offset: Option<Len>, direction: Option<String> }
        let (a, look): (A, Look) = split("pcb.place.dimension", v)?;
        let (p, q) = (a.a.pt(), a.b.pt());
        let d = q - p;
        let dir = a.direction.as_deref().map(str::to_ascii_lowercase);
        let angle = match dir.as_deref() {
            None if d.y == 0 => Some(0.0),
            None if d.x == 0 => Some(90.0),
            None | Some("aligned") => None,
            Some("horizontal" | "x") => Some(0.0),
            Some("vertical" | "y") => Some(90.0),
            Some(x) => return Err(Error::Refused(format!("direction `{x}` is not one (use horizontal, vertical or aligned)"))),
        };
        let mut dim = match angle {
            Some(ang) => {
                // Horizontal and vertical measure left to right and bottom to top, whatever the click order.
                let back = if ang == 0.0 { d.x < 0 } else { d.y < 0 };
                let mut dim = Dimension::new(DimKind::Linear, mech1(), if back { vec![q, p] } else { vec![p, q] });
                dim.angle = ang;
                dim
            }
            None => Dimension::new(DimKind::Aligned, mech1(), vec![p, q]),
        };
        if let Some(o) = a.offset {
            dim.offset = o.0;
        }
        place(s, a.board, dim, look)
    });

cmd!(PCB_PLACE_ALIGNED, "pcb.place.dimension.aligned_dimension", "Aligned Dimension", "Measure the straight distance from `a` to `b` with the dimension line drawn parallel to them, `offset` to the left of a-to-b (negative for the right; default 3 mm). Same label settings as pcb.place.dimension. Returns the `value` and the dimension's `id`.", edits: true,
    example: json!({"board": 0, "a": [0, 0], "b": ["30mm", "40mm"], "offset": "2mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, a: P, b: P, offset: Option<Len> }
        let (a, look): (A, Look) = split("pcb.place.dimension.aligned_dimension", v)?;
        let mut d = Dimension::new(DimKind::Aligned, mech1(), vec![a.a.pt(), a.b.pt()]);
        if let Some(o) = a.offset {
            d.offset = o.0;
        }
        place(s, a.board, d, look)
    });

cmd!(PCB_PLACE_ANGULAR, "pcb.place.dimension.angular_dimension", "Angular Dimension", "Measure the angle at `center` from the leg through `a` counter-clockwise to the leg through `b`, drawn as an arc of `radius` (default: the nearer of a and b) with arrowheads, extension lines where the legs stop short of it, and the value in degrees. On Mechanical 1 unless `layer` says otherwise. Returns the `value` and the dimension's `id`.", edits: true,
    example: json!({"board": 0, "center": [0, 0], "a": ["10mm", 0], "b": ["5mm", "5mm"], "radius": "8mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, center: P, a: P, b: P, radius: Option<Len> }
        let (a, look): (A, Look) = split("pcb.place.dimension.angular_dimension", v)?;
        let mut d = Dimension::new(DimKind::Angular, mech1(), vec![a.center.pt(), a.a.pt(), a.b.pt()]);
        if let Some(r) = a.radius {
            if r.0 < mm(0.5) {
                return Err(Error::Refused("the radius is too small to draw: give a radius of at least 0.5 mm".into()));
            }
            d.offset = r.0;
        }
        place(s, a.board, d, look)
    });

/// Radial and diameter dimensions share their params.
#[derive(Deserialize)]
struct Round {
    #[serde(default)]
    board: usize,
    center: P,
    point: P,
    at: Option<P>,
    #[serde(default)]
    diameter: bool,
}

fn round(s: &mut Session, id: &str, v: Value, diameter: bool) -> crate::Result<Value> {
    let (a, look): (Round, Look) = split(id, v)?;
    let kind = if diameter || a.diameter { DimKind::Diameter } else { DimKind::Radial };
    let mut d = Dimension::new(kind, mech1(), vec![a.center.pt(), a.point.pt()]);
    d.label_at = a.at.map(|p| p.pt());
    place(s, a.board, d, look)
}

cmd!(PCB_PLACE_RADIAL, "pcb.place.dimension.radial_dimension", "Radial Dimension", "Measure the radius of a round edge, hole or arc with its `center` and a `point` on it: a line from the center with an arrowhead at the edge, then a leader to `at` (default 3 mm further out) with the value on a short shelf, written R2.50 mm. `diameter: true` makes it a diameter dimension (as pcb.place.dimension.diameter_dimension). On Mechanical 1 unless `layer` says otherwise. Returns the `value` and the dimension's `id`.", edits: true,
    example: json!({"board": 0, "center": [0, 0], "point": ["2mm", "2mm"], "at": ["5mm", "4mm"]}),
    run: |s, v| round(s, "pcb.place.dimension.radial_dimension", v, false));

cmd!(PCB_PLACE_DIAMETER, "pcb.place.dimension.diameter_dimension", "Diameter Dimension", "Measure the diameter of a hole or round edge with its `center` and a `point` on it: a line across the whole circle with arrowheads at both edges, then a leader to `at` (default 3 mm further out) with the value, written DIA 5.00 mm. On Mechanical 1 unless `layer` says otherwise. Returns the `value` and the dimension's `id`.", edits: true,
    example: json!({"board": 0, "center": [0, 0], "point": ["1.6mm", 0]}),
    run: |s, v| round(s, "pcb.place.dimension.diameter_dimension", v, true));

cmd!(PCB_PLACE_LEADER, "pcb.place.dimension.leader_dimension", "Leader Dimension", "A note with an arrow: `points` runs from the arrow tip (the thing being pointed at) through any bends to where the `text` goes, which sits on a short shelf. On Mechanical 1 unless `layer` says otherwise. Returns the dimension's `id`.", edits: true,
    example: json!({"board": 0, "points": [[0, 0], ["4mm", "3mm"]], "text": "NO COPPER HERE"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, points: Vec<P> }
        let (a, look): (A, Look) = split("pcb.place.dimension.leader_dimension", v)?;
        let pts: Vec<Point> = a.points.iter().map(|p| p.pt()).collect();
        if pts.len() < 2 {
            return Err(Error::Refused("a leader needs at least two different points: the arrow tip, then where the text goes".into()));
        }
        place(s, a.board, Dimension::new(DimKind::Leader, mech1(), pts), look)
    });

cmd!(PCB_PLACE_BASELINE, "pcb.place.dimension.baseline_dimension", "Baseline Dimension", "Measure several `points` from one `base` point (default 0,0), each on its own dimension line, stacked so they do not overlap: the nearest point's line `offset` from the base (default 3 mm; up for horizontal, left for vertical, negative for the other side), each further one `step` further out (default 2.5 text heights). `direction` is horizontal (the default) or vertical. One object: moving a point measures again. Returns the `values` and the dimension's `id`.", edits: true,
    example: json!({"board": 0, "base": [0, 0], "points": [["10mm", 0], ["25mm", 0], ["40mm", 0]], "offset": "-3mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, base: Option<P>, points: Vec<P>, direction: Option<String>, offset: Option<Len>, step: Option<Len> }
        let (a, look): (A, Look) = split("pcb.place.dimension.baseline_dimension", v)?;
        let angle = match a.direction.as_deref().map(str::to_ascii_lowercase).as_deref() {
            None | Some("horizontal" | "x") => 0.0,
            Some("vertical" | "y") => 90.0,
            Some(x) => return Err(Error::Refused(format!("direction `{x}` is not one (use horizontal or vertical)"))),
        };
        if a.points.is_empty() {
            return Err(Error::Refused("give `points` to measure from the base".into()));
        }
        let mut pts = vec![a.base.map_or(pt(0, 0), |p| p.pt())];
        pts.extend(a.points.iter().map(|p| p.pt()));
        let mut d = Dimension::new(DimKind::Baseline, mech1(), pts);
        d.angle = angle;
        if let Some(o) = a.offset {
            d.offset = o.0;
        }
        if let Some(st) = a.step {
            d.step = st.0.abs();
        }
        place(s, a.board, d, look)
    });

cmd!(PCB_PLACE_CENTER, "pcb.place.dimension.center_dimension", "Center Dimension", "Mark the center of a hole, round edge or arc for the fab drawing: a cross at `center` with its arms reaching `size` past the edge, given by `radius` or by a `point` on it (default arms 1 mm; with neither, just the small cross). Returns the `radius_mm` and the dimension's `id`.", edits: true,
    example: json!({"board": 0, "center": ["10mm", "10mm"], "radius": "1.6mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, center: P, radius: Option<Len>, point: Option<P>, size: Option<Len> }
        let (a, look): (A, Look) = split("pcb.place.dimension.center_dimension", v)?;
        let c = a.center.pt();
        let mut pts = vec![c];
        match (a.radius, a.point) {
            (Some(r), _) if r.0 < 0 => return Err(Error::Refused("the radius must be 0 or more".into())),
            (Some(r), _) if r.0 > 0 => pts.push(c + pt(r.0, 0)),
            (None, Some(p)) if p.pt() != c => pts.push(p.pt()),
            _ => {}
        }
        let r = pts.get(1).map_or(0.0, |e| ((*e - c).x as f64).hypot((*e - c).y as f64));
        let mut d = Dimension::new(DimKind::Center, mech1(), pts);
        if let Some(sz) = a.size {
            if sz.0 <= 0 {
                return Err(Error::Refused("size must be more than 0 (how far the arms reach past the edge)".into()));
            }
            d.offset = sz.0;
        }
        let mut out = place(s, a.board, d, look)?;
        out["radius_mm"] = json!(to_mm(r.round() as i64));
        Ok(out)
    });

cmd!(PCB_DIMENSION_SET, "pcb.dimension.set", "Set Dimension Properties", "Change a placed dimension (`id`), as its Properties panel does: `points` (all of them, in the order its kind takes: two measured points; corner then the two legs; center then a point on the edge; arrow tip, bends, text point; base then the measured points), or `point` [index, [x, y]] to move one; `angle` (Linear and Baseline: 0 measures along x, 90 along y), `offset` (line offset, arc radius or arm length), `step`, `label_at` (Radial and Diameter, null for the default), and the label settings `unit`, `precision`, `format`, `prefix`, `suffix`, `text` (empty for the measured value), `text_height`, `line_width` and `layer`. On a driving dimension, `value` sets the distance from its board edge and moves the part on the same side; its points follow the part and edge. It refuses a change it could not draw, a locked part or a change that would break another driving dimension, and says what to do. Returns its new `value`.", edits: true,
    example: json!({"board": 0, "id": 1, "point": [1, ["30mm", 0]], "unit": "mil", "precision": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, id: u64, points: Option<Vec<P>>, point: Option<(usize, P)>, angle: Option<f64>, offset: Option<Len>, step: Option<Len>, #[serde(default, with = "double")] label_at: Option<Option<P>>, value: Option<Len> }
        let (a, look): (A, Look) = split("pcb.dimension.set", v)?;
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        let Some(pcb::Kind::Dimension(old)) = b.items.iter().find(|i| i.id.0 == a.id).map(|i| &i.kind) else {
            return Err(Error::Refused(format!("board item {} is not a dimension (place one with pcb.place.dimension, or pick its id from pcb.objects)", a.id)));
        };
        let mut d = old.clone();
        if d.drive.is_some() && (a.points.is_some() || a.point.is_some() || a.angle.is_some()) {
            return Err(Error::Refused(format!("dimension {} is driving, so its points follow its part and board edge: set `value` to move the part, or change only its label and line settings", a.id)));
        }
        if a.value.is_some() && d.drive.is_none() {
            return Err(Error::Refused(format!("dimension {} is not driving: `value` moves the part of a driving dimension; move its measured points with `point` or `points`, or place a driving dimension with pcb.place.dimension.driving_dimension", a.id)));
        }
        if let Some(ps) = a.points {
            d.points = ps.iter().map(|p| p.pt()).collect();
        }
        if let Some((i, p)) = a.point {
            let n = d.points.len();
            *d.points.get_mut(i).ok_or_else(|| Error::Refused(format!("the {} has points 0 to {}, not {i}", d.kind.title().to_lowercase(), n.saturating_sub(1))))? = p.pt();
        }
        if let Some(ang) = a.angle {
            if !matches!(d.kind, DimKind::Linear | DimKind::Baseline | DimKind::Datum | DimKind::Ordinate) {
                return Err(Error::Refused(format!("a {} measures along its own points: `angle` is for linear, baseline, datum and ordinate dimensions", d.kind.title().to_lowercase())));
            }
            d.angle = ang.rem_euclid(360.0);
        }
        if let Some(o) = a.offset {
            d.offset = o.0;
        }
        if let Some(st) = a.step {
            d.step = st.0.abs();
        }
        if let Some(l) = a.label_at {
            d.label_at = l.map(|p| p.pt());
        }
        apply(s, a.board, &mut d, look)?;
        if let Some(value) = a.value {
            return super::driving::set_value(s, a.board, a.id, d, value.0);
        }
        if let Some(p) = d.problem() {
            return Err(Error::Refused(p));
        }
        let m = report(&d);
        let b = super::board_mut(s, a.board)?;
        if let Some(it) = b.items.iter_mut().find(|i| i.id.0 == a.id) {
            it.kind = pcb::Kind::Dimension(d);
        }
        Ok(Value::Object(m))
    });

/// `label_at`: absent leaves it, null clears it, a point sets it.
mod double {
    use serde::{Deserialize, Deserializer};
    pub fn deserialize<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<Option<T>>, D::Error> {
        Option::<T>::deserialize(d).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::dimension::{DimKind, Dimension};
    use coppercraft_model::geom::{mm, pt};
    use coppercraft_model::pcb::{Kind, Layer};
    use serde_json::{Value, json};

    fn board() -> Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s
    }

    fn dim(s: &Session, r: &Value) -> Dimension {
        let id = r["id"].as_u64().unwrap();
        match &s.project.boards[0].items.iter().find(|i| i.id.0 == id).unwrap().kind {
            Kind::Dimension(d) => d.clone(),
            k => panic!("not a dimension: {k:?}"),
        }
    }

    fn text(d: &Dimension) -> coppercraft_model::pcb::Text {
        d.shapes().into_iter().find_map(|k| if let Kind::Text(t) = k { Some(t) } else { None }).unwrap()
    }

    #[test]
    fn a_linear_dimension_is_one_object_on_mechanical_1() {
        let mut s = board();
        let r = s.run("pcb.place.dimension", json!({"board": 0, "a": [0, 0], "b": ["25.4mm", "3mm"], "direction": "horizontal", "offset": "-4mm"})).unwrap();
        assert_eq!(r["value"], "25.40 mm", "{r:#}");
        assert_eq!(r["length_mm"], json!(25.4));
        assert_eq!(r["ids"].as_array().unwrap().len(), 1);
        assert_eq!(s.project.boards[0].items.len(), 1);
        let d = dim(&s, &r);
        assert_eq!((d.kind, d.layer, d.angle), (DimKind::Linear, Layer::Mechanical(1), 0.0));
        // Two extension lines, the dimension line, four arrowhead strokes and the label.
        let k = d.shapes();
        assert_eq!(k.len(), 8);
        let y = mm(-4.0);
        assert!(k.iter().any(|k| matches!(k, Kind::Track { a, b, .. } if a.y == y && b.y == y && (b.x - a.x).abs() == mm(25.4))));
        // Vertical in mil, clicked top first; aligned along a diagonal; layers and refusals.
        let v = s.run("pcb.place.dimension", json!({"board": 0, "a": [0, "10mm"], "b": [0, 0], "unit": "mil", "precision": 0})).unwrap();
        assert_eq!(v["value"], "394 mil");
        assert_eq!(dim(&s, &v).angle, 90.0);
        let d = s.run("pcb.place.dimension", json!({"board": 0, "a": [0, 0], "b": ["3mm", "4mm"], "layer": "mechanical13", "format": "brackets"})).unwrap();
        assert_eq!(d["value"], "5.00 (mm)");
        assert_eq!(dim(&s, &d).layer, Layer::Mechanical(13));
        let al = s.run("pcb.place.dimension.aligned_dimension", json!({"board": 0, "a": [0, 0], "b": ["6mm", "8mm"], "suffix": " MAX"})).unwrap();
        assert_eq!(al["value"], "10.00 mm MAX");
        let e = s.run("pcb.place.dimension", json!({"board": 0, "a": [0, 0], "b": ["3mm", 0], "layer": "top"})).unwrap_err().to_string();
        assert!(e.contains("mechanical"), "{e}");
        let e = s.run("pcb.place.dimension", json!({"board": 0, "a": [0, 0], "b": [0, "3mm"], "direction": "horizontal"})).unwrap_err().to_string();
        assert!(e.contains("nothing to measure"), "{e}");
        let e = s.run("pcb.place.dimension", json!({"board": 0, "a": [0, 0], "b": [0, "3mm"], "format": "fancy"})).unwrap_err().to_string();
        assert!(e.contains("brackets"), "{e}");
        let e = s.run("pcb.place.dimension", json!({"board": 0, "a": [0, 0], "b": [0, "3mm"], "colour": "red"})).unwrap_err().to_string();
        assert!(e.contains("colour"), "{e}");
    }

    #[test]
    fn moving_a_point_or_the_dimension_measures_again() {
        let mut s = board();
        let r = s.run("pcb.place.dimension", json!({"board": 0, "a": [0, 0], "b": ["10mm", 0]})).unwrap();
        let id = r["id"].as_u64().unwrap();
        let r2 = s.run("pcb.dimension.set", json!({"board": 0, "id": id, "point": [1, ["30mm", "2mm"]], "unit": "mil", "precision": 0})).unwrap();
        assert_eq!(r2["value"], "1181 mil");
        assert_eq!(text(&dim(&s, &r)).text, "1181 mil");
        // Moving it and turning it a quarter keep the length; it now measures along y.
        let items = json!([{"in": "board", "board": 0, "id": id}]);
        s.run("edit.move", json!({"items": items, "dx": "5mm", "dy": "1mm"})).unwrap();
        assert_eq!(dim(&s, &r).points[0], pt(mm(5.0), mm(1.0)));
        s.run("edit.rotate", json!({"items": items, "angle": 90, "about": [0, 0]})).unwrap();
        let d = dim(&s, &r);
        assert_eq!((d.label(), d.angle, d.points[0]), ("1181 mil".to_string(), 90.0, pt(mm(-1.0), mm(5.0))));
        // Refusals: a point that does not exist, a kind that has no angle, a change it cannot draw.
        let e = s.run("pcb.dimension.set", json!({"board": 0, "id": id, "point": [5, [0, 0]]})).unwrap_err().to_string();
        assert!(e.contains("points 0 to 1"), "{e}");
        let e = s.run("pcb.dimension.set", json!({"board": 0, "id": id, "points": [[0, 0], ["5mm", 0]]})).unwrap_err().to_string();
        assert!(e.contains("nothing to measure"), "{e}");
        assert_eq!(dim(&s, &r).label(), "1181 mil", "a refused change leaves it as it was");
        let rad = s.run("pcb.place.dimension.radial_dimension", json!({"board": 0, "center": [0, 0], "point": ["2mm", 0]})).unwrap();
        let e = s.run("pcb.dimension.set", json!({"board": 0, "id": rad["id"], "angle": 90})).unwrap_err().to_string();
        assert!(e.contains("linear, baseline, datum and ordinate"), "{e}");
        let e = s.run("pcb.dimension.set", json!({"board": 0, "id": 999, "text": "X"})).unwrap_err().to_string();
        assert!(e.contains("not a dimension"), "{e}");
    }

    #[test]
    fn angular_radial_diameter_leader_baseline_and_center() {
        let mut s = board();
        let r = s.run("pcb.place.dimension.angular_dimension", json!({"board": 0, "center": [0, 0], "a": ["10mm", 0], "b": ["7mm", "7mm"], "radius": "8mm"})).unwrap();
        assert_eq!(r["value"], "45.0 deg", "{r:#}");
        let d = dim(&s, &r);
        let arc = d.shapes().into_iter().find_map(|k| if let Kind::Arc { arc, .. } = k { Some(arc) } else { None }).unwrap();
        assert_eq!((arc.radius, arc.start.round(), arc.sweep.round()), (mm(8.0), 0.0, 45.0));
        let e = s.run("pcb.place.dimension.angular_dimension", json!({"board": 0, "center": [0, 0], "a": ["1mm", 0], "b": ["3mm", 0]})).unwrap_err().to_string();
        assert!(e.contains("same way"), "{e}");

        let r = s.run("pcb.place.dimension.radial_dimension", json!({"board": 0, "center": ["20mm", 0], "point": ["22.5mm", 0]})).unwrap();
        assert_eq!((r["value"].as_str().unwrap(), r["radius_mm"].as_f64().unwrap()), ("R2.50 mm", 2.5));
        let r = s.run("pcb.place.dimension.diameter_dimension", json!({"board": 0, "center": [0, 0], "point": [0, "1.27mm"], "unit": "mil", "precision": 0})).unwrap();
        assert_eq!(r["value"], "DIA 100 mil");
        let r = s.run("pcb.place.dimension.radial_dimension", json!({"board": 0, "center": [0, 0], "point": [0, "1.27mm"], "diameter": true})).unwrap();
        assert_eq!(dim(&s, &r).kind, DimKind::Diameter);

        let r = s.run("pcb.place.dimension.leader_dimension", json!({"board": 0, "points": [[0, 0], ["-3mm", "3mm"], ["-4mm", "3mm"]], "text": "KEEP CLEAR", "layer": "top_overlay"})).unwrap();
        let t = text(&dim(&s, &r));
        assert!(t.layer == Layer::TopOverlay && t.text == "KEEP CLEAR" && t.at.x < mm(-4.0), "{t:?}");
        let e = s.run("pcb.place.dimension.leader_dimension", json!({"board": 0, "points": [[0, 0], ["1mm", 0]]})).unwrap_err().to_string();
        assert!(e.contains("no text"), "{e}");

        let r = s.run("pcb.place.dimension.baseline_dimension", json!({"board": 0, "base": [0, 0], "points": [["25mm", 0], ["10mm", 0]], "offset": "-3mm"})).unwrap();
        assert_eq!(r["values"], json!(["10.00 mm", "25.00 mm"]));
        let ys: Vec<i64> = dim(&s, &r).shapes().into_iter().filter_map(|k| match k {
            Kind::Track { a, b, .. } if a.y == b.y && (b.x - a.x).abs() >= mm(10.0) => Some(a.y),
            _ => None,
        }).collect();
        assert!(ys.len() == 2 && ys[0] != ys[1] && ys.iter().all(|y| *y < 0), "{ys:?}");
        let e = s.run("pcb.place.dimension.baseline_dimension", json!({"board": 0, "base": [0, 0], "points": [[0, "5mm"]]})).unwrap_err().to_string();
        assert!(e.contains("level with the base"), "{e}");

        let r = s.run("pcb.place.dimension.center_dimension", json!({"board": 0, "center": ["10mm", "10mm"], "point": ["11.6mm", "10mm"]})).unwrap();
        assert_eq!(r["radius_mm"], json!(1.6));
        let c = pt(mm(10.0), mm(10.0));
        assert!(dim(&s, &r).shapes().iter().any(|k| matches!(k, Kind::Track { a, b, .. } if *a == c + pt(-mm(2.6), 0) && *b == c + pt(mm(2.6), 0))));
    }

    #[test]
    fn a_dimension_is_in_the_gerber_of_its_layer() {
        let mut s = board();
        s.run("pcb.place.dimension", json!({"board": 0, "a": [0, 0], "b": ["25mm", 0], "layer": "mechanical2"})).unwrap();
        let files = coppercraft_gerber::render(&s.project.boards[0], &coppercraft_gerber::Options::default());
        let (_, g) = files.iter().find(|(n, _)| n.contains("Mechanical_2")).expect("no Mechanical 2 Gerber");
        // Extension lines, dimension line, arrowheads and the stroked label are all draws.
        assert!(g.matches("D01*").count() > 20, "{g}");
    }
}
