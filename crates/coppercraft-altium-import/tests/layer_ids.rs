//! A board record names its layer twice: one byte at its start, and the full number further on,
//! which is the one Altium goes by. Our own import reads the full number only for Mechanical 17 to
//! 32, so these tests read the bytes of the file (#1058). Hand-made boards, and the corpus when there is one.

use coppercraft_altium::ole::Compound;
use coppercraft_altium::pcb::{Layer as AltiumLayer, OutlineVertex, PcbDoc, Prim, Primitive, PropRecord, build};
use coppercraft_altium_import::import;
use coppercraft_altium_import::writeback::{render, render_new};
use coppercraft_model::geom::{Arc, Point, Polygon, pt};
use coppercraft_model::pcb::{Item, Kind, Layer, Pad, PadShape, RegionKind, Text, Via};
use coppercraft_model::{Id, Project};
use std::path::{Path, PathBuf};

const MIL: i32 = 10_000;
const MM: i64 = 1_000_000;

/// The full number of the layer with one byte number `id`, as real files have them side by side.
fn full(id: u8) -> u32 {
    let id = u32::from(id);
    match id {
        1..=31 => 0x0100_0000 + id,
        32 => 0x0100_FFFF,
        33..=38 => 0x0103_0006 + id - 33,
        39..=54 => 0x0101_0001 + id - 39,
        55 => 0x0103_000C,
        56 => 0x0103_000D,
        57..=72 => 0x0102_0001 + id - 57,
        73 => 0x0103_000E,
        74 => 0x0103_000F,
        _ => panic!("no layer {id}"),
    }
}

/// The name regions and bodies give the layer in place of the full number.
fn name(id: u8) -> String {
    match id {
        1 => "TOP".into(),
        2..=31 => format!("MID{}", id - 1),
        32 => "BOTTOM".into(),
        33..=38 => ["TOPOVERLAY", "BOTTOMOVERLAY", "TOPPASTE", "BOTTOMPASTE", "TOPSOLDER", "BOTTOMSOLDER"][usize::from(id) - 33].into(),
        39..=54 => format!("PLANE{}", id - 38),
        56 => "KEEPOUT".into(),
        57..=72 => format!("MECHANICAL{}", id - 56),
        74 => "MULTILAYER".into(),
        _ => panic!("no name for layer {id}"),
    }
}

/// Every record with a full layer number: its stream and place there, layer byte, full number.
fn numbers(d: &PcbDoc) -> Vec<(&'static str, usize, u8, u32)> {
    fn of<P: Primitive>(out: &mut Vec<(&'static str, usize, u8, u32)>, stream: &'static str, records: &[P], sub: usize, at: usize) {
        for (i, r) in records.iter().enumerate() {
            let m = Prim::sub(r.prim(), sub);
            out.push((stream, i, m[0], u32::from_le_bytes(m[at..at + 4].try_into().unwrap())));
        }
    }
    let mut out = vec![];
    of(&mut out, "Tracks6", d.tracks(), 0, 41);
    of(&mut out, "Arcs6", d.arcs(), 0, 52);
    of(&mut out, "Fills6", d.fills(), 0, 42);
    of(&mut out, "Texts6", d.texts(), 0, 226);
    of(&mut out, "Pads6", d.pads(), 4, 114);
    of(&mut out, "Vias6", d.vias(), 0, 203);
    out
}

/// Every record names one layer, however it does so. Mechanical 17 to 32 have no byte of their own
/// and use that of 16. The number of keepout regions Altium has on Multi-Layer by name, which are
/// on every layer: we make none of those.
fn agree(d: &PcbDoc) -> usize {
    for (stream, i, byte, number) in numbers(d) {
        assert!(number == full(byte) || byte == 72 && (0x0102_0010..=0x0102_0020).contains(&number), "{stream} record {i} is on layer {byte} and on {number:#x}");
    }
    let every = |r: &PropRecord, byte: u8| byte == 56 && r.get("V7_LAYER").as_deref() == Some("MULTILAYER");
    let named = |r: &PropRecord, byte: u8, what: &str| assert!(every(r, byte) || r.get("V7_LAYER") == Some(name(byte)), "a {what} is on layer {byte} and on {:?}", r.get("V7_LAYER"));
    d.regions().iter().chain(d.shape_regions()).for_each(|r| named(&r.props(), r.layer_id(), "region"));
    d.bodies().iter().chain(d.shape_bodies()).for_each(|b| named(&b.props(), b.layer_id(), "body"));
    d.regions().iter().filter(|r| every(&r.props(), r.layer_id())).count()
}

/// The layer bytes of `stream`.
fn on(d: &PcbDoc, stream: &str) -> Vec<u8> {
    numbers(d).into_iter().filter(|n| n.0 == stream).map(|n| n.2).collect()
}

/// Four copper layers and U1 on the top. Free on the bottom overlay, and in U1 on the top one: a
/// track, an arc, a fill, a text and a region. U1 also has a pad and a body, and there is a via.
fn original() -> PcbDoc {
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NEXT", "2"), ("LAYER2NEXT", "3"), ("LAYER3NEXT", "32"), ("LAYER32NEXT", "0")]));
    doc.components_mut().push(PropRecord::from_pairs(&[("X", "1000mil"), ("Y", "1000mil"), ("ROTATION", "0"), ("LAYER", "TOP"), ("SOURCEDESIGNATOR", "U1")]));
    for (part, layer, x) in [(None, 34, 0), (Some(0), 33, 1000 * MIL)] {
        let mut t = build::track();
        (t.set_x1(x), t.set_x2(x + 40 * MIL), t.set_width(10 * MIL));
        let mut a = build::arc();
        (a.set_cx(x + 100 * MIL), a.set_radius(20 * MIL), a.set_end_angle(90.0), a.set_width(4 * MIL));
        let mut f = build::fill();
        (f.set_x1(x + 300 * MIL), f.set_x2(x + 360 * MIL), f.set_y2(20 * MIL));
        let wide = doc.wide_strings().len() as u32;
        doc.wide_strings_mut().push(build::wide_string(wide, "AB"));
        let mut s = build::text("AB", wide, None);
        (s.set_x(x), s.set_height(60 * MIL), s.set_stroke_width(6 * MIL), s.set_mirrored(layer == 34));
        macro_rules! add {
            ($($p:ident $to:ident),*) => { $($p.set_layer_id(layer); $p.set_component(part); doc.$to().push($p);)* };
        }
        add!(t tracks_mut, a arcs_mut, f fills_mut, s texts_mut);
        let ring = [(400, 0), (440, 0), (440, 30)].map(|(dx, dy)| OutlineVertex { x: x + dx * MIL, y: dy * MIL, arc: None });
        let props = PropRecord::from_pairs(&[("V7_LAYER", name(layer).as_str()), ("KIND", "0")]);
        for shaped in [false, true] {
            let mut r = build::region(layer, &props, &ring, shaped);
            r.set_component(part);
            if shaped { doc.shape_regions_mut() } else { doc.regions_mut() }.push(r);
        }
    }
    let mut p = build::pad("1");
    (p.set_x(1000 * MIL), p.set_y(1000 * MIL), p.set_top_size_x(50 * MIL), p.set_top_size_y(50 * MIL));
    (p.set_shapes(2, 2, 2), p.set_layer_id(1), p.set_component(Some(0)));
    doc.pads_mut().push(p);
    let ring = [(1000, 1000), (1100, 1000), (1100, 1100)].map(|(x, y)| OutlineVertex { x: x * MIL, y: y * MIL, arc: None });
    let props = PropRecord::from_pairs(&[("V7_LAYER", "MECHANICAL1"), ("MODELID", "{00000000-0000-0000-0000-000000000001}")]);
    doc.bodies_mut().push(build::body(57, 0, &props, &ring, false));
    doc.shape_bodies_mut().push(build::body(57, 0, &props, &ring, true));
    let mut v = build::via();
    (v.set_x(500 * MIL), v.set_y(500 * MIL), v.set_diameter(20 * MIL), v.set_hole(10 * MIL), v.set_layers(1, 32));
    build::simple_via(&mut v);
    doc.vias_mut().push(v);
    doc
}

fn saved(name: &str, doc: &PcbDoc) -> (PathBuf, Project) {
    let dir = std::env::temp_dir().join(format!("coppercraft-layer-ids-{}", std::process::id())).join(name);
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("Board.PcbDoc");
    doc.to_compound().write(&src).unwrap();
    let p = import(&src).unwrap().project;
    (src, p)
}

fn written(p: &Project, src: &Path) -> PcbDoc {
    let (files, r) = render(p, src).unwrap();
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap()
}

/// Every layer something can be drawn on, with its one byte number, on four copper layers.
const LAYERS: [(Layer, u8); 14] = [
    (Layer::Copper(0), 1),
    (Layer::Copper(1), 2),
    (Layer::Copper(2), 3),
    (Layer::Copper(3), 32),
    (Layer::TopOverlay, 33),
    (Layer::BottomOverlay, 34),
    (Layer::TopPaste, 35),
    (Layer::BottomPaste, 36),
    (Layer::TopSolder, 37),
    (Layer::BottomSolder, 38),
    (Layer::KeepOut, 56),
    (Layer::Mechanical(1), 57),
    (Layer::Mechanical(13), 69),
    (Layer::Mechanical(16), 72),
];

fn square(at: Point, w: i64) -> Polygon {
    Polygon::new([(0, 0), (w, 0), (w, w), (0, w)].map(|(x, y)| at + pt(x, y)).to_vec())
}

/// One new object of every kind on every layer it can be on, in rows by layer.
fn drawn() -> Vec<Item> {
    let mut kinds = vec![];
    for ((layer, _), y) in LAYERS.into_iter().zip(0..) {
        let y = y * 3 * MM;
        kinds.push(Kind::Track { layer, a: pt(0, y), b: pt(MM, y), width: 200_000 });
        kinds.push(Kind::Arc { layer, arc: Arc { centre: pt(4 * MM, y), radius: MM, start: 0.0, sweep: 90.0 }, width: 200_000 });
        kinds.push(Kind::Fill { layer, a: pt(8 * MM, y), b: pt(9 * MM, y + MM), angle: 0.0 });
        kinds.push(Kind::Text(Text { layer, at: pt(12 * MM, y), text: "New".into(), height: MM, width: None, stroke: 150_000, angle: 0.0, mirror: false, font: Default::default(), text_box: None }));
        if layer != Layer::KeepOut {
            kinds.push(Kind::Region { layer, polygon: square(pt(20 * MM, y), MM), kind: RegionKind::Copper });
        }
    }
    let pad = |layer, x| Pad { name: "9".into(), at: pt(x, 50 * MM), angle: 0.0, layer, shape: PadShape::Round, size: pt(MM, MM), bottom: None, mid: None, expansion: Default::default(), hole: None, net: None };
    kinds.extend([(Layer::Copper(0), 0), (Layer::Copper(3), 4 * MM)].map(|(l, x)| Kind::Pad(pad(l, x))));
    kinds.push(Kind::Via(Via { at: pt(8 * MM, 50 * MM), diameter: 600_000, hole: 300_000, from: Layer::Copper(0), to: Layer::Copper(3), mask: Default::default() }));
    kinds.into_iter().zip(900_000..).map(|(kind, id)| Item { id: Id(id), origin: None, net: None, kind }).collect()
}

/// The layer of `k`, when it has one to change.
fn layer_of(k: &mut Kind) -> Option<&mut Layer> {
    match k {
        Kind::Track { layer, .. } | Kind::Arc { layer, .. } | Kind::Fill { layer, .. } => Some(layer),
        Kind::Text(t) => Some(&mut t.layer),
        Kind::Pad(p) if p.hole.is_none() => Some(&mut p.layer),
        _ => None,
    }
}

#[test]
fn a_new_object_is_on_one_layer_over_the_original() {
    let (src, mut p) = saved("new", &original());
    assert_eq!(agree(&written(&p, &src)), 0);
    p.boards[0].items.extend(drawn().into_iter().map(Into::into));
    let now = written(&p, &src);
    assert_eq!(agree(&now), 0);
    for stream in ["Tracks6", "Arcs6", "Fills6", "Texts6"] {
        // After the two that were there.
        assert_eq!(on(&now, stream)[2..], LAYERS.map(|l| l.1), "{stream}");
    }
    assert_eq!(on(&now, "Pads6"), [1, 1, 32]);
    assert_eq!(on(&now, "Vias6"), [74, 74]);
}

#[test]
fn a_new_object_is_on_one_layer_without_an_original() {
    let (_, mut p) = saved("scratch", &original());
    p.boards[0].items.extend(drawn().into_iter().map(Into::into));
    let (files, _) = render_new(&p).unwrap();
    let now = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
    assert_eq!(agree(&now), 0);
    assert!(LAYERS.iter().all(|l| ["Tracks6", "Arcs6", "Fills6", "Texts6"].iter().all(|s| on(&now, s).contains(&l.1))));
    assert_eq!(on(&now, "Vias6"), [74, 74]);
}

#[test]
fn an_object_moved_to_another_layer_is_on_that_one_only() {
    let (src, p) = saved("moved", &original());
    for (layer, byte) in LAYERS {
        let mut q = p.clone();
        for it in &mut q.boards[0].items {
            layer_of(&mut it.kind).into_iter().for_each(|l| *l = layer);
        }
        let now = written(&q, &src);
        assert_eq!(agree(&now), 0);
        for stream in ["Tracks6", "Arcs6", "Fills6", "Texts6"] {
            assert_eq!(on(&now, stream), [byte, 33], "{stream}");
        }
    }
}

#[test]
fn a_flipped_part_is_on_the_other_side_with_all_it_has() {
    let (src, mut p) = saved("flipped", &original());
    p.boards[0].components[0].placement.mirror = true;
    let now = written(&p, &src);
    assert_eq!(agree(&now), 0);
    for stream in ["Tracks6", "Arcs6", "Fills6", "Texts6"] {
        assert_eq!(on(&now, stream), [34, 34], "{stream}");
    }
    assert_eq!(on(&now, "Pads6"), [32]);
    assert!(now.regions().iter().chain(now.shape_regions()).all(|r| r.layer_id() == 34));
}

/// Mechanical 17 to 32 have the byte of 16, and the full number names the layer.
#[test]
fn an_object_moved_to_a_high_mechanical_layer_has_its_full_number() {
    let (src, p) = saved("high", &original());
    for (k, number) in [(17, 0x0102_0011), (32, 0x0102_0020)] {
        let mut q = p.clone();
        q.boards[0].items.iter_mut().filter_map(|it| layer_of(&mut it.kind)).for_each(|l| *l = Layer::Mechanical(k));
        let now = numbers(&written(&q, &src));
        for stream in ["Tracks6", "Arcs6", "Fills6", "Texts6"] {
            let ids: Vec<_> = now.iter().filter(|n| n.0 == stream).map(|n| (n.2, n.3)).collect();
            assert_eq!(ids, [(72, number), (33, full(33))], "{stream}");
        }
    }
}

/// The byte, full number and name of the layers U1's outline is on: tracks and such, then regions.
fn outline_of_part(d: &PcbDoc) -> (Vec<(u8, u32)>, Vec<Option<String>>) {
    let high = |n: &(&str, usize, u8, u32)| n.2 == 72;
    let regions = d.regions().iter().filter(|r| r.layer_id() == 72).map(|r| r.props().get("V7_LAYER"));
    (numbers(d).into_iter().filter(high).map(|n| (n.2, n.3)).collect(), regions.collect())
}

/// U1's outline on Mechanical 31: a flipped part keeps it there over the original, and a new
/// export has it there too. It was read as 16, which is the pair of 15.
#[test]
fn a_part_outline_on_a_high_mechanical_layer_keeps_its_number() {
    let mut doc = original();
    macro_rules! high {
        ($($to:ident),*) => { $(assert!(doc.$to()[1].set_layer(AltiumLayer::Mechanical(31)));)* };
    }
    high!(tracks_mut, arcs_mut, fills_mut, texts_mut);
    let on_31 = |r: &mut coppercraft_altium::pcb::Region| {
        let mut props = r.props();
        props.set("V7_LAYER", "MECHANICAL31");
        r.set_layer_id(72);
        r.set_props(&props);
    };
    on_31(&mut doc.regions_mut()[1]);
    on_31(&mut doc.shape_regions_mut()[1]);
    let want = (vec![(72, 0x0102_001F); 4], vec![Some("MECHANICAL31".to_string())]);
    assert_eq!(outline_of_part(&doc), want);

    let (src, mut p) = saved("outline", &doc);
    let (files, _) = render_new(&p).unwrap();
    let new = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
    assert_eq!(outline_of_part(&new), want, "a new export");
    p.boards[0].components[0].placement.mirror = true;
    assert_eq!(outline_of_part(&written(&p, &src)), want, "flipped over the original");
}

/// The layers everything of U1 but its pad, body and name is on, then the body's, by name. A new
/// export draws the name as well, on the overlay.
fn part_layers(d: &PcbDoc) -> (Vec<Option<AltiumLayer>>, Vec<Option<String>>) {
    let of = |c: Option<u16>| c == Some(0);
    let mut out = vec![];
    macro_rules! add {
        ($($of:ident),*) => { $(out.extend(d.$of().iter().filter(|r| of(r.component())).map(|r| Some(r.layer())));)* };
    }
    add!(tracks, arcs, fills);
    let named = |t: &str| matches!(t, "U1" | ".Designator");
    out.extend(d.texts().iter().filter(|r| of(r.component()) && !named(&r.text())).map(|r| Some(r.layer())));
    out.extend(d.regions().iter().chain(d.shape_regions()).filter(|r| of(r.component())).map(|r| AltiumLayer::from_v7_name(&r.props().get("V7_LAYER")?)));
    (out, d.bodies().iter().chain(d.shape_bodies()).map(|b| b.props().get("V7_LAYER")).collect())
}

/// A flipped part swaps the mechanical layers that the file pairs, not only 15 and 16 (#1084).
#[test]
fn a_flipped_part_swaps_the_layer_pairs_of_the_file() {
    swaps_a_pair(2, 3);
}

/// Mechanical 17 to 32 have no byte of their own: the flip goes to and from their full number.
#[test]
fn a_flipped_part_swaps_a_pair_with_a_high_mechanical_layer() {
    swaps_a_pair(13, 17);
    swaps_a_pair(17, 13);
    swaps_a_pair(18, 32);
}

/// U1's outline is on Mechanical `from`, which the file pairs with `to`, and its bodies on 1,
/// paired with 31.
fn swaps_a_pair(from: u8, to: u8) {
    let mut doc = original();
    let name = |n: u8| format!("MECHANICAL{n}");
    let pairs = [("MECHPAIR1L1", name(from)), ("MECHPAIR1L2", name(to)), ("MECHPAIR2L1", name(31)), ("MECHPAIR2L2", name(1))];
    pairs.iter().for_each(|(k, v)| doc.board_records_mut()[0].set(k, v));
    macro_rules! outline {
        ($($to:ident),*) => { $(assert!(doc.$to()[1].set_layer(AltiumLayer::Mechanical(from)));)* };
    }
    outline!(tracks_mut, arcs_mut, fills_mut, texts_mut);
    let region = |r: &mut coppercraft_altium::pcb::Region| {
        let mut props = r.props();
        props.set("V7_LAYER", &name(from));
        r.set_layer_id(AltiumLayer::Mechanical(from).byte());
        r.set_props(&props);
    };
    region(&mut doc.regions_mut()[1]);
    region(&mut doc.shape_regions_mut()[1]);
    let all = |outline: u8, body: u8| (vec![Some(AltiumLayer::Mechanical(outline)); 6], vec![Some(format!("MECHANICAL{body}")); 2]);
    assert_eq!(part_layers(&doc), all(from, 1));

    let (src, p) = saved(&format!("pairs{from}"), &doc);
    let mut q = p.clone();
    q.boards[0].components[0].placement.mirror = true;
    let now = written(&q, &src);
    assert_eq!(part_layers(&now), all(to, 31), "over the original");
    let (files, _) = render_new(&q).unwrap();
    let new = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
    assert_eq!(part_layers(&new), all(to, 31), "a new export");
    // Both name the same pairs, and give the footprint as it was drawn.
    for (name, d) in [("over", &now), ("new", &new)] {
        assert!(pairs.iter().all(|(k, v)| d.board().unwrap().get(k).as_ref() == Some(v)), "{name}");
        let back = saved(&format!("{name}{from}"), d).1;
        let layers = |p: &Project| p.boards[0].components[0].footprint.items.iter().map(|i| layer_of(&mut i.kind.clone()).copied()).collect::<Vec<_>>();
        assert!(back.boards[0].components[0].placement.mirror && layers(&back) == layers(&p), "{name}: {:?}", layers(&back));
    }
    // A project from before the pairs were read flips by the usual one, and changes nothing else.
    let mut old = p.clone();
    old.boards[0].layer_pairs.clear();
    for q in [&p, &old] {
        let (files, _) = render(q, &src).unwrap();
        assert!(files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1 == std::fs::read(&src).unwrap(), "byte for byte the same");
    }
    old.boards[0].components[0].placement.mirror = true;
    assert_eq!(part_layers(&written(&old, &src)), all(from, 1), "flipped by the usual pair");
}

/// On every real board: the same edits, and every record names one layer after them.
#[test]
fn corpus_records_are_on_one_layer_after_edits() {
    let files = coppercraft_altium::corpus_files(&["PcbDoc"]);
    if files.is_empty() {
        coppercraft_skips::skip("corpus_records_are_on_one_layer_after_edits", "COPPERCRAFT_CORPUS");
        return;
    }
    for src in files {
        let orig = PcbDoc::read(&src).unwrap();
        let everywhere = agree(&orig);
        let mut p = import(&src).unwrap().project;
        let b = &mut p.boards[0];
        let mut moved = 0;
        for it in b.items.iter_mut().filter(|i| i.origin.is_some()).step_by(7) {
            if let Some(l) = layer_of(&mut it.kind).filter(|l| matches!(l, Layer::Copper(0) | Layer::TopOverlay)) {
                *l = if *l == Layer::TopOverlay { Layer::BottomOverlay } else { Layer::TopSolder };
                moved += 1;
            }
        }
        let parts = b.components.len().min(5);
        b.components[..parts].iter_mut().for_each(|c| c.placement.mirror = !c.placement.mirror);
        let new = drawn();
        let added = new.len();
        b.items.extend(new.into_iter().filter(|i| !matches!(i.kind, Kind::Track { layer: Layer::Copper(k), .. } if k > 0)).map(Into::into));
        let (files, _) = render(&p, &src).unwrap();
        let now = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
        assert!(agree(&now) <= everywhere);
        println!("layers: {} records before, {} after, {everywhere} keepouts on every layer; {moved} moved, {parts} parts flipped, up to {added} added", numbers(&orig).len(), numbers(&now).len());
    }
}
