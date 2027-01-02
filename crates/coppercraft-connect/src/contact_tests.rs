//! What joins on a sheet: corners, things a little off each other, and the dots drawn for them.

use super::*;
use coppercraft_model::Id;
use coppercraft_model::geom::{mil, pt};
use coppercraft_model::sch::{Component, Item, Label, ParameterSet, Port, Sheet, junction_points};

/// 1.575 mil, the furthest Altium was seen to join, and 2.9 mil, the nearest it was seen not to.
const JOINS: i64 = 40_005;
const APART: i64 = 73_660;

struct Draw(Sheet);

impl Draw {
    fn new() -> Draw {
        Draw(Sheet { name: "Main".into(), ..Default::default() })
    }
    fn add(&mut self, kind: Kind) -> Id {
        let id = Id(self.0.items.len() as u64 + 1);
        self.0.items.push(Item { id, origin: None, style: Default::default(), kind }.into());
        id
    }
    fn wire(&mut self, points: &[Point]) -> Id {
        self.add(Kind::Wire { points: points.to_vec(), style: Default::default() })
    }
    /// A resistor named `r` with its pin 1 at `at`, to the left of it.
    fn pin(&mut self, r: &str, at: Point) {
        self.resistor(r, at, 180.0);
    }
    fn resistor(&mut self, r: &str, at: Point, rotation: f64) {
        let part = coppercraft_parts::Library::default().get("RES-0603").unwrap().clone();
        let mut c = Component { designator: r.into(), part: 1, part_count: 1, placement: Default::default(), symbol: part.symbol, lib_ref: part.id, description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default() };
        c.placement.rotation = rotation;
        c.placement.at = at - c.placement.apply(c.symbol.pins[0].hot());
        self.add(Kind::Component(c));
    }
    fn label(&mut self, text: &str, at: Point) {
        self.add(Kind::NetLabel(Label { at, text: text.into(), angle: 0.0, size: 0, justify: Default::default(), font: Default::default() }));
    }
    fn compile(self) -> Netlist {
        let mut p = Project::new("t");
        p.sheets.push(self.0.into());
        netlist(&p)
    }
}

fn at(x: i64, y: i64) -> Point {
    pt(mil(x as f64), mil(y as f64))
}

/// Whether pin 1 of R1 and of R2 are on one net.
fn joined(n: &Netlist) -> bool {
    n.net_of("R1", "1").is_some_and(|x| n.net_of("R2", "1") == Some(x))
}

/// Two wires that share the stretch between their corners at (1000, 0) and (2000, 0), each with
/// a pin and a name on its own far end.
fn shared_stretch() -> Draw {
    let mut d = Draw::new();
    d.wire(&[at(1000, 1000), at(1000, 0), at(2000, 0), at(2000, 900)]);
    d.wire(&[at(1000, -1000), at(1000, 0), at(2000, 0), at(2000, -900)]);
    d.pin("R1", at(1000, 1000));
    d.pin("R2", at(1000, -1000));
    d
}

#[test]
fn wires_with_a_corner_on_the_same_point_join_there() {
    // Altium places its automatic junction on such corners, and its boards have them as one net.
    assert!(joined(&shared_stretch().compile()));
    // Neither has to turn there: LimeSDR-PCIe 1.3 has two pairs of wires that cross on a point each
    // was drawn through, and each pair is one net on its board.
    let cross = |a: &[Point], b: &[Point]| {
        let mut d = Draw::new();
        d.wire(a);
        d.wire(b);
        d.pin("R1", at(0, 0));
        d.pin("R2", at(1000, 1000));
        let dots = junction_points(&d.0);
        let n = d.compile();
        assert!(n.unsure.is_empty());
        assert_eq!(dots, if joined(&n) { vec![at(1000, 0)] } else { vec![] });
        joined(&n)
    };
    let (across, down) = ([at(0, 0), at(1000, 0), at(2000, 0)], [at(1000, 1000), at(1000, 0), at(1000, -1000)]);
    assert!(cross(&across, &down));
    assert!(cross(&across, &[at(1000, 1000), at(1000, 0), at(1500, -500)]));
    // A plain crossing, or one with a point on only one of the wires, joins nothing.
    assert!(!cross(&[at(0, 0), at(2000, 0)], &[at(1000, 1000), at(1000, -1000)]));
    assert!(!cross(&across, &[at(1000, 1000), at(1000, -1000)]));
}

#[test]
fn a_corner_on_the_side_of_another_wire_stays_apart_and_is_reported() {
    let draw = |join: bool| {
        let mut d = Draw::new();
        let a = d.wire(&[at(0, 0), at(2000, 0)]);
        let b = d.wire(&[at(500, 1000), at(1000, 0), at(1500, 1000)]);
        d.pin("R1", at(0, 0));
        d.pin("R2", at(500, 1000));
        if join {
            d.add(Kind::Junction { at: at(1000, 0) });
        }
        assert!(junction_points(&d.0).is_empty(), "no dot where nothing connects");
        (a, b, d.compile())
    };
    let (a, b, n) = draw(false);
    assert!(!joined(&n));
    assert_eq!(n.unsure, [Unsure { sheet: 0, at: at(1000, 0), corner: b, side: a }]);
    let (.., n) = draw(true);
    assert!(joined(&n));
    assert!(n.unsure.is_empty(), "a junction there settles it");
}

#[test]
fn a_wire_that_joins_two_names_says_where() {
    let mut d = shared_stretch();
    d.label("DP", at(1000, 800));
    d.label("DN", at(1000, -800));
    let n = d.compile();
    assert_eq!(n.warnings, ["Wire joins DN and DP at (25.40mm, 0.00mm) on Main"]);
    let place = &n.places[&n.warnings[0]];
    assert_eq!((place.sheet, place.at, place.items.as_slice()), (0, at(1000, 0), &[Id(1), Id(2)][..]));
    // A wire from the side of DP to the side of DN is the one to look at.
    let mut d = Draw::new();
    d.wire(&[at(0, 1000), at(2000, 1000)]);
    d.wire(&[at(0, 0), at(2000, 0)]);
    let tie = d.wire(&[at(1000, 1000), at(1000, 0)]);
    d.pin("R1", at(0, 1000));
    d.pin("R2", at(0, 0));
    d.label("DP", at(500, 1000));
    d.label("DN", at(500, 0));
    let n = d.compile();
    assert_eq!(n.warnings, ["Wire joins DN and DP at (25.40mm, 25.40mm) on Main"]);
    assert!(n.places[&n.warnings[0]].items.contains(&tie));
    // Two names on one pin, with no wire.
    let mut d = Draw::new();
    d.pin("R1", at(0, 0));
    d.label("DP", at(0, 0));
    d.label("DN", at(0, 0));
    assert_eq!(d.compile().warnings, ["DN and DP touch at (0.00mm, 0.00mm) on Main"]);
}

#[test]
fn a_pin_label_or_wire_end_a_little_off_a_wire_joins_it() {
    // LimeSDR-Mini v2.2 has six labels and their pins 1.575 mil off, on the net on its board.
    let pin = |off: i64| {
        let mut d = Draw::new();
        d.wire(&[at(0, 0), at(1000, 0)]);
        d.pin("R1", at(0, 0));
        d.resistor("R2", at(1000, 0) + pt(off, 0), 0.0);
        joined(&d.compile())
    };
    let end = |off: i64| {
        let mut d = Draw::new();
        d.wire(&[at(0, 0), at(1000, 0)]);
        d.wire(&[at(500, 1000), at(500, 0) + pt(0, off)]);
        d.pin("R1", at(0, 0));
        d.pin("R2", at(500, 1000));
        let dots = junction_points(&d.0).len();
        let on = joined(&d.compile());
        assert_eq!(dots == 1, on, "a dot where it joins, {off} nm off");
        on
    };
    let label = |off: i64| {
        let mut d = Draw::new();
        d.wire(&[at(0, 0), at(1000, 0)]);
        d.pin("R1", at(0, 0));
        d.label("SIG", at(500, 0) + pt(0, off));
        let n = d.compile();
        assert_eq!(n.loose_labels.is_empty(), n.net_of("R1", "1") == Some("SIG"));
        n.loose_labels.is_empty()
    };
    let directive = |off: i64| {
        let mut d = Draw::new();
        d.wire(&[at(0, 0), at(1000, 0)]);
        d.pin("R1", at(0, 0));
        d.label("SIG", at(300, 0));
        let id = d.add(Kind::ParameterSet(ParameterSet { at: at(500, 0) + pt(0, off), angle: 0.0, name: String::new(), params: vec![], types: Default::default(), hidden: vec![] }));
        d.compile().directives.contains_key(&(0, id))
    };
    for (what, check) in [("pin", &pin as &dyn Fn(i64) -> bool), ("wire end", &end), ("label", &label), ("directive", &directive)] {
        assert!(check(0) && check(275) && check(JOINS), "{what}");
        assert!(!check(APART), "{what} 2.9 mil off");
    }
}

#[test]
fn pins_meeting_each_other_do_not_join_a_wire_a_little_away() {
    let mut d = Draw::new();
    d.pin("R1", at(0, 0));
    d.pin("R2", at(0, 0));
    d.wire(&[at(0, 1), at(1000, 1)]);
    d.pin("R3", at(1000, 1));
    d.label("W", at(500, 1));
    let n = d.compile();
    assert!(joined(&n));
    assert_eq!(n.net_of("R3", "1"), Some("W"));
    assert_ne!(n.net_of("R1", "1"), Some("W"));
}

#[test]
fn something_a_little_off_two_wires_joins_only_the_nearest() {
    let mut d = Draw::new();
    d.wire(&[at(0, 0), at(1000, 0)]);
    d.wire(&[at(0, 0) + pt(0, 70_000), at(1000, 0) + pt(0, 70_000)]);
    d.pin("R1", at(0, 0));
    d.pin("R2", at(0, 0) + pt(0, 70_000));
    d.pin("R3", at(500, 0) + pt(0, 40_000));
    let n = d.compile();
    assert!(!joined(&n));
    assert!(n.net_of("R2", "1").is_some() && n.net_of("R3", "1") == n.net_of("R2", "1"), "{:?}", n.nets);
}

#[test]
fn being_close_never_joins_two_things_that_are_each_on_a_wire_of_their_own() {
    // Two wires side by side 1.5 mil apart, with a pin on each end and a label on each side.
    let mut d = Draw::new();
    let up = pt(0, 38_100);
    for (r, name, off) in [("R1", "A", pt(0, 0)), ("R2", "B", up)] {
        d.wire(&[at(0, 0) + off, at(1000, 0) + off]);
        d.pin(r, at(0, 0) + off);
        d.resistor(&format!("{r}0"), at(1000, 0) + off, 0.0);
        d.label(name, at(500, 0) + off);
    }
    let n = d.compile();
    assert_eq!((n.net_of("R1", "1"), n.net_of("R2", "1")), (Some("A"), Some("B")));
    assert!(n.warnings.is_empty(), "{:?}", n.warnings);
}

/// Small sheets of random wires, some points a little off: wires with an end or corner on a dot are one
/// connection. A port on the first end of each wire tells the connections apart.
#[test]
fn every_dot_is_a_connection_in_the_netlist() {
    let mut seed = 7u64;
    let mut next = |n: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % n
    };
    let mut dots = 0;
    for _ in 0..400 {
        let mut d = Draw::new();
        let mut wires: Vec<(Id, Id, Vec<Point>)> = vec![];
        for k in 0..7 {
            let points: Vec<Point> = (0..2 + next(3)).map(|_| at(next(5) as i64 * 100, next(5) as i64 * 100) + pt([0, 0, 0, 275, JOINS, APART][next(6) as usize], 0)).collect();
            if points.windows(2).any(|w| w[0].distance(w[1]) < 100_000.0) {
                continue;
            }
            let id = d.wire(&points);
            let port = Port { at: points[0], width: mil(20_000.0) + k, name: format!("P{k}"), ..Default::default() };
            wires.push((id, d.add(Kind::Port(port)), points));
        }
        let drawn = junction_points(&d.0);
        let n = d.compile();
        for dot in drawn {
            let here: BTreeSet<usize> = wires.iter().filter(|(.., w)| w.iter().any(|p| p.distance(dot) <= 508.0)).map(|w| n.port_groups[&(0, w.1)]).collect();
            assert_eq!(here.len(), 1, "a dot at {dot:?} joins nothing: {wires:?}");
            dots += 1;
        }
    }
    assert!(dots > 500, "{dots}");
}
