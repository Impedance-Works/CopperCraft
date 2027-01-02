//! A steered pair changing layer: where its vias may go, and which layers it may go to.

use super::*;
use crate::pair_tests::{add, applied, board, breaks, p, steer};
use coppercraft_model::pcb::Kind;
use coppercraft_model::rules::{Rule, RuleKind};

#[test]
fn vias_stay_out_from_under_the_pads_where_the_rule_says_so() {
    let mut b = board();
    let go = |b: &Board| {
        let mut r = steer(b, SteerOptions::default());
        r.move_to(p(3.2, 10.0));
        r.switch_to(Layer::Copper(1)).expect("vias");
        breaks(&applied(b, &r.commit())).into_iter().filter(|m| !m.contains("DiffPairsRouting")).collect::<Vec<_>>()
    };
    assert_eq!(go(&b), Vec::<String>::new());
    // So near the pads the two are closer together than the pair's rule asks; that is not the point here.
    b.rules.push(coppercraft_model::rules::Rule::new(RuleKind::ViasUnderSmd, "ViasUnderSMD", 1));
    assert_eq!(go(&b), Vec::<String>::new());
}

/// Vias go through every layer: the pair's own copper under them counts, and so do its ground vias.
#[test]
fn new_vias_and_tracks_keep_clear_of_the_pair_and_its_ground_vias_on_the_layers_before() {
    let b = board();
    for ground_vias in [false, true] {
        for (x, y) in [(12.0, 10.0), (12.0, 10.3), (14.0, 9.8), (20.0, 14.0), (20.0, 6.0), (17.0, 13.0)] {
            let mut r = steer(&b, SteerOptions { ground_vias, ..Default::default() });
            r.move_to(p(20.0, 10.0));
            r.switch_to(Layer::Copper(1)).expect("vias");
            // Round behind the vias, back over the tracks on the first layer.
            for to in [(22.0, 12.0), (20.0, 13.0), (x, y)] {
                r.move_to(p(to.0, to.1));
                r.fix();
            }
            let _ = r.switch_to(Layer::Copper(0));
            assert_eq!(breaks(&applied(&b, &r.commit())), Vec::<String>::new(), "{ground_vias} {x} {y}");
        }
    }
}

/// A ground via sits as far from the pair as the clearance between GND and the pair asks.
#[test]
fn ground_vias_move_out_for_a_wider_ground_clearance() {
    let mut b = board();
    let mut gap = Rule::new(RuleKind::Clearance, "GND clearance", 0);
    gap.set_scope1("InNet('GND')");
    gap.set_scope2("InNet('D_P') or InNet('D_N')");
    gap.set("GAP", "0.5mm");
    gap.set("GENERICCLEARANCE", "0.5mm");
    b.rules.push(gap);
    let mut r = steer(&b, SteerOptions { ground_vias: true, ..Default::default() });
    r.move_to(p(20.0, 10.0));
    let vias = r.switch_to(Layer::Copper(1)).expect("vias with ground vias beside them");
    let c = r.commit();
    let ground = c.ground.as_ref().expect("ground vias");
    assert_eq!(ground.vias.len(), 2);
    let pair = [vias[0].at, vias[1].at];
    for g in &ground.vias {
        let near = pair.iter().map(|p| g.at.distance(*p)).fold(f64::MAX, f64::min);
        assert!(near >= mm(1.1) as f64 - 1.0, "ground via {:.3} mm from the pair at {:?}", near / 1e6, g.at);
    }
    assert_eq!(breaks(&applied(&b, &c)), Vec::<String>::new());
}

/// Vias dropped at the cursor close to the last corner: the tracks up to that corner count as well.
#[test]
fn vias_near_the_last_corner_keep_clear_of_the_tracks_before_it() {
    let b = board();
    let mut done = 0;
    for cx in [11.0, 12.0, 14.0] {
        for i in 0..100 {
            let (dx, dy) = ((i % 10) as f64 * 0.25 - 1.6, (i / 10) as f64 * 0.25 - 1.1);
            let mut r = steer(&b, SteerOptions::default());
            r.move_to(p(cx, 10.0));
            r.fix();
            r.move_to(p(cx + dx, 10.0 + dy));
            done += usize::from(r.switch_to(Layer::Copper(1)).is_ok());
            assert_eq!(breaks(&applied(&b, &r.commit())), Vec::<String>::new(), "{cx} {dx} {dy}");
        }
    }
    assert!(done > 200, "{done} of 300 found room");
}

/// Rules name the inner layers without the planes between them, as DRC reads them.
#[test]
fn the_default_width_is_the_one_drc_wants_on_that_layer() {
    use coppercraft_model::pcb::{LayerStack, StackKind, StackLayer};
    let mut b = board();
    let row = |(i, plane): (usize, bool)| StackLayer { layer: Some(if plane { Layer::Plane(i as u8) } else { Layer::Copper(i as u8) }), name: format!("L{i}"), kind: if plane { StackKind::Plane } else { StackKind::Signal }, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: Some([1, 39, 2, 32][i]) };
    b.stack = LayerStack { layers: [false, true, false, false].into_iter().enumerate().map(row).collect() };
    let rule = b.rules.iter_mut().find(|r| matches!(r.kind(), RuleKind::DiffPairsRouting)).unwrap();
    for (key, v) in [("MINWIDTH", "0.31mm"), ("PREFWIDTH", "0.32mm"), ("MAXWIDTH", "0.33mm")] {
        rule.set(&format!("MIDLAYER1_{key}"), v);
        rule.set(&format!("MIDLAYER2_{key}"), "0.2mm");
    }
    let mut r = steer(&b, SteerOptions::default());
    r.move_to(p(20.0, 10.0));
    r.switch_to(Layer::Copper(2)).expect("vias");
    assert_eq!(r.size().0, mm(0.32));
    r.move_to(p(30.0, 10.0));
    r.fix();
    assert_eq!(breaks(&applied(&b, &r.commit())), Vec::<String>::new());
}

/// Four copper layers, all to route on.
fn four_copper() -> coppercraft_model::pcb::LayerStack {
    use coppercraft_model::pcb::{LayerStack, StackKind, StackLayer};
    LayerStack { layers: (0..4).map(|i| StackLayer { layer: Some(Layer::Copper(i)), name: format!("L{i}"), kind: StackKind::Signal, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None }).collect() }
}

/// Changing layer again without moving on: the same two vias reach every layer, so no more are
/// dropped, and back on the layer it came from they go.
#[test]
fn a_second_layer_change_in_one_place_keeps_the_vias() {
    let mut b = board();
    b.stack = four_copper();
    let mut r = steer(&b, SteerOptions::default());
    r.move_to(p(18.0, 10.0));
    r.fix();
    let at = p(20.0, 12.0);
    r.move_to(at);
    let first = r.switch_to(Layer::Copper(3)).expect("vias");
    r.move_to(at);
    let second = r.switch_to(Layer::Copper(2)).expect("the same vias");
    assert_eq!((first, r.layer()), (second, Layer::Copper(2)));
    let c = r.move_to(at);
    assert_eq!([c.pos.vias.len(), c.neg.vias.len()], [1, 1]);
    assert!(r.back() && r.layer() == Layer::Copper(3), "one change at a time is taken back");
    r.switch_to(Layer::Copper(2)).expect("the same vias");
    r.move_to(at);
    r.switch_to(Layer::Copper(0)).expect("back");
    let c = r.move_to(at);
    assert_eq!((c.layer, c.pos.vias.len()), (Layer::Copper(0), 0));
    assert_eq!(r.depth(), 1, "the corner before is still there");
}

/// A pair keeps off internal planes as a single track does, in both kinds of stack: the layer steps
/// pass them by, and starting on one or asking for one is refused with what to do.
#[test]
fn a_pair_never_goes_on_an_internal_plane() {
    for imported in [true, false] {
        let mut b = crate::tests::planes(board(), imported);
        let refused = |why: Option<String>, i: u8| {
            let why = why.unwrap_or_default();
            assert!(why.starts_with(&format!("L{} is an internal plane, which cannot be routed on: pick a signal layer", i + 1)), "imported {imported}: {why}");
        };
        let mut r = steer(&b, SteerOptions::default());
        for (x, to) in [(10.0, 3), (18.0, 5), (26.0, 0)] {
            r.move_to(p(x, 10.0));
            assert_eq!(r.next_layer(), Layer::Copper(to), "imported {imported}");
            r.switch_to(r.next_layer()).expect("vias");
        }
        assert_eq!(r.previous_layer(), Layer::Copper(5));
        for i in [1, 2, 4] {
            refused(r.switch_to(Layer::Copper(i)).err(), i);
            refused(InteractivePair::start(&b, &PairStart::At(p(3.0, 10.4)), Some(Layer::Copper(i)), SteerOptions::default()).err(), i);
        }
        assert_eq!((r.layer(), r.proposal().pos.vias.len()), (Layer::Copper(0), 3));
        // Tracks that are on a plane already are no place to go on from.
        let plane = coppercraft_model::copper::layers(&b)[1];
        for (net, y) in [(0, 14.4), (1, 13.6)] {
            add(&mut b, net, Kind::Track { layer: plane, a: p(10.0, y), b: p(14.0, y), width: mm(0.2) });
        }
        refused(InteractivePair::start(&b, &PairStart::At(p(14.0, 14.4)), None, SteerOptions::default()).err(), 1);
    }
}

/// Where every copper layer is a signal layer, the pair goes to each in turn and to any by name.
#[test]
fn a_pair_goes_on_every_layer_of_a_stack_without_planes() {
    let mut b = crate::tests::planes(board(), false);
    b.stack.layers.iter_mut().for_each(|l| l.kind = pcb::StackKind::Signal);
    let mut r = steer(&b, SteerOptions::default());
    for (x, to) in [(10.0, 1), (16.0, 2), (22.0, 3)] {
        r.move_to(p(x, 10.0));
        assert_eq!(r.next_layer(), Layer::Copper(to));
        r.switch_to(r.next_layer()).expect("vias");
    }
    assert_eq!(r.previous_layer(), Layer::Copper(2));
    r.move_to(p(28.0, 10.0));
    r.switch_to(Layer::Copper(1)).expect("an inner layer by name");
    assert_eq!(r.layer(), Layer::Copper(1));
}

/// A layer change at a live corner gives each net its own via; taking it back leaves the corner
/// and no copper of the new layer behind.
#[test]
fn paired_vias_at_a_live_corner_and_undo_keep_both_nets_clean() {
    let b = board();
    let mut r = steer(&b, SteerOptions::default());
    for at in [p(10.0, 14.0), p(12.0, 14.0)] {
        assert!(r.move_to(at).reached);
        assert!(r.fix());
    }
    let corner = r.placed();
    r.move_to(p(18.0, 14.0));
    let vias = r.switch_to(Layer::Copper(1)).expect("vias");
    let shown = r.placed();
    assert_eq!((shown.pos.vias.len(), shown.neg.vias.len()), (1, 1), "one via on each side");
    assert_eq!((shown.pos.vias[0].at, shown.neg.vias[0].at), (vias[0].at, vias[1].at));
    let laid = applied(&b, &shown);
    for (net, at) in [(0, vias[0].at), (1, vias[1].at)] {
        let mine: Vec<_> = laid.items.iter().filter(|i| i.net == Some(NetId(net))).collect();
        assert_eq!(mine.iter().filter(|i| matches!(&i.kind, Kind::Via(_))).count(), 1, "net {net} has one via");
        assert!(laid.items.iter().any(|i| i.net == Some(NetId(net)) && matches!(&i.kind, Kind::Via(v) if v.at == at)), "net {net} via at its own spot");
        assert!(mine.iter().any(|i| matches!(&i.kind, Kind::Track { layer: Layer::Copper(0), .. })), "net {net} keeps its approach");
        assert!(mine.iter().all(|i| !matches!(&i.kind, Kind::Track { layer: Layer::Copper(1), .. })), "net {net} has no new-layer track before the next leg is clicked");
    }
    assert_eq!(breaks(&laid), Vec::<String>::new());
    assert!(r.back(), "the layer change is taken back");
    assert_eq!(r.layer(), Layer::Copper(0));
    let back = r.placed();
    assert!(back.pos.vias.is_empty() && back.neg.vias.is_empty(), "both vias go");
    assert_eq!((back.pos.tracks.clone(), back.neg.tracks.clone()), (corner.pos.tracks.clone(), corner.neg.tracks.clone()), "the corner stays as it was");
    let after = applied(&b, &back);
    for net in [0, 1] {
        let mine: Vec<_> = after.items.iter().filter(|i| i.net == Some(NetId(net))).collect();
        assert!(mine.iter().any(|i| matches!(&i.kind, Kind::Track { layer: Layer::Copper(0), .. })), "net {net} keeps its approach");
        assert!(mine.iter().all(|i| !matches!(&i.kind, Kind::Via(_) | Kind::Track { layer: Layer::Copper(1), .. })), "net {net} leaves nothing on the layer it came back from");
    }
    assert_eq!(breaks(&after), Vec::<String>::new());
    r.move_to(p(18.0, 14.0));
    let vias = r.switch_to(Layer::Copper(1)).expect("vias again");
    assert!(r.move_to(p(20.0, 14.0)).reached);
    assert!(r.fix(), "a second-layer leg is a click of its own");
    let done = r.placed();
    let committed = applied(&b, &done);
    for (net, at) in [(0, vias[0].at), (1, vias[1].at)] {
        let mine: Vec<_> = committed.items.iter().filter(|i| i.net == Some(NetId(net))).collect();
        assert_eq!(mine.iter().filter(|i| matches!(&i.kind, Kind::Via(_))).count(), 1, "net {net} has one via");
        assert!(committed.items.iter().any(|i| i.net == Some(NetId(net)) && matches!(&i.kind, Kind::Via(v) if v.at == at)), "net {net} via at its own spot");
        for layer in [Layer::Copper(0), Layer::Copper(1)] {
            assert!(mine.iter().any(|i| matches!(&i.kind, Kind::Track { layer: l, .. } if *l == layer)), "net {net} reaches {layer:?}");
        }
    }
    assert_eq!(breaks(&committed), Vec::<String>::new());
}

/// The hole of a via counts against every other hole, as DRC measures it: what is in the way is named.
#[test]
fn vias_keep_their_holes_clear_of_other_holes() {
    let mut b = board();
    b.rules.retain(|r| !matches!(r.kind(), RuleKind::HoleToHoleClearance));
    let mut wide = Rule::new(RuleKind::HoleToHoleClearance, "HoleToHoleClearance", 1);
    wide.set("GAP", "1.5mm");
    b.rules.push(wide);
    add(&mut b, 2, Kind::Via(pcb::Via { at: p(20.0, 11.6), diameter: mm(0.5), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }));
    let mut r = steer(&b, SteerOptions { via_spacing: Some(mm(1.9)), ..Default::default() });
    let mut dropped = 0;
    for y in [6.0, 8.0, 10.0] {
        r.move_to(p(20.0, y));
        match r.switch_to(Layer::Copper(1)) {
            Ok(_) => dropped += 1,
            Err(why) => assert!(why.contains("the hole of") && why.contains("HoleToHoleClearance"), "{why}"),
        }
        assert_eq!(breaks(&applied(&b, &r.placed())).into_iter().filter(|m| m.contains("HoleToHole")).collect::<Vec<_>>(), Vec::<String>::new());
        while r.back() {}
    }
    assert!(dropped > 0);
}
