//! The records of polygon pours, and which ones Altium has to pour again.

use super::*;
use coppercraft_model::pcb::PourSettings;

/// The vertex number of an outline key (`VX12` with prefix `VX` is 12).
pub(super) fn vertex_no(key: &str, prefix: &str) -> Option<usize> {
    key.strip_prefix(prefix).filter(|d| !d.is_empty() && d.bytes().all(|c| c.is_ascii_digit()))?.parse().ok()
}

pub(super) const VERTEX_KEYS: [&str; 8] = ["VX", "VY", "KIND", "CX", "CY", "SA", "EA", "R"];

/// Write an edited pour into its Polygons6 record `i`: net, name, layer, island removal, smallest
/// island, neck width and outline. Its place in the pour order is for [`write_orders`]. The fill
/// stays as Altium poured it: it moves with a pour moved whole or to another layer and takes a new
/// net with it, and a warning asks for a repour in Altium whenever the outline, net, layer or neck
/// width changed. Returns whether anything was written.
pub(super) fn write_pour(doc: &mut PcbDoc, cv: &Conv, i: usize, (now, net): (&Pour, Option<NetId>), (was, was_net): (&Pour, Option<NetId>), file: &str, report: &mut Report) -> bool {
    let name = &now.name;
    let warn = |report: &mut Report, msg: String| report.warnings.push(format!("{file}: polygon {name} {msg}"));
    if i >= doc.polygons().len() {
        return false;
    }
    let to_layer = if now.layer != was.layer {
        let Some(layer) = cv.layer(now.layer).map(|l| AL::from_id(l as u8)).and_then(|l| v7_name(l).map(|name| (l, name))) else {
            warn(report, "moved to a layer this file does not have, and stays where it was (change its layer in Altium)".into());
            return false;
        };
        Some(layer)
    } else {
        None
    };
    if (PourSettings { min_island: was.settings.min_island, min_width: was.settings.min_width, ..now.settings }) != was.settings {
        warn(report, "has pour settings that are not written back yet (set them in Altium's polygon dialog)".into());
    }
    let (mut any, mut repour) = (false, None);
    let mut renet = None;
    let mut shift = None;
    {
        let rec = &mut doc.polygons_mut()[i];
        if let Some((_, layer)) = &to_layer {
            rec.set("LAYER", layer);
            any = true;
            repour = Some("moved to another layer");
        }
        if net != was_net {
            match cv.net(net) {
                None => warn(report, "is on a net that is new here, which is not written back (add the net in Altium first)".into()),
                Some(v) => {
                    if v < 0.0 {
                        rec.remove("NET");
                    } else {
                        rec.set("NET", &(v as u32).to_string());
                    }
                    renet = Some(v);
                    repour = Some("is on a new net");
                }
            }
        }
        // Boards imported before the character codes were read have them as the name.
        let name = crate::pcb::polygon_name(&now.name);
        if name != was.name {
            rec.set("NAME", &crate::pcb::polygon_codes(&name));
            any = true;
        }
        if now.remove_islands != was.remove_islands {
            set_bool(rec, "REMOVEDEAD", now.remove_islands);
            any = true;
        }
        if now.settings.min_island != was.settings.min_island {
            set_bool(rec, "REMOVEISLANDSBYAREA", true);
            rec.set("AREATHRESHOLD", &fmt_island(now.settings.min_island));
            any = true;
        }
        if write_neck(rec, now.settings.min_width, was.settings.min_width) {
            any = true;
            repour.get_or_insert("has a new neck width");
        }
        if now.outline != was.outline && now.outline.len() >= 3 && !was.outline.is_empty() {
            let n = rec.pairs().iter().filter_map(|(k, _)| vertex_no(k, "VX")).max().map_or(0, |m| m + 1);
            let arc = |rec: &PropRecord, k: usize| rec.get_i64(&format!("KIND{k}")) == Some(1);
            let d = (now.outline[0].x - was.outline[0].x, now.outline[0].y - was.outline[0].y);
            let moved = now.outline.len() == was.outline.len() && now.outline.iter().zip(&was.outline).all(|(a, b)| (a.x - b.x, a.y - b.y) == d);
            if moved {
                // Moved whole: every vertex and arc centre shifts, arcs and all.
                let du = (ap::nm_to_units(d.0), ap::nm_to_units(d.1));
                for k in 0..n {
                    let keys: &[(&str, i32)] = if arc(rec, k) { &[("VX", du.0), ("VY", du.1), ("CX", du.0), ("CY", du.1)] } else { &[("VX", du.0), ("VY", du.1)] };
                    for &(key, by) in keys {
                        let key = format!("{key}{k}");
                        if let Some(v) = rec.get(&key).and_then(|v| ap::units::parse_length(&v)) {
                            rec.set(&key, &fmt_mil(v + by));
                        }
                    }
                }
                shift = Some((f64::from(du.0), f64::from(du.1)));
                repour = Some("moved (its fill moved with it)");
            } else {
                pours::reshape(rec, &now.outline);
                repour = Some("changed shape (its fill is from before the edit)");
            }
        }
        any |= repour.is_some();
    }
    write_copper(doc, i, renet, shift, to_layer.as_ref().map(|(layer, name)| (*layer, name.as_str())), report);
    if let Some(why) = repour {
        warn(report, format!("{why}: repour it in Altium (Tools > Polygon Pours > Repour All) before making outputs"));
    }
    any
}

/// Write the neck width of a pour: `REMOVENECKS` off keeps them all, else the threshold is it.
fn write_neck(rec: &mut PropRecord, now: Option<coppercraft_model::geom::Coord>, was: Option<coppercraft_model::geom::Coord>) -> bool {
    if now == was {
        return false;
    }
    match now {
        Some(0) => set_bool(rec, "REMOVENECKS", false),
        Some(w) => {
            set_bool(rec, "REMOVENECKS", true);
            rec.set("NECKWIDTHTHRESHOLD", &fmt_mil(ap::nm_to_units(w)));
        }
        None => {
            rec.remove("REMOVENECKS");
            rec.remove("NECKWIDTHTHRESHOLD");
        }
    }
    true
}

/// Move or renet polygon `i`'s copper: its fill regions, and hatching tracks and arcs.
fn write_copper(doc: &mut PcbDoc, i: usize, renet: Option<f64>, shift: Option<(f64, f64)>, layer: Option<(AL, &str)>, report: &mut Report) {
    let rigid_f = |x: f64, y: f64| shift.map_or((x, y), |(dx, dy)| (x + dx, y + dy));
    let same = |a: f64| a;
    let rigid = ap::Rigid { f: &rigid_f, angle: &same, mirrors: false };
    for (shape, s) in [(false, "Regions6"), (true, "ShapeBasedRegions6")] {
        let rs = if shape { doc.shape_regions_mut() } else { doc.regions_mut() };
        let mut n = 0;
        for r in rs.iter_mut().filter(|r| r.polygon() == Some(i as u16)) {
            let mut moved = false;
            if let Some(v) = renet {
                set_net(r, v);
                moved = true;
            }
            if shift.is_some() {
                r.transform(shape, &rigid);
                moved = true;
            }
            if let Some((al, name)) = layer {
                let mut props = r.props();
                props.set("V7_LAYER", name);
                r.set_props(&props);
                r.set_layer_id(al.byte());
                moved = true;
            }
            n += usize::from(moved);
        }
        if n > 0 {
            *report.changed.entry(s.into()).or_default() += n;
        }
    }
    if let Some((al, _)) = layer {
        let mut n = 0;
        for t in doc.tracks_mut().iter_mut().filter(|t| t.polygon() == Some(i as u16)) {
            n += usize::from(t.set_layer(al));
        }
        if n > 0 {
            *report.changed.entry("Tracks6".into()).or_default() += n;
        }
        let mut n = 0;
        for a in doc.arcs_mut().iter_mut().filter(|a| a.polygon() == Some(i as u16)) {
            n += usize::from(a.set_layer(al));
        }
        if n > 0 {
            *report.changed.entry("Arcs6".into()).or_default() += n;
        }
    }
}

/// Add the fill regions of the deleted polygons `pours` to `gone`, and sort out duplicates.
pub(super) fn gone_pours(doc: &PcbDoc, pours: &[usize], gone: &mut BTreeMap<&str, Vec<usize>>) {
    for &i in pours {
        for r in doc.regions().iter().enumerate().filter(|(_, r)| r.polygon() == Some(i as u16)).map(|(k, _)| k) {
            gone.entry("Regions6").or_default().push(r);
        }
        for r in doc.shape_regions().iter().enumerate().filter(|(_, r)| r.polygon() == Some(i as u16)).map(|(k, _)| k) {
            gone.entry("ShapeBasedRegions6").or_default().push(r);
        }
    }
    for idx in gone.values_mut() {
        idx.sort_unstable();
        idx.dedup();
    }
}

/// Remove polygon records `idx` and point the remaining primitives at their new polygon numbers.
/// Their fill regions were removed with the other deleted objects.
pub(super) fn delete_pours(doc: &mut PcbDoc, idx: &[usize]) {
    let gone: BTreeSet<usize> = idx.iter().copied().collect();
    let map = |p: u16| -> Option<u16> {
        let k = usize::from(p);
        if gone.contains(&k) { None } else { Some((k - gone.range(..k).count()) as u16) }
    };
    fn follow<T: Primitive>(rs: &mut [T], map: &impl Fn(u16) -> Option<u16>) {
        for r in rs {
            if let Some(p) = r.polygon() {
                let to = map(p).unwrap_or(0xFFFF);
                if to != p {
                    r.patch(5, &to.to_le_bytes());
                }
            }
        }
    }
    follow(doc.tracks_mut(), &map);
    follow(doc.arcs_mut(), &map);
    follow(doc.vias_mut(), &map);
    follow(doc.pads_mut(), &map);
    follow(doc.fills_mut(), &map);
    follow(doc.texts_mut(), &map);
    follow(doc.regions_mut(), &map);
    follow(doc.shape_regions_mut(), &map);
    follow(doc.bodies_mut(), &map);
    follow(doc.shape_bodies_mut(), &map);
    delete(doc, "Polygons6", idx);
}

/// Whether a part on the bottom has a via that does not go right through.
pub(super) fn blind_in_bottom_part(b: &Board) -> bool {
    let through = (Layer::Copper(0), Layer::Copper(b.stack.copper_count().max(2) as u8 - 1));
    b.components.iter().filter(|c| c.bottom()).flat_map(|c| &c.footprint.items).any(|i| matches!(&i.kind, Kind::Via(v) if (v.from, v.to) != through))
}

/// Read the pads of `reference` as import revision `rev` did: before [`crate::pcb::MID_REV`]
/// without their own inner size, and before [`crate::pcb::LAYERS_REV`] without one from a size for
/// each layer. So a board that never had it does not flatten the file's.
pub(super) fn forget_mids(reference: &mut Board, doc: &PcbDoc, rev: u32) {
    let forget = |it: &mut Item, mirror: bool| {
        let layers = it.origin.as_ref().and_then(|o| doc.pads().get(o.index as usize)).is_some_and(|a| a.stack_mode() == 2);
        if let Kind::Pad(p) = &mut it.kind
            && (rev < crate::pcb::MID_REV || layers)
        {
            // Turning a bottom part's sides over kept the board's top size, which stood in for it.
            p.mid = p.bottom.filter(|b| rev >= crate::pcb::MID_REV && mirror && *b != (p.shape, p.size));
        }
    };
    reference.items.iter_mut().for_each(|it| forget(it, false));
    for c in reference.components.iter_mut() {
        let mirror = c.placement.xf().mirror;
        c.footprint.items.iter_mut().for_each(|it| forget(it, mirror));
    }
}

/// Pad `now` with the shape `was` has on the board's bottom, where it has the one an import read there
/// before the bottom's own corner radius was. `mirror`: the part was on the bottom in the file, so that
/// side is its top. `rev`: the project's import revision, as in [`forget_mids`].
pub(super) fn own_bottom(a: &ap::Pad, now: &Item, was: &Item, mirror: bool, rev: u32) -> Option<Item> {
    let (Kind::Pad(p), Kind::Pad(then)) = (&now.kind, &was.kind) else { return None };
    let under = |p: &Pad| if mirror { p.shape } else { p.bottom.map_or(p.shape, |b| b.0) };
    if a.layer() != AL::MultiLayer || a.stack_mode() == 0 || under(p) == under(then) || under(p) != crate::pcb::plain_bottom(a) {
        return None;
    }
    let mut p = p.clone();
    let top = (p.shape, p.size);
    if mirror {
        (p.bottom, p.mid, p.shape) = (p.bottom.or(Some(top)), p.mid.or((rev >= crate::pcb::MID_REV).then_some(top)), under(then));
    } else {
        p.bottom = Some((under(then), p.bottom.map_or(p.size, |b| b.1)));
    }
    Some(Item { kind: Kind::Pad(p), ..now.clone() })
}

/// A pad's size and shape on the inner layers.
pub(super) fn mid(p: &Pad) -> (PadShape, Point) {
    p.mid.unwrap_or((p.shape, p.size))
}

/// The inner layers of pad `a`, whose copper there the project has as it was read, `then`: true
/// when that is not what the file has, so writing the pad must leave them as they are.
fn inner_unread(a: &ap::Pad, then: &Pad) -> bool {
    match crate::pcb::inner(a) {
        Ok(own) => own.is_some_and(|own| own != mid(then)),
        Err(()) => true,
    }
}

/// Write the inner layers of pad `i`, whose edit from `b` to `a` its middle fields
/// cannot take: it has a size for each layer, or inner copper the project never read. False, with
/// nothing done, for any other pad.
pub(super) fn write_inner((doc, i): (&mut PcbDoc, usize), a: &Pad, b: &Pad, any: &mut bool, report: &mut Report, file: &str) -> bool {
    let first = crate::pcb::first_apart(doc, &doc.pads()[i]);
    let t = &mut doc.pads_mut()[i];
    let unread = inner_unread(t, b);
    let layers = t.stack_mode() == 2;
    // A pad whose unread inner size was set since is written like any other.
    if !layers && (!unread || a.mid != b.mid) {
        return false;
    }
    let uneven = first || layers && crate::pcb::inner(t).is_err();
    if uneven && a.mid != b.mid {
        report.warnings.push(format!("{file}: the new inner size of pad {} was not written back: its inner layers have a size each in Altium, which are not read, so change them there", a.name));
    } else if !uneven && mid(a) != mid(b) && (!unread || a.mid != b.mid) {
        let (shape, size) = mid(a);
        let size = if t.slot_along_y() { (size.y, size.x) } else { (size.x, size.y) };
        t.set_inner_layers((ap::nm_to_units(size.0), ap::nm_to_units(size.1)), shape_code(shape) as u8, corner(shape) as u8);
        *any = true;
    }
    true
}

/// Pours shelved or restored since the import: SHELVED follows, and a shelved polygon's poured
/// copper is taken out of the file. Returns the polygons it wrote.
pub(super) fn write_shelf(board: &Board, reference: &Board, doc: &mut PcbDoc, file: &str, report: &mut Report) -> Vec<u32> {
    let shelf = |b: &Board| -> BTreeSet<u32> { b.shelved.iter().filter_map(|it| it.origin.as_ref().filter(|o| o.file == file && o.stream == "Polygons6").map(|o| o.index)).collect() };
    let (now, was) = (shelf(board), shelf(reference));
    let mut wrote = vec![];
    for (i, shelved) in now.difference(&was).map(|&i| (i, true)).chain(was.difference(&now).map(|&i| (i, false))) {
        let Some((pour, _)) = board.items.iter().chain(&board.shelved).find_map(|it| match (&it.kind, &it.origin) {
            (Kind::Pour(p), Some(o)) if o.file == file && o.stream == "Polygons6" && o.index == i => Some((p, it)),
            _ => None,
        }) else {
            continue; // Deleted, which is warned about with the other deletions.
        };
        // An import from before there was a shelf holds it on the board, empty and never poured.
        if !shelved && pour.fill.is_empty() && pour.poured == 0 {
            continue;
        }
        let k = i as usize;
        if k >= doc.polygons().len() {
            continue;
        }
        set_bool(&mut doc.polygons_mut()[k], "SHELVED", shelved);
        wrote.push(i);
        let name = &pour.name;
        if !shelved {
            report.warnings.push(format!("{file}: polygon {name} was restored, and its fill is not written back: repour it in Altium (Tools > Polygon Pours > Repour All) before making outputs"));
            continue;
        }
        let mine = Some(i as u16);
        for stream in ["Regions6", "ShapeBasedRegions6"] {
            let rs = if stream == "Regions6" { doc.regions() } else { doc.shape_regions() };
            let idx: Vec<usize> = rs.iter().enumerate().filter(|(_, r)| r.polygon() == mine).map(|(n, _)| n).collect();
            if !idx.is_empty() {
                *report.deleted.entry(stream.into()).or_default() += idx.len();
                delete(doc, stream, &idx);
            }
        }
        // A hatched polygon's copper is tracks and arcs, imported as their own objects.
        if doc.tracks().iter().any(|t| t.polygon() == mine) || doc.arcs().iter().any(|a| a.polygon() == mine) {
            report.warnings.push(format!("{file}: polygon {name} is shelved, but its hatching tracks are still in the file: shelve it in Altium too (Tools > Polygon Pours)"));
        }
    }
    wrote
}

/// The pours of `b` from the polygons of `file`, by record. Not those on internal planes, whose
/// number means nothing.
fn numbered<'a>(b: &'a Board, file: &'a str) -> impl Iterator<Item = (usize, &'a Pour)> {
    b.items.iter().chain(&b.shelved).filter_map(move |it| match (&it.kind, &it.origin) {
        (Kind::Pour(p), Some(o)) if o.file == file && o.stream == "Polygons6" && !matches!(p.layer, Layer::Plane(_)) => Some((o.index as usize, p)),
        _ => None,
    })
}

/// A board imported before the import put inner pours first ([`coppercraft_pour::inner_first`])
/// has the numbers of the file, and so has `reference` then: that is no change made here.
pub(super) fn file_orders(board: &Board, reference: &mut Board, doc: &PcbDoc, file: &str) {
    let polys = doc.polygons();
    let raw = |i: usize| polys.get(i).map(|r| crate::pcb::pour_order(r, i));
    if numbered(board, file).any(|(i, p)| raw(i) != Some(p.order)) {
        return;
    }
    let new: Vec<_> = numbered(reference, file).filter_map(|(i, p)| raw(i).filter(|n| *n != p.order).map(|n| (i, n))).collect();
    for it in reference.items.iter_mut().filter(|it| !new.is_empty() && matches!(it.kind, Kind::Pour(_))) {
        let at = it.origin.as_ref().filter(|o| o.stream == "Polygons6").map(|o| o.index as usize);
        if let (Some((_, n)), Kind::Pour(p)) = (new.iter().find(|x| Some(x.0) == at), &mut it.kind) {
            p.order = *n;
        }
    }
}

/// Write the pour order. While nobody changed it here the file keeps its numbers, also where the
/// import read others. Once a pour has another number, or there is a new one, all get those of the
/// board, or the file would mix two orders. Returns the polygons it wrote.
pub(super) fn write_orders(board: &Board, reference: &Board, doc: &mut PcbDoc, file: &str) -> Vec<u32> {
    let was: BTreeMap<usize, u32> = numbered(reference, file).map(|(i, p)| (i, p.order)).collect();
    let new = board.items.iter().chain(&board.shelved).any(|it| it.origin.is_none() && matches!(it.kind, Kind::Pour(_)));
    if !new && numbered(board, file).all(|(i, p)| was.get(&i).is_none_or(|n| *n == p.order)) {
        return vec![];
    }
    let polys = doc.polygons();
    let put: Vec<(usize, u32)> = numbered(board, file).filter(|(i, p)| polys.get(*i).is_some_and(|r| crate::pcb::pour_order(r, *i) != p.order)).map(|(i, p)| (i, p.order)).collect();
    for (i, n) in &put {
        doc.polygons_mut()[*i].set("POURINDEX", &n.to_string());
    }
    put.into_iter().map(|(i, _)| i as u32).collect()
}

/// The pours whose copper in the file, which is what Altium poured, no longer suits the board:
/// their fill is not the imported one, or something they are poured around or from changed.
/// Judged against `reference`, the board as the file has it, so an untouched board has none.
/// The areas of a split plane are left out: the file has no copper for them, Altium makes it.
pub(super) fn pours_to_repour(board: &Board, reference: &Board, doc: &PcbDoc, file: &str) -> Vec<String> {
    fn of<'a>(it: &'a Item, file: &str) -> Option<(u32, &'a Pour)> {
        match (&it.kind, &it.origin) {
            (Kind::Pour(p), Some(o)) if o.file == file && o.stream == "Polygons6" && !matches!(p.layer, Layer::Plane(_)) => Some((o.index, p)),
            _ => None,
        }
    }
    let was: BTreeMap<u32, &Pour> = reference.items.iter().filter_map(|it| of(it, file)).collect();
    if was.is_empty() {
        return vec![];
    }
    // Stamp the reference's pours, then ask which of those stamps the board's pours still match.
    // A pour's stamp depends on its own layer only, so the slow ones, of planes, are left out.
    let no_planes = |b: &Board| {
        let mut b = b.clone();
        b.items.retain(|it| !matches!(&it.kind, Kind::Pour(p) if matches!(p.layer, Layer::Plane(_))));
        b
    };
    let mut stamped = no_planes(reference);
    let ids: Vec<_> = stamped.items.iter().filter(|it| of(it, file).is_some()).map(|it| it.id).collect();
    coppercraft_pour::restamp(&mut stamped, &ids);
    let stamps: BTreeMap<u32, u64> = stamped.items.iter().filter_map(|it| of(it, file)).map(|(i, p)| (i, p.poured)).collect();
    let mut now = no_planes(board);
    for it in &mut now.items {
        let Some(&stamp) = of(it, file).and_then(|(i, _)| stamps.get(&i)) else { continue };
        if let Kind::Pour(p) = &mut it.kind {
            p.poured = stamp;
        }
    }
    let stale = coppercraft_pour::stale(&now);
    // A polygon with no copper in the file, poured solid or hatched, has nothing to be wrong.
    let has_copper = |i: u32, p: &Pour| !p.fill.is_empty()
        || doc.shape_regions().iter().any(|r| r.polygon() == Some(i as u16))
        || doc.tracks().iter().any(|t| t.polygon() == Some(i as u16))
        || doc.arcs().iter().any(|a| a.polygon() == Some(i as u16));
    now.items.iter().filter_map(|it| {
        let (i, p) = of(it, file)?;
        let was = *was.get(&i)?;
        (p.fill != was.fill || stale.contains(&it.id) && has_copper(i, was)).then(|| if p.name.is_empty() { i.to_string() } else { p.name.clone() })
    }).collect()
}

/// The voids the import made in internal planes from tracks, arcs and fills, by the record each
/// came from. [`by_origin`] leaves them out, so an edit to one is found here. (Voids from regions
/// are compared with the other regions.)
pub(super) fn voids<'a>(b: &'a Board, file: &str) -> BTreeMap<(&'a str, u32), Vec<(Layer, &'a Polygon)>> {
    let mut out: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for it in &b.items {
        if let (Some(Origin { file: f, stream, index }), Kind::Region { layer, polygon, kind: RegionKind::Cutout }) = (&it.origin, &it.kind)
            && f == file
            && matches!(stream.as_str(), "Tracks6" | "Arcs6" | "Fills6")
        {
            out.entry((stream.as_str(), *index)).or_default().push((*layer, polygon));
        }
    }
    out
}

/// `kind` without what [`write_pour`] never writes, a pour's fill and hash. An untouched pour must
/// not get there: opening its record for writing encodes the file anew.
pub(super) fn as_written(kind: &Kind) -> std::borrow::Cow<'_, Kind> {
    match kind {
        Kind::Pour(p) => std::borrow::Cow::Owned(Kind::Pour(Pour { fill: Default::default(), poured: 0, ..p.clone() })),
        _ => std::borrow::Cow::Borrowed(kind),
    }
}

/// The area below which a polygon leaves out a piece of copper, in squares of a ten-thousandth of
/// a mil, the unit `smallest_island` reads. Unset keeps every piece, so it is 0.
fn fmt_island(min_island: Option<i64>) -> String {
    let area = min_island.filter(|a| *a > 0).unwrap_or(0);
    format!("{:.6}", area as f64 / (2.54 * 2.54))
}

/// Append a new pour as a Polygons6 record, with its copper. `stale` is whether that no longer
/// suits the board, and none for a shelved pour.
pub(super) fn add_pour(doc: &mut PcbDoc, cv: &Conv, p: &Pour, net: Option<NetId>, stale: Option<bool>, file: &str, report: &mut Report) {
    let warn = |report: &mut Report, msg: &str| report.warnings.push(format!("{file}: new polygon {} {msg}", p.name));
    let Some(layer) = cv.layer(p.layer).map(|l| AL::from_id(l as u8)).and_then(v7_name) else {
        return warn(report, &format!("was not written: layer {:?} has no Altium signal layer in this file", p.layer));
    };
    let Some(net) = cv.net(net) else { return warn(report, "is on a net the file does not have and was not written") };
    if p.outline.len() < 3 {
        return warn(report, "has fewer than three corners and was not written");
    }
    let tf = |b: bool| if b { "TRUE" } else { "FALSE" };
    let mut kv: Vec<(String, String)> = [
        ("LAYER", layer),
        ("LOCKED", "FALSE".into()),
        ("POLYGONOUTLINE", "FALSE".into()),
        ("USERROUTED", "TRUE".into()),
        ("KEEPOUT", "FALSE".into()),
        ("UNIONINDEX", "0".into()),
        ("PRIMITIVELOCK", "TRUE".into()),
        ("POLYGONTYPE", "Polygon".into()),
        ("POUROVER", "TRUE".into()),
        // Of no net all copper is dead: Altium would drop what is kept here.
        ("REMOVEDEAD", tf(p.remove_islands && (net >= 0.0 || p.settings.remove_dead)).into()),
        ("GRIDSIZE", "5mil".into()),
        ("TRACKWIDTH", "8mil".into()),
        ("HATCHSTYLE", "Solid".into()),
        ("USEOCTAGONS", "FALSE".into()),
        ("MINPRIMLENGTH", "3mil".into()),
        ("SHELVED", tf(stale.is_none()).into()),
        ("REMOVEISLANDSBYAREA", "TRUE".into()),
        ("AREATHRESHOLD", fmt_island(p.settings.min_island)),
        ("NAME", crate::pcb::polygon_codes(&p.name)),
        ("POURINDEX", p.order.to_string()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    if net >= 0.0 {
        kv.insert(1, ("NET".into(), (net as u32).to_string()));
    }
    corners(&p.outline, &mut kv);
    doc.polygons_mut().push(PropRecord::from_pairs(&kv));
    *report.added.entry("Polygons6".into()).or_default() += 1;
    let Some(stale) = stale else { return };
    copper::add_fill(doc, cv, p.layer, &p.fill);
    *report.added.entry("Regions6".into()).or_default() += p.fill.len();
    if stale && p.fill.is_empty() {
        warn(report, "has no fill yet: pour it in Altium (Tools > Polygon Pours > Repour All) before making outputs");
    } else if stale {
        warn(report, "has copper that is out of date, written as it is: repour it here and export again, or in Altium (Tools > Polygon Pours > Repour All), before making outputs");
    }
}

/// The corners of a polygon record. Altium repeats the first one at the end.
pub(super) fn corners(outline: &[Point], kv: &mut Vec<(String, String)>) {
    for (k, q) in outline.iter().chain(outline.first()).enumerate() {
        for (key, v) in [("KIND", "0".to_string()), ("VX", fmt_mil(ap::nm_to_units(q.x))), ("VY", fmt_mil(ap::nm_to_units(q.y))), ("CX", "0mil".into()), ("CY", "0mil".into()), ("SA", fmt_float(0.0, "E")), ("EA", fmt_float(0.0, "E")), ("R", "0mil".into())] {
            kv.push((format!("{key}{k}"), v));
        }
    }
}
