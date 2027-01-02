//! The footprint side of the part editor: pads, graphics, the courtyard and the wizard.

use super::*;

pub(super) fn all() -> Vec<&'static Command> {
    vec![&PART_PAD_ADD, &PART_PAD_ARRAY, &PART_PAD_SET, &PART_PADS_SET, &PART_PAD_REMOVE, &PART_GRAPHIC_ADD, &PART_COURTYARD_FIT, &PART_SILK_TRIM, &PART_FOOTPRINT_GENERATE, &PART_SYMBOL_FROM_PINS]
}

// ---- footprint

cmd!(PART_PAD_ADD, "part.pad.add", "Place Pad", "Add a pad to an open part's footprint. SMD by default; give `hole` (a drill diameter above 0) for a plated through-hole pad, or 0 for SMD. `name` (matching a pin number) defaults to the next free number and may be the same as another pad's (such as four shield tabs named SH); `shared_with` in the result says how many other pads share it. `shape` is rect, round, roundrect (SMD default) or octagon, and `layer` is top (default) or bottom copper for a surface pad; a pad with a hole goes through every layer. A non-plated hole may be exactly as big as its pad; a plated one needs a ring. The stack: `mask` and `paste` expansions (a length, negative shrinks; \"rule\" follows the board rules), `corner` (a rounded rectangle's corner, 0 to 100 percent), `slot` (a through-hole's slot length along the pad's own X axis, longer than the hole; the drill is across Y), `plated` (default true) and, for a through-hole pad, `mid_size` and `mid_shape` when the inner copper layers differ from the top, and `bottom_size` and `bottom_shape` when the bottom side does ([0, 0] is the same as the top again).", edits: true,
    example: json!({"part": "RES-0603-WIDE", "at": ["-0.8mm", "0mm"], "size": ["0.9mm", "1mm"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, at: P, size: P, name: Option<String>, shape: Option<String>, hole: Option<Len>, layer: Option<String>, #[serde(default)] angle: f64, #[serde(flatten)] stack: Stack }
        let a: A = params("part.pad.add", v)?;
        let p = draw(s, &a.part)?;
        let name = a.name.unwrap_or_else(|| next_number(pads(&p.footprint).map(|p| p.name.as_str())));
        let mut pad = make_pad(name.clone(), a.at.pt(), a.size.pt(), a.shape.as_deref(), a.hole.map(|h| h.0), a.angle)?;
        put_on_layer(&mut pad, pad_layer(a.layer.as_deref())?)?;
        a.stack.apply(&mut pad, a.shape.as_deref())?;
        let id = next_item_id(&p.footprint);
        p.footprint.items.push(pcb::Item { id: Id(id), origin: None, net: None, kind: pcb::Kind::Pad(pad) });
        let shared = pads(&p.footprint).filter(|q| q.name == name).count().saturating_sub(1);
        Ok(json!({"pad": name, "id": id, "shared_with": shared}))
    });

cmd!(PART_PAD_ARRAY, "part.pad.array", "Place Pad Array", "Add a row (or grid) of pads, as a header or an IC side: `count` pads from `at`, each `pitch` [dx, dy] on from the last, numbered from `start` (default: the next free number); a number another pad already has is refused. With `rows` and `row_pitch` it repeats the row, numbering on. Other fields as part.pad.add.", edits: true,
    example: json!({"part": "RES-0603-WIDE", "at": ["0mm", "0mm"], "count": 4, "pitch": ["2.54mm", "0mm"], "size": ["1.7mm", "1.7mm"], "hole": "1mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, at: P, count: usize, pitch: P, size: P, start: Option<u64>, #[serde(default = "one")] rows: usize, row_pitch: Option<P>, shape: Option<String>, hole: Option<Len>, layer: Option<String>, #[serde(default)] angle: f64, #[serde(flatten)] stack: Stack }
        fn one() -> usize {
            1
        }
        let a: A = params("part.pad.array", v)?;
        if a.count == 0 || a.rows == 0 || a.count.checked_mul(a.rows).is_none_or(|n| n > 1000) {
            return Err(Error::Refused("give `count` (and `rows`) from 1 up to 1000 pads in all".into()));
        }
        if a.rows > 1 && a.row_pitch.is_none() {
            return Err(Error::Refused("several `rows` need a `row_pitch` [dx, dy] between them".into()));
        }
        let p = draw(s, &a.part)?;
        let layer = pad_layer(a.layer.as_deref())?;
        let first = a.start.unwrap_or_else(|| next_number(pads(&p.footprint).map(|p| p.name.as_str())).parse().unwrap_or(1));
        let (step, row, origin) = (a.pitch.pt(), a.row_pitch.map_or(pt(0, 0), P::pt), a.at.pt());
        let pos = |i: usize, r: usize| -> Result<Point> {
            let fit = |v: i128| i64::try_from(v).map_err(|_| Error::Refused("the pads go past the largest coordinate; give a smaller `pitch` or `row_pitch`".into()));
            let at = |o: i64, d: i64, n: usize| i128::from(o) + i128::from(d) * n as i128;
            Ok(pt(fit(at(origin.x, step.x, i) + i128::from(row.x) * r as i128)?, fit(at(origin.y, step.y, i) + i128::from(row.y) * r as i128)?))
        };
        let mut id = next_item_id(&p.footprint);
        let mut names = vec![];
        for r in 0..a.rows {
            for i in 0..a.count {
                let n = first.checked_add((r * a.count + i) as u64).ok_or_else(|| Error::Refused("the pad numbers go past the largest number; give a smaller `start`".into()))?;
                if pads(&p.footprint).any(|q| q.name == n.to_string()) {
                    return Err(Error::Refused(format!("`{}` already has pad {n}; give another `start`", p.id)));
                }
                let mut pad = make_pad(n.to_string(), pos(i, r)?, a.size.pt(), a.shape.as_deref(), a.hole.map(|h| h.0), a.angle)?;
                put_on_layer(&mut pad, layer)?;
                a.stack.apply(&mut pad, a.shape.as_deref())?;
                p.footprint.items.push(pcb::Item { id: Id(id), origin: None, net: None, kind: pcb::Kind::Pad(pad) });
                names.push(n.to_string());
                id += 1;
            }
        }
        Ok(json!({"pads": names}))
    });

/// Put a surface pad on the copper `layer` asked for. A pad with a hole stays on every layer.
fn put_on_layer(pad: &mut pcb::Pad, layer: Option<pcb::Layer>) -> Result<()> {
    match layer {
        Some(pcb::Layer::MultiLayer) if pad.hole.is_none() => Err(Error::Refused(format!("pad {} has no hole, so it cannot be on every layer (use top or bottom, or give it a `hole`)", pad.name))),
        Some(l) if pad.hole.is_none() => {
            pad.layer = l;
            Ok(())
        }
        _ => Ok(()),
    }
}

/// The fields part.pad.set and part.pads.set change; unset ones stay as they are. `id` is one pad's
/// footprint item, to change that pad alone when several share the name.
#[derive(Deserialize)]
struct PadChange { id: Option<u64>, name: Option<String>, at: Option<P>, size: Option<P>, shape: Option<String>, hole: Option<Len>, layer: Option<String>, angle: Option<f64>, #[serde(flatten)] stack: Stack }

/// The item ids of the pads of `p` called `name`.
fn named(p: &Part, name: &str) -> Vec<u64> {
    p.footprint.items.iter().filter(|i| matches!(&i.kind, pcb::Kind::Pad(q) if q.name == name)).map(|i| i.id.0).collect()
}

/// Change the pad with item `a.id`, or with none every pad of `p` in `named` (those called `pad_name`): the name
/// afterwards, the item ids of the pads changed, and how many other pads share the name.
fn set_pad(p: &mut Part, pad_name: &str, named: &[u64], a: &PadChange) -> Result<(String, Vec<u64>, usize)> {
    let id = p.id.clone();
    let mut same: Vec<(u64, &mut pcb::Pad)> = p.footprint.items.iter_mut().filter_map(|i| if let pcb::Kind::Pad(q) = &mut i.kind { named.contains(&i.id.0).then_some((i.id.0, q)) } else { None }).collect();
    let list = same.iter().map(|q| q.0.to_string()).collect::<Vec<_>>().join(", ");
    match (same.as_slice(), a.id) {
        ([], _) => return Err(Error::Refused(format!("`{id}` has no pad {pad_name} (part.get lists them)"))),
        (_, Some(i)) if !same.iter().any(|q| q.0 == i) => return Err(Error::Refused(format!("item {i} of `{id}` is not a pad named {pad_name}; the `id` can be {list} (part.get lists them)"))),
        ([first, _, ..], None) if a.at.is_some() => {
            return Err(Error::Refused(format!("`{id}` has {} pads named {pad_name}, and `at` moves only one: say which by its item id, such as {{\"pad\": \"{pad_name}\", \"id\": {}, \"at\": ...}}. The ids are {list} (part.get shows where each one is), and part.item.move moves them all together", same.len(), first.0)));
        }
        _ => {}
    }
    same.retain(|q| a.id.is_none_or(|i| i == q.0));
    let n = same.len();
    for (item, pad) in &mut same {
        **pad = changed(pad, a).map_err(|e| match e {
            Error::Refused(why) if n > 1 => Error::Refused(format!("{why} (item {item}, one of the {n} pads named {pad_name}, which all take this change; give an `id` to change one)")),
            e => e,
        })?;
    }
    let ids: Vec<u64> = same.iter().map(|q| q.0).collect();
    drop(same);
    let name = a.name.clone().unwrap_or_else(|| pad_name.into());
    let shared = pads(&p.footprint).filter(|q| q.name == name).count().saturating_sub(1);
    Ok((name, ids, shared))
}

/// `pad` with the fields of `a`.
fn changed(pad: &pcb::Pad, a: &PadChange) -> Result<pcb::Pad> {
    let (hole, keep_old_hole) = match a.hole {
        Some(h) if h.0 < 0 => return Err(Error::Refused(format!("a hole ({:.3} mm) must be more than 0; give 0 for a surface pad, or leave `hole` out", h.0 as f64 / 1e6))),
        Some(h) if h.0 == 0 => (None, false),
        Some(h) => (Some(h.0), false),
        None => match pad.hole.as_ref() {
            Some(h) if h.diameter <= 0 => (None, true),
            h => (h.map(|h| h.diameter), false),
        },
    };
    let shape = a.shape.clone().or_else(|| {
        Some(match pad.shape {
            pcb::PadShape::Rect => "rect",
            pcb::PadShape::Round => "round",
            pcb::PadShape::Octagon => "octagon",
            pcb::PadShape::RoundRect(_) => "roundrect",
        }.into())
    });
    let mut new = make_pad(a.name.clone().unwrap_or_else(|| pad.name.clone()), a.at.map_or(pad.at, P::pt), a.size.map_or(pad.size, P::pt), shape.as_deref(), hole, a.angle.unwrap_or(pad.angle))?;
    if keep_old_hole {
        new.hole = pad.hole.clone();
        new.layer = pcb::Layer::MultiLayer;
    }
    // A pad keeps its corner, slot, plating and bottom side unless they are given.
    if let (pcb::PadShape::RoundRect(c), pcb::PadShape::RoundRect(_), None) = (pad.shape, new.shape, &a.shape) {
        new.shape = pcb::PadShape::RoundRect(c);
    }
    if let (Some(h), Some(old)) = (new.hole.as_mut(), pad.hole.as_ref()) {
        (h.slot, h.plated) = (old.slot.filter(|l| *l > h.diameter), old.plated);
    }
    new.expansion = pad.expansion;
    (new.mid, new.bottom) = if new.hole.is_some() { (pad.mid, pad.bottom) } else { (None, None) };
    new.net = pad.net;
    // A surface pad stays on its side of the board unless `layer` says otherwise.
    if new.hole.is_none() && pad.hole.is_none() {
        new.layer = pad.layer;
    }
    put_on_layer(&mut new, pad_layer(a.layer.as_deref())?)?;
    a.stack.apply(&mut new, a.shape.as_deref())?;
    Ok(new)
}

cmd!(PART_PAD_SET, "part.pad.set", "Pad Properties", "Change a pad of an open part, found by name (`pad`; part.pads.set changes several in one step): `name`, `at`, `size`, `shape`, `hole` (a drill above 0 for through-hole, or 0 to make it SMD), `layer` (top or bottom for a surface pad), `angle`, and the stack fields of part.pad.add (`mask`, `paste`, `corner`, `slot`, `plated`, `mid_size`, `mid_shape`, `bottom_size`, `bottom_shape`). A new `name` may be one another pad has; `shared_with` in the result says how many other pads share it. Only the fields you give change. When several pads share the name (a thermal pad and its vias), the change goes to all of them, and `changed` in the result says how many; give one pad's footprint item `id` from part.get too to change that pad alone, which `at` needs. A slot runs along the pad's own X axis and the drill across Y; a non-plated hole may be exactly as big as its pad, while a plated one needs a ring.", edits: true,
    example: json!({"part": "RES-0603-WIDE", "pad": "1", "size": ["1.1mm", "1mm"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, pad: String, #[serde(flatten)] change: PadChange }
        let a: A = params("part.pad.set", v)?;
        let p = edit(s, &a.part)?;
        let ids = named(p, &a.pad);
        let (name, ids, shared) = set_pad(p, &a.pad, &ids, &a.change)?;
        Ok(json!({"pad": name, "changed": ids.len(), "shared_with": shared}))
    });

cmd!(PART_PADS_SET, "part.pads.set", "Edit Pads", "Change several pads of an open part's footprint in one step. `pads` lists them: a pad name (\"3\"), or an object {\"pad\": \"3\"} with that pad's own new fields. Fields of part.pad.set given beside `pads` (`size`, `shape`, `hole`, `angle`, `mask`, `paste`, ...) go to every pad listed, and a pad's own fields win. A pad's `name` and `at` are changed in its own object only. A name several pads share changes all of them; the item `id` of one (from part.get) in its own object changes that pad alone, which `at` needs. A slot runs along the pad's own X axis and the drill across Y. `changed` in the result says how many pads changed. If any pad is refused, nothing changes.", edits: true,
    example: json!({"part": "RES-0603-WIDE", "pads": ["1", {"pad": "2", "angle": 0}], "size": ["1.1mm", "1mm"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Row { Name(String), One { pad: String, #[serde(flatten)] change: serde_json::Map<String, Value> } }
        #[derive(Deserialize)]
        struct A { part: String, pads: Vec<Row>, #[serde(flatten)] all: serde_json::Map<String, Value> }
        // Each pad's fields are checked below, with the ones given beside `pads`.
        let a: A = params_part("part.pads.set", &v)?;
        if a.pads.is_empty() {
            return Err(Error::Refused("`pads` is empty: list the pads to change, such as [\"1\", \"2\"] (part.get shows them)".into()));
        }
        if let Some(k) = ["name", "at", "id"].into_iter().find(|k| a.all.contains_key(*k)) {
            return Err(Error::Refused(format!("`{k}` beside `pads` would give every pad the same one: put it in that pad's own object, such as {{\"pad\": \"1\", \"{k}\": ...}}")));
        }
        let p = edit(s, &a.part)?;
        let (mut done, mut changed) = (vec![], std::collections::BTreeSet::new());
        // A name is the one a pad had before this call, so two pads can swap names.
        let rows: Vec<_> = a.pads.into_iter().map(|row| {
            let (pad, own) = match row {
                Row::Name(pad) => (pad, Default::default()),
                Row::One { pad, change } => (pad, change),
            };
            let ids = named(p, &pad);
            (pad, ids, own)
        }).collect();
        for (pad, ids, own) in rows {
            let mut fields = a.all.clone();
            fields.extend(own);
            let (name, ids, _) = set_pad(p, &pad, &ids, &params("part.pads.set", Value::Object(fields))?)?;
            done.push(name);
            changed.extend(ids);
        }
        Ok(json!({"pads": done, "changed": changed.len()}))
    });

cmd!(PART_PAD_REMOVE, "part.pad.remove", "Delete Pad", "Remove every pad with the given name from an open part's footprint.", edits: true,
    example: json!({"part": "RES-0603-WIDE", "pad": "2"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, pad: String }
        let a: A = params("part.pad.remove", v)?;
        let p = edit(s, &a.part)?;
        let n = p.footprint.items.len();
        p.footprint.items.retain(|i| !matches!(&i.kind, pcb::Kind::Pad(q) if q.name == a.pad));
        if p.footprint.items.len() == n {
            return Err(Error::Refused(format!("`{}` has no pad {}", p.id, a.pad)));
        }
        Ok(json!({"pads": pads(&p.footprint).count()}))
    });

cmd!(PART_GRAPHIC_ADD, "part.graphic.add", "Place Footprint Graphic", "Draw on an open part's footprint: `shape` line (a to b, or through `points`), rect (four lines, corners a and b), arc (`centre`, `radius`, `start`, `end`), text (`text` at `at`, `height` default 1 mm, `angle`), fill (a solid rectangle, corners a and b, on top copper unless `layer` says), region (a solid polygon through 3 or more `points`, top copper unless `layer` says) or keepout (a polygon through `points` that no copper may enter; `layer` top for top copper only, else every layer). `layer` is silk (default), bottom silk, courtyard, assembly, mechanical1 to mechanical32, top, bottom, top_paste, bottom_paste, top_solder, bottom_solder, drill_guide, drill_drawing, keepout or multilayer. `layer` is any layer: lines, rects and arcs cannot go on an internal plane or multilayer; text cannot go on an internal plane, keepout or multilayer; a keepout goes on a copper layer or keepout. Width, above 0, defaults to 0.15 mm on silk and 0.05 mm on the courtyard. Returns the new item `ids`.", edits: true,
    example: json!({"part": "RES-0603-WIDE", "shape": "line", "a": ["-0.3mm", "0.7mm"], "b": ["0.3mm", "0.7mm"], "layer": "silk"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, shape: String, a: Option<P>, b: Option<P>, centre: Option<P>, radius: Option<Len>, #[serde(default)] start: f64, #[serde(default = "full")] end: f64, width: Option<Len>, layer: Option<String>, #[serde(default)] points: Vec<P>, at: Option<P>, text: Option<String>, height: Option<Len>, #[serde(default)] angle: f64 }
        let a: A = params("part.graphic.add", v)?;
        let shape = a.shape.to_ascii_lowercase().replace([' ', '-'], "_");
        let solid = matches!(shape.as_str(), "fill" | "region" | "solid_region" | "keepout");
        let layer = match (&a.layer, shape.as_str()) {
            (None, "keepout") => pcb::Layer::KeepOut,
            (None, _) if solid => pcb::Layer::Copper(0),
            (l, _) => fp_layer(l.as_deref().unwrap_or("silk"))?,
        };
        let width = a.width.map_or(if layer == pcb::Layer::COURTYARD { 50_000 } else { 150_000 }, |w| w.0);
        if width <= 0 {
            return Err(Error::Refused("a footprint line's `width` must be more than 0, such as \"0.15mm\"".into()));
        }
        let cap = layer.title(2);
        let one_layer = |what: &str, layer: pcb::Layer| -> Result<()> {
            if layer == pcb::Layer::MultiLayer {
                return Err(Error::Refused(format!("a footprint {what} goes on one layer, not Multi-Layer: pick a layer tab such as Top Layer, Top Silkscreen or Mechanical 1")));
            }
            if matches!(layer, pcb::Layer::Plane(_)) {
                return Err(Error::Refused(format!("{cap} is an internal plane, which takes no {what}: put it on a signal layer or a drawing layer such as top_silk")));
            }
            Ok(())
        };
        let kinds: Vec<pcb::Kind> = match shape.as_str() {
            "line" | "polyline" if a.points.len() >= 2 => {
                one_layer("line", layer)?;
                let pts: Vec<Point> = a.points.iter().map(|p| p.pt()).collect();
                let kinds: Vec<_> = pts.windows(2).filter(|w| w[0] != w[1]).map(|w| pcb::Kind::Track { layer, a: w[0], b: w[1], width }).collect();
                if kinds.is_empty() {
                    return Err(Error::Refused("a line needs two different `points`".into()));
                }
                kinds
            }
            "line" => {
                one_layer("line", layer)?;
                let (x, y) = ends(a.a, a.b, &a.shape)?;
                vec![pcb::Kind::Track { layer, a: x, b: y, width }]
            }
            "rect" | "rectangle" => {
                one_layer("rect", layer)?;
                let (x, y) = ends(a.a, a.b, &a.shape)?;
                if x.x == y.x || x.y == y.y {
                    return Err(Error::Refused("a rect needs two corners that differ both ways".into()));
                }
                let c = [x, pt(y.x, x.y), y, pt(x.x, y.y)];
                (0..4).map(|k| pcb::Kind::Track { layer, a: c[k], b: c[(k + 1) % 4], width }).collect()
            }
            "arc" | "circle" => {
                one_layer("arc", layer)?;
                let (Some(c), Some(r)) = (a.centre, a.radius.filter(|r| r.0 > 0)) else { return Err(Error::Refused("an arc needs `centre` and a `radius` more than 0".into())) };
                vec![pcb::Kind::Arc { layer, arc: Arc::from_angles(c.pt(), r.0, a.start, a.end), width }]
            }
            "text" | "string" => {
                let text = a.text.clone().filter(|t| !t.trim().is_empty()).ok_or_else(|| Error::Refused("a text needs `text`, such as \"+\" or \"1\"".into()))?;
                let at = a.at.or(a.a).ok_or_else(|| Error::Refused("a text needs `at`, its lower left corner".into()))?.pt();
                if matches!(layer, pcb::Layer::Plane(_)) {
                    return Err(Error::Refused(format!("{cap} is an internal plane, which takes no text: put it on a signal layer, top_silk or mechanical1")));
                }
                if matches!(layer, pcb::Layer::KeepOut | pcb::Layer::MultiLayer) {
                    return Err(Error::Refused(format!("footprint text goes on one layer: top_silk, bottom_silk, a mechanical layer, top or bottom copper, or a paste or solder layer, not {cap}: pick one of those layer tabs")));
                }
                let height = a.height.map_or(mm(1.0), |h| h.0);
                if height <= 0 {
                    return Err(Error::Refused("text `height` must be more than 0, such as \"1mm\"".into()));
                }
                let stroke = a.width.map_or((height / 7).max(mm(0.1)), |w| w.0);
                let below = matches!(layer, pcb::Layer::BottomOverlay | pcb::Layer::BottomPaste | pcb::Layer::BottomSolder | pcb::Layer::Copper(1));
                vec![pcb::Kind::Text(pcb::Text { layer, at, text, height, width: None, stroke, angle: a.angle.rem_euclid(360.0), mirror: below, font: Default::default(), text_box: None, on_baseline: false })]
            }
            "fill" => {
                let (x, y) = ends(a.a, a.b, &a.shape)?;
                if x.x == y.x || x.y == y.y {
                    return Err(Error::Refused("a fill needs an area: corners `a` and `b` must differ both ways".into()));
                }
                vec![pcb::Kind::Fill { layer, a: pt(x.x.min(y.x), x.y.min(y.y)), b: pt(x.x.max(y.x), x.y.max(y.y)), angle: a.angle }]
            }
            "region" | "solid_region" | "keepout" => {
                let keep = shape == "keepout" || layer == pcb::Layer::KeepOut;
                let ring = super::super::areas::ring(&a.points, if keep { "keepout" } else { "region" })?;
                if keep && !matches!(layer, pcb::Layer::Copper(_) | pcb::Layer::KeepOut) {
                    return Err(Error::Refused(format!("a keepout goes on top copper (`layer`: top), another copper layer or the Keep-Out layer, not {cap}: pick a copper or Keep-Out layer tab")));
                }
                let kind = if keep { pcb::RegionKind::KeepOut } else { pcb::RegionKind::Copper };
                vec![pcb::Kind::Region { layer, polygon: coppercraft_model::geom::Polygon::new(ring), kind }]
            }
            k => return Err(Error::Refused(format!("`{k}` is not a footprint graphic (use line, rect, arc, text, fill, region or keepout)"))),
        };
        let p = draw(s, &a.part)?;
        let mut ids = vec![];
        for kind in kinds {
            let id = next_item_id(&p.footprint);
            p.footprint.items.push(pcb::Item { id: Id(id), origin: None, net: None, kind });
            ids.push(id);
        }
        Ok(json!({"ids": ids}))
    });

cmd!(PART_COURTYARD_FIT, "part.courtyard.fit", "Fit Courtyard", "Replace an open part's courtyard with a rectangle around its pads and its body outline (on an assembly or fabrication layer, or a 3D body), or around its silkscreen outline when nothing else shows the body; pin 1 marks do not count. `margin` is the space kept beyond that (default 0.25 mm, the IPC nominal). It changes only the courtyard, leaving silkscreen as it is.", edits: true,
    example: json!({"part": "RES-0603-WIDE"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, margin: Option<Len> }
        let a: A = params("part.courtyard.fit", v)?;
        let p = edit(s, &a.part)?;
        p.footprint.items.retain(|i| !matches!(&i.kind, pcb::Kind::Track { layer, .. } | pcb::Kind::Arc { layer, .. } if *layer == pcb::Layer::COURTYARD));
        let r: Rect = coppercraft_parts::tidy::fit_courtyard_rect(&p.footprint, a.margin.map_or(coppercraft_parts::tidy::COURTYARD_EXCESS, |m| m.0));
        if r.is_empty() {
            return Err(Error::Refused(format!("`{}` has no pads or body outline to fit a courtyard around; add pads first", p.id)));
        }
        let c = [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)];
        for k in 0..4 {
            let id = next_item_id(&p.footprint);
            p.footprint.items.push(pcb::Item { id: Id(id), origin: None, net: None, kind: pcb::Kind::Track { layer: pcb::Layer::COURTYARD, a: c[k], b: c[(k + 1) % 4], width: coppercraft_parts::tidy::COURTYARD_LINE } });
        }
        Ok(json!({"courtyard": [[r.min.x, r.min.y], [r.max.x, r.max.y]]}))
    });

cmd!(PART_SILK_TRIM, "part.silk.trim", "Trim Silkscreen", "Cut silkscreen lines off the pads of an open part's footprint, where they come within the silk-to-mask clearance of a pad (as a fab clips them). Returns `removed`, the length of silk taken away in nanometres. The part turns Unverified.", edits: true,
    example: json!({"part": "RES-0603-WIDE"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String }
        let a: A = params("part.silk.trim", v)?;
        let p = edit(s, &a.part)?;
        let removed = coppercraft_parts::tidy::trim_silk(&mut p.footprint, coppercraft_parts::tidy::MASK_EXPANSION + coppercraft_parts::tidy::SILK_TO_MASK);
        Ok(json!({"removed": removed}))
    });

cmd!(PART_FOOTPRINT_GENERATE, "part.footprint.generate", "Footprint Wizard", "Replace an open part's footprint with one worked out from the datasheet's package numbers by the IPC-7351B equations: pads, silk clear of the pads, pin 1 mark and the IPC courtyard. `density` is the IPC level: A (most copper, for hand soldering or wave), B (nominal, the default) or C (least, for dense boards); it sets the solder fillets and the courtyard excess. `kind` is chip, soic, tssop, msop, sot23, sot223, qfn, dfn, qfp, header or bga, or usbc for a 16 pin USB-C receptacle, which takes every number as the manufacturer's land drawing gives it (library.footprints shows an example with every key). `dims` holds the drawing's numbers in mm as [min, max] (or one number): pins, pitch, span (lead tip to tip), lead_len, lead_w, body, body_l, body_w, ep (exposed pad [w, h], numbered after the last lead as datasheets do, or `ep_name` such as \"EP\"), paste (exposed pad paste share, default 0.6); chip takes `size` like \"0603\". Missing numbers fall back to the JEDEC outline and are listed in the result. The numbers used are kept in the part for review, and the part stays Unverified until checked against the datasheet. Crystals and oscillators take kind osccc: the datasheet's recommended land as drawn (pins 4 or 2, pad_w, pad_h, pitch_x or gap_x, pitch_y or gap_y, body_l, body_w), and flat-lead diodes take kind sodfl the same way (pad 1 the cathode).", edits: true,
    example: json!({"part": "RES-0603-WIDE", "kind": "soic", "density": "B", "dims": {"pins": 8, "pitch": 1.27, "span": [5.8, 6.2], "lead_len": [0.4, 1.27], "lead_w": [0.31, 0.51]}}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, kind: String, #[serde(default)] dims: Value, #[serde(default)] density: String }
        let a: A = params("part.footprint.generate", v)?;
        crate::refuse_unknown("part.footprint.generate", "dims.", &a.dims, coppercraft_parts::ipc::dims_of(&a.kind))?;
        let density = coppercraft_parts::ipc::Density::parse(&a.density).map_err(Error::Refused)?;
        let (fp, record) = coppercraft_parts::ipc::generate_at(&a.kind, &a.dims, density).map_err(Error::Refused)?;
        let mut fp = fp;
        super::super::part_3d::add_estimated_body(&mut fp);
        let p = edit(s, &a.part)?;
        let count = pads(&fp).count();
        // A footprint open on its own keeps its name: the parts that link to it go by that.
        if super::super::footprint::is_footprint(&p.id) {
            fp.name = p.footprint.name.clone();
        }
        p.footprint = fp;
        p.footprint_source = Some(record.clone());
        let (no_pad, no_pin, warning) = pin_pad_mismatch(p);
        let mut out = json!({"footprint": p.footprint.name, "pads": count, "source": record, "pins_without_pads": no_pad, "pads_without_pins": if p.pins().next().is_some() { no_pin } else { vec![] }});
        if let Some(w) = warning.filter(|_| p.pins().next().is_some()) {
            out["warning"] = json!(w);
        }
        Ok(out)
    });

cmd!(PART_SYMBOL_FROM_PINS, "part.symbol.from_pins", "Symbol From Pin Table", "Replace an open part's symbol with a box laid out from its pin table, at the usual size (200 mil pins on the 100 mil grid): supply pins on top, ground pins (GND, VSS, V-) at the bottom, inputs on the left, outputs on the right, the rest filling the shorter side. Each side is grouped by type (inputs, outputs, open collector and tristate, bidirectional, passive) with an empty pitch between groups, in table order within a group. Give `pins` as [{number, name, type, side}] (type in, out, bidir, power, passive, open_collector, hiz; side left, right, top or bottom overrides the layout), or `table` as CSV or TSV pasted from a datasheet or spreadsheet, one pin a line: number, name, type, side (a header row and quotes are fine; each pin `number` is text or a number, not empty). If the footprint already has pads, `warning` names pins with no pad and pads with no pin.", edits: true,
    example: json!({"part": "RES-0603-WIDE", "pins": [{"number": "1", "name": "OUT", "type": "out"}, {"number": "2", "name": "V-", "type": "power"}, {"number": "3", "name": "IN+", "type": "in"}, {"number": "4", "name": "IN-", "type": "in"}, {"number": "5", "name": "V+", "type": "power"}]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct Row { number: Value, name: String, #[serde(default, rename = "type")] kind: String, #[serde(default)] side: String }
        #[derive(Deserialize)]
        struct A { part: String, #[serde(default)] pins: Vec<Row>, table: Option<String> }
        let a: A = params("part.symbol.from_pins", v)?;
        super::super::footprint::needs_part(&a.part)?;
        let rows = match (&a.table, a.pins.is_empty()) {
            (Some(t), true) => coppercraft_parts::pintable::parse_table(t).map_err(Error::Refused)?,
            (None, false) => a.pins.iter().map(|r| {
                let number = match &r.number {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    _ => return Err("each pin `number` must be text or a number, such as \"1\"".to_string()),
                };
                if number.trim().is_empty() {
                    return Err("each pin needs a non-empty `number`, such as \"1\"".to_string());
                }
                Ok(coppercraft_parts::pintable::PinRow { number, name: r.name.clone(), kind: coppercraft_parts::pintable::pin_type(&r.kind)?, side: coppercraft_parts::pintable::side(&r.side)? })
            }).collect::<std::result::Result<Vec<_>, String>>().map_err(Error::Refused)?,
            (Some(_), false) => return Err(Error::Refused("give `pins` ([{number, name, type}]) or `table` (pasted text, one pin a line), not both".into())),
            (None, true) => return Err(Error::Refused("give `pins` ([{number, name, type}]) or `table` (pasted text, one pin a line)".into())),
        };
        let sym = coppercraft_parts::pintable::symbol(&rows).map_err(Error::Refused)?;
        let p = edit(s, &a.part)?;
        p.symbol = sym;
        p.units.clear();
        let side = |a: f64| p.symbol.pins.iter().filter(|x| x.angle == a).count();
        let mut out = json!({"pins": p.symbol.pins.len(), "left": side(180.0), "right": side(0.0), "top": side(90.0), "bottom": side(270.0)});
        // Against the footprint, once it has pads: a numbering slip shows now, not on the board.
        let (no_pad, no_pin, warning) = pin_pad_mismatch(p);
        if let Some(w) = warning {
            out["warning"] = json!(w);
            out["pins_without_pads"] = json!(no_pad);
            out["pads_without_pins"] = json!(no_pin);
        }
        Ok(out)
    });
