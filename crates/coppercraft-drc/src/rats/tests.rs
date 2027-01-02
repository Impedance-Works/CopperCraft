use super::*;
use coppercraft_geom::{mm, pt};

fn points(islands: &[Vec<Point>]) -> Vec<Island> {
    islands.iter().map(|p| Island::new(p.iter().map(|&p| End::at(p)).collect())).collect()
}

/// A repeatable run of numbers below nine.
fn small() -> impl FnMut() -> Coord {
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    move || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((seed >> 40) % 9) as Coord
    }
}

#[test]
fn join_matches_trying_every_pair() {
    let old = |net: NetId, islands: &[Vec<Point>], out: &mut Vec<Rat>| {
        let mut joined = vec![false; islands.len()];
        joined[0] = true;
        for _ in 1..islands.len() {
            let mut best: Option<((bool, i128), usize, Point, Point)> = None;
            for (_, ia) in islands.iter().enumerate().filter(|(a, _)| joined[*a]) {
                for (b, ib) in islands.iter().enumerate().filter(|(b, _)| !joined[*b]) {
                    for &pa in ia {
                        for &pb in ib {
                            let (dx, dy) = ((pa.x - pb.x) as i128, (pa.y - pb.y) as i128);
                            let d = (pa == pb, dx * dx + dy * dy);
                            if best.is_none_or(|(bd, ..)| d < bd) {
                                best = Some((d, b, pa, pb));
                            }
                        }
                    }
                }
            }
            let Some((_, b, pa, pb)) = best else { break };
            joined[b] = true;
            out.push(Rat { net, a: pa, b: pb });
        }
    };
    let mut next = small();
    // On a grid this coarse many distances are equal. The later nets have islands with trees.
    for k in 0..40u32 {
        let net = NetId(k);
        let size = |i: usize| 1 + (i + k as usize) % 4 + if k > 20 && i % 5 == 0 { 30 } else { 0 };
        let islands: Vec<Vec<Point>> = (0..(2 + k as usize)).map(|i| (0..size(i)).map(|_| pt(next(), next())).collect()).collect();
        let (mut want, mut got) = (vec![], vec![]);
        old(net, &islands, &mut want);
        join(net, &points(&islands), &mut got);
        // Of equal lines the old way could take another one: the lengths are what count.
        let lengths = |rats: &[Rat]| rats.iter().map(|r| (r.a.x - r.b.x).pow(2) + (r.a.y - r.b.y).pow(2)).collect::<Vec<_>>();
        assert_eq!(lengths(&got), lengths(&want), "net {k}");
    }
}

#[test]
fn the_tree_finds_what_trying_every_end_finds() {
    let mut next = small();
    let mut end = |shift: Coord| {
        let a = pt(next() * 7 + next() + shift, next() * 7 + next());
        let b = if next() < 4 { a } else { a + pt(next() - 4, next() - 4) };
        End { a, b }
    };
    for k in 0..200 {
        let (a, b): (Vec<End>, Vec<End>) = ((0..1 + k % 40).map(|_| end(0)).collect(), (0..1 + k * 7 % 90).map(|_| end(k as Coord % 60)).collect());
        // A tree over only one side still gives the same line.
        let got = closest(&Island::new(a.clone()), &Island::new(b.clone()), None);
        assert_eq!(got, closest(&Island::plain(a.clone()), &Island::plain(b.clone()), None), "case {k}");
        // Nothing longer than the limit; one as long is still given.
        let length = got.unwrap().0;
        assert_eq!(closest(&Island::new(a.clone()), &Island::new(b.clone()), Some(length)), got, "case {k} at its own length");
    }
}

#[test]
fn join_joins_two_thousand_islands() {
    let islands: Vec<Vec<Point>> = (0..2_000).map(|i| vec![pt(i as Coord * 1000, (i % 17) as Coord * 1000)]).collect();
    let mut out = vec![];
    join(NetId(0), &points(&islands), &mut out);
    assert_eq!(out.len(), 1_999);
}

fn pad(id: u64, x: f64, y: f64, layer: u8) -> Item {
    let net = Some(NetId(0));
    let kind = pcb::Kind::Pad(Pad { name: "1".into(), at: pt(mm(x), mm(y)), angle: 0.0, layer: Layer::Copper(layer), shape: PadShape::Round, size: pt(mm(0.6), mm(0.6)), bottom: None, mid: None, expansion: Default::default(), hole: None, net });
    Item { id: Id(id), origin: None, net, kind }
}

fn track(id: u64, a: (f64, f64), b: (f64, f64), layer: u8) -> Item {
    let kind = pcb::Kind::Track { layer: Layer::Copper(layer), a: pt(mm(a.0), mm(a.1)), b: pt(mm(b.0), mm(b.1)), width: mm(0.2) };
    Item { id: Id(id), origin: None, net: Some(NetId(0)), kind }
}

fn board(items: Vec<Item>) -> Board {
    Board { nets: vec![Net { name: "A".into() }], items: items.into_iter().map(Into::into).collect(), ..Default::default() }
}

/// The one line of `b`, its leftmost (then lowest) end first.
fn line(b: &Board) -> (Point, Point) {
    let r = ratsnest(b);
    assert_eq!(r.len(), 1, "{r:?}");
    if (r[0].a.x, r[0].a.y) <= (r[0].b.x, r[0].b.y) { (r[0].a, r[0].b) } else { (r[0].b, r[0].a) }
}

#[test]
fn a_line_starts_where_a_partly_routed_track_ends() {
    let b = board(vec![pad(1, 0.0, 0.0, 0), track(2, (0.0, 0.0), (4.0, 0.0), 0), pad(3, 10.0, 0.0, 0)]);
    assert_eq!(line(&b), (pt(mm(4.0), 0), pt(mm(10.0), 0)));
    assert_eq!(pad_ratsnest(&b), [Rat { net: NetId(0), a: pt(0, 0), b: pt(mm(10.0), 0) }]);
    // Beside the track, the line meets it part way.
    let b = board(vec![pad(1, 0.0, 0.0, 0), track(2, (0.0, 0.0), (8.0, 0.0), 0), pad(3, 5.0, 2.0, 0)]);
    assert_eq!(line(&b), (pt(mm(5.0), 0), pt(mm(5.0), mm(2.0))));
}

#[test]
fn a_line_ends_at_a_via_and_not_at_a_pad_on_another_layer() {
    // A pad on the bottom, a bottom track on to a via, and a pad up and right of the via.
    let via = pcb::Via { at: pt(mm(1.0), mm(1.0)), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() };
    let via = Item { id: Id(3), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Via(via) };
    let b = board(vec![pad(1, 0.0, 0.0, 1), track(2, (0.0, 0.0), (1.0, 1.0), 1), via, pad(4, 5.0, 5.0, 0)]);
    assert_eq!(line(&b), (pt(mm(1.0), mm(1.0)), pt(mm(5.0), mm(5.0))));
}

#[test]
fn tracks_that_cross_on_two_layers_still_show_a_line() {
    let b = board(vec![pad(1, 0.0, 0.0, 0), track(2, (0.0, 0.0), (4.0, 0.0), 0), pad(3, 2.0, -3.0, 1), track(4, (2.0, -3.0), (2.0, 1.0), 1)]);
    let r = ratsnest(&b);
    assert_eq!(r.len(), 1);
    assert_ne!(r[0].a, r[0].b);
}
