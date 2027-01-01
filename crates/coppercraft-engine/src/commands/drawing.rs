//! Schematic drawing tools and directives: lines, rectangles, arcs, ellipses, polygons and
//! Beziers that are only drawing (no electrical meaning), text frames and notes, parameter sets
//! that give a net parameters (a net class), and compile masks that leave objects out.

use super::{Len, P, push_sch};
use crate::{Command, Error, Result, Session, params};
use coppercraft_model::geom::{Arc, Coord, Point, Rect, mil, pt};
use coppercraft_model::{Param, sch};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&LINE, &RECTANGLE, &ROUNDED_RECTANGLE, &ARC, &FULL_CIRCLE, &ELLIPSE, &POLYGON, &BEZIER, &TEXT_FRAME, &NOTE, &GRAPHIC, &PARAMETER_SET, &COMPILE_MASK]
}

fn width(w: Option<Len>) -> Result<Coord> {
    let n = w.map_or(mil(10.0), |l| l.0);
    if n <= 0 {
        return Err(Error::Refused("a drawing's `width` must be more than 0, such as \"10mil\"".into()));
    }
    Ok(n)
}

fn shape(s: &mut Session, sheet: usize, sh: sch::Shape) -> Result<Value> {
    push_sch(s, sheet, sch::Kind::Shape(sh))
}

/// Two corners that make a box with some area.
fn corners(what: &str, a: P, b: P) -> Result<(Point, Point)> {
    let (a, b) = (a.pt(), b.pt());
    if a.x == b.x || a.y == b.y {
        return Err(Error::Refused(format!("the {what}'s corners `a` and `b` must differ in both x and y (they are opposite corners)")));
    }
    Ok((a, b))
}

cmd!(LINE, "sch.place.drawing_tools.line", "Line", "Draw a line on a sheet through `points` (two or more corners). It is only drawing: a line never connects pins, use sch.place.wire for that. `width` defaults to 10mil.", edits: true,
    example: json!({"sheet": 0, "points": [["1000mil", "1000mil"], ["2000mil", "1000mil"]]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, points: Vec<P>, width: Option<Len> }
        let a: A = params("sch.place.drawing_tools.line", v)?;
        let pts: Vec<Point> = a.points.into_iter().map(P::pt).collect();
        let w = width(a.width)?;
        match pts.as_slice() {
            [] | [_] => Err(Error::Refused("a line needs two or more `points`".into())),
            [p, q] => shape(s, a.sheet, sch::Shape::Line { a: *p, b: *q, width: w }),
            _ => shape(s, a.sheet, sch::Shape::Polyline { points: pts, width: w }),
        }
    });

cmd!(RECTANGLE, "sch.place.drawing_tools.rectangle", "Rectangle", "Draw a rectangle from corner `a` to the opposite corner `b`, for example to box off part of a sheet. `filled` paints it pale blue (default false, outline only).", edits: true,
    example: json!({"sheet": 0, "a": ["1000mil", "1000mil"], "b": ["3000mil", "2000mil"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, a: P, b: P, width: Option<Len>, #[serde(default)] filled: bool }
        let a: A = params("sch.place.drawing_tools.rectangle", v)?;
        let (p, q) = corners("rectangle", a.a, a.b)?;
        shape(s, a.sheet, sch::Shape::Rect { a: p, b: q, width: width(a.width)?, filled: a.filled })
    });

cmd!(ROUNDED_RECTANGLE, "sch.place.drawing_tools.rounded_rectangle", "Rounded Rectangle", "Draw a rectangle with rounded corners from `a` to `b`. `radius` is the corner radius (default 100mil), `filled` paints it.", edits: true,
    example: json!({"sheet": 0, "a": ["1000mil", "1000mil"], "b": ["3000mil", "2000mil"], "radius": "100mil"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, a: P, b: P, radius: Option<Len>, width: Option<Len>, #[serde(default)] filled: bool }
        let a: A = params("sch.place.drawing_tools.rounded_rectangle", v)?;
        let (p, q) = corners("rounded rectangle", a.a, a.b)?;
        let r = a.radius.map_or(mil(100.0), |l| l.0);
        if r < 0 {
            return Err(Error::Refused("the rounded rectangle's `radius` cannot be negative; give 0 or a positive length such as \"100mil\"".into()));
        }
        shape(s, a.sheet, sch::Shape::RoundRect { a: p, b: q, radius: pt(r, r), width: width(a.width)?, filled: a.filled })
    });

cmd!(ARC, "sch.place.drawing_tools.arc", "Arc", "Draw an arc around `centre` with `radius`, counter-clockwise from angle `start` to `end` in degrees (0 points right, 90 up).", edits: true,
    example: json!({"sheet": 0, "centre": ["2000mil", "2000mil"], "radius": "300mil", "start": 0, "end": 180}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, centre: P, radius: Len, start: f64, end: f64, width: Option<Len> }
        let a: A = params("sch.place.drawing_tools.arc", v)?;
        if a.radius.0 <= 0 {
            return Err(Error::Refused("the arc's `radius` must be more than 0".into()));
        }
        shape(s, a.sheet, sch::Shape::Arc { arc: Arc::from_angles(a.centre.pt(), a.radius.0, a.start, a.end), width: width(a.width)? })
    });

cmd!(FULL_CIRCLE, "sch.place.drawing_tools.full_circle", "Full Circle", "Draw a circle around `centre` with `radius`. `filled` paints it.", edits: true,
    example: json!({"sheet": 0, "centre": ["2000mil", "2000mil"], "radius": "300mil"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, centre: P, radius: Len, width: Option<Len>, #[serde(default)] filled: bool }
        let a: A = params("sch.place.drawing_tools.full_circle", v)?;
        if a.radius.0 <= 0 {
            return Err(Error::Refused("the circle's `radius` must be more than 0".into()));
        }
        shape(s, a.sheet, sch::Shape::Ellipse { centre: a.centre.pt(), radius: pt(a.radius.0, a.radius.0), width: width(a.width)?, filled: a.filled })
    });

cmd!(ELLIPSE, "sch.place.drawing_tools.ellipse", "Ellipse", "Draw an ellipse around `centre`; `radius` is [across, up] (or one length for a circle). `filled` paints it.", edits: true,
    example: json!({"sheet": 0, "centre": ["2000mil", "2000mil"], "radius": ["500mil", "300mil"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum R { Both(Len, Len), One(Len) }
        #[derive(Deserialize)]
        struct A { sheet: usize, centre: P, radius: R, width: Option<Len>, #[serde(default)] filled: bool }
        let a: A = params("sch.place.drawing_tools.ellipse", v)?;
        let r = match a.radius { R::Both(x, y) => pt(x.0, y.0), R::One(l) => pt(l.0, l.0) };
        if r.x <= 0 || r.y <= 0 {
            return Err(Error::Refused("both radii of the ellipse must be more than 0".into()));
        }
        shape(s, a.sheet, sch::Shape::Ellipse { centre: a.centre.pt(), radius: r, width: width(a.width)?, filled: a.filled })
    });

cmd!(POLYGON, "sch.place.drawing_tools.polygon", "Polygon", "Draw a closed shape through `points` (three or more corners; it closes itself). Filled pale blue unless `filled` is false.", edits: true,
    example: json!({"sheet": 0, "points": [["1000mil", "1000mil"], ["1600mil", "1000mil"], ["1300mil", "1500mil"]]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, points: Vec<P>, width: Option<Len>, filled: Option<bool> }
        let a: A = params("sch.place.drawing_tools.polygon", v)?;
        if a.points.len() < 3 {
            return Err(Error::Refused(format!("a polygon needs three or more `points` (got {})", a.points.len())));
        }
        shape(s, a.sheet, sch::Shape::Polygon { points: a.points.into_iter().map(P::pt).collect(), width: width(a.width)?, filled: a.filled.unwrap_or(true) })
    });

cmd!(BEZIER, "sch.place.drawing_tools.bezier", "Bezier", "Draw a smooth curve. `points` are the start, two control points that pull the curve towards them, and the end; add three more (two controls and an end) per extra segment, so 4, 7, 10... points.", edits: true,
    example: json!({"sheet": 0, "points": [["1000mil", "1000mil"], ["1200mil", "1500mil"], ["1600mil", "500mil"], ["1800mil", "1000mil"]]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, points: Vec<P>, width: Option<Len> }
        let a: A = params("sch.place.drawing_tools.bezier", v)?;
        let n = a.points.len();
        if n < 4 || !(n - 1).is_multiple_of(3) {
            return Err(Error::Refused(format!("a Bezier takes 4, 7, 10... points (start, then two controls and an end per segment); got {n}")));
        }
        shape(s, a.sheet, sch::Shape::Bezier { points: a.points.into_iter().map(P::pt).collect(), width: width(a.width)? })
    });

#[derive(Deserialize)]
struct FrameArgs {
    sheet: usize,
    a: P,
    b: P,
    #[serde(default)]
    text: String,
    size: Option<Len>,
    border: Option<bool>,
    #[serde(default)]
    fill: bool,
    #[serde(default)]
    author: String,
    font: Option<String>,
    bold: Option<bool>,
    italic: Option<bool>,
}

fn frame(s: &mut Session, id: &str, v: Value, note: bool) -> Result<Value> {
    let a: FrameArgs = params(id, v)?;
    let (p, q) = corners(if note { "note" } else { "text frame" }, a.a, a.b)?;
    let size = a.size.map_or(coppercraft_model::sch_look::TEXT_H, |l| l.0);
    if size <= 0 {
        return Err(Error::Refused("the text `size` must be more than 0: give a positive length (the default is 1.8mm)".into()));
    }
    let f = sch::TextFrame { a: p, b: q, text: a.text, size, border: a.border.unwrap_or(true), fill: a.fill, note, author: a.author, font: super::board::font_arg(&Default::default(), a.font.as_deref(), a.bold, a.italic)?, color: None, style: Default::default() };
    let lines = coppercraft_gerber::ttf::frame_lines(&f, (q.x - p.x).abs() - 2 * (size / 3));
    let fits = (((q.y - p.y).abs() - size / 3) / (size * 3 / 2)).max(0) as usize;
    let mut out = push_sch(s, a.sheet, sch::Kind::TextFrame(f))?;
    out["lines"] = json!(lines.len());
    if lines.len() > fits {
        out["warning"] = json!(format!("only {fits} of {} lines fit; make the box taller (move corner b) or the text smaller (size)", lines.len()));
    }
    Ok(out)
}

cmd!(TEXT_FRAME, "sch.place.drawing_tools.text_frame", "Text Frame", "Place a box of text that wraps to the box width, from corner `a` to `b`. Use it for design notes that run to several lines; a blank line (\\n\\n) starts a new paragraph. `border` (default true), `fill`, `size` (text height, default 1.8mm). `font` is \"stroke\" (the schematic default) or a bundled family (Inter, JetBrains Mono, Liberation Sans), with `bold` and `italic`. The result says how many lines it took and warns when they do not fit.", edits: true,
    example: json!({"sheet": 0, "a": ["1000mil", "3000mil"], "b": ["4000mil", "2000mil"], "text": "Keep the crystal traces short and away from the switcher."}),
    run: |s, v| frame(s, "sch.place.drawing_tools.text_frame", v, false));

cmd!(NOTE, "sch.place.drawing_tools.note", "Note", "Place a note: a yellow sticky note with word-wrapped `text` from corner `a` to `b`, and an `author` at the bottom. For review comments and reminders on the sheet.", edits: true,
    example: json!({"sheet": 0, "a": ["1000mil", "3000mil"], "b": ["3000mil", "2000mil"], "text": "Check the LED current with the final supply.", "author": "Sam"}),
    run: |s, v| frame(s, "sch.place.drawing_tools.note", v, true));

cmd!(GRAPHIC, "sch.place.drawing_tools.graphic", "Image", "Place a picture on a sheet from the PNG file at `path` (relative paths are from the project folder). Give corner `a` and either the opposite corner `b`, or a `width` (default 50mm) and the height follows the picture's proportions. `keep_aspect` (default true) fits the picture inside the box without stretching it; `border` draws a frame. The picture is stored once in the project (images/<hash>.png) however often it is placed. The result has the `hash` and the pixel size.", edits: true,
    example: json!({"sheet": 0, "path": "/path/to/diagram.png", "a": ["1000mil", "1000mil"], "width": "80mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, path: std::path::PathBuf, a: P, b: Option<P>, width: Option<Len>, keep_aspect: Option<bool>, #[serde(default)] border: bool }
        let a: A = params("sch.place.drawing_tools.graphic", v)?;
        if a.width.is_some_and(|l| l.0 <= 0) {
            return Err(Error::Refused("the picture's `width` must be more than 0, such as \"50mm\"".into()));
        }
        let path = if a.path.is_relative() { s.path.as_deref().map(super::design::project_dir).unwrap_or_default().join(&a.path) } else { a.path };
        let bytes = std::fs::read(&path).map_err(|e| Error::Refused(format!("could not read {}: {e}", path.display())))?;
        let Some((w, h)) = super::frames::png_size(&bytes).filter(|&(w, h)| w > 0 && h > 0) else {
            return Err(Error::Refused(format!("{} is not a PNG image; convert the picture to PNG first", path.display())));
        };
        let p = a.a.pt();
        let q = match a.b {
            Some(b) => corners("image", a.a, b)?.1,
            None => {
                let width = a.width.map_or(mil(1968.5), |l| l.0);
                let height = (i128::from(width) * i128::from(h) + i128::from(w) / 2) / i128::from(w);
                if height > 100_000_000_000 {
                    return Err(Error::Refused("the picture is too tall at that `width`; give a smaller `width` or opposite corner `b`".into()));
                }
                p + pt(width, height as Coord)
            }
        };
        let hash = s.project.add_image(bytes);
        let mut out = push_sch(s, a.sheet, sch::Kind::Image(sch::Image { a: p, b: q, hash: hash.clone(), keep_aspect: a.keep_aspect.unwrap_or(true), border: a.border }))?;
        out["hash"] = json!(hash);
        out["pixels"] = json!([w, h]);
        Ok(out)
    });

cmd!(PARAMETER_SET, "sch.place.directives.parameter_set", "Parameter Set", "Give a net parameters: place the directive with its tip `at` a point on a wire of that net. `params` is an object of name and value; `ClassName` puts the net in that PCB net class on the next Update PCB (so class rules apply to it). `types` gives a parameter a type by name, as in {\"MaxCurrent\": \"Float\"}: String (the default), Boolean, Integer or Float. `name` is a label shown on the flag. On a bus it applies to every net in the bus's range (D0 to D7 of D[0..7]). The result names the net it landed on, or the `nets` of the bus.", edits: true,
    example: json!({"sheet": 0, "at": ["1000mil", "1000mil"], "params": {"ClassName": "Power"}}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, at: P, #[serde(default)] name: String, #[serde(default)] params: serde_json::Map<String, Value>, #[serde(default)] types: serde_json::Map<String, Value>, #[serde(default)] angle: f64 }
        let a: A = params("sch.place.directives.parameter_set", v)?;
        if a.params.is_empty() {
            return Err(Error::Refused("give the parameter set at least one parameter, e.g. \"params\": {\"ClassName\": \"Power\"}".into()));
        }
        if a.params.keys().any(|n| n.trim().is_empty()) {
            return Err(Error::Refused("a parameter needs a `name`, such as ClassName".into()));
        }
        let ps: Vec<Param> = a.params.into_iter().map(|(name, v)| Param { name, value: v.as_str().map_or_else(|| v.to_string(), str::to_string) }).collect();
        let mut set = sch::ParameterSet { at: a.at.pt(), angle: a.angle, name: a.name, params: ps, ..Default::default() };
        for (name, t) in &a.types {
            let Some(p) = set.params.iter().find(|p| p.name.eq_ignore_ascii_case(name)).cloned() else {
                return Err(Error::Refused(format!("`types` names {name}, which is not one of `params`: give it a value there")));
            };
            set.set_type(&p.name, super::netparams::param_type(&p.name, t, &p.value)?);
        }
        let mut out = push_sch(s, a.sheet, sch::Kind::ParameterSet(set))?;
        let netlist = coppercraft_connect::netlist(&s.project);
        let id = coppercraft_model::Id(out["id"].as_u64().unwrap_or(0));
        let on = touching_net(s, a.sheet, id, &netlist);
        match on {
            Some(n) => out["net"] = json!(n),
            None if super::blanket::on_blanket_edge(&s.project, a.sheet, a.at.pt()) => out["blanket"] = json!(true),
            None if let Some(nets) = netlist.bus_directives.get(&(a.sheet, id)) => {
                out["nets"] = json!(nets);
                if nets.is_empty() {
                    out["warning"] = json!("its bus names no nets yet; give the bus a net label with a range, such as D[0..7]");
                }
            }
            None => out["warning"] = json!("its tip touches no net yet; move it (edit.move) so the tip sits on a wire"),
        }
        Ok(out)
    });

/// The net a parameter set's tip lands on.
pub(super) fn touching_net(s: &Session, sheet: usize, id: coppercraft_model::Id, netlist: &coppercraft_connect::Netlist) -> Option<String> {
    let sh = s.project.sheets.get(sheet)?;
    let sch::Kind::ParameterSet(p) = &sh.items.iter().find(|i| i.id == id)?.kind else { return None };
    sh.items.iter().find_map(|i| match &i.kind {
        sch::Kind::Wire { points, .. } if points.windows(2).any(|w| coppercraft_model::geom::distance_to_segment(p.at, w[0], w[1]) < 1.0) => netlist.items.get(&(sheet, i.id)).cloned(),
        _ => None,
    })
}

cmd!(COMPILE_MASK, "sch.place.directives.compile_mask", "Compile Mask", "Draw a compile mask from corner `a` to `b`: parts, wires and labels wholly inside it are left out of the netlist, ERC and Update PCB, as if they were not there. Use it to keep an unfinished or optional circuit on the sheet without it reaching the board. The result counts what it covers.", edits: true,
    example: json!({"sheet": 0, "a": ["1000mil", "1000mil"], "b": ["3000mil", "2000mil"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, a: P, b: P }
        let a: A = params("sch.place.directives.compile_mask", v)?;
        let (p, q) = corners("compile mask", a.a, a.b)?;
        let mut out = push_sch(s, a.sheet, sch::Kind::CompileMask { a: p, b: q })?;
        let sh = &s.project.sheets[a.sheet];
        let masked = sch::masked(sh);
        let r = Rect::new(p, q);
        let names: Vec<String> = sh.items.iter().filter(|i| masked.contains(&i.id)).filter_map(|i| match &i.kind {
            sch::Kind::Component(c) if r.contains(c.placement.at) => Some(c.designator.clone()),
            _ => None,
        }).collect();
        out["masked"] = json!(masked.len());
        out["parts"] = json!(names);
        Ok(out)
    });

#[cfg(test)]
mod frame_tests {
    use coppercraft_model::sch;
    use serde_json::json;

    #[test]
    fn text_frame_style_and_corners_are_properties() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        let r = s.run("sch.place.drawing_tools.text_frame", json!({"sheet": 0, "a": ["1000mil", "1000mil"], "b": ["2000mil", "1500mil"], "text": "one two three four five six seven eight nine ten"})).unwrap();
        let id = r["id"].clone();
        s.run("sch.set_property", json!({"sheet": 0, "id": id, "props": {"align": "centre", "word_wrap": false, "border_color": "#FF8800", "fill_color": "00CC00", "x2": "3000mil"}})).unwrap();
        let sch::Kind::TextFrame(f) = &s.project.sheets[0].items[0].kind else { unreachable!() };
        assert_eq!(f.style.align, sch::FrameAlign::Centre);
        assert!(f.style.no_wrap && f.style.border_color == Some(0xFF8800) && f.style.fill_color == Some(0x00CC00));
        assert_eq!(f.b.x, 3000 * 25_400);
        assert_eq!(coppercraft_gerber::ttf::frame_lines(f, 1_000_000).len(), 1, "without wrapping the text stays on one line");
        assert!(s.run("sch.set_property", json!({"sheet": 0, "id": id, "name": "fill_color", "value": "pink"})).is_err());
    }

    #[test]
    fn a_text_frame_or_note_refuses_a_zero_size() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        for cmd in ["sch.place.drawing_tools.text_frame", "sch.place.drawing_tools.note"] {
            let e = s.run(cmd, json!({"sheet": 0, "a": ["0", "0"], "b": ["10mm", "10mm"], "text": "x", "size": 0})).unwrap_err().to_string();
            assert!(e.contains("size") && e.contains("more than 0"), "{cmd}: {e}");
        }
        assert!(s.project.sheets[0].items.is_empty(), "a refused frame is not placed");
    }

    #[test]
    fn a_parameter_set_needs_a_name() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        let e = s.run("sch.place.directives.parameter_set", json!({"sheet": 0, "at": [0, 0], "params": {" ": "x"}})).unwrap_err().to_string();
        assert!(e.contains("name"), "{e}");
        assert!(s.project.sheets[0].items.is_empty());
    }
}
