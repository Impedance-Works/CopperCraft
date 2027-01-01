//! Tools for nets and the origin: Select Net By Layer, Net Length Report, Equalize Net Lengths
//! and Place Hidden Origin.

use super::board::{LayerArg, layer};
use super::{Len, P, board_mut};
use crate::{Command, Error, Result, Sel, Session, params};
use coppercraft_model::geom::Coord;
use coppercraft_model::{copper, pcb};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub fn all() -> Vec<&'static Command> {
    vec![&SELECT_NET_BY_LAYER, &NET_LENGTH_REPORT, &EQUALIZE_NET_LENGTHS, &PLACE_HIDDEN_ORIGIN]
}

pub(super) fn board_ref(s: &Session, i: usize) -> Result<&pcb::Board> {
    s.project.boards.get(i).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {i} (the project has {})", s.project.boards.len())))
}

/// A layer given by name or number (`"top"`, `1`, `"mechanical1"`) or as the file format writes
/// it (`{"copper": 2}`, `"top_overlay"`), which is how the app passes its current layer. Copper the
/// board does not have is refused.
pub fn layer_of(b: &pcb::Board, v: &Value) -> Result<pcb::Layer> {
    if let Ok(l) = serde_json::from_value::<pcb::Layer>(v.clone()) {
        if !matches!(l, pcb::Layer::Copper(_) | pcb::Layer::Plane(_)) {
            return Ok(l);
        }
        let layers = copper::layers(b);
        return copper::position(&layers, l).map(|p| layers[p]).ok_or_else(|| {
            let has: Vec<_> = layers.iter().map(|l| layer_label(b, *l)).collect();
            Error::Refused(format!("the board has no copper layer {v}: it has {}", has.join(", ")))
        });
    }
    let arg: LayerArg = serde_json::from_value(v.clone()).map_err(|_| Error::Refused(format!("{v} is not a layer (use top, bottom, a copper number or a layer name)")))?;
    layer(b, &arg)
}

/// [`layer_label`] in a message for a person.
pub(crate) fn layer_words(b: &pcb::Board, l: pcb::Layer) -> String {
    b.stack.layers.iter().find(|x| x.layer == Some(l)).map_or_else(|| l.word(), |x| x.shown().to_string())
}

/// A layer's name as the stack calls it ("Top Layer"), or its kind.
pub(crate) fn layer_label(b: &pcb::Board, l: pcb::Layer) -> String {
    b.stack.layers.iter().find(|x| x.layer == Some(l)).map_or_else(|| format!("{l:?}"), |x| x.name.clone())
}

/// The layers a via joins, top to bottom.
fn via_spans(layers: &[pcb::Layer], v: &pcb::Via, l: pcb::Layer) -> bool {
    let n = |l: pcb::Layer| copper::position(layers, l);
    match (n(v.from), n(v.to), n(l)) {
        (Some(a), Some(b), Some(x)) => a.min(b) <= x && x <= a.max(b),
        _ => false,
    }
}

/// The nets of the selected board objects (and of the selected parts' pads), by name.
fn selected_nets(s: &Session, board: usize) -> Vec<String> {
    let Some(b) = s.project.boards.get(board) else { return vec![] };
    let mut out: Vec<String> = vec![];
    for x in &s.selection {
        let Sel::Board { board: bi, id } = *x else { continue };
        if bi != board {
            continue;
        }
        let nets: Vec<pcb::NetId> = match b.items.iter().find(|i| i.id.0 == id) {
            Some(i) => i.net.into_iter().collect(),
            None => b.components.iter().filter(|c| c.id.0 == id).flat_map(|c| c.footprint.items.iter()).filter_map(|i| match &i.kind {
                pcb::Kind::Pad(p) => p.net.or(i.net),
                _ => None,
            }).collect(),
        };
        for n in nets {
            if let Some(name) = b.net_name(n).map(str::to_string)
                && !out.contains(&name)
            {
                out.push(name);
            }
        }
    }
    out
}

fn mm(n: f64) -> f64 {
    (n / 1e3).round() / 1e3
}

cmd!(SELECT_NET_BY_LAYER, "pcb.tools.select_net_by_layer", "Select Net By Layer", "Select the copper of `net` on one `layer` only (the current layer in the app): its tracks, arcs, fills, regions, pours and free pads there, and its vias that pass through that layer. Returns the `ids` selected.", edits: false, effect: Selects,
    example: json!({"board": 0, "net": "GND", "layer": "top"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, net: Option<String>, layer: Option<Value> }
        let a: A = params("pcb.tools.select_net_by_layer", v)?;
        let b = board_ref(s, a.board)?;
        let name = a.net.or_else(|| selected_nets(s, a.board).into_iter().next()).ok_or_else(|| Error::Refused("give the `net` (or select an object on it) and the `layer`".into()))?;
        let net = b.net(&name).ok_or_else(|| Error::Refused(format!("no net {name} on the board (net names are case sensitive)")))?;
        let l = match &a.layer {
            Some(x) => layer_of(b, x)?,
            None => pcb::Layer::Copper(0),
        };
        if !l.is_copper() || l == pcb::Layer::MultiLayer {
            return Err(Error::Refused(format!("{} is not a copper layer: nets live on top, bottom and the inner layers", layer_words(b, l))));
        }
        let layers = copper::layers(b);
        let ids: Vec<u64> = b.items.iter().filter(|i| {
            let on = match &i.kind {
                pcb::Kind::Track { layer, .. } | pcb::Kind::Arc { layer, .. } | pcb::Kind::Fill { layer, .. } | pcb::Kind::Region { layer, .. } => *layer == l,
                pcb::Kind::Pour(p) => p.layer == l,
                pcb::Kind::Pad(p) => p.layer == l || p.layer == pcb::Layer::MultiLayer,
                pcb::Kind::Via(v) => via_spans(&layers, v, l),
                pcb::Kind::Text(_) | pcb::Kind::Dimension(_) => false,
            };
            on && (i.net == Some(net) || matches!(&i.kind, pcb::Kind::Pad(p) if p.net == Some(net)) || matches!(&i.kind, pcb::Kind::Pour(p) if p.net == Some(net)))
        }).map(|i| i.id.0).collect();
        let label = layer_label(b, l);
        s.selection = ids.iter().map(|&id| Sel::Board { board: a.board, id }).collect();
        Ok(json!({"net": name, "layer": label, "ids": ids}))
    });

/// Per net: total routed length and its share on each layer, tracks, arcs and vias, and the
/// estimated time through them where the stack allows. With the rows, why any has no time.
fn length_rows(b: &pcb::Board, only: &[String]) -> (Vec<Value>, Option<String>) {
    #[derive(Default)]
    struct Row {
        total: f64,
        layers: BTreeMap<pcb::Layer, f64>,
        tracks: usize,
        arcs: usize,
        vias: usize,
    }
    let mut rows: Vec<Row> = (0..b.nets.len()).map(|_| Row::default()).collect();
    for i in &b.items {
        let Some(r) = i.net.and_then(|n| rows.get_mut(n.0 as usize)) else { continue };
        let (l, len) = match &i.kind {
            pcb::Kind::Track { layer, a, b, .. } => {
                r.tracks += 1;
                (*layer, a.distance(*b))
            }
            pcb::Kind::Arc { layer, arc, .. } => {
                r.arcs += 1;
                (*layer, arc.radius as f64 * arc.sweep.to_radians().abs())
            }
            pcb::Kind::Via(_) => {
                r.vias += 1;
                continue;
            }
            _ => continue,
        };
        r.total += len;
        *r.layers.entry(l).or_default() += len;
    }
    let listed: Vec<(usize, Row)> = rows.into_iter().enumerate().filter(|(i, r)| (only.is_empty() || only.contains(&b.nets[*i].name)) && (r.total > 0.0 || r.vias > 0)).collect();
    let delays = coppercraft_drc::net_delays_each(b, listed.iter().map(|(i, _)| pcb::NetId(*i as u32)));
    // Each reason once, with the nets it takes the time from.
    let mut missing: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    let mut out: Vec<(f64, Value)> = listed.into_iter().zip(delays).map(|((i, r), delay)| {
        let name = &b.nets[i].name;
        let layers: serde_json::Map<String, Value> = r.layers.iter().map(|(l, x)| (layer_label(b, *l), json!(mm(*x)))).collect();
        let mut row = json!({"net": name, "length_mm": mm(r.total), "layers": layers, "tracks": r.tracks, "arcs": r.arcs, "vias": r.vias});
        match delay {
            Ok(d) => row["delay_ps"] = json!((d.ps * 1e3).round() / 1e3),
            Err(why) => missing.entry(why).or_default().push(name),
        }
        (r.total, row)
    }).collect();
    out.sort_by(|x, y| y.0.total_cmp(&x.0));
    let note = missing.into_iter().map(|(why, nets)| {
        let more = nets.len().saturating_sub(5);
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        format!("no delay_ps for {}{more}: {why}", nets[..nets.len().min(5)].join(", "))
    }).collect::<Vec<_>>().join("; ");
    (out.into_iter().map(|(_, v)| v).collect(), (!note.is_empty()).then_some(note))
}

cmd!(NET_LENGTH_REPORT, "pcb.tools.net_length_report", "Net Length Report", "A table of routed length per net, longest first: the total in mm, how much of it runs on each layer, and its tracks, arcs and vias, with `delay_ps`, the estimated signal time in picoseconds. Only nets with routing are listed; give `nets` to list some of them. The length adds up every track and arc. Length and Matched Lengths rules measure something else: the shortest way along the copper from pad to pad, via heights included, so loops and loose ends count here but not there. The time counts tracks at the speed of their layer and width and vias through the dielectrics between their layers, an estimate that ignores a via's own capacitance; a net whose time cannot be worked out (a dielectric without a Dk, say) is listed without `delay_ps`, and `delay_note` says why and how to fix it.", edits: false, effect: Reads,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, #[serde(default)] nets: Vec<String> }
        let a: A = params("pcb.tools.net_length_report", v)?;
        let b = board_ref(s, a.board)?;
        if let Some(n) = a.nets.iter().find(|n| b.net(n).is_none()) {
            return Err(Error::Refused(format!("no net {n} on the board (net names are case sensitive)")));
        }
        let (rows, note) = length_rows(b, &a.nets);
        let mut out = json!({"board": a.board, "routed_nets": rows.len(), "nets": rows});
        if let Some(note) = note {
            out["delay_note"] = json!(note);
        }
        Ok(out)
    });

cmd!(EQUALIZE_NET_LENGTHS, "pcb.tools.equalize_net_lengths", "Equalize Net Lengths", "Bring routed nets (`nets`, or those of the selection) up to the length of the longest of them by adding accordion meanders to their straight tracks, as Interactive Length Tuning does one net at a time. `amplitude`, `spacing` and `corners` (\"rounded\" by default, \"45\" or \"mitered_lines\" for 45 degree lines, \"mitered_arcs\" or \"square\") are as there. A net with no room for meanders is reported in `short` with how much it still lacks: tune it by hand with Interactive Length Tuning (pcb.route.tune_length), after making room. When a MatchedLengths rule could not be checked, `unchecked_lengths` names it with the reason and fix.", edits: true,
    example: json!({"board": 0, "nets": ["D0", "D1", "D2"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, nets: Option<Vec<String>>, amplitude: Option<Len>, spacing: Option<Len>, corners: Option<String> }
        let a: A = params("pcb.tools.equalize_net_lengths", v)?;
        let names = a.nets.clone().unwrap_or_else(|| selected_nets(s, a.board));
        if names.len() < 2 {
            return Err(Error::Refused("give two or more `nets` to equalize (or select tracks on them); for one net to a set length use Interactive Length Tuning (pcb.route.tune_length)".into()));
        }
        let b = board_ref(s, a.board)?;
        let mut lens: Vec<(String, Coord)> = vec![];
        let mut ids = vec![];
        for n in &names {
            let id = b.net(n).ok_or_else(|| Error::Refused(format!("no net {n} on the board (net names are case sensitive)")))?;
            let l = coppercraft_drc::net_length(b, id);
            if l == 0 {
                return Err(Error::Refused(format!("{n} has no routing: route every net first, then equalize")));
            }
            lens.push((n.clone(), l));
            ids.push(id);
        }
        let target = lens.iter().map(|x| x.1).max().unwrap_or(0);
        let tol: Coord = 10_000;
        let (mut tuned, mut short, mut fails) = (vec![], vec![], vec![]);
        for (n, l) in &lens {
            if target - l <= tol {
                continue;
            }
            let mut p = json!({"board": a.board, "net": n, "target": target});
            if let Some(x) = a.amplitude {
                p["amplitude"] = json!(x.0);
            }
            if let Some(x) = a.spacing {
                p["spacing"] = json!(x.0);
            }
            if let Some(x) = &a.corners {
                p["corners"] = json!(x);
            }
            match s.run("pcb.route.tune_length", p) {
                Ok(r) => {
                    let lack = r["tuned"].as_array().and_then(|t| t.first()).and_then(|t| t["short"].as_i64()).unwrap_or(0);
                    if lack > tol {
                        short.push(json!({"net": n, "short_mm": mm(lack as f64)}));
                    }
                    tuned.push(n.clone());
                }
                Err(e) => {
                    short.push(json!({"net": n, "short_mm": mm((target - l) as f64), "why": e.to_string()}));
                    fails.push(format!("{n} ({e})"));
                }
            }
        }
        if !fails.is_empty() && tuned.is_empty() {
            return Err(Error::Refused(format!("no net could be lengthened to {} mm: {}. Make room beside their straight tracks, or tune each with Interactive Length Tuning (pcb.route.tune_length)", mm(target as f64), fails.join("; "))));
        }
        let mut out = json!({"target_mm": mm(target as f64), "tuned": tuned, "short": short});
        if !short.is_empty() {
            out["hint"] = json!("nets in `short` had no room for enough meanders: tune them with Interactive Length Tuning (pcb.route.tune_length) after making room");
        }
        let b = board_ref(s, a.board)?;
        let notes = super::tuning::unchecked_length_notes(b, &ids);
        if !notes.is_empty() && let Some(o) = out.as_object_mut() {
            o.insert("unchecked_lengths".into(), json!(notes));
        }
        Ok(out)
    });

cmd!(PLACE_HIDDEN_ORIGIN, "pcb.tools.place_hidden_origin", "Place Hidden Origin", "Set the board's user origin to `at` (coordinates are then shown from it) without drawing the origin marker. Edit > Origin > Set shows it again; Origin > Reset puts the origin back at the board's own zero.", edits: true,
    example: json!({"board": 0, "at": ["5mm", "5mm"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, at: Option<P> }
        let a: A = params("pcb.tools.place_hidden_origin", v)?;
        let at = a.at.ok_or_else(|| Error::Refused("give the point `at` where the origin goes, such as [\"5mm\", \"5mm\"]".into()))?.pt();
        let b = board_mut(s, a.board)?;
        let o = b.options.get_or_insert_with(Default::default);
        o.origin = at;
        o.hidden = true;
        Ok(json!({"origin": [at.x, at.y], "hidden": true}))
    });

#[cfg(test)]
mod tests {
    use crate::{Sel, Session};
    use serde_json::{Value, json};

    fn usb_led() -> Session {
        let script: Vec<Value> = serde_json::from_str(include_str!("../../../../examples/usb_led_board.json")).unwrap();
        let upto = script.iter().position(|x| x["command"] == "pcb.place.text").unwrap();
        let mut s = crate::session();
        s.run_script(&json!(script[..upto])).unwrap();
        s
    }

    #[test]
    fn select_net_by_layer_takes_one_layer_and_the_vias_through_it() {
        let mut s = usb_led();
        let r = s.run("pcb.tools.select_net_by_layer", json!({"net": "VBUS", "layer": "bottom"})).unwrap();
        let b = &s.project.boards[0];
        let ids: Vec<u64> = r["ids"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap()).collect();
        // The bottom VBUS track between the two vias, and the two vias.
        let kinds: Vec<&str> = ids.iter().map(|id| match &b.items.iter().find(|i| i.id.0 == *id).unwrap().kind {
            coppercraft_model::pcb::Kind::Track { layer, .. } => {
                assert_eq!(*layer, coppercraft_model::pcb::Layer::Copper(1));
                "track"
            }
            coppercraft_model::pcb::Kind::Via(_) => "via",
            k => panic!("{k:?}"),
        }).collect();
        assert_eq!((kinds.iter().filter(|k| **k == "track").count(), kinds.iter().filter(|k| **k == "via").count()), (1, 2), "{r}");
        assert_eq!(s.selection.len(), ids.len());
        // The app passes its layer as the file format writes it.
        let top = s.run("pcb.tools.select_net_by_layer", json!({"net": "VBUS", "layer": {"copper": 0}})).unwrap();
        assert!(top["ids"].as_array().unwrap().len() > 3, "{top}");
        assert!(s.run("pcb.tools.select_net_by_layer", json!({"net": "VBUS", "layer": "top_overlay"})).unwrap_err().to_string().contains("not a copper layer"));
        // With no net, the selection's.
        let via = s.project.boards[0].items.iter().find(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Via(_)) && i.net == s.project.boards[0].net("GND")).unwrap().id.0;
        s.selection = vec![Sel::Board { board: 0, id: via }];
        let gnd = s.run("pcb.tools.select_net_by_layer", json!({"layer": "bottom"})).unwrap();
        assert_eq!(gnd["net"], "GND");
    }

    #[test]
    fn a_layer_the_board_does_not_have_is_refused_with_the_ones_it_has() {
        let mut s = usb_led();
        let track = s.project.boards[0].items.iter().find(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Track { .. })).unwrap().id.0;
        for missing in [json!({"copper": 40}), json!({"plane": 9})] {
            for (command, params) in [
                ("pcb.tools.select_net_by_layer", json!({"net": "VBUS", "layer": missing})),
                ("pcb.tools.convert.convert_selected_lines_to_tracks", json!({"items": [track], "layer": missing})),
            ] {
                let e = s.run(command, params).unwrap_err().to_string();
                let names: Vec<_> = s.project.boards[0].stack.layers.iter().filter(|l| l.kind == coppercraft_model::pcb::StackKind::Signal).map(|l| l.name.clone()).collect();
                assert!(e.contains("the board has no") && names.iter().all(|n| e.contains(n)), "{command} {missing}: {e}");
            }
        }
    }

    #[test]
    fn net_length_report_and_equalize() {
        let mut s = usb_led();
        let r = s.run("pcb.tools.net_length_report", json!({})).unwrap();
        let nets = r["nets"].as_array().unwrap();
        assert!(nets.len() >= 5, "{r}");
        let vbus = nets.iter().find(|n| n["net"] == "VBUS").unwrap();
        let total = vbus["length_mm"].as_f64().unwrap();
        let parts: f64 = vbus["layers"].as_object().unwrap().values().map(|x| x.as_f64().unwrap()).sum();
        assert!((total - parts).abs() < 0.01 && vbus["vias"] == 2 && vbus["delay_ps"].as_f64().is_some_and(|x| x > 0.0), "{vbus}");
        // Longest first.
        assert!(nets.windows(2).all(|w| w[0]["length_mm"].as_f64() >= w[1]["length_mm"].as_f64()));
        assert!(s.run("pcb.tools.net_length_report", json!({"nets": ["NOPE"]})).is_err());
        let err = s.run("pcb.tools.equalize_net_lengths", json!({"nets": ["VBUS"]})).unwrap_err().to_string();
        assert!(err.contains("Interactive Length Tuning"), "{err}");
        let err = s.run("pcb.tools.equalize_net_lengths", json!({"nets": ["VBUS", "NetSW1_1"]})).unwrap_err().to_string();
        assert!(err.contains("no routing") || err.contains("no net"), "{err}");
        // Two routed nets: the shorter one is tuned, or reported short with the hint.
        match s.run("pcb.tools.equalize_net_lengths", json!({"nets": ["NetJ1_A5", "VBUS"]})) {
            Ok(r) => assert!(!r["tuned"].as_array().unwrap().is_empty() || r["hint"].is_string(), "{r}"),
            Err(e) => assert!(e.to_string().contains("Interactive Length Tuning"), "{e}"),
        }
    }

    #[test]
    fn net_length_report_without_a_dk_keeps_the_lengths() {
        let mut s = usb_led();
        let full = s.run("pcb.tools.net_length_report", json!({})).unwrap();
        assert!(full.get("delay_note").is_none(), "{full}");
        for l in &mut s.project.boards[0].stack.layers {
            l.dielectric_constant = None;
        }
        let r = s.run("pcb.tools.net_length_report", json!({})).unwrap();
        let (nets, was) = (r["nets"].as_array().unwrap(), full["nets"].as_array().unwrap());
        assert_eq!(nets.len(), was.len(), "{r}");
        assert!(nets.iter().zip(was).all(|(n, w)| n["length_mm"] == w["length_mm"] && n.get("delay_ps").is_none()), "{r}");
        let note = r["delay_note"].as_str().unwrap();
        assert!(note.contains("no delay_ps for ") && note.contains("has no Dk: set it with pcb.stackup.layer"), "{note}");
    }

    #[test]
    fn one_net_without_a_delay_leaves_the_others_theirs() {
        use coppercraft_model::Id;
        use coppercraft_model::geom::{mm, pt};
        use coppercraft_model::pcb::{Board, Item, Kind, Layer, LayerStack, Net, NetId, Pad, PadShape, StackKind, StackLayer, Via};
        let row = |n| StackLayer { layer: Some(Layer::Copper(n)), name: format!("L{n}"), kind: StackKind::Signal, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
        let diel = |i, dk| StackLayer { layer: None, name: format!("D{i}"), kind: StackKind::Dielectric, thickness: mm(0.2), material: String::new(), dielectric_constant: dk, ply: None, altium: None };
        let pad = |x: f64, y: f64, layer: Layer| Kind::Pad(Pad { name: "1".into(), at: pt(mm(x), mm(y)), angle: 0.0, layer, shape: PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: None });
        let track = |layer: u8, a: (f64, f64), b: (f64, f64)| Kind::Track { layer: Layer::Copper(layer), a: pt(mm(a.0), mm(a.1)), b: pt(mm(b.0), mm(b.1)), width: mm(0.2) };
        let via = Kind::Via(Via { at: pt(mm(5.0), mm(5.0)), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(3), mask: Default::default() });
        let list = vec![
            (0u32, pad(0.0, 0.0, Layer::Copper(0))),
            (0, pad(10.0, 0.0, Layer::Copper(0))),
            (0, track(0, (0.0, 0.0), (10.0, 0.0))),
            (1, pad(0.0, 5.0, Layer::Copper(0))),
            (1, pad(10.0, 5.0, Layer::Copper(3))),
            (1, track(0, (0.0, 5.0), (5.0, 5.0))),
            (1, via),
            (1, track(3, (5.0, 5.0), (10.0, 5.0))),
        ];
        let mut s = usb_led();
        // A via through D1, whose Dk is not given; TOP stays on D0, which is.
        s.project.boards[0] = Board {
            nets: vec![Net { name: "TOP".into() }, Net { name: "THROUGH".into() }],
            stack: LayerStack { layers: vec![row(0), diel(0, Some(4.2)), row(1), diel(1, None), row(2), diel(2, Some(4.2)), row(3)] },
            items: list.into_iter().enumerate().map(|(i, (net, kind))| Item { id: Id(i as u64 + 1), origin: None, net: Some(NetId(net)), kind }.into()).collect(),
            ..Default::default()
        }.into();
        let r = s.run("pcb.tools.net_length_report", json!({})).unwrap();
        let row = |r: &Value, n: &str| r["nets"].as_array().unwrap().iter().find(|x| x["net"] == n).unwrap().clone();
        assert!(row(&r, "THROUGH").get("delay_ps").is_none() && (row(&r, "THROUGH")["length_mm"].as_f64().unwrap() - 10.0).abs() < 0.01, "{r}");
        let note = r["delay_note"].as_str().unwrap();
        assert!(note.starts_with("no delay_ps for THROUGH: dielectric \"D1\" has no Dk"), "{note}");
        s.project.boards[0].stack.layers[3].dielectric_constant = Some(4.2);
        let full = s.run("pcb.tools.net_length_report", json!({})).unwrap();
        assert_eq!(row(&r, "TOP"), row(&full, "TOP"), "{r} {full}");
        assert_eq!(row(&r, "THROUGH")["length_mm"], row(&full, "THROUGH")["length_mm"]);
        assert!(row(&full, "THROUGH")["delay_ps"].as_f64().is_some_and(|x| x > 0.0), "{full}");
    }

    #[test]
    fn a_hidden_origin_moves_coordinates_without_a_marker() {
        let mut s = usb_led();
        s.run("pcb.tools.place_hidden_origin", json!({"at": ["5mm", "6mm"]})).unwrap();
        let o = s.project.boards[0].options.clone().unwrap();
        assert!(o.hidden && o.origin == coppercraft_model::geom::Point { x: 5_000_000, y: 6_000_000 });
        s.run("pcb.board.options", json!({"origin": ["1mm", "1mm"]})).unwrap();
        assert!(!s.project.boards[0].options.as_ref().unwrap().hidden, "Origin > Set shows the marker again");
        assert!(s.run("pcb.tools.place_hidden_origin", json!({})).is_err());
    }
}
