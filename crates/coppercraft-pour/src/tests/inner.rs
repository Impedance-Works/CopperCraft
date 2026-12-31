//! Pours mostly inside a larger one get numbers that put them before it, where that is asked for.

use super::*;

const TOP: Layer = Layer::Copper(0);

/// A pour on a net between two corners in millimetres, with its number in the order.
type P = (u32, [f64; 4], u32);
const BIG: [f64; 4] = [0.0, 0.0, 30.0, 20.0];

fn with(pours: &[P]) -> (Board, Vec<Id>) {
    let mut b = plain();
    let ids = pours.iter().map(|&(net, [x0, y0, x1, y1], order)| {
        let id = add_pour(&mut b, TOP, Some(NetId(net)), pt(mm(x0), mm(y0)), pt(mm(x1), mm(y1)));
        b.items.iter_mut().filter(|i| i.id == id).for_each(|i| if let Kind::Pour(p) = &mut i.kind { p.order = order });
        id
    }).collect();
    (b, ids)
}

/// The numbers after [`inner_first`], and the order the pours fill in, by their places in `pours`.
fn put(pours: &[P]) -> (bool, Vec<u32>, Vec<usize>) {
    let (mut b, ids) = with(pours);
    let any = inner_first(&mut b);
    let order = |id: &Id| b.items.iter().find_map(|i| if let Kind::Pour(p) = &i.kind { (i.id == *id).then_some(p.order) } else { None }).unwrap();
    let fills = pour_ids(&b).iter().map(|id| ids.iter().position(|i| i == id).unwrap()).collect();
    assert!(!inner_first(&mut b.clone()), "a second time changes the numbers again");
    (any, ids.iter().map(order).collect(), fills)
}

#[test]
fn a_pour_mostly_inside_a_larger_one_goes_just_before_it() {
    // 78 % inside, with a pour elsewhere before the large one and one between the two.
    let away = [40.0, 0.0, 50.0, 10.0];
    let between = [28.0, 15.0, 45.0, 25.0];
    let small = [10.0, -2.2, 20.0, 7.8];
    assert_eq!(put(&[(2, away, 1), (0, BIG, 4), (2, between, 5), (1, small, 9)]), (true, vec![1, 5, 9, 4], vec![0, 3, 1, 2]));
    // Before it already.
    assert_eq!(put(&[(0, BIG, 4), (1, small, 2)]), (false, vec![4, 2], vec![1, 0]));
}

#[test]
fn less_than_60_percent_or_one_net_changes_nothing() {
    for (net, y, moved) in [(1, -4.1, false), (1, -3.9, true), (1, -6.0, false), (0, -2.2, false)] {
        let (any, orders, _) = put(&[(0, BIG, 3), (net, [10.0, y, 20.0, y + 10.0], 7)]);
        assert_eq!((any, orders), (moved, if moved { vec![7, 3] } else { vec![3, 7] }), "net {net} {y}");
    }
}

#[test]
fn three_in_each_other_go_from_the_inside_out() {
    let (mid, small) = ([5.0, -2.0, 15.0, 8.0], [6.0, -3.0, 10.0, 7.0]);
    assert_eq!(put(&[(0, BIG, 0), (1, mid, 1), (2, small, 2)]), (true, vec![2, 1, 0], vec![2, 1, 0]));
    // One lies wholly inside a third, which its number does not say: the other goes before both.
    let (hall, room, part) = ([0.0, 0.0, 30.0, 20.0], [5.0, 0.0, 15.0, 10.0], [6.0, -3.0, 10.0, 7.0]);
    assert_eq!(put(&[(0, hall, 0), (1, room, 1), (2, part, 2)]).2, [2, 1, 0]);
}

/// Two of one number fill by their place on the board, so a number is raised only where that is wrong.
#[test]
fn equal_numbers_are_told_apart_only_where_needed() {
    let small = [10.0, -2.0, 20.0, 8.0];
    assert_eq!(put(&[(0, BIG, 0), (1, small, 0)]), (true, vec![1, 0], vec![1, 0]));
    assert_eq!(put(&[(1, small, 0), (0, BIG, 0)]), (false, vec![0, 0], vec![0, 1]));
}
