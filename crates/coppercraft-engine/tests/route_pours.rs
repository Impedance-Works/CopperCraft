//! A new route in place of an old one, on nets with pours: an out-of-date fill is not copper to
//! count on, and the pours the old way ran through are named or refilled too.

use super::route::{p, part, session, track};
use coppercraft_engine::Session;
use coppercraft_model::pcb::Kind;
use serde_json::{Value, json};

/// A pour on the top layer that joins its pads directly.
fn pour(s: &mut Session, net: &str, at: &[[f64; 2]]) -> Value {
    pour_as(s, net, at, "direct")
}

fn pour_as(s: &mut Session, net: &str, at: &[[f64; 2]], connect: &str) -> Value {
    let points: Vec<_> = at.iter().map(|c| c.map(|v| format!("{v}mm"))).collect();
    s.run("pcb.pour.add", json!({"net": net, "layer": "top", "points": points, "settings": {"connect": connect}})).unwrap()
}

/// How many connections of net A are missing once every pour is filled again.
fn unrouted(s: &Session) -> usize {
    let mut b = s.project.boards[0].clone();
    coppercraft_pour::repour_all(&mut b).unwrap();
    coppercraft_drc::check(&b).iter().filter(|v| v.kind == coppercraft_drc::Kind::Unrouted && v.message.contains('A')).count()
}

fn has(s: &Session, id: u64) -> bool {
    s.project.boards[0].items.iter().any(|i| i.id.0 == id)
}

/// U1 is on the old track by way of a pour, whose lower half leads to the rest of the net.
fn by_way_of_a_pour() -> (Session, u64) {
    let mut s = session();
    part(&mut s, "U1", p(15.0, 9.0), 0, 1.0, false);
    part(&mut s, "U2", p(15.0, 5.0), 0, 1.0, false);
    let old = track(&mut s, 0, &[p(5.0, 10.0), p(25.0, 10.0)])[0];
    track(&mut s, 0, &[p(25.0, 10.0), p(25.0, 5.0), p(15.0, 5.0)]);
    pour(&mut s, "A", &[[12.0, 4.0], [18.0, 4.0], [18.0, 11.0], [12.0, 11.0]]);
    (s, old)
}

fn over_the_top() -> Value {
    json!({"from": "R1.1", "to": "R2.1", "through": [["15mm", "14mm"]]})
}

#[test]
fn an_out_of_date_pour_is_no_connection_to_replace_a_track_for() {
    for refill in [true, false] {
        let (mut s, old) = by_way_of_a_pour();
        s.refill_pours = refill;
        // Cuts the pour in two; its fill does not follow.
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["11mm", "7mm"], ["19mm", "7mm"]], "width": "0.25mm", "net": "B"})).unwrap();
        assert!(!coppercraft_pour::stale(&s.project.boards[0]).is_empty());
        let r = s.run("pcb.route", over_the_top()).unwrap();
        assert_eq!((&r["replaced"], &r["kept_nets"]), (&json!([]), &json!(["A"])), "refill {refill}: {r}");
        assert!(has(&s, old));
        assert_eq!(unrouted(&s), 0, "refill {refill}");
    }
}

#[test]
fn an_up_to_date_pour_still_counts() {
    let (mut s, old) = by_way_of_a_pour();
    let r = s.run("pcb.route", over_the_top()).unwrap();
    assert_eq!((&r["replaced"], &r["kept_nets"]), (&json!([old]), &json!([])), "{r}");
    assert_eq!(unrouted(&s), 0);
}

#[test]
fn an_out_of_date_pour_away_from_the_old_way_holds_nothing_up() {
    let mut s = session();
    let old = track(&mut s, 0, &[p(5.0, 10.0), p(25.0, 10.0)])[0];
    pour(&mut s, "A", &[[12.0, 2.0], [18.0, 2.0], [18.0, 6.0], [12.0, 6.0]]);
    s.refill_pours = false;
    track(&mut s, 1, &[p(11.0, 4.0), p(19.0, 4.0)]);
    let r = s.run("pcb.route", over_the_top()).unwrap();
    assert_eq!((&r["replaced"], &r["kept_nets"]), (&json!([old]), &json!([])), "{r}");
}

/// The new route pushes a track of another net into the neck of the net's pour: the old track is
/// then all that U1's side has.
#[test]
fn the_copper_after_the_shove_is_what_counts() {
    for refill in [true, false] {
        let mut s = session();
        part(&mut s, "U1", p(20.0, 8.8), 0, 1.0, false);
        part(&mut s, "U3", p(13.0, 7.6), 1, 0.3, false);
        part(&mut s, "U4", p(17.0, 7.6), 1, 0.3, false);
        let old = track(&mut s, 0, &[p(5.0, 10.0), p(25.0, 10.0)])[0];
        track(&mut s, 1, &[p(13.0, 7.6), p(17.0, 7.6)]);
        pour(&mut s, "A", &[[6.0, 6.0], [12.0, 6.0], [12.0, 8.0], [22.0, 8.0], [22.0, 11.0], [18.0, 11.0], [18.0, 8.35], [12.0, 8.35], [12.0, 11.0], [6.0, 11.0]]);
        let fills = |s: &Session| s.project.boards[0].items.iter().find_map(|i| if let Kind::Pour(p) = &i.kind { Some(p.fill.len()) } else { None });
        assert_eq!(fills(&s), Some(1), "the neck is open");
        s.refill_pours = refill;
        let r = s.run("pcb.route", json!({"from": "R1.1", "to": "R2.1", "mode": "shove", "through": [["10mm", "7.2mm"], ["15mm", "7.55mm"], ["20mm", "7.2mm"], ["25mm", "7.2mm"]]})).unwrap();
        assert!(!r["moved"].as_array().unwrap().is_empty(), "nothing was pushed: {r}");
        assert_eq!((&r["replaced"], &r["kept_nets"]), (&json!([]), &json!(["A"])), "refill {refill}: {r}");
        assert!(has(&s, old));
        assert_eq!(unrouted(&s), 0, "refill {refill}");
    }
}

#[test]
fn a_pour_the_old_way_ran_through_is_refilled_or_named() {
    for refill in [true, false] {
        let mut s = session();
        let old = track(&mut s, 0, &[p(5.0, 10.0), p(5.0, 3.0), p(25.0, 3.0), p(25.0, 10.0)]);
        // Holds its fill as an island with no pad of its net on it.
        let points = [["10mm", "1.5mm"], ["20mm", "1.5mm"], ["20mm", "5mm"], ["10mm", "5mm"]];
        s.run("pcb.pour.add", json!({"net": "B", "layer": "top", "points": points, "settings": {"remove_islands": false}})).unwrap();
        // Out of date for a reason of its own, and nowhere near either way.
        s.run("pcb.pour.add", json!({"net": "B", "layer": "top", "points": [["12mm", "16mm"], ["18mm", "16mm"], ["18mm", "19mm"], ["12mm", "19mm"]], "settings": {"remove_islands": false}})).unwrap();
        track(&mut s, 1, &[p(13.0, 17.5), p(17.0, 17.5)]);
        let through = coppercraft_pour::pour_ids(&s.project.boards[0]).into_iter().min().unwrap();
        s.refill_pours = refill;
        let r = s.run("pcb.route", json!({"from": "R1.1", "to": "R2.1"})).unwrap();
        assert_eq!(r["replaced"], json!(old), "{r}");
        let (named, not) = if refill { ("repoured", "stale_pours") } else { ("stale_pours", "repoured") };
        assert_eq!((&r[named], &r[not]), (&json!([through.0]), &json!([])), "refill {refill}: {r}");
        assert_eq!(coppercraft_pour::stale(&s.project.boards[0]).contains(&through), !refill);
    }
}

/// An empty 30 x 20 mm board with square pads of `n` on net N and of `g` on net G.
fn two_nets(n: &[[f64; 2]], g: &[[f64; 2]]) -> Session {
    let mut s = session();
    s.project.boards[0].components.clear();
    s.project.boards[0].nets = ["N", "G", "X"].map(|n| coppercraft_model::pcb::Net { name: n.into() }).to_vec();
    for (net, at) in n.iter().map(|p| ("N", p)).chain(g.iter().map(|p| ("G", p))) {
        s.run("pcb.place.pad", json!({"at": at.map(|v| format!("{v}mm")), "layer": 0, "name": "1", "net": net, "size": ["0.6mm", "0.6mm"]})).unwrap();
    }
    s
}

fn corners(a: [f64; 2], z: [f64; 2]) -> [[f64; 2]; 4] {
    [a, [z[0], a[1]], z, [a[0], z[1]]]
}

/// Into how many pieces of copper the pads of net `net` fall once every pour is filled again.
fn pieces_of(s: &Session, net: u32) -> usize {
    let mut b = s.project.boards[0].clone();
    coppercraft_pour::repour_all(&mut b).unwrap();
    coppercraft_drc::world::World::new(&b).pad_pieces(coppercraft_model::pcb::NetId(net), &Default::default())
}

fn pieces(s: &Session) -> usize {
    pieces_of(s, 0)
}

fn way(s: &mut Session, by: &[&str]) -> Value {
    let points: Vec<_> = by.chunks(2).map(|c| json!(c)).collect();
    s.run("pcb.route.interactive", json!({"from": ["5mm", "10mm"], "layer": 0, "width": "0.25mm", "to_points": points})).unwrap()
}

/// The old track keeps a lane of net N open through a pour of net G, and U hangs on the copper in it.
fn in_a_lane(connect: &str) -> (Session, u64) {
    let mut s = two_nets(&[[5.0, 10.0], [25.0, 10.0], [15.0, 10.525]], &[[15.0, 8.0], [12.5, 12.2]]);
    let old = track(&mut s, 0, &[p(5.0, 10.0), p(25.0, 10.0)])[0];
    for (net, at) in [("N", corners([4.0, 8.0], [26.0, 12.0])), ("G", corners([11.0, 7.0], [19.0, 13.0]))] {
        pour_as(&mut s, net, &at, connect);
    }
    s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
    assert!(coppercraft_pour::stale(&s.project.boards[0]).is_empty());
    (s, old)
}

#[test]
fn a_track_that_holds_another_nets_pour_off_stays() {
    for connect in ["direct", "relief"] {
        for refill in [true, false] {
            let (mut s, old) = in_a_lane(connect);
            s.refill_pours = refill;
            let was = pieces(&s);
            let r = way(&mut s, &["5mm", "17mm", "25mm", "17mm", "25mm", "10mm"]);
            assert_eq!(pieces(&s), was, "{connect}, refill {refill}: {r}");
            assert_eq!((&r["replaced"], &r["kept_nets"]), (&json!([]), &json!(["N"])), "{connect}, refill {refill}: {r}");
            assert!(has(&s, old));
        }
    }
}

/// The pour of net N was filled last, so it is up to date; that of net G over it is not, and takes
/// the neck of N when it is filled.
#[test]
fn a_pour_next_to_an_out_of_date_one_does_not_count() {
    for refill in [true, false] {
        let mut s = two_nets(&[[5.0, 10.0], [25.0, 10.0], [15.0, 9.0], [15.0, 5.0]], &[[11.5, 7.0], [18.5, 7.0]]);
        let old = track(&mut s, 0, &[p(5.0, 10.0), p(25.0, 10.0)])[0];
        track(&mut s, 0, &[p(25.0, 10.0), p(25.0, 5.0), p(15.0, 5.0)]);
        let own = pour(&mut s, "N", &corners([12.0, 4.0], [18.0, 11.0]))["id"].clone();
        pour(&mut s, "G", &corners([11.0, 6.5], [19.0, 7.5]));
        let x = track(&mut s, 2, &[p(15.0, 5.8), p(15.0, 8.2)])[0];
        if let Some(i) = s.project.boards[0].items.iter().position(|i| i.id.0 == x) {
            let mut item = coppercraft_model::pcb::Item::clone(&s.project.boards[0].items[i]);
            if let Kind::Track { width, .. } = &mut item.kind {
                *width = 600_000;
            }
            s.project.boards[0].items[i] = item.into();
        }
        s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
        s.project.boards[0].items.retain(|i| i.id.0 != x);
        s.run("pcb.pour.repour", json!({"board": 0, "ids": [own]})).unwrap();
        s.refill_pours = refill;
        let was = pieces(&s);
        let r = way(&mut s, &["5mm", "14mm", "25mm", "14mm", "25mm", "10mm"]);
        assert_eq!(pieces(&s), was, "refill {refill}: {r}");
        assert_eq!((&r["replaced"], &r["kept_nets"]), (&json!([]), &json!(["N"])), "refill {refill}: {r}");
        assert!(has(&s, old));
    }
}

/// The route cuts through one pour only; filling that one again puts the pour beside it out of date.
#[test]
fn a_pour_the_refill_puts_out_of_date_is_named() {
    let mut s = session();
    // The one the route cuts fills first.
    let add = |s: &mut Session, x: [&str; 2], order: u32| {
        let points = [[x[0], "12mm"], [x[1], "12mm"], [x[1], "16mm"], [x[0], "16mm"]];
        s.run("pcb.pour.add", json!({"net": "B", "layer": "top", "order": order, "points": points, "settings": {"remove_islands": false}})).unwrap()["id"].clone()
    };
    let ids = [add(&mut s, ["18mm", "24mm"], 1), add(&mut s, ["8mm", "20mm"], 0)];
    s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
    s.refill_pours = true;
    let r = s.run("pcb.route", json!({"from": "R1.1", "to": "R2.1", "through": [["10mm", "14mm"], ["10mm", "8mm"]]})).unwrap();
    let stale: Vec<u64> = coppercraft_pour::stale(&s.project.boards[0]).iter().map(|i| i.0).collect();
    assert_eq!(stale.len(), 1, "the refill puts nothing out of date: {r}");
    assert_eq!(r["stale_pours"], json!(stale), "{r}");
    let done = r["repoured"].as_array().unwrap();
    assert_eq!((done.as_slice(), json!(stale[0])), (&ids[1..], ids[0].clone()), "{r}");
}

/// The old track cuts the pour of net X, whose upper part has no pad and stays empty: net G goes
/// through there. Without the track, X fills it.
#[test]
fn a_track_that_leaves_room_for_a_third_net_stays() {
    for connect in ["direct", "relief"] {
        for refill in [true, false] {
            let mut s = two_nets(&[[5.0, 10.0], [25.0, 10.0]], &[[8.0, 12.0], [22.0, 12.0]]);
            s.project.boards[0].outline.clear();
            s.run("pcb.place.pad", json!({"at": ["15mm", "7mm"], "layer": 0, "name": "1", "net": "X", "size": ["0.6mm", "0.6mm"]})).unwrap();
            let old = track(&mut s, 0, &[p(5.0, 10.0), p(25.0, 10.0)])[0];
            pour_as(&mut s, "G", &corners([6.0, 5.0], [24.0, 14.0]), connect);
            pour_as(&mut s, "X", &corners([12.0, 4.0], [18.0, 15.0]), connect);
            s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
            s.refill_pours = refill;
            let was = pieces_of(&s, 1);
            let r = way(&mut s, &["5mm", "20mm", "25mm", "20mm", "25mm", "10mm"]);
            assert_eq!(pieces_of(&s, 1), was, "{connect}, refill {refill}: {r}");
            assert_eq!((&r["replaced"], &r["kept_nets"]), (&json!([]), &json!(["N"])), "{connect}, refill {refill}: {r}");
            assert!(has(&s, old));
        }
    }
}

/// Two pours without a net keep off each other: the new route empties the small one, the wide one
/// fills the room round it, and net N ran through there.
#[test]
fn pours_without_a_net_take_copper_from_each_other() {
    for refill in [true, false] {
        let mut s = two_nets(&[[2.0, 3.0], [2.0, 20.0], [8.0, 12.0], [24.0, 12.0]], &[]);
        s.project.boards[0].outline.clear();
        s.project.boards[0].rules.clear();
        let rule = |name: &str, priority: u32, gap: &str, a: &str, b: &str| json!({"board": 0, "name": name, "kind": "Clearance", "priority": priority, "scope1": a, "scope2": b, "values": {"GAP": gap}});
        for r in [rule("N", 1, "0.2mm", "InNet('N')", "All"), rule("Pours", 2, "2.5mm", "inPoly", "inPoly"), rule("Rest", 3, "0.2mm", "All", "All")] {
            s.run("rules.set", r).unwrap();
        }
        let old = track(&mut s, 0, &[p(2.0, 3.0), p(6.0, 3.0), p(6.0, 20.0), p(2.0, 20.0)]);
        track(&mut s, 0, &[p(24.0, 12.0), p(28.0, 12.0), p(28.0, 27.0), p(1.0, 27.0), p(1.0, 20.0), p(2.0, 20.0)]);
        let mut add = |net: Option<&str>, order: u32, [a, z]: [[f64; 2]; 2]| {
            let points: Vec<_> = corners(a, z).iter().map(|c| c.map(|v| format!("{v}mm"))).collect();
            s.run("pcb.pour.add", json!({"net": net, "layer": "top", "points": points, "order": order, "settings": {"connect": "direct", "remove_islands": net.is_some()}})).unwrap();
        };
        add(None, 0, [[14.6, 10.4], [15.4, 11.9]]);
        add(None, 1, [[13.0, 1.0], [17.0, 23.0]]);
        add(Some("N"), 2, [[4.0, 2.0], [26.0, 22.0]]);
        s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
        s.refill_pours = refill;
        let was = pieces(&s);
        let r = s.run("pcb.route.interactive", json!({"from": ["2mm", "3mm"], "layer": 0, "width": "0.25mm", "to_points": [["2mm", "0.5mm"], ["15mm", "0.5mm"], ["15mm", "24mm"], ["2mm", "24mm"], ["2mm", "20mm"]]})).unwrap();
        assert_eq!(pieces(&s), was, "refill {refill}: {r}");
        assert_eq!((&r["replaced"], &r["kept_nets"]), (&json!([]), &json!(["N"])), "refill {refill}: {r}");
        assert!(old.iter().all(|id| has(&s, *id)));
    }
}

/// An old way that goes under by vias at (9, 10) and (21, 10); the first is just outside a pour of its net
/// that keeps clear of vias.
fn by_way_of_vias(s: &mut Session) -> [u64; 2] {
    s.project.boards[0].outline.clear();
    let ids = [track(s, 0, &[p(5.0, 10.0), p(9.0, 10.0)])[0], track(s, 0, &[p(21.0, 10.0), p(25.0, 10.0)])[0]];
    for (from, to) in [("9mm", "21mm"), ("21mm", "9mm")] {
        s.run("pcb.place.via", json!({"board": 0, "at": [from, "10mm"], "net": "N", "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        if from == "9mm" {
            s.run("pcb.place.line", json!({"board": 0, "layer": "bottom", "points": [[from, "10mm"], [to, "10mm"]], "width": "0.25mm", "net": "N"})).unwrap();
        }
    }
    ids
}

/// A pour on the top layer with the settings `set`, at `order`.
fn pour_with(s: &mut Session, net: Option<u32>, order: u32, [a, z]: [[f64; 2]; 2], set: coppercraft_model::pcb::PourSettings) {
    let id = s.project.new_id();
    let net = net.map(coppercraft_model::pcb::NetId);
    let pour = coppercraft_model::pcb::Pour { name: format!("P{order}"), layer: coppercraft_model::pcb::Layer::Copper(0), outline: corners(a, z).map(|c| p(c[0], c[1])).to_vec(), net, order, remove_islands: true, settings: set, fill: Default::default(), poured: 0 };
    s.project.boards[0].items.push(coppercraft_model::pcb::Item { id, origin: None, net, kind: Kind::Pour(pour) }.into());
}

/// Routes round the vias and checks that net `net` stays in as many pieces, with the old way kept.
fn vias_stay(s: &mut Session, net: u32, old: [u64; 2]) {
    s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
    let was = pieces_of(s, net);
    let r = way(s, &["5mm", "20mm", "25mm", "20mm", "25mm", "10mm"]);
    assert_eq!(pieces_of(s, net), was, "refill {}: {r}", s.refill_pours);
    assert_eq!((&r["replaced"], &r["kept_nets"]), (&json!([]), &json!(["N"])), "refill {}: {r}", s.refill_pours);
    assert!(old.iter().all(|id| has(s, *id)));
}

/// The net's pour keeps clear of the old via, and net G runs through that gap.
#[test]
fn a_via_its_own_pour_keeps_clear_of_stays() {
    use coppercraft_model::pcb::{PourConnect, PourSettings};
    for refill in [true, false] {
        let mut s = two_nets(&[[5.0, 10.0], [25.0, 10.0], [13.5, 10.0]], &[[10.0, 12.0], [10.0, 8.0]]);
        let old = by_way_of_vias(&mut s);
        let direct = PourSettings { pads: Some(PourConnect::Direct), ..Default::default() };
        pour_with(&mut s, Some(0), 0, [[9.05, 6.0], [15.0, 14.0]], PourSettings { vias: Some(PourConnect::None), clearance: Some(1_000_000), ..direct });
        pour_with(&mut s, Some(1), 1, [[9.05, 7.0], [12.0, 14.5]], direct);
        s.refill_pours = refill;
        vias_stay(&mut s, 1, old);
    }
}

/// The gap round the via holds a pour without a net together. In two, both halves are too small to
/// stay; one more without a net then fills the room of the upper one, and cuts another pour of the net.
#[test]
fn a_via_that_holds_a_later_pour_of_its_net_together_stays() {
    use coppercraft_model::pcb::{PourConnect, PourSettings};
    for refill in [true, false] {
        let mut s = two_nets(&[[5.0, 10.0], [25.0, 10.0], [11.5, 10.0], [14.2, 11.7], [14.2, 15.5]], &[]);
        let old = by_way_of_vias(&mut s);
        let direct = PourSettings { pads: Some(PourConnect::Direct), ..Default::default() };
        pour_with(&mut s, Some(0), 0, [[9.05, 9.0], [12.0, 11.0]], PourSettings { vias: Some(PourConnect::None), clearance: Some(1_000_000), ..direct });
        pour_with(&mut s, None, 1, [[9.05, 5.0], [10.2, 15.0]], PourSettings { min_island: Some(6_000_000_000_000), ..direct });
        pour_with(&mut s, None, 2, [[6.0, 12.4], [16.5, 14.0]], PourSettings { min_island: Some(12_000_000_000_000), ..direct });
        pour_with(&mut s, Some(0), 3, [[13.0, 11.4], [15.5, 16.0]], direct);
        s.refill_pours = refill;
        vias_stay(&mut s, 0, old);
    }
}

/// An out-of-date pour cannot stand in for the track it no longer really joins: Remove Loops keeps
/// all of the net's tracks and says so.
#[test]
fn remove_loops_keeps_a_net_leaning_on_an_out_of_date_pour() {
    let mut s = two_nets(&[[5.0, 10.0], [25.0, 10.0], [15.0, 9.0], [15.0, 5.0]], &[]);
    let old = track(&mut s, 0, &[p(5.0, 10.0), p(25.0, 10.0)]);
    track(&mut s, 0, &[p(5.0, 10.0), p(5.0, 15.0), p(25.0, 15.0), p(25.0, 10.0)]);
    track(&mut s, 0, &[p(25.0, 10.0), p(25.0, 5.0), p(15.0, 5.0)]);
    pour(&mut s, "N", &corners([12.0, 4.0], [18.0, 11.0]));
    assert_eq!(pieces(&s), 1);
    s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["11mm", "7mm"], ["19mm", "7mm"]], "width": "0.25mm", "net": "G"})).unwrap();
    assert!(!coppercraft_pour::stale(&s.project.boards[0]).is_empty());
    let r = s.run("pcb.route.remove_loops", json!({})).unwrap();
    assert_eq!((&r["removed"], &r["kept_nets"]), (&json!([]), &json!(["N"])), "{r}");
    assert!(old.iter().all(|id| has(&s, *id)));
    assert_eq!(pieces(&s), 1);
}

/// A pour further than 1 mm from the route still follows a clearance rule that reaches the route:
/// the route names it as repoured or out of date, but not a pour already stale for its own reason.
#[test]
fn a_route_names_a_pour_a_large_clearance_reaches() {
    for refill in [true, false] {
        let mut s = session();
        let old = s.run("pcb.pour.add", json!({"net": "B", "layer": "top", "points": [["1mm", "1mm"], ["5mm", "1mm"], ["5mm", "4mm"], ["1mm", "4mm"]], "settings": {"remove_islands": false}})).unwrap()["id"].as_u64().unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["1mm", "2mm"], ["3mm", "2mm"]], "width": "0.25mm", "net": "A"})).unwrap();
        let near = s.run("pcb.pour.add", json!({"net": "B", "layer": "top", "points": [["8mm", "11.5mm"], ["22mm", "11.5mm"], ["22mm", "16mm"], ["8mm", "16mm"]], "settings": {"remove_islands": false, "clearance": "2.5mm"}})).unwrap()["id"].as_u64().unwrap();
        assert_eq!(coppercraft_pour::stale(&s.project.boards[0]).iter().map(|i| i.0).collect::<Vec<_>>(), vec![old]);
        s.refill_pours = refill;
        let r = s.run("pcb.route", json!({"from": "R1.1", "to": "R2.1"})).unwrap();
        let (named, not) = if refill { ("repoured", "stale_pours") } else { ("stale_pours", "repoured") };
        let said: Vec<u64> = serde_json::from_value(r[named].clone()).unwrap();
        let other: Vec<u64> = serde_json::from_value(r[not].clone()).unwrap();
        assert!(said.contains(&near), "refill {refill}: {r}");
        assert!(!said.contains(&old) && !other.contains(&old), "refill {refill}: {r}");
    }
}

/// A route through a pour that was out of date already changes what it should be, so it is named or
/// refilled: left alone, its fill would short to the new track unseen.
#[test]
fn a_route_through_a_pour_already_out_of_date_names_it() {
    for refill in [true, false] {
        let mut s = session();
        let id = pour(&mut s, "B", &corners([8.0, 6.0], [22.0, 14.0]))["id"].clone();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["9mm", "7mm"], ["11mm", "7mm"]], "width": "0.25mm", "net": "A"})).unwrap();
        assert!(!coppercraft_pour::stale(&s.project.boards[0]).is_empty());
        s.refill_pours = refill;
        let r = s.run("pcb.route", json!({"from": "R1.1", "to": "R2.1"})).unwrap();
        let lists = if refill { (json!([id]), json!([])) } else { (json!([]), json!([id])) };
        assert_eq!((&r["repoured"], &r["stale_pours"]), (&lists.0, &lists.1), "refill {refill}: {r}");
    }
}

/// A via the route pushes aside also moves the hole it makes in a pour on another layer.
#[test]
fn a_route_names_the_pour_under_a_via_it_pushes() {
    for refill in [true, false] {
        let mut s = session();
        part(&mut s, "U1", p(12.0, 13.0), 1, 1.0, false);
        s.run("pcb.place.via", json!({"board": 0, "at": ["15mm", "10.3mm"], "net": "B", "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        track(&mut s, 1, &[p(12.0, 13.0), p(14.7, 10.3), p(15.0, 10.3)]);
        let id = s.run("pcb.pour.add", json!({"net": "A", "layer": "bottom", "points": [["12mm", "8mm"], ["18mm", "8mm"], ["18mm", "13mm"], ["12mm", "13mm"]], "settings": {"remove_islands": false}})).unwrap()["id"].clone();
        assert!(coppercraft_pour::stale(&s.project.boards[0]).is_empty());
        s.refill_pours = refill;
        let r = s.run("pcb.route.interactive", json!({"from": "R1.1", "to_points": ["R2.1"], "mode": "shove"})).unwrap();
        assert!(!r["moved"].as_array().unwrap().is_empty(), "nothing was pushed: {r}");
        let lists = if refill { (json!([id]), json!([])) } else { (json!([]), json!([id])) };
        assert_eq!((&r["repoured"], &r["stale_pours"]), (&lists.0, &lists.1), "refill {refill}: {r}");
    }
}
