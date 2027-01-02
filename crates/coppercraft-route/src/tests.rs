use super::*;
use coppercraft_geom::{Rect, mil, pt};
use coppercraft_model::pcb::{Edge, Item, Kind, Net, Pad, PadShape, Via};
use coppercraft_model::rules::RuleSet;

mod arc;

fn p(x: f64, y: f64) -> Point {
    pt(mm(x), mm(y))
}

/// A 30 x 20 mm board with starter rules, nets A, B, C and two A pads at (5,10) and (25,10).
fn board() -> Board {
    let r = Rect::new(p(0.0, 0.0), p(30.0, 20.0));
    let c = [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)];
    let outline = (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
    let mut b = Board { nets: ["A", "B", "C"].iter().map(|n| Net { name: n.to_string() }).collect(), outline, rules: RuleSet::starter().rules, ..Default::default() };
    pad(&mut b, 0, p(5.0, 10.0), 1.0);
    pad(&mut b, 0, p(25.0, 10.0), 1.0);
    b
}

fn next_id(b: &Board) -> u64 {
    b.items.iter().map(|i| i.id.0).max().unwrap_or(0) + 1
}

fn pad(b: &mut Board, net: u32, at: Point, size: f64) -> Id {
    let id = Id(next_id(b));
    let kind = Kind::Pad(Pad { name: "1".into(), at, angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Round, size: pt(mm(size), mm(size)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(net)) });
    b.items.push(Item { id, origin: None, net: Some(NetId(net)), kind }.into());
    id
}

fn track(b: &mut Board, net: u32, pts: &[Point]) -> Vec<Id> {
    pts.windows(2)
        .map(|w| {
            let id = Id(next_id(b));
            b.items.push(Item { id, origin: None, net: Some(NetId(net)), kind: Kind::Track { layer: Layer::Copper(0), a: w[0], b: w[1], width: mm(0.25) } }.into());
            id
        })
        .collect()
}

fn via(b: &mut Board, net: u32, at: Point) -> Id {
    via_between(b, net, at, Layer::Copper(0), Layer::Copper(1))
}

fn via_between(b: &mut Board, net: u32, at: Point, from: Layer, to: Layer) -> Id {
    let id = Id(next_id(b));
    b.items.push(Item { id, origin: None, net: Some(NetId(net)), kind: Kind::Via(Via { at, diameter: mm(0.6), hole: mm(0.3), from, to, mask: Default::default() }) }.into());
    id
}

fn track_on(b: &mut Board, net: u32, layer: Layer, pts: &[Point]) -> Vec<Id> {
    pts.windows(2)
        .map(|w| {
            let id = Id(next_id(b));
            b.items.push(Item { id, origin: None, net: Some(NetId(net)), kind: Kind::Track { layer, a: w[0], b: w[1], width: mm(0.25) } }.into());
            id
        })
        .collect()
}

fn route(b: &Board, mode: Mode) -> InteractiveRoute {
    InteractiveRoute::start(b, Start::Point(p(5.0, 10.0)), None, Options { mode, ..Default::default() }).expect("start")
}

/// Apply a committed route and return the board.
fn commit(b: &Board, r: InteractiveRoute) -> (Board, Changes) {
    let c = r.commit();
    let mut out = b.clone();
    let start = next_id(b);
    c.apply(&mut out, &mut (start..).map(Id));
    (out, c)
}

fn assert_clean(b: &Board) {
    let v = coppercraft_drc::check(b);
    assert!(v.is_empty(), "DRC: {:#?}", v.iter().map(|v| &v.message).collect::<Vec<_>>());
}

fn assert_45(c: &Changes) {
    for t in &c.tracks {
        let d = t.b - t.a;
        assert!(d.x == 0 || d.y == 0 || d.x.abs() == d.y.abs(), "segment {:?} -> {:?} is not at 45 degrees", t.a, t.b);
    }
}

#[test]
fn starts_on_the_pad_net_with_rule_width() {
    let b = board();
    let r = route(&b, Mode::Walkaround);
    assert_eq!(r.net(), Some(NetId(0)));
    assert_eq!(r.width(), mm(0.25));
    assert_eq!(r.layer(), Layer::Copper(0));
}

#[test]
fn walkaround_goes_around_a_blocking_pad() {
    let mut b = board();
    pad(&mut b, 1, p(15.0, 10.0), 2.0);
    let mut r = route(&b, Mode::Walkaround);
    let prop = r.move_to(p(25.0, 10.0));
    assert!(prop.reached, "{prop:?}");
    assert!(prop.tracks.len() >= 3, "should bend around the pad: {:?}", prop.tracks);
    let (b, c) = commit(&b, r);
    assert_45(&c);
    assert_clean(&b);
}

#[test]
fn stop_mode_stops_short_and_highlights() {
    let mut b = board();
    let blocker = pad(&mut b, 1, p(15.0, 10.0), 2.0);
    let mut r = route(&b, Mode::Stop);
    let prop = r.move_to(p(25.0, 10.0));
    assert!(!prop.reached);
    assert_eq!(prop.blocked, vec![ItemRef::Item(blocker)]);
    assert!(prop.end.x < mm(14.0) && prop.end.x > mm(13.0), "end {:?}", prop.end);
    let (b, _) = commit(&b, r);
    let v = coppercraft_drc::check(&b);
    assert!(v.iter().all(|v| unfinished(v)), "{v:?}");
}

#[test]
fn shove_moves_one_track() {
    let mut b = board();
    // Net B runs along y = 10.3 between two pads at y = 13: in the way of a straight A route.
    pad(&mut b, 1, p(10.0, 13.0), 1.0);
    pad(&mut b, 1, p(20.0, 13.0), 1.0);
    let ids = track(&mut b, 1, &[p(10.0, 13.0), p(10.0, 11.0), p(10.7, 10.3), p(19.3, 10.3), p(20.0, 11.0), p(20.0, 13.0)]);
    let mut r = route(&b, Mode::Shove);
    let prop = r.move_to(p(25.0, 10.0));
    assert!(prop.reached);
    assert_eq!(prop.tracks.len(), 1, "the head stays straight: {:?}", prop.tracks);
    assert_eq!(prop.moved.len(), 1, "{:?}", prop.moved);
    let Moved::Line { ids: moved, path, .. } = &prop.moved[0] else { panic!("{:?}", prop.moved) };
    assert_eq!(moved, &ids);
    assert_eq!(path.first(), Some(&p(10.0, 13.0)));
    assert_eq!(path.last(), Some(&p(20.0, 13.0)));
    let (b, c) = commit(&b, r);
    assert_45(&c);
    assert_clean(&b);
}

#[test]
fn shove_moves_a_via_and_its_track() {
    let mut b = board();
    pad(&mut b, 1, p(15.0, 14.0), 1.0);
    via(&mut b, 1, p(15.0, 10.4));
    track(&mut b, 1, &[p(15.0, 14.0), p(15.0, 10.4)]);
    let mut r = route(&b, Mode::Shove);
    let prop = r.move_to(p(25.0, 10.0));
    assert!(prop.reached);
    assert_eq!(prop.tracks.len(), 1, "{:?}", prop.tracks);
    assert!(prop.moved.iter().any(|m| matches!(m, Moved::Via { .. })), "{:?}", prop.moved);
    let (b, _) = commit(&b, r);
    assert_clean(&b);
}

/// A blind via moves only the lines that end on it on the layers it reaches.
#[test]
fn a_shoved_via_leaves_tracks_on_layers_it_does_not_reach() {
    let mut b = planes(board(), false);
    pad(&mut b, 1, p(15.0, 14.0), 1.0);
    via_between(&mut b, 1, p(15.0, 10.4), Layer::Copper(0), Layer::Copper(1));
    track(&mut b, 1, &[p(15.0, 14.0), p(15.0, 10.4)]);
    let below = track_on(&mut b, 1, Layer::Copper(3), &[p(15.0, 14.0), p(15.0, 10.4)])[0];
    let mut r = route(&b, Mode::Shove);
    let prop = r.move_to(p(25.0, 10.0));
    assert!(prop.reached);
    assert!(prop.moved.iter().any(|m| matches!(m, Moved::Via { .. })), "{:?}", prop.moved);
    assert!(!prop.moved.iter().any(|m| matches!(m, Moved::Line { ids, .. } if ids.contains(&below))), "the track below followed the blind via: {:?}", prop.moved);
}

/// A blind via does not split a track line on a layer it does not reach.
#[test]
fn a_blind_via_does_not_split_a_line_on_another_layer() {
    let mut b = planes(board(), false);
    via_between(&mut b, 1, p(15.0, 10.3), Layer::Copper(0), Layer::Copper(1));
    let ids = track_on(&mut b, 1, Layer::Copper(3), &[p(10.0, 10.3), p(15.0, 10.3), p(20.0, 10.3)]);
    let (i, j) = (b.items.iter().position(|it| it.id == ids[0]).unwrap(), b.items.iter().position(|it| it.id == ids[1]).unwrap());
    let r = InteractiveRoute::start(&b, Start::Point(p(5.0, 10.0)), Some(Layer::Copper(3)), Options::default()).expect("start");
    let (items, pts) = r.line(i);
    assert_eq!(items, vec![i, j]);
    assert_eq!(pts, vec![p(10.0, 10.3), p(15.0, 10.3), p(20.0, 10.3)]);
}

/// A via pushed aside does not land on a hole of its own net, whose copper it may touch.
#[test]
fn a_shoved_via_keeps_clear_of_a_hole_of_its_own_net() {
    let mut b = board();
    pad(&mut b, 1, p(15.0, 14.0), 1.0);
    let v = via(&mut b, 1, p(15.0, 10.4));
    track(&mut b, 1, &[p(15.0, 14.0), p(15.0, 10.4)]);
    let hole = pad(&mut b, 1, p(15.4, 11.0), 0.5);
    let i = b.items.iter().position(|i| i.id == hole).unwrap();
    if let Kind::Pad(pad) = &mut b.items[i].kind {
        (pad.layer, pad.hole) = (Layer::MultiLayer, Some(pcb::Hole { diameter: mm(0.4), slot: None, plated: true }));
    }
    let mut r = route(&b, Mode::Shove);
    let prop = r.move_to(p(25.0, 10.0));
    assert!(prop.reached);
    assert!(prop.moved.iter().any(|m| matches!(m, Moved::Via { id, .. } if *id == v)), "{:?}", prop.moved);
    let (b, _) = commit(&b, r);
    let holes: Vec<String> = coppercraft_drc::check(&b).into_iter().filter(|v| v.kind == coppercraft_drc::Kind::HoleToHole).map(|v| v.message).collect();
    assert!(holes.is_empty(), "{holes:#?}");
}

#[test]
fn pads_are_not_shoved() {
    let mut b = board();
    pad(&mut b, 1, p(15.0, 10.0), 2.0);
    let mut r = route(&b, Mode::Shove);
    let prop = r.move_to(p(25.0, 10.0));
    assert!(prop.reached && prop.moved.is_empty());
    let (b, _) = commit(&b, r);
    assert_clean(&b);
}

#[test]
fn board_edge_keeps_its_clearance() {
    let b = board();
    let mut r = route(&b, Mode::Walkaround);
    // The cursor is closer to the edge than BoardOutlineClearance allows.
    let prop = r.move_to(p(5.0, 19.9));
    assert!(!prop.reached);
    assert!(prop.end.y <= mm(20.0 - 0.3 - 0.125) + 2, "end {:?}", prop.end);
    let (b, _) = commit(&b, r);
    assert!(coppercraft_drc::check(&b).iter().all(|v| unfinished(v)));
}

#[test]
fn switch_layer_places_a_via_and_continues_on_bottom() {
    let mut b = board();
    // The second A pad is a through pad, so the bottom layer can reach it.
    if let Kind::Pad(pd) = &mut b.items[1].kind {
        pd.layer = Layer::MultiLayer;
        pd.hole = Some(pcb::Hole { diameter: mm(0.5), slot: None, plated: true });
    }
    let mut r = route(&b, Mode::Walkaround);
    r.move_to(p(12.0, 10.0));
    let v = r.switch_layer().expect("via");
    assert_eq!(v.at, p(12.0, 10.0));
    assert_eq!(r.layer(), Layer::Copper(1));
    let prop = r.move_to(p(25.0, 10.0));
    assert!(prop.reached);
    let (b, c) = commit(&b, r);
    assert_eq!(c.vias.len(), 1);
    assert!(c.tracks.iter().any(|t| t.layer == Layer::Copper(1)));
    assert_clean(&b);
}

#[test]
fn a_layer_change_on_a_vias_copper_reuses_it() {
    let mut b = board();
    if let Kind::Pad(pd) = &mut b.items[1].kind {
        pd.layer = Layer::MultiLayer;
        pd.hole = Some(pcb::Hole { diameter: mm(0.5), slot: None, plated: true });
    }
    via(&mut b, 0, p(12.0, 10.0));
    let mut r = route(&b, Mode::Walkaround);
    let prop = r.move_to(p(12.2, 10.0));
    assert!(prop.reached, "{prop:?}");
    let v = r.switch_layer().expect("the existing via leads to the bottom");
    assert_eq!(v.at, p(12.2, 10.0));
    assert_eq!(r.layer(), Layer::Copper(1));
    assert!(r.move_to(p(25.0, 10.0)).reached);
    let (b, c) = commit(&b, r);
    assert!(c.vias.is_empty(), "no second via on the first: {:?}", c.vias);
    assert_clean(&b);
}

#[test]
fn each_layer_keeps_the_width_its_rule_gives() {
    use coppercraft_model::rules::values::{LayerWidths, RuleValues, Width, WidthLimits};
    use coppercraft_model::rules::{Length, Rule, RuleKind};
    let mut b = board();
    if let Kind::Pad(pd) = &mut b.items[1].kind {
        pd.layer = Layer::MultiLayer;
        pd.hole = Some(pcb::Hole { diameter: mm(0.5), slot: None, plated: true });
    }
    for r in b.rules.iter_mut().filter(|r| r.kind() == RuleKind::Width) {
        r.set_scope1("OnLayer('Top Layer')");
    }
    let mut bottom = Rule::new(RuleKind::Width, "Bottom width", 2);
    bottom.set_scope1("OnLayer('Bottom Layer')");
    let w = Some(Length(mm(0.5)));
    let limits = LayerWidths { min: w, preferred: w, max: w };
    bottom.set_values(&RuleValues::Width(Width { limits: WidthLimits { min: w, preferred: w, max: w, ..Default::default() }, layers: vec![("BOTTOMLAYER".into(), limits)] }));
    b.rules.push(bottom);
    let mut r = route(&b, Mode::Walkaround);
    r.move_to(p(12.0, 10.0));
    r.switch_layer().expect("via");
    r.move_to(p(25.0, 10.0));
    let (_, c) = commit(&b, r);
    for t in &c.tracks {
        assert_eq!(t.width, if t.layer == Layer::Copper(0) { mm(0.25) } else { mm(0.5) }, "{t:?}");
    }
}

#[test]
fn commit_removes_needless_corners() {
    let b = board();
    let mut r = route(&b, Mode::Walkaround);
    for q in [p(8.0, 12.0), p(12.0, 8.0), p(18.0, 12.0)] {
        r.move_to(q);
        r.fix();
    }
    r.move_to(p(25.0, 10.0));
    assert!(r.proposal().tracks.len() > 3);
    let (b, c) = commit(&b, r);
    assert_eq!(c.tracks.len(), 1, "{:?}", c.tracks);
    assert_clean(&b);
}

#[test]
fn arc45_rounds_corners_and_stays_clean() {
    let mut b = board();
    pad(&mut b, 1, p(15.0, 10.0), 2.0);
    let mut r = InteractiveRoute::start(&b, Start::Point(p(5.0, 10.0)), None, Options { corner: Corner::Arc45, ..Default::default() }).unwrap();
    let prop = r.move_to(p(25.0, 10.0));
    assert!(prop.reached && !prop.arcs.is_empty(), "{prop:?}");
    let (b, _) = commit(&b, r);
    assert_clean(&b);
}

#[test]
fn ninety_degree_corners() {
    let mut b = board();
    pad(&mut b, 1, p(15.0, 10.0), 2.0);
    let mut r = InteractiveRoute::start(&b, Start::Point(p(5.0, 10.0)), None, Options { corner: Corner::D90, ..Default::default() }).unwrap();
    assert!(r.move_to(p(25.0, 10.0)).reached);
    let (b, c) = commit(&b, r);
    assert!(c.tracks.iter().all(|t| t.a.x == t.b.x || t.a.y == t.b.y), "{:?}", c.tracks);
    assert_clean(&b);
}

/// 200 tracks of other nets in a comb, too tight to pass between; every mode replays the same
/// moves with the same previews and commits with only unfinished-route DRC findings. Counted route
/// work is bounded per move, so a busy CI cannot fail it and a search slowdown still does.
#[test]
fn move_to_is_fast_on_a_200_track_board() {
    let mut b = board();
    b.outline.clear();
    for i in 0..200 {
        let x = 6.0 + (i % 40) as f64 * 0.45;
        let y0 = 1.0 + (i / 40) as f64 * 3.6;
        track(&mut b, 1 + (i % 2) as u32, &[p(x, y0), p(x, y0 + 3.0)]);
    }
    let timing = std::env::var_os("COPPERCRAFT_TIMING").is_some_and(|v| !v.is_empty() && v != "0");
    const N: u64 = 20;
    for (mode, limit) in [(Mode::Walkaround, 35_000), (Mode::Shove, 48_000), (Mode::Stop, 130)] {
        let replay = |timed: bool| {
            let mut r = route(&b, mode);
            let mut previews = vec![r.move_to(p(25.0, 30.0))];
            WORK.with(|c| c.set(0));
            let t = timed.then(std::time::Instant::now);
            for k in 0..N {
                previews.push(r.move_to(p(20.0 + k as f64 * 0.5, 12.0 + k as f64 * 0.9)));
            }
            let work = WORK.with(|c| c.get());
            let each = t.map(|t| t.elapsed() / N as u32);
            (r, previews, each, work)
        };
        let (r, previews, each, work) = replay(timing);
        if let Some(each) = each {
            eprintln!("{mode:?} move_to on 200 tracks: {each:?}");
        }
        eprintln!("{mode:?} move_to on 200 tracks: {work} units of work, limit {}", limit * N);
        assert!(work <= limit * N, "{mode:?} move_to on 200 tracks did {work} units of work, limit {}", limit * N);
        for prop in &previews {
            assert_eq!(prop.net, Some(NetId(0)), "{mode:?}: {prop:?}");
            assert_eq!(prop.layer, Layer::Copper(0), "{mode:?}: {prop:?}");
            assert!(prop.vias.is_empty(), "{mode:?}: {:?}", prop.vias);
            for t in &prop.tracks {
                let d = t.b - t.a;
                assert!(d.x == 0 || d.y == 0 || d.x.abs() == d.y.abs(), "{mode:?}: segment {:?} -> {:?} is not at 45 degrees", t.a, t.b);
            }
            for id in prop.moved.iter().flat_map(|m| m.ids()) {
                assert!(b.items.iter().any(|i| i.id == id && i.net != Some(NetId(0))), "{mode:?}: moved {id:?} outside the other nets");
            }
        }
        let (again, same_previews, _, same_work) = replay(false);
        assert_eq!(previews, same_previews, "{mode:?} previews changed between identical runs");
        assert_eq!(work, same_work, "{mode:?} counted work changed between identical runs");
        let (out, c) = commit(&b, r);
        let (_, same_c) = commit(&b, again);
        assert_eq!(c, same_c, "{mode:?} committed changes changed between identical runs");
        assert_45(&c);
        assert!(coppercraft_drc::check(&out).iter().all(|v| unfinished(v)), "{mode:?}");
    }
}

/// What an unfinished route leaves: an unrouted net and track ends that reach nothing.
fn unfinished(v: &coppercraft_drc::Violation) -> bool {
    matches!(v.kind, coppercraft_drc::Kind::Unrouted | coppercraft_drc::Kind::NetAntenna)
}

fn square(c: Point, half: f64) -> Vec<Point> {
    let h = mm(half);
    vec![c + pt(-h, -h), c + pt(h, -h), c + pt(h, h), c + pt(-h, h)]
}

#[test]
fn keepouts_are_obstacles() {
    let mut b = board();
    let id = Id(next_id(&b));
    let polygon = coppercraft_geom::Polygon { outline: square(p(15.0, 10.0), 1.5), holes: vec![] };
    b.items.push(Item { id, origin: None, net: None, kind: Kind::Region { layer: Layer::KeepOut, polygon, kind: coppercraft_model::pcb::RegionKind::KeepOut } }.into());
    let mut stop = route(&b, Mode::Stop);
    let prop = stop.move_to(p(25.0, 10.0));
    assert!(!prop.reached && prop.blocked == vec![ItemRef::Item(id)], "{prop:?}");
    let mut r = route(&b, Mode::Walkaround);
    assert!(r.move_to(p(25.0, 10.0)).reached);
    let (b, c) = commit(&b, r);
    assert!(c.tracks.len() >= 3);
    assert_clean(&b);
}

/// A hole in a keepout region is open, as it is for the rule check and the pours.
#[test]
fn keepout_region_holes_let_tracks_through() {
    let mut b = board();
    let id = Id(next_id(&b));
    let polygon = coppercraft_geom::Polygon { outline: square(p(15.0, 10.0), 4.0), holes: vec![square(p(15.0, 10.0), 2.0)] };
    b.items.push(Item { id, origin: None, net: None, kind: Kind::Region { layer: Layer::Copper(0), polygon, kind: coppercraft_model::pcb::RegionKind::KeepOut } }.into());
    let mut r = InteractiveRoute::start(&b, Start::Point(p(14.0, 10.0)), None, Options { mode: Mode::Stop, ..Default::default() }).expect("start");
    let prop = r.move_to(p(16.0, 10.0));
    assert!(prop.reached && prop.tracks.len() == 1, "{prop:?}");
}

/// A keepout region on a net lets that net's own tracks through.
#[test]
fn a_keepout_region_on_a_net_lets_that_net_through() {
    let mut b = board();
    b.items.push(Item { id: Id(next_id(&b)), origin: None, net: Some(NetId(0)), kind: Kind::Region { layer: Layer::Copper(0), polygon: coppercraft_geom::Polygon::new(square(p(15.0, 10.0), 1.5)), kind: coppercraft_model::pcb::RegionKind::KeepOut } }.into());
    let mut r = route(&b, Mode::Stop);
    let prop = r.move_to(p(25.0, 10.0));
    assert!(prop.reached && prop.tracks.len() == 1, "{prop:?}");
    let mut other = board();
    other.items.push(Item { id: Id(next_id(&other)), origin: None, net: Some(NetId(1)), kind: Kind::Region { layer: Layer::Copper(0), polygon: coppercraft_geom::Polygon::new(square(p(15.0, 10.0), 1.5)), kind: coppercraft_model::pcb::RegionKind::KeepOut } }.into());
    let prop = route(&other, Mode::Stop).move_to(p(25.0, 10.0));
    assert!(!prop.reached, "{prop:?}");
}

/// A keepout for some kinds of object only keeps those kinds out.
#[test]
fn keepout_restrictions_keep_tracks_and_vias_out() {
    use coppercraft_model::pcb::{KeepOutKinds, KeptOut};
    let region = |layer, at| Kind::Region { layer, polygon: coppercraft_geom::Polygon::new(square(at, 1.5)), kind: coppercraft_model::pcb::RegionKind::KeepOut };
    let mut b = board();
    let id = Id(next_id(&b));
    b.items.push(Item { id, origin: None, net: None, kind: region(Layer::Copper(0), p(15.0, 10.0)) }.into());
    b.keepout_kinds = vec![KeepOutKinds { id, kinds: vec![KeptOut::Track], owner: coppercraft_model::pcb::KeepOutOwner::Board }];
    let prop = route(&b, Mode::Stop).move_to(p(25.0, 10.0));
    assert!(!prop.reached && prop.blocked == vec![ItemRef::Item(id)], "{prop:?}");
    b.keepout_kinds[0].kinds = vec![KeptOut::Via];
    let mut r = route(&b, Mode::Stop);
    let prop = r.move_to(p(25.0, 10.0));
    assert!(prop.reached && prop.tracks.len() == 1, "{prop:?}");
    b.keepout_kinds[0].kinds = vec![KeptOut::Copper];
    let prop = route(&b, Mode::Stop).move_to(p(25.0, 10.0));
    assert!(prop.reached && prop.tracks.len() == 1, "a keepout for pours lets tracks through: {prop:?}");
    b.keepout_kinds.clear();
    let prop = route(&b, Mode::Stop).move_to(p(25.0, 10.0));
    assert!(!prop.reached && prop.blocked == vec![ItemRef::Item(id)], "a keepout for everything blocks tracks: {prop:?}");
    let mut b = board();
    let id = Id(next_id(&b));
    b.items.push(Item { id, origin: None, net: None, kind: region(Layer::Copper(1), p(12.0, 10.0)) }.into());
    b.keepout_kinds = vec![KeepOutKinds { id, kinds: vec![KeptOut::Via], owner: coppercraft_model::pcb::KeepOutOwner::Board }];
    let mut r = route(&b, Mode::Stop);
    r.move_to(p(12.0, 10.0));
    assert!(r.switch_layer().unwrap_err().contains("no room for a via"), "a via is kept out");
    b.keepout_kinds[0].kinds = vec![KeptOut::Track];
    let mut r = route(&b, Mode::Stop);
    r.move_to(p(12.0, 10.0));
    assert!(r.switch_layer().is_ok(), "a track restriction leaves vias alone");
    b.keepout_kinds[0].kinds = vec![KeptOut::Copper];
    let mut r = route(&b, Mode::Stop);
    r.move_to(p(12.0, 10.0));
    assert!(r.switch_layer().is_ok(), "a pour restriction leaves vias alone");
    b.keepout_kinds.clear();
    let mut r = route(&b, Mode::Stop);
    r.move_to(p(12.0, 10.0));
    assert_eq!(r.switch_layer().unwrap_err(), "no room for a via here: too close to a keepout");
}

/// A placed footprint keeps its library's item ids, which a board keepout may also have.
#[test]
fn a_footprint_keepout_does_not_take_the_kinds_of_a_board_keepout_with_its_id() {
    use coppercraft_model::pcb::{Component, Footprint, KeepOutKinds, KeptOut};
    let keepout = |id, at| Item { id, origin: None, net: None, kind: Kind::Region { layer: Layer::Copper(0), polygon: coppercraft_geom::Polygon::new(square(at, 1.5)), kind: coppercraft_model::pcb::RegionKind::KeepOut } };
    let mut b = board();
    let id = Id(next_id(&b));
    b.items.push(keepout(id, p(15.0, 3.0)).into());
    b.keepout_kinds = vec![KeepOutKinds { id, kinds: vec![KeptOut::Via], owner: coppercraft_model::pcb::KeepOutOwner::Board }];
    let footprint = Footprint { items: vec![keepout(id, p(15.0, 10.0))], ..Default::default() };
    b.components.push(Component { id: Id(id.0 + 1), origin: None, designator: "U1".into(), placement: Default::default(), footprint, params: vec![], unique_id: String::new(), locked: false, part: String::new() }.into());
    let prop = route(&b, Mode::Stop).move_to(p(25.0, 10.0));
    assert!(!prop.reached && prop.blocked == vec![ItemRef::Part { designator: "U1".into(), id }], "{prop:?}");
    // The other way round: the board's keeps everything out, and the part's only vias.
    b.keepout_kinds[0].owner = coppercraft_model::pcb::KeepOutOwner::Component(Id(id.0 + 1));
    b.items.pop();
    b.items.push(keepout(id, p(15.0, 10.0)).into());
    let prop = route(&b, Mode::Stop).move_to(p(25.0, 10.0));
    assert!(!prop.reached && prop.blocked == vec![ItemRef::Item(id)], "{prop:?}");
}

/// Everything drawn on the KeepOut layer keeps tracks as far off as the rule check asks.
#[test]
fn shapes_on_the_keepout_layer_are_obstacles() {
    let layer = Layer::KeepOut;
    let region = |kind| Kind::Region { layer, polygon: coppercraft_geom::Polygon::new(square(p(15.0, 10.0), 1.5)), kind };
    let arc = coppercraft_geom::Arc { centre: p(15.0, 10.0), radius: mm(1.0), start: 0.0, sweep: 360.0 };
    use coppercraft_model::pcb::RegionKind;
    let shapes = [Kind::Track { layer, a: p(15.0, 8.0), b: p(15.0, 12.0), width: mm(0.1) }, Kind::Arc { layer, arc, width: mm(0.1) }, Kind::Fill { layer, a: p(14.0, 9.0), b: p(16.0, 11.0), angle: 0.0 }, region(RegionKind::Copper), region(RegionKind::Cutout)];
    for kind in shapes {
        let mut b = board();
        let id = Id(next_id(&b));
        b.items.push(Item { id, origin: None, net: None, kind }.into());
        let what = b.items.last().unwrap().kind.clone();
        let prop = route(&b, Mode::Stop).move_to(p(25.0, 10.0));
        assert!(!prop.reached && prop.blocked == vec![ItemRef::Item(id)], "{what:?}: {prop:?}");
        for mode in [Mode::Walkaround, Mode::Shove] {
            let mut r = route(&b, mode);
            assert!(r.move_to(p(25.0, 10.0)).reached, "{what:?}");
            let (b, c) = commit(&b, r);
            assert!(c.tracks.len() >= 3, "{what:?}");
            assert_clean(&b);
        }
        // What the rule check lets in may go straight through: the shape's own net, a rule with no
        // gap to it, and, for now, any track when it is for some kinds of object only.
        let straight = |b: &Board| {
            let mut r = route(b, Mode::Walkaround);
            r.move_to(p(25.0, 10.0)).reached && commit(b, r).1.tracks.len() == 1
        };
        let mut own = b.clone();
        own.items.last_mut().unwrap().net = Some(NetId(0));
        assert!(straight(&own), "{what:?}");
        let mut other = b.clone();
        let mut rule = coppercraft_model::rules::Rule::new(coppercraft_model::rules::RuleKind::Clearance, "Over keepouts", 0);
        rule.set_scope1("IsKeepOut");
        rule.set("GAP", "0mm");
        other.rules.push(rule);
        assert!(straight(&other), "{what:?}");
        b.keepout_kinds = vec![coppercraft_model::pcb::KeepOutKinds { id, kinds: vec![coppercraft_model::pcb::KeptOut::Via], owner: coppercraft_model::pcb::KeepOutOwner::Board }];
        assert!(straight(&b), "{what:?}");
    }
}

#[test]
fn stitching_vias_keep_off_lines_on_the_keepout_layer() {
    let mut b = board();
    let id = Id(next_id(&b));
    let area = coppercraft_geom::Polygon::new(square(p(15.0, 10.0), 4.0));
    let pour = |layer| Kind::Pour(coppercraft_model::pcb::Pour { name: "B".into(), layer, outline: area.outline.clone(), net: Some(NetId(1)), order: 0, remove_islands: false, settings: Default::default(), fill: vec![area.clone()].into(), poured: 0 });
    for (i, l) in [Layer::Copper(0), Layer::Copper(1)].into_iter().enumerate() {
        b.items.push(Item { id: Id(id.0 + i as u64), origin: None, net: Some(NetId(1)), kind: pour(l) }.into());
    }
    let vias = |b: &Board| crate::stitch::stitch(b, NetId(1), mm(1.0), ViaSpec { diameter: mm(0.6), hole: mm(0.3) }, None, None).unwrap();
    let on_line = |v: &[Point]| v.iter().filter(|q| (q.x - mm(15.0)).abs() < mm(0.3)).count();
    assert!(on_line(&vias(&b)) > 0);
    b.items.push(Item { id: Id(id.0 + 9), origin: None, net: None, kind: Kind::Track { layer: Layer::KeepOut, a: p(15.0, 5.0), b: p(15.0, 15.0), width: mm(0.1) } }.into());
    let v = vias(&b);
    assert!(on_line(&v) == 0 && !v.is_empty(), "{v:?}");
}

/// A keepout on a layer the stack does not have is on no layer, for the rule check and the pours too.
#[test]
fn a_keepout_on_a_missing_layer_blocks_nothing() {
    let mut b = board();
    let id = Id(next_id(&b));
    let polygon = coppercraft_geom::Polygon::new(square(p(15.0, 10.0), 1.5));
    b.items.push(Item { id, origin: None, net: None, kind: Kind::Region { layer: Layer::Copper(9), polygon, kind: coppercraft_model::pcb::RegionKind::KeepOut } }.into());
    let mut r = InteractiveRoute::start(&b, Start::Point(p(5.0, 10.0)), Some(Layer::Copper(1)), Options { mode: Mode::Stop, ..Default::default() }).expect("start");
    assert!(r.move_to(p(25.0, 10.0)).blocked.is_empty());
}

#[test]
fn board_cutouts_are_obstacles() {
    let mut b = board();
    let sq = square(p(15.0, 10.0), 1.5);
    b.cutouts = vec![(0..4).map(|i| Edge::Line { a: sq[i], b: sq[(i + 1) % 4] }).collect()];
    let mut r = route(&b, Mode::Walkaround);
    assert!(r.move_to(p(25.0, 10.0)).reached);
    let (b, c) = commit(&b, r);
    assert!(c.tracks.len() >= 3);
    assert_clean(&b);
}

#[test]
fn tracks_cut_through_pours_which_repour_around_them() {
    let mut b = board();
    let id = Id(next_id(&b));
    let pour = coppercraft_model::pcb::Pour { name: "B".into(), layer: Layer::Copper(0), outline: square(p(15.0, 10.0), 4.0), net: Some(NetId(1)), order: 0, remove_islands: false, settings: Default::default(), fill: Default::default(), poured: 0 };
    b.items.push(Item { id, origin: None, net: Some(NetId(1)), kind: Kind::Pour(pour) }.into());
    coppercraft_pour::repour_all(&mut b).unwrap();
    let mut r = route(&b, Mode::Walkaround);
    let prop = r.move_to(p(25.0, 10.0));
    assert!(prop.reached && prop.tracks.len() == 1, "a track cuts straight through a pour: {prop:?}");
    let (mut b, _) = commit(&b, r);
    assert_eq!(coppercraft_pour::stale(&b), vec![id]);
    coppercraft_pour::repour_all(&mut b).unwrap();
    assert_clean(&b);
}

#[test]
fn pairs_come_from_net_names() {
    let mut b = board();
    b.nets.extend(["D+", "D-", "USB_P", "USB_N", "TXP", "TXN", "VBUS"].iter().map(|n| Net { name: n.to_string() }));
    let found: Vec<(String, String, String)> = pairs(&b).into_iter().map(|p| (p.name, b.net_name(p.pos).unwrap().into(), b.net_name(p.neg).unwrap().into())).collect();
    let want = [("D", "D+", "D-"), ("USB", "USB_P", "USB_N"), ("TX", "TXP", "TXN")].map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string()));
    assert_eq!(found, want);
    // Starter rules: 10 mil tracks, 10 mil gap, no MatchedLengths.
    let r = pair_rules(&b, &pairs(&b)[0], None);
    assert_eq!((r.width, r.gap, r.tolerance), (mil(10.0), mil(10.0), None));
}

#[test]
fn a_world_of_rules_only_answers_as_the_whole_one_does() {
    use coppercraft_drc::world::World;
    use coppercraft_model::rules::ObjectKind;
    let mut b = board();
    b.nets.extend(["D+", "D-"].iter().map(|n| Net { name: n.to_string() }));
    let net = NetId(b.nets.len() as u32 - 2);
    pad(&mut b, net.0, p(10.0, 13.0), 1.0);
    let (whole, rules) = (World::new(&b), World::rules_only(&b));
    assert!(!whole.objs.is_empty() && rules.objs.is_empty());
    assert_eq!((&whole.layers, whole.rules.len()), (&rules.layers, rules.rules.len()));
    for l in 0..whole.layers.len() {
        let ask = |w: &World| {
            let [a, c] = [Some(net), None].map(|n| w.info(&b, ObjectKind::Track, n, Some(l), None));
            (w.width_on(&a, l), w.clearance(&a, &c), w.width_range(&a), w.preferred_via(&a))
        };
        assert_eq!(ask(&whole), ask(&rules));
    }
}

fn moved_only(moved: Vec<Moved>) -> Proposal {
    Proposal { net: None, tracks: vec![], arcs: vec![], vias: vec![], moved, blocked: vec![], reached: true, end: p(0.0, 0.0), layer: Layer::Copper(0) }
}

/// Items just dragged whole by `d`, with where they were.
fn slid(b: &Board, ids: &[Id], d: Point) -> Vec<Dragged> {
    ids.iter().map(|id| (*id, b.items.iter().find(|i| i.id == *id).and_then(|i| ends(&i.kind)).map(|e| e.map(|q| q - d)))).collect()
}

#[test]
fn push_aside_moves_what_a_dragged_track_now_hits() {
    let mut b = board();
    pad(&mut b, 1, p(10.0, 13.0), 1.0);
    pad(&mut b, 1, p(20.0, 13.0), 1.0);
    let line = track(&mut b, 1, &[p(10.0, 13.0), p(10.0, 11.0), p(10.7, 10.3), p(19.3, 10.3), p(20.0, 11.0), p(20.0, 13.0)]);
    // An A track just dragged to y = 10, too close to the B line.
    let dragged = track(&mut b, 0, &[p(12.0, 10.0), p(18.0, 10.0)]);
    let moved = push_aside(&b, &slid(&b, &dragged, p(0.0, 1.0)), p(0.0, 1.0), false).expect("the B line has room to move");
    assert_eq!(moved.len(), 1, "{moved:?}");
    assert_eq!(moved[0].ids(), line);
    let mut out = b.clone();
    let c = moved_only(moved);
    c.apply(&mut out, &mut (next_id(&b)..).map(Id));
    // The dragged track itself stays put.
    assert!(out.items.iter().any(|i| i.id == dragged[0] && matches!(i.kind, Kind::Track { a, b, .. } if a == p(12.0, 10.0) && b == p(18.0, 10.0))));
    let v = coppercraft_drc::check(&out);
    assert!(v.iter().all(unfinished), "{:#?}", v.iter().map(|v| &v.message).collect::<Vec<_>>());
}

/// The B line's long run after a track dropped right on it (y = 10.3) by a drag along `dir`.
fn overtaken(dir: Point) -> Coord {
    let mut b = board();
    pad(&mut b, 1, p(10.0, 13.0), 1.0);
    pad(&mut b, 1, p(20.0, 13.0), 1.0);
    track(&mut b, 1, &[p(10.0, 13.0), p(10.0, 11.0), p(10.7, 10.3), p(19.3, 10.3), p(20.0, 11.0), p(20.0, 13.0)]);
    let dragged = track(&mut b, 0, &[p(12.0, 10.3), p(18.0, 10.3)]);
    let moved = push_aside(&b, &slid(&b, &dragged, dir), dir, false).expect("the B line has room to move");
    let mut out = b.clone();
    moved_only(moved).apply(&mut out, &mut (next_id(&b)..).map(Id));
    let v = coppercraft_drc::check(&out);
    assert!(v.iter().all(unfinished), "{:#?}", v.iter().map(|v| &v.message).collect::<Vec<_>>());
    // The B segment beside the dragged track (x 12 to 18): its y.
    let beside = out.items.iter().filter(|i| i.net == Some(NetId(1))).find_map(|i| match i.kind {
        Kind::Track { a, b, .. } if a.y == b.y && a.x.min(b.x) <= p(12.0, 0.0).x && a.x.max(b.x) >= p(18.0, 0.0).x => Some(a.y),
        _ => None,
    });
    beside.expect("a B segment runs beside the dragged track")
}

/// Two dragged tracks of different nets push a via the same way whichever order they are listed in.
#[test]
fn push_aside_does_not_depend_on_the_order_of_its_tracks() {
    let mut b = board();
    let a = track(&mut b, 0, &[p(10.0, 10.0), p(20.0, 10.0)])[0];
    let other = track(&mut b, 1, &[p(10.0, 19.0), p(20.0, 19.0)])[0];
    via(&mut b, 2, p(15.0, 10.35));
    let pushed = |ids: &[Id]| push_aside(&b, &slid(&b, ids, Point::ZERO), Point::ZERO, false).expect("the via has room to move");
    assert_eq!(pushed(&[a, other]), pushed(&[other, a]));
}

#[test]
fn push_aside_pushes_ahead_of_the_drag() {
    // Dragged up past the B line: it goes above, not back below where the track came from.
    assert!(overtaken(p(0.0, 2.3)) > p(0.0, 10.3).y);
    // Dragged down onto it: it goes below.
    assert!(overtaken(p(0.0, -1.7)) < p(0.0, 10.3).y);
}

#[test]
fn push_aside_refuses_a_pad_in_the_way() {
    let mut b = board();
    let blocker = pad(&mut b, 1, p(15.0, 12.0), 1.0);
    let dragged = track(&mut b, 0, &[p(12.0, 12.0), p(18.0, 12.0)]);
    assert_eq!(push_aside(&b, &slid(&b, &dragged, p(0.0, 1.0)), p(0.0, 1.0), false), Err(Some(ItemRef::Item(blocker))));
}

/// Space while routing: the bend of an off-diagonal head moves to the other end, in every mode,
/// and the committed route keeps it.
#[test]
fn flip_corner_mirrors_the_bend_and_commit_keeps_it() {
    let b = board();
    for mode in [Mode::Walkaround, Mode::Shove, Mode::Stop, Mode::Ignore] {
        let mut r = route(&b, mode);
        let bends = |prop: &Proposal| prop.tracks.iter().skip(1).map(|t| t.a).collect::<Vec<_>>();
        assert_eq!(bends(&r.move_to(p(15.0, 14.0))), vec![p(9.0, 14.0)], "{mode:?}");
        r.flip_corner();
        assert_eq!(bends(&r.move_to(p(15.0, 14.0))), vec![p(11.0, 10.0)], "{mode:?} flipped");
        let (out, c) = commit(&b, r);
        assert_eq!(c.tracks.iter().skip(1).map(|t| t.a).collect::<Vec<_>>(), vec![p(11.0, 10.0)], "{mode:?} committed");
        // It ends in open board: only the unfinished-route checks may complain.
        assert!(coppercraft_drc::check(&out).iter().all(unfinished), "{mode:?}");
    }
}

#[test]
fn arc90_rounds_square_corners() {
    let b = board();
    let mut r = InteractiveRoute::start(&b, Start::Point(p(5.0, 10.0)), None, Options { corner: Corner::Arc90, ..Default::default() }).unwrap();
    let prop = r.move_to(p(15.0, 14.0));
    assert_eq!(prop.arcs.len(), 1, "{prop:?}");
    assert!(prop.tracks.iter().all(|t| t.a.x == t.b.x || t.a.y == t.b.y), "{:?}", prop.tracks);
}

#[test]
fn a_corner_with_no_room_for_its_arc_stays_a_corner() {
    let mut b = board();
    // In the inside of the bend: clear of the corner, but not of its arc.
    pad(&mut b, 1, p(14.2, 10.8), 0.5);
    let mut r = InteractiveRoute::start(&b, Start::Point(p(5.0, 10.0)), None, Options { corner: Corner::Arc90, arc_radius: Some(mm(3.0)), ..Default::default() }).unwrap();
    let prop = r.move_to(p(15.0, 14.0));
    assert!(prop.reached && prop.arcs.is_empty(), "{prop:?}");
    assert!(prop.tracks.len() == 2 && prop.tracks.iter().all(|t| t.a.x == t.b.x || t.a.y == t.b.y), "{:?}", prop.tracks);
}

#[test]
fn a_via_that_holds_more_than_its_line_ends_is_not_shoved() {
    let bottom = |b: &mut Board, kind: Kind| {
        let id = Id(next_id(b));
        b.items.push(Item { id, origin: None, net: Some(NetId(1)), kind }.into());
    };
    for what in ["a pad under it", "an end off its centre", "a fill under it", "an arc on it"] {
        let mut b = board();
        pad(&mut b, 1, p(15.0, 14.0), 1.0);
        via(&mut b, 1, p(15.0, 10.4));
        track(&mut b, 1, &[p(15.0, 14.0), p(15.0, 10.4)]);
        match what {
            // On the bottom, so only the via is in the head's way.
            "a pad under it" => bottom(&mut b, Kind::Pad(Pad { name: "1".into(), at: p(15.0, 10.5), angle: 0.0, layer: Layer::Copper(1), shape: PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(1)) })),
            "an end off its centre" => bottom(&mut b, Kind::Track { layer: Layer::Copper(1), a: p(15.15, 10.5), b: p(18.0, 10.5), width: mm(0.25) }),
            "a fill under it" => bottom(&mut b, Kind::Fill { layer: Layer::Copper(1), a: p(14.5, 10.2), b: p(18.0, 12.0), angle: 0.0 }),
            _ => bottom(&mut b, Kind::Arc { layer: Layer::Copper(1), arc: coppercraft_geom::Arc { centre: p(17.0, 10.4), radius: mm(2.0), start: 180.0, sweep: -90.0 }, width: mm(0.25) }),
        }
        let mut r = route(&b, Mode::Shove);
        let prop = r.move_to(p(25.0, 10.0));
        assert!(!prop.moved.iter().any(|m| matches!(m, Moved::Via { .. })), "{what}: {:?}", prop.moved);
    }
}

#[test]
fn a_free_pad_ends_a_pushed_line() {
    let mut b = board();
    pad(&mut b, 1, p(10.0, 13.0), 1.0);
    pad(&mut b, 1, p(20.0, 13.0), 1.0);
    let ids = track(&mut b, 1, &[p(10.0, 13.0), p(10.0, 11.5), p(10.0, 11.0), p(10.7, 10.3), p(19.3, 10.3), p(20.0, 11.0), p(20.0, 13.0)]);
    // A test point of the same net on the line, as a free board pad.
    pad(&mut b, 1, p(10.0, 11.5), 0.6);
    let mut r = route(&b, Mode::Shove);
    let prop = r.move_to(p(25.0, 10.0));
    let [Moved::Line { ids: moved, path, .. }] = prop.moved.as_slice() else { panic!("{:?}", prop.moved) };
    assert_eq!(moved, &ids[1..], "the piece before the pad is not part of the pushed line");
    assert_eq!(path.first(), Some(&p(10.0, 11.5)));
}

#[test]
fn a_line_with_copper_joined_between_its_ends_is_not_shoved() {
    let line = [p(10.0, 13.0), p(10.0, 11.0), p(10.7, 10.3), p(19.3, 10.3), p(20.0, 11.0), p(20.0, 13.0)];
    for (what, from, to, width, x, dir) in [("a branch at its middle", p(15.0, 10.3), p(15.0, 12.0), 0.25, 14.0, -1.0), ("a thinner branch at a corner", line[3], p(19.3, 8.5), 0.1, 19.0, -1.0)] {
        let mut b = board();
        pad(&mut b, 1, line[0], 1.0);
        pad(&mut b, 1, line[5], 1.0);
        track(&mut b, 1, &line);
        let id = Id(next_id(&b));
        b.items.push(Item { id, origin: None, net: Some(NetId(1)), kind: Kind::Track { layer: Layer::Copper(0), a: from, b: to, width: mm(width) } }.into());
        // A track dropped on the line, clear of the branch.
        let y = if x > 18.0 { 10.45 } else { 10.3 };
        let dragged = track(&mut b, 0, &[p(12.0, y), p(x, y)]);
        let moved = push_aside(&b, &slid(&b, &dragged, p(0.0, dir)), p(0.0, dir), false);
        assert!(moved.is_err(), "{what}: {moved:?}");
    }
}

#[test]
fn a_via_line_with_a_branch_at_its_middle_stays_put() {
    let mut b = board();
    pad(&mut b, 1, p(19.0, 10.4), 1.0);
    via(&mut b, 1, p(15.0, 10.4));
    track(&mut b, 1, &[p(19.0, 10.4), p(15.0, 10.4)]);
    track(&mut b, 1, &[p(17.0, 10.4), p(17.0, 12.0)]);
    let mut r = route(&b, Mode::Shove);
    let prop = r.move_to(p(15.5, 10.0));
    assert!(!prop.moved.iter().any(|m| matches!(m, Moved::Via { .. })), "{:?}", prop.moved);
}

/// Six copper layers whose second, third and fifth are planes: as an import lists them, and as a
/// board made here does, where a plane is a numbered copper layer of kind plane.
pub(crate) fn planes(mut b: Board, imported: bool) -> Board {
    use pcb::{LayerStack, StackKind, StackLayer};
    let row = |i: u8| {
        let plane = [1, 2, 4].iter().position(|p| *p == i);
        let layer = if let (true, Some(k)) = (imported, plane) { Layer::Plane(k as u8) } else { Layer::Copper(i) };
        StackLayer { layer: Some(layer), name: format!("L{}", i + 1), kind: if plane.is_some() { StackKind::Plane } else { StackKind::Signal }, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None }
    };
    b.stack = LayerStack { layers: (0..6).map(row).collect() };
    b
}

/// Altium does not route on internal planes: the next layer passes them by, and one that is asked
/// for is refused with what to do (#839).
#[test]
fn a_route_never_goes_on_an_internal_plane() {
    for imported in [true, false] {
        let b = planes(board(), imported);
        let mut r = route(&b, Mode::Walkaround);
        for (x, to) in [(8.0, 3), (12.0, 5), (16.0, 0)] {
            r.move_to(p(x, 10.0));
            r.switch_layer().expect("via");
            assert_eq!(r.layer(), Layer::Copper(to), "imported {imported}");
        }
        r.move_to(p(20.0, 10.0));
        for i in [1, 2, 4] {
            let why = r.switch_to(Layer::Copper(i)).unwrap_err();
            assert!(why.contains(&format!("L{} is an internal plane", i + 1)), "{why}");
            let why = InteractiveRoute::start(&b, Start::Point(p(5.0, 15.0)), Some(Layer::Copper(i)), Options::default()).err().unwrap_or_default();
            assert!(why.contains(&format!("L{} is an internal plane", i + 1)), "imported {imported}: {why}");
        }
        assert_eq!((r.layer(), r.proposal().vias.len()), (Layer::Copper(0), 3));
    }
}

/// A single track's corner is an arc, and the commit is the copper last shown.
fn rounds_a_track_corner(mode: Mode) {
    let b = board();
    let mut r = InteractiveRoute::start(&b, Start::Point(p(5.0, 10.0)), None, Options { corner: Corner::Arc45, mode, ..Default::default() }).unwrap();
    let shown = r.move_to(p(15.0, 14.0));
    assert!(shown.reached && !shown.arcs.is_empty(), "{mode:?}: {shown:?}");
    let laid = r.commit();
    assert_eq!((laid.tracks, laid.arcs), (shown.tracks, shown.arcs));
}

#[test]
fn walkaround_rounds_a_tracks_corner() {
    rounds_a_track_corner(Mode::Walkaround);
}

#[test]
fn shove_rounds_a_tracks_corner() {
    rounds_a_track_corner(Mode::Shove);
}

#[test]
fn hug_push_rounds_a_tracks_corner() {
    rounds_a_track_corner(Mode::HugPush);
}

#[test]
fn stop_rounds_a_tracks_corner() {
    rounds_a_track_corner(Mode::Stop);
}

#[test]
fn ignore_rounds_a_tracks_corner() {
    rounds_a_track_corner(Mode::Ignore);
}

mod straight_on;
