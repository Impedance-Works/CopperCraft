//! KiCad fills the zone with the highest priority first. Here the lowest pour order goes first, and
//! on an internal plane the smallest area does, whatever the order.

use coppercraft_model::geom::{mm, pt};
use coppercraft_model::pcb::{self, Kind, Layer, LayerStack, Net, NetId, Pour, StackKind, StackLayer};
use coppercraft_model::{Id, Project};

const TOP: Layer = Layer::Copper(0);
const PLANE: Layer = Layer::Plane(1);

/// The names of square pours (name, layer, order, left edge, size in mm), each on its own net
/// (none if the name starts with "free"), as KiCad fills them: highest priority first. No two may share a priority.
fn filled(_test: &str, pours: &[(&str, Layer, u32, f64, f64)]) -> Vec<String> {
    let layer = |l, name: &str, kind| StackLayer { layer: Some(l), name: name.into(), kind, thickness: mm(0.035), material: String::new(), dielectric_constant: None, ply: None, altium: None };
    let mut b = pcb::Board { id: Id(1), name: "Main".into(), file: "Main.PcbDoc".into(), ..Default::default() };
    b.stack = LayerStack { layers: vec![layer(TOP, "Top", StackKind::Signal), layer(PLANE, "GND", StackKind::Plane), layer(Layer::Copper(2), "Bottom", StackKind::Signal)] };
    for (k, &(name, layer, order, x, size)) in pours.iter().enumerate() {
        b.nets.push(Net { name: format!("N{k}") });
        let outline = [(x, 0.0), (x + size, 0.0), (x + size, size), (x, size)].map(|(x, y)| pt(mm(x), mm(y))).to_vec();
        let pour = Pour { name: name.into(), layer, outline, net: (!name.starts_with("free")).then_some(NetId(k as u32)), order, remove_islands: false, settings: Default::default(), fill: Default::default(), poured: 0 };
        // Ids run against the list, so the order cannot come from them.
        b.items.push(pcb::Item { id: Id(100 - k as u64), origin: None, net: None, kind: Kind::Pour(pour) }.into());
    }
    let mut p = Project::new("zones");
    p.boards = vec![b.into()];
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let text = std::fs::read_to_string(&coppercraft_kicad::write_project(&p, &dir, "zones").unwrap().boards[0]).unwrap();
    let after = |z: &str, key: &str| z.split_once(key).unwrap().1.split(')').next().unwrap().trim().trim_matches('"').to_string();
    let mut zones: Vec<(u32, String)> = text.split("(zone").skip(1).map(|z| (after(z, "(priority ").parse().unwrap(), after(z, "(name "))).collect();
    zones.sort_by(|a, b| b.cmp(a));
    assert_eq!(zones.len(), pours.len());
    assert!(zones.windows(2).all(|w| w[0].0 != w[1].0), "two zones share a priority: {zones:?}");
    zones.into_iter().map(|z| z.1).collect()
}

#[test]
fn two_levels() {
    assert_eq!(filled("two", &[("first", TOP, 0, 0.0, 10.0), ("second", TOP, 1, 5.0, 10.0)]), ["first", "second"]);
}

#[test]
fn three_levels_with_gaps_in_the_order() {
    assert_eq!(filled("three", &[("second", TOP, 7, 0.0, 10.0), ("third", TOP, 900, 4.0, 10.0), ("first", TOP, 2, 6.0, 4.0)]), ["first", "second", "third"]);
}

#[test]
fn equal_orders_go_by_place_on_the_board() {
    assert_eq!(filled("equal", &[("first", TOP, 3, 0.0, 10.0), ("second", TOP, 3, 5.0, 10.0), ("third", TOP, 3, 8.0, 10.0)]), ["first", "second", "third"]);
}

#[test]
fn the_smaller_area_wins_on_a_plane_whatever_the_order() {
    let order = filled("plane", &[("whole", PLANE, 0, 0.0, 40.0), ("area", PLANE, 1, 10.0, 20.0), ("inner", PLANE, 2, 15.0, 5.0)]);
    assert_eq!(order, ["inner", "area", "whole"]);
    // Named by its place in the stack, the plane is still a plane; of two the same size the first wins.
    let order = filled("place", &[("whole", Layer::Copper(1), 0, 0.0, 40.0), ("left", PLANE, 5, 10.0, 20.0), ("right", PLANE, 4, 15.0, 20.0)]);
    assert_eq!(order, ["left", "right", "whole"]);
}

#[test]
fn an_area_of_no_net_takes_nothing_from_a_plane() {
    let order = filled("free", &[("free", PLANE, 0, 10.0, 5.0), ("whole", PLANE, 1, 0.0, 40.0), ("area", PLANE, 2, 8.0, 20.0)]);
    assert_eq!(order, ["area", "whole", "free"]);
}
