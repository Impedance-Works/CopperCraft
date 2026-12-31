//! The pads and vias that a new file's planes cut off are those that are cut in the file read back.

use super::*;
use coppercraft_model::pcb::{Hole, NetId, Pad, PadShape, PourConnect, Rule, RuleKind, Via};
use std::collections::BTreeSet;

const PLANE: Layer = Layer::Copper(3);

fn of_net(id: u64, net: u32, kind: Kind) -> Item {
    Item { id: Id(id), origin: None, net: Some(NetId(net)), kind }
}

/// A round pad or via at `at`, `size` mil across with a hole of `hole` mil.
fn drilled(id: u64, net: u32, at: At, size: i32, hole: i32, pad: bool) -> Item {
    let (at, d, h) = (pt(nm(at.0), nm(at.1)), nm(size), nm(hole));
    of_net(id, net, if pad {
        Kind::Pad(Pad { name: "1".into(), at, angle: 0.0, layer: Layer::MultiLayer, shape: PadShape::Round, size: pt(d, d), bottom: None, mid: None, mid_layers: None, expansion: Default::default(), hole: Some(Hole { diameter: h, slot: None, plated: true }), net: Some(NetId(net)) })
    } else {
        Kind::Via(Via { at, diameter: d, hole: h, from: Layer::Copper(0), to: Layer::Copper(4), mask: Default::default() })
    })
}

/// [`made`] with `items` for its holes, and its pours joining pads and vias as `how` says.
fn board(name: &str, items: Vec<Item>, how: Option<PourConnect>) -> Project {
    let mut p = made(name);
    let b = &mut p.boards[0];
    b.items.retain(|i| !matches!(i.kind, Kind::Via(_)));
    b.items.extend(items.into_iter().map(Into::into));
    for i in &mut b.items {
        let largest = i.id == Id(9001);
        if let Kind::Pour(q) = &mut i.kind {
            q.order = u32::from(largest);
            (q.settings.pads, q.settings.vias) = (how, how);
        }
    }
    coppercraft_pour::repour_all(b).unwrap();
    p
}

/// The piece of copper of `net` on `layer` that a circle meets, and how far it reaches. An error when
/// the circle only just meets it, or only just does not.
fn piece(b: &Board, layer: Layer, net: NetId, at: Point, radius: Coord) -> Result<Option<(usize, Coord)>, ()> {
    let fills = b.items.iter().filter_map(|i| if let Kind::Pour(p) = &i.kind { (p.layer == layer && p.net.or(i.net) == Some(net)).then_some(&p.fill) } else { None }).flatten();
    let near: Vec<(usize, &Polygon)> = fills.enumerate().filter(|(_, f)| f.bbox().inflate(2 * radius).contains(at)).collect();
    let meets = |r: Coord| {
        let ring = Polygon::new((0..64).map(|k| f64::from(k) * std::f64::consts::TAU / 64.0).map(|a| pt(at.x + (r as f64 * a.cos()) as Coord, at.y + (r as f64 * a.sin()) as Coord)).collect());
        let all = mm2(std::slice::from_ref(&ring));
        near.iter().find(|(_, f)| all - mm2(&without(std::slice::from_ref(&ring), std::slice::from_ref(f))) > 1e-9).map(|&(n, f)| (n, f.bbox().max.x - f.bbox().min.x + f.bbox().max.y - f.bbox().min.y))
    };
    let (less, more) = (meets(radius - 6_000), meets(radius + 6_000));
    if less.map(|p| p.0) == more.map(|p| p.0) { Ok(more) } else { Err(()) }
}

/// Where the holes are that the check of `p`'s new file names, and those cut in the file read back.
/// Holes that only just meet copper are in neither, and are counted.
fn named_and_cut(name: &str, p: &Project) -> (BTreeSet<String>, BTreeSet<String>, usize) {
    let (files, report) = render_new(p).unwrap();
    let doc = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
    let back = read(&folder(name), &doc);
    let (b, back) = (&p.boards[0], &back.boards[0]);
    let to = back.stack.layers.iter().filter(|l| l.kind == StackKind::Plane).nth(1).unwrap().layer.unwrap();
    let place = |at: Point| format!("at {:.3}, {:.3} mm", at.x as f64 / 1e6, at.y as f64 / 1e6);
    let (mut holes, mut unsure) = (vec![], BTreeSet::new());
    for i in &b.items {
        let (at, size, hole) = match &i.kind {
            Kind::Via(v) => (v.at, v.diameter, v.hole),
            Kind::Pad(v) => (v.at, v.size.x, v.hole.as_ref().unwrap().diameter),
            _ => continue,
        };
        let net = i.net.unwrap();
        match (piece(b, PLANE, net, at, size / 2), piece(back, to, net, at, hole / 2)) {
            (Ok(here), Ok(there)) => holes.extend(here.map(|h| ((net, h), there, place(at)))),
            _ => drop(unsure.insert(place(at))),
        }
    }
    // The largest piece is the net, if it is no scrap round a hole.
    let mut main = BTreeMap::new();
    for (here, there, _) in &holes {
        let best = main.entry(*here).or_insert(None);
        *best = (*best).max(there.map(|(n, reach)| (reach, n)).filter(|(reach, _)| 2 * reach >= here.1.1));
    }
    let cut = holes.iter().filter(|(here, there, _)| main[here].is_none() || there.map(|(n, reach)| (reach, n)) != main[here]).map(|h| h.2.clone()).collect();
    let named = report.planes.iter().flat_map(|n| coppercraft_drc::cut_off(&n.here, &n.there().unwrap()).unwrap()).flat_map(|c| c.holes);
    let named = named.map(|h| h[h.find("at ").unwrap()..].to_string()).filter(|h| !unsure.contains(h)).collect();
    (named, cut, unsure.len())
}

/// Holes in the middle of ever wider gaps between two keepouts.
fn gaps(size: i32, hole: i32, pads: bool) -> Vec<Item> {
    (0..36).flat_map(|n| {
        let (x, y, e, id) = (250 + n % 6 * 500, 1450 + n / 6 * 250, 8 + n * 2, n as u64);
        [keepout(9100 + id, PLANE, &rect(x - 150, y - 100, x - e, y + 100)), keepout(9200 + id, PLANE, &rect(x + e, y - 100, x + 150, y + 100)), drilled(100 + id, 0, (x, y), size, hole, pads)]
    }).collect()
}

const RELIEF: Option<PourConnect> = Some(PourConnect::Relief { spokes: 4, angle: 45.0, width: 254_000, air_gap: 254_000 });

fn check(name: &str, p: &Project, least: usize) {
    let (named, cut, unsure) = named_and_cut(name, p);
    assert_eq!(named, cut, "{name}");
    assert!(cut.len() >= least && unsure <= 3, "{name}: {} cut, {unsure} not sure", cut.len());
}

#[test]
fn a_pad_between_two_keepouts_is_named_when_they_cut_its_spokes() {
    check("cut-pads", &board("cut-pads-made", gaps(70, 40, true), None), 10);
}

#[test]
fn a_via_with_a_relief_between_two_keepouts_is_named() {
    check("cut-relief", &board("cut-relief-made", gaps(24, 12, false), RELIEF), 3);
}

/// A board with a connect rule of its own gets none for its vias, so Altium gives those a relief.
#[test]
fn a_via_joined_directly_here_is_named_when_the_file_gives_it_a_relief() {
    let mut p = board("cut-direct-made", gaps(24, 12, false), Some(PourConnect::Direct));
    check("cut-direct-rule", &p, 0);
    let mut rule = Rule::new(RuleKind::PlaneConnect, "Mine", 1);
    rule.set_scope1("InNet('OTHER')");
    rule.set("PLANECONNECTSTYLE", "Direct");
    p.boards[0].rules.push(rule);
    check("cut-direct", &p, 5);
}

/// A net whose only two holes both lose the plane: neither is the net, so both are named.
#[test]
fn when_every_hole_is_cut_off_each_is_named() {
    let items = gaps(70, 40, true).into_iter().filter(|i| [109, 110].contains(&i.id.0) || [9109, 9110, 9209, 9210].contains(&i.id.0)).collect();
    check("cut-all", &board("cut-all-made", items, None), 2);
}

#[test]
fn on_random_boards_the_holes_named_are_those_cut_in_the_file() {
    let mut s = 0x9E37_79B9_7F4A_7C15_u64;
    let mut r = |n: i32| {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s % n as u64) as i32
    };
    let (mut all, mut cut_, mut unsure_) = (0, 0, 0);
    for k in 0..40 {
        let (mut items, mut at): (Vec<Item>, Vec<At>) = (vec![], vec![]);
        for n in 0..2 + r(8) {
            let (x, y, w, h, id) = (r(2900), r(2900), 40 + r(700), 40 + r(700), 9100 + n as u64);
            items.push(match r(4) {
                0 => Item { id: Id(id), origin: None, net: None, kind: Kind::Track { layer: Layer::KeepOut, a: pt(nm(x), nm(y)), b: pt(nm(x + w), nm(y + h)), width: nm(5 + r(60)) } },
                1 => keepout(id, PLANE, &[(x, y), (x + w, y), (x + w / 2, y + h)]),
                _ => keepout(id, PLANE, &rect(x, y, x + w, y + h)),
            });
            // Another beside it, with a hole in the gap between them.
            if r(2) == 0 {
                let gap = 30 + r(60);
                items.push(keepout(id + 100, PLANE, &rect(x + w + gap, y, x + w + gap + 200, y + h)));
                at.push(((x + w + gap / 2).clamp(60, 2940), (y + h / 2).clamp(60, 2940)));
            }
            // Holes at its edges, and some close to each other.
            for (dx, dy) in [(0, r(h)), (w, r(h)), (r(w), 0), (r(w), h), (w + 50, r(h)), (w + 50, r(h))] {
                at.push(((x + dx + r(60) - 30).clamp(60, 2940), (y + dy + r(60) - 30).clamp(60, 2940)));
            }
        }
        // Pads that touch would join each other without the plane.
        let mut placed: Vec<At> = vec![];
        for p in at {
            if placed.iter().all(|q| (p.0 - q.0).pow(2) + (p.1 - q.1).pow(2) > 95 * 95) {
                let vcc = ((400..1200).contains(&p.0) && (400..1200).contains(&p.1)) != (r(5) == 0);
                let (pad, id) = (r(3) == 0, 100 + placed.len() as u64);
                items.push(if pad { drilled(id, vcc.into(), p, 60 + r(30), 30 + r(12), true) } else { drilled(id, vcc.into(), p, 24 + r(30), 10 + r(10), false) });
                placed.push(p);
            }
        }
        let how = [None, Some(PourConnect::Direct), RELIEF][r(3) as usize];
        let (named, cut, unsure) = named_and_cut(&format!("cut-random{k}"), &board("cut-random", items, how));
        assert_eq!(named, cut, "board {k}");
        (all, cut_, unsure_) = (all + placed.len(), cut_ + cut.len(), unsure_ + unsure);
    }
    println!("{all} holes, {cut_} cut, {unsure_} not sure");
    assert!(cut_ >= 10 && unsure_ * 20 < all, "{all} holes, {cut_} cut, {unsure_} not sure");
}
