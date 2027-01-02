//! Pours that nothing on their net joins: the ones a repour would empty.

use super::*;
use coppercraft_model::pcb::{Item, LayerStack, PourConnect, StackKind, StackLayer, Via};

const TOP: Layer = Layer::Copper(0);

fn square(x0: f64, y0: f64, x1: f64, y1: f64) -> Polygon {
    Polygon::new(vec![pt(mm(x0), mm(y0)), pt(mm(x1), mm(y0)), pt(mm(x1), mm(y1)), pt(mm(x0), mm(y1))])
}

fn edit(b: &mut Board, id: Id, f: impl Fn(&mut Pour)) {
    b.items.iter_mut().filter(|i| i.id == id).for_each(|i| if let Kind::Pour(p) = &mut i.kind { f(p) });
}

#[test]
fn an_empty_board_or_a_pour_off_a_net_has_nothing_unjoined() {
    assert_eq!(unjoined(&Board::default()), Vec::<Id>::new());
    let mut b = plain();
    add_pour(&mut b, TOP, None, pt(0, 0), pt(mm(10.0), mm(10.0)));
    assert!(unjoined(&b).is_empty(), "a pour on no net is not looked at");
    let id = add_pour(&mut b, TOP, Some(NetId(0)), pt(mm(20.0), 0), pt(mm(30.0), mm(10.0)));
    assert_eq!(unjoined(&b), [id]);
    edit(&mut b, id, |p| p.remove_islands = false);
    assert!(unjoined(&b).is_empty(), "a pour that keeps its islands whatever it joins is not unjoined");
}

#[test]
fn a_pour_with_no_fill_is_judged_by_its_outline_and_only_its_own_net() {
    let mut b = plain();
    let id = add_pour(&mut b, TOP, Some(NetId(0)), pt(0, 0), pt(mm(10.0), mm(10.0)));
    assert_eq!(unjoined(&b), [id], "nothing touches its outline");
    track(&mut b, TOP, Some(NetId(1)), pt(mm(4.0), mm(4.0)), pt(mm(5.0), mm(4.0)), mm(0.2));
    assert_eq!(unjoined(&b), [id], "another net's copper does not join it");
    track(&mut b, TOP, Some(NetId(0)), pt(mm(20.0), 0), pt(mm(21.0), 0), mm(0.2));
    assert_eq!(unjoined(&b), [id], "same-net copper outside the outline does not join it");
    track(&mut b, TOP, Some(NetId(0)), pt(mm(4.0), mm(5.0)), pt(mm(5.0), mm(5.0)), mm(0.2));
    assert!(unjoined(&b).is_empty(), "same-net copper inside the outline joins it");
}

#[test]
fn a_pour_with_a_fill_is_judged_by_the_fill_not_the_outline() {
    let mut b = plain();
    let id = add_pour(&mut b, TOP, Some(NetId(0)), pt(0, 0), pt(mm(10.0), mm(10.0)));
    edit(&mut b, id, |p| p.fill = vec![square(8.0, 8.0, 9.0, 9.0)].into());
    track(&mut b, TOP, Some(NetId(0)), pt(mm(2.0), mm(2.0)), pt(mm(3.0), mm(2.0)), mm(0.2));
    assert_eq!(unjoined(&b), [id], "copper in the outline but off the fill does not join it");
    track(&mut b, TOP, Some(NetId(0)), pt(mm(8.5), mm(8.5)), pt(mm(8.5), mm(9.5)), mm(0.2));
    assert!(unjoined(&b).is_empty(), "copper touching the fill joins it");
}

#[test]
fn copper_on_another_layer_or_kept_clear_by_the_pour_does_not_join_it() {
    let mut b = plain();
    let id = add_pour(&mut b, TOP, Some(NetId(0)), pt(0, 0), pt(mm(10.0), mm(10.0)));
    track(&mut b, Layer::Copper(1), Some(NetId(0)), pt(mm(4.0), mm(4.0)), pt(mm(5.0), mm(4.0)), mm(0.2));
    assert_eq!(unjoined(&b), [id], "copper on another layer does not join it");
    let via = Via { at: pt(mm(6.0), mm(6.0)), diameter: mm(0.6), hole: mm(0.3), from: TOP, to: Layer::Copper(1), mask: Default::default() };
    let vid = next_id(&b);
    b.items.push(Item { id: vid, origin: None, net: Some(NetId(0)), kind: Kind::Via(via) }.into());
    assert!(unjoined(&b).is_empty(), "a via of the net joins it");
    edit(&mut b, id, |p| p.settings.vias = Some(PourConnect::None));
    assert_eq!(unjoined(&b), [id], "a via the pour keeps clear does not join it");
}

#[test]
fn planes_and_layers_off_the_stack_are_not_judged() {
    let sl = |layer, kind| StackLayer { layer: Some(layer), name: format!("{layer:?}"), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
    let mut b = plain();
    b.stack = LayerStack { layers: vec![sl(Layer::Copper(0), StackKind::Signal), sl(Layer::Plane(0), StackKind::Plane), sl(Layer::Copper(2), StackKind::Signal)] };
    add_pour(&mut b, Layer::Plane(0), Some(NetId(0)), pt(0, 0), pt(mm(10.0), mm(10.0)));
    assert!(unjoined(&b).is_empty(), "a plane keeps its islands");
    let far = add_pour(&mut b, Layer::Copper(7), Some(NetId(0)), pt(0, 0), pt(mm(10.0), mm(10.0)));
    assert!(!unjoined(&b).contains(&far), "a layer not in the stack is not judged");
}

#[test]
fn a_pour_on_a_net_kept_only_on_its_item_is_still_judged() {
    let mut b = plain();
    let id = add_pour(&mut b, TOP, None, pt(0, 0), pt(mm(10.0), mm(10.0)));
    b.items.iter_mut().find(|i| i.id == id).unwrap().net = Some(NetId(0));
    assert_eq!(unjoined(&b), [id], "a pour with its net only on the item is still unjoined");
    track(&mut b, TOP, Some(NetId(0)), pt(mm(4.0), mm(5.0)), pt(mm(5.0), mm(5.0)), mm(0.2));
    assert!(unjoined(&b).is_empty(), "copper of the item's net inside the outline joins it");
}

#[test]
fn keepouts_and_cutouts_of_the_net_do_not_join_a_pour() {
    let mut b = plain();
    let id = add_pour(&mut b, TOP, Some(NetId(0)), pt(0, 0), pt(mm(10.0), mm(10.0)));
    for kind in [RegionKind::KeepOut, RegionKind::Cutout] {
        let rid = next_id(&b);
        b.items.push(Item { id: rid, origin: None, net: Some(NetId(0)), kind: Kind::Region { layer: TOP, polygon: square(2.0, 2.0, 8.0, 8.0), kind } }.into());
    }
    assert_eq!(unjoined(&b), [id], "a keep-out or cutout is not copper joining the pour");
    track(&mut b, TOP, Some(NetId(0)), pt(mm(4.0), mm(5.0)), pt(mm(5.0), mm(5.0)), mm(0.2));
    assert!(unjoined(&b).is_empty(), "copper of the net inside the outline still joins it");
}

#[test]
fn a_pour_joins_another_of_its_net_only_when_that_one_is_poured_first_and_meets() {
    let mut b = plain();
    let left = add_pour(&mut b, TOP, Some(NetId(0)), pt(0, 0), pt(mm(10.0), mm(10.0)));
    edit(&mut b, left, |p| p.fill = vec![square(0.0, 0.0, 10.0, 10.0)].into());
    let right = add_pour(&mut b, TOP, Some(NetId(0)), pt(mm(10.0), 0), pt(mm(20.0), mm(10.0)));
    edit(&mut b, right, |p| p.order = 1);
    assert!(!unjoined(&b).contains(&right), "the later pour touches the earlier fill");
    edit(&mut b, left, |p| p.order = 1);
    edit(&mut b, right, |p| p.order = 0);
    assert!(unjoined(&b).contains(&right), "the earlier pour is poured after it");
    edit(&mut b, left, |p| p.order = 0);
    edit(&mut b, right, |p| p.order = 1);
    edit(&mut b, left, |p| p.fill = vec![square(0.0, 0.0, 8.0, 10.0)].into());
    assert!(unjoined(&b).contains(&right), "a gap does not join it");
}
