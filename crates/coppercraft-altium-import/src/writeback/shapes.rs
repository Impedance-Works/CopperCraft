//! Filled shapes and keepouts edited here, in the Altium file they came from.

use super::outline::twin;
use super::{Conv, Move, by_origin, fields, footprint_layer, move_keepout, put, set_net};
use crate::keepout;
use coppercraft_altium::pcb::{self as ap, PcbDoc, Primitive};
use coppercraft_model::geom::{Placement, Point};
use coppercraft_model::pcb::{Board, Item, Kind, Layer, RegionKind};
use std::collections::{BTreeMap, BTreeSet};

/// What a region's record calls its kind. `None` for one that a file cannot have on `layer`.
pub(super) fn code(kind: RegionKind, layer: Layer) -> Option<&'static str> {
    match kind {
        RegionKind::Copper | RegionKind::Teardrop => Some("0"),
        RegionKind::KeepOut if layer == Layer::KeepOut || layer.is_copper() => Some("0"),
        RegionKind::Cutout => Some("1"),
        _ => None,
    }
}

/// The keepouts that Altium drew as a track, an arc or a fill and that are something else now:
/// each goes from the file and is written new, as the region it is here. `None` when there are none.
pub(super) fn remade(board: &Board, reference: &Board, file: &str) -> Option<Board> {
    let was = by_origin(reference, file);
    let band = board.imported >= crate::pcb::KEEPOUT_ARC_REV;
    let changed = |it: &Item| {
        let Some(o) = it.origin.as_ref().filter(|o| o.file == file && ["Tracks6", "Arcs6", "Fills6"].contains(&o.stream.as_str())) else { return false };
        let Some((Item { kind: old @ Kind::Region { .. }, .. }, _)) = was.get(&(o.stream.clone(), o.index)) else { return false };
        let Kind::Region { layer, kind, .. } = &it.kind else { return false };
        it.kind != *old && still_drawn(&o.stream, &it.kind, old, band).is_none() && code(*kind, *layer).is_some()
    };
    let free: Vec<usize> = (0..board.items.len()).filter(|&k| changed(&board.items[k])).collect();
    let own: Vec<(usize, usize)> = board.components.iter().enumerate().flat_map(|(c, x)| x.footprint.items.iter().enumerate().filter(|(_, i)| changed(i)).map(move |(k, _)| (c, k))).collect();
    if free.is_empty() && own.is_empty() {
        return None;
    }
    let mut out = board.clone();
    free.into_iter().for_each(|k| out.items[k].origin = None);
    own.into_iter().for_each(|(c, k)| out.components[c].footprint.items[k].origin = None);
    Some(out)
}

/// The polygons off the copper whose fill, a shape here, was moved, changed or deleted since `reference`:
/// each is still in the file as it was, and Altium pours it there again. By name, layer and place.
pub(super) fn old_polygons(doc: &PcbDoc, board: &Board, reference: &Board, file: &str) -> Option<String> {
    let (cur, origin) = (by_origin(board, file), reference.options.as_ref().map(|o| o.origin).unwrap_or_default());
    let mut found = BTreeMap::new();
    for (key, (was, at)) in by_origin(reference, file) {
        let Kind::Region { polygon, .. } = &was.kind else { continue };
        let Some(k) = doc.regions().get(key.1 as usize).filter(|_| key.0 == "Regions6").and_then(|r| r.polygon()) else { continue };
        let Some(rec) = doc.polygons().get(usize::from(k)) else { continue };
        if cur.get(&key).is_none_or(|(now, to)| (&now.kind, to) != (&was.kind, &at)) {
            let c = at.unwrap_or_default().apply(polygon.bbox().centre()) - origin;
            let name = rec.get("NAME").map_or_else(|| format!("Polygon {k}"), |n| crate::pcb::polygon_name(&n));
            found.entry(k).or_insert_with(|| format!("{name} on {} at {:.3}, {:.3} mm", rec.get("LAYER").unwrap_or_default(), c.x as f64 / 1e6, c.y as f64 / 1e6));
        }
    }
    let more = if found.len() > 8 { format!(" and {} more", found.len() - 8) } else { String::new() };
    (!found.is_empty()).then(|| format!("{} shape(s) that Altium poured from a polygon were moved, changed or deleted here, but the polygons are still in the Altium file as they were, and a repour there brings the old shapes back: move or delete these polygons in Altium too: {}{more}", found.len(), found.into_values().take(8).collect::<Vec<_>>().join(", ")))
}

/// How an edited keepout is still the track, arc or fill it was read from.
enum Still {
    /// It moved whole.
    Moved(Point),
    /// What it was and what it is now.
    Changed(Box<(Kind, Kind)>),
}

fn still_drawn(stream: &str, now: &Kind, was: &Kind, band: bool) -> Option<Still> {
    let (Kind::Region { layer, polygon, kind: RegionKind::KeepOut }, Kind::Region { layer: l, polygon: p, kind: RegionKind::KeepOut }) = (now, was) else { return None };
    match keepout::shift(polygon, p) {
        Some(by) if layer == l => Some(Still::Moved(by)),
        _ if layer.is_copper() => Some(Still::Changed(Box::new((keepout::drawn(stream, *l, p, band)?, keepout::drawn(stream, *layer, polygon, band)?)))),
        _ => None,
    }
}

/// Write an edited keepout into the track, arc or fill it was read from, record `i` of `stream`,
/// of a part placed at `pl`. `false` when that cannot say it.
pub(super) fn edit_keepout(doc: &mut PcbDoc, cv: &Conv, (stream, i): (&str, usize), now: &Item, was: &Item, pl: Option<Placement>, band: bool) -> bool {
    match still_drawn(stream, &now.kind, &was.kind, band) {
        Some(Still::Moved(by)) => {
            let at = turned(pl, by);
            move_keepout(doc, cv, stream, i, &Move { old: Placement::default(), new: Placement { at, ..Placement::default() } });
            true
        }
        Some(Still::Changed(kinds)) => {
            let (a, b) = *kinds;
            let of = |kind| fields(cv, &Item { kind, ..now.clone() }, pl);
            let (Ok(a), Ok(b)) = (of(a), of(b)) else { return false };
            for (k, (_, b)) in a.iter().zip(&b).enumerate().filter(|(_, (a, b))| a != b) {
                put(doc, stream, i, k, *b);
            }
            true
        }
        None => false,
    }
}

/// A move by `by` in a part's own frame, as it is on the board.
fn turned(pl: Option<Placement>, by: Point) -> Point {
    pl.map_or(by, |pl| pl.apply(by) - pl.apply(Point::default()))
}

/// Write an edited region into record `i` of Regions6 and its other copy. Says why when it
/// cannot.
pub(super) fn edit_region(doc: &mut PcbDoc, cv: &Conv, i: usize, now_was: (&Item, &Item), pl: Option<Placement>) -> Result<(), &'static str> {
    let other = twin(doc, i);
    if other.is_none() && !doc.shape_regions().is_empty() {
        return Err("its other copy in the file was not found");
    }
    let mut records = vec![(false, i)];
    records.extend(other.map(|k| (true, k)));
    write_region(doc, cv, &records, now_was, pl)
}

/// Write an edited region kept only in ShapeBasedRegions6, record `i`.
pub(super) fn edit_shape_region(doc: &mut PcbDoc, cv: &Conv, i: usize, now_was: (&Item, &Item), pl: Option<Placement>) -> Result<(), &'static str> {
    write_region(doc, cv, &[(true, i)], now_was, pl)
}

fn write_region(doc: &mut PcbDoc, cv: &Conv, records: &[(bool, usize)], (now, was): (&Item, &Item), pl: Option<Placement>) -> Result<(), &'static str> {
    let (Kind::Region { layer, polygon, kind }, Kind::Region { layer: l, polygon: p, kind: k }) = (&now.kind, &was.kind) else { return Err("it is no longer a region") };
    let same = (layer, kind) == (l, k);
    // On an internal plane, which is negative, a void is drawn as copper.
    let plane = |l: &Layer| matches!(l, Layer::Plane(_));
    let code = if same { "" } else if plane(layer) { "0" } else { code(*kind, *layer).ok_or("a region of its new kind cannot be on that layer in Altium")? };
    if !same && plane(layer) && *kind != RegionKind::Cutout {
        return Err("its new layer is an internal plane, which Altium reads as negative, so it would cut the plane");
    }
    let on = footprint_layer(cv, pl.filter(|p| p.mirror).map(|_| cv.cx.flip), *layer).ok_or("the file has no such layer")?;
    if polygon.outline.len() < 3 {
        return Err("it has no area");
    }
    let net = if now.net == was.net { None } else { Some(cv.net(now.net).ok_or("its net is new here and not in the file")?) };
    let ring = |r: &[Point]| r.iter().map(|&q| pl.map_or(q, |pl| pl.apply(q))).map(|q| (ap::nm_to_units(q.x), ap::nm_to_units(q.y))).collect::<Vec<_>>();
    let verts: Vec<ap::OutlineVertex> = ring(&polygon.outline).into_iter().map(|(x, y)| ap::OutlineVertex { x, y, arc: None }).collect();
    let holes: Vec<_> = polygon.holes.iter().map(|h| ring(h)).collect();
    let by = keepout::shift(polygon, p).map(|by| turned(pl, by)).map(|d| (d.x as f64 / 2.54, d.y as f64 / 2.54));
    for &(shape, i) in records {
        let rs = if shape { doc.shape_regions_mut() } else { doc.regions_mut() };
        let Some(r) = rs.get_mut(i) else { continue };
        if !same {
            let mut props = r.props();
            props.set("V7_LAYER", &on.1);
            if kind != k || plane(layer) != plane(l) {
                props.set("KIND", code);
                if *kind == RegionKind::KeepOut {
                    props.set("KEEPOUTRESTRICTIONS", &keepout::ALL.to_string());
                }
                r.set_keepout(*kind == RegionKind::KeepOut);
                r.set_teardrop(*kind == RegionKind::Teardrop);
            }
            r.set_props(&props);
            r.set_layer_id(on.0);
        }
        if let Some(v) = net {
            set_net(r, v);
        }
        match by {
            Some((0.0, 0.0)) => {}
            Some((dx, dy)) => r.transform(shape, &ap::Rigid { f: &|x, y| (x + dx, y + dy), angle: &|a| a, mirrors: false }),
            None => r.set_shape(shape, &verts, &holes),
        }
    }
    Ok(())
}

/// The regions of `b`, just read from `doc`, that cannot be deleted there: see [`copies`].
pub(crate) fn without_copy(doc: &PcbDoc, b: &Board) -> BTreeSet<usize> {
    let regions: Vec<usize> = b.items.iter().filter_map(|i| i.origin.as_ref().filter(|o| o.stream == "Regions6").map(|o| o.index as usize)).collect();
    copies(doc, &regions).1
}

/// The other copies of the regions `gone` from Regions6, and which of those have none though the
/// file has copies.
pub(super) fn copies(doc: &PcbDoc, gone: &[usize]) -> (Vec<usize>, BTreeSet<usize>) {
    let (mut out, mut alone) = (vec![], BTreeSet::new());
    for &i in gone {
        match twin(doc, i) {
            Some(k) => out.push(k),
            None if !doc.shape_regions().is_empty() => _ = alone.insert(i),
            None => {}
        }
    }
    (out, alone)
}
