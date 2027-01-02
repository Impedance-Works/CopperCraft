//! Objects added to a board since the import.

use super::*;

/// Append everything that has no Altium origin: free primitives and pours, new components with
/// every primitive of their footprint, and new primitives of the others, each with a fresh unique
/// id. `place` has the record of a component that is in the file, and whether its footprint is new.
/// Returns the new vias whose records could not hold their removed pads.
pub(super) fn add_new(board: &Board, known: &copper::Known, doc: &mut PcbDoc, cv: &Conv, (file, report): (&str, &mut Report), place: impl Fn(&coppercraft_model::pcb::Component) -> Option<(usize, bool)>, added_records: &mut BTreeMap<coppercraft_model::Id, (String, usize)>) -> Vec<coppercraft_model::Id> {
    let (mut regions, mut dimensions) = (0, 0);
    let mut unflagged = vec![];
    let removed = removed_pads(board);
    let rules = connect::Rules::of(board);
    let mut fresh = Fresh::new(doc, known);
    let locked = board.locked_ids();
    for it in board.items.iter().filter(|it| it.origin.is_none()) {
        match &it.kind {
            Kind::Pour(p) => {
                if !pour_locked(doc, locked.contains(&it.id), |doc| add_pour(doc, cv, p, it.net, Some(known.stale.contains(&it.id)), file, report)) {
                    report.left.insert(it.id);
                }
            }
            Kind::Region { layer, polygon, kind } if copper::add_region(doc, cv, None, *layer, polygon, *kind, cv.net(it.net)) => {
                known.keep_out(doc, None, it);
                *report.added.entry("Regions6".into()).or_default() += 1;
            }
            Kind::Region { .. } => {
                regions += 1;
                report.left.insert(it.id);
            }
            Kind::Dimension(_) => {
                dimensions += 1;
                report.left.insert(it.id);
            }
            _ => {
                fresh.locked = locked.contains(&it.id);
                match add_item(doc, cv, it, None, removed.get(&it.id), file, &mut fresh) {
                    Err(e) => {
                        report.warnings.push(format!("{file}: a new {} was not written: {e}", kind_name(&it.kind)));
                        report.left.insert(it.id);
                    }
                    Ok(flagged) => {
                        rules.fill(doc, it, None);
                        unflagged.extend((!flagged).then_some(it.id));
                        let stream = stream_of(&it.kind);
                        let index = match stream {
                            "Tracks6" => doc.tracks().len().checked_sub(1),
                            "Arcs6" => doc.arcs().len().checked_sub(1),
                            _ => None,
                        };
                        if let Some(index) = index {
                            added_records.insert(it.id, (stream.to_string(), index));
                        }
                        *report.added.entry(stream.into()).or_default() += 1;
                    }
                }
            }
        }
    }
    for it in board.shelved.iter().filter(|it| it.origin.is_none()) {
        if let Kind::Pour(p) = &it.kind && !pour_locked(doc, locked.contains(&it.id), |doc| add_pour(doc, cv, p, it.net, None, file, report)) {
            report.left.insert(it.id);
        }
    }
    for c in &board.components {
        let (ci, redrawn) = match (&c.origin, place(c)) {
            (Some(_), Some((ci, _))) if ci >= doc.components().len() => continue,
            (Some(_), Some(at)) => at,
            (Some(_), None) => continue,
            (None, _) => {
                let ci = doc.components().len();
                if ci >= 0xFFFF {
                    report.warnings.push(format!("{file}: {} was not written: the file has no room for more components", c.designator));
                    report.left.insert(c.id);
                    continue;
                }
                report.warnings.extend(bars(file, c));
                let rec = component_record(&mut fresh, c, file, ci);
                doc.components_mut().push(rec);
                *report.added.entry("Components6".into()).or_default() += 1;
                (ci, true)
            }
        };
        let owner = Owner { index: ci as u16, c, flip: board.flip() };
        let hidden: Vec<Item> = part_texts::hidden(c, known).filter(|_| redrawn).collect();
        for it in c.footprint.items.iter().filter(|it| c.origin.is_none() || it.origin.is_none()).chain(&hidden) {
            // Filled shapes go with the part: a pin 1 mark, a thermal pad's paste windows, copper, a pour cutout.
            if let Kind::Region { layer, polygon, kind } = &it.kind
                && copper::add_region(doc, cv, Some(owner), *layer, polygon, *kind, cv.net(it.net))
            {
                known.keep_out(doc, Some(c.id), it);
                *report.added.entry("Regions6".into()).or_default() += 1;
                continue;
            }
            if matches!(it.kind, Kind::Region { .. } | Kind::Pour(_)) {
                regions += 1;
                report.left.insert(it.id);
                continue;
            }
            fresh.locked = locked.contains(&it.id);
            match add_item(doc, cv, it, Some(owner), removed.get(&it.id), file, &mut fresh) {
                Ok(flagged) => {
                    rules.fill(doc, it, Some(owner));
                    unflagged.extend((!flagged).then_some(it.id));
                    *report.added.entry(stream_of(&it.kind).into()).or_default() += 1;
                }
                Err(e) => {
                    report.warnings.push(format!("{file}: a {} of {} was not written: {e}", kind_name(&it.kind), c.designator));
                    report.left.insert(it.id);
                }
            }
        }
    }
    if regions > 0 {
        report.warnings.push(format!("{file}: {regions} new regions were not written (a board cutout with a hole in it, a pour inside a part, or a shape on a layer this file does not have): draw them in Altium"));
    }
    if dimensions > 0 {
        let what = if dimensions == 1 { "1 dimension was" } else { &format!("{dimensions} dimensions were") };
        report.warnings.push(format!("{file}: {what} not written: place what you need in Altium with Place > Dimension"));
    }
    unflagged
}

fn stream_of(k: &Kind) -> &'static str {
    match k {
        Kind::Track { .. } => "Tracks6",
        Kind::Arc { .. } => "Arcs6",
        Kind::Via(_) => "Vias6",
        Kind::Pad(_) => "Pads6",
        Kind::Fill { .. } => "Fills6",
        Kind::Text(_) => "Texts6",
        Kind::Pour(_) => "Polygons6",
        _ => "Regions6",
    }
}

pub(super) fn kind_name(k: &Kind) -> &'static str {
    match k {
        Kind::Track { .. } => "track",
        Kind::Arc { .. } => "arc",
        Kind::Via(_) => "via",
        Kind::Pad(_) => "pad",
        Kind::Fill { .. } => "fill",
        Kind::Text(_) => "text",
        Kind::Pour(_) => "pour",
        // Dimensions6 is not read or written yet.
        Kind::Dimension(_) => "dimension",
        _ => "region",
    }
}

/// Append one primitive. Free tracks, arcs and vias copy a free record of the file when it has
/// one (so flags we do not model keep the file's habits); everything else is built from scratch.
/// On the keepout layer everything is a keepout; `fresh` knows those on a copper layer.
fn add_item(doc: &mut PcbDoc, cv: &Conv, it: &Item, owner: Option<Owner>, removed: Option<&BTreeSet<Layer>>, file: &str, fresh: &mut Fresh) -> Result<bool, String> {
    use ap::build;
    let keepout = fresh.known.keepouts.contains(&it.id);
    let kinds = fresh.known.kinds(owner.map(|o| o.c.id), it.id);
    let pl = owner.map(|o| o.c.placement.xf());
    if let Some(e) = on_plane(&it.kind).filter(|_| !fresh.known.negative) {
        return Err(e);
    }
    let f = fields(cv, it, pl)?;
    let stream = stream_of(&it.kind);
    let free = |p: &ap::Prim| p.sub(0).get(5..9) == Some(&[0xFF; 4][..]);
    let n = match &it.kind {
        Kind::Track { .. } => {
            let t = doc.tracks().iter().find(|t| owner.is_none() && free(t.prim())).cloned().unwrap_or_else(build::track);
            doc.tracks_mut().push(t);
            doc.tracks().len() - 1
        }
        Kind::Arc { .. } => {
            let t = doc.arcs().iter().find(|t| owner.is_none() && free(t.prim())).cloned().unwrap_or_else(build::arc);
            doc.arcs_mut().push(t);
            doc.arcs().len() - 1
        }
        Kind::Via(_) => {
            // One with all its pads: which are removed is the new via's own.
            let t = doc.vias().iter().find(|t| owner.is_none() && free(t.prim()) && t.unused_layer_ids().is_empty()).cloned().unwrap_or_else(build::via);
            doc.vias_mut().push(t);
            doc.vias().len() - 1
        }
        Kind::Pad(p) => {
            if p.name.len() > 255 {
                return Err("its name is longer than 255 letters".into());
            }
            doc.pads_mut().push(build::pad(&p.name));
            doc.pads().len() - 1
        }
        Kind::Fill { .. } => {
            doc.fills_mut().push(build::fill());
            doc.fills().len() - 1
        }
        Kind::Text(t) => {
            let (s, role) = part_texts::role(it, t, owner.map(|o| o.c), fresh.known);
            let wide = fresh.wide;
            fresh.wide += 1;
            doc.wide_strings_mut().push(build::wide_string(wide, &s));
            let mut x = build::text(&s, wide, role);
            x.set_true_type(true_type(t));
            if let Some(b) = &t.text_box {
                x.set_text_box(ap::nm_to_units(b.width), ap::nm_to_units(b.height), b.justify);
            }
            doc.texts_mut().push(x);
            doc.texts().len() - 1
        }
        _ => return Err("this kind of object is not written yet".into()),
    };
    let comp = owner.map(|o| o.index);
    let none = 0xFFFFu16.to_le_bytes();
    match stream {
        "Tracks6" => {
            let t = &mut doc.tracks_mut()[n];
            t.patch(5, &none);
            t.set_union_index(0);
            t.set_component(comp);
        }
        "Arcs6" => {
            let t = &mut doc.arcs_mut()[n];
            t.patch(5, &none);
            t.set_union_index(0);
            t.set_component(comp);
        }
        "Vias6" => {
            let t = &mut doc.vias_mut()[n];
            t.patch(5, &none);
            t.set_component(comp);
        }
        "Pads6" => doc.pads_mut()[n].set_component(comp),
        "Fills6" => doc.fills_mut()[n].set_component(comp),
        _ => doc.texts_mut()[n].set_component(comp),
    }
    for (k, v) in f.iter().enumerate() {
        put(doc, stream, n, k, *v);
    }
    let mut flagged = true;
    let removed: Vec<Layer> = removed.into_iter().flatten().copied().collect();
    match &it.kind {
        Kind::Via(_) => {
            let t = &mut doc.vias_mut()[n];
            build::simple_via(t);
            t.set_removed_entry(!mid_ids(cv, &removed).is_empty());
            t.set_locked(fresh.locked);
            flagged = put_pad_flags(doc, cv, stream, n, &removed);
        }
        Kind::Pad(p) => {
            let t = &mut doc.pads_mut()[n];
            // Top, middle and bottom stack when the sides differ.
            build::set_pad_mode(t, u8::from(!same_on_every_layer(&f)));
            if let Some(slot) = p.hole.as_ref().and_then(|h| h.slot) {
                build::set_pad_slot(t, ap::nm_to_units(slot), 0.0);
            }
            flagged = put_pad_flags(doc, cv, stream, n, &removed);
        }
        Kind::Track { layer, .. } => {
            let t = &mut doc.tracks_mut()[n];
            keepout::set(t, keepout || *layer == Layer::KeepOut, keepout::TRACK, kinds);
            t.set_locked(fresh.locked);
        }
        Kind::Arc { layer, .. } => {
            let t = &mut doc.arcs_mut()[n];
            keepout::set(t, keepout || *layer == Layer::KeepOut, keepout::ARC, kinds);
            t.set_locked(fresh.locked);
        }
        Kind::Fill { layer, .. } => {
            let t = &mut doc.fills_mut()[n];
            keepout::set(t, keepout || *layer == Layer::KeepOut, keepout::FILL, kinds);
            t.set_locked(fresh.locked);
        }
        _ => {}
    }
    fresh.give_unique_id(doc, stream, n, file);
    Ok(flagged)
}

/// A Components6 record for a new component. Its unique id links it to the schematic part with
/// the same id (see [`altium_id`]).
fn component_record(fresh: &mut Fresh, c: &coppercraft_model::pcb::Component, file: &str, ci: usize) -> PropRecord {
    let id = fresh.id(&format!("{file}/Components6/{ci}"));
    let tf = |b: bool| if b { "TRUE" } else { "FALSE" };
    let pl = c.placement;
    // One with a backslash already is Altium's path to the part.
    let source = if c.unique_id.is_empty() || c.unique_id.starts_with('\\') { c.unique_id.clone() } else { format!("\\{}", altium_id(&c.unique_id)) };
    let mut kv: Vec<(&str, String)> = vec![
        ("SELECTION", "FALSE".into()),
        ("LAYER", if pl.mirror { "BOTTOM" } else { "TOP" }.into()),
        ("LOCKED", tf(c.locked).into()),
        ("POLYGONOUTLINE", "FALSE".into()),
        ("USERROUTED", "TRUE".into()),
        ("KEEPOUT", "FALSE".into()),
        ("UNIONINDEX", "0".into()),
        ("PRIMITIVELOCK", "TRUE".into()),
        ("X", fmt_mil(ap::nm_to_units(pl.at.x))),
        ("Y", fmt_mil(ap::nm_to_units(pl.at.y))),
        ("PATTERN", c.footprint.name.clone()),
        ("NAMEON", tf(part_texts::shows(c, true, fresh.known)).into()),
        ("COMMENTON", tf(part_texts::shows(c, false, fresh.known)).into()),
        ("GROUPNUM", "0".into()),
        ("COUNT", "0".into()),
        ("ROTATION", fmt_float(norm(pl.rotation), "E")),
        ("HEIGHT", param(c, COMPONENT_HEIGHT).unwrap_or("0mil").into()),
        ("NAMEAUTOPOSITION", "0".into()),
        ("COMMENTAUTOPOSITION", "0".into()),
        ("UNIQUEID", id),
        ("SOURCEDESIGNATOR", c.designator.clone()),
        ("SOURCEUNIQUEID", source),
        ("SOURCELIBREFERENCE", c.footprint.name.clone()),
        ("SOURCEDESCRIPTION", param(c, "Description").unwrap_or_default().into()),
        ("FOOTPRINTDESCRIPTION", c.footprint.description.clone()),
    ];
    if let Some(Ok(Some((k, n)))) = c.kind().map(crate::part_type::field) {
        kv.push((k, n.to_string()));
    }
    PropRecord::from_pairs(&kv)
}

/// Run `add`, and lock the pour record it adds, if `locked` and it added one.
fn pour_locked(doc: &mut PcbDoc, locked: bool, add: impl FnOnce(&mut PcbDoc) -> bool) -> bool {
    let before = doc.polygons().len();
    let added = add(doc);
    if locked && let Some(pr) = doc.polygons_mut().get_mut(before) {
        pr.set("LOCKED", "TRUE");
    }
    added
}
