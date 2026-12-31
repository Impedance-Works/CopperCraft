//! The last check before a steered pair is laid.

use super::*;
use coppercraft_model::geom::{mm, pt};
use coppercraft_model::pcb::{Kind, Layer, Net, NetId, Pad, PadShape};

/// Whatever the router took for free, the last check sees the board as it is.
#[test]
fn a_pair_that_crosses_something_is_not_laid() {
    let mut s = crate::session();
    s.run("pcb.board.add", json!({"name": "T"})).unwrap();
    let b = &mut s.project.boards[0];
    b.nets = ["D+", "D-", "GND"].map(|n| Net { name: n.into() }).into();
    let p = |x: f64, y: f64| pt(mm(x), mm(y));
    let mut add = |id: u64, net: u32, kind: Kind| b.items.push(pcb::Item { id: Id(id), origin: None, net: Some(NetId(net)), kind }.into());
    for (id, net, x, y) in [(901, 0, 3.0, 10.4), (902, 1, 3.0, 9.6), (903, 0, 27.0, 10.4), (904, 1, 27.0, 9.6)] {
        add(id, net, Kind::Pad(Pad { name: "1".into(), at: p(x, y), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: pt(mm(0.6), mm(0.3)), bottom: None, mid: None, mid_layers: None, expansion: Default::default(), hole: None, net: Some(NetId(net)) }));
    }
    let mut r = InteractivePair::start(&s.project.boards[0], &PairStart::At(p(3.0, 10.4)), None, SteerOptions::default()).unwrap();
    r.aim(p(27.0, 10.4));
    assert!(r.fix() && r.finished());
    let (pair, out) = (r.pair().clone(), r.commit());
    assert!(lay(&mut s.clone(), 0, &pair, &out, None, false).is_ok());
    s.project.boards[0].items.push(pcb::Item { id: Id(905), origin: None, net: Some(NetId(2)), kind: Kind::Track { layer: Layer::Copper(0), a: p(15.0, 5.0), b: p(15.0, 15.0), width: mm(0.2) } }.into());
    let e = lay(&mut s.clone(), 0, &pair, &out, None, false).unwrap_err().to_string();
    assert!(e.contains("was not laid") && e.contains("net GND") && e.contains("net D"), "{e}");
    let r = lay(&mut s, 0, &pair, &out, None, true).unwrap();
    assert_eq!(r["blocked"], json!(["track 905 (GND)"]));
}
