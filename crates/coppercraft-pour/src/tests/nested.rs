//! A pour that lies wholly inside another on its layer fills before it, whatever their numbers.

use super::*;

const TOP: Layer = Layer::Copper(0);

/// A pour of `net` between two corners in millimetres, with a number in the order, that keeps its islands.
fn add(b: &mut Board, layer: Layer, net: u32, [x0, y0, x1, y1]: [f64; 4], order: u32) -> Id {
    let id = add_pour(b, layer, Some(NetId(net)), pt(mm(x0), mm(y0)), pt(mm(x1), mm(y1)));
    edit(b, id, |p| (p.order, p.remove_islands) = (order, false));
    id
}

fn edit(b: &mut Board, id: Id, f: impl Fn(&mut Pour)) {
    b.items.iter_mut().filter(|i| i.id == id).for_each(|i| if let Kind::Pour(p) = &mut i.kind { f(p) });
}

fn mm2(b: &Board, id: Id) -> f64 {
    to_mm2(area(stored(b, id)))
}

/// Every pour poured afresh gives what is stored, and nothing is out of date or blocked.
fn settled(b: &Board) {
    let mut all = b.clone();
    repour_all(&mut all).unwrap();
    assert!(poured(b) == poured(&all), "a full repour gives other fills");
    assert_eq!((stale(b), blocked(b)), (vec![], vec![]));
}

#[test]
fn an_inner_pour_keeps_its_copper_in_either_order() {
    let mut fills = vec![];
    for (inner, outer) in [(0, 1), (1, 0), (3, 3)] {
        for inner_first in [true, false] {
            let mut b = plain();
            let (small, big) = ([5.0, 5.0, 15.0, 15.0], [0.0, 0.0, 20.0, 20.0]);
            let (i, o) = if inner_first {
                let i = add(&mut b, TOP, 1, small, inner);
                (i, add(&mut b, TOP, 0, big, outer))
            } else {
                let o = add(&mut b, TOP, 0, big, outer);
                (add(&mut b, TOP, 1, small, inner), o)
            };
            assert_eq!((pour_ids(&b), claim_order(&b), enclosed(&b)), (vec![i, o], vec![i, o], [(i, vec![o])].into()));
            repour_all(&mut b).unwrap();
            settled(&b);
            assert!(mm2(&b, i) > 99.0 && mm2(&b, o) > 200.0, "{} {}", mm2(&b, i), mm2(&b, o));
            fills.push((stored(&b, i).to_vec(), stored(&b, o).to_vec()));
        }
    }
    assert!(fills.windows(2).all(|w| w[0] == w[1]), "the numbers change the copper");
}

#[test]
fn three_nested_pours_fill_from_the_inside_out() {
    for orders in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
        let mut b = plain();
        let o = add(&mut b, TOP, 0, [0.0, 0.0, 30.0, 30.0], orders[0]);
        let m = add(&mut b, TOP, 1, [5.0, 5.0, 25.0, 25.0], orders[1]);
        let i = add(&mut b, TOP, 2, [10.0, 10.0, 20.0, 20.0], orders[2]);
        assert_eq!(pour_ids(&b), [i, m, o], "{orders:?}");
        let inside = enclosed(&b);
        assert!(inside[&i] == [m, o] && inside[&m] == [o] && inside.len() == 2, "{inside:?}");
        repour_all(&mut b).unwrap();
        settled(&b);
        assert!(mm2(&b, i) > 99.0 && mm2(&b, m) > 250.0 && mm2(&b, o) > 400.0, "{orders:?}");
    }
}

/// Where two only partly overlap, or have one outline, or are on two layers, the number decides.
#[test]
fn the_number_decides_between_pours_that_are_not_nested() {
    let square = [5.0, 5.0, 15.0, 15.0];
    for (other, layer) in [([10.0, 0.0, 30.0, 20.0], TOP), (square, TOP), ([0.0, 0.0, 30.0, 30.0], Layer::Copper(1))] {
        for (a, z) in [(0, 1), (1, 0)] {
            let mut b = plain();
            let one = add(&mut b, TOP, 1, square, a);
            let two = add(&mut b, layer, 0, other, z);
            assert_eq!(pour_ids(&b), if a < z { [one, two] } else { [two, one] });
            assert!(enclosed(&b).is_empty());
            repour_all(&mut b).unwrap();
            if layer == TOP {
                assert!(mm2(&b, if a < z { one } else { two }) > 99.0 && (mm2(&b, one) > 99.0) == (a < z), "{other:?}");
            }
        }
    }
}

/// What a hand-set order between partly overlapping pours says still holds when one of them has a
/// pour inside it; that one goes just before the pour round it.
#[test]
fn an_inner_pour_moves_no_other() {
    let mut b = plain();
    let first = add(&mut b, TOP, 2, [18.0, 0.0, 30.0, 20.0], 0);
    let outer = add(&mut b, TOP, 0, [0.0, 0.0, 20.0, 20.0], 1);
    let last = add(&mut b, TOP, 3, [0.0, 18.0, 20.0, 30.0], 2);
    let inner = add(&mut b, TOP, 1, [5.0, 5.0, 10.0, 10.0], 3);
    assert_eq!(pour_ids(&b), [first, inner, outer, last]);
    repour_all(&mut b).unwrap();
    settled(&b);
    // New numbers that change nothing between any two that meet leave them all as poured.
    set_orders(&mut b, &[(inner, 0), (first, 1), (outer, 2), (last, 3)]);
    assert_eq!(stale(&b), []);
}

/// A pour in the notch of another is outside it, though its box is within the other's.
#[test]
fn a_pour_in_a_notch_is_not_inside() {
    let mut b = plain();
    let c = add(&mut b, TOP, 0, [0.0, 0.0, 30.0, 30.0], 0);
    edit(&mut b, c, |p| p.outline = [(0.0, 0.0), (30.0, 0.0), (30.0, 8.0), (8.0, 8.0), (8.0, 22.0), (30.0, 22.0), (30.0, 30.0), (0.0, 30.0)].map(|(x, y)| pt(mm(x), mm(y))).to_vec());
    let notch = add(&mut b, TOP, 1, [10.0, 10.0, 28.0, 20.0], 1);
    // All its corners are on the other, but not its middle.
    let across = add(&mut b, TOP, 2, [20.0, 2.0, 25.0, 28.0], 2);
    assert_eq!((pour_ids(&b), enclosed(&b).len()), (vec![c, notch, across], 0));
}

#[test]
fn a_cutout_keeps_both_out() {
    let mut b = plain();
    let o = add(&mut b, TOP, 0, [0.0, 0.0, 20.0, 20.0], 0);
    let i = add(&mut b, TOP, 1, [5.0, 5.0, 15.0, 15.0], 1);
    let id = next_id(&b);
    let polygon = Polygon::new([(3.0, 8.0), (8.0, 8.0), (8.0, 12.0), (3.0, 12.0)].map(|(x, y)| pt(mm(x), mm(y))).to_vec());
    b.items.push(Item { id, origin: None, net: None, kind: Kind::Region { layer: TOP, polygon, kind: RegionKind::Cutout } }.into());
    repour_all(&mut b).unwrap();
    settled(&b);
    for (x, y, want) in [(4.0, 10.0, [false, false]), (7.0, 10.0, [false, false]), (10.0, 10.0, [true, false]), (2.0, 2.0, [false, true])] {
        assert_eq!([i, o].map(|p| inside(stored(&b, p), pt(mm(x), mm(y)))), want, "{x} {y}");
    }
}

/// An edit near the inner pour refills what a full repour would.
#[test]
fn repouring_what_changed_agrees_with_repouring_all() {
    let mut b = plain();
    let o = add(&mut b, TOP, 0, [0.0, 0.0, 20.0, 20.0], 0);
    let i = add(&mut b, TOP, 1, [5.0, 5.0, 15.0, 15.0], 1);
    repour_all(&mut b).unwrap();
    let s = Settings::from_board(&b);
    track(&mut b, TOP, Some(NetId(2)), pt(mm(4.0), mm(9.0)), pt(mm(8.0), mm(9.0)), mm(0.3));
    assert_eq!(repour_changed(&mut b, &[o, i], &s).unwrap(), [i, o]);
    settled(&b);
    // Moved out over the edge, it is no longer inside, and its number counts.
    edit(&mut b, i, |p| p.outline.iter_mut().for_each(|q| q.x += mm(10.0)));
    assert_eq!(pour_ids(&b), [o, i]);
    repour_changed(&mut b, &[o, i], &s).unwrap();
    settled(&b);
    assert!(mm2(&b, i) < 60.0);
}

/// Inside a pour of its own net the number decides, as nothing is taken from it: poured first, it
/// would have no copper to join yet and go as dead. Two of no net are not one net.
#[test]
fn an_inner_pour_of_the_same_net_goes_by_its_number() {
    let mut b = plain();
    let o = add(&mut b, TOP, 1, [0.0, 0.0, 10.0, 8.0], 0);
    let i = add(&mut b, TOP, 1, [2.5, 2.0, 7.5, 6.0], 1);
    for (id, width) in [(o, 1.0), (i, 0.1)] {
        edit(&mut b, id, |p| (p.remove_islands, p.settings.min_width) = (true, Some(mm(width))));
    }
    track(&mut b, TOP, Some(NetId(1)), pt(mm(1.0), mm(1.0)), pt(mm(2.0), mm(1.0)), mm(0.2));
    // A channel 0.5 mm wide, which only the inner pour can fill.
    for y in [3.546, 4.754] {
        track(&mut b, TOP, Some(NetId(2)), pt(mm(3.2), mm(y)), pt(mm(6.8), mm(y)), mm(0.2));
    }
    repour_all(&mut b).unwrap();
    assert!(mm2(&b, i) > 10.0 && inside(stored(&b, i), pt(mm(5.0), mm(4.15))), "{}", mm2(&b, i));
    assert_eq!((pour_ids(&b), enclosed(&b).len()), (vec![o, i], 0));
    settled(&b);
    [o, i].iter().for_each(|id| edit(&mut b, *id, |p| p.net = None));
    assert_eq!((pour_ids(&b), enclosed(&b)), (vec![i, o], [(i, vec![o])].into()));
}

/// On an internal plane the smaller pour takes its area by itself: the order stays by number.
#[test]
fn a_split_of_a_plane_is_not_moved() {
    let mut b = plane_board();
    let o = add(&mut b, Layer::Plane(0), 0, [0.0, 0.0, 10.0, 10.0], 0);
    let i = add(&mut b, Layer::Plane(0), 1, [2.0, 2.0, 6.0, 6.0], 1);
    assert_eq!((pour_ids(&b), claim_order(&b), enclosed(&b).len()), (vec![o, i], vec![i, o], 0));
}

/// Pieces under the smallest island go, joined to the net or not; without one none does.
#[test]
fn a_smallest_island_drops_the_pieces_below_it() {
    let mut b = plain();
    let p = add(&mut b, TOP, 0, [0.0, 0.0, 20.0, 10.0], 0);
    track(&mut b, TOP, Some(NetId(1)), pt(mm(2.0), mm(-1.0)), pt(mm(2.0), mm(11.0)), mm(0.3));
    repour_all(&mut b).unwrap();
    let (was, hash) = (stored(&b, p).len(), poured(&b)[0].1);
    assert_eq!(was, 2);
    edit(&mut b, p, |p| p.settings.min_island = Some(50_000_000_000_000));
    assert_eq!(stale(&b), [p]);
    repour_all(&mut b).unwrap();
    assert!(stored(&b, p).len() == 1 && mm2(&b, p) > 150.0);
    edit(&mut b, p, |p| p.settings.min_island = None);
    repour_all(&mut b).unwrap();
    assert_eq!((stored(&b, p).len(), poured(&b)[0].1), (2, hash));
}

/// Copper of no net joins nothing. It goes only where the pour asks for that.
#[test]
fn a_no_net_pour_drops_its_dead_copper_only_when_asked() {
    let mut b = plain();
    let id = add_pour(&mut b, TOP, None, pt(0, 0), pt(mm(10.0), mm(10.0)));
    repour_all(&mut b).unwrap();
    assert!(mm2(&b, id) > 99.0);
    for (dead, islands, filled) in [(true, true, false), (true, false, true), (false, true, true)] {
        edit(&mut b, id, |p| (p.settings.remove_dead, p.remove_islands) = (dead, islands));
        repour_all(&mut b).unwrap();
        assert_eq!((!stored(&b, id).is_empty(), stale(&b)), (filled, vec![]), "{dead} {islands}");
    }
    // On a net it says nothing.
    edit(&mut b, id, |p| (p.settings.remove_dead, p.remove_islands, p.net) = (true, false, Some(NetId(0))));
    repour_all(&mut b).unwrap();
    assert!(mm2(&b, id) > 99.0);
}

/// A pour inside the doubly wound middle of a self-crossing outline fills before it, whatever
/// their numbers say.
#[test]
fn a_pour_inside_a_self_crossing_outline_fills_before_it() {
    let mut b = plain();
    let outer = add(&mut b, TOP, 0, [0.0, 0.0, 1.0, 1.0], 0);
    edit(&mut b, outer, |p| p.outline = (0..5).map(|k| Point::polar(Point::ZERO, mm(10.0), 90.0 + k as f64 * 144.0)).collect());
    let inner = add(&mut b, TOP, 1, [-0.5, -0.5, 0.5, 0.5], 1);
    assert_eq!((pour_ids(&b), enclosed(&b)), (vec![inner, outer], [(inner, vec![outer])].into()));
    repour_all(&mut b).unwrap();
    settled(&b);
    assert!(mm2(&b, inner) > 0.5 && mm2(&b, outer) > 50.0, "inner {} outer {}", mm2(&b, inner), mm2(&b, outer));
}

/// A second pour of one net joins the finished fill of an earlier pour of that net only when that
/// pour is poured before it in the pour order.
#[test]
fn overlapping_pours_of_one_net_join_by_order() {
    for earlier_first in [true, false] {
        let mut b = plain();
        let first = add_pour(&mut b, TOP, Some(NetId(1)), pt(0, 0), pt(mm(10.0), mm(10.0)));
        track(&mut b, TOP, Some(NetId(1)), pt(mm(1.0), mm(1.0)), pt(mm(2.0), mm(1.0)), mm(0.2));
        let second = add_pour(&mut b, TOP, Some(NetId(1)), pt(mm(5.0), 0), pt(mm(15.0), mm(10.0)));
        edit(&mut b, first, |p| p.order = u32::from(!earlier_first));
        edit(&mut b, second, |p| p.order = u32::from(earlier_first));
        repour_all(&mut b).unwrap();
        assert!(mm2(&b, first) > 90.0, "earlier first {earlier_first}: {}", mm2(&b, first));
        assert_eq!(mm2(&b, second) > 90.0, earlier_first, "earlier first {earlier_first}: {}", mm2(&b, second));
    }
}

/// Fills that touch along an edge are joined.
#[test]
fn a_pour_touching_an_earlier_one_of_its_net_is_joined() {
    let mut b = plain();
    let left = add_pour(&mut b, TOP, Some(NetId(1)), pt(0, 0), pt(mm(10.0), mm(10.0)));
    track(&mut b, TOP, Some(NetId(1)), pt(mm(1.0), mm(1.0)), pt(mm(2.0), mm(1.0)), mm(0.2));
    let right = add_pour(&mut b, TOP, Some(NetId(1)), pt(mm(10.0), 0), pt(mm(20.0), mm(10.0)));
    edit(&mut b, right, |p| p.order = 1);
    repour_all(&mut b).unwrap();
    assert!(mm2(&b, left) > 90.0);
    assert!(mm2(&b, right) > 90.0, "touching the earlier fill joins it: {}", mm2(&b, right));
}

/// Fills that only would touch if another net's clearance were not there are not joined.
#[test]
fn a_pour_does_not_join_across_another_nets_clearance() {
    let mut b = plain();
    let left = add_pour(&mut b, TOP, Some(NetId(1)), pt(0, 0), pt(mm(10.0), mm(10.0)));
    track(&mut b, TOP, Some(NetId(1)), pt(mm(1.0), mm(1.0)), pt(mm(2.0), mm(1.0)), mm(0.2));
    let right = add_pour(&mut b, TOP, Some(NetId(1)), pt(mm(10.0), 0), pt(mm(20.0), mm(10.0)));
    edit(&mut b, right, |p| p.order = 1);
    track(&mut b, TOP, Some(NetId(0)), pt(mm(10.0), mm(-1.0)), pt(mm(10.0), mm(11.0)), mm(0.2));
    repour_all(&mut b).unwrap();
    assert!(mm2(&b, left) > 80.0, "{}", mm2(&b, left));
    assert!(stored(&b, right).is_empty(), "the fills only meet if the clearance were not there");
}

/// Pours of one net that touch nothing are separate islands.
#[test]
fn touching_nothing_leaves_a_pour_empty() {
    let mut b = plain();
    let left = add_pour(&mut b, TOP, Some(NetId(1)), pt(0, 0), pt(mm(10.0), mm(10.0)));
    track(&mut b, TOP, Some(NetId(1)), pt(mm(1.0), mm(1.0)), pt(mm(2.0), mm(1.0)), mm(0.2));
    let right = add_pour(&mut b, TOP, Some(NetId(1)), pt(mm(11.0), 0), pt(mm(20.0), mm(10.0)));
    edit(&mut b, right, |p| p.order = 1);
    repour_all(&mut b).unwrap();
    assert!(mm2(&b, left) > 90.0);
    assert!(stored(&b, right).is_empty(), "a gap leaves the second pour floating");
}

/// An earlier pour that is empty joins nothing.
#[test]
fn a_pour_does_not_join_an_earlier_one_that_is_empty() {
    let mut b = plain();
    let first = add_pour(&mut b, TOP, Some(NetId(1)), pt(0, 0), pt(mm(10.0), mm(10.0)));
    let second = add_pour(&mut b, TOP, Some(NetId(1)), pt(mm(5.0), 0), pt(mm(15.0), mm(10.0)));
    edit(&mut b, second, |p| p.order = 1);
    repour_all(&mut b).unwrap();
    assert!(stored(&b, first).is_empty());
    assert!(stored(&b, second).is_empty(), "an empty earlier pour joins nothing");
}

/// A change to an earlier pour's fill puts a later pour that joins it out of date.
#[test]
fn a_change_to_an_earlier_pour_puts_the_later_one_out_of_date() {
    let mut b = plain();
    let a = add_pour(&mut b, TOP, Some(NetId(1)), pt(0, 0), pt(mm(10.0), mm(10.0)));
    track(&mut b, TOP, Some(NetId(1)), pt(mm(1.0), mm(1.0)), pt(mm(2.0), mm(1.0)), mm(0.2));
    let later = add_pour(&mut b, TOP, Some(NetId(1)), pt(mm(5.0), 0), pt(mm(15.0), mm(10.0)));
    edit(&mut b, later, |p| p.order = 1);
    repour_all(&mut b).unwrap();
    assert!(mm2(&b, later) > 90.0);
    edit(&mut b, a, |p| p.outline = vec![pt(0, 0), pt(mm(4.0), 0), pt(mm(4.0), mm(10.0)), pt(0, mm(10.0))]);
    let s = Settings::from_board(&b);
    repour(&mut b, a, &s).unwrap();
    assert!(stale(&b).contains(&later), "a changed earlier fill makes the later pour out of date");
    repour(&mut b, later, &s).unwrap();
    assert!(stored(&b, later).is_empty(), "the later pour no longer reaches it");
    assert!(stale(&b).is_empty());
}

/// Pours of one net join along a chain, each to the pour just before it.
#[test]
fn three_pours_of_one_net_join_in_a_chain() {
    let mut b = plain();
    let a = add_pour(&mut b, TOP, Some(NetId(1)), pt(0, 0), pt(mm(10.0), mm(10.0)));
    track(&mut b, TOP, Some(NetId(1)), pt(mm(1.0), mm(1.0)), pt(mm(2.0), mm(1.0)), mm(0.2));
    let m = add_pour(&mut b, TOP, Some(NetId(1)), pt(mm(5.0), 0), pt(mm(15.0), mm(10.0)));
    edit(&mut b, m, |p| p.order = 1);
    let z = add_pour(&mut b, TOP, Some(NetId(1)), pt(mm(10.0), 0), pt(mm(20.0), mm(10.0)));
    edit(&mut b, z, |p| p.order = 2);
    repour_all(&mut b).unwrap();
    assert!(mm2(&b, a) > 90.0 && mm2(&b, m) > 90.0 && mm2(&b, z) > 90.0, "{} {} {}", mm2(&b, a), mm2(&b, m), mm2(&b, z));
}

/// Pours of another net do not join one another.
#[test]
fn pours_of_another_net_do_not_join() {
    let mut b = plain();
    let a = add_pour(&mut b, TOP, Some(NetId(1)), pt(0, 0), pt(mm(10.0), mm(10.0)));
    track(&mut b, TOP, Some(NetId(1)), pt(mm(1.0), mm(1.0)), pt(mm(2.0), mm(1.0)), mm(0.2));
    let empty = add_pour(&mut b, TOP, Some(NetId(0)), pt(mm(5.0), 0), pt(mm(15.0), mm(10.0)));
    edit(&mut b, empty, |p| p.order = 1);
    repour_all(&mut b).unwrap();
    assert!(mm2(&b, a) > 90.0);
    assert!(stored(&b, empty).is_empty(), "another net's pour does not join it");
    let mut b = plain();
    let a = add_pour(&mut b, TOP, Some(NetId(1)), pt(0, 0), pt(mm(10.0), mm(10.0)));
    track(&mut b, TOP, Some(NetId(1)), pt(mm(1.0), mm(1.0)), pt(mm(2.0), mm(1.0)), mm(0.2));
    let other = add_pour(&mut b, TOP, Some(NetId(0)), pt(mm(5.0), 0), pt(mm(15.0), mm(10.0)));
    edit(&mut b, other, |p| p.order = 1);
    track(&mut b, TOP, Some(NetId(0)), pt(mm(11.0), mm(5.0)), pt(mm(12.0), mm(5.0)), mm(0.2));
    repour_all(&mut b).unwrap();
    assert!(!inside(stored(&b, other), pt(mm(9.0), mm(5.0))), "another net keeps clear of the first pour");
    assert!(inside(stored(&b, other), pt(mm(12.0), mm(5.0))));
}

/// Pours of one net on different layers do not join.
#[test]
fn pours_of_one_net_on_another_layer_do_not_join() {
    let mut b = plain();
    let top = add_pour(&mut b, TOP, Some(NetId(1)), pt(0, 0), pt(mm(10.0), mm(10.0)));
    track(&mut b, TOP, Some(NetId(1)), pt(mm(1.0), mm(1.0)), pt(mm(2.0), mm(1.0)), mm(0.2));
    let bottom = add_pour(&mut b, Layer::Copper(1), Some(NetId(1)), pt(mm(5.0), 0), pt(mm(15.0), mm(10.0)));
    edit(&mut b, bottom, |p| p.order = 1);
    repour_all(&mut b).unwrap();
    assert!(mm2(&b, top) > 90.0);
    assert!(stored(&b, bottom).is_empty(), "copper on another layer does not join it");
}

/// A new pour beside one of its net is placed after it so its fill joins, overlapping or just
/// touching, instead of ending empty.
#[test]
fn a_new_pour_beside_one_of_its_net_is_placed_after_it() {
    for start in [5.0, 10.0] {
        let mut b = plain();
        let left = add_pour(&mut b, TOP, Some(NetId(1)), pt(0, 0), pt(mm(10.0), mm(10.0)));
        track(&mut b, TOP, Some(NetId(1)), pt(mm(1.0), mm(1.0)), pt(mm(2.0), mm(1.0)), mm(0.2));
        let s = Settings::from_board(&b);
        repour(&mut b, left, &s).unwrap();
        let right = add_pour(&mut b, TOP, Some(NetId(1)), pt(mm(start), 0), pt(mm(start + 10.0), mm(10.0)));
        place(&mut b, right);
        repour_all(&mut b).unwrap();
        assert_eq!(pour_ids(&b), [left, right], "start {start}");
        assert!(mm2(&b, left) > 90.0 && mm2(&b, right) > 90.0, "start {start}: left {} right {}", mm2(&b, left), mm2(&b, right));
        settled(&b);
    }
}

/// The middle of a self-crossing star winds twice, so a pour there is inside though an even-odd
/// test would put it outside: it fills before the star whatever the numbers say.
#[test]
fn a_pour_in_the_middle_of_a_seven_pointed_star_fills_before_it() {
    let mut b = plain();
    let outer = add(&mut b, TOP, 0, [0.0, 0.0, 1.0, 1.0], 0);
    edit(&mut b, outer, |p| p.outline = (0..7).map(|k| Point::polar(Point::ZERO, mm(10.0), 90.0 + k as f64 * 720.0 / 7.0)).collect());
    let inner = add(&mut b, TOP, 1, [-0.5, -0.5, 0.5, 0.5], 1);
    assert_eq!((pour_ids(&b), enclosed(&b)), (vec![inner, outer], [(inner, vec![outer])].into()));
    let stuck = blocked(&b);
    assert!(stuck.is_empty(), "{stuck:?}");
    repour_all(&mut b).unwrap();
    settled(&b);
    assert!(mm2(&b, inner) > 0.5 && mm2(&b, outer) > 50.0, "inner {} outer {}", mm2(&b, inner), mm2(&b, outer));
}
