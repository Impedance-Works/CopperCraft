//! The board outline and the cutouts edited here, in the Altium file they came from.

use super::new::{cutout, norm, outline};
use super::{Report, VERTEX_KEYS, fmt_float, fmt_mil, vertex_no};
use coppercraft_altium::pcb::{self as ap, OutlineVertex, PcbDoc, Primitive, PropRecord};
use coppercraft_model::geom::{Point, pt};
use coppercraft_model::pcb::{Board, Edge};

/// The farthest apart two edges of a closed chain can be, in nm. Altium's own arcs end a little
/// off the next vertex.
const GAP: f64 = 10_000.0;

/// Write the outline and the cutouts of `board` where they differ from `reference`, the file as
/// it is. Returns the records of the cutouts that are gone, to delete with the other objects.
pub(super) fn sync(board: &Board, reference: &Board, doc: &mut PcbDoc, file: &str, report: &mut Report) -> Vec<(&'static str, usize)> {
    if board.outline != reference.outline {
        shape(&board.outline, doc, file, report);
    }
    if board.cutouts == reference.cutouts { vec![] } else { cutouts(board, reference, doc, file, report) }
}

/// Split lines and region names are not in any file we write.
pub(super) fn warn_splits(board: &Board, file: &str, report: &mut Report) {
    if let Some(n) = board.options.as_ref().map(|o| o.splits.len()).filter(|&n| n > 0) {
        report.warnings.push(format!("{file}: {n} split line(s) between board regions are not written: draw them in Altium (View > Board Planning Mode)"));
    }
}

fn ends(e: &Edge) -> (Point, Point) {
    match e {
        Edge::Line { a, b } => (*a, *b),
        Edge::Arc { arc } => (arc.start_point(), arc.end_point()),
    }
}

/// Whether each edge starts where the one before it ends.
fn closed(edges: &[Edge]) -> bool {
    !edges.is_empty() && edges.iter().zip(edges.iter().cycle().skip(1)).all(|(a, b)| ends(a).1.distance(ends(b).0) <= GAP)
}

fn same(a: &OutlineVertex, b: &OutlineVertex) -> bool {
    let near = |a: i32, b: i32| a.abs_diff(b) <= 1;
    let turn = |a: f64, b: f64| norm(a - b + 180.0) - 180.0;
    let arc = match (&a.arc, &b.arc) {
        (None, None) => true,
        (Some(a), Some(b)) => near(a.cx, b.cx) && near(a.cy, b.cy) && near(a.radius, b.radius) && turn(a.start_angle, b.start_angle).abs() < 1e-4 && turn(a.end_angle, b.end_angle).abs() < 1e-4,
        _ => false,
    };
    arc && near(a.x, b.x) && near(a.y, b.y)
}

/// The outline in the Board6 record, and in the layer stack region that has the board's shape.
fn shape(edges: &[Edge], doc: &mut PcbDoc, file: &str, report: &mut Report) {
    let regions = doc.board_regions().len();
    let why = if edges.is_empty() {
        "the board has no outline here"
    } else if !closed(edges) {
        "the outline is not closed here"
    } else if regions > 1 {
        "the board has more than one layer stack region (rigid-flex), and which of them to change is not known"
    } else {
        ""
    };
    if !why.is_empty() {
        report.warnings.push(format!("{file}: the changed board outline was not written back, the file keeps its own: {why}"));
        return;
    }
    let was = doc.board_outline();
    let mut now = outline(edges);
    let close = OutlineVertex { arc: None, ..now[0].clone() };
    // Altium repeats the first vertex at the end.
    if was.len() > 1 && was.first().map(|v| (v.x, v.y)) == was.last().map(|v| (v.x, v.y)) {
        now.push(close.clone());
    }
    let unreadable = doc.board_records().first().map(PropRecord::outline_unreadable).unwrap_or_default();
    if unreadable.is_empty() && now.len() == was.len() && now.iter().zip(&was).all(|(a, b)| same(a, b)) {
        return;
    }
    let Some(rec) = doc.board_records_mut().first_mut() else { return };
    put(rec, &now, &was);
    *report.changed.entry("Board6".into()).or_default() += 1;
    if !unreadable.is_empty() {
        let list = unreadable.iter().map(|(i, key, text)| format!("corner {i} ({key}{i} = {text})")).collect::<Vec<_>>().join(", ");
        report.warnings.push(format!("{file}: the board outline was changed here, so the value that could not be read in the original ({list}) could not be kept and was replaced by the edited outline"));
    }
    // Older files have no such region, and asking for them to edit would add an empty stream.
    for r in if regions > 0 { doc.board_regions_mut().as_mut_slice() } else { &mut [] } {
        let old = r.outline(false);
        let mut verts = outline(edges);
        if old.len() > 1 && old.first() == old.last() {
            verts.push(close.clone());
        }
        r.set_outline(false, &verts);
        *report.changed.entry("BoardRegions".into()).or_default() += 1;
    }
}

/// Set the vertices of a Board6 or Polygons6 record. One that was there keeps its text to the letter.
pub(super) fn put(rec: &mut PropRecord, now: &[OutlineVertex], was: &[OutlineVertex]) {
    let old: Vec<[Option<String>; 8]> = (0..was.len()).map(|k| VERTEX_KEYS.map(|key| rec.get(&format!("{key}{k}")))).collect();
    // A vertex whose coordinate could not be read is not matched to a new one: its text would
    // move a value that is not a length to another corner.
    let bad: Vec<bool> = old.iter().map(|texts| (0..2).any(|i| texts[i].as_deref().is_none_or(|s| ap::units::parse_length(s).is_none()))).collect();
    let angle = |v: f64| fmt_float(v, old.first().and_then(|o| o[5].as_deref()).unwrap_or_default());
    for (k, v) in now.iter().enumerate() {
        let from = std::iter::once(k).chain(0..was.len()).find(|&j| !bad.get(j).copied().unwrap_or(false) && was.get(j).is_some_and(|w| same(v, w)));
        let texts = from.map_or_else(
            || {
                let a = v.arc.clone().unwrap_or(ap::OutlineArc { cx: 0, cy: 0, radius: 0, start_angle: 0.0, end_angle: 0.0 });
                [fmt_mil(v.x), fmt_mil(v.y), u8::from(v.arc.is_some()).to_string(), fmt_mil(a.cx), fmt_mil(a.cy), angle(a.start_angle), angle(a.end_angle), fmt_mil(a.radius)].map(Some)
            },
            |j| old[j].clone(),
        );
        for (key, text) in VERTEX_KEYS.iter().zip(texts) {
            let key = format!("{key}{k}");
            match text {
                Some(t) if rec.get(&key).as_deref() != Some(&t) => rec.set(&key, &t),
                Some(_) => {}
                None => _ = rec.remove(&key),
            }
        }
    }
    let left: Vec<String> = rec.pairs().iter().filter(|(k, _)| VERTEX_KEYS.iter().any(|p| vertex_no(k, p).is_some_and(|n| n >= now.len() && n < was.len()))).map(|(k, _)| k.to_string()).collect();
    for key in left {
        rec.remove(&key);
    }
}

/// How far `now` is from `was`, when it is `was` moved whole.
fn moved(now: &[Edge], was: &[Edge]) -> Option<Point> {
    let d = |a: Point, b: Point| pt(a.x - b.x, a.y - b.y);
    let by = d(ends(now.first()?).0, ends(was.first()?).0);
    let ok = |(a, b): (&Edge, &Edge)| match (a, b) {
        (Edge::Line { a, b }, Edge::Line { a: c, b: e }) => d(*a, *c) == by && d(*b, *e) == by,
        _ => false,
    };
    (now.len() == was.len() && now.iter().zip(was).all(ok)).then_some(by)
}

/// The cutouts, each in the two places Altium keeps a region.
fn cutouts(board: &Board, reference: &Board, doc: &mut PcbDoc, file: &str, report: &mut Report) -> Vec<(&'static str, usize)> {
    let mut was: Vec<(usize, &Vec<Edge>)> = crate::pcb::cutouts(doc).into_iter().zip(&reference.cutouts).collect();
    let mut now: Vec<&Vec<Edge>> = vec![];
    for c in &board.cutouts {
        match was.iter().position(|(_, w)| *w == c) {
            Some(k) => _ = was.remove(k),
            None => now.push(c),
        }
    }
    let open = now.iter().filter(|c| !closed(c)).count();
    if open > 0 {
        report.warnings.push(format!("{file}: {open} changed board cutout(s) are not closed and were not written back"));
    }
    now.retain(|c| closed(c));
    // One moved whole first, so another is not taken for it.
    let mut pairs = vec![];
    now.retain(|c| {
        let Some(k) = was.iter().position(|(_, w)| moved(c, w).is_some()) else { return true };
        pairs.push((was.remove(k), *c));
        false
    });
    let n = now.len().min(was.len());
    pairs.extend(was.drain(..n).zip(now.drain(..n)));
    for ((i, old), c) in pairs {
        let twin = twin(doc, i);
        let verts = outline(c);
        let by = moved(c, old).map(|d| (d.x as f64 / 2.54, d.y as f64 / 2.54));
        let shift = |x: f64, y: f64| by.map_or((x, y), |d| (x + d.0, y + d.1));
        let to = ap::Rigid { f: &shift, angle: &|a| a, mirrors: false };
        let records = [(false, Some(i)), (true, twin)];
        for (shape, k) in records {
            let rs = if shape { doc.shape_regions_mut() } else { doc.regions_mut() };
            let Some(r) = k.and_then(|k| rs.get_mut(k)) else { continue };
            if by.is_some() { r.transform(shape, &to) } else { r.set_outline(shape, &verts) }
        }
        *report.changed.entry("Regions6".into()).or_default() += 1;
    }
    for c in now {
        cutout(c, None, doc);
        *report.added.entry("Regions6".into()).or_default() += 1;
    }
    if open > 0 {
        // What the open ones were is not known, so nothing is taken out.
        return vec![];
    }
    was.iter().flat_map(|&(i, _)| [Some(("Regions6", i)), twin(doc, i).map(|k| ("ShapeBasedRegions6", k))]).flatten().collect()
}

/// The ShapeBasedRegions6 record of the region in Regions6 record `i`: the one like it that starts
/// at the same point. Of several there, the one that is as many along.
pub(super) fn twin(doc: &PcbDoc, i: usize) -> Option<usize> {
    let r = doc.regions().get(i)?;
    let at = r.start(false)?;
    // Where it starts first: that is quick to read, and rules out nearly all of them.
    let like = |s: &ap::Region, shape| {
        s.start(shape).is_some_and(|v| (v.x - at.x).abs() < 20.0 && (v.y - at.y).abs() < 20.0)
            && (s.component(), s.polygon(), s.layer_id(), s.kind()) == (r.component(), r.polygon(), r.layer_id(), r.kind())
            && crate::pcb::is_cutout(s) == crate::pcb::is_cutout(r)
    };
    let before = doc.regions()[..i].iter().filter(|s| like(s, false)).count();
    doc.shape_regions().iter().enumerate().filter(|(_, s)| like(s, true)).nth(before).map(|(k, _)| k)
}
