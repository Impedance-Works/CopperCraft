//! How a harness connector is drawn, shared by the canvas and the sheet pictures: a curly brace
//! that gathers its signals into the harness, the signal names with a short tick at each entry, and
//! a mark on each wire saying which way the signal goes. The connector's box is not drawn; it is
//! still what is clicked and selected.

use crate::contact::{harness_entry_point, harness_entry_side, harness_exit_point};
use crate::geom::{Coord, Point, pt};
use crate::sch::{EM, Font, HarnessConnector, Item, Kind, LabelPlace, Side, parse_overbar, text_ems};
use crate::sch_look::{TEXT_GAP, TEXT_H, UNIT};

/// The brace's stroke.
pub const BRACE_W: Coord = 558_800;
/// The stroke of the ring on a signal whose direction is not known.
pub const RING_W: Coord = 228_600;
/// The wire stub inside the edge at each entry, and how far in the name starts.
const TICK: Coord = 4 * UNIT;
const NAME_IN: Coord = 6 * UNIT;
/// The brace is this deep where there is room, and at least the second deep where the box allows.
const BRACE_DEPTH: Coord = 10 * UNIT;
const BRACE_MIN: Coord = 2 * UNIT;
/// How far the brace's arms stand off the first and last entry, to clear the names, and how close
/// to a name an arm comes.
const ARM_OFF: Coord = 7 * UNIT;
const ARM_GAP: Coord = 3 * UNIT;

/// Which way a signal goes at a harness entry, seen from the sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Flow {
    /// The sheet sends it into the harness.
    In,
    /// The sheet takes it out of the harness.
    Out,
    Both,
    #[default]
    Unknown,
}

/// A harness connector's drawing in sheet coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct ConnectorLook {
    /// One open line whose middle point is the exit point.
    pub brace: Vec<Point>,
    pub ticks: Vec<[Point; 2]>,
    pub names: Vec<LabelPlace>,
    pub title: LabelPlace,
}

/// The mark on the wire at an entry.
#[derive(Debug, Clone, PartialEq)]
pub enum Mark {
    Arrows(Vec<[Point; 3]>),
    Ring(Point, Coord),
}

/// The unit step from an edge of `side` into the box.
fn inward(side: Side) -> Point {
    match side {
        Side::Left => pt(1, 0),
        Side::Right => pt(-1, 0),
        Side::Top => pt(0, -1),
        Side::Bottom => pt(0, 1),
    }
}

fn step(d: Point, n: Coord) -> Point {
    pt(d.x * n, d.y * n)
}

/// The drawing of `c`, its names in `font` (the sheet's).
pub fn connector(c: &HarnessConnector, font: &Font) -> ConnectorLook {
    let entries = harness_entry_side(c);
    let upright = matches!(c.side, Side::Top | Side::Bottom);
    let extent = if upright { c.size.y } else { c.size.x };
    let full = font.height();
    let longest = c.entries.iter().map(|e| text_ems(&parse_overbar(&e.name).0)).fold(0.0, f64::max);
    // The estimate is Arial's: a margin for wider faces.
    let wide = (longest * EM * full as f64 * 1.1) as Coord;
    // Room left for the brace beside the longest name; in a narrow connector the names shrink.
    let free = extent - NAME_IN - wide - UNIT / 2;
    let (size, depth, name_in) = if free >= BRACE_MIN {
        (full, free.clamp(BRACE_MIN, BRACE_DEPTH), NAME_IN)
    } else {
        // Too little depth even for the usual offsets: pull them in with the brace and the text.
        let depth = BRACE_MIN.min(extent.max(0));
        let span = (extent - depth - UNIT / 2).max(0);
        let name_in = NAME_IN.min(span / 3 * 2);
        let room = span - name_in;
        let size = if wide == 0 { full } else { ((full as f64 * room as f64 / wide as f64) as Coord).min(full) };
        (size, depth, name_in)
    };
    let tick = TICK * name_in / NAME_IN;

    let exit = harness_exit_point(c);
    // Along the edge: to the right for top and bottom exits, down for left and right.
    let along = if upright { pt(1, 0) } else { pt(0, -1) };
    let into = inward(c.side);
    let from_start = |p: Point| if upright { p.x - c.at.x } else { c.at.y - p.y };
    let out = from_start(exit);
    let k = depth / 2;
    let offsets = c.entries.iter().map(|e| e.offset);
    let edge = if upright { c.size.x } else { c.size.y };
    // Clear of the names where the box has room for it.
    let off = |room: Coord| ARM_OFF.min(room).max(tick);
    let lo = offsets.clone().min().map_or(out, |v| v - off(v)).min(out - 2 * k) - out;
    let hi = offsets.max().map_or(out, |v| v + off(edge - v)).max(out + 2 * k) - out;
    // Both arms run on towards the names, and stop just before the longer of the outer two.
    let (first, last) = (c.entries.iter().min_by_key(|e| e.offset), c.entries.iter().max_by_key(|e| e.offset));
    let outer = first.into_iter().chain(last).map(|e| text_ems(&parse_overbar(&e.name).0)).fold(0.0, f64::max);
    let arm = (extent - name_in - (outer * EM * size as f64 * 1.1) as Coord - ARM_GAP).max(depth);
    let p = |s: Coord, d: Coord| exit + step(along, s) + step(into, d);
    let mut brace = vec![p(lo, arm), p(lo, depth)];
    let curve = |b: &mut Vec<Point>, ctrl: (Coord, Coord), end: (Coord, Coord)| {
        let start = *b.last().unwrap_or(&exit);
        let (ctrl, end) = (p(ctrl.0, ctrl.1), p(end.0, end.1));
        for i in 1..=8 {
            let t = i as f64 / 8.0;
            let mix = |a: Coord, c: Coord, z: Coord| ((1.0 - t) * (1.0 - t) * a as f64 + 2.0 * (1.0 - t) * t * c as f64 + t * t * z as f64).round() as Coord;
            b.push(pt(mix(start.x, ctrl.x, end.x), mix(start.y, ctrl.y, end.y)));
        }
    };
    curve(&mut brace, (lo, k), (lo + k, k));
    brace.push(p(-k, k));
    curve(&mut brace, (0, k), (0, 0));
    curve(&mut brace, (0, k), (k, k));
    brace.push(p(hi - k, k));
    curve(&mut brace, (hi, k), (hi, depth));
    brace.push(p(hi, arm));

    let deeper = inward(entries);
    let angle = if upright { 90.0 } else { 0.0 };
    // Text hangs from the end at its edge: the left of left entries, the right of right ones,
    // and turned to read upwards for top and bottom ones.
    let anchor = (if matches!(entries, Side::Right | Side::Top) { 1.0 } else { 0.0 }, 0.5);
    let (mut ticks, mut names) = (vec![], vec![]);
    for e in &c.entries {
        let at = harness_entry_point(c, e);
        ticks.push([at, at + step(deeper, tick)]);
        names.push(LabelPlace { text: e.name.clone(), at: at + step(deeper, name_in), anchor, size, angle, flipped: false });
    }

    // The type name stands clear of the harness, on the exit side of the box, and small enough to
    // end before what sits above the connector.
    let (at, anchor) = match c.side {
        Side::Left => (c.at + pt(0, TEXT_GAP), (0.0, 0.0)),
        Side::Right => (c.at + pt(c.size.x, TEXT_GAP), (1.0, 0.0)),
        Side::Top => (pt(exit.x - TEXT_GAP, c.at.y + TEXT_GAP), (1.0, 0.0)),
        Side::Bottom => (pt(exit.x - TEXT_GAP, c.at.y - c.size.y - TEXT_GAP), (1.0, 1.0)),
    };
    let title = LabelPlace { text: c.type_name.clone(), at, anchor, size: full.min(TEXT_H), angle: 0.0, flipped: false };
    ConnectorLook { brace, ticks, names, title }
}

/// The mark for `flow` on the wire that leaves entry point `at` of a connector with its entries
/// on `side`.
pub fn mark(at: Point, side: Side, flow: Flow) -> Mark {
    let out = step(inward(side), -1);
    let across = pt(-out.y, out.x);
    // Distances in tenths of a unit.
    let p = |d: Coord, s: Coord| at + step(out, d * UNIT / 10) + step(across, s * UNIT / 10);
    // An arrow with its tip `tip` and its base `base` along the wire.
    let arrow = |tip: Coord, base: Coord| [p(tip, 0), p(base, 29), p(base, -29)];
    match flow {
        Flow::In => Mark::Arrows(vec![arrow(6, 76)]),
        Flow::Out => Mark::Arrows(vec![arrow(76, 6)]),
        Flow::Both => Mark::Arrows(vec![arrow(6, 49), arrow(102, 57)]),
        Flow::Unknown => Mark::Ring(at, UNIT * 18 / 10),
    }
}

/// The indices of `items` in the order they are drawn: harnesses and their connectors go under
/// the wires, names and ports, wherever the list has them.
pub fn draw_order<T: std::ops::Deref<Target = Item>>(items: &[T]) -> Vec<usize> {
    let harness = |i: &usize| matches!(items[*i].kind, Kind::HarnessConnector(_) | Kind::SignalHarness { .. });
    let (under, mut order): (Vec<usize>, Vec<usize>) = (0..items.len()).partition(harness);
    let wired = |i: &usize| {
        matches!(items[*i].kind, Kind::Wire { .. } | Kind::Bus { .. } | Kind::BusEntry { .. } | Kind::Junction { .. } | Kind::NetLabel(_) | Kind::PowerPort(_) | Kind::Port(_))
    };
    let at = order.iter().position(wired).unwrap_or(order.len());
    order.splice(at..at, under);
    order
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sch::HarnessEntry;

    fn mil(x: i64, y: i64) -> Point {
        pt(x * 25_400, y * 25_400)
    }

    fn connector_on(side: Side, width: i64) -> HarnessConnector {
        let entry = |name: &str, offset: i64| HarnessEntry { name: name.into(), offset: offset * 25_400 };
        let size = if matches!(side, Side::Left | Side::Right) { mil(width, 400) } else { mil(400, width) };
        HarnessConnector { at: mil(1000, 2000), size, type_name: "SPI".into(), side, entries: vec![entry("MLVDS_O_1", 100), entry("B", 300)], exit: None }
    }

    #[test]
    fn the_brace_tip_is_the_exit_point_on_every_side() {
        for side in [Side::Left, Side::Right, Side::Top, Side::Bottom] {
            let c = connector_on(side, 700);
            let look = connector(&c, &Font::default());
            let exit = harness_exit_point(&c);
            assert!(look.brace.contains(&exit), "{side:?}");
            assert_eq!(look.brace[look.brace.len() / 2], exit, "{side:?}");
            // Nothing of the brace is further out than the tip, and it ends before the entry edge.
            let into = inward(side);
            for q in &look.brace {
                let d = (q.x - exit.x) * into.x + (q.y - exit.y) * into.y;
                assert!((0..700 * 25_400 - NAME_IN).contains(&d), "{side:?} {d}");
            }
            assert_eq!(look.ticks[0][0], harness_entry_point(&c, &c.entries[0]));
        }
    }

    #[test]
    fn both_arms_of_the_brace_end_together_just_before_the_longer_outer_name() {
        for side in [Side::Left, Side::Right, Side::Top, Side::Bottom] {
            let mut c = connector_on(side, 1500);
            // A longer name between the outer two does not shorten the arms.
            c.entries.push(HarnessEntry { name: "A_MUCH_LONGER_NAME".into(), offset: 200 * 25_400 });
            let look = connector(&c, &Font::default());
            let (exit, into) = (harness_exit_point(&c), inward(side));
            let depth = |q: Point| (q - exit).dot(into);
            let (a, b) = (depth(look.brace[0]), depth(*look.brace.last().unwrap()));
            assert_eq!(a, b, "{side:?}");
            let length = (text_ems("MLVDS_O_1") * EM * look.names[0].size as f64) as i64;
            let gap = (depth(look.names[0].at) - a) as i64 - length;
            assert!((ARM_GAP..=ARM_GAP + length / 5).contains(&gap), "{side:?} {gap}");
        }
    }

    #[test]
    fn names_stay_clear_of_the_brace_in_a_narrow_connector() {
        for width in [150, 300, 500, 900] {
            for side in [Side::Left, Side::Right, Side::Top, Side::Bottom] {
                let c = connector_on(side, width);
                let look = connector(&c, &Font::default());
                let (exit, into) = (harness_exit_point(&c), inward(side));
                let depth = |q: Point| (q.x - exit.x) * into.x + (q.y - exit.y) * into.y;
                let brace = look.brace.iter().map(|q| depth(*q)).max().unwrap();
                for (n, e) in look.names.iter().zip(&c.entries) {
                    let length = (text_ems(&e.name) * EM * n.size as f64) as i64;
                    assert!(depth(n.at) - length >= brace, "{side:?} {width} mil: {}", e.name);
                }
            }
        }
    }

    #[test]
    fn names_stay_clear_in_shallow_connectors_and_small_fonts() {
        for font in [Font::default(), Font { size: 25_400, ..Default::default() }] {
            let full = font.height();
            for width in [0, 1, 5, 20, 40, 80, 100, 150] {
                for side in [Side::Left, Side::Right, Side::Top, Side::Bottom] {
                    let c = connector_on(side, width);
                    let look = connector(&c, &font);
                    let (exit, into) = (harness_exit_point(&c), inward(side));
                    let depth = |q: Point| (q.x - exit.x) * into.x + (q.y - exit.y) * into.y;
                    let brace = look.brace.iter().fold(0, |m, q| m.max(depth(*q)));
                    for (n, e) in look.names.iter().zip(&c.entries) {
                        let length = (text_ems(&e.name) * EM * n.size as f64) as i64;
                        let far = depth(n.at) - length;
                        assert!(far >= brace && far >= 0, "{side:?} {width} mil, font {full}: {} at {far} and {brace}", e.name);
                        assert!(n.size <= full, "{side:?} {width} mil, font {full}: text grew");
                    }
                    for tick in &look.ticks {
                        assert!(depth(tick[1]) >= 0, "{side:?} {width} mil: tick past the exit");
                    }
                }
            }
        }
    }

    #[test]
    fn blank_names_and_no_entries_stay_inside_a_shallow_connector() {
        for side in [Side::Left, Side::Right, Side::Top, Side::Bottom] {
            for width in [0, 1, 5, 20, 40] {
                for no_entries in [false, true] {
                    let mut c = connector_on(side, width);
                    if no_entries {
                        c.entries.clear();
                    } else {
                        c.entries.iter_mut().for_each(|e| e.name.clear());
                    }
                    let look = connector(&c, &Font::default());
                    let (exit, into) = (harness_exit_point(&c), inward(side));
                    let depth = |q: Point| (q.x - exit.x) * into.x + (q.y - exit.y) * into.y;
                    let extent = if matches!(side, Side::Left | Side::Right) { c.size.x } else { c.size.y };
                    for q in &look.brace {
                        assert!((0..=extent).contains(&depth(*q)), "{side:?} {width} mil, brace at {} of {extent}", depth(*q));
                    }
                    for n in &look.names {
                        assert!((0..=extent).contains(&depth(n.at)), "{side:?} {width} mil, name at {} of {extent}", depth(n.at));
                    }
                }
            }
        }
    }

    #[test]
    fn the_type_name_is_small_and_clear_of_the_box() {
        for height in [0, 25_400, 10_000_000] {
            let font = Font { size: height, ..Default::default() };
            for side in [Side::Left, Side::Right, Side::Top, Side::Bottom] {
                let mut c = connector_on(side, 700);
                c.exit = Some(123_000);
                let look = connector(&c, &font);
                assert_eq!(look.title.size, font.height().min(TEXT_H), "{side:?} {height}");
                let (top, bottom, t) = (c.at.y, c.at.y - c.size.y, &look.title);
                match side {
                    Side::Left => assert!(t.at.y > top && t.anchor == (0.0, 0.0), "{side:?}"),
                    Side::Right => assert!(t.at.x == c.at.x + c.size.x && t.at.y > top && t.anchor == (1.0, 0.0), "{side:?}"),
                    Side::Top => assert!(t.at.y > top && t.at.x < harness_exit_point(&c).x && t.anchor == (1.0, 0.0), "{side:?}"),
                    Side::Bottom => assert!(t.at.y < bottom && t.at.x < harness_exit_point(&c).x && t.anchor == (1.0, 1.0), "{side:?}"),
                }
            }
        }
    }

    #[test]
    fn marks_follow_the_entries_on_every_side() {
        for side in [Side::Left, Side::Right, Side::Top, Side::Bottom] {
            let at = mil(0, 0);
            let out = step(inward(side), -1);
            let along = |m: Mark| match m {
                Mark::Arrows(a) => a[0].iter().map(|q| (*q - at).dot(out)).collect::<Vec<_>>(),
                Mark::Ring(..) => vec![],
            };
            let inside = along(mark(at, side, Flow::In));
            assert!(inside.len() == 3 && inside[0] < inside[1] && inside[0] < inside[2], "{side:?}");
            let outside = along(mark(at, side, Flow::Out));
            assert!(outside.len() == 3 && outside[0] > outside[1] && outside[0] > outside[2], "{side:?}");
            assert!(matches!(mark(at, side, Flow::Both), Mark::Arrows(a) if a.len() == 2), "{side:?}");
            assert_eq!(mark(at, side, Flow::Unknown), Mark::Ring(at, UNIT * 18 / 10), "{side:?}");
        }
    }

    #[test]
    fn arrows_point_the_way_the_signal_goes() {
        let at = mil(0, 0);
        let tip = |f| match mark(at, Side::Right, f) {
            Mark::Arrows(a) => a.iter().map(|t| (t[0].x, t[1].x)).collect::<Vec<_>>(),
            Mark::Ring(..) => vec![],
        };
        // Entries on the right: the wire runs right, into the connector is leftwards.
        assert!(tip(Flow::In)[0].0 < tip(Flow::In)[0].1);
        assert!(tip(Flow::Out)[0].0 > tip(Flow::Out)[0].1);
        let both = tip(Flow::Both);
        assert!(both.len() == 2 && both[0].0 < both[0].1 && both[1].0 > both[1].1);
        assert_eq!(mark(at, Side::Right, Flow::Unknown), Mark::Ring(at, UNIT * 18 / 10));
    }

    #[test]
    fn harnesses_are_drawn_under_wires_and_names() {
        let item = |kind| std::sync::Arc::new(Item { id: crate::Id(1), origin: None, style: Default::default(), kind });
        let line = vec![mil(0, 0), mil(100, 0)];
        let items = vec![
            item(Kind::NoErc { at: mil(0, 0), violation: None }),
            item(Kind::Wire { points: line.clone(), style: Default::default() }),
            item(Kind::Junction { at: mil(0, 0) }),
            item(Kind::SignalHarness { points: line, name: String::new(), width: None }),
        ];
        assert_eq!(draw_order(&items), [0, 3, 1, 2]);
    }
}
