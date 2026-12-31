//! Setting a board's layers keeps the copper of its internal planes. A board from Altium lists a
//! plane as a layer of its own (`Plane(n)`), and its polygons, split lines and text are on that.

use coppercraft_engine::Session;
use coppercraft_model::geom::{Point, mm, pt};
use coppercraft_model::pcb::{Hole, Item, Kind, Layer, LayerStack, Pad, PadShape, StackKind, StackLayer};
use serde_json::{Value, json};

const BOTH: (f64, f64) = (5.0, 3.0);
const GND_ONLY: (f64, f64) = (15.0, 3.0);

fn at((x, y): (f64, f64)) -> Point {
    pt(mm(x), mm(y))
}

fn row(layer: Layer, name: &str, kind: StackKind, altium: u8) -> StackLayer {
    StackLayer { layer: Some(layer), name: name.into(), kind, thickness: 35_000, material: "Copper".into(), dielectric_constant: None, ply: None, altium: Some(altium) }
}

/// Four layers as an import has them. GND covers its plane and PWR the left half of its own. Each
/// net has two pads that only its plane joins, and a via.
fn board() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["20mm", "20mm"]})).unwrap();
    let mut layers = vec![row(Layer::Copper(0), "Top", StackKind::Signal, 1), row(Layer::Plane(0), "GND", StackKind::Plane, 39), row(Layer::Plane(1), "PWR", StackKind::Plane, 40), row(Layer::Copper(3), "Bottom", StackKind::Signal, 32)];
    for k in (1..4).rev() {
        layers.insert(k, StackLayer { layer: None, name: format!("Core {k}"), kind: StackKind::Dielectric, thickness: 480_000, material: "FR-4".into(), dielectric_constant: Some(4.6), ply: None, altium: None });
    }
    s.project.boards[0].stack = LayerStack { layers };
    for (net, x) in [("GND", "2mm"), ("PWR", "8mm")] {
        s.run("pcb.place.via", json!({"board": 0, "net": net, "at": [x, "10mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
    }
    for (net, x) in [("GND", 2.0), ("PWR", 8.0)] {
        for y in [6.0, 14.0] {
            let id = s.project.new_id();
            let b = &mut s.project.boards[0];
            let net = b.nets.iter().position(|n| n.name == net).map(|i| coppercraft_model::pcb::NetId(i as u32));
            let hole = Hole { diameter: mm(0.8), slot: None, plated: true };
            let pad = Pad { name: "1".into(), at: at((x, y)), angle: 0.0, layer: Layer::MultiLayer, shape: PadShape::Round, size: pt(mm(1.5), mm(1.5)), bottom: None, mid: None, mid_layers: None, expansion: Default::default(), hole: Some(hole), net };
            b.items.push(Item { id, origin: None, net, kind: Kind::Pad(pad) }.into());
        }
    }
    for (net, layer, right) in [("GND", 1, "20mm"), ("PWR", 2, "10mm")] {
        s.run("pcb.pour.add", json!({"board": 0, "net": net, "layer": layer, "points": [[0, 0], [right, 0], [right, "20mm"], [0, "20mm"]]})).unwrap();
    }
    assert_eq!(on(&s, "GND"), [Layer::Plane(0)]);
    sound(&s, "as imported");
    s
}

fn copper(s: &Session) -> Vec<&StackLayer> {
    s.project.boards[0].stack.layers.iter().filter(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane)).collect()
}

fn find<'a>(s: &'a Session, name: &str) -> (usize, &'a StackLayer) {
    copper(s).into_iter().enumerate().find(|(_, l)| l.name == name).unwrap_or_else(|| panic!("no layer {name}"))
}

/// The layers of the polygons on `net`.
fn on(s: &Session, net: &str) -> Vec<Layer> {
    let b = &s.project.boards[0];
    b.items.iter().filter_map(|i| if let Kind::Pour(p) = &i.kind { Some(p) } else { None }).filter(|p| p.net.and_then(|n| b.net_name(n)) == Some(net)).map(|p| p.layer).collect()
}

/// Whether the Gerber of the layer called `name` has copper at two places.
fn dark(s: &Session, name: &str) -> [bool; 2] {
    let (p, _) = find(s, name);
    let files = coppercraft_gerber::render(&s.project.boards[0], &coppercraft_gerber::Options::default());
    let (file, text) = files.iter().find(|(n, _)| n.contains(&format!("In{p}"))).unwrap_or_else(|| panic!("no file for {name}"));
    let cu = coppercraft_gerber::read::read_text(file, text);
    [BOTH, GND_ONLY].map(|q| cu.dark_at(at(q)))
}

/// Each plane's copper is in its Gerber and joins its pads, and DRC finds nothing.
fn sound(s: &Session, why: &str) {
    assert_eq!((dark(s, "GND"), dark(s, "PWR")), ([true, true], [true, false]), "{why}");
    let drc = s.clone().run("pcb.drc", json!({"board": 0})).unwrap();
    assert_eq!(drc["count"], 0, "{why}: {}", drc["violations"]);
}

/// The layer called `name` is still Altium's plane, with its number and its polygon.
fn still_plane(s: &Session, name: &str, n: u8, why: &str) {
    let l = find(s, name).1;
    assert_eq!((l.layer, l.altium, l.kind), (Some(Layer::Plane(n)), Some(39 + n), StackKind::Plane), "{why}");
    assert_eq!(on(s, name), [Layer::Plane(n)], "{why}");
}

fn plane(name: &str) -> Value {
    json!({"name": name, "kind": "plane"})
}

/// `change` on the board, checked, and undone to exactly what was there.
fn changed(cmd: &str, change: Value) -> Session {
    let s = undoable(cmd, &change);
    sound(&s, &change.to_string());
    s
}

fn undoable(cmd: &str, change: &Value) -> Session {
    let mut s = board();
    let before = s.project.clone();
    s.run(cmd, change.clone()).unwrap_or_else(|e| panic!("{change}: {e}"));
    let mut undone = s.clone();
    undone.run("edit.undo", json!({})).unwrap();
    assert!(undone.project == before, "undo of {change}");
    s
}

/// PWR changed between a plane and a signal layer: its copper is all there and joins its pads. DRC
/// asks only for a repour, as the two kinds join pads by different rules, and then finds nothing.
fn sound_once_poured(s: &mut Session, why: &str) {
    assert_eq!((dark(s, "GND"), dark(s, "PWR")), ([true, true], [true, false]), "{why}");
    let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
    let kinds: Vec<&str> = drc["violations"].as_array().unwrap().iter().map(|v| v["kind"].as_str().unwrap()).collect();
    assert!(kinds.iter().all(|k| ["unpoured_polygon", "polygon_connect"].contains(k)), "{why}: {}", drc["violations"]);
    s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
    sound(s, why);
}

#[test]
fn planes_stay_planes_when_the_layers_are_set() {
    let four = json!(["Top", plane("GND"), plane("PWR"), "Bottom"]);
    let more = json!(["Top", plane("GND"), plane("PWR"), "Sig 1", "Sig 2", "Bottom"]);
    let between = json!(["Top", plane("GND"), "Sig 1", "Sig 2", plane("PWR"), "Bottom"]);
    let swapped = json!(["Top", plane("PWR"), plane("GND"), "Bottom"]);
    for layers in [json!(4), json!(6), four, more, between, swapped] {
        let s = changed("pcb.stackup", json!({"board": 0, "layers": layers}));
        still_plane(&s, "GND", 0, &layers.to_string());
        still_plane(&s, "PWR", 1, &layers.to_string());
        assert_eq!((copper(&s)[0].altium, copper(&s).last().unwrap().altium), (Some(1), Some(32)), "{layers}");
    }
    let s = changed("pcb.stackup", json!({"board": 0, "layers": ["Top", plane("PWR"), plane("GND"), "Bottom"]}));
    assert_eq!((find(&s, "PWR").0, find(&s, "GND").0), (1, 2));
}

#[test]
fn planes_stay_planes_under_a_preset() {
    for preset in ["JLC04161H-7628", "JLC06161H-2116"] {
        for (cmd, args) in [("pcb.stackup", json!({"board": 0, "preset": preset})), ("pcb.stackup.apply", json!({"board": 0, "stackup": preset}))] {
            let s = changed(cmd, args);
            still_plane(&s, "GND", 0, preset);
            still_plane(&s, "PWR", 1, preset);
        }
    }
}

#[test]
fn one_layer_added_moved_or_taken_away_leaves_the_planes_whole() {
    // Six layers, then two of them moved, then the two empty ones taken away again.
    let mut s = board();
    for layers in [json!(["Top", "Sig 1", plane("GND"), plane("PWR"), "Sig 2", "Bottom"]), json!(["Top", plane("GND"), "Sig 1", "Sig 2", plane("PWR"), "Bottom"]), json!(["Top", plane("GND"), plane("PWR"), "Bottom"])] {
        s.run("pcb.stackup", json!({"board": 0, "layers": layers})).unwrap();
        sound(&s, &layers.to_string());
        still_plane(&s, "GND", 0, &layers.to_string());
        still_plane(&s, "PWR", 1, &layers.to_string());
    }
}

#[test]
fn a_plane_named_as_a_signal_layer_takes_its_copper_along() {
    for layers in [json!(["Top", plane("GND"), "PWR", "Bottom"]), json!(["Top", plane("GND"), "Sig 1", "Sig 2", "PWR", "Bottom"])] {
        let mut s = undoable("pcb.stackup", &json!({"board": 0, "layers": layers}));
        sound_once_poured(&mut s, &layers.to_string());
        let (p, l) = find(&s, "PWR");
        assert_eq!((l.layer, l.kind), (Some(Layer::Copper(p as u8)), StackKind::Signal), "{layers}");
        assert_eq!(on(&s, "PWR"), [Layer::Copper(p as u8)], "{layers}");
        still_plane(&s, "GND", 0, &layers.to_string());
        // Named a plane again, it is Altium's plane again.
        let back = copper(&s).iter().map(|l| if ["GND", "PWR"].contains(&l.name.as_str()) { plane(&l.name) } else { json!(l.name) }).collect::<Vec<_>>();
        s.run("pcb.stackup", json!({"board": 0, "layers": back})).unwrap();
        still_plane(&s, "PWR", 1, &layers.to_string());
        sound_once_poured(&mut s, &layers.to_string());
    }
}

#[test]
fn a_plane_with_copper_on_it_is_not_dropped() {
    for (layers, says) in [(json!(2), ["GND has Polygon 1", "PWR has Polygon 2"]), (json!(["Top", "Bottom"]), ["GND has Polygon 1", "PWR has Polygon 2"]), (json!(["Top", "Sig 1", plane("GND"), "Sig 2", "Sig 3", "Bottom"]), ["PWR has Polygon 2", "Name PWR in `layers`"])] {
        let mut s = board();
        let before = s.project.clone();
        let e = s.run("pcb.stackup", json!({"board": 0, "layers": layers})).unwrap_err().to_string();
        assert!(says.iter().all(|t| e.contains(t)), "{layers}: {e}");
        assert!(s.project == before, "{layers}: the board changed");
    }
}

#[test]
fn all_that_names_a_layer_follows_it() {
    use coppercraft_model::pcb::Stripped;
    let mut s = board();
    s.run("pcb.place.footprint", json!({"part": "RES-0603", "at": ["15mm", "15mm"], "designator": "R1"})).unwrap();
    s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "target": 50, "layer": "Top", "bottom_ref": "PWR"})).unwrap();
    let id = s.project.new_id();
    let b = &mut s.project.boards[0];
    // A bottom-side part counts its layers from the bottom, so this is on the GND layer.
    b.components[0].placement.mirror = true;
    b.components[0].footprint.items.push(Item { id, origin: None, net: None, kind: Kind::Track { layer: Layer::Copper(2), a: pt(0, 0), b: pt(mm(1.0), 0), width: mm(0.2) } });
    b.options.get_or_insert_default().hidden_layers = vec![Layer::Plane(1), Layer::Copper(3), Layer::TopOverlay];
    b.stripped = vec![Stripped { id, pad: None, layers: vec![Layer::Copper(1), Layer::Plane(1)] }];
    s.run("pcb.stackup", json!({"board": 0, "layers": ["Top", "Sig 1", plane("GND"), "Sig 2", "PWR", "Bottom"]})).unwrap();
    let b = &s.project.boards[0];
    let Kind::Track { layer, .. } = b.components[0].footprint.items.last().unwrap().kind else { panic!("not the track") };
    assert_eq!(layer, Layer::Copper(3), "GND is the fourth layer from the bottom");
    assert_eq!(b.options.as_ref().unwrap().hidden_layers, [Layer::Copper(4), Layer::Copper(5), Layer::TopOverlay]);
    assert_eq!(b.stripped[0].layers, [Layer::Plane(0), Layer::Copper(4)]);
    let x = &b.impedance[0].layers[0];
    assert_eq!((x.layer, x.bottom_ref), (Layer::Copper(0), Some(Layer::Copper(4))));
    let e = s.run("pcb.stackup", json!({"board": 0, "layers": ["Top", "Sig 1", "PWR", "Bottom"]})).unwrap_err().to_string();
    assert!(e.contains("GND has Polygon 1 and R1, and the new layers leave it out"), "{e}");
}

/// A board that an older CopperCraft took the planes of: the copper is on layers it does not have.
#[test]
fn copper_on_a_layer_the_board_lacks_fails_the_checks_until_it_is_mended() {
    let mut s = board();
    for (k, l) in s.project.boards[0].stack.layers.iter_mut().filter(|l| l.kind == StackKind::Plane).enumerate() {
        l.layer = Some(Layer::Copper(k as u8 + 1));
    }
    assert_eq!((dark(&s, "GND"), dark(&s, "PWR")), ([false; 2], [false; 2]));
    let found = |s: &mut Session| {
        let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
        let hits: Vec<Value> = drc["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == "missing_layer").cloned().collect();
        let failing = s.run("design.check", json!({"board": 0})).unwrap()["failing"].to_string();
        assert_eq!(!hits.is_empty(), failing.contains("\"drc\""), "{failing}");
        hits
    };
    let v = found(&mut s);
    assert_eq!(v.len(), 2, "{v:?}");
    assert!(v[0]["severity"] == "error" && v[0]["message"].as_str().unwrap().contains("make GND that plane again with pcb.stackup.layer"), "{}", v[0]);
    // Doing as the first one says, and setting the layers again, both mend it.
    let mut again = s.clone();
    again.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
    for name in ["GND", "PWR"] {
        s.run("pcb.stackup.layer", json!({"board": 0, "layer": name, "kind": "plane"})).unwrap();
    }
    for mut s in [s, again] {
        assert!(found(&mut s).is_empty());
        sound(&s, "mended");
    }
}
