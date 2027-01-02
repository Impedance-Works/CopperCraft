//! The pair tool from the first click to the undo step, on a small board with a 90 ohm profile.

use super::super::{DocKind, panels::len_number, tools::Click};
use super::*;
use serde_json::Value;
use coppercraft_model::geom::{BoardPlacement, pt};
use coppercraft_model::pcb::{Component, Footprint, Item, Kind, Net, NetId, Pad, PadShape};

fn p(x: f64, y: f64) -> Point {
    pt((x * 1e6) as i64, (y * 1e6) as i64)
}

/// The new project's board with a pair D from J1 (left) to U1 (right), four copper layers of which
/// the second is a plane, and widths from a 90 ohm profile.
fn shell() -> Shell {
    shell_on(serde_json::json!(["Top Layer", {"name": "GND", "kind": "plane"}, "Inner", "Bottom Layer"]))
}

/// As [`shell`], on the stack `layers`.
fn shell_on(layers: Value) -> Shell {
    let mut s = Shell::new(&egui::Context::default(), None);
    s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).unwrap();
    let r = |s: &mut Shell, id: &str, v: Value| s.session.run(id, v).unwrap_or_else(|e| panic!("{id}: {e}"));
    r(&mut s, "pcb.outline.polygon", json!({"board": 0, "points": [[0, 0], ["50mm", 0], ["50mm", "40mm"], [0, "40mm"]]}));
    let copper = layers.as_array().map_or(0, Vec::len);
    r(&mut s, "pcb.stackup", json!({"board": 0, "layers": layers}));
    s.session.project.boards[0].nets = ["D+", "D-", "GND"].iter().map(|n| Net { name: (*n).into() }).collect();
    for (des, at) in [("J1", p(5.0, 20.0)), ("U1", p(40.0, 20.0))] {
        let id = s.session.project.new_id();
        let items = [("1", -0.25, 0), ("2", 0.25, 1)].into_iter().map(|(name, y, net)| {
            let net = Some(NetId(net));
            let pad = Pad { name: name.into(), at: p(0.0, y), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: p(1.0, 0.3), bottom: None, mid: None, expansion: Default::default(), hole: None, net };
            Item { id: s.session.project.new_id(), origin: None, net, kind: Kind::Pad(pad) }
        });
        let footprint = Footprint { name: des.into(), description: String::new(), items: items.collect(), bodies: vec![] };
        s.session.project.boards[0].components.push(Component { part: Default::default(), id, origin: None, designator: des.into(), placement: BoardPlacement { at, rotation: 0.0, mirror: false }, footprint, params: vec![], unique_id: String::new(), locked: false }.into());
    }
    r(&mut s, "rules.set", json!({"name": "Clearance", "values": {"GAP": "0.12mm", "GENERICCLEARANCE": "0.12mm"}}));
    r(&mut s, "pcb.impedance.profile", json!({"board": 0, "name": "90R", "target": 90, "differential": true}));
    r(&mut s, "rules.set", json!({"name": "DiffPairsRouting", "values": {"IMPEDANCEPROFILE": "90R"}}));
    let tabs = crate::view::board_layers(&s.session.project.boards[0], &[]);
    super::super::sync_layers(&mut s.layers, &mut s.active_layer, tabs, copper);
    s.pair_tool("pcb.route.diff_pair");
    assert!(s.tool == Tool::Pair);
    s
}

/// As [`shell`], with U1's pads on `layer`.
fn shell_with_u1_on(layer: Layer) -> Shell {
    let mut s = shell();
    let u1 = s.session.project.boards[0].components.iter_mut().find(|c| c.designator == "U1").unwrap();
    for i in &mut u1.footprint.items {
        if let Kind::Pad(p) = &mut i.kind {
            p.layer = layer;
        }
    }
    s
}

fn click(s: &mut Shell, x: f64, y: f64) {
    s.pair_move(p(x, y));
    assert!(s.pair_click(p(x, y), p(x, y), Click::Left, 100_000));
    rested(s);
}

/// Run frames until the pointer has rested long enough for the riding vias' tracks.
fn routed(s: &mut Shell) {
    while s.live_pair.as_ref().is_some_and(|l| l.routing_vias()) {
        s.pair_rest();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// Run frames until a click that waited for its tracks is done.
fn rested(s: &mut Shell) {
    while s.live_pair.as_ref().is_some_and(|l| l.rest.waiting()) {
        s.pair_rest();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// Started on J1's upper pad.
fn started() -> Shell {
    let mut s = shell();
    click(&mut s, 5.0, 20.25);
    assert!(s.live_pair.is_some(), "{:?}", said(&s));
    s
}

/// The last message.
fn said(s: &Shell) -> String {
    s.messages.items.last().map(|m| m.text.clone()).unwrap_or_default()
}

fn live(s: &Shell) -> &LivePair {
    s.live_pair.as_ref().expect("a pair under way")
}

/// The board's tracks and vias, sorted, as text.
fn copper(s: &Shell) -> Vec<String> {
    let mut v: Vec<String> = s.session.project.boards[0].items.iter().filter_map(|i| match &i.kind {
        Kind::Track { layer, a, b, width } => Some(line(*layer, *a, *b, *width)),
        Kind::Via(v) => Some(format!("via {:?}", v.at)),
        _ => None,
    }).collect();
    v.sort();
    v
}

fn line(layer: Layer, a: Point, b: Point, width: Coord) -> String {
    let (a, b) = if (a.x, a.y) < (b.x, b.y) { (a, b) } else { (b, a) };
    format!("{layer:?} {a:?} {b:?} {width}")
}

fn shown(p: &PairProposal) -> Vec<String> {
    let sides = [&p.pos, &p.neg];
    let mut v: Vec<String> = sides.iter().flat_map(|s| s.tracks.iter().map(|t| line(t.layer, t.a, t.b, t.width)).chain(s.vias.iter().map(|v| format!("via {:?}", v.at)))).collect();
    v.sort();
    v
}

#[test]
fn a_pair_is_steered_to_the_pads_and_lands_as_one_undo_step() {
    let mut s = started();
    click(&mut s, 15.0, 26.0);
    click(&mut s, 28.0, 26.0);
    assert!(live(&s).prop.reached);
    s.pair_move(p(40.0, 20.0));
    assert!(live(&s).pair().landing(), "the head joins the pads under the cursor");
    let want = shown(&live(&s).prop);
    click(&mut s, 40.0, 20.0);
    assert!(s.live_pair.is_none() && s.tool == Tool::Pair, "it waits for the next pair: {:?}", said(&s));
    assert_eq!(copper(&s), want, "the board gets the copper that was shown");
    assert!(coppercraft_drc::check(&s.session.project.boards[0]).iter().all(|v| matches!(v.kind, coppercraft_drc::Kind::Unrouted)), "{:?}", coppercraft_drc::check(&s.session.project.boards[0]));
    s.dispatch("edit.undo");
    assert!(copper(&s).is_empty(), "one undo takes the whole pair back");
}

#[test]
fn backspace_and_undo_take_back_one_corner_at_a_time() {
    let mut s = started();
    for (x, y) in [(12.0, 24.0), (20.0, 24.0), (28.0, 18.0)] {
        click(&mut s, x, y);
    }
    let three = shown(&live(&s).placed);
    assert!(s.pair_key("place.backspace"));
    let two = shown(&live(&s).placed);
    assert_ne!(two, three);
    click(&mut s, 28.0, 18.0);
    assert_eq!(shown(&live(&s).placed), three, "clicked again it is the same");
    s.dispatch("edit.undo");
    assert_eq!(shown(&live(&s).placed), two, "Undo while routing is one corner too");
    for _ in 0..2 {
        s.pair_key("place.backspace");
    }
    assert!(live(&s).placed.is_empty());
    s.pair_key("place.backspace");
    assert!(s.live_pair.is_none() && s.tool == Tool::Pair, "then the start itself");
}

#[test]
fn a_layer_change_drops_two_vias_and_takes_the_new_layers_sizes() {
    let mut s = started();
    let top = live(&s).pair().size();
    click(&mut s, 14.0, 24.0);
    s.pair_move(p(20.0, 24.0));
    assert!(s.pair_key("view.switch_layer.next_layer"));
    assert_eq!(live(&s).pair().layer(), Layer::Copper(0), "nothing moves before the tracks are routed");
    routed(&mut s);
    assert_eq!(live(&s).pair().layer(), Layer::Copper(2), "the plane is passed over: {:?}", said(&s));
    assert_eq!(s.layers[s.active_layer].id, Layer::Copper(2), "and the layer tab follows");
    let inner = live(&s).pair().size();
    assert_ne!(top, inner, "the stack solves another width there");
    s.pair_move(p(30.0, 16.0));
    routed(&mut s);
    let n = &live(&s).prop.numbers;
    assert!((n.impedance.unwrap() - 90.0).abs() < 1.8 && n.target == Some(90.0), "{n:?}");
    let lines = s.pair_lines();
    assert_eq!(lines[0].0, "Impedance");
    assert!(lines[0].1.ends_with("of 90 ohm"), "{lines:?}");
    click(&mut s, 30.0, 16.0);
    let want = shown(&live(&s).placed);
    assert_eq!(want.iter().filter(|l| l.starts_with("via")).count(), 2);
    s.pair_finish();
    assert_eq!(copper(&s), want);
}

/// Paired vias at a live corner put one via on each net; Undo while routing takes the layer
/// change back without leaving a stub, and going again finishes both nets cleanly.
#[test]
fn paired_vias_at_a_live_corner_and_undo_keep_both_nets_and_no_stub() {
    let mut s = shell_with_u1_on(Layer::Copper(2));
    click(&mut s, 5.0, 20.25);
    click(&mut s, 15.0, 26.0);
    let corner = shown(&live(&s).placed);
    s.pair_move(p(20.0, 26.0));
    assert!(s.pair_key("view.switch_layer.next_layer"));
    // The vias ride with the pointer: nothing is placed until a click.
    assert!(live(&s).pair().riding().is_some() && live(&s).placed.pos.vias.is_empty(), "{:?}", said(&s));
    click(&mut s, 20.0, 26.0);
    assert_eq!(live(&s).pair().layer(), Layer::Copper(2), "{:?}", said(&s));
    assert_eq!((live(&s).placed.pos.vias.len(), live(&s).placed.neg.vias.len()), (1, 1), "one via on each net: {:?}", said(&s));
    // Undo while the pair is still live takes back the layer change, vias and all, and keeps the corner.
    s.dispatch("edit.undo");
    assert_eq!(live(&s).pair().layer(), Layer::Copper(0));
    assert!(live(&s).placed.pos.vias.is_empty() && live(&s).placed.neg.vias.is_empty());
    assert_eq!(shown(&live(&s).placed), corner, "the corner is still there and nothing else");
    assert!(copper(&s).is_empty(), "nothing reached the board yet");
    // Again, and on to U1 on the inner layer.
    s.pair_move(p(20.0, 26.0));
    assert!(s.pair_key("view.switch_layer.next_layer"));
    click(&mut s, 20.0, 26.0);
    assert_eq!(live(&s).pair().layer(), Layer::Copper(2), "{:?}", said(&s));
    assert_eq!((live(&s).placed.pos.vias.len(), live(&s).placed.neg.vias.len()), (1, 1));
    click(&mut s, 28.0, 26.0);
    s.pair_move(p(40.0, 20.0));
    assert!(live(&s).pair().landing(), "the pair lands on U1 on the inner layer: {:?}", said(&s));
    let want = shown(&live(&s).prop);
    click(&mut s, 40.0, 20.0);
    assert!(s.live_pair.is_none() && s.tool == Tool::Pair, "{:?}", said(&s));
    assert_eq!(copper(&s), want, "the board gets the copper that was shown");
    let b = &s.session.project.boards[0];
    for name in ["D+", "D-"] {
        let net = b.net(name).unwrap();
        let mine: Vec<_> = b.items.iter().filter(|i| i.net == Some(net)).collect();
        assert_eq!(mine.iter().filter(|i| matches!(&i.kind, Kind::Via(_))).count(), 1, "{name} has one paired via");
        assert!(mine.iter().any(|i| matches!(&i.kind, Kind::Track { layer: Layer::Copper(0), .. })), "{name} starts on Top");
        assert!(mine.iter().any(|i| matches!(&i.kind, Kind::Track { layer: Layer::Copper(2), .. })), "{name} finishes on the inner layer");
    }
    let left = coppercraft_drc::check(b);
    assert!(left.is_empty(), "both nets connected and no orphan stub: {left:?}");
}

#[test]
fn a_typed_width_shows_what_impedance_it_gives_and_the_rule_comes_back() {
    let mut s = started();
    click(&mut s, 14.0, 24.0);
    let ok = s.pair_lines()[0].2;
    let rule = live(&s).pair().size();
    assert!(s.pair_set("width:0.4mm"));
    s.pair_move(p(20.0, 24.0));
    let lines = s.pair_lines();
    assert_ne!(lines[0].2, ok, "off target is amber: {lines:?}");
    assert!(lines[1].1.starts_with(&len_number(400_000, s.units_mm)), "{lines:?}");
    assert!(!s.pair_set("width:wide"), "a wrong size is refused");
    assert!(said(&s).contains("wide"), "{:?}", said(&s));
    s.pair_size(Size::Pair(rule.0, rule.1));
    assert_eq!(live(&s).pair().size(), rule);
    assert!(live(&s).pair().options().width.is_none(), "and it follows the layers again");
}

#[test]
fn another_tool_keeps_the_copper_and_the_pair_carries_on_from_its_end() {
    // Starting the pair tool again keeps it too.
    for next in ["pcb.route.interactive", "pcb.route.diff_pair"] {
        let mut s = started();
        click(&mut s, 15.0, 25.0);
        let end = live(&s).pair().anchor();
        let want = shown(&live(&s).placed);
        s.dispatch(next);
        s.pair_sync();
        assert!(s.live_pair.is_none());
        assert_eq!(copper(&s), want);
        s.dispatch("pcb.route.diff_pair");
        let (x, y) = (end.x as f64 / 1e6, end.y as f64 / 1e6);
        click(&mut s, x, y);
        assert!(s.live_pair.is_some(), "{:?}", said(&s));
        click(&mut s, 40.0, 20.0);
        assert!(s.live_pair.is_none(), "it finished on U1: {:?}", said(&s));
        let left = coppercraft_drc::check(&s.session.project.boards[0]);
        assert!(left.is_empty(), "{left:?}");
    }
}

#[test]
fn space_and_the_conflict_mode_change_the_pair_under_way() {
    let mut s = started();
    s.pair_move(p(20.0, 28.0));
    let before = shown(&live(&s).prop);
    s.pair_flip();
    assert_ne!(shown(&live(&s).prop), before, "Space moves the bend to the other end");
    s.pair_flip();
    assert_eq!(shown(&live(&s).prop), before);
    for want in [1, 2, 3, 4, 0] {
        s.dispatch("pcb.route.cycle_conflict_mode");
        assert_eq!(s.opts.route_mode, want);
        assert_eq!(live(&s).pair().options().mode, MODES[want as usize].0);
    }
    let keys: Vec<String> = s.pair_keys().into_iter().map(|(k, _)| k).collect();
    assert_eq!(keys, ["Click", "Space", "Shift+R", "+ -", "Shift+W", "Backspace", "Esc"]);
}

#[test]
fn a_click_on_nothing_says_where_to_start() {
    let mut s = shell();
    click(&mut s, 25.0, 5.0);
    assert!(s.live_pair.is_none() && s.tool == Tool::Pair);
    assert!(said(&s).contains("pad"), "{:?}", said(&s));
}

/// A row of ground vias right of J1 with room between them for one track, not for the pair.
fn fenced() -> Shell {
    let mut s = shell();
    for i in -12..=12 {
        s.session.run("pcb.place.via", json!({"board": 0, "at": ["6.2mm", format!("{}mm", 20.0 + 0.9 * f64::from(i))], "diameter": "0.3mm", "hole": "0.15mm", "net": "GND"})).unwrap();
    }
    click(&mut s, 5.0, 20.25);
    assert!(s.live_pair.is_some(), "{:?}", said(&s));
    s
}

/// What the board has besides the fence.
fn laid(s: &Shell) -> Vec<String> {
    let fence = |l: &String| l.starts_with("via") && l.contains("x: 6200000");
    copper(s).into_iter().filter(|l| !fence(l)).collect()
}

#[test]
fn a_layer_change_the_pair_could_not_reach_side_by_side_is_kept_as_it_was_shown() {
    let mut s = fenced();
    s.pair_move(p(7.5, 20.0));
    assert!(!live(&s).prop.reached, "the pair does not fit through the fence");
    assert!(s.pair_key("view.switch_layer.next_layer"));
    routed(&mut s);
    assert_eq!(live(&s).pair().layer(), Layer::Copper(2), "each track goes through on its own: {:?}", said(&s));
    click(&mut s, 20.0, 24.0);
    let want = shown(&live(&s).placed);
    s.pair_finish();
    assert_eq!(laid(&s), want, "the board gets the copper that was shown: {:?}", said(&s));
}

#[test]
fn a_click_that_keeps_nothing_says_so() {
    let mut s = fenced();
    // Up to the fence, then on into it.
    for _ in 0..3 {
        click(&mut s, 7.5, 20.0);
    }
    assert!(!live(&s).prop.reached, "the pair does not fit through the fence");
    assert!(s.opts.pair.refused.as_deref().is_some_and(|w| w.starts_with("no way on from here: ")), "{:?}", s.opts.pair.refused);
}

#[test]
fn a_pair_the_board_does_not_take_stays_on_screen_with_the_reason() {
    let mut s = started();
    click(&mut s, 20.0, 24.0);
    let shown = live(&s).pair().placed();
    // The board changed under it: the pads it started on are off their nets.
    for i in &mut s.session.project.boards[0].components[0].footprint.items {
        i.net = None;
        if let Kind::Pad(p) = &mut i.kind {
            p.net = None;
        }
    }
    s.pair_finish();
    assert!(s.live_pair.is_some(), "a refused pair is not thrown away");
    assert!(s.opts.pair.refused.as_deref().is_some_and(|w| w.starts_with("not kept: ")), "{:?}", s.opts.pair.refused);
    assert!(copper(&s).is_empty(), "and nothing of it is on the board");
    // It can be routed on.
    s.tool = Tool::Select;
    s.pair_sync();
    assert!(s.tool == Tool::Pair && live(&s).pair().placed() == shown);
}

/// The tabs, the view panel and the number keys only make a layer the current one.
#[test]
fn a_layer_tab_takes_the_pair_along_and_says_why_when_it_cannot() {
    let mut s = started();
    s.pair_move(p(20.0, 20.0));
    let tab = |s: &mut Shell, l: Layer| {
        s.active_layer = s.layers.iter().position(|x| x.id == l).unwrap();
        s.pair_sync();
        s.layers[s.active_layer].id
    };
    assert_eq!(tab(&mut s, Layer::Copper(2)), Layer::Copper(2));
    // With the mouse alone: a tab, then a click where the vias go.
    click(&mut s, 20.0, 20.0);
    assert_eq!((live(&s).pair().layer(), live(&s).placed.pos.vias.len()), (Layer::Copper(2), 1), "{:?}", said(&s));
    let plane = s.layers.iter().map(|l| l.id).find(|l| !matches!(l, Layer::Copper(_))).unwrap();
    assert_eq!(tab(&mut s, plane), Layer::Copper(2), "back to the layer the pair is on");
    assert!(s.opts.pair.refused.as_deref().is_some_and(|w| w.starts_with("no layer change: ")), "{:?}", s.opts.pair.refused);
    // The reason goes with the next thing that works.
    click(&mut s, 25.0, 20.0);
    assert_eq!(s.opts.pair.refused, None);
}

/// With a plane as the current layer a pair starts on the nearest signal layer, and the plane's tab
/// or a choice of it changes nothing and says why, for both ways a stack lists its planes.
#[test]
fn a_pair_keeps_off_internal_planes() {
    for imported in [false, true] {
        let mut s = shell();
        let b = &mut s.session.project.boards[0];
        if imported {
            b.stack.layers.iter_mut().filter(|l| l.layer == Some(Layer::Copper(1))).for_each(|l| l.layer = Some(Layer::Plane(0)));
        }
        // The pads at J1 go right through the board.
        let drill = coppercraft_model::pcb::Hole { diameter: 100_000, slot: None, plated: true };
        for i in &mut b.components[0].footprint.items {
            if let Kind::Pad(p) = &mut i.kind {
                (p.layer, p.hole) = (Layer::MultiLayer, Some(drill.clone()));
            }
        }
        let tabs = crate::view::board_layers(&s.session.project.boards[0], &[]);
        super::super::sync_layers(&mut s.layers, &mut s.active_layer, tabs, 4);
        let plane = if imported { Layer::Plane(0) } else { Layer::Copper(1) };
        let tab = |s: &Shell| s.layers.iter().position(|l| l.id == plane).unwrap();
        s.active_layer = tab(&s);
        click(&mut s, 5.0, 20.25);
        assert_eq!(live(&s).pair().layer(), Layer::Copper(0), "imported {imported}: {:?}", said(&s));
        assert!(said(&s).contains("is an internal plane, which cannot be routed on: routing on Top Layer"), "imported {imported}: {:?}", said(&s));
        s.pair_move(p(20.0, 24.0));
        s.active_layer = tab(&s);
        s.pair_sync();
        assert_eq!((live(&s).pair().layer(), s.layers[s.active_layer].id), (Layer::Copper(0), Layer::Copper(0)), "imported {imported}");
        let why = s.opts.pair.refused.clone().unwrap_or_default();
        assert!(why.starts_with("no layer change: GND is an internal plane, which cannot be routed on: pick a signal layer"), "imported {imported}: {why}");
    }
}

/// Another net's track laid where the pair was steered: finishing never puts the pair on it.
#[test]
fn a_track_laid_under_the_pair_is_not_shorted_when_it_is_finished() {
    let mut s = started();
    click(&mut s, 25.0, 20.0);
    s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["15mm", "15mm"], ["15mm", "25mm"]], "width": "0.2mm", "net": "GND"})).unwrap();
    s.pair_finish();
    // The pair and the track are both left open at an end; nothing else may be wrong.
    let mut left = coppercraft_drc::check(&s.session.project.boards[0]);
    left.retain(|v| !matches!(v.kind, coppercraft_drc::Kind::Unrouted | coppercraft_drc::Kind::NetAntenna));
    assert!(left.is_empty(), "{left:?}");
}

/// The routing keys through both keymaps, on two layers and on six with two planes, the layers
/// named as an import brings them.
#[test]
fn the_routing_keys_work_on_a_pair_in_both_keymaps() {
    use crate::shell::keys::Keys;
    use crate::shell::presets::{Preset, builtin};
    let plane = |name: &str| json!({"name": name, "kind": "plane"});
    let stacks = [(json!(["TOP", "BTM"]), vec![0u8, 1]), (json!(["L1_Sig", plane("L2_GND"), "L3", "L4", plane("L5_PWR"), "L6_Sig"]), vec![0, 2, 3, 5])];
    for (layers, signal) in stacks {
        for preset in [Preset::Altium, Preset::KiCad] {
            let mut s = shell_on(layers.clone());
            s.keys = Keys::new(builtin(preset));
            let older = copper(&s);
            click(&mut s, 5.0, 20.25);
            // Two layers have no plane near, so the profile's width would not fit between the pads.
            assert!(s.pair_set("width:150000") && s.pair_set("gap:150000"), "{}", said(&s));
            let mut x = 12.0;
            let mut step = |s: &mut Shell, key: &str, n: u8| {
                x += 3.0;
                s.pair_move(p(x, 20.0));
                press(s, key);
                assert_eq!(live(s).pair().target_layer(), Layer::Copper(n), "{key} {preset:?} {layers}: {}", said(s));
                click(s, x, 20.0);
                assert!(live(s).pair().riding().is_none(), "{key}: placed {}", said(s));
                assert_eq!(s.layers[s.active_layer].id, Layer::Copper(n), "{key}");
            };
            for &n in signal.iter().skip(1) {
                step(&mut s, "+", n);
            }
            step(&mut s, "+", signal[0]);
            step(&mut s, "-", *signal.last().unwrap());
            if preset == Preset::KiCad {
                step(&mut s, "PageUp", signal[0]);
                step(&mut s, "PageDown", *signal.last().unwrap());
            }
            let depth = live(&s).pair().depth();
            press(&mut s, "Ctrl+Y");
            assert_eq!(live(&s).pair().depth(), depth);
            press(&mut s, "Ctrl+Z");
            assert_eq!(live(&s).pair().depth(), depth - 1);
            press(&mut s, "Backspace");
            assert_eq!(live(&s).pair().depth(), depth - 2);
            for _ in 0..depth - 1 {
                press(&mut s, "Ctrl+Z");
            }
            assert!(s.live_pair.is_none() && s.tool == Tool::Pair, "{preset:?}");
            assert_eq!(copper(&s), older);
        }
    }
}

/// The stroke as typed, through the keymap.
fn press(s: &mut Shell, stroke: &str) {
    let command = s.press_text(stroke).unwrap_or_else(|| panic!("{stroke} is bound"));
    s.dispatch(&command);
}

#[test]
fn redo_under_a_track_or_a_pair_brings_nothing_older_back() {
    for pair in [false, true] {
        let mut s = shell();
        let older = copper(&s);
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["45mm", "35mm"], ["48mm", "35mm"]], "width": "0.25mm"})).unwrap();
        s.dispatch("edit.undo");
        if pair {
            click(&mut s, 5.0, 20.25);
        } else {
            s.dispatch("pcb.route.interactive");
            s.live_click(p(20.0, 30.0), None);
        }
        press(&mut s, "Ctrl+Y");
        s.dispatch("edit.redo");
        assert_eq!(copper(&s), older, "pair {pair}");
        assert!(if pair { s.live_pair.is_some() } else { s.live.is_some() }, "pair {pair}");
    }
}

#[test]
fn a_click_between_or_beside_the_pads_starts_and_finishes_the_pair() {
    for (x, y) in [(5.0, 20.0), (4.42, 20.25)] {
        let mut s = shell();
        click(&mut s, x, y);
        assert!(s.live_pair.is_some(), "a start at {x},{y}: {:?}", said(&s));
    }
    let mut s = shell();
    click(&mut s, 5.0, 20.0);
    click(&mut s, 20.0, 20.0);
    click(&mut s, 40.0, 20.0);
    assert!(s.live_pair.is_none() && s.tool == Tool::Pair, "landed and waiting for the next: {:?}", said(&s));
    let mut s = shell();
    s.layers[0].visible = false;
    click(&mut s, 5.0, 20.0);
    assert!(s.live_pair.is_none(), "not on a hidden layer");
}

#[test]
fn backspace_takes_riding_vias_off_and_leaves_the_corners() {
    let mut s = started();
    click(&mut s, 14.0, 24.0);
    s.pair_move(p(20.0, 24.0));
    let before = (live(&s).pair().layer(), live(&s).pair().anchor(), shown(&live(&s).placed));
    assert!(s.pair_key("view.switch_layer.next_layer"));
    assert!(live(&s).pair().riding().is_some(), "{}", said(&s));
    assert!(s.pair_key("place.backspace"));
    assert!(live(&s).pair().riding().is_none());
    assert_eq!((live(&s).pair().layer(), live(&s).pair().anchor(), shown(&live(&s).placed)), before);
}

/// A click made before the tracks to the vias are routed lays what the rest would have shown.
#[test]
fn a_click_before_the_vias_are_routed_places_them_when_they_are() {
    let mut s = started();
    click(&mut s, 14.0, 24.0);
    s.pair_move(p(20.0, 24.0));
    assert!(s.pair_key("view.switch_layer.next_layer"));
    assert!(live(&s).routing_vias() && live(&s).prop.pos.vias.is_empty() && live(&s).prop.pos.tracks.len() == live(&s).placed.pos.tracks.len(), "no head to vias that are not routed");
    routed(&mut s);
    let shown_at_rest = shown(&live(&s).prop);
    assert!(s.pair_key("place.backspace") && s.pair_key("view.switch_layer.next_layer"));
    assert!(s.pair_click(p(20.0, 24.0), p(20.0, 24.0), Click::Left, 100_000));
    assert!(live(&s).placed.pos.vias.is_empty(), "waiting");
    // Neither the pointer nor the second click of a double click changes what was clicked.
    s.pair_move(p(30.0, 30.0));
    assert!(s.pair_click(p(30.0, 30.0), p(30.0, 30.0), Click::Double, 100_000));
    rested(&mut s);
    assert_eq!(live(&s).placed.pos.vias.len(), 1, "{:?}", said(&s));
    assert_eq!(shown(&live(&s).placed), shown_at_rest);
}

/// Where the vias are refused a free place nearby is shown, stays while the pointer is near it, and a
/// click on it places the vias there.
#[test]
fn a_refused_place_offers_the_nearest_free_one_and_a_click_on_it_takes_it() {
    let mut s = started();
    click(&mut s, 14.0, 24.0);
    // On the pads the pair came from, with the turn held: four presses of Space keep it as it was.
    s.pair_move(p(5.0, 20.25));
    assert!(s.pair_key("view.switch_layer.next_layer"));
    (0..4).for_each(|_| s.dispatch("edit.rotate"));
    let faint = |s: &Shell| live(s).faint_vias();
    for _ in 0..10_000 {
        s.pair_rest();
        if faint(&s).is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let spots = faint(&s).expect("a free place near the pads");
    assert!(live(&s).pair().riding().is_some_and(|r| r.2.is_some()));
    s.pair_move(p(5.05, 20.25));
    assert_eq!(faint(&s), Some(spots), "it does not hop");
    let on = coppercraft_model::geom::Point { x: (spots[0].x + spots[1].x) / 2, y: (spots[0].y + spots[1].y) / 2 };
    s.pair_move(on);
    assert!(s.pair_click(on, on, Click::Left, 100_000));
    rested(&mut s);
    assert_eq!(live(&s).placed.pos.vias.len() + live(&s).placed.neg.vias.len(), 2, "{:?}", said(&s));
    assert_eq!(live(&s).placed.pos.vias[0].at.distance(spots[0]).min(live(&s).placed.pos.vias[0].at.distance(spots[1])), 0.0);
}

/// With the mouse alone: the pointer crosses the board on its way down to a layer tab. No via drops
/// there; the vias ride back with the pointer and a click places them where it is made.
#[test]
fn going_down_to_a_layer_tab_drops_no_via_on_the_way() {
    let mut s = started();
    click(&mut s, 14.0, 24.0);
    // The last board point before the tab bar: the bottom edge.
    s.pair_move(p(20.0, 0.5));
    s.active_layer = s.layers.iter().position(|l| l.id == Layer::Copper(2)).unwrap();
    s.pair_sync();
    assert!(live(&s).pair().riding().is_some(), "{:?}", said(&s));
    assert!(live(&s).placed.pos.vias.is_empty() && live(&s).placed.neg.vias.is_empty(), "the tab places nothing");
    s.pair_move(p(22.0, 24.0));
    click(&mut s, 22.0, 24.0);
    let placed = &live(&s).placed;
    let (a, b) = (placed.pos.vias[0].at, placed.neg.vias[0].at);
    let mid = Point { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
    assert!(mid.distance(p(22.0, 24.0)) < 500_000.0, "the vias are where the click was: {mid:?}, {:?}", said(&s));
}

#[test]
fn the_bracket_keys_stand_the_riding_vias_wider_and_closer() {
    let mut s = started();
    click(&mut s, 14.0, 24.0);
    s.pair_move(p(22.0, 24.0));
    assert!(s.pair_key("view.switch_layer.next_layer"));
    let spacing = |s: &Shell| live(s).pair().ride_spacing().unwrap();
    let (closest, by_hand) = spacing(&s);
    assert!(!by_hand);
    press(&mut s, "CloseBracket");
    press(&mut s, "CloseBracket");
    let (wider, by_hand) = spacing(&s);
    assert!(by_hand && wider > closest, "{closest} then {wider}");
    assert!(s.pair_lines().iter().any(|l| l.0 == "Via spacing" && l.1.ends_with("by hand")));
    // Down to the closest by hand, and once more for automatic.
    for _ in 0..3 {
        press(&mut s, "OpenBracket");
    }
    assert_eq!(spacing(&s), (closest, false), "back to automatic past the closest");
    press(&mut s, "CloseBracket");
    let chosen = spacing(&s).0;
    click(&mut s, 22.0, 24.0);
    let placed = &live(&s).placed;
    assert!((placed.pos.vias[0].at.distance(placed.neg.vias[0].at) - chosen as f64).abs() < 100.0, "{:?}", said(&s));
}
