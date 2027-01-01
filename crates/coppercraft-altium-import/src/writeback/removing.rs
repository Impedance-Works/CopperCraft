//! Objects deleted from a board since the import, and the pad flags that go with them.

use super::*;

/// `PRIMITIVEOBJECTID` of a primitive stream in the per-primitive information streams.
pub(crate) fn object_id(stream: &str) -> &'static str {
    match stream {
        "Tracks6" => "Track",
        "Arcs6" => "Arc",
        "Vias6" => "Via",
        "Pads6" => "Pad",
        "Fills6" => "Fill",
        "Texts6" => "Text",
        "Regions6" | "ShapeBasedRegions6" => "Region",
        "ComponentBodies6" => "ComponentBody",
        "Components6" => "Component",
        _ => "",
    }
}

pub(super) fn remove_at<T>(v: &mut Vec<T>, gone: &BTreeSet<usize>) {
    let mut k = 0;
    v.retain(|_| {
        k += 1;
        !gone.contains(&(k - 1))
    });
}

/// Remove records `idx` of `stream` and renumber what refers to the ones after them.
/// Header counts follow when the document is encoded.
pub(super) fn delete(doc: &mut PcbDoc, stream: &str, idx: &[usize]) {
    let gone: BTreeSet<usize> = idx.iter().copied().collect();
    // A region in both streams is one object: its information is numbered once, with the shape
    // based stream, which deletes after Regions6.
    let paired = stream == "Regions6" && !doc.shape_regions().is_empty();
    match stream {
        "Tracks6" => remove_at(doc.tracks_mut(), &gone),
        "Arcs6" => remove_at(doc.arcs_mut(), &gone),
        "Vias6" => remove_at(doc.vias_mut(), &gone),
        "Pads6" => remove_at(doc.pads_mut(), &gone),
        "Fills6" => remove_at(doc.fills_mut(), &gone),
        "Texts6" => remove_at(doc.texts_mut(), &gone),
        "Regions6" => remove_at(doc.regions_mut(), &gone),
        "ShapeBasedRegions6" => remove_at(doc.shape_regions_mut(), &gone),
        "ComponentBodies6" => remove_at(doc.bodies_mut(), &gone),
        "ShapeBasedComponentBodies6" => remove_at(doc.shape_bodies_mut(), &gone),
        "Components6" => {
            parts::close_lists(doc, &gone);
            remove_at(doc.components_mut(), &gone);
            parts::renumber(doc, &gone);
        }
        _ => return,
    }
    if !paired {
        close_up(doc, object_id(stream), &gone);
    }
}

/// Records `gone` of kind `object` ("Track", "Rule") were removed: give every record that names
/// one by number its new number. Information about a removed object goes with it, as does a
/// violation or waiver of one. A dimension stays, attached to nothing there.
pub(super) fn close_up(doc: &mut PcbDoc, object: &str, gone: &BTreeSet<usize>) {
    /// False when the number under `key` is of a removed record.
    fn follow<const P: usize>(r: &mut PropRec<P>, key: &str, gone: &BTreeSet<usize>) -> bool {
        let Some(k) = r.get_i64(key).and_then(|k| usize::try_from(k).ok()) else { return true };
        let before = gone.range(..k).count();
        if before > 0 && !gone.contains(&k) {
            r.set(key, &(k - before).to_string());
        }
        !gone.contains(&k)
    }
    let is = |v: Option<String>| v.is_some_and(|v| !object.is_empty() && v.eq_ignore_ascii_case(object));
    for (name, data) in &mut doc.streams {
        match data {
            ap::Data::Props(r) if INDEXED.contains(&name.as_str()) => r.items.retain_mut(|r| !is(r.get("PRIMITIVEOBJECTID")) || follow(r, "PRIMITIVEINDEX", gone)),
            // WaivedViolations, and a stream for each kind of violation.
            ap::Data::Props(r) if r.items.first().is_some_and(|r| r.contains("RULEINDEX")) => r.items.retain_mut(|r| {
                (object != "Rule" || follow(r, "RULEINDEX", gone)) && [1, 2].into_iter().all(|n| !["ID", "KIND"].iter().any(|k| is(r.get(&format!("PRIM{n}{k}")))) || follow(r, &format!("PRIM{n}INDEX"), gone))
            }),
            ap::Data::Rules(r) if name == "Dimensions6" => {
                for r in &mut r.items {
                    let ends = (0..).take_while(|n| r.contains(&format!("REFERENCE{n}PRIM"))).count();
                    for n in 0..ends {
                        let key = |k: &str| format!("REFERENCE{n}{k}");
                        if is(r.get(&key("OBJECTSTRING"))) && !follow(r, &key("PRIM"), gone) {
                            // As Altium writes an end that is on no object.
                            [("PRIM", "-1"), ("OBJECTID", "-1"), ("OBJECTSTRING", "NoObject"), ("ANCHOR", "-1")].iter().for_each(|(k, v)| r.set(&key(k), v));
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// Altium's ids of the inner `layers` a record can have no pad on.
pub(super) fn mid_ids(cv: &Conv, layers: &[Layer]) -> Vec<u8> {
    layers.iter().filter_map(|&l| cv.layer(l)).map(|id| id as u8).filter(|id| (2..=31).contains(id)).collect()
}

/// Set via or pad record `n` to have no pad on the inner `layers`. Flags for layers the file does
/// not use are kept. False when the record cannot hold them.
pub(super) fn put_pad_flags(doc: &mut PcbDoc, cv: &Conv, stream: &str, n: usize, layers: &[Layer]) -> bool {
    let pad = stream == "Pads6";
    let had = if pad { doc.pads()[n].unused_layer_ids() } else { doc.vias()[n].unused_layer_ids() };
    let mut ids: Vec<u8> = had.iter().copied().filter(|id| !cv.cx.copper.contains(id)).collect();
    ids.extend(mid_ids(cv, layers));
    ids.sort_unstable();
    ids.dedup();
    ids == had || if pad { doc.pads_mut()[n].set_unused_layer_ids(&ids) } else { doc.vias_mut()[n].set_unused_layer_ids(&ids) }
}

/// The inner layers each via and pad of the board has no pad on, by its item.
pub(super) fn removed_pads(board: &Board) -> BTreeMap<coppercraft_model::Id, BTreeSet<Layer>> {
    let parts: std::collections::HashMap<_, _> = board.components.iter().map(|c| (c.id, c)).collect();
    let mut out = BTreeMap::new();
    for s in board.stripped.iter().filter(|s| !s.layers.is_empty()) {
        let layers: BTreeSet<Layer> = s.layers.iter().copied().collect();
        let Some(name) = &s.pad else {
            out.insert(s.id, layers);
            continue;
        };
        for i in parts.get(&s.id).iter().flat_map(|c| &c.footprint.items) {
            if matches!(&i.kind, Kind::Pad(p) if p.name == *name) {
                out.insert(i.id, layers.clone());
            }
        }
    }
    out
}

/// The vias and pads whose removed pads changed since the import get new flags in their records; every
/// other record is left alone. `cur` and `old` are the board's and the original's items by
/// record. Returns the vias whose records could not hold them, and how many others lose pads here
/// with no [`ap::Via::has_removed_entry`]: no Altium file seen has flags without it, so what Altium
/// does with them is not known.
pub(super) fn write_pad_flags(board: &Board, reference: &Board, doc: &mut PcbDoc, cv: &Conv, cur: &BTreeMap<(String, u32), (&Item, Option<Placement>)>, old: &BTreeMap<(String, u32), (&Item, Option<Placement>)>, report: &mut Report) -> (Vec<coppercraft_model::Id>, usize) {
    let (mut failed, mut unsure) = (vec![], 0);
    let (now, then) = (removed_pads(board), removed_pads(reference));
    for (key, &(it, pl)) in cur {
        let Some(&(was, wpl)) = old.get(key) else { continue };
        let layers = now.get(&it.id);
        if !matches!((key.0.as_str(), &it.kind), ("Vias6", Kind::Via(_)) | ("Pads6", Kind::Pad(_))) || layers == then.get(&was.id) {
            continue;
        }
        let layers: Vec<Layer> = layers.into_iter().flatten().copied().collect();
        let via = |doc: &PcbDoc| (key.0 == "Vias6").then(|| doc.vias()[key.1 as usize].clone());
        let had = via(doc).map_or(vec![], |v| v.unused_layer_ids());
        if !put_pad_flags(doc, cv, &key.0, key.1 as usize, &layers) {
            failed.push(it.id);
        } else if it.kind == was.kind && it.net == was.net && pl == wpl {
            // Not already counted as edited.
            *report.changed.entry(key.0.clone()).or_default() += 1;
        }
        unsure += usize::from(via(doc).is_some_and(|v| !v.has_removed_entry() && v.unused_layer_ids().iter().any(|id| !had.contains(id))));
    }
    (failed, unsure)
}

/// The vias and through-hole pads in `unflagged` have inner pads removed, and are written full: say
/// where. And say how many vias (`unsure`) may be read as full.
pub(super) fn warn_full_pads(board: &Board, unflagged: &[coppercraft_model::Id], unsure: usize, file: &str, report: &mut Report) {
    if unsure > 0 {
        let vias = if unsure == 1 { "1 via".into() } else { format!("{unsure} vias") };
        report.warnings.push(format!("{file}: the removed inner pads of {vias} may come back in Altium, where they can short to copper poured close to them: run Remove Unused Pad Shapes there and repour before making fab files"));
    }
    let removed = removed_pads(board);
    let items = board.items.iter().map(|i| (&**i, None)).chain(board.components.iter().flat_map(|c| c.footprint.items.iter().map(|i| (i, Some(c.placement.xf())))));
    let full: Vec<String> = items
        .filter(|(i, _)| unflagged.contains(&i.id) && removed.contains_key(&i.id))
        .filter_map(|(i, pl)| {
            let at = match &i.kind {
                Kind::Via(v) => v.at,
                Kind::Pad(p) => p.at,
                _ => return None,
            };
            let p = pl.map_or(at, |p| p.apply(at));
            Some(format!("({:.3}, {:.3}) mm", p.x as f64 / 1e6, p.y as f64 / 1e6))
        })
        .collect();
    if !full.is_empty() {
        let more = if full.len() > 5 { format!(" and {} more", full.len() - 5) } else { String::new() };
        let at = full[..full.len().min(5)].join(", ");
        report.warnings.push(format!("{file}: {} vias or through-hole pads have inner pads removed that the written file still has full (their records have no place for it), so they can short to copper placed near them: do Remove Unused Pad Shapes in Altium and run its DRC before making outputs: at {at}{more}", full.len()));
    }
}
