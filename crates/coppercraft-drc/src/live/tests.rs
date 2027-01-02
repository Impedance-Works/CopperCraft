use super::*;
use coppercraft_geom::{mm, pt};
use serde_json::json;

/// A small repeatable generator, so a failure names a seed that fails again.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }

    /// A point on a coarse grid, so that copper often meets.
    fn point(&mut self) -> coppercraft_geom::Point {
        pt(mm(self.below(16) as f64 * 0.5), mm(self.below(16) as f64 * 0.5))
    }
}

const NETS: usize = 5;

fn item(r: &mut Rng, id: u64) -> Item {
    let net = (r.below(8) != 0).then(|| NetId(r.below(NETS) as u32));
    let (a, layer) = (r.point(), Layer::Copper(r.below(2) as u8));
    let kind = match r.below(8) {
        0..=2 => {
            let through = r.below(3) == 0;
            let hole = through.then(|| Hole { diameter: mm(0.3), slot: None, plated: r.below(4) != 0 });
            let layer = if through { Layer::MultiLayer } else { layer };
            pcb::Kind::Pad(Pad { name: "1".into(), at: a, angle: 0.0, layer, shape: PadShape::Round, size: pt(mm(0.6), mm(0.6)), bottom: None, mid: None, expansion: Default::default(), hole, net })
        }
        3..=5 => pcb::Kind::Track { layer, a, b: a + pt(mm(r.below(5) as f64 * 0.5 - 1.0), mm(r.below(5) as f64 * 0.5 - 1.0)), width: mm(0.2) },
        6 => pcb::Kind::Via(pcb::Via { at: a, diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }),
        _ if r.below(3) == 0 => {
            let square = |at: coppercraft_geom::Point| {
                let side = mm(2.0);
                vec![at, at + pt(side, 0), at + pt(side, side), at + pt(0, side)]
            };
            let fill = vec![Polygon::new(square(a)), Polygon::new(square(a + pt(mm(3.0), 0)))];
            let mut outline = square(a);
            (outline[1].x, outline[2].x) = (a.x + mm(5.0), a.x + mm(5.0));
            pcb::Kind::Pour(pcb::Pour { name: format!("P{id}"), layer, outline, net, order: 0, remove_islands: false, settings: Default::default(), fill: fill.into(), poured: 0 })
        }
        _ if r.below(2) == 0 => pcb::Kind::Arc { layer, arc: coppercraft_geom::Arc { centre: a, radius: mm(0.5), start: 90.0 * r.below(4) as f64, sweep: 180.0 }, width: mm(0.2) },
        _ => pcb::Kind::Track { layer, a, b: r.point(), width: mm(0.2) },
    };
    let own = if matches!(kind, pcb::Kind::Pad(_)) { None } else { net };
    Item { id: Id(id), origin: None, net: own, kind }
}

fn part(r: &mut Rng, id: u64) -> Component {
    let items = (1..=3).map(|k| item(r, id + k)).filter(|i| !matches!(i.kind, pcb::Kind::Pour(_))).collect();
    let placement = coppercraft_geom::BoardPlacement { at: r.point(), rotation: 90.0 * r.below(4) as f64, mirror: r.below(4) == 0 };
    Component { part: Default::default(), id: Id(id), origin: None, designator: format!("U{id}"), placement, footprint: pcb::Footprint { items, ..Default::default() }, params: vec![], unique_id: String::new(), locked: false }
}

fn start(r: &mut Rng) -> Board {
    let mut b = Board { nets: (0..NETS).map(|i| Net { name: format!("N{i}") }).collect(), ..Default::default() };
    b.items = (0..60).map(|i| item(r, 100 + i).into()).collect();
    b.components = (0..8).map(|i| part(r, 1000 + i * 10).into()).collect();
    b
}

/// Moves the items and parts of `ids` by `d`.
fn shifted(b: &Board, ids: &HashSet<Id>, d: coppercraft_geom::Point) -> Board {
    let mut b = b.clone();
    for i in b.items.iter_mut().filter(|i| ids.contains(&i.id)) {
        match &mut i.kind {
            pcb::Kind::Pad(p) => p.at = p.at + d,
            pcb::Kind::Via(v) => v.at = v.at + d,
            pcb::Kind::Track { a, b, .. } => (*a, *b) = (*a + d, *b + d),
            pcb::Kind::Arc { arc, .. } => arc.centre = arc.centre + d,
            pcb::Kind::Pour(p) => p.outline.iter_mut().for_each(|q| *q = *q + d),
            _ => {}
        }
    }
    for c in b.components.iter_mut().filter(|c| ids.contains(&c.id)) {
        c.placement.at = c.placement.at + d;
    }
    b
}

fn some_ids(r: &mut Rng, b: &Board) -> HashSet<Id> {
    let all: Vec<Id> = b.items.iter().map(|i| i.id).chain(b.components.iter().map(|c| c.id)).collect();
    (0..1 + r.below(4)).map(|_| all[r.below(all.len())]).collect()
}

fn changed_once(r: &mut Rng, b: &Board, next: &mut u64) -> Board {
    let mut c = b.clone();
    match r.below(7) {
        0 | 1 => return shifted(b, &some_ids(r, b), pt(mm(r.below(5) as f64 * 0.5 - 1.0), mm(r.below(5) as f64 * 0.5 - 1.0))),
        2 if c.items.len() > 20 => drop(c.items.remove(r.below(c.items.len()))),
        3 => {
            *next += 1;
            let at = r.below(c.items.len() + 1);
            c.items.insert(at, item(r, *next).into());
        }
        4 => {
            let at = r.below(c.items.len());
            let net = Some(NetId(r.below(NETS) as u32));
            let i = &mut *c.items[at];
            match &mut i.kind {
                pcb::Kind::Pad(p) => p.net = net,
                pcb::Kind::Pour(p) => (p.net, i.net) = (net, net),
                _ => i.net = net,
            }
        }
        5 if c.components.len() > 3 => drop(c.components.remove(r.below(c.components.len()))),
        // Another order of the same objects, and a change to the board itself.
        6 if r.below(2) == 0 => {
            let at = r.below(c.items.len());
            c.items.swap(0, at);
        }
        _ => c.nets.push(Net { name: format!("N{}", c.nets.len()) }),
    }
    c
}

#[test]
fn kept_lines_are_those_of_a_ratsnest_from_nothing() {
    let (mut partial, mut steps, mut lines) = (0, 0, 0);
    for seed in 1..=60u64 {
        let mut r = Rng(seed * 0x9E37_79B9);
        let (mut b, mut next) = (start(&mut r), 10_000);
        let mut live = LiveRats::default();
        let mut check = |live: &mut LiveRats, b: &Board, before: Option<&Board>, step: &str| {
            let want = before.filter(|old| *old != b).map_or_else(|| ratsnest(b), |old| ratsnest_in_drag(b, old));
            assert_eq!(live.update(b, before), &want[..], "seed {seed}: {step}");
            steps += 1;
            lines += want.len();
            partial += usize::from(live.still.is_some());
        };
        check(&mut live, &b, None, "the first board");
        let mut history = vec![b.clone()];
        for turn in 0..25 {
            match r.below(4) {
                // A drag: several offsets of the same objects, then a drop or Esc.
                0 => {
                    let (ids, before) = (some_ids(&mut r, &b), b.clone());
                    for k in 0..5 {
                        let d = if k == 2 { pt(0, 0) } else { pt(mm(r.below(9) as f64 * 0.5 - 2.0), mm(r.below(9) as f64 * 0.5 - 2.0)) };
                        let mut now = shifted(&before, &ids, d);
                        // A preview also takes away and puts in copper of its own, as a drag
                        // that shortens one track and corners another does.
                        if k == 1 || k == 3 {
                            now.items.retain(|i| !ids.contains(&i.id) || i.id.0 % 2 == 0);
                        }
                        if k == 3 {
                            let at = r.below(now.items.len() + 1);
                            now.items.insert(at, item(&mut r, 90_000).into());
                        }
                        check(&mut live, &now, Some(&before), &format!("turn {turn}, drag step {k}"));
                        if k == 4 && r.below(2) == 0 {
                            b = now;
                        }
                    }
                    check(&mut live, &b, None, &format!("turn {turn}, after the drag"));
                }
                1 => {
                    b = history[r.below(history.len())].clone();
                    check(&mut live, &b, None, &format!("turn {turn}, back to an earlier board"));
                }
                _ => {
                    b = changed_once(&mut r, &b, &mut next);
                    check(&mut live, &b, None, &format!("turn {turn}, a change"));
                }
            }
            history.push(b.clone());
        }
    }
    // The test proves nothing unless the partial way ran and there were lines to get wrong.
    assert!(partial > steps / 2 && lines > steps, "{partial} partial of {steps} steps, {lines} lines");
}

/// How far, whether the second track is gone, whether there is a corner, and whether a second moves.
type Step = (f64, bool, bool, bool);

#[test]
fn a_drag_joins_the_still_copper_up_once_for_each_thing_that_starts_to_move() {
    let mut r = Rng(7);
    let net = Some(NetId(0));
    let mut before = start(&mut r);
    let track = |id: u64, a: f64| Item { id: Id(id), origin: None, net, kind: pcb::Kind::Track { layer: Layer::Copper(0), a: pt(mm(a), 0), b: pt(mm(a + 1.0), 0), width: mm(0.2) } };
    // Two tracks to move, with still copper of the same net before, between and after them.
    for (at, id) in [(0, 1), (10, 2), (20, 3), (30, 4), (before.items.len(), 5)] {
        before.items.insert(at, track(id, id as f64).into());
    }
    let step = |dx: f64, gone: bool, corner: bool, second: bool| {
        let mut ids = HashSet::from([Id(2)]);
        ids.extend(second.then_some(Id(4)));
        let mut b = shifted(&before, &ids, pt(mm(dx), 0));
        b.items.retain(|i| !(gone && i.id == Id(2)));
        if corner {
            b.items.insert(1, track(6, dx).into());
        }
        b
    };
    let mut live = LiveRats::default();
    live.update(&before, None);
    let run = |live: &mut LiveRats, steps: &[Step]| {
        for &(dx, gone, corner, second) in steps {
            let now = step(dx, gone, corner, second);
            assert_eq!(live.update(&now, Some(&before)), &ratsnest_in_drag(&now, &before)[..], "{dx} {gone} {corner} {second}");
        }
        live.built
    };
    // The first step, then a corner and a second track that have not moved before.
    assert_eq!(run(&mut live, &[(0.5, false, false, false), (1.0, false, true, false), (1.5, false, true, true)]), 3);
    // Going back and forth takes them out and puts them back.
    assert_eq!(run(&mut live, &[(2.0, false, false, false), (2.5, true, false, false), (3.0, true, true, true), (3.5, false, false, true), (4.0, false, true, false)]), 3);
}

#[test]
fn a_drag_preview_can_add_or_drop_parts_and_change_their_pads() {
    let net = |n: u32| Some(NetId(n));
    let pad = |id: u64, n: u32, x: f64, y: f64| Item {
        id: Id(id), origin: None, net: net(n),
        kind: pcb::Kind::Pad(Pad { name: "1".into(), at: pt(mm(x), mm(y)), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Round, size: pt(mm(0.6), mm(0.6)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: net(n) }),
    };
    let track = |id: u64, n: u32, x: f64| Item {
        id: Id(id), origin: None, net: net(n),
        kind: pcb::Kind::Track { layer: Layer::Copper(0), a: pt(mm(x), 0), b: pt(mm(x + 1.0), 0), width: mm(0.2) },
    };
    let make_part = |id: u64, items: Vec<Item>| Component {
        part: String::new(), id: Id(id), origin: None, designator: format!("U{id}"),
        placement: coppercraft_geom::BoardPlacement { at: pt(0, 0), rotation: 0.0, mirror: false },
        footprint: pcb::Footprint { items, ..Default::default() }, params: vec![], unique_id: String::new(), locked: false,
    };
    let mut before = Board { nets: vec![Net { name: "A".into() }, Net { name: "B".into() }], ..Default::default() };
    before.items = vec![track(1, 0, 1.0).into(), track(2, 0, 4.0).into()];
    before.components = vec![
        make_part(10, vec![pad(11, 0, 0.0, 3.0), pad(12, 1, 1.0, 3.0)]).into(),
        make_part(20, vec![pad(21, 0, 6.0, 3.0), pad(22, 1, 7.0, 3.0)]).into(),
        make_part(30, vec![pad(31, 0, 12.0, 3.0)]).into(),
    ];
    let moved: HashSet<Id> = [Id(10), Id(20)].into_iter().collect();
    let mut live = LiveRats::default();
    live.update(&before, None);
    let check = |live: &mut LiveRats, now: &Board, step: &str| {
        let want = ratsnest_in_drag(now, &before);
        assert_eq!(live.update(now, Some(&before)), &want[..], "{step}");
    };
    let mut now = shifted(&before, &moved, pt(mm(1.0), mm(0.5)));
    check(&mut live, &now, "move two parts");
    assert_eq!(live.built, 1);
    let second = &mut *now.components.iter_mut().find(|c| c.id == Id(20)).unwrap();
    second.footprint.items.push(track(90, 0, 6.0));
    check(&mut live, &now, "a moving part gains a track");
    assert_eq!(live.built, 1);
    let first = (**before.components.iter().find(|c| c.id == Id(10)).unwrap()).clone();
    now.components.retain(|c| c.id != Id(10));
    check(&mut live, &now, "a moving part is gone");
    assert_eq!(live.built, 1);
    let mut back = first;
    back.placement.at = back.placement.at + pt(mm(2.0), 0);
    back.footprint.items.push(pad(91, 1, 2.0, 4.0));
    now.components.insert(0, back.into());
    check(&mut live, &now, "the part comes back with another pad");
    assert_eq!(live.built, 1);
    now.components.insert(0, make_part(40, vec![pad(41, 0, 16.0, 3.0)]).into());
    check(&mut live, &now, "a new part joins the drag");
    assert_eq!(live.built, 2);
    now.components.retain(|c| c.id != Id(40));
    check(&mut live, &now, "the new part is gone");
    assert_eq!(live.built, 2);
    now.components.rotate_left(1);
    check(&mut live, &now, "the parts are in another order");
    let dropped = now;
    assert_eq!(live.update(&before, None), &ratsnest(&before)[..], "cancelled");
    assert_eq!(live.update(&dropped, None), &ratsnest(&dropped)[..], "dropped");
    assert_eq!(live.update(&before, None), &ratsnest(&before)[..], "undo");
    assert_eq!(live.update(&dropped, None), &ratsnest(&dropped)[..], "redo");
}

#[test]
fn the_same_board_from_another_drag_start_works_its_lines_out_again() {
    let net = Some(NetId(0));
    let rect = |x0: f64, x1: f64| Polygon { outline: vec![pt(mm(x0), mm(-1.0)), pt(mm(x1), mm(-1.0)), pt(mm(x1), mm(1.0)), pt(mm(x0), mm(1.0))], holes: vec![] };
    let pad = |id: u64, x: f64, y: f64| Item {
        id: Id(id), origin: None, net,
        kind: pcb::Kind::Pad(Pad { name: "1".into(), at: pt(mm(x), mm(y)), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Round, size: pt(mm(0.6), mm(0.6)), bottom: None, mid: None, expansion: Default::default(), hole: None, net }),
    };
    let mut gap = rect(-1.0, 6.0);
    gap.holes.push(vec![pt(mm(2.0), mm(-0.9)), pt(mm(4.0), mm(-0.9)), pt(mm(4.0), mm(0.9)), pt(mm(2.0), mm(0.9))]);
    let pour = pcb::Kind::Pour(pcb::Pour {
        name: "P".into(), layer: Layer::Copper(0), outline: rect(-1.0, 6.0).outline, net, order: 0, remove_islands: false,
        settings: Default::default(), fill: vec![gap].into(), poured: 0,
    });
    let board = |at: f64| {
        let mut b = Board { nets: vec![Net { name: "A".into() }, Net { name: "B".into() }], ..Default::default() };
        b.items = vec![
            pad(1, 0.0, 0.0).into(),
            pad(2, at, 0.0).into(),
            Item { id: Id(3), origin: None, net, kind: pour.clone() }.into(),
            Item { id: Id(4), origin: None, net: Some(NetId(1)), kind: pcb::Kind::Track { layer: Layer::Copper(0), a: pt(mm(10.0), mm(10.0)), b: pt(mm(11.0), mm(10.0)), width: mm(0.2) } }.into(),
        ];
        b
    };
    let current = board(3.0);
    let old1 = board(9.0);
    let mut old2 = current.clone();
    if let pcb::Kind::Track { a, b: end, .. } = &mut old2.items[3].kind {
        *a = *a + pt(mm(1.0), 0);
        *end = *end + pt(mm(1.0), 0);
    }
    let (want1, want2) = (ratsnest_in_drag(&current, &old1), ratsnest_in_drag(&current, &old2));
    assert_eq!((want1.len(), want2.len()), (0, 1), "the two drag starts give different lines");
    let mut live = LiveRats::default();
    assert_eq!(live.update(&current, Some(&old1)), &want1[..], "the first drag");
    assert_eq!(live.update(&current, Some(&old2)), &want2[..], "the same board from another drag start");
    assert_eq!(live.update(&current, None), &ratsnest(&current)[..], "dropped");
    assert_eq!(live.update(&current, Some(&old1)), &want1[..], "a new drag on the same board");
}

#[test]
fn commands_on_the_led_board_keep_the_ratsnest_right() {
    let mut s = coppercraft_engine::session();
    s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
    s.run("pcb.pour.add", json!({"board": 0, "net": "GND", "layer": "top", "points": [["1mm", "1mm"], ["24mm", "1mm"], ["24mm", "14mm"], ["1mm", "14mm"]]})).unwrap();
    s.run("pcb.route.unroute", json!({"board": 0, "net": "VIN"})).ok();
    let mut live = LiveRats::default();
    let check = |live: &mut LiveRats, b: &Board, before: Option<&Board>, step: &str| {
        let want = before.filter(|old| *old != b).map_or_else(|| ratsnest(b), |old| ratsnest_in_drag(b, old));
        assert_eq!(live.update(b, before), &want[..], "{step}");
    };
    let board = |s: &coppercraft_engine::Session| (*s.project.boards[0]).clone();
    check(&mut live, &board(&s), None, "start");
    let r1 = s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap().id;
    let via = s.project.boards[0].items.iter().find(|i| matches!(i.kind, pcb::Kind::Via(_))).unwrap().id;
    let track = s.project.boards[0].items.iter().find(|i| matches!(i.kind, pcb::Kind::Track { .. })).unwrap().id;
    for id in [r1, via, track] {
        let items = json!([{"in": "board", "board": 0, "id": id}]);
        let before = board(&s);
        for (dx, dy) in [("0.2mm", "0mm"), ("1mm", "1mm"), ("-3mm", "2mm"), ("12mm", "-4mm")] {
            let p = s.preview("pcb.drag", json!({"items": items.clone(), "dx": dx, "dy": dy, "mode": "ignore"})).unwrap();
            check(&mut live, &p.boards[0], Some(&before), &format!("drag {id:?} by {dx}, {dy}"));
        }
        check(&mut live, &board(&s), None, "Esc");
        s.run("pcb.drag", json!({"items": items, "dx": "1mm", "dy": "0.5mm", "mode": "ignore"})).unwrap();
        check(&mut live, &board(&s), None, "dropped");
        s.undo().unwrap();
        check(&mut live, &board(&s), None, "undo");
        s.redo().unwrap();
        check(&mut live, &board(&s), None, "redo");
    }
    s.run("edit.delete", json!({"items": [{"in": "board", "board": 0, "id": track}]})).unwrap();
    check(&mut live, &board(&s), None, "delete");
    s.run("pcb.pour.repour", json!({"board": 0})).unwrap();
    check(&mut live, &board(&s), None, "repour");
}

#[test]
fn the_rest_of_a_board_is_all_but_its_parts_and_copper() {
    let a = start(&mut Rng(1));
    let mut b = a.clone();
    b.items.pop();
    b.components.pop();
    assert!(a.same_but_parts(&b));
    b.shelved.push(a.items[0].clone());
    assert!(!a.same_but_parts(&b));
}

/// A pad with a via and a bottom track off it, and a pad some way to the right.
fn under(bare: bool) -> Board {
    let (top, bottom) = (Layer::Copper(0), Layer::Copper(1));
    let pad = |id, at, layer| {
        let pad = Pad { name: "1".into(), at, angle: 0.0, layer, shape: PadShape::Round, size: pt(mm(0.6), mm(0.6)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(0)) };
        Item { id: Id(id), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Pad(pad) }
    };
    let on = |id, kind| Item { id: Id(id), origin: None, net: Some(NetId(0)), kind };
    let mut items = vec![pad(1, pt(0, 0), if bare { bottom } else { top }), pad(2, pt(mm(20.0), 0), top)];
    if !bare {
        items.push(on(3, pcb::Kind::Track { layer: top, a: pt(0, 0), b: pt(mm(2.0), 0), width: mm(0.2) }));
        items.push(on(4, pcb::Kind::Via(pcb::Via { at: pt(mm(2.0), 0), diameter: mm(0.6), hole: mm(0.3), from: top, to: bottom, mask: Default::default() })));
    }
    let from = pt(if bare { 0 } else { mm(2.0) }, 0);
    items.push(on(5, pcb::Kind::Track { layer: bottom, a: from, b: pt(mm(12.0), mm(3.0)), width: mm(0.2) }));
    Board { nets: vec![Net { name: "N".into() }], items: items.into_iter().map(Into::into).collect(), ..Default::default() }
}

fn ends(live: &mut LiveRats, b: &Board) -> [coppercraft_geom::Point; 2] {
    let rats = live.update(b, None);
    assert_eq!(rats.len(), 1, "{rats:?}");
    let mut ends = [rats[0].a, rats[0].b];
    ends.sort_by_key(|p| p.x);
    ends
}

#[test]
fn a_line_ends_on_copper_that_is_shown() {
    let (b, far) = (under(false), pt(mm(20.0), 0));
    let mut live = LiveRats::default();
    let nearest = pt(mm(12.0), mm(3.0));
    assert_eq!(ends(&mut live, &b), [nearest, far]);
    live.hide(&[Layer::Copper(1)]);
    assert_eq!(ends(&mut live, &b), [pt(mm(2.0), 0), far], "the via, not the track that is not drawn");
    // Moving something works out only its net again, with the same layers hidden.
    let mut moved = b.clone();
    let mut pad = (*moved.items[1]).clone();
    let pcb::Kind::Pad(p) = &mut pad.kind else { unreachable!() };
    p.at = pt(mm(21.0), 0);
    moved.items[1] = pad.into();
    assert_eq!(ends(&mut live, &moved), [pt(mm(2.0), 0), pt(mm(21.0), 0)]);
    live.hide(&[]);
    assert_eq!(ends(&mut live, &b), [nearest, far]);
    // An island with nothing shown keeps its nearest copper.
    live.hide(&[Layer::Copper(1)]);
    assert_eq!(ends(&mut live, &under(true)), [nearest, far]);
}

#[test]
fn showing_and_hiding_layers_joins_no_copper_again() {
    let (b, far, bottom) = (under(false), pt(mm(20.0), 0), Layer::Copper(1));
    // Opened with a layer hidden, as in the background, then drawn by the first frame.
    let mut live = LiveRats::of_hiding(&b, &[bottom]);
    assert_eq!(live.joined_all, 1);
    live.hide(&[bottom]);
    assert_eq!(ends(&mut live, &b), [pt(mm(2.0), 0), far]);
    live.hide(&[]);
    assert_eq!(ends(&mut live, &b), [pt(mm(12.0), mm(3.0)), far]);
    live.hide(&[bottom]);
    assert_eq!(ends(&mut live, &b), [pt(mm(2.0), 0), far]);
    assert_eq!((live.joined_all, live.built), (1, 0));
}
