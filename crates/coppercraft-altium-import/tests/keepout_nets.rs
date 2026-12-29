//! A keepout on a net keeps that net, the kinds of object it allows and every other net through a
//! round trip to a new Altium file (#1406). Hand-made boards only.

use coppercraft_altium::ole::Compound;
use coppercraft_altium::pcb::{Arc, Fill, OutlineVertex, PcbDoc, Primitive, PropRecord, Record, Track, build};
use coppercraft_altium_import::import;
use coppercraft_altium_import::writeback::render_new;
use coppercraft_model::Project;
use std::path::{Path, PathBuf};

const MIL: i32 = 10_000;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("coppercraft-keepout-nets-{}", std::process::id())).join(name);
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn read(dir: &Path, doc: &PcbDoc) -> Project {
    let src = dir.join("Board.PcbDoc");
    doc.to_compound().write(&src).unwrap();
    import(&src).unwrap().project
}

fn net_name(d: &PcbDoc, net: Option<u16>) -> Option<String> {
    net.and_then(|k| d.nets().get(usize::from(k)).and_then(|r| r.get("NAME")))
}

type Rec = (&'static str, bool, Option<String>, i64);

/// Every track, arc, fill and region with whether it is a keepout, its net by name and, for a
/// keepout, the kinds of object it keeps out (`-1` for anything else).
fn records(d: &PcbDoc) -> Vec<Rec> {
    fn add<P: Primitive>(out: &mut Vec<Rec>, name: &'static str, list: &[P], at: usize, d: &PcbDoc) {
        for p in list {
            let keepout = p.is_keepout();
            let bits = if keepout { i64::from(p.main().get(at).copied().unwrap_or(31)) } else { -1 };
            out.push((name, keepout, net_name(d, p.net()), bits));
        }
    }
    let mut out = vec![];
    add(&mut out, "track", d.tracks(), 45, d);
    add(&mut out, "arc", d.arcs(), 56, d);
    add(&mut out, "fill", d.fills(), 46, d);
    for r in d.regions() {
        let keepout = r.is_keepout();
        let bits = if keepout { r.props().get_i64("KEEPOUTRESTRICTIONS").unwrap_or(31) } else { -1 };
        out.push(("region", keepout, net_name(d, r.net()), bits));
    }
    out.sort();
    out
}

/// GND, SIG and VCC with a net-specific keepout of each shape, each keeping out only some kinds of
/// object, and copper of unrelated nets beside them.
fn board() -> PcbDoc {
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NEXT", "32"), ("LAYER32NEXT", "0")]));
    for name in ["GND", "SIG", "VCC"] {
        doc.nets_mut().push(PropRecord::from_pairs(&[("NAME", name)]));
    }

    // A keepout track on GND that lets every kind but vias through.
    let mut t = build::track();
    t.set_x1(1000 * MIL);
    t.set_x2(1040 * MIL);
    t.set_width(10 * MIL);
    let mut raw = t.raw().to_vec();
    raw.resize(5 + 49, 0);
    raw[1..5].copy_from_slice(&49u32.to_le_bytes());
    let mut t = Track::from_raw(raw);
    t.set_layer_id(1);
    t.set_net(Some(0));
    t.set_keepout(true);
    t.patch(45, &[1]);
    doc.tracks_mut().push(t);

    // An unrelated track on SIG.
    let mut t = build::track();
    t.set_x1(1000 * MIL);
    t.set_y1(400 * MIL);
    t.set_x2(1040 * MIL);
    t.set_y2(400 * MIL);
    t.set_width(10 * MIL);
    t.set_layer_id(1);
    t.set_net(Some(1));
    doc.tracks_mut().push(t);

    // A keepout arc on VCC that keeps out tracks and SMD pads.
    let mut a = build::arc();
    a.set_cx(1100 * MIL);
    a.set_radius(20 * MIL);
    a.set_end_angle(90.0);
    a.set_width(4 * MIL);
    let mut raw = a.raw().to_vec();
    raw.resize(5 + 60, 0);
    raw[1..5].copy_from_slice(&60u32.to_le_bytes());
    let mut a = Arc::from_raw(raw);
    a.set_layer_id(1);
    a.set_net(Some(2));
    a.set_keepout(true);
    a.patch(56, &[10]);
    doc.arcs_mut().push(a);

    // An unrelated arc on VCC.
    let mut a = build::arc();
    a.set_cx(1100 * MIL);
    a.set_cy(400 * MIL);
    a.set_radius(20 * MIL);
    a.set_end_angle(90.0);
    a.set_width(4 * MIL);
    a.set_layer_id(1);
    a.set_net(Some(2));
    doc.arcs_mut().push(a);

    // A keepout fill on SIG that keeps out only copper.
    let mut f = build::fill();
    f.set_x1(1200 * MIL);
    f.set_x2(1260 * MIL);
    f.set_y2(20 * MIL);
    let mut raw = f.raw().to_vec();
    raw.resize(5 + 50, 0);
    raw[1..5].copy_from_slice(&50u32.to_le_bytes());
    let mut f = Fill::from_raw(raw);
    f.set_layer_id(1);
    f.set_net(Some(1));
    f.set_keepout(true);
    f.patch(46, &[4]);
    doc.fills_mut().push(f);

    // An unrelated fill on SIG.
    let mut f = build::fill();
    f.set_x1(1200 * MIL);
    f.set_y1(400 * MIL);
    f.set_x2(1260 * MIL);
    f.set_y2(420 * MIL);
    f.set_layer_id(1);
    f.set_net(Some(1));
    doc.fills_mut().push(f);

    // Keepout regions on VCC and on no net, with what they keep out.
    let ring = |x: i32| [(0, 0), (40, 0), (40, 30)].iter().map(|&(dx, dy)| OutlineVertex { x: (x + dx) * MIL, y: (200 + dy) * MIL, arc: None }).collect::<Vec<_>>();
    for (x, net, restrictions) in [(1300, Some(2u16), "5"), (1400, None, "31")] {
        let props = PropRecord::from_pairs(&[("V7_LAYER", "TOP"), ("KIND", "0"), ("KEEPOUTRESTRICTIONS", restrictions)]);
        let mut r = build::region(1, &props, &ring(x), false);
        r.set_layer_id(1);
        r.set_net(net);
        r.set_keepout(true);
        doc.regions_mut().push(r);
    }

    // An unrelated copper region on VCC.
    let props = PropRecord::from_pairs(&[("V7_LAYER", "TOP"), ("KIND", "0")]);
    let mut r = build::region(1, &props, &ring(1500), false);
    r.set_layer_id(1);
    r.set_net(Some(2));
    doc.regions_mut().push(r);

    doc
}

#[test]
fn net_specific_keepouts_keep_their_net_exceptions_and_other_nets() {
    let doc = board();
    let expected = {
        let s = |n: &str| Some(n.to_string());
        vec![
            ("arc", false, s("VCC"), -1),
            ("arc", true, s("VCC"), 10),
            ("fill", false, s("SIG"), -1),
            ("fill", true, s("SIG"), 4),
            ("region", false, s("VCC"), -1),
            ("region", true, None, 31),
            ("region", true, s("VCC"), 5),
            ("track", false, s("SIG"), -1),
            ("track", true, s("GND"), 1),
        ]
    };
    assert_eq!(records(&doc), expected, "the fixture");

    let p = read(&folder("in"), &doc);
    let round_trip = |p: &Project, name: &str| {
        let (files, _) = render_new(p).unwrap();
        let doc = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
        let back = read(&folder(name), &doc);
        (doc, back)
    };
    let (now, back) = round_trip(&p, "out");
    assert_eq!(records(&now), expected);
    let (twice, _) = round_trip(&back, "twice");
    assert_eq!(records(&twice), expected);
}
