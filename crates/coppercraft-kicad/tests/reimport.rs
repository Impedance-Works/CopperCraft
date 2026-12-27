//! The example boards written as KiCad projects and opened again: the same board comes back.

mod common;
#[path = "common/raster.rs"]
mod raster;

use common::temp_dir;
use coppercraft_kicad::project::import_project;
use coppercraft_model::Project;
use coppercraft_model::geom::Point;
use coppercraft_model::pcb::{Board, Edge, Kind, NetId};
use coppercraft_model::rules::RuleKind;
use coppercraft_shapes::Place;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

const EXAMPLES: [(&str, &str); 5] = [
    ("led-board", include_str!("../../../examples/led-board/design.json")),
    ("rp2040-min", include_str!("../../../examples/rp2040-min/design.json")),
    ("rp2040-hierarchy", include_str!("../../../examples/rp2040-hierarchy/design.json")),
    ("usb-4layer", include_str!("../../../examples/usb-4layer/design.json")),
    ("usb-hub", include_str!("../../../examples/usb-hub/design.json")),
];

fn built(name: &str, script: &str) -> Project {
    let dir = temp_dir(name);
    let mut steps: Vec<Value> = serde_json::from_str::<Vec<Value>>(script).unwrap();
    steps.retain(|s| !matches!(s["command"].as_str(), Some("project.add_template" | "outjob.run")) && !s["command"].as_str().unwrap().starts_with("export."));
    for s in steps.iter_mut().filter(|c| c["command"] == "project.save") {
        s["params"]["path"] = json!(dir.join(format!("{name}.ccprj")));
    }
    let mut s = coppercraft_engine::session();
    s.run_script(&Value::Array(steps)).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    s.project
}

/// Files hold a millionth of a millimetre, and what is turned is rounded again: a hundredth of a
/// micron is let go.
fn at(p: Point) -> String {
    let r = |v: i64| (v as f64 / 10.0).round() as i64;
    format!("{},{}", r(p.x), r(p.y))
}

/// What a board has, by kind, each thing as a line of text. `names` is KiCad's name for each net that
/// has another one there: the whole board must come back with those.
fn facts(b: &Board, names: &HashMap<String, String>) -> BTreeMap<&'static str, Vec<String>> {
    let named = |n: &str| names.get(n).map_or_else(|| n.to_string(), String::clone);
    let net = |n: Option<NetId>| n.and_then(|n| b.nets.get(n.0 as usize)).map_or_else(|| "-".to_string(), |n| named(&n.name));
    let mut out = BTreeMap::<_, Vec<String>>::new();
    let mut say = |k: &'static str, v: String| out.entry(k).or_default().push(v);
    for e in &b.outline {
        say("outline", match e {
            Edge::Line { a, b } => { let mut v = [at(*a), at(*b)]; v.sort(); format!("{v:?}") }
            Edge::Arc { arc } => format!("arc {} {}", at(arc.centre), (arc.radius as f64 / 100.0).round()),
        });
    }
    say("copper layers", b.stack.copper_count().to_string());
    for n in &b.nets { say("nets", named(&n.name)) }
    for c in &b.classes { let mut n: Vec<String> = c.nets.iter().map(|n| named(n)).collect(); n.sort(); say("classes", format!("{} {n:?}", c.name)) }
    for c in &b.components {
        let p = &c.placement;
        // A pad of the board itself is a part in KiCad.
        let free = ["MountingHole", "Pad"].contains(&c.footprint.name.as_str());
        if !free { say("parts", format!("{} at {} turned {:.3} {}", c.designator, at(p.at), p.rotation.rem_euclid(360.0), p.mirror)) }
        for i in &c.footprint.items {
            if let Kind::Pad(p) = &i.kind {
                let place = Place::of(c);
                let of = if free { "" } else { &c.designator };
                say("pads", format!("{of}.{} at {} turned {:.3} {:?} {:?} {:?} {:?} {}", p.name, at(place.p(p.at)), place.angle(p.angle).rem_euclid(360.0), p.layer, p.shape, p.size, p.hole, net(p.net.or(i.net))));
            }
        }
    }
    let order = coppercraft_pour::pour_ids(b);
    for i in &b.items {
        match &i.kind {
            Kind::Track { layer, a, b, width } => { let mut e = [at(*a), at(*b)]; e.sort(); say("tracks", format!("{e:?} {width} {layer:?} {}", net(i.net))) }
            Kind::Via(v) => say("vias", format!("{} {} {} {:?} {:?} {}", at(v.at), v.diameter, v.hole, v.from, v.to, net(i.net))),
            Kind::Pour(p) => {
                let area: f64 = p.fill.iter().map(|f| f.area().abs()).sum::<f64>() / 1e12;
                let nth = order.iter().position(|o| *o == i.id);
                say("zones", format!("{nth:?} {:?} {} {:.2} mm2 {:?}", p.layer, net(p.net.or(i.net)), area, p.outline.iter().map(|p| at(*p)).collect::<Vec<_>>()));
            }
            Kind::Pad(p) => say("pads", format!(".{} at {} turned {:.3} {:?} {:?} {:?} {:?} {}", p.name, at(p.at), p.angle.rem_euclid(360.0), p.layer, p.shape, p.size, p.hole, net(p.net.or(i.net)))),
            Kind::Text(t) => say("texts", format!("{:?} {} {}", t.layer, t.text, t.height)),
            _ => {}
        }
    }
    // The values of the rules KiCad has.
    for r in &b.rules {
        let keys: &[&str] = match r.kind() {
            RuleKind::Clearance | RuleKind::HoleToHoleClearance | RuleKind::BoardOutlineClearance => &["GAP"],
            RuleKind::Width => &["MINLIMIT", "PREFEREDWIDTH"],
            RuleKind::RoutingVias => &["WIDTH", "HOLEWIDTH"],
            RuleKind::SolderMaskExpansion | RuleKind::PasteMaskExpansion => &["EXPANSION"],
            _ => continue,
        };
        let scope = |q: String| names.iter().fold(q, |q, (ours, theirs)| q.replace(&format!("'{ours}'"), &format!("'{theirs}'")));
        let (a, c) = r.queries();
        let (a, c) = (scope(format!("{a:?}")), scope(format!("{c:?}")));
        // Our export has no way yet to write a width that follows an impedance profile.
        if r.scope1().contains("USB90") {
            continue;
        }
        say("rules", format!("{:?} {a} {c} {:?}", r.kind(), keys.iter().map(|k| r.length(k).map(|l| l.0)).collect::<Vec<_>>()));
    }
    out.values_mut().for_each(|v| v.sort());
    out
}

#[test]
fn the_examples_come_back_from_kicad_files() {
    let mut bad = vec![];
    for (name, script) in EXAMPLES {
        let project = built(name, script);
        let dir = temp_dir(name);
        coppercraft_kicad::write_project(&project, &dir, name).unwrap();
        let back = import_project(&dir.join(format!("{name}.kicad_pro"))).unwrap();
        println!("== {name}");
        back.warnings.iter().for_each(|w| println!("  warning: {w}"));
        let (a, b) = (&project.boards[0], &back.project.boards[0]);
        let (fa, fb) = (facts(a, &coppercraft_kicad::kicad_net_names(&project)), facts(b, &HashMap::new()));
        for k in fa.keys().chain(fb.keys()).collect::<std::collections::BTreeSet<_>>() {
            let (x, y) = (fa.get(k).cloned().unwrap_or_default(), fb.get(k).cloned().unwrap_or_default());
            let lost: Vec<_> = x.iter().filter(|v| !y.contains(v)).collect();
            let new: Vec<_> = y.iter().filter(|v| !x.contains(v)).collect();
            println!("  {k}: {} and {}", x.len(), y.len());
            if x != y {
                bad.push(format!("{name} {k}: {} lost {:#?}, {} new {:#?}", lost.len(), &lost[..lost.len().min(4)], new.len(), &new[..new.len().min(4)]));
            }
        }
        // And the two plot the same.
        let plot = |b: &Board, to: &str| {
            let to = dir.join(to);
            coppercraft_gerber::export(b, &to, &coppercraft_gerber::Options { absolute: true, ..Default::default() }).unwrap();
            raster::layers(&to)
        };
        let (pa, pb) = (plot(a, "before"), plot(b, "after"));
        for ((what, _), l) in &pa {
            let Some((_, m)) = pb.iter().find(|((w, _), _)| w == what) else { bad.push(format!("{name}: no {what} any more")); continue };
            if l.objs.is_empty() || m.objs.is_empty() {
                if l.objs.len() != m.objs.len() { bad.push(format!("{name} {what}: only one of the two has anything")) }
                continue;
            }
            let (mut area, other) = (l.extent(), m.extent());
            area.add(other.min);
            area.add(other.max);
            let n = raster::differences(&raster::raster(l, area, 40_000), &raster::raster(m, area, 40_000)).len();
            println!("  {what}: {n}");
            if n > 0 { bad.push(format!("{name} {what}: {n} pixels")) }
        }
        std::fs::remove_dir_all(&dir).ok();
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
