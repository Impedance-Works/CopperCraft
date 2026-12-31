//! Loop removal answers as it did before it was made fast (`reference`), and its work grows with
//! the net rather than with its square or cube.

use super::{Pads, auto, loops, opens, reference, tests::WORK};
use coppercraft_drc::world::World;
use coppercraft_model::geom::{Arc, BoardPlacement, Coord, Point, Polygon, pt};
use coppercraft_model::pcb::{self, Kind, Layer};
use coppercraft_model::{Id, Shared};
use serde_json::json;
use std::collections::HashSet;

const NET: pcb::NetId = pcb::NetId(0);

pub(super) struct Dice(pub(super) u64);

impl Dice {
    pub(super) fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % n
    }

    pub(super) fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }

    /// A point of a lattice `size` steps wide, now and then a little or well off it.
    fn point(&mut self, size: u64) -> Point {
        let mut at = || self.below(size) as Coord * 500_000 + [0, 0, 0, 0, 0, 0, 0, 0, 400, -900, 1_200, 70_000, 150_000][self.below(13) as usize];
        pt(at(), at())
    }

    fn layer(&mut self) -> Layer {
        Layer::Copper([0, 0, 0, 3, 3, 1][self.below(6) as usize])
    }

    fn pad(&mut self, at: Point) -> pcb::Pad {
        let through = self.one_in(3);
        let layer = if through { Layer::MultiLayer } else { self.layer() };
        pcb::Pad { name: "1".into(), at, angle: 0.0, layer, shape: pcb::PadShape::Rect, size: pt(300_000 + self.below(3) as Coord * 200_000, 300_000), bottom: None, mid: None, mid_layers: None, expansion: Default::default(), hole: None, net: Some(NET) }
    }

    fn kind(&mut self, size: u64) -> Kind {
        let (layer, a) = (self.layer(), self.point(size));
        let width = [150_000, 250_000][self.below(2) as usize];
        // Most tracks are a few steps long; some cross the whole net and some have no length.
        let b = if self.one_in(5) { self.point(size) } else { a + pt(self.below(5) as Coord - 2, self.below(5) as Coord - 2) * 500_000 };
        match self.below(40) {
            0..26 => Kind::Track { layer, a, b, width },
            26..29 => Kind::Arc { layer, arc: Arc { centre: a, radius: 500_000 * (1 + self.below(3) as Coord), start: self.below(4) as f64 * 90.0, sweep: [90.0, -90.0, 180.0, 360.0][self.below(4) as usize] }, width },
            29..35 => {
                let (from, to) = [(0, 3), (0, 3), (0, 1), (1, 3), (3, 0)][self.below(5) as usize];
                Kind::Via(pcb::Via { at: a, diameter: 400_000 + self.below(2) as Coord * 300_000, hole: 200_000, from: Layer::Copper(from), to: Layer::Copper(to), mask: Default::default() })
            }
            35..38 => Kind::Pad(self.pad(a)),
            _ if self.one_in(2) => self.area(layer, a),
            _ => Kind::Track { layer: Layer::TopOverlay, a, b, width },
        }
    }

    fn area(&mut self, layer: Layer, a: Point) -> Kind {
        let size = pt(1 + self.below(3) as Coord, 1 + self.below(3) as Coord) * 500_000;
        let outline = vec![a, pt(a.x + size.x, a.y), a + size, pt(a.x, a.y + size.y)];
        match self.below(3) {
            0 => Kind::Fill { layer, a, b: a + size, angle: 0.0 },
            1 => Kind::Region { layer, polygon: Polygon::new(outline), kind: pcb::RegionKind::Copper },
            _ => Kind::Pour(pcb::Pour { name: "P".into(), layer, outline: outline.clone(), net: Some(NET), order: 0, remove_islands: false, settings: Default::default(), fill: Shared::new(vec![Polygon::new(outline)]), poured: 0 }),
        }
    }
}

pub(super) fn board(plane: bool) -> pcb::Board {
    let mut s = crate::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    let second = json!({"name": "GND", "kind": if plane { "plane" } else { "signal" }});
    s.run("pcb.stackup", json!({"board": 0, "layers": ["Top Layer", second, "Signal 2", "Bottom Layer"]})).unwrap();
    let mut b = pcb::Board::clone(&s.project.boards[0]);
    b.nets = ["N", "M"].map(|n| pcb::Net { name: n.into() }).to_vec();
    b
}

fn item(id: u64, net: pcb::NetId, kind: Kind) -> pcb::Item {
    pcb::Item { id: Id(id), origin: None, net: Some(net), kind }
}

/// A net at random on `b`, with the ids of its new route: some tracks and vias end to end.
pub(super) fn random(b: &pcb::Board, seed: u64) -> (pcb::Board, Vec<Id>) {
    let mut r = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut b = b.clone();
    let (size, count) = (3 + r.below(9), 3 + r.below(45));
    // Not in the order of their ids: the oldest is not always the first on the board.
    let ids: Vec<u64> = (0..count + 20).map(|i| (i * 37) % 101 + 1000).collect();
    for &id in &ids[..count as usize] {
        let mut kind = r.kind(size);
        // Without areas on most boards, or few vias would be free to go.
        while !seed.is_multiple_of(3) && matches!(kind, Kind::Fill { .. } | Kind::Region { .. } | Kind::Pour(_)) {
            kind = r.kind(size);
        }
        let net = if r.one_in(12) { pcb::NetId(1) } else { NET };
        b.items.push(item(id, net, kind).into());
    }
    if r.one_in(2) {
        let pads = (0..3).map(|k| { let at = r.point(4); item(k, NET, Kind::Pad(r.pad(at))) }).collect();
        b.components.push(pcb::Component { id: Id(3), origin: None, designator: "U1".into(), placement: BoardPlacement { at: r.point(size), ..Default::default() }, footprint: pcb::Footprint { items: pads, ..Default::default() }, params: vec![], unique_id: String::new(), locked: r.one_in(2), part: String::new() }.into());
    }
    let ends: Vec<Point> = b.items.iter().filter_map(|i| if let Kind::Track { a, .. } = i.kind { Some(a) } else { None }).collect();
    let mut at = if ends.is_empty() { r.point(size) } else { ends[r.below(ends.len() as u64) as usize] };
    let (mut layer, mut new) = (r.layer(), vec![]);
    for &id in &ids[count as usize..][..1 + r.below(5) as usize] {
        let kind = if r.one_in(5) {
            layer = r.layer();
            Kind::Via(pcb::Via { at, diameter: 400_000, hole: 200_000, from: Layer::Copper(0), to: Layer::Copper(3), mask: Default::default() })
        } else {
            let from = at;
            at = if ends.is_empty() || r.one_in(2) { r.point(size) } else { ends[r.below(ends.len() as u64) as usize] };
            Kind::Track { layer, a: from, b: at, width: 250_000 }
        };
        // A new route has the newest ids, but nothing here should count on it.
        let id = if r.one_in(10) { id } else { id + 1000 };
        new.push(Id(id));
        b.items.push(item(id, NET, kind).into());
    }
    (b, new)
}

#[test]
fn random_nets_lose_the_same_tracks_and_vias_as_before() {
    let boards = [board(false), board(true)];
    let (mut replaced, mut cut, mut vias, mut looped, mut several, mut opened) = (0, 0, 0, 0, 0, 0);
    for seed in 1..=6000 {
        let (b, new) = random(&boards[usize::from(seed % 5 == 0)], seed);
        let plan = auto::plan(&b, &new);
        opened += usize::from(plan.as_ref().is_some_and(|p| p.opens));
        let (now, was) = (plan.map(|p| p.gone), reference::plan(&b, &new));
        assert_eq!(now, was, "seed {seed}: the new route {new:?} replaces something else");
        if let Some((gone, cuts)) = now {
            replaced += 1;
            cut += usize::from(!cuts.is_empty());
            vias += usize::from(b.items.iter().any(|i| gone.contains(&i.id) && matches!(i.kind, Kind::Via(_))));
        }
        let world = World::new(&b);
        let now = loops(&b, &world, &Pads::of(&world), NET);
        opened += usize::from(opens(&world, NET, &now.iter().map(|id| Id(*id)).collect()));
        assert_eq!(now, reference::loops(&b, &world, NET), "seed {seed}: Remove Loops takes out something else");
        looped += usize::from(!now.is_empty());
        several += usize::from(now.len() > 3);
    }
    println!("{replaced} routes replaced something, {cut} cut a track short, {vias} took vias along; {looped} nets had loops, {several} lost more than 3 tracks; {opened} answers would open a net");
    assert!(replaced > 500 && cut > 100 && vias > 20 && looped > 1000 && several > 300, "{replaced} {cut} {vias} {looped} {several}: the nets test too little");
}

/// Parts and pads at any angle, of any shape: their copper is not their upright box.
#[test]
fn nets_with_turned_pads_stay_connected() {
    let plain = board(false);
    let mut s = crate::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    // A small pad on each via, so that one that is cut off counts as one more piece.
    let probed = |b: &pcb::Board, vias: &HashSet<Id>| {
        let mut b = b.clone();
        let at: Vec<_> = b.items.iter().filter(|i| i.net == Some(NET) && vias.contains(&i.id)).filter_map(|i| if let Kind::Via(v) = &i.kind { Some((v.at, v.from)) } else { None }).collect();
        b.items.extend(at.into_iter().zip(1 << 40..).map(|((at, layer), id)| item(id, NET, Kind::Pad(pcb::Pad { size: pt(100_000, 100_000), layer, ..Dice(1).pad(at) })).into()));
        World::new(&b).pad_pieces(NET, &HashSet::new())
    };
    let vias = |b: &pcb::Board| b.items.iter().filter(|i| matches!(i.kind, Kind::Via(_))).map(|i| i.id).collect::<HashSet<_>>();
    let islands = |b: &pcb::Board| World::new(b).pad_pieces(NET, &HashSet::new());
    let (mut lost, mut replaced, mut kept, mut unchecked, mut before) = (0, 0, 0, 0, 0);
    for seed in 1..=3000 {
        let (mut b, new) = random(&plain, seed);
        let mut r = Dice(seed);
        for i in &mut b.items {
            let mut item = pcb::Item::clone(i);
            if let Kind::Pad(p) = &mut item.kind {
                p.angle = [30.0, 45.0, 337.5][r.below(3) as usize];
                p.size.x += 600_000;
                p.shape = [pcb::PadShape::Rect, pcb::PadShape::Round][r.below(2) as usize];
            }
            *i = item.into();
        }
        for c in &mut b.components {
            let mut part = pcb::Component::clone(c);
            part.placement.rotation = 45.0;
            *c = part.into();
        }
        let world = World::new(&b);
        let was = islands(&b);
        let off = |ids: Vec<u64>| ids.into_iter().map(Id).collect::<HashSet<_>>();
        unchecked += usize::from(opens(&world, NET, &off(loops(&b, &world, &Pads::of(&world), NET))));
        reference::OLD_LINKS.set(true);
        before += usize::from(opens(&world, NET, &off(reference::loops(&b, &world, NET))));

        s.project.boards[0] = b.clone().into();
        let done = s.run("pcb.route.remove_loops", json!({"board": 0})).unwrap();
        lost += usize::from(done["removed"] != json!([]));
        kept += usize::from(done["kept_nets"] != json!([]));
        assert!(islands(&s.project.boards[0]) <= was, "seed {seed}: Remove Loops opened the net");
        let stay = vias(&s.project.boards[0]);
        assert!(probed(&s.project.boards[0], &stay) <= probed(&b, &stay), "seed {seed}: Remove Loops cut a via off");

        s.project.boards[0] = b.clone().into();
        let done = auto::replaced(&mut s, 0, &new).unwrap();
        replaced += usize::from(!done.ids.is_empty());
        kept += usize::from(done.kept);
        assert!(islands(&s.project.boards[0]) <= was, "seed {seed}: the new route opened the net");
        let stay = vias(&s.project.boards[0]);
        assert!(probed(&s.project.boards[0], &stay) <= probed(&b, &stay), "seed {seed}: the new route cut a via off");
    }
    println!("{lost} nets had loops, {replaced} routes replaced something, {kept} kept by the check; Remove Loops would open {unchecked} without it, and {before} with the pads' upright boxes");
    assert!(lost > 500 && replaced > 200 && before > 0, "{lost} {replaced} {before}: the nets test too little");
    assert!(unchecked * 4 < before, "{unchecked} of {before} nets still open without the check");
}

/// Pours filled for real, then cut by tracks of another net without a repour; with `rivals`, pours
/// of another net lie over them, some of them out of date. Once all is filled again, the net is in
/// no more pieces than with its old routing still there.
#[test]
fn nets_with_out_of_date_pours_stay_connected() {
    let plain = board(false);
    let mut s = crate::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    let pieces = |b: &pcb::Board| {
        let mut b = b.clone();
        coppercraft_pour::repour_all(&mut b).unwrap();
        World::new(&b).pad_pieces(NET, &HashSet::new())
    };
    for rivals in [false, true] {
        let (mut fresh, mut replaced, mut kept, mut trusted, mut worse) = ([0, 0], 0, 0, 0, vec![]);
        for seed in 1..=if rivals { 1000 } else { 3000 } {
            let (mut b, new) = random(&plain, seed);
            let mut r = Dice(seed.wrapping_mul(0x2545_f491_4f6c_dd1d) | 1);
            pour_over(&mut b, &new, &mut r, rivals);
            s.project.boards[0] = b.clone().into();
            let done = auto::replaced(&mut s, 0, &new).unwrap();
            // Without the new route, which puts pours out of date itself.
            let mut was = b.clone();
            was.items.retain(|i| !new.contains(&i.id));
            let current = coppercraft_pour::stale(&was).is_empty();
            kept += usize::from(done.kept);
            if current && (done.kept || !done.ids.is_empty()) {
                fresh[usize::from(done.kept)] += 1;
            }
            if done.ids.is_empty() {
                continue;
            }
            replaced += 1;
            trusted += usize::from(!current);
            if pieces(&s.project.boards[0]) > pieces(&b) {
                worse.push(seed);
            }
        }
        println!("rivals {rivals}: {replaced} routes replaced something, {trusted} with a pour out of date; {kept} kept; with fresh pours {} replaced, {} kept; {} worse once filled again: {worse:?}", fresh[0], fresh[1], worse.len());
        assert!(worse.is_empty(), "rivals {rivals}: {worse:?}: the new route opened the net");
        assert!(trusted > 100 && kept > 50, "{trusted} {kept}: the nets test too little");
    }
}

/// A plain track between two pads, on some boards by way of two vias, and a new way well round it, with pours of the net, of two others
/// and of none over it in any order. Once all is filled again, no net is in more pieces than with
/// the old track still there.
#[test]
fn no_net_loses_copper_that_the_old_way_kept_free() {
    let plain = board(false);
    let mut s = crate::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    let pieces = |b: &pcb::Board| {
        let mut b = b.clone();
        coppercraft_pour::repour_all(&mut b).unwrap();
        let world = World::new(&b);
        [0, 1, 2].map(|n| world.pad_pieces(pcb::NetId(n), &HashSet::new()))
    };
    let (mut replaced, mut kept, mut needed, mut worse) = (0, 0, 0, vec![]);
    for seed in 1..=600 {
        let (b, old, new) = crossed(&plain, seed);
        s.project.boards[0] = b.clone().into();
        let done = auto::replaced(&mut s, 0, &new).unwrap();
        let mut after = pcb::Board::clone(&s.project.boards[0]);
        if done.kept {
            after.items.retain(|i| !old.contains(&i.id));
        }
        let opens = pieces(&after).iter().zip(pieces(&b)).any(|(now, was)| *now > was);
        if done.kept {
            kept += 1;
            needed += usize::from(opens);
        } else if !done.ids.is_empty() {
            replaced += 1;
            if opens {
                worse.push(seed);
            }
        }
    }
    println!("{replaced} replaced, {kept} kept, {needed} of them for a reason; {} opened a net: {worse:?}", worse.len());
    assert!(worse.is_empty(), "{worse:?}: the new route opened a net");
    assert!(replaced > 100 && needed > 30, "{replaced} {needed}: the boards test too little");
}

/// A board for `no_net_loses_copper_that_the_old_way_kept_free`, with the ids of the old way and the new one.
fn crossed(plain: &pcb::Board, seed: u64) -> (pcb::Board, Vec<Id>, Vec<Id>) {
    let mut r = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut b = plain.clone();
    b.nets.push(pcb::Net { name: "X".into() });
    let top = Layer::Copper(0);
    let at = |x: u64, y: u64| pt(x as Coord, y as Coord) * 500_000;
    let line = |id: u64, a: Point, b: Point| item(id, NET, Kind::Track { layer: top, a, b, width: 250_000 }).into();
    let pad = |id: u64, net: pcb::NetId, at: Point| item(id, net, Kind::Pad(pcb::Pad { size: pt(400_000, 400_000), layer: top, net: Some(net), ..Dice(1).pad(at) })).into();
    let (a, z, bend) = (at(0, 12), at(40, 12), at(8 + r.below(24), 6 + r.below(13)));
    b.items.extend([pad(1, NET, a), pad(2, NET, z)]);
    let mut old = vec![Id(10), Id(11)];
    if r.one_in(2) {
        // Just beside the grid the pours' edges are on, so often just outside one of the net.
        let off = pt(50_000, 0);
        let (p, q) = (bend - off, at(8 + r.below(24), 6 + r.below(13)) + off);
        let via = |id: u64, at: Point| item(id, NET, Kind::Via(pcb::Via { at, diameter: 600_000, hole: 300_000, from: top, to: Layer::Copper(3), mask: Default::default() })).into();
        let under = item(12, NET, Kind::Track { layer: Layer::Copper(3), a: p, b: q, width: 250_000 }).into();
        b.items.extend([line(10, a, p), line(11, q, z), under, via(13, p), via(14, q)]);
        old.extend([Id(12), Id(13), Id(14)]);
        if r.one_in(2) {
            // One of the net that keeps clear of the via, and one of another net through that gap.
            let settings = pcb::PourSettings { pads: Some(pcb::PourConnect::Direct), vias: Some(pcb::PourConnect::None), clearance: Some(1_000_000), ..Default::default() };
            for (id, net, settings) in [(90, NET, settings), (91, pcb::NetId(1), pcb::PourSettings { pads: settings.pads, ..Default::default() })] {
                let (a, z) = (bend - pt(0, 2 + r.below(4) as Coord) * 500_000, bend + pt(6 + r.below(6) as Coord, 5 + r.below(5) as Coord) * 500_000);
                b.items.push(item(id, net, Kind::Pour(pcb::Pour { name: format!("P{id}"), layer: top, outline: vec![a, pt(z.x, a.y), z, pt(a.x, z.y)], net: Some(net), order: id as u32 - 90, remove_islands: true, settings, fill: Shared::default(), poured: 0 })).into());
            }
            let by = |x: Coord, y: Coord| bend + pt(x, y) * 500_000;
            b.items.extend([pad(92, NET, by(8, 0)), pad(93, pcb::NetId(1), by(2, 4)), pad(94, pcb::NetId(1), by(2, -4))]);
        }
    } else {
        b.items.extend([line(10, a, bend), line(11, bend, z)]);
    }
    for k in 0..2 + r.below(4) {
        let net = [Some(1), Some(1), Some(2), Some(2), Some(0), None][r.below(6) as usize].map(pcb::NetId);
        let (x, y) = (3 + r.below(22), 1 + r.below(12));
        let (w, h) = (4 + r.below(34 - x), 3 + r.below(23 - y));
        let outline = vec![at(x, y), at(x + w, y), at(x + w, y + h), at(x, y + h)];
        let settings = pcb::PourSettings { pads: r.one_in(2).then_some(pcb::PourConnect::Direct), vias: r.one_in(2).then_some(pcb::PourConnect::None), clearance: r.one_in(3).then_some(1_000_000), ..Default::default() };
        let pour = pcb::Pour { name: format!("P{k}"), layer: top, outline, net, order: r.below(4) as u32, remove_islands: !r.one_in(4), settings, fill: Shared::default(), poured: 0 };
        b.items.push(pcb::Item { net, ..item(100 + k, NET, Kind::Pour(pour)) }.into());
        for n in 0..1 + r.below(3) {
            if let Some(net) = net {
                b.items.push(pad(200 + 10 * k + n, net, at(x + r.below(w + 1), y + r.below(h + 1))));
            }
        }
    }
    coppercraft_pour::repour_all(&mut b).unwrap();
    // Round the outside, above or below, or straight through at some other height.
    let y = [0, 26, 2 + r.below(22)][r.below(3) as usize];
    b.items.extend([line(1000, a, at(0, y)), line(1001, at(0, y), at(40, y)), line(1002, at(40, y), z)]);
    (b, old, vec![Id(1000), Id(1001), Id(1002)])
}

/// Two pours of the net on `b`, for `nets_with_out_of_date_pours_stay_connected`. The new route
/// `new` comes after them.
fn pour_over(b: &mut pcb::Board, new: &[Id], r: &mut Dice, rivals: bool) {
    let (rival, cut) = (pcb::NetId(1), pcb::NetId(2));
    b.nets.push(pcb::Net { name: "X".into() });
    b.items.retain(|i| !matches!(i.kind, Kind::Pour(_)));
    let route: Vec<_> = b.items.iter().filter(|i| new.contains(&i.id)).cloned().collect();
    b.items.retain(|i| !new.contains(&i.id));
    let add = |b: &mut pcb::Board, id: u64, net, a: Point, layer, order, remove_islands| {
        let z = a + pt(3_000_000, 2_500_000);
        let settings = pcb::PourSettings { pads: Some(pcb::PourConnect::Direct), ..Default::default() };
        b.items.push(item(9000 + id, net, Kind::Pour(pcb::Pour { name: format!("P{id}"), layer, outline: vec![a, pt(z.x, a.y), z, pt(a.x, z.y)], net: Some(net), order, remove_islands, settings, fill: Shared::default(), poured: 0 })).into());
    };
    let line = |id: u64, net, layer, a: Point, right: bool| {
        let to = if right { pt(a.x + 4_000_000, a.y) } else { pt(a.x, a.y + 4_000_000) };
        item(id, net, Kind::Track { layer, a, b: to, width: 250_000 })
    };
    let mut areas = vec![];
    for k in 0..2 {
        let (a, layer) = (r.point(5), if k == 0 { Layer::Copper(0) } else { r.layer() });
        add(b, k, NET, a, layer, if rivals { r.below(4) as u32 } else { k as u32 }, true);
        areas.push((a, layer));
        for n in 0..2 {
            let at = a + pt(500_000 + 2_000_000 * n, 500_000 + 1_500_000 * r.below(2) as Coord);
            b.items.push(item(9100 + 10 * k + n as u64, NET, Kind::Pad(pcb::Pad { size: pt(400_000, 400_000), layer, ..Dice(1).pad(at) })).into());
        }
    }
    if rivals {
        for k in 0..1 + r.below(3) {
            let (at, layer) = areas[r.below(2) as usize];
            let a = at + pt(r.below(9) as Coord - 4, r.below(9) as Coord - 4) * 500_000;
            add(b, 10 + k, if r.one_in(4) { cut } else { rival }, a, layer, r.below(4) as u32, r.one_in(2));
            let pad = pcb::Pad { size: pt(300_000, 300_000), layer, net: Some(rival), ..Dice(1).pad(a + pt(1_500_000, 250_000)) };
            b.items.push(item(9300 + k, rival, Kind::Pad(pad)).into());
            // Taken away again once all is filled, on some boards.
            b.items.push(line(9400 + k, cut, layer, a + pt(500_000 * r.below(6) as Coord, 500_000 * r.below(5) as Coord), r.one_in(2)).into());
        }
    }
    coppercraft_pour::repour_all(b).unwrap();
    if rivals && r.one_in(2) {
        b.items.retain(|i| !(9400..9410).contains(&i.id.0));
    }
    // One in four stays up to date.
    for k in 0..r.below(4) {
        let (layer, a) = (r.layer(), r.point(6));
        b.items.push(line(9200 + k, if rivals { cut } else { rival }, layer, a, r.one_in(2)).into());
    }
    // The net's own pours are up to date again, those over them are not.
    if rivals && r.one_in(2) {
        let set = coppercraft_pour::Settings::from_board(b);
        coppercraft_pour::repour_many(b, &[Id(9000), Id(9001)], &set).unwrap();
    }
    b.items.extend(route);
}

/// Rows of a net's tracks with a fanout to a via at each corner, `n` in all, and a new way round one
/// of them. With `mesh` the rows are joined at every corner, which makes loops everywhere.
fn fanouts(n: i64, mesh: bool) -> (pcb::Board, Vec<Id>) {
    let mut b = board(false);
    let mut id = 0;
    let mut add = |kind: Kind| {
        id += 1;
        b.items.push(item(id, NET, kind).into());
        Id(id)
    };
    let track = |a: Point, b: Point| Kind::Track { layer: Layer::Copper(0), a, b, width: 200_000 };
    for i in 0..n / 2 {
        let at = pt(i % 40, i / 40) * 2_000_000;
        let via = at + pt(700_000, 700_000);
        add(track(at, via));
        add(Kind::Via(pcb::Via { at: via, diameter: 500_000, hole: 200_000, from: Layer::Copper(0), to: Layer::Copper(3), mask: Default::default() }));
        if i % 40 > 0 {
            add(track(at - pt(2_000_000, 0), at));
        }
        if i >= 40 && (mesh || i % 40 == 0) {
            add(track(at - pt(0, 2_000_000), at));
        }
    }
    // Pads at both ends of every row, so that the rows are routes between pads.
    for row in 0..(n / 2 + 39) / 40 {
        for at in [pt(0, row), pt(39.min(n / 2 - 1 - row * 40), row)] {
            add(Kind::Pad(pcb::Pad { size: pt(300_000, 300_000), layer: Layer::Copper(0), ..Dice(1).pad(at * 2_000_000) }));
        }
    }
    let (a, z) = (pt(8_000_000, 4_000_000), pt(10_000_000, 4_000_000));
    let round = [a, a - pt(0, 600_000), z - pt(0, 600_000), z];
    let new = round.windows(2).map(|w| add(track(w[0], w[1]))).collect();
    (b, new)
}

#[test]
fn the_work_grows_with_the_net() {
    for mesh in [false, true] {
        let work = |n: i64| {
            let (b, new) = fanouts(n, mesh);
            WORK.set(0);
            let plan = auto::plan(&b, &new).map(|p| p.gone);
            if n == 500 {
                assert_eq!(plan, reference::plan(&b, &new));
            }
            assert!(plan.is_some(), "{n} tracks, mesh {mesh}: nothing was replaced");
            WORK.get()
        };
        let (small, big) = (work(500), work(4000));
        println!("mesh {mesh}: {small} steps for 500 tracks, {big} for 4000");
        assert!(big < small * 12, "mesh {mesh}: 8 times the tracks took {small} steps to {big}");
        assert!(big < 4000 * 250, "mesh {mesh}: {big} steps for 4000 tracks");
    }
}
