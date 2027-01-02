//! Tools > Convert: lines and tracks, arcs to tracks, exploding a component into free
//! primitives, and unions (objects that select as one).

use super::nettools::{layer_label, layer_of, layer_words};
use super::{Len, board_mut, board_ref};
use crate::{Command, Error, Result, Sel, Session, params};
use coppercraft_model::flip::Flip;
use coppercraft_model::geom::{Arc, Placement};
use coppercraft_model::{Id, pcb};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&LINES_TO_TRACKS, &TRACKS_TO_LINES, &ARCS_TO_TRACKS, &EXPLODE, &CREATE_UNION, &BREAK_UNION]
}

#[derive(Deserialize)]
struct A {
    #[serde(default)]
    board: usize,
    items: Option<Vec<u64>>,
    layer: Option<Value>,
    net: Option<String>,
    max_error: Option<Len>,
    designators: Option<Vec<String>>,
}

/// `items`, or the selection on `board`.
pub(super) fn picked(s: &Session, board: usize, items: &Option<Vec<u64>>) -> Vec<u64> {
    match items {
        Some(v) => v.clone(),
        None => s.selection.iter().filter_map(|x| if let Sel::Board { board: b, id } = x { (*b == board).then_some(*id) } else { None }).collect(),
    }
}

fn line_layer(k: &mut pcb::Kind) -> Option<&mut pcb::Layer> {
    match k {
        pcb::Kind::Track { layer, .. } | pcb::Kind::Arc { layer, .. } => Some(layer),
        _ => None,
    }
}

/// A plain copper signal layer (not a plane or every-layer).
fn signal(l: pcb::Layer) -> bool {
    matches!(l, pcb::Layer::Copper(_))
}

/// Move the picked tracks and arcs whose layer passes `from` onto `to`, with `net`.
fn relayer(s: &mut Session, name: &str, v: Value, from: fn(pcb::Layer) -> bool, default: pcb::Layer, what: &str) -> Result<Value> {
    let a: A = params(name, v)?;
    let ids = picked(s, a.board, &a.items);
    let b = board_mut(s, a.board)?;
    let to = match &a.layer {
        Some(x) => layer_of(b, x)?,
        None => default,
    };
    if from(to) {
        return Err(Error::Refused(format!("{} is not a layer to convert {what} onto: pick {}", layer_words(b, to), if signal(default) { "a copper signal layer" } else { "a mechanical, silk or other drawing layer" })));
    }
    let net = match &a.net {
        Some(n) if signal(to) => Some(b.net(n).ok_or_else(|| Error::Refused(format!("no net {n} on the board (net names are case sensitive)")))?),
        _ => None,
    };
    let held = b.items.iter().find(|i| ids.contains(&i.id.0) && b.is_locked(i.id) && line_layer(&mut i.kind.clone()).is_some_and(|l| from(*l)));
    if let Some(i) = held {
        return Err(super::locked_item_error(b, i.id));
    }
    let mut done = vec![];
    for i in b.items.iter_mut().filter(|i| ids.contains(&i.id.0)) {
        if let Some(l) = line_layer(&mut i.kind).filter(|l| from(**l)) {
            *l = to;
            i.net = net;
            done.push(i.id.0);
        }
    }
    if done.is_empty() {
        return Err(Error::Refused(format!("select {what} first (tracks or arcs on {})", if signal(default) { "a mechanical, silk or other drawing layer" } else { "a copper signal layer" })));
    }
    Ok(json!({"converted": done, "layer": layer_label(b, to)}))
}

cmd!(LINES_TO_TRACKS, "pcb.tools.convert.convert_selected_lines_to_tracks", "Convert Selected Lines To Tracks", "Move the selected lines (tracks and arcs drawn on mechanical, silk or other non-copper layers) onto a copper `layer` (default top) so they become routing, on `net` if given.", edits: true,
    example: json!({"board": 0, "items": [12], "layer": "top", "net": "GND"}),
    run: |s, v| relayer(s, "pcb.tools.convert.convert_selected_lines_to_tracks", v, |l| !signal(l), pcb::Layer::Copper(0), "lines"));

cmd!(TRACKS_TO_LINES, "pcb.tools.convert.convert_selected_tracks_to_lines", "Convert Selected Tracks To Lines", "Move the selected copper tracks and arcs onto a drawing `layer` (default Mechanical 1) so they become plain lines with no net, for outlines and drawings.", edits: true,
    example: json!({"board": 0, "items": [12], "layer": "mechanical1"}),
    run: |s, v| relayer(s, "pcb.tools.convert.convert_selected_tracks_to_lines", v, signal, pcb::Layer::Mechanical(1), "tracks"));

cmd!(ARCS_TO_TRACKS, "pcb.tools.convert.convert_selected_arcs_to_tracks", "Convert Selected Arcs To Tracks", "Replace each selected arc with straight tracks that follow it to within `max_error` (default 0.025mm, above zero), on the same layer, width and net. Returns the new track `ids`.", edits: true,
    example: json!({"board": 0, "items": [12], "max_error": "0.025mm"}),
    run: |s, v| {
        let a: A = params("pcb.tools.convert.convert_selected_arcs_to_tracks", v)?;
        if a.max_error.is_some_and(|l| l.0 <= 0) {
            return Err(Error::Refused("max_error must be more than 0 (for example \"0.025mm\")".into()));
        }
        let err = a.max_error.map_or(25_000, |l| l.0).max(1_000);
        let ids = picked(s, a.board, &a.items);
        let arcs: Vec<(Id, Option<pcb::NetId>, pcb::Layer, Arc, i64)> = s.project.boards.get(a.board).map(|b| b.items.iter().filter(|i| ids.contains(&i.id.0)).filter_map(|i| match &i.kind {
            pcb::Kind::Arc { layer, arc, width } => Some((i.id, i.net, *layer, *arc, *width)),
            _ => None,
        }).collect()).unwrap_or_default();
        if arcs.is_empty() {
            return Err(Error::Refused("select one or more arcs first (or give their ids in `items`)".into()));
        }
        let b = board_ref(s, a.board)?;
        if let Some(x) = arcs.iter().find(|x| b.is_locked(x.0)) {
            return Err(super::locked_item_error(b, x.0));
        }
        let mut out = vec![];
        for (id, net, layer, arc, width) in arcs {
            let pts = arc.flatten(err);
            let new: Vec<Id> = (1..pts.len()).map(|k| if k == 1 { id } else { s.project.new_id() }).collect();
            let b = board_mut(s, a.board)?;
            let at = b.items.iter().position(|i| i.id == id).unwrap_or(b.items.len());
            let tracks = pts.windows(2).zip(&new).map(|(w, nid)| pcb::Item { id: *nid, origin: None, net, kind: pcb::Kind::Track { layer, a: w[0], b: w[1], width } }.into());
            let end = (at + 1).min(b.items.len());
            b.items.splice(at..end, tracks);
            out.extend(new.iter().map(|i| i.0));
        }
        Ok(json!({"ids": out}))
    });

/// A footprint primitive placed on the board by `pl`: moved, turned and, on the bottom, mirrored
/// onto the bottom layers.
pub(super) fn placed(k: &pcb::Kind, pl: &Placement, flip: Flip, designator: &str) -> pcb::Kind {
    let side = |l: pcb::Layer| if pl.mirror { l.other_side(flip) } else { l };
    let arc = |a: &Arc| Arc { centre: pl.apply(a.centre), start: pl.angle(a.start), sweep: if pl.mirror { -a.sweep } else { a.sweep }, radius: a.radius };
    let mut k = k.clone();
    match &mut k {
        pcb::Kind::Track { layer, a, b, .. } => (*layer, *a, *b) = (side(*layer), pl.apply(*a), pl.apply(*b)),
        pcb::Kind::Arc { layer, arc: x, .. } => (*layer, *x) = (side(*layer), arc(x)),
        pcb::Kind::Via(v) => *v = pcb::Via { at: pl.apply(v.at), ..if pl.mirror { v.flipped(side) } else { v.clone() } },
        pcb::Kind::Pad(p) => {
            p.at = pl.apply(p.at);
            p.angle = pl.angle(p.angle).rem_euclid(360.0);
            p.layer = side(p.layer);
            // A part's top and bottom shapes are its own sides; a free pad's are the board's.
            if pl.mirror {
                p.swap_sides();
            }
        }
        pcb::Kind::Fill { layer, a, b, angle } => {
            coppercraft_model::outline::place_fill(a, b, angle, pl);
            *layer = side(*layer);
        }
        pcb::Kind::Region { layer, polygon, .. } => {
            *layer = side(*layer);
            polygon.outline.iter_mut().for_each(|q| *q = pl.apply(*q));
            polygon.holes.iter_mut().flatten().for_each(|q| *q = pl.apply(*q));
        }
        pcb::Kind::Text(t) => {
            *t = pcb::Text { layer: side(t.layer), ..coppercraft_gerber::font::placed_text(t, pl) };
            t.text = t.text.replace(".Designator", designator);
        }
        pcb::Kind::Pour(p) => {
            p.layer = side(p.layer);
            p.outline.iter_mut().for_each(|q| *q = pl.apply(*q));
            p.fill.clear();
        }
        pcb::Kind::Dimension(d) => {
            d.layer = side(d.layer);
            d.transform(pl);
        }
    }
    k
}

cmd!(EXPLODE, "pcb.tools.convert.explode_component_to_free_primitives", "Explode Component to Free Primitives", "Break the selected components (or `designators`) into free pads, tracks, arcs, regions, pours and texts where they sit, keeping each pad's net. A pour takes the next free `Polygon N` where its name is already in use on the board. The component itself is removed, so it no longer takes part in the BOM, pick and place or Update PCB; its 3D body is dropped.", edits: true,
    example: json!({"board": 0, "designators": ["R1"]}),
    run: |s, v| {
        let a: A = params("pcb.tools.convert.explode_component_to_free_primitives", v)?;
        let ids = picked(s, a.board, &a.items);
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        let comps: Vec<usize> = match &a.designators {
            Some(ds) => {
                let mut comps = vec![];
                for d in ds {
                    let k = b.components.iter().position(|c| &c.designator == d).ok_or_else(|| Error::Refused(format!("no component {d} on the board")))?;
                    if !comps.contains(&k) {
                        comps.push(k);
                    }
                }
                comps
            }
            None => (0..b.components.len()).filter(|&k| ids.contains(&b.components[k].id.0)).collect(),
        };
        if comps.is_empty() {
            return Err(Error::Refused("select one or more components first (or name them in `designators`)".into()));
        }
        if let Some(c) = comps.iter().map(|&k| &b.components[k]).find(|c| c.locked) {
            return Err(Error::Refused(format!("{} is locked: unlock it in its properties first", c.designator)));
        }
        let flip = b.flip();
        let mut made: Vec<(String, Id, Vec<pcb::Item>)> = vec![];
        for &k in &comps {
            let c = &b.components[k];
            let pl = c.placement.xf();
            made.push((c.designator.clone(), c.id, c.footprint.items.iter().map(|i| {
                let mut i = i.clone();
                i.kind = placed(&i.kind, &pl, flip, &c.designator);
                if let pcb::Kind::Pad(p) = &i.kind {
                    i.net = i.net.or(p.net);
                }
                i.origin = None;
                i
            }).collect()));
        }
        let mut out = serde_json::Map::new();
        for (d, comp, mut items) in made {
            let mut moved: Vec<(Id, Id)> = vec![];
            for i in &mut items {
                let old = i.id;
                i.id = s.project.new_id();
                moved.push((old, i.id));
            }
            // Inner pads removed on the part stay removed on its free pads, and a via or keepout
            // keeps the records keyed by its footprint item id.
            let b = board_mut(s, a.board)?;
            let mut bare: Vec<pcb::Stripped> = items.iter().filter_map(|i| {
                let pcb::Kind::Pad(p) = &i.kind else { return None };
                let layers = b.stripped_layers(comp, Some(&p.name)).to_vec();
                (!layers.is_empty()).then_some(pcb::Stripped { id: i.id, pad: None, layers })
            }).collect();
            for x in &b.stripped {
                if let Some((_, new)) = moved.iter().find(|(old, _)| *old == x.id) {
                    bare.push(pcb::Stripped { id: *new, ..x.clone() });
                }
            }
            for k in &mut b.keepout_kinds {
                if k.owner == pcb::KeepOutOwner::Component(comp) && let Some((_, new)) = moved.iter().find(|(old, _)| *old == k.id) {
                    (k.id, k.owner) = (*new, pcb::KeepOutOwner::Board);
                }
            }
            b.stripped.retain(|x| x.id != comp && moved.iter().all(|(old, _)| x.id != *old));
            b.stripped.extend(bare);
            out.insert(d, json!(items.iter().map(|i| i.id.0).collect::<Vec<_>>()));
            let b = board_mut(s, a.board)?;
            for mut i in items {
                if let pcb::Kind::Pour(p) = &mut i.kind {
                    let wanted = p.name.clone();
                    p.name = super::pour::free_name(b, &wanted);
                }
                b.items.push(i.into());
            }
        }
        let b = board_mut(s, a.board)?;
        let gone: Vec<Id> = comps.iter().map(|&k| b.components[k].id).collect();
        b.components.retain(|c| !gone.contains(&c.id));
        b.prune_keepout_kinds();
        s.selection.retain(|x| !matches!(x, Sel::Board { id, .. } if gone.iter().any(|g| g.0 == *id)));
        Ok(json!({"exploded": out}))
    });

/// The selections that select together with `sel`: its union or length tuning pattern, or just
/// `sel` itself when it is in neither.
pub(crate) fn group_of(s: &Session, sel: Sel) -> Vec<Sel> {
    let Sel::Board { board, id } = sel else { return vec![sel] };
    let Some(b) = s.project.boards.get(board) else { return vec![sel] };
    let mut out = vec![sel];
    out.extend(b.select_group(Id(id)).into_iter().map(|m| Sel::Board { board, id: m.0 }));
    out
}

/// Grow the selection to whole unions and length tuning patterns: selecting one member selects
/// them all.
pub(crate) fn expand_unions(s: &mut Session) {
    let add: Vec<Sel> = s.selection.iter().flat_map(|x| group_of(s, *x)).collect();
    for x in add {
        if !s.selection.contains(&x) {
            s.selection.push(x);
        }
    }
}

cmd!(CREATE_UNION, "pcb.tools.convert.create_union_from_selected_objects", "Create Union From Selected Objects", "Group the selected objects (two or more tracks, pads, texts, components and so on) into a union: clicking any of them then selects them all, so they move together. An object can be in one union only; Break Union undoes it.", edits: true,
    example: json!({"board": 0, "items": [12, 13]}),
    run: |s, v| {
        let a: A = params("pcb.tools.convert.create_union_from_selected_objects", v)?;
        let ids = picked(s, a.board, &a.items);
        let id = s.project.new_id();
        let b = board_mut(s, a.board)?;
        let mut known: Vec<Id> = ids.iter().filter(|x| b.items.iter().any(|i| i.id.0 == **x) || b.components.iter().any(|c| c.id.0 == **x)).map(|x| Id(*x)).collect();
        known.sort_unstable();
        known.dedup();
        if known.len() < 2 {
            return Err(Error::Refused("select two or more board objects to make a union".into()));
        }
        if let Some(u) = b.unions.iter().find(|u| u.members.iter().any(|m| known.contains(m))) {
            return Err(Error::Refused(format!("some of these are already in union {}: break that union first", u.id.0)));
        }
        b.unions.push(pcb::Union { id, members: known.clone() });
        Ok(json!({"union": id.0, "members": known.iter().map(|m| m.0).collect::<Vec<_>>()}))
    });

cmd!(BREAK_UNION, "pcb.tools.convert.break_union", "Break Union", "Ungroup the unions the selected objects belong to: the objects stay where they are but select one at a time again.", edits: true,
    example: json!({"board": 0, "items": [12]}),
    run: |s, v| {
        let a: A = params("pcb.tools.convert.break_union", v)?;
        let ids = picked(s, a.board, &a.items);
        let b = board_mut(s, a.board)?;
        let broken: Vec<u64> = b.unions.iter().filter(|u| u.members.iter().any(|m| ids.contains(&m.0))).map(|u| u.id.0).collect();
        if broken.is_empty() {
            return Err(Error::Refused("none of the selected objects is in a union (select one member of the union to break)".into()));
        }
        b.unions.retain(|u| !broken.contains(&u.id.0));
        Ok(json!({"broken": broken}))
    });

#[cfg(test)]
mod tests {
    use crate::{Sel, Session};
    use coppercraft_model::pcb;
    use serde_json::{Value, json};

    fn usb_led() -> Session {
        let script: Vec<Value> = serde_json::from_str(include_str!("../../../../examples/usb_led_board.json")).unwrap();
        let upto = script.iter().position(|x| x["command"] == "pcb.place.text").unwrap();
        let mut s = crate::session();
        s.run_script(&Value::Array(script[..upto].to_vec())).unwrap();
        s
    }

    fn line(s: &mut Session) -> Vec<u64> {
        let r = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["2mm", "2mm"], ["6mm", "2mm"], ["6mm", "5mm"]], "width": "0.2mm"})).unwrap();
        r["ids"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap()).collect()
    }

    fn layer_of(s: &Session, id: u64) -> pcb::Layer {
        match &s.project.boards[0].items.iter().find(|i| i.id.0 == id).unwrap().kind {
            pcb::Kind::Track { layer, .. } | pcb::Kind::Arc { layer, .. } => *layer,
            k => panic!("{k:?}"),
        }
    }

    #[test]
    fn tracks_and_lines_change_layers_and_nets() {
        let mut s = usb_led();
        let ids = line(&mut s);
        s.run("pcb.tools.convert.convert_selected_tracks_to_lines", json!({"items": ids})).unwrap();
        assert!(ids.iter().all(|i| layer_of(&s, *i) == pcb::Layer::Mechanical(1)));
        assert!(s.run("pcb.tools.convert.convert_selected_tracks_to_lines", json!({"items": ids})).unwrap_err().to_string().contains("select tracks"));
        s.selection = ids.iter().map(|&id| Sel::Board { board: 0, id }).collect();
        let r = s.run("pcb.tools.convert.convert_selected_lines_to_tracks", json!({"layer": "bottom", "net": "GND"})).unwrap();
        assert_eq!(r["converted"].as_array().unwrap().len(), 2);
        let b = &s.project.boards[0];
        assert!(ids.iter().all(|i| layer_of(&s, *i) == pcb::Layer::Copper(1) && b.items.iter().find(|x| x.id.0 == *i).unwrap().net == b.net("GND")));
        assert!(s.run("pcb.tools.convert.convert_selected_lines_to_tracks", json!({"layer": "top_overlay"})).is_err());
    }

    #[test]
    fn arcs_become_chords_within_the_error() {
        let mut s = usb_led();
        let r = s.run("pcb.place.arc", json!({"board": 0, "layer": 0, "centre": ["10mm", "25mm"], "radius": "2mm", "start": 0, "end": 90, "width": "0.25mm", "net": "GND"})).unwrap();
        let id = r["id"].as_u64().unwrap();
        let n = s.project.boards[0].items.len();
        let out = s.run("pcb.tools.convert.convert_selected_arcs_to_tracks", json!({"items": [id], "max_error": "0.01mm"})).unwrap();
        let ids: Vec<u64> = out["ids"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap()).collect();
        assert!(ids.len() >= 4 && ids[0] == id, "{out}");
        let b = &s.project.boards[0];
        assert_eq!(b.items.len(), n - 1 + ids.len());
        let c = coppercraft_model::geom::Point { x: 10_000_000, y: 25_000_000 };
        for i in &ids {
            let it = b.items.iter().find(|x| x.id.0 == *i).unwrap();
            let pcb::Kind::Track { a, b: e, width, .. } = it.kind else { panic!() };
            assert!(width == 250_000 && it.net == b.net("GND"));
            for p in [a, e] {
                assert!((p.distance(c) - 2e6).abs() < 2.0, "ends lie on the arc");
            }
            let mid = coppercraft_model::geom::Point { x: (a.x + e.x) / 2, y: (a.y + e.y) / 2 };
            assert!(2e6 - mid.distance(c) <= 10_000.0 + 2.0, "sag within max_error");
        }
        assert!(s.run("pcb.tools.convert.convert_selected_arcs_to_tracks", json!({"items": [ids[0]]})).is_err());
    }

    #[test]
    fn explode_keeps_pads_where_they_were() {
        let mut s = usb_led();
        let b = &s.project.boards[0];
        let c = b.components.iter().find(|c| c.designator == "R3").unwrap().clone();
        let pads = coppercraft_drc::ratsnest(b).len();
        let world: Vec<_> = c.footprint.items.iter().filter_map(|i| match &i.kind {
            pcb::Kind::Pad(p) => Some((c.placement.apply(p.at), p.net.or(i.net))),
            _ => None,
        }).collect();
        s.selection = vec![Sel::Board { board: 0, id: c.id.0 }];
        let r = s.run("pcb.tools.convert.explode_component_to_free_primitives", json!({})).unwrap();
        assert_eq!(r["exploded"]["R3"].as_array().unwrap().len(), c.footprint.items.len());
        let b = &s.project.boards[0];
        assert!(b.components.iter().all(|x| x.designator != "R3") && s.selection.is_empty());
        for (at, net) in world {
            assert!(b.items.iter().any(|i| matches!(&i.kind, pcb::Kind::Pad(p) if p.at == at) && i.net == net), "pad at {at:?} kept with its net");
        }
        assert_eq!(coppercraft_drc::ratsnest(b).len(), pads, "the free pads stay connected as before");
        assert!(s.run("pcb.tools.convert.explode_component_to_free_primitives", json!({"designators": ["R3"]})).is_err());
    }

    #[test]
    fn exploding_a_component_keeps_records_keyed_by_its_item_ids() {
        use coppercraft_model::geom::{mm, pt};
        use pcb::{KeptOut, Kind, Layer, Stripped};
        let mut s = usb_led();
        let k = s.project.boards[0].components.iter().position(|c| c.designator == "R3").unwrap();
        let via_id = s.project.new_id();
        let keep_id = s.project.new_id();
        let b = &mut s.project.boards[0];
        let c = &mut *b.components[k];
        c.footprint.items.push(pcb::Item { id: via_id, origin: None, net: None, kind: Kind::Via(pcb::Via { at: pt(0, 0), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }) });
        c.footprint.items.push(pcb::Item { id: keep_id, origin: None, net: None, kind: Kind::Track { layer: Layer::KeepOut, a: pt(0, 0), b: pt(mm(1.0), 0), width: mm(0.2) } });
        let owner = pcb::KeepOutOwner::Component(c.id);
        b.stripped.push(Stripped { id: via_id, pad: None, layers: vec![Layer::Copper(1)] });
        b.keepout_kinds.push(pcb::KeepOutKinds { id: keep_id, kinds: vec![KeptOut::Via], owner });
        let r = s.run("pcb.tools.convert.explode_component_to_free_primitives", json!({"designators": ["R3"]})).unwrap();
        let ids: Vec<u64> = r["exploded"]["R3"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap()).collect();
        let b = &s.project.boards[0];
        let via = ids.iter().filter_map(|id| b.items.iter().find(|i| i.id.0 == *id)).find(|i| matches!(&i.kind, Kind::Via(_))).unwrap();
        assert_eq!(b.stripped_layers(via.id, None), [Layer::Copper(1)]);
        assert!(!b.stripped.iter().any(|x| x.id == via_id), "the old footprint item id is gone");
        let keep = ids.iter().filter_map(|id| b.items.iter().find(|i| i.id.0 == *id)).find(|i| matches!(&i.kind, Kind::Track { layer: Layer::KeepOut, .. })).unwrap();
        assert_eq!(b.kept_out(None, keep.id), Some(&[KeptOut::Via][..]));
        assert!(!b.keepout_kinds.iter().any(|k| k.id == keep_id), "the old keepout item id is gone");
    }

    #[test]
    fn exploding_a_component_named_twice_makes_its_primitives_once() {
        let mut s = usb_led();
        let b = &s.project.boards[0];
        let n = b.items.len();
        let c = b.components.iter().find(|c| c.designator == "R3").unwrap().clone();
        let r = s.run("pcb.tools.convert.explode_component_to_free_primitives", json!({"board": 0, "designators": ["R3", "R3"]})).unwrap();
        let b = &s.project.boards[0];
        assert_eq!(b.items.len(), n + c.footprint.items.len(), "each free primitive once");
        assert_eq!(r["exploded"]["R3"].as_array().unwrap().len(), c.footprint.items.len());
        assert!(b.components.iter().all(|x| x.designator != "R3"));
    }

    /// Exploding changes what a part is, not what the fab gets: the Gerber shapes stay the same.
    #[test]
    fn explode_plots_the_same_copper_silk_and_mask_on_either_side() {
        use coppercraft_model::geom::pt;
        use pcb::{Hole, Kind, Layer, Pad, PadShape, Stripped, Text};
        let mm = |v: f64| (v * 1e6) as i64;
        for (mirror, rotation) in [(false, 30.0), (true, 0.0), (true, 30.0), (true, 90.0)] {
            let mut s = usb_led();
            s.run("pcb.stackup", json!({"layers": 4})).unwrap();
            let k = s.project.boards[0].components.iter().position(|c| c.designator == "R3").unwrap();
            let id = s.project.boards[0].components[k].id;
            let new: Vec<_> = (0..3).map(|_| s.project.new_id()).collect();
            let b = &mut s.project.boards[0];
            let mut c = (*b.components[k]).clone();
            (c.placement.mirror, c.placement.rotation) = (mirror, rotation);
            let pad = |name: &str, x: f64, bottom| Kind::Pad(Pad {
                name: name.into(), at: pt(mm(x), mm(3.0)), angle: 20.0, layer: Layer::MultiLayer, shape: PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom, mid: None,
                expansion: Default::default(), hole: Some(Hole { diameter: mm(0.5), slot: None, plated: true }), net: None,
            });
            let text = Text { layer: Layer::TopOverlay, at: pt(mm(1.0), mm(-2.0)), text: "AB".into(), height: mm(1.0), width: None, stroke: mm(0.1), angle: 25.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false };
            for (id, kind) in new.into_iter().zip([pad("T", 0.0, Some((PadShape::Rect, pt(mm(2.0), mm(1.5))))), pad("U", 4.0, None), Kind::Text(text)]) {
                c.footprint.items.push(pcb::Item { id, origin: None, net: None, kind });
            }
            b.components[k] = c.into();
            b.stripped = vec![Stripped { id, pad: Some("T".into()), layers: vec![Layer::Copper(1), Layer::Copper(2)] }, Stripped { id, pad: Some("U".into()), layers: vec![Layer::Copper(1)] }];
            let plot = |b: &pcb::Board| {
                let c = coppercraft_gerber::collect(b, &Default::default());
                let sorted = |v: Vec<String>| { let mut v = v; v.sort(); v };
                let dbg = |v: &[coppercraft_gerber::Prim]| sorted(v.iter().map(|x| format!("{x:?}")).collect());
                let mut out: Vec<(String, Vec<String>)> = c.copper.iter().enumerate().map(|(i, l)| (format!("copper {i}"), sorted(l.iter().map(|x| format!("{:?}", x.0)).collect()))).collect();
                for (n, two) in [("silk", &c.silk), ("mask", &c.mask), ("paste", &c.paste)] {
                    out.extend(two.iter().enumerate().map(|(i, v)| (format!("{n} {i}"), dbg(v))));
                }
                out
            };
            let before = plot(&s.project.boards[0]);
            s.run("pcb.tools.convert.explode_component_to_free_primitives", json!({"designators": ["R3"]})).unwrap();
            let wrong: Vec<String> = before.into_iter().zip(plot(&s.project.boards[0])).filter(|(x, y)| x != y).map(|(x, _)| x.0).collect();
            assert!(wrong.is_empty(), "mirror {mirror}, {rotation} degrees: {wrong:?} changed");
            let b = &s.project.boards[0];
            assert!(b.stripped.len() == 2 && b.stripped.iter().all(|x| x.pad.is_none() && b.items.iter().any(|i| i.id == x.id)), "{:?}", b.stripped);
        }
    }

    /// An exploded bottom part's pads have one shape, as they did on the part, so a new size
    /// reaches the bottom copper; a pad that does have two says which one an edit left alone.
    #[test]
    fn an_exploded_bottom_pad_resizes_its_bottom_copper() {
        use coppercraft_model::geom::{mm, pt};
        use pcb::{Kind, PadShape};
        let mut s = usb_led();
        let k = s.project.boards[0].components.iter().position(|c| c.designator == "R1").unwrap();
        s.project.boards[0].components[k].placement.mirror = true;
        let free = |s: &Session| -> Vec<u64> { s.project.boards[0].items.iter().filter(|i| matches!(i.kind, Kind::Pad(_))).map(|i| i.id.0).collect() };
        let old = free(&s);
        s.run("pcb.tools.convert.explode_component_to_free_primitives", json!({"designators": ["R1"]})).unwrap();
        let pads: Vec<u64> = free(&s).into_iter().filter(|i| !old.contains(i)).collect();
        assert_eq!(pads.len(), 2);
        // The bottom copper flash of a pad: its size on the board's x and y.
        let flash = |s: &Session| {
            let b = &s.project.boards[0];
            let at = b.items.iter().find_map(|i| match &i.kind { Kind::Pad(p) if i.id.0 == pads[0] => Some(p.at), _ => None }).unwrap();
            let col = coppercraft_gerber::collect(b, &Default::default());
            let near: Vec<String> = col.copper.last().unwrap().iter().map(|x| format!("{:?}", x.0)).filter(|t| t.contains(&format!("{at:?}"))).collect();
            assert_eq!(near.len(), 1, "one flash at {at:?}");
            near[0].clone()
        };
        let item = json!([{"in": "board", "board": 0, "id": pads[0]}]);
        let before = flash(&s);
        let r = s.run("pcb.items.set", json!({"items": item, "size": ["3.1mm", "2.3mm"]})).unwrap();
        let after = flash(&s);
        assert!(after != before && after.contains("3100000") && after.contains("2300000"), "{before} -> {after}");
        assert!(r.get("warnings").is_none(), "{r}");

        let pad = |s: &mut Session, bottom| s.project.boards[0].items.iter_mut().filter(|i| i.id.0 == pads[0]).for_each(|i| if let Kind::Pad(p) = &mut i.kind { p.bottom = bottom });
        pad(&mut s, Some((PadShape::Rect, pt(mm(1.5), mm(1.0)))));
        let r = s.run("pcb.items.set", json!({"items": item, "size": ["2mm", "2mm"]})).unwrap();
        let w = r["warnings"][0].as_str().unwrap();
        assert!(w.contains("bottom") && w.contains("1.500 x 1.000 mm"), "{w}");
        // The inner layers' own size is named too.
        s.project.boards[0].items.iter_mut().filter(|i| i.id.0 == pads[0]).for_each(|i| if let Kind::Pad(p) = &mut i.kind { p.mid = Some((PadShape::Round, pt(mm(1.2), mm(1.2)))) });
        let r = s.run("pcb.items.set", json!({"items": item, "size": ["2.1mm", "2mm"]})).unwrap();
        assert!(r["warnings"][0].as_str().unwrap().contains("inner layer shape, still Round 1.200 x 1.200 mm"), "{r}");
        // Nothing to say when the edit leaves size and shape alone.
        assert!(s.run("pcb.items.set", json!({"items": item, "angle": 10})).unwrap().get("warnings").is_none());
    }

    #[test]
    fn a_union_selects_as_one_until_broken() {
        let mut s = usb_led();
        let ids = line(&mut s);
        let r1 = s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap().id.0;
        let u = s.run("pcb.tools.convert.create_union_from_selected_objects", json!({"items": [ids[0], ids[1], r1]})).unwrap();
        assert_eq!(u["members"].as_array().unwrap().len(), 3);
        assert!(s.run("pcb.tools.convert.create_union_from_selected_objects", json!({"items": [ids[0], ids[1]]})).unwrap_err().to_string().contains("already"));
        s.run("edit.select", json!({"items": [{"in": "board", "board": 0, "id": ids[1]}]})).unwrap();
        assert_eq!(s.selection.len(), 3);
        // Saved and read back.
        let dir = std::env::temp_dir().join(format!("coppercraft-union-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let back = coppercraft_model::file::open(&coppercraft_model::file::save(&s.project, &dir.join("u.ccprj")).unwrap()).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(back.boards[0].unions, s.project.boards[0].unions);
        s.run("pcb.tools.convert.break_union", json!({})).unwrap();
        s.run("edit.select", json!({"items": [{"in": "board", "board": 0, "id": ids[1]}]})).unwrap();
        assert_eq!(s.selection.len(), 1);
        assert!(s.run("pcb.tools.convert.break_union", json!({})).is_err());
        assert!(s.run("pcb.tools.convert.create_union_from_selected_objects", json!({"items": [ids[0]]})).is_err());
    }
}
