//! Import a DXF drawing onto a board layer: lines, polylines, arcs and circles, with optional
//! board outline, cutouts or keepouts from the closed shapes.

use super::areas::on_board;
use super::board::{LayerArg, layer};
use super::{Len, P, board_mut};
use crate::{Command, Error, Result, Session, params};
use coppercraft_model::geom::{Arc, Coord, Point, Polygon, mm, pt};
use coppercraft_model::{Id, pcb};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_IMPORT_DXF]
}

cmd!(PCB_IMPORT_DXF, "pcb.import.dxf", "Import DXF", "Import a DXF drawing onto board `board` (default 0) on `layer`: LINE, LWPOLYLINE, POLYLINE, ARC and CIRCLE become plain lines and arcs `width` wide (default 0.25mm) on no net. `units` is mm, cm, m, in, mil or um; left out it is the file's own unit, else mm. `scale` multiplies the drawing (default 1), and `origin` ([x, y], default 0,0) is where the DXF origin lands. `closed` makes closed shapes (closed polylines, circles, or lines and arcs joined end to end) into \"outline\" (the largest becomes the board outline and any others board cutouts), \"cutouts\" (board cutouts) or \"keepouts\" (keepout regions); default \"none\" only draws them. Open ends are listed in `open_ends` with their positions. Importing another file onto the same layer replaces what the earlier import drew, and `moved` lists the shapes that changed place.", edits: true,
    example: json!({"file": concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/dxf-import.dxf"), "board": 0, "layer": "mechanical1", "units": "mm", "scale": 1.0, "origin": [0, 0], "width": "0.2mm", "closed": "none"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A {
            file: std::path::PathBuf,
            #[serde(default)] board: usize,
            layer: LayerArg,
            units: Option<String>,
            scale: Option<f64>,
            origin: Option<P>,
            width: Option<Len>,
            #[serde(default, alias = "closed_shapes", alias = "shape", alias = "as", alias = "mode")]
            closed: Option<String>,
        }
        let a: A = params("pcb.import.dxf", v)?;
        let scale = a.scale.unwrap_or(1.0);
        if !scale.is_finite() || scale <= 0.0 {
            return Err(Error::Refused("`scale` must be a number above 0".into()));
        }
        let width = a.width.map_or(mm(0.25), |w| w.0);
        if width <= 0 {
            return Err(Error::Refused("`width` must be more than zero, e.g. \"0.25mm\"".into()));
        }
        let closed = closed_mode(a.closed.as_deref())?;
        let board = s.project.boards.get(a.board).map(|b| &**b).ok_or_else(|| Error::Refused(format!("no board {} (the project has {})", a.board, s.project.boards.len())))?;
        let l = layer(board, &a.layer)?;
        if l == pcb::Layer::MultiLayer {
            return Err(Error::Refused("a DXF drawing goes on one layer, such as mechanical1, top_silk or top, not multilayer".into()));
        }
        let path = if a.file.is_relative() { s.path.as_deref().map(super::design::project_dir).unwrap_or_default().join(&a.file) } else { a.file.clone() };
        let text = std::fs::read_to_string(&path).map_err(|e| Error::Refused(format!("could not read {}: {e}", path.display())))?;
        let drawing = parse_dxf(&text).map_err(|why| Error::Refused(format!("could not read {} as a DXF file: {why}", path.display())))?;
        let unit = match a.units.as_deref().map(str::trim).filter(|u| !u.is_empty() && !u.eq_ignore_ascii_case("auto")) {
            Some(u) => unit_by_name(u).ok_or_else(|| Error::Refused(format!("`{u}` is not a DXF unit (use mm, cm, m, in, mil or um)")))?,
            None => drawing.insunits.and_then(unit_by_code).unwrap_or(Unit { factor: 1_000_000.0, name: "mm" }),
        };
        let origin = a.origin.map_or(Point::ZERO, P::pt);
        let pieces = transform(&drawing.raw, unit.factor * scale, origin)?;
        let (loops, open_ends) = chains(&pieces);
        if closed == "outline" && loops.is_empty() {
            return Err(Error::Refused("no closed shapes in the DXF to make the board outline: join their ends, or close the polylines".into()));
        }
        if closed == "cutouts" {
            if let Some(p) = loops.iter().flat_map(|l| &l.ring).find(|p| !on_board(board, **p)) {
                return Err(Error::Refused(format!("a DXF closed shape is outside the board outline at ({:.2}mm, {:.2}mm): move it inside the outline, or import it as a keepout or drawing", p.x as f64 / 1e6, p.y as f64 / 1e6)));
            }
        }
        let (old, old_geoms) = old_import(board, l);
        let new_outline = if closed == "outline" { loops.iter().max_by(|a, b| a.area.total_cmp(&b.area)).map(|x| x.edges.clone()).unwrap_or_default() } else { Vec::new() };
        let moved = moved_shapes(&old_geoms, &pieces);
        let new_count = pieces.len() + if closed == "keepouts" { loops.len() } else { 0 };
        let new_ids: Vec<Id> = (0..new_count).map(|_| s.project.new_id()).collect();
        let mut rec = pcb::DxfImport { layer: l, file: path.to_string_lossy().into_owned(), items: Vec::new(), outline: new_outline.clone(), cutouts: Vec::new() };
        let mut ids = Vec::new();
        let mut cutouts = 0;
        let mut keepouts = 0;
        let b = board_mut(s, a.board)?;
        if let Some(old) = &old {
            b.dxf_imports.retain(|r| r.layer != l);
            if !old.outline.is_empty() && b.outline == old.outline {
                b.outline.clear();
            }
            for c in &old.cutouts {
                if let Some(k) = b.cutouts.iter().position(|x| x == c) {
                    b.cutouts.remove(k);
                }
            }
            let old_ids: HashSet<Id> = old.items.iter().copied().collect();
            b.items.retain(|i| !old_ids.contains(&i.id));
        }
        for (k, piece) in pieces.iter().enumerate() {
            let id = new_ids[k];
            let kind = match piece {
                Piece::Line { a, b } => pcb::Kind::Track { layer: l, a: *a, b: *b, width },
                Piece::Arc { arc } => pcb::Kind::Arc { layer: l, arc: *arc, width },
            };
            b.items.push(pcb::Item { id, origin: None, net: None, kind }.into());
            rec.items.push(id);
            ids.push(id.0);
        }
        match closed {
            "outline" if !new_outline.is_empty() => {
                let mut others: Vec<&Loop> = loops.iter().filter(|l| l.edges.as_slice() != new_outline.as_slice()).collect();
                others.sort_by_key(|l| l.edges.len());
                b.outline = new_outline.clone();
                for l in others {
                    b.cutouts.push(l.edges.clone());
                    rec.cutouts.push(l.edges.clone());
                    cutouts += 1;
                }
            }
            "cutouts" => {
                for l in &loops {
                    b.cutouts.push(l.edges.clone());
                    rec.cutouts.push(l.edges.clone());
                    cutouts += 1;
                }
            }
            "keepouts" => {
                let kl = if matches!(l, pcb::Layer::Copper(_)) { l } else { pcb::Layer::KeepOut };
                for (k, l) in loops.iter().enumerate() {
                    let id = new_ids[pieces.len() + k];
                    b.items.push(pcb::Item { id, origin: None, net: None, kind: pcb::Kind::Region { layer: kl, polygon: Polygon::new(l.ring.clone()), kind: pcb::RegionKind::KeepOut } }.into());
                    rec.items.push(id);
                    ids.push(id.0);
                    keepouts += 1;
                }
            }
            _ => {}
        }
        if !rec.items.is_empty() || !rec.outline.is_empty() || !rec.cutouts.is_empty() {
            b.dxf_imports.push(rec);
        }
        let layer_json = super::pour_manage::layer_arg(b, l);
        let outline_edges = new_outline.len();
        let open_ends: Vec<Value> = open_ends.iter().map(|p| json!([p.x, p.y])).collect();
        let (open_end_count, moved_count) = (open_ends.len(), moved.len());
        let counts = json!({
            "lines": drawing.counts.lines, "polylines": drawing.counts.polylines,
            "arcs": drawing.counts.arcs, "circles": drawing.counts.circles,
        });
        let mut out = json!({
            "file": path, "board": a.board, "layer": layer_json, "units": unit.name, "scale": scale,
            "origin": [origin.x, origin.y], "ids": ids, "counts": counts, "shapes": pieces.len(),
            "open_ends": open_ends, "open_ends_count": open_end_count, "moved": moved,
            "moved_count": moved_count, "removed": old.as_ref().map_or(0, |o| o.items.len()),
            "cutouts": cutouts, "keepouts": keepouts,
        });
        out["lines"] = json!(drawing.counts.lines);
        out["polylines"] = json!(drawing.counts.polylines);
        out["arcs"] = json!(drawing.counts.arcs);
        out["circles"] = json!(drawing.counts.circles);
        if closed == "outline" && outline_edges > 0 {
            out["outline_edges"] = json!(outline_edges);
        }
        Ok(out)
    });

#[derive(Default, Clone, Copy)]
struct Counts {
    lines: u32,
    polylines: u32,
    arcs: u32,
    circles: u32,
}

#[derive(Clone, Copy)]
struct Unit {
    factor: f64,
    name: &'static str,
}

fn unit_by_name(s: &str) -> Option<Unit> {
    let name = s.trim().to_ascii_lowercase();
    let (factor, shown) = match name.as_str() {
        "mm" | "millimeter" | "millimeters" | "millimetre" | "millimetres" => (1e6, "mm"),
        "cm" | "centimeter" | "centimeters" => (1e7, "cm"),
        "m" | "meter" | "meters" | "metre" | "metres" => (1e9, "m"),
        "in" | "inch" | "inches" => (25_400_000.0, "in"),
        "mil" | "mils" => (25_400.0, "mil"),
        "um" | "micron" | "microns" => (1_000.0, "um"),
        "nm" | "nanometer" | "nanometers" => (1.0, "nm"),
        "ft" | "foot" | "feet" => (304_800_000.0, "ft"),
        _ => return None,
    };
    Some(Unit { factor, name: shown })
}

fn unit_by_code(code: i32) -> Option<Unit> {
    let u = match code {
        1 => Unit { factor: 25_400_000.0, name: "in" },
        2 => Unit { factor: 304_800_000.0, name: "ft" },
        3 => Unit { factor: 1_609_344_000_000.0, name: "mi" },
        4 => Unit { factor: 1_000_000.0, name: "mm" },
        5 => Unit { factor: 10_000_000.0, name: "cm" },
        6 => Unit { factor: 1_000_000_000.0, name: "m" },
        7 => Unit { factor: 1_000_000_000_000.0, name: "km" },
        8 => Unit { factor: 25.4, name: "uin" },
        9 => Unit { factor: 25_400.0, name: "mil" },
        10 => Unit { factor: 914_400_000.0, name: "yd" },
        11 => Unit { factor: 0.1, name: "angstrom" },
        12 => Unit { factor: 1.0, name: "nm" },
        13 => Unit { factor: 1_000.0, name: "um" },
        14 => Unit { factor: 100_000_000.0, name: "dm" },
        15 => Unit { factor: 10_000_000_000.0, name: "dam" },
        16 => Unit { factor: 100_000_000_000.0, name: "hm" },
        21 => Unit { factor: 304_800_609.6, name: "ft-us" },
        22 => Unit { factor: 25_400_050.8, name: "in-us" },
        23 => Unit { factor: 914_401_828.8, name: "yd-us" },
        24 => Unit { factor: 1_609_347_218_688.0, name: "mi-us" },
        _ => return None,
    };
    Some(u)
}

fn closed_mode(s: Option<&str>) -> Result<&'static str> {
    let raw = s.unwrap_or("none").trim().to_ascii_lowercase().replace([' ', '_', '-'], "");
    match raw.as_str() {
        "" | "none" | "keep" | "draw" | "lines" => Ok("none"),
        "outline" | "boardoutline" | "board" => Ok("outline"),
        "cutout" | "cutouts" | "boardcutout" | "boardcutouts" => Ok("cutouts"),
        "keepout" | "keepouts" => Ok("keepouts"),
        other => Err(Error::Refused(format!("`{other}` is not a way to use closed shapes (use none, outline, cutouts or keepouts)"))),
    }
}

enum Raw {
    Line { a: (f64, f64), b: (f64, f64) },
    Arc { centre: (f64, f64), radius: f64, start: f64, sweep: f64 },
}

struct Drawing {
    raw: Vec<Raw>,
    counts: Counts,
    insunits: Option<i32>,
}

fn parse_dxf(text: &str) -> std::result::Result<Drawing, String> {
    let pairs = read_pairs(text)?;
    let insunits = insunits(&pairs);
    let (start, end) = section_entities(&pairs).or_else(|| {
        pairs.iter().any(|(c, v)| *c == 0 && is_entity(v)).then_some((0, pairs.len()))
    }).ok_or_else(|| "it has no ENTITIES section".to_string())?;
    let (raw, counts) = parse_entities(&pairs, start, end)?;
    Ok(Drawing { raw, counts, insunits })
}

fn read_pairs(text: &str) -> std::result::Result<Vec<(i32, String)>, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines: Vec<&str> = text.lines().collect();
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    if lines.is_empty() {
        return Err("it is empty".into());
    }
    if !lines.len().is_multiple_of(2) {
        return Err(format!("it has {} lines, not group code and value pairs", lines.len()));
    }
    let mut out = Vec::with_capacity(lines.len() / 2);
    for (k, pair) in lines.chunks_exact(2).enumerate() {
        let code = pair[0].trim().parse::<i32>().map_err(|_| format!("line {} is not a DXF group code (`{}`)", k * 2 + 1, pair[0].trim()))?;
        out.push((code, pair[1].trim().to_string()));
    }
    Ok(out)
}

fn insunits(pairs: &[(i32, String)]) -> Option<i32> {
    let mut i = 0;
    while i < pairs.len() {
        if pairs[i].0 == 9 && pairs[i].1.eq_ignore_ascii_case("$INSUNITS") {
            for (code, value) in pairs.iter().skip(i + 1).take_while(|(c, _)| *c != 9 && *c != 0) {
                if *code == 70 {
                    return value.trim().parse().ok();
                }
            }
        }
        i += 1;
    }
    None
}

fn section_entities(pairs: &[(i32, String)]) -> Option<(usize, usize)> {
    for (i, w) in pairs.windows(2).enumerate() {
        if w[0].0 == 0 && w[0].1.eq_ignore_ascii_case("SECTION") && w[1].0 == 2 && w[1].1.eq_ignore_ascii_case("ENTITIES") {
            let start = i + 2;
            let end = (start..pairs.len()).find(|&j| pairs[j].0 == 0 && pairs[j].1.eq_ignore_ascii_case("ENDSEC")).unwrap_or(pairs.len());
            return Some((start, end));
        }
    }
    None
}

fn is_entity(v: &str) -> bool {
    matches!(v.trim().to_ascii_uppercase().as_str(), "LINE" | "LWPOLYLINE" | "POLYLINE" | "ARC" | "CIRCLE")
}

fn parse_entities(pairs: &[(i32, String)], start: usize, end: usize) -> std::result::Result<(Vec<Raw>, Counts), String> {
    let (mut raw, mut counts) = (vec![], Counts::default());
    let mut i = start;
    while i < end {
        if pairs[i].0 != 0 {
            i += 1;
            continue;
        }
        let kind = pairs[i].1.trim().to_ascii_uppercase();
        let next = (i + 1..end).find(|&j| pairs[j].0 == 0).unwrap_or(end);
        let f = &pairs[i + 1..next];
        match kind.as_str() {
            "LINE" => {
                counts.lines += 1;
                raw.push(Raw::Line { a: xy(f, 10, 20)?, b: xy(f, 11, 21)? });
                i = next;
            }
            "ARC" => {
                counts.arcs += 1;
                raw.push(parse_arc(f)?);
                i = next;
            }
            "CIRCLE" => {
                counts.circles += 1;
                raw.push(Raw::Arc { centre: xy(f, 10, 20)?, radius: need(f, 40)?, start: 0.0, sweep: 360.0 });
                i = next;
            }
            "LWPOLYLINE" => {
                counts.polylines += 1;
                let closed = flag(f, 70)? & 1 != 0;
                let verts = lw_vertices(f)?;
                add_polyline(&verts, closed, &mut raw);
                i = next;
            }
            "POLYLINE" => {
                counts.polylines += 1;
                let closed = flag(f, 70)? & 1 != 0;
                let mut verts = vec![];
                i = next;
                while i < end {
                    if pairs[i].0 != 0 {
                        i += 1;
                        continue;
                    }
                    let k = pairs[i].1.trim().to_ascii_uppercase();
                    let j = (i + 1..end).find(|&x| pairs[x].0 == 0).unwrap_or(end);
                    match k.as_str() {
                        "VERTEX" => {
                            let vf = &pairs[i + 1..j];
                            verts.push((need(vf, 10)?, need(vf, 20)?, opt(vf, 42)?.unwrap_or(0.0)));
                            i = j;
                        }
                        "SEQEND" => {
                            i = j;
                            break;
                        }
                        _ => break,
                    }
                }
                add_polyline(&verts, closed, &mut raw);
            }
            _ => i = next,
        }
    }
    Ok((raw, counts))
}

fn parse_arc(f: &[(i32, String)]) -> std::result::Result<Raw, String> {
    let (start, end) = (need(f, 50)?, need(f, 51)?);
    let mut sweep = (end - start).rem_euclid(360.0);
    if sweep.min(360.0 - sweep) < 1e-6 {
        sweep = 360.0;
    }
    Ok(Raw::Arc { centre: xy(f, 10, 20)?, radius: need(f, 40)?, start, sweep })
}

fn add_polyline(verts: &[(f64, f64, f64)], closed: bool, raw: &mut Vec<Raw>) {
    let n = verts.len();
    if n < 2 {
        return;
    }
    for (i, &(x1, y1, bulge)) in verts.iter().enumerate() {
        let next = if i + 1 < n {
            i + 1
        } else if closed {
            0
        } else {
            break;
        };
        let (x2, y2, _) = verts[next];
        if (x1 - x2).abs() < 1e-12 && (y1 - y2).abs() < 1e-12 {
            continue;
        }
        if bulge.abs() < 1e-12 {
            raw.push(Raw::Line { a: (x1, y1), b: (x2, y2) });
        } else if let Some(arc) = bulge_arc((x1, y1), (x2, y2), bulge) {
            raw.push(arc);
        }
    }
}

fn bulge_arc(p1: (f64, f64), p2: (f64, f64), b: f64) -> Option<Raw> {
    let (dx, dy) = (p2.0 - p1.0, p2.1 - p1.1);
    let d = dx.hypot(dy);
    if d < 1e-12 || b.abs() < 1e-12 {
        return None;
    }
    let h = (d / 2.0) * (1.0 - b * b) / (2.0 * b);
    let (nx, ny) = (-dy / d, dx / d);
    let c = ((p1.0 + p2.0) / 2.0 + nx * h, (p1.1 + p2.1) / 2.0 + ny * h);
    let radius = (p1.0 - c.0).hypot(p1.1 - c.1);
    let start = (p1.1 - c.1).atan2(p1.0 - c.0).to_degrees().rem_euclid(360.0);
    let sweep = (4.0 * b.atan()).to_degrees();
    Some(Raw::Arc { centre: c, radius, start, sweep })
}

fn need(f: &[(i32, String)], code: i32) -> std::result::Result<f64, String> {
    opt(f, code)?.ok_or_else(|| format!("an entity is missing group code {code}"))
}

fn opt(f: &[(i32, String)], code: i32) -> std::result::Result<Option<f64>, String> {
    let Some(value) = f.iter().find(|(c, _)| *c == code).map(|(_, v)| v) else { return Ok(None) };
    let n: f64 = value.trim().parse().map_err(|_| format!("group code {code} has `{value}`, not a number"))?;
    if !n.is_finite() {
        return Err(format!("group code {code} has `{value}`, not a finite number"));
    }
    Ok(Some(n))
}

fn flag(f: &[(i32, String)], code: i32) -> std::result::Result<i32, String> {
    let Some(value) = f.iter().find(|(c, _)| *c == code).map(|(_, v)| v) else { return Ok(0) };
    value.trim().parse::<i32>().map_err(|_| format!("group code {code} has `{value}`, not a whole number"))
}

fn xy(f: &[(i32, String)], x: i32, y: i32) -> std::result::Result<(f64, f64), String> {
    Ok((need(f, x)?, need(f, y)?))
}

fn lw_vertices(f: &[(i32, String)]) -> std::result::Result<Vec<(f64, f64, f64)>, String> {
    let mut out: Vec<(f64, f64, f64)> = vec![];
    let mut current: Option<(f64, f64, f64)> = None;
    for (code, value) in f {
        match *code {
            10 => {
                if let Some(v) = current.take() {
                    out.push(v);
                }
                let x = value.trim().parse::<f64>().map_err(|_| format!("group code 10 has `{value}`, not a number"))?;
                current = Some((x, 0.0, 0.0));
            }
            20 => if let Some(v) = current.as_mut() {
                v.1 = value.trim().parse::<f64>().map_err(|_| format!("group code 20 has `{value}`, not a number"))?;
            },
            42 => if let Some(v) = current.as_mut() {
                v.2 = value.trim().parse::<f64>().map_err(|_| format!("group code 42 has `{value}`, not a number"))?;
            },
            _ => {}
        }
    }
    if let Some(v) = current {
        out.push(v);
    }
    if out.iter().any(|(x, y, b)| !x.is_finite() || !y.is_finite() || !b.is_finite()) {
        return Err("a LWPOLYLINE vertex is not a finite number".into());
    }
    Ok(out)
}

#[derive(Clone)]
enum Piece {
    Line { a: Point, b: Point },
    Arc { arc: Arc },
}

impl Piece {
    fn start(&self) -> Point {
        match self {
            Piece::Line { a, .. } => *a,
            Piece::Arc { arc } => arc.start_point(),
        }
    }
    fn end(&self) -> Point {
        match self {
            Piece::Line { b, .. } => *b,
            Piece::Arc { arc } => arc.end_point(),
        }
    }
    fn edge(&self) -> pcb::Edge {
        match self {
            Piece::Line { a, b } => pcb::Edge::Line { a: *a, b: *b },
            Piece::Arc { arc } => pcb::Edge::Arc { arc: *arc },
        }
    }
    fn reversed_edge(&self) -> pcb::Edge {
        match self {
            Piece::Line { a, b } => pcb::Edge::Line { a: *b, b: *a },
            Piece::Arc { arc } => pcb::Edge::Arc { arc: Arc { start: arc.end_angle(), sweep: -arc.sweep, ..*arc } },
        }
    }
    fn is_circle(&self) -> bool {
        matches!(self, Piece::Arc { arc } if arc.is_circle())
    }
}

fn transform(raw: &[Raw], factor: f64, origin: Point) -> Result<Vec<Piece>> {
    let mut out = vec![];
    for r in raw {
        match r {
            Raw::Line { a, b } => {
                let p = at(*a, factor, origin)?;
                let q = at(*b, factor, origin)?;
                if p != q {
                    out.push(Piece::Line { a: p, b: q });
                }
            }
            Raw::Arc { centre, radius, start, sweep } => {
                let c = at(*centre, factor, origin)?;
                let r = len(*radius, factor)?;
                let arc = Arc { centre: c, radius: r, start: *start, sweep: *sweep };
                if r > 0 && sweep.abs() > 1e-9 && (arc.is_circle() || arc.start_point() != arc.end_point()) {
                    out.push(Piece::Arc { arc });
                }
            }
        }
    }
    Ok(out)
}

fn at(p: (f64, f64), factor: f64, origin: Point) -> Result<Point> {
    let (x, y) = (p.0 * factor, p.1 * factor);
    if !x.is_finite() || !y.is_finite() || x.abs() > 1e11 || y.abs() > 1e11 {
        return Err(Error::Refused(format!("the DXF point ({}, {}) is too far away (100 m at most); check `units` and `scale`", p.0, p.1)));
    }
    Ok(origin + pt(x.round() as Coord, y.round() as Coord))
}

fn len(v: f64, factor: f64) -> Result<Coord> {
    let n = v * factor;
    if !n.is_finite() || n.abs() > 1e11 {
        return Err(Error::Refused(format!("the DXF size {v} is too large; check `units` and `scale`")));
    }
    Ok(n.round() as Coord)
}

struct Loop {
    edges: Vec<pcb::Edge>,
    ring: Vec<Point>,
    area: f64,
}

fn near(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() <= 5_000 && (a.y - b.y).abs() <= 5_000
}

fn edge_start(e: &pcb::Edge) -> Point {
    match e {
        pcb::Edge::Line { a, .. } => *a,
        pcb::Edge::Arc { arc } => arc.start_point(),
    }
}

fn edge_end(e: &pcb::Edge) -> Point {
    match e {
        pcb::Edge::Line { b, .. } => *b,
        pcb::Edge::Arc { arc } => arc.end_point(),
    }
}

fn set_start(e: &mut pcb::Edge, p: Point) {
    if let pcb::Edge::Line { a, .. } = e {
        *a = p;
    }
}

fn set_end(e: &mut pcb::Edge, p: Point) {
    if let pcb::Edge::Line { b, .. } = e {
        *b = p;
    }
}

fn find_unused(pieces: &[Piece], used: &[bool], at: Point) -> Option<usize> {
    pieces.iter().enumerate().find_map(|(j, q)| (!used[j] && !q.is_circle() && (near(q.start(), at) || near(q.end(), at))).then_some(j))
}

fn chains(pieces: &[Piece]) -> (Vec<Loop>, Vec<Point>) {
    let mut loops = vec![];
    let mut open = vec![];
    let mut used = vec![false; pieces.len()];
    for (i, piece) in pieces.iter().enumerate() {
        if used[i] {
            continue;
        }
        used[i] = true;
        if let Piece::Arc { arc } = piece && arc.is_circle() {
            let ring = edges_ring(&[pcb::Edge::Arc { arc: *arc }]);
            if ring.len() >= 3 {
                let area = coppercraft_model::geom::ring_area(&ring).abs();
                if area >= 1.0 {
                    loops.push(Loop { edges: vec![pcb::Edge::Arc { arc: *arc }], ring, area });
                }
            }
            continue;
        }
        let mut chain = vec![piece.edge()];
        loop {
            let end = chain.last().map_or(Point::ZERO, edge_end);
            let Some(j) = find_unused(pieces, &used, end) else { break };
            used[j] = true;
            let q = &pieces[j];
            let mut e = if near(q.start(), end) { q.edge() } else { q.reversed_edge() };
            set_start(&mut e, end);
            chain.push(e);
        }
        loop {
            let start = chain.first().map_or(Point::ZERO, edge_start);
            let Some(j) = find_unused(pieces, &used, start) else { break };
            used[j] = true;
            let q = &pieces[j];
            let mut e = if near(q.end(), start) { q.edge() } else { q.reversed_edge() };
            set_end(&mut e, start);
            chain.insert(0, e);
        }
        let first = chain.first().map_or(Point::ZERO, edge_start);
        let last = chain.last().map_or(Point::ZERO, edge_end);
        if near(first, last) {
            if let Some(e) = chain.last_mut() {
                set_end(e, first);
            }
            let ring = edges_ring(&chain);
            if ring.len() >= 3 {
                let area = coppercraft_model::geom::ring_area(&ring).abs();
                if area >= 1.0 {
                    loops.push(Loop { edges: chain, ring, area });
                }
            }
        } else {
            open.push(first);
            open.push(last);
        }
    }
    (loops, open)
}

fn edges_ring(edges: &[pcb::Edge]) -> Vec<Point> {
    let mut ring: Vec<Point> = vec![];
    for e in edges {
        match e {
            pcb::Edge::Line { a, .. } => {
                if ring.last() != Some(a) {
                    ring.push(*a);
                }
            }
            pcb::Edge::Arc { arc } => {
                let mut pts = arc.flatten(10_000);
                if let Some(last) = ring.last().copied() && pts.first().is_some_and(|p| near(last, *p)) {
                    pts.remove(0);
                }
                for p in pts {
                    if ring.last() != Some(&p) {
                        ring.push(p);
                    }
                }
            }
        }
    }
    while let (Some(first), Some(last)) = (ring.first(), ring.last()) {
        if ring.len() > 1 && near(*first, *last) {
            ring.pop();
        } else {
            break;
        }
    }
    ring
}

#[derive(Clone, PartialEq)]
enum Geom {
    Line { a: Point, b: Point },
    Arc { arc: Arc },
}

impl Geom {
    fn of_piece(p: &Piece) -> Geom {
        match p {
            Piece::Line { a, b } => Geom::Line { a: *a, b: *b },
            Piece::Arc { arc } => Geom::Arc { arc: *arc },
        }
    }
    fn of_kind(k: &pcb::Kind) -> Option<Geom> {
        match k {
            pcb::Kind::Track { a, b, .. } => Some(Geom::Line { a: *a, b: *b }),
            pcb::Kind::Arc { arc, .. } => Some(Geom::Arc { arc: *arc }),
            _ => None,
        }
    }
    fn kind(&self) -> &'static str {
        match self {
            Geom::Line { .. } => "line",
            Geom::Arc { .. } => "arc",
        }
    }
    fn json(&self) -> Value {
        match self {
            Geom::Line { a, b } => json!({"kind": "line", "a": [a.x, a.y], "b": [b.x, b.y]}),
            Geom::Arc { arc } => json!({"kind": "arc", "centre": [arc.centre.x, arc.centre.y], "radius": arc.radius, "start": arc.start, "sweep": arc.sweep}),
        }
    }
}

fn old_import(board: &pcb::Board, l: pcb::Layer) -> (Option<pcb::DxfImport>, BTreeMap<u32, Geom>) {
    let Some(rec) = board.dxf_imports.iter().find(|r| r.layer == l).cloned() else { return (None, BTreeMap::new()) };
    let ids: HashSet<Id> = rec.items.iter().copied().collect();
    let mut items: Vec<&pcb::Item> = board.items.iter().filter(|i| ids.contains(&i.id)).map(|i| &**i).collect();
    items.sort_by_key(|i| i.id);
    let mut out = BTreeMap::new();
    let mut k = 0u32;
    for it in items {
        let layer_ok = matches!(&it.kind, pcb::Kind::Track { layer, .. } | pcb::Kind::Arc { layer, .. } if *layer == l);
        if layer_ok && let Some(g) = Geom::of_kind(&it.kind) {
            out.insert(k, g);
            k += 1;
        }
    }
    (Some(rec), out)
}

fn moved_shapes(old: &BTreeMap<u32, Geom>, pieces: &[Piece]) -> Vec<Value> {
    let mut moved = vec![];
    for (index, piece) in pieces.iter().enumerate() {
        let Some(was) = old.get(&(index as u32)) else { continue };
        let now = Geom::of_piece(piece);
        if *was != now {
            moved.push(json!({"index": index, "kind": now.kind(), "was": was.json(), "now": now.json()}));
        }
    }
    moved
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    const RECT: &str = "0\nLWPOLYLINE\n8\n0\n90\n4\n70\n1\n10\n0\n20\n0\n10\n20\n20\n0\n10\n20\n20\n10\n10\n0\n20\n10\n";

    fn dxf(insunits: Option<i32>, entities: &str) -> String {
        let mut s = String::new();
        if let Some(unit) = insunits {
            s.push_str(&format!("0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n{unit}\n0\nENDSEC\n"));
        }
        s.push_str("0\nSECTION\n2\nENTITIES\n");
        s.push_str(entities);
        s.push_str("0\nENDSEC\n0\nEOF\n");
        s
    }

    fn write(dir: &std::path::Path, name: &str, text: &str) -> std::path::PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, text).unwrap();
        p
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("coppercraft-dxf-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn board_session() -> crate::Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s
    }

    #[test]
    fn reads_the_entities_units_scale_and_origin() {
        let dir = scratch("entities");
        let entities = "\
0\nLINE\n10\n0\n20\n0\n11\n10\n21\n0\n\
0\nARC\n10\n10\n20\n10\n40\n5\n50\n0\n51\n90\n\
0\nCIRCLE\n10\n0\n20\n20\n40\n2\n\
0\nLWPOLYLINE\n90\n2\n70\n0\n10\n0\n20\n0\n10\n5\n20\n0\n";
        let file = write(&dir, "mixed.dxf", &dxf(Some(4), entities));
        let mut s = board_session();
        let r = s.run("pcb.import.dxf", json!({"file": file, "layer": "mechanical1", "scale": 2.0, "origin": ["1mm", "2mm"], "width": "0.1mm"})).unwrap();
        assert_eq!(r["units"], "mm");
        assert_eq!((r["lines"].as_u64(), r["arcs"].as_u64(), r["circles"].as_u64(), r["polylines"].as_u64()), (Some(1), Some(1), Some(1), Some(1)), "{r}");
        let b = &s.project.boards[0];
        let tracks: Vec<_> = b.items.iter().filter_map(|i| if let coppercraft_model::pcb::Kind::Track { a, b, width, .. } = &i.kind { Some((*a, *b, *width)) } else { None }).collect();
        assert_eq!(tracks.len(), 2, "the line and the polyline segment");
        let line = tracks.iter().find(|(a, b, _)| *a == coppercraft_model::geom::pt(1_000_000, 2_000_000) && *b == coppercraft_model::geom::pt(21_000_000, 2_000_000)).expect("transformed line");
        assert_eq!(line.2, 100_000);
        let arcs: Vec<_> = b.items.iter().filter_map(|i| if let coppercraft_model::pcb::Kind::Arc { arc, .. } = &i.kind { Some(*arc) } else { None }).collect();
        assert_eq!(arcs.len(), 2, "the arc and the circle");
        assert!(arcs.iter().any(|a| a.is_circle() && a.centre == coppercraft_model::geom::pt(1_000_000, 42_000_000) && a.radius == 4_000_000), "{arcs:?}");
        assert!(arcs.iter().any(|a| !a.is_circle() && a.sweep == 90.0 && a.radius == 10_000_000), "{arcs:?}");
        let ends = r["open_ends"].as_array().unwrap();
        assert_eq!(ends.len(), 4, "the free ends of the line, polyline and arc: {r}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn uses_the_file_unit_else_mm_and_refuses_bad_files() {
        let dir = scratch("units");
        let line = "0\nLINE\n10\n0\n20\n0\n11\n1\n21\n0\n";
        let inches = write(&dir, "inch.dxf", &dxf(Some(1), line));
        let mut s = board_session();
        let r = s.run("pcb.import.dxf", json!({"file": inches, "layer": "mechanical1"})).unwrap();
        assert_eq!(r["units"], "in");
        let coppercraft_model::pcb::Kind::Track { a, b, .. } = &s.project.boards[0].items[0].kind else { panic!("not a line") };
        assert_eq!((*a, *b), (coppercraft_model::geom::pt(0, 0), coppercraft_model::geom::pt(25_400_000, 0)));
        let mmfile = write(&dir, "no_unit.dxf", &dxf(None, line));
        let r = s.run("pcb.import.dxf", json!({"file": mmfile, "layer": "mechanical2"})).unwrap();
        assert_eq!(r["units"], "mm");
        let e = s.run("pcb.import.dxf", json!({"file": dir.join("missing.dxf"), "layer": "mechanical1"})).unwrap_err().to_string();
        assert!(e.contains("could not read"), "{e}");
        let bad = write(&dir, "bad.dxf", "this is not a drawing\n");
        let e = s.run("pcb.import.dxf", json!({"file": bad, "layer": "mechanical1"})).unwrap_err().to_string();
        assert!(e.contains("could not read") && e.contains("DXF"), "{e}");
        let empty = write(&dir, "empty.dxf", "0\nSECTION\n2\nHEADER\n0\nENDSEC\n0\nEOF\n");
        let e = s.run("pcb.import.dxf", json!({"file": empty, "layer": "mechanical1"})).unwrap_err().to_string();
        assert!(e.contains("ENTITIES"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn closed_shapes_become_outline_cutouts_and_keepouts() {
        let dir = scratch("closed");
        let file = write(&dir, "rect.dxf", &dxf(Some(4), RECT));
        let mut s = board_session();
        let r = s.run("pcb.import.dxf", json!({"file": file, "layer": "mechanical1", "closed": "outline"})).unwrap();
        assert!(r["open_ends"].as_array().unwrap().is_empty());
        assert_eq!(s.project.boards[0].outline.len(), 4);
        assert!(r["outline_edges"].as_u64().is_some());
        let r = s.run("pcb.import.dxf", json!({"file": file, "layer": "mechanical1", "closed": "outline"})).unwrap();
        assert_eq!(r["moved_count"], 0);
        assert_eq!(s.project.boards[0].outline.len(), 4, "importing again replaces the outline, not adds to it");
        let r = s.run("pcb.import.dxf", json!({"file": file, "layer": "mechanical1", "closed": "cutouts"})).unwrap();
        assert_eq!(r["cutouts"], 1);
        assert_eq!(s.project.boards[0].cutouts.len(), 1);
        let r = s.run("pcb.import.dxf", json!({"file": file, "layer": "mechanical1", "closed": "keepouts"})).unwrap();
        assert_eq!(r["keepouts"], 1);
        assert_eq!(s.project.boards[0].cutouts.len(), 0, "the earlier cutout import was replaced");
        let regions: Vec<_> = s.project.boards[0].items.iter().filter(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Region { kind: coppercraft_model::pcb::RegionKind::KeepOut, .. })).collect();
        assert_eq!(regions.len(), 1);
        let file2 = write(&dir, "tri.dxf", &dxf(Some(4), "0\nLWPOLYLINE\n90\n3\n70\n1\n10\n0\n20\n0\n10\n10\n20\n0\n10\n0\n20\n10\n"));
        let r = s.run("pcb.import.dxf", json!({"file": file2, "layer": "mechanical1", "closed": "keepouts"})).unwrap();
        assert_eq!(r["keepouts"], 1);
        let regions: Vec<_> = s.project.boards[0].items.iter().filter(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Region { kind: coppercraft_model::pcb::RegionKind::KeepOut, .. })).collect();
        assert_eq!(regions.len(), 1, "the newer keepout replaces the older one");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_newer_file_replaces_the_import_and_lists_what_moved() {
        let dir = scratch("replace");
        let v1 = write(&dir, "v1.dxf", &dxf(Some(4), "0\nLINE\n10\n0\n20\n0\n11\n10\n21\n0\n0\nLINE\n10\n0\n20\n5\n11\n10\n21\n5\n"));
        let v2 = write(&dir, "v2.dxf", &dxf(Some(4), "0\nLINE\n10\n0\n20\n0\n11\n20\n21\n0\n0\nLINE\n10\n0\n20\n5\n11\n10\n21\n5\n"));
        let mut s = board_session();
        let r1 = s.run("pcb.import.dxf", json!({"file": v1, "layer": "mechanical1"})).unwrap();
        let old_ids: Vec<u64> = r1["ids"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap()).collect();
        assert_eq!(old_ids.len(), 2);
        let r2 = s.run("pcb.import.dxf", json!({"file": v2, "layer": "mechanical1"})).unwrap();
        assert_eq!(r2["moved"].as_array().unwrap().len(), 1, "{r2}");
        assert_eq!(r2["moved"][0]["index"], 0);
        assert_eq!(r2["removed"], 2);
        let b = &s.project.boards[0];
        let tracks: Vec<_> = b.items.iter().filter_map(|i| if let coppercraft_model::pcb::Kind::Track { b, .. } = &i.kind { Some(*b) } else { None }).collect();
        assert_eq!(tracks, vec![coppercraft_model::geom::pt(20_000_000, 0), coppercraft_model::geom::pt(10_000_000, 5_000_000)]);
        assert!(old_ids.iter().all(|id| b.items.iter().all(|i| i.id.0 != *id)), "the old import's items are replaced");
        // Another layer keeps its own import.
        let r3 = s.run("pcb.import.dxf", json!({"file": v1, "layer": "mechanical2"})).unwrap();
        assert_eq!(r3["moved_count"], 0);
        assert_eq!(s.project.boards[0].items.iter().filter(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Track { layer: coppercraft_model::pcb::Layer::Mechanical(1), .. })).count(), 2);
        assert_eq!(s.project.boards[0].items.iter().filter(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Track { layer: coppercraft_model::pcb::Layer::Mechanical(2), .. })).count(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn polyline_bulges_and_old_style_polylines_draw_as_arcs() {
        let dir = scratch("bulge");
        // Closed LWPOLYLINE: a quarter-circle bulge then a straight back to the start.
        let lw = "0\nLWPOLYLINE\n90\n3\n70\n1\n10\n0\n20\n0\n42\n0.414213562373095\n10\n10\n20\n0\n10\n10\n20\n10\n";
        let file = write(&dir, "bulge.dxf", &dxf(Some(4), lw));
        let mut s = board_session();
        s.run("pcb.import.dxf", json!({"file": file, "layer": "mechanical1", "closed": "outline"})).unwrap();
        let arcs = s.project.boards[0].outline.iter().filter(|e| matches!(e, coppercraft_model::pcb::Edge::Arc { .. })).count();
        assert_eq!(arcs, 1, "{:?}", s.project.boards[0].outline);
        let old = "0\nPOLYLINE\n70\n1\n0\nVERTEX\n10\n0\n20\n0\n0\nVERTEX\n10\n10\n20\n0\n0\nVERTEX\n10\n10\n20\n10\n0\nSEQEND\n";
        let file = write(&dir, "old.dxf", &dxf(Some(4), old));
        let mut s = board_session();
        let r = s.run("pcb.import.dxf", json!({"file": file, "layer": "mechanical2", "closed": "cutouts"})).unwrap();
        assert_eq!(r["polylines"], 1);
        assert_eq!(s.project.boards[0].cutouts.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
