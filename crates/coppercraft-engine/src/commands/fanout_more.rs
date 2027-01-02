//! Route > Fanout > Component, Selected Components, Net, Pad and Connection: pcb.fanout run over
//! every net of the chosen parts or pads.

use super::P;
use crate::{Command, Error, Result, Sel, Session, params};
use coppercraft_model::geom::{Point, distance_to_segment};
use coppercraft_model::pcb;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub fn all() -> Vec<&'static Command> {
    vec![&FAN_COMPONENT, &FAN_SELECTED, &FAN_NET, &FAN_PAD, &FAN_CONNECTION]
}

#[derive(Deserialize)]
struct A {
    #[serde(default)]
    board: usize,
    component: Option<String>,
    designators: Option<Vec<String>>,
    net: Option<String>,
    pad: Option<String>,
    nets: Option<Vec<String>>,
    layer: Option<serde_json::Value>,
    at: Option<P>,
}

/// The nets of a part's SMD copper pads, by name.
fn part_nets(b: &pcb::Board, d: &str) -> Result<Vec<String>> {
    let c = b.components.iter().find(|c| c.designator == d).ok_or_else(|| Error::Refused(format!("no component {d} on the board (update the PCB first)")))?;
    let nets: BTreeSet<String> = c.footprint.items.iter().filter_map(|i| match &i.kind {
        pcb::Kind::Pad(p) if p.hole.is_none() && matches!(p.layer, pcb::Layer::Copper(_)) => p.net.or(i.net).map(|n| b.nets[n.0 as usize].name.clone()),
        _ => None,
    }).collect();
    Ok(nets.into_iter().collect())
}

/// Run pcb.fanout once per (part, net) and gather the results. A net with nothing to fan out
/// is reported in `skipped` rather than stopping the rest.
fn fan(s: &mut Session, a: &A, jobs: Vec<(Option<String>, String, Vec<String>)>) -> Result<Value> {
    let (mut ids, mut fanned, mut skipped) = (vec![], vec![], vec![]);
    for (part, net, pads) in jobs {
        if a.nets.as_ref().is_some_and(|n| !n.contains(&net)) {
            continue;
        }
        let mut p = json!({"board": a.board, "net": &net});
        if let Some(c) = &part {
            p["component"] = json!(c);
        }
        if !pads.is_empty() {
            p["pads"] = json!(pads);
        }
        if let Some(l) = &a.layer {
            p["layer"] = l.clone();
        }
        match s.run("pcb.fanout", p) {
            Ok(r) => {
                ids.extend(r["ids"].as_array().cloned().unwrap_or_default());
                fanned.extend(r["fanned"].as_array().cloned().unwrap_or_default());
                skipped.extend(r["skipped"].as_array().cloned().unwrap_or_default());
            }
            Err(e) => skipped.push(json!({"net": net, "component": part, "why": e.to_string()})),
        }
    }
    if fanned.is_empty() && skipped.is_empty() {
        return Err(Error::Refused("nothing to fan out: the parts have no SMD pads on a net".into()));
    }
    Ok(json!({"ids": ids, "fanned": fanned, "skipped": skipped}))
}

fn parts(s: &mut Session, a: A, designators: Vec<String>) -> Result<Value> {
    let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
    let mut jobs = vec![];
    for d in &designators {
        for n in part_nets(b, d)? {
            jobs.push((Some(d.clone()), n, vec![]));
        }
    }
    fan(s, &a, jobs)
}

const LAYER_NOTE: &str = "`layer` is where the vias lead (default the other side) and `nets` limits it to some nets.";

cmd!(FAN_COMPONENT, "pcb.route.fanout.fan_out_component", "Fan Out Component", "Fan out every SMD pad of `component` that is on a net, with a short track and a via each, as pcb.fanout does one net at a time. Returns the new `ids`, the `fanned` pads and the `skipped` ones with the reason.", edits: true,
    example: json!({"board": 0, "component": "U1"}),
    run: |s, v| {
        let a: A = params("pcb.route.fanout.fan_out_component", v)?;
        let Some(d) = a.component.clone() else { return Err(Error::Refused(format!("give the `component` to fan out, such as \"U1\". {LAYER_NOTE}"))) };
        parts(s, a, vec![d])
    });

cmd!(FAN_SELECTED, "pcb.route.fanout.fan_out_selected_components", "Fan Out Selected Components", "Fan out every SMD pad on a net of the selected parts (or `designators`), as Fan Out Component does for one.", edits: true,
    example: json!({"board": 0, "designators": ["U1", "U2"]}),
    run: |s, v| {
        let a: A = params("pcb.route.fanout.fan_out_selected_components", v)?;
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        let d = a.designators.clone().unwrap_or_else(|| s.selection.iter().filter_map(|x| match x {
            Sel::Board { board, id } if *board == a.board => b.components.iter().find(|c| c.id.0 == *id).map(|c| c.designator.clone()),
            _ => None,
        }).collect());
        if d.is_empty() {
            return Err(Error::Refused("select the parts to fan out first, or give `designators`".into()));
        }
        parts(s, a, d)
    });

cmd!(FAN_NET, "pcb.route.fanout.fan_out_net", "Fan Out Net", "Fan out every SMD pad of `net` on the board, as pcb.fanout does without a component.", edits: true,
    example: json!({"board": 0, "net": "GND"}),
    run: |s, v| {
        let a: A = params("pcb.route.fanout.fan_out_net", v)?;
        let Some(n) = a.net.clone() else { return Err(Error::Refused("give the `net` to fan out, such as \"GND\"".into())) };
        let mut p = json!({"board": a.board, "net": n});
        if let Some(l) = &a.layer {
            p["layer"] = l.clone();
        }
        s.run("pcb.fanout", p)
    });

cmd!(FAN_PAD, "pcb.route.fanout.fan_out_pad", "Fan Out Pad", "Fan out one SMD pad, `pad` as \"U1.3\", on its own net.", edits: true,
    example: json!({"board": 0, "pad": "U1.3"}),
    run: |s, v| {
        let a: A = params("pcb.route.fanout.fan_out_pad", v)?;
        let Some(pad) = a.pad.clone() else { return Err(Error::Refused("give the `pad` to fan out, such as \"U1.3\"".into())) };
        let (d, num) = pad.rsplit_once('.').ok_or_else(|| Error::Refused(format!("`{pad}` is not a pad: write it as designator.pad, such as U1.3")))?;
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        let c = &b.components[super::channels::part_index(b, d, num)?];
        let net = c.footprint.items.iter().find_map(|i| match &i.kind {
            pcb::Kind::Pad(p) if p.name == num => Some(p.net.or(i.net)),
            _ => None,
        }).ok_or_else(|| Error::Refused(format!("{d} has no pad {num}")))?;
        let net = net.map(|n| b.nets[n.0 as usize].name.clone()).ok_or_else(|| Error::Refused(format!("{pad} is on no net: there is nothing to fan out to")))?;
        fan(s, &a, vec![(Some(d.to_string()), net, vec![pad.clone()])])
    });

/// Ratsnest ends are pad bounding-box centres, which may round a nanometre off the pad's own.
const NEAR: f64 = 1_000.0;

/// The SMD copper pad of a part whose centre is at `at`, as "U1.3", with its net.
fn smd_pad_at(b: &pcb::Board, at: Point) -> Option<(String, String, pcb::NetId)> {
    b.components.iter().find_map(|c| c.footprint.items.iter().find_map(|i| match &i.kind {
        pcb::Kind::Pad(p) if p.hole.is_none() && matches!(p.layer, pcb::Layer::Copper(_)) && c.placement.apply(p.at).distance(at) <= NEAR => {
            p.net.or(i.net).map(|n| (c.designator.clone(), format!("{}.{}", c.designator, p.name), n))
        }
        _ => None,
    }))
}

cmd!(FAN_CONNECTION, "pcb.route.fanout.fan_out_connection", "Fan Out Connection", "Fan out both ends of one connection still to route (a ratsnest line): the one nearest the point `at`, or the shortest one from the pad `pad` (\"U1.3\"). Each end that is an SMD pad gets a short track and a via, as Fan Out Pad does; an end on a through-hole pad or a via needs none. Returns the new `ids`, the `fanned` pads and the `skipped` ones with why.", edits: true,
    example: json!({"board": 0, "pad": "U1.3"}),
    run: |s, v| {
        let a: A = params("pcb.route.fanout.fan_out_connection", v)?;
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        let rats = coppercraft_drc::pad_ratsnest(b);
        let rat = match (&a.pad, &a.at) {
            (Some(pad), _) => {
                let (d, num) = pad.rsplit_once('.').ok_or_else(|| Error::Refused(format!("`{pad}` is not a pad: write it as designator.pad, such as U1.3")))?;
                let c = &b.components[super::channels::part_index(b, d, num)?];
                let at = c.footprint.items.iter().find_map(|i| match &i.kind {
                    pcb::Kind::Pad(p) if p.name == num => Some(c.placement.apply(p.at)),
                    _ => None,
                }).ok_or_else(|| Error::Refused(format!("{d} has no pad {num}")))?;
                rats.iter().find(|r| r.a.distance(at) <= NEAR || r.b.distance(at) <= NEAR).ok_or_else(|| Error::Refused(format!("{pad} has no connection left to route: it is routed, or alone on its net")))?
            }
            (None, Some(p)) => {
                let q = p.pt();
                rats.iter().min_by(|x, y| distance_to_segment(q, x.a, x.b).total_cmp(&distance_to_segment(q, y.a, y.b))).ok_or_else(|| Error::Refused("the board has no connections left to route".into()))?
            }
            (None, None) => return Err(Error::Refused("give the `pad` (\"U1.3\") or a point `at` on the connection to fan out".into())),
        };
        let net = b.nets.get(rat.net.0 as usize).map(|n| n.name.clone()).unwrap_or_default();
        let ends: Vec<(Option<String>, String, Vec<String>)> = [rat.a, rat.b].into_iter().filter_map(|q| smd_pad_at(b, q)).map(|(d, pad, _)| (Some(d), net.clone(), vec![pad])).collect();
        if ends.is_empty() {
            return Err(Error::Refused(format!("neither end of that {net} connection is an SMD pad: through-hole pads and vias need no fanout")));
        }
        fan(s, &a, ends)
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::json;

    #[test]
    fn fan_out_component_covers_each_net_and_pad_by_name() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "40mm"]})).unwrap();
        s.run("pcb.place.footprint", json!({"part": "RES-0603", "at": ["20mm", "20mm"], "designator": "R1"})).unwrap();
        let b = &mut s.project.boards[0];
        let first = b.nets.len() as u32;
        b.nets.push(coppercraft_model::pcb::Net { name: "A".into() });
        b.nets.push(coppercraft_model::pcb::Net { name: "GND".into() });
        let mut k = first;
        for i in &mut b.components[0].footprint.items {
            if let coppercraft_model::pcb::Kind::Pad(p) = &mut i.kind {
                p.net = Some(coppercraft_model::pcb::NetId(k));
                i.net = Some(coppercraft_model::pcb::NetId(k));
                k += 1;
            }
        }
        let r = s.run("pcb.route.fanout.fan_out_component", json!({"component": "R1"})).unwrap();
        assert_eq!(r["skipped"], json!([]), "{r}");
        let fanned = r["fanned"].as_array().unwrap();
        assert_eq!(fanned.len(), 2, "{r}");
        assert!(fanned.contains(&json!("R1.1")) && fanned.contains(&json!("R1.2")), "{r}");
        assert!(s.run("pcb.route.fanout.fan_out_component", json!({})).is_err());
        assert!(s.run("pcb.route.fanout.fan_out_pad", json!({"pad": "R1"})).unwrap_err().to_string().contains("designator.pad"));
        assert!(s.run("pcb.route.fanout.fan_out_selected_components", json!({})).unwrap_err().to_string().contains("select the parts"));
    }

    #[test]
    fn fan_out_gives_each_of_two_pads_with_one_name_its_own_via() {
        use coppercraft_model::pcb;
        for via_in_pad in [false, true] {
            let mut s = crate::session();
            s.run("pcb.board.add", json!({"name": "B"})).unwrap();
            s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "40mm"]})).unwrap();
            s.run("pcb.place.footprint", json!({"part": "RES-0603", "at": ["20mm", "20mm"], "designator": "J1"})).unwrap();
            let b = &mut s.project.boards[0];
            let net = pcb::NetId(b.nets.len() as u32);
            b.nets.push(pcb::Net { name: "GND".into() });
            // A connector shell: both pads are called SH.
            for i in &mut b.components[0].footprint.items {
                if let pcb::Kind::Pad(p) = &mut i.kind {
                    (p.name, p.net, i.net) = ("SH".into(), Some(net), Some(net));
                }
            }
            let c = &b.components[0];
            let pads: Vec<_> = c.footprint.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(c.placement.apply(p.at)) } else { None }).collect();
            s.run("pcb.fanout", json!({"net": "GND", "via_in_pad": via_in_pad})).unwrap();
            let vias: Vec<_> = s.project.boards[0].items.iter().filter_map(|i| if let pcb::Kind::Via(v) = &i.kind { Some(v.at) } else { None }).collect();
            assert_eq!(vias.len(), 2, "via_in_pad {via_in_pad}: {vias:?}");
            for (pad, other) in [(pads[0], pads[1]), (pads[1], pads[0])] {
                assert!(vias.iter().any(|v| v.distance(pad) < v.distance(other) && (!via_in_pad || *v == pad)), "via_in_pad {via_in_pad}: no via for {pad:?}: {vias:?}");
            }
        }
    }

    /// Fan Out Pad, Connection and Component on the USB LED board, placed but not routed, with the
    /// JLCPCB rules: each adds stubs and vias, and DRC finds nothing new but fewer open ends.
    #[test]
    fn fanouts_on_the_usb_led_board_stay_drc_clean() {
        let script: Vec<serde_json::Value> = serde_json::from_str(include_str!("../../../../examples/usb_led_board.json")).unwrap();
        let upto = script.iter().position(|x| x["command"] == "pcb.place.line").unwrap();
        let mut s = crate::session();
        s.run_script(&json!(script[..upto])).unwrap();
        s.run("project.add_template", json!({"kind": "rules", "name": "JLCPCB 2-layer", "board": 0})).unwrap();
        let other = |s: &Session| {
            let mut m: Vec<String> = coppercraft_drc::check(&s.project.boards[0]).into_iter().filter(|v| v.kind != coppercraft_drc::Kind::Unrouted).map(|v| v.message).collect();
            m.sort();
            m
        };
        let vias = |s: &Session| s.project.boards[0].items.iter().filter(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Via(_))).count();
        let before = other(&s);
        let r = s.run("pcb.route.fanout.fan_out_pad", json!({"pad": "R3.2"})).unwrap();
        assert_eq!(r["fanned"], json!(["R3.2"]), "{r}");
        assert_eq!(vias(&s), 1);
        let r = s.run("pcb.route.fanout.fan_out_connection", json!({"pad": "C1.1"})).unwrap();
        assert!(!r["fanned"].as_array().unwrap().is_empty() && r["fanned"].as_array().unwrap().len() <= 2, "{r}");
        assert!(r["fanned"].as_array().unwrap().contains(&json!("C1.1")), "{r}");
        let r = s.run("pcb.route.fanout.fan_out_component", json!({"component": "U1"})).unwrap();
        assert!(!r["fanned"].as_array().unwrap().is_empty(), "{r}");
        assert!(vias(&s) >= 3);
        assert_eq!(other(&s), before, "fanout added DRC violations");
        let err = s.run("pcb.route.fanout.fan_out_connection", json!({})).unwrap_err().to_string();
        assert!(err.contains("`pad`"), "{err}");
    }
}
