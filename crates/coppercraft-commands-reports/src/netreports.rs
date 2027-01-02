//! Board and schematic reports that return numbers for agents: Board Information, Net Status
//! List, Routing Status, Measure Selected Objects, Report Single Pin Nets, Report Duplicate Net
//! Names Net Connectivity and Report Project Statistics. None of them changes the design.

use coppercraft_engine_core::{no_params, Command, Error, Result, Sel, Session, params};
use coppercraft_model::geom::{Point, Rect};
use coppercraft_model::{pcb, sch};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub fn all() -> Vec<&'static Command> {
    vec![&BOARD_INFO, &NET_STATUS, &ROUTING_STATUS, &MEASURE_SELECTED, &SINGLE_PIN, &DUPLICATE_NETS, &CONNECTIVITY, &STATISTICS]
}

fn board(s: &Session, i: usize) -> Result<&pcb::Board> {
    s.project.boards.get(i).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {i} (the project has {})", s.project.boards.len())))
}

fn mm(n: i64) -> f64 {
    (n as f64 / 1e3).round() / 1e3
}

/// Every pad of the board (free and in footprints), with its net.
fn pads(b: &pcb::Board) -> impl Iterator<Item = Option<pcb::NetId>> + '_ {
    b.components.iter().flat_map(|c| c.footprint.items.iter()).chain(b.items.iter().map(|i| &**i)).filter_map(|i| match &i.kind {
        pcb::Kind::Pad(p) => Some(p.net.or(i.net)),
        _ => None,
    })
}

#[derive(Deserialize)]
struct B {
    #[serde(default)]
    board: usize,
}

cmd!(BOARD_INFO, "reports.board_information", "Board Information", "Facts about a board: size of the outline, how many layers, components, pads, nets, tracks, vias, holes and pours it has, the routed copper length, and how many connections are still unrouted.", edits: false, effect: Reads,
    example: json!({"board": 0}),
    run: |s, v| {
        let a: B = params("reports.board_information", v)?;
        let b = board(s, a.board)?;
        let o = coppercraft_model::panel::outline_box(b);
        let (mut tracks, mut vias, mut pours, mut holes, mut texts) = (0, 0, 0, 0, 0);
        let mut length = 0.0;
        for i in &b.items {
            match &i.kind {
                pcb::Kind::Track { a, b, .. } => { tracks += 1; length += a.distance(*b); }
                pcb::Kind::Arc { arc, .. } => { tracks += 1; length += arc.radius as f64 * arc.sweep.to_radians().abs(); }
                pcb::Kind::Via(_) => { vias += 1; holes += 1; }
                pcb::Kind::Pour(_) => pours += 1,
                pcb::Kind::Text(_) => texts += 1,
                _ => {}
            }
        }
        let pad_count = pads(b).count();
        holes += b.components.iter().flat_map(|c| c.footprint.items.iter()).chain(b.items.iter().map(|i| &**i)).filter(|i| matches!(&i.kind, pcb::Kind::Pad(p) if p.hole.is_some())).count();
        let copper = b.stack.layers.iter().filter(|l| matches!(l.kind, pcb::StackKind::Signal | pcb::StackKind::Plane)).count();
        let unrouted = coppercraft_drc::ratsnest(b).len();
        let none = o.min.x > o.max.x;
        let size = |n: i64| if none { Value::Null } else { json!(mm(n)) };
        Ok(json!({
            "board": a.board, "name": b.name,
            "width_mm": size(if none { 0 } else { o.width() }), "height_mm": size(if none { 0 } else { o.height() }),
            "outline_edges": b.outline.len(), "cutouts": b.cutouts.len(),
            "copper_layers": copper, "layers": b.stack.layers.len(),
            "components": b.components.len(), "pads": pad_count, "nets": b.nets.len(),
            "tracks": tracks, "vias": vias, "holes": holes, "pours": pours, "texts": texts,
            "routed_length_mm": mm(length as i64), "unrouted_connections": unrouted,
        }))
    });

/// Per net: pads, routed length, vias, connections left to route.
fn net_rows(b: &pcb::Board) -> Vec<Value> {
    let rats = coppercraft_drc::ratsnest(b);
    let mut rows: Vec<(usize, f64, usize, usize)> = vec![(0, 0.0, 0, 0); b.nets.len()];
    for n in pads(b).flatten() {
        if let Some(r) = rows.get_mut(n.0 as usize) { r.0 += 1; }
    }
    for i in &b.items {
        let Some(r) = i.net.and_then(|n| rows.get_mut(n.0 as usize)) else { continue };
        match &i.kind {
            pcb::Kind::Track { a, b, .. } => r.1 += a.distance(*b),
            pcb::Kind::Arc { arc, .. } => r.1 += arc.radius as f64 * arc.sweep.to_radians().abs(),
            pcb::Kind::Via(_) => r.2 += 1,
            _ => {}
        }
    }
    for rat in &rats {
        if let Some(r) = rows.get_mut(rat.net.0 as usize) { r.3 += 1; }
    }
    b.nets.iter().zip(rows).map(|(n, (pads, len, vias, open))| {
        let status = if pads < 2 { "single pin" } else if open == 0 { "routed" } else { "unrouted" };
        json!({"net": n.name, "pads": pads, "length_mm": mm(len as i64), "vias": vias, "unrouted": open, "status": status})
    }).collect()
}

cmd!(NET_STATUS, "reports.net_status_list", "Net Status List", "Every net of a board with its pad count, routed length, vias and connections still to route; `status` is routed, unrouted or single pin.", edits: false, effect: Reads,
    example: json!({"board": 0}),
    run: |s, v| {
        let a: B = params("reports.net_status_list", v)?;
        let rows = net_rows(board(s, a.board)?);
        Ok(json!({"board": a.board, "nets": rows}))
    });

cmd!(ROUTING_STATUS, "reports.routing_status", "Routing Status", "How much of a board is routed: connections in total, routed and unrouted, the percentage complete, and the nets that still have connections to route.", edits: false, effect: Reads,
    example: json!({"board": 0}),
    run: |s, v| {
        let a: B = params("reports.routing_status", v)?;
        let rows = net_rows(board(s, a.board)?);
        let need = |r: &Value| r["pads"].as_u64().unwrap_or(0).saturating_sub(1);
        let total: u64 = rows.iter().map(need).sum();
        let open: u64 = rows.iter().map(|r| r["unrouted"].as_u64().unwrap_or(0)).sum();
        let routed = total.saturating_sub(open);
        let pct = if total == 0 { 100.0 } else { (routed as f64 * 1000.0 / total as f64).round() / 10.0 };
        let todo: Vec<&str> = rows.iter().filter(|r| r["unrouted"].as_u64().unwrap_or(0) > 0).filter_map(|r| r["net"].as_str()).collect();
        Ok(json!({"board": a.board, "connections": total, "routed": routed, "unrouted": open, "percent_routed": pct, "nets_to_route": todo}))
    });

cmd!(MEASURE_SELECTED, "reports.measure_selected_objects", "Measure Selected Objects", "The size of what is selected on a board: how many objects, the box around them (width and height in mm) and, with exactly two selected, the distance between their reference points (track ends, via and pad centres, component origins). Select with pcb.select.* first.", edits: false, effect: Reads,
    example: json!({"board": 0}),
    run: |s, v| {
        let a: B = params("reports.measure_selected_objects", v)?;
        let b = board(s, a.board)?;
        let mut pts: Vec<Vec<Point>> = vec![];
        for sel in &s.selection {
            let Sel::Board { board: bi, id } = sel else { continue };
            if *bi != a.board { continue }
            if let Some(c) = b.components.iter().find(|c| c.id.0 == *id) {
                pts.push(vec![c.placement.at]);
            } else if let Some(i) = b.items.iter().find(|i| i.id.0 == *id) {
                pts.push(match &i.kind {
                    pcb::Kind::Track { a, b, .. } => vec![*a, *b],
                    pcb::Kind::Via(v) => vec![v.at],
                    pcb::Kind::Pad(p) => vec![p.at],
                    pcb::Kind::Arc { arc, .. } => vec![arc.centre],
                    pcb::Kind::Fill { a, b, angle, .. } => coppercraft_model::outline::fill_ring(*a, *b, *angle),
                    _ => continue,
                });
            }
        }
        if pts.is_empty() {
            return Err(Error::Refused("nothing is selected on this board; select objects first (click them, or pcb.select.all)".into()));
        }
        let mut r = Rect::EMPTY;
        for p in pts.iter().flatten() { r.add(*p); }
        let mid = |p: &[Point]| Point { x: p.iter().map(|q| q.x).sum::<i64>() / p.len() as i64, y: p.iter().map(|q| q.y).sum::<i64>() / p.len() as i64 };
        let between = (pts.len() == 2).then(|| {
            let (m, n) = (mid(&pts[0]), mid(&pts[1]));
            json!({"distance_mm": mm(m.distance(n) as i64), "dx_mm": mm(n.x - m.x), "dy_mm": mm(n.y - m.y)})
        });
        Ok(json!({"objects": pts.len(), "width_mm": mm(r.width()), "height_mm": mm(r.height()), "between_two": between}))
    });

cmd!(SINGLE_PIN, "reports.report_single_pin_nets", "Report Single Pin Nets", "Schematic nets that touch only one pin: usually a wire that goes nowhere or a pin left unconnected under a label.", edits: false, effect: Reads,
    example: json!({}),
    run: |s, v| {
        no_params("reports.report_single_pin_nets", v)?;
        let nl = coppercraft_connect::netlist(&s.project);
        let nets: Vec<Value> = nl.nets.iter().filter(|n| n.pins.len() == 1).map(|n| json!({"net": n.name, "pin": format!("{}.{}", n.pins[0].designator, n.pins[0].pin)})).collect();
        Ok(json!({"count": nets.len(), "nets": nets}))
    });

cmd!(DUPLICATE_NETS, "reports.report_duplicate_net_names", "Report Duplicate Net Names", "Net names that more than one separate net carries (for example the same net label on two sheets that are not joined, or two automatically named nets that clash), with the pins on each.", edits: false, effect: Reads,
    example: json!({}),
    run: |s, v| {
        no_params("reports.report_duplicate_net_names", v)?;
        let nl = coppercraft_connect::netlist(&s.project);
        let mut by: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
        for n in &nl.nets {
            by.entry(n.name.as_str()).or_default().push(json!(n.pins.iter().map(|p| format!("{}.{}", p.designator, p.pin)).collect::<Vec<_>>()));
        }
        let dup: Vec<Value> = by.into_iter().filter(|(_, v)| v.len() > 1).map(|(n, v)| json!({"net": n, "separate_nets": v.len(), "pins": v})).collect();
        Ok(json!({"count": dup.len(), "duplicates": dup}))
    });

cmd!(CONNECTIVITY, "reports.net_connectivity", "Net Connectivity", "What every schematic net joins: its pins, the sheets it is drawn on and the net labels, power ports and ports that name it. `net` keeps one net; `count` is how many are listed. Use it to check that two parts meant to be connected really are.", edits: false, effect: Reads,
    example: json!({}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { net: Option<String> }
        let a: A = params("reports.net_connectivity", v)?;
        let nl = coppercraft_connect::netlist(&s.project);
        let mut on: BTreeMap<&str, (BTreeSet<usize>, BTreeSet<String>)> = BTreeMap::new();
        for ((sheet, id), net) in &nl.items {
            let drawn = nl.drawn.get(*sheet).copied().unwrap_or(*sheet);
            let Some(sh) = s.project.sheets.get(drawn) else { continue };
            let e = on.entry(net).or_default();
            e.0.insert(drawn);
            let named = sh.items.iter().find(|i| i.id == *id).and_then(|i| match &i.kind {
                sch::Kind::NetLabel(l) => Some(format!("net label {}", l.text)),
                sch::Kind::PowerPort(p) => Some(format!("power port {}", p.net)),
                sch::Kind::Port(p) => Some(format!("port {}", p.name)),
                _ => None,
            });
            e.1.extend(named);
        }
        let nets: Vec<Value> = nl.nets.iter().filter(|n| a.net.as_deref().is_none_or(|w| w.eq_ignore_ascii_case(&n.name))).map(|n| {
            let (sheets, names) = on.get(n.name.as_str()).cloned().unwrap_or_default();
            json!({
                "net": n.name,
                "pins": n.pins.iter().map(|p| format!("{}.{}", p.designator, p.pin)).collect::<Vec<_>>(),
                "sheets": sheets.iter().map(|i| &s.project.sheets[*i].name).collect::<Vec<_>>(),
                "named_by": names,
            })
        }).collect();
        if let (Some(w), true) = (&a.net, nets.is_empty()) {
            return Err(Error::Refused(format!("no net {w} on the schematic (reports.net_connectivity without `net` lists them all)")));
        }
        Ok(json!({"count": nets.len(), "nets": nets}))
    });

cmd!(STATISTICS, "reports.report_project_statistics", "Report Project Statistics", "Counts for the whole project: sheets, boards, components, pins, nets, wires, net labels, ports, power ports and sheet symbols, plus parts on boards and total board objects.", edits: false, effect: Reads,
    example: json!({}),
    run: |s, v| {
        no_params("reports.report_project_statistics", v)?;
        let p = &s.project;
        let (mut components, mut wires, mut labels, mut ports, mut power, mut symbols, mut text, mut other) = (0, 0, 0, 0, 0, 0, 0, 0);
        let mut pins = 0;
        for i in p.sheets.iter().flat_map(|sh| &sh.items) {
            match &i.kind {
                sch::Kind::Component(c) => { components += 1; pins += c.symbol.pins.len(); }
                sch::Kind::Wire { .. } | sch::Kind::Bus { .. } => wires += 1,
                sch::Kind::NetLabel(_) => labels += 1,
                sch::Kind::Port(_) => ports += 1,
                sch::Kind::PowerPort(_) => power += 1,
                sch::Kind::SheetSymbol(_) => symbols += 1,
                sch::Kind::Text(_) | sch::Kind::TextFrame(_) => text += 1,
                _ => other += 1,
            }
        }
        let nets = coppercraft_connect::netlist(p).nets.len();
        Ok(json!({
            "sheets": p.sheets.len(), "boards": p.boards.len(), "components": components, "pins": pins, "nets": nets,
            "wires": wires, "net_labels": labels, "ports": ports, "power_ports": power, "sheet_symbols": symbols, "texts": text, "other_objects": other,
            "board_components": p.boards.iter().map(|b| b.components.len()).sum::<usize>(),
            "board_objects": p.boards.iter().map(|b| b.items.len()).sum::<usize>(),
        }))
    });

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn reports_run_on_an_empty_project() {
        let mut s = coppercraft_engine::session();
        s.run("project.new", json!({"name": "T"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let i = s.run("reports.board_information", json!({})).unwrap();
        assert_eq!(i["components"], 0);
        let r = s.run("reports.routing_status", json!({})).unwrap();
        assert_eq!(r["percent_routed"], 100.0);
        assert!(s.run("reports.measure_selected_objects", json!({})).is_err());
        assert_eq!(s.run("reports.report_single_pin_nets", json!({})).unwrap()["count"], 0);
        assert_eq!(s.run("reports.report_project_statistics", json!({})).unwrap()["boards"], 1);
    }

    #[test]
    fn connectivity_keeps_the_drawn_sheet_and_label_on_repeated_channels() {
        let mut s = coppercraft_engine::session();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Child"})).unwrap();
        let part = s.run("sch.place.part", json!({"sheet": 1, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        let pin = &part["pins"][0]["at"];
        let (x, y) = (pin["x"].as_i64().unwrap(), pin["y"].as_i64().unwrap());
        s.run("sch.place.wire", json!({"sheet": 1, "points": [[x, y], [x - 25400 * 500, y]]})).unwrap();
        s.run("sch.place.net_label", json!({"sheet": 1, "at": [x - 25400 * 200, y], "text": "MID"})).unwrap();
        s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["4000mil", "5000mil"], "name": "Repeat(Ch, 1, 2)", "file": "Child", "entries": []})).unwrap();
        s.run("sch.set_net_scope", json!({"scope": "Hierarchical"})).unwrap();
        let r = s.run("reports.net_connectivity", json!({"net": "MID.2"})).unwrap();
        assert_eq!(r["count"], 1, "{r:#}");
        assert_eq!(r["nets"][0]["sheets"], json!(["Child"]), "{r:#}");
        assert_eq!(r["nets"][0]["named_by"], json!(["net label MID"]), "{r:#}");
        assert!(!r["nets"][0]["pins"].as_array().unwrap().is_empty());
    }
}
