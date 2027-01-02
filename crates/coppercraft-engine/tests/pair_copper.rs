//! Ways a steered pair (pcb.route.diff_pair) could leave wrong copper behind, each of them once
//! found on a board: DRC has to find nothing after them, or the command has to refuse.

use super::diff_pair::{corner_session, session};
use coppercraft_engine::Session;
use coppercraft_model::geom::mm;
use coppercraft_model::pcb::{Kind, Layer};
use serde_json::{Value, json};

pub(crate) fn via_at(s: &mut Session, at: [f64; 2], net: &str) {
    s.run("pcb.place.via", json!({"board": 0, "at": [mm(at[0]), mm(at[1])], "diameter": "0.6mm", "hole": "0.3mm", "net": net})).unwrap();
}

pub(crate) fn track(s: &mut Session, layer: u8, pts: &[[f64; 2]], net: &str) {
    let pts: Vec<Value> = pts.iter().map(|q| json!([mm(q[0]), mm(q[1])])).collect();
    s.run("pcb.place.line", json!({"board": 0, "layer": layer, "points": pts, "width": "0.2mm", "net": net})).unwrap();
}

/// Kinds of DRC finding that wrong copper gives, with their count.
pub(crate) fn wrong(s: &Session) -> std::collections::BTreeMap<String, Vec<String>> {
    use coppercraft_drc::Kind as K;
    let mut out = std::collections::BTreeMap::<String, Vec<String>>::new();
    for v in coppercraft_drc::check(&s.project.boards[0]) {
        if matches!(v.kind, K::Clearance | K::Short | K::EdgeClearance | K::HoleToHole | K::KeepOut | K::Width | K::Hole | K::AnnularRing | K::ViaSize | K::RoutingLayer) {
            out.entry(format!("{:?}", v.kind)).or_default().push(v.message);
        }
    }
    out
}

fn steer(s: &mut Session, mut v: Value, stops: Value) -> Result<Value, String> {
    v["to_points"] = stops;
    if v.get("from").is_none() {
        v["from"] = json!("J1");
    }
    s.run("pcb.route.diff_pair", v).map_err(|e| e.to_string())
}

/// `v` steered over `s`: fails when it went through and left wrong copper.
fn clean(name: &str, mut s: Session, v: Value, stops: Value) -> Option<String> {
    assert!(wrong(&s).is_empty(), "{name}: clean before");
    let r = steer(&mut s, v, stops).ok()?;
    let w = wrong(&s);
    (!w.is_empty()).then(|| format!("{name}: reached {} blocked {} but {w:?}", r["reached"], r["blocked"]))
}

fn none(bad: Vec<Option<String>>) {
    let bad: Vec<String> = bad.into_iter().flatten().collect();
    assert!(bad.is_empty(), "{bad:#?}");
}

/// vias on swapped sides are not checked against the pads beside them. Empty boards.
#[test]
fn vias_of_a_layer_change_keep_clear_of_the_pads_beside_them() {
    none(vec![
        clean("at U1", corner_session(), json!({"mode": "walkaround", "corner": "90", "partial": true}), json!(["via", [mm(20.17), mm(14.98)], "via"])),
        clean("at J1", session(), json!({"mode": "stop", "corner": "arc90", "partial": true}), json!(["flip", [mm(1.95), mm(15.91)], "via"])),
        clean("at J1, turned", corner_session(), json!({"mode": "stop", "corner": "arc90", "partial": true}), json!(["flip", [mm(1.95), mm(15.91)], "via"])),
    ]);
}

/// a corner style or arc radius redraws the runs before it, unchecked.
#[test]
fn a_style_stop_leaves_the_corners_before_it_alone() {
    let near = || { let mut s = session(); track(&mut s, 0, &[[12.9, 11.1], [13.35, 10.65]], "GND"); s };
    let v = json!({"corner": "90"});
    assert_eq!(clean("without", near(), v.clone(), json!([["14mm", "14mm"]])), None);
    none(vec![
        clean("last", near(), v.clone(), json!([["14mm", "14mm"], "corner:arc90", "arc_radius:3mm"])),
        clean("after a via", near(), v.clone(), json!([["14mm", "14mm"], "via:bottom", "corner:arc90", "arc_radius:3mm", ["14mm", "18mm"]])),
        clean("after a width", near(), v, json!([["14mm", "14mm"], "width:0.2mm", "corner:arc90", "arc_radius:3mm", ["14mm", "18mm"]])),
        clean("empty board", corner_session(), json!({"mode": "hug_push", "corner": "90", "partial": true}), json!([[mm(1.95), mm(6.47)], [mm(2.84), mm(9.25)], "corner:arc45", [mm(10.7), mm(16.77)]])),
    ]);
}

/// the pair's own older vias are taken to be as small as the current via size.
#[test]
fn a_smaller_via_later_does_not_let_tracks_crowd_the_vias_before_it() {
    none(["11.0mm", "11.1mm"].map(|y| clean(y, session(), json!({"via_size": "1.0mm/0.5mm", "partial": true}), json!([["12mm", "10mm"], "via:bottom", "via_size:0.5mm/0.3mm", ["16mm", "10mm"], ["16mm", y], ["8mm", y]]))).into());
}

/// a via pushed aside is forgotten, and the pair lies on it.
#[test]
fn a_pushed_via_is_not_left_under_the_pair() {
    let mut s = corner_session();
    via_at(&mut s, [10.97, 11.95], "GND");
    none(vec![clean("shove", s, json!({"mode": "stop", "corner": "90", "partial": true}), json!(["mode:shove", [mm(8.69), mm(10.92)], "via", [mm(14.85), mm(16.52)], [mm(15.06), mm(12.36)]]))]);
}

/// a head that has no room is kept unchecked when it carries straight on.
#[test]
fn a_leg_straight_on_is_checked_against_the_pairs_own_tracks() {
    let mut s = session();
    s.run("pcb.place.keepout", json!({"board": 0, "a": [mm(13.4), mm(11.08)], "b": [mm(14.2), mm(11.88)], "layer": "top"})).unwrap();
    none(vec![clean("own", s, json!({"mode": "hug_push", "corner": "arc90", "partial": true}), json!([[mm(27.28), mm(1.1)], "via", [mm(11.89), mm(12.1)], "via", [mm(23.65), mm(16.58)], [mm(21.8), mm(16.01)]]))]);
}

/// D- starts on the other layer: refused with the reason, whatever names the start, and never D+
/// alone across the board to where D- is on its layer.
#[test]
fn a_start_on_two_layers_is_refused() {
    for from in [json!("J1"), json!("J1.2"), json!([mm(4.0), mm(9.75)]), json!(["J1.2", "J1.3"])] {
        let mut s = session();
        let j1 = s.project.boards[0].components.iter_mut().find(|c| c.designator == "J1").unwrap();
        for i in &mut j1.footprint.items {
            if let Kind::Pad(q) = &mut i.kind && q.name == "3" {
                q.layer = Layer::Copper(1);
            }
        }
        let e = steer(&mut s, json!({"from": from, "partial": true}), json!([["15mm", "10mm"], "U1"])).unwrap_err();
        assert!(e.contains("J1.2 is on Top Layer and J1.3 on Bottom Layer"), "{from}: {e}");
    }
}

/// D- has no pad at J1 at all: the pair does not start as D+ alone.
#[test]
fn a_start_with_one_net_only_is_refused() {
    let mut s = session();
    let j1 = s.project.boards[0].components.iter_mut().find(|c| c.designator == "J1").unwrap();
    j1.footprint.items.retain(|i| !matches!(&i.kind, Kind::Pad(q) if q.name == "3"));
    let e = steer(&mut s, json!({"from": "J1.2", "partial": true}), json!([["15mm", "10mm"]])).unwrap_err();
    assert!(e.contains("J1.2") && e.contains("the nearest is U1.3"), "{e}");
}

/// the second pad of a stop is not looked at.
#[test]
fn both_pads_of_a_stop_must_be_the_pairs() {
    for second in ["U1.4", "NOPE.9"] {
        let r = steer(&mut session(), json!({}), json!([["U1.2", second]]));
        assert!(r.is_err(), "{second} was taken");
    }
}

/// over a GND track with `ignore`: allowed, but `blocked` has to say so.
#[test]
fn ignore_says_what_it_crosses() {
    let mut s = session();
    track(&mut s, 0, &[[15.0, 0.5], [15.0, 19.5]], "GND");
    let r = steer(&mut s, json!({"mode": "ignore"}), json!(["U1"])).unwrap();
    assert!(wrong(&s).contains_key("Short"));
    assert!(!r["blocked"].as_array().unwrap().is_empty(), "blocked {}", r["blocked"]);
}

/// The old fault of `copper` taken over another net's track: with real stops, so that only the
/// option itself can be what is refused.
#[test]
fn copper_is_refused_with_real_stops() {
    let e = steer(&mut session(), json!({"copper": {"pos": {"tracks": []}}}), json!(["U1"])).unwrap_err();
    assert!(e.contains("copper"), "{e}");
}

/// A size the rules do not allow is laid as asked, and the result names the rule.
#[test]
fn a_size_off_the_rules_is_named() {
    let mut s = session();
    let r = steer(&mut s, json!({"via_size": "0.5mm/0.3mm"}), json!([["12mm", "10mm"], "via:bottom", ["16mm", "10mm"]])).unwrap();
    assert!(wrong(&s).contains_key("AnnularRing"));
    let warnings = r["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w.as_str().unwrap().contains("MinimumAnnularRing")), "{warnings:?}");
    let r = steer(&mut session(), json!({}), json!([["12mm", "10mm"]])).unwrap();
    assert_eq!(r["warnings"], json!([]));
}

/// A start gap below the clearance is refused as the same stop is, not made wider without a word.
#[test]
fn a_gap_below_the_clearance_is_refused_at_the_start_too() {
    let stop = steer(&mut session(), json!({}), json!(["gap:0.01mm", ["12mm", "10mm"]])).unwrap_err();
    let start = steer(&mut session(), json!({"gap": "0.01mm"}), json!([["12mm", "10mm"]])).unwrap_err();
    assert!(start.contains("0.01mm") && start == stop, "{start}\n{stop}");
}

/// Stops after the end are not passed over without a word, unless the last end is taken back first.
#[test]
fn a_stop_after_the_end_is_refused() {
    let e = steer(&mut session(), json!({}), json!(["U1", ["12mm", "10mm"]])).unwrap_err();
    assert!(e.contains("finished before") && e.contains("back"), "{e}");
    let r = steer(&mut session(), json!({}), json!(["U1", "back", ["12mm", "10mm"]])).unwrap();
    assert_eq!(r["finished"], json!(false));
}

/// The slit on the straight way with room only for tracks 0.15mm wide.
fn thin_slit() -> Session {
    let mut s = session();
    track(&mut s, 1, &[[15.0, 0.4], [15.0, 19.6]], "GND");
    track(&mut s, 0, &[[15.0, 0.4], [15.0, 9.5]], "GND");
    track(&mut s, 0, &[[15.0, 10.5], [15.0, 19.6]], "GND");
    s.run("rules.set", json!({"name": "Width", "values": {"MINLIMIT": "0.15mm"}})).unwrap();
    s.run("rules.set", json!({"name": "DiffPairsRouting", "values": {"TOPLAYER_MINWIDTH": "0.15mm"}})).unwrap();
    s
}

/// A pair that gets thin in a slit says where, how wide and how long it went thin.
#[test]
fn a_pair_that_gets_thin_says_where() {
    let r = steer(&mut thin_slit(), json!({"pair": "D"}), json!(["auto", "U1"])).unwrap();
    let thin = r["thin"].as_array().unwrap();
    assert!(!thin.is_empty(), "{r}");
    for t in thin {
        assert_eq!(t["layer"], json!("Top Layer"), "{t}");
        assert_eq!(t["width"], json!("0.15mm"), "{t}");
        let length = t["length"].as_str().unwrap().strip_suffix("mm").unwrap().parse::<f64>().unwrap();
        assert!(length > 0.0, "{t}");
        assert_eq!(t["from"].as_array().unwrap().len(), 2, "{t}");
        assert_eq!(t["to"].as_array().unwrap().len(), 2, "{t}");
    }
}

/// A pair with room for its usual width has no thin stretches.
#[test]
fn a_pair_with_room_has_no_thin_stretches() {
    let r = steer(&mut session(), json!({"pair": "D"}), json!(["auto", "U1"])).unwrap();
    assert_eq!(r["thin"], json!([]), "{r}");
}

/// A width the caller asked for is not reported as thinning the pair did by itself.
#[test]
fn a_width_asked_for_by_the_caller_is_not_reported_as_thin() {
    let r = steer(&mut thin_slit(), json!({"pair": "D", "width": "0.15mm"}), json!(["auto", "U1"])).unwrap();
    assert_eq!(r["thin"], json!([]), "{r}");
    let r = steer(&mut thin_slit(), json!({"pair": "D"}), json!(["width:0.15mm", "auto", "U1"])).unwrap();
    assert_eq!(r["thin"], json!([]), "{r}");
}

/// Two vias one above the other but not quite in line: the command starts there as the mouse does,
/// with no corner sharper than a right angle and every piece past the vias on its 45s.
#[test]
fn a_start_at_vias_not_quite_in_line_has_clean_corners() {
    for to in [["18mm", "13mm"], ["18mm", "9mm"], ["12mm", "14mm"], ["15mm", "16mm"]] {
        let mut s = session();
        via_at(&mut s, [15.0, 12.0], "D+");
        via_at(&mut s, [15.1, 10.72], "D-");
        let r = steer(&mut s, json!({"from": ["15mm", "12mm"]}), json!([to])).unwrap();
        assert_eq!(r["reached"], json!(true), "{to:?}: {r}");
        assert!(wrong(&s).is_empty(), "{to:?}: {:?}", wrong(&s));
        let b = &s.project.boards[0];
        for net in ["D+", "D-"] {
            let ways: Vec<_> = b.items.iter().filter(|i| i.net.is_some_and(|n| b.nets[n.0 as usize].name == net)).filter_map(|i| match &i.kind { Kind::Track { a, b, .. } => Some((*a, *b)), _ => None }).collect();
            assert!(!ways.is_empty(), "{net}");
            for (i, &(a, z)) in ways.iter().enumerate() {
                let v = z - a;
                let (long, least) = (v.x.abs().max(v.y.abs()), v.x.abs().min(v.y.abs()));
                assert!(least.min(long - least) < 2_000 || long < mm(0.5), "{to:?} {net} off its 45s: {a:?} {z:?}");
                for &(c, e) in &ways[i + 1..] {
                    for (at, from, to) in [(a, z, c), (a, z, e), (z, a, c), (z, a, e)] {
                        // `to` is the end that meets this piece; the two are seen from there.
                        let (one, other) = (from - at, (if to == c { e } else { c }) - at);
                        assert!(to != at || one.dot(other) as f64 <= 0.02 * one.length() * other.length(), "{net} sharp at {at:?}");
                    }
                }
            }
        }
    }
}
