//! Records built from nothing, for a PcbDoc written from scratch and for new objects in a file
//! that has no record of that kind to copy. Each record has the length Altium writes and is zero
//! except for what every record needs: no net, polygon or component (0xFFFF), unlocked, and the
//! defaults Altium gives a new object (rules-driven mask and paste, stroke font). Callers set the
//! geometry with the typed setters.

use super::prim::{Prim, Primitive, kind};
use super::record::{Record, wr};
use super::{Arc, Body, Data, Fill, Layer, Model, OutlineVertex, Pad, PcbDoc, PropRecord, Region, Text, Track, Via, WideString};
use crate::ole::{Compound, Stream};

/// Main subrecord header: layer, flags (unlocked), no net, polygon or component, then 0xFF x 4.
fn main(len: usize) -> Vec<u8> {
    let mut m = vec![0, 0x0C, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
    m.resize(len, 0);
    m
}

fn prim(ty: u8, subs: &[Vec<u8>]) -> Prim {
    let mut raw = vec![ty];
    for s in subs {
        raw.extend_from_slice(&(s.len() as u32).to_le_bytes());
        raw.extend_from_slice(s);
    }
    Prim::from_raw(raw)
}

/// A region on v6 layer `layer` with properties `props`, for Regions6 (`shape_based` false: the
/// outline as points, arcs cut into short chords) or ShapeBasedRegions6 (vertices with their
/// arcs, closed by the first vertex's point). An arc vertex runs from it to the next vertex.
pub fn region(layer: u8, props: &PropRecord, outline: &[OutlineVertex], shape_based: bool) -> Region {
    region_with_holes(layer, props, outline, &[], shape_based)
}

/// [`region`] with `holes`, which are points in both streams.
pub fn region_with_holes(layer: u8, props: &PropRecord, outline: &[OutlineVertex], holes: &[Vec<(i32, i32)>], shape_based: bool) -> Region {
    let mut m = outlined(layer, props, outline, shape_based);
    m[14..16].copy_from_slice(&(holes.len() as u16).to_le_bytes());
    for h in holes {
        m.extend_from_slice(&(h.len() as u32).to_le_bytes());
        for n in h.iter().flat_map(|&(x, y)| [x, y]) {
            m.extend_from_slice(&f64::from(n).to_le_bytes());
        }
    }
    Region(prim(kind::REGION, &[m]))
}

/// A 3D body of component `component` (its index in Components6), laid out as a region: for
/// ComponentBodies6 (`shape_based` false) or ShapeBasedComponentBodies6.
pub fn body(layer: u8, component: u16, props: &PropRecord, outline: &[OutlineVertex], shape_based: bool) -> Body {
    let mut m = outlined(layer, props, outline, shape_based);
    m[7..9].copy_from_slice(&component.to_le_bytes());
    Body(prim(kind::BODY, &[m]))
}

/// Embed a STEP file as the next model: its `Models/Data` record `props` and the stream
/// `Models/N`. Returns N.
pub fn add_model(doc: &mut PcbDoc, props: PropRecord, step: &[u8]) -> usize {
    let n = doc.models().len();
    doc.models_mut().push(Model(props));
    doc.compound.streams.push(Stream { path: format!("/Models/{n}"), data: zlib_stored(step) });
    n
}

/// `data` in zlib's wrapper as stored (uncompressed) deflate blocks.
pub fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let chunks: Vec<&[u8]> = if data.is_empty() { vec![&[]] } else { data.chunks(0xFFFF).collect() };
    for (i, c) in chunks.iter().enumerate() {
        out.push(u8::from(i + 1 == chunks.len()));
        let n = c.len() as u16;
        out.extend_from_slice(&n.to_le_bytes());
        out.extend_from_slice(&(!n).to_le_bytes());
        out.extend_from_slice(c);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in data {
        a = (a + u32::from(x)) % 65521;
        b = (b + a) % 65521;
    }
    out.extend_from_slice(&(b << 16 | a).to_be_bytes());
    out
}

/// The main subrecord of a region or body.
fn outlined(layer: u8, props: &PropRecord, outline: &[OutlineVertex], shape_based: bool) -> Vec<u8> {
    let mut m = main(18);
    m[0] = layer;
    m.extend_from_slice(props.raw());
    m.extend_from_slice(&vertices(outline, shape_based));
    m
}

/// The vertices of a region or body: their number and each of them.
pub(super) fn vertices(outline: &[OutlineVertex], shape_based: bool) -> Vec<u8> {
    let mut m = vec![];
    if shape_based {
        m.extend_from_slice(&(outline.len() as u32).to_le_bytes());
        // The closing copy is a plain point: as Altium writes it when the first vertex is a line,
        // and KiCad would draw a round one's arc a second time.
        let close = outline.first().map(|v| OutlineVertex { arc: None, ..v.clone() });
        for v in outline.iter().cloned().chain(close) {
            let a = v.arc.clone().unwrap_or(super::OutlineArc { cx: 0, cy: 0, radius: 0, start_angle: 0.0, end_angle: 0.0 });
            m.push(u8::from(v.arc.is_some()));
            for n in [v.x, v.y, a.cx, a.cy, a.radius] {
                m.extend_from_slice(&n.to_le_bytes());
            }
            m.extend_from_slice(&a.start_angle.to_le_bytes());
            m.extend_from_slice(&a.end_angle.to_le_bytes());
        }
    } else {
        let pts = chords(outline);
        m.extend_from_slice(&(pts.len() as u32).to_le_bytes());
        for (x, y) in pts {
            m.extend_from_slice(&x.to_le_bytes());
            m.extend_from_slice(&y.to_le_bytes());
        }
    }
    m
}

/// The outline as points, each arc cut into chords of at most 10 degrees, walked from its vertex
/// towards the next one.
fn chords(outline: &[OutlineVertex]) -> Vec<(f64, f64)> {
    let mut out = vec![];
    for (i, v) in outline.iter().enumerate() {
        out.push((f64::from(v.x), f64::from(v.y)));
        let Some(a) = &v.arc else { continue };
        let next = &outline[(i + 1) % outline.len()];
        let (cx, cy, r) = (f64::from(a.cx), f64::from(a.cy), f64::from(a.radius));
        let at = |x: i32, y: i32| (f64::from(y) - cy).atan2(f64::from(x) - cx).to_degrees();
        let (from, to) = (at(v.x, v.y), at(next.x, next.y));
        // Counter-clockwise from start to end angle; walk it backwards when the vertex sits at the end.
        let ccw = (from - a.start_angle).rem_euclid(360.0).min((a.start_angle - from).rem_euclid(360.0)) <= (from - a.end_angle).rem_euclid(360.0).min((a.end_angle - from).rem_euclid(360.0));
        let sweep = if ccw { (to - from).rem_euclid(360.0) } else { -(from - to).rem_euclid(360.0) };
        let sweep = if sweep == 0.0 && v.x == next.x && v.y == next.y { if ccw { 360.0 } else { -360.0 } } else { sweep };
        let n = (sweep.abs() / 10.0).ceil().max(1.0) as usize;
        for k in 1..n {
            let t = (from + sweep * k as f64 / n as f64).to_radians();
            out.push((cx + r * t.cos(), cy + r * t.sin()));
        }
    }
    out
}

pub fn track() -> Track {
    Track(prim(kind::TRACK, &[main(45)]))
}

pub fn arc() -> Arc {
    Arc(prim(kind::ARC, &[main(56)]))
}

pub fn fill() -> Fill {
    Fill(prim(kind::FILL, &[main(46)]))
}

/// Ten mil in units.
const MIL10: i32 = 100_000;

/// A via with Altium's default thermal relief (4 spokes, 10 mil gap and width), mask expansion
/// from the rules, and the simple (one diameter) stack.
pub fn via() -> Via {
    let mut m = main(299);
    wr(&mut m, 32, &MIL10.to_le_bytes());
    m[36] = 4;
    wr(&mut m, 38, &MIL10.to_le_bytes());
    wr(&mut m, 42, &(2 * MIL10).to_le_bytes());
    wr(&mut m, 46, &(2 * MIL10).to_le_bytes());
    wr(&mut m, 54, &(MIL10 * 4 / 10).to_le_bytes());
    let mut v = Via(prim(kind::VIA, &[m]));
    v.set_layer(Layer::MultiLayer);
    v
}

/// Make `v` a simple-stack via: every entry of its per-layer diameter table is its diameter.
pub fn simple_via(v: &mut Via) {
    let d = v.diameter().to_le_bytes();
    let m = v.0.sub_mut(0);
    if m.len() >= 75 + 32 * 4 {
        m[74] = 0;
        for k in 0..32 {
            wr(m, 75 + k * 4, &d);
        }
    }
}

/// A pad named `name`: simple stack, mask and paste from the rules, and the 651 byte
/// size-and-shape block (so rounded rectangles and slots have somewhere to go).
pub fn pad(name: &str) -> Pad {
    let n = &name.as_bytes()[..name.len().min(255)];
    let mut sub0 = vec![n.len() as u8];
    sub0.extend_from_slice(n);
    let mut m = main(170);
    m[101] = 1;
    m[102] = 1;
    Pad(prim(kind::PAD, &[sub0, vec![0], b"\x04|&|0".to_vec(), vec![0], m, vec![0; 651]]))
}

/// Pad stack mode: 0 one shape on every layer, 1 top, middle and bottom.
pub fn set_pad_mode(p: &mut Pad, mode: u8) {
    wr(p.0.sub_mut(4), 62, &[mode]);
}

/// A slotted hole: the hole shape byte and the slot length (units) of the size-and-shape block.
pub fn set_pad_slot(p: &mut Pad, length: i32, rotation: f64) {
    let s = p.0.sub_mut(5);
    if s.len() >= 275 {
        s[262] = 2;
        wr(s, 263, &length.to_le_bytes());
        wr(s, 267, &rotation.to_le_bytes());
    }
}

pub(crate) fn utf16_64(s: &str) -> Vec<u8> {
    let mut b: Vec<u8> = s.encode_utf16().take(31).flat_map(u16::to_le_bytes).collect();
    b.resize(64, 0);
    b
}

/// A stroke font text with string `text`, whose UTF-16 copy is entry `wide` of WideStrings6.
/// `special` marks a component's designator (`Some(true)`) or comment (`Some(false)`).
pub fn text(text: &str, wide: u32, special: Option<bool>) -> Text {
    let mut m = main(232);
    wr(&mut m, 25, &1u16.to_le_bytes());
    m[40] = u8::from(special == Some(false));
    m[41] = u8::from(special == Some(true));
    wr(&mut m, 46, &utf16_64("Arial"));
    wr(&mut m, 115, &wide.to_le_bytes());
    // The anchor is the bottom left corner.
    m[132] = 3;
    // The sizes and look of a bar code, which Altium gives any text.
    for (at, v) in [(137, 10_500_000i32), (141, 2_100_000), (145, 200_000), (149, 200_000)] {
        wr(&mut m, at, &v.to_le_bytes());
    }
    m[158] = 1;
    m[159] = 1;
    wr(&mut m, 161, &utf16_64("Arial"));
    // The layer id after this and the wide copy count: without it Altium shows a special string as
    // it is written, and the first 255 letters of a long text.
    m[225] = 1;
    let mut t = Text(prim(kind::TEXT, &[m, vec![0]]));
    let narrow: String = text.chars().map(|c| if c.is_ascii() { c } else { '?' }).collect();
    t.set_text(&narrow);
    t
}

/// WideStrings6 entry `index` holding `text`.
pub fn wide_string(index: u32, text: &str) -> WideString {
    let mut raw = index.to_le_bytes().to_vec();
    raw.extend_from_slice(&[0; 4]);
    let mut w = WideString::from_raw(raw);
    w.set_text(text);
    w
}

/// One copper or plane layer of a new board, top to bottom.
#[derive(Debug, Clone, PartialEq)]
pub struct CopperLayer {
    /// One byte Altium id: 1 top, 2..=31 mid layers, 32 bottom, 39..=54 planes.
    pub id: u8,
    pub name: String,
    /// Copper thickness, units.
    pub thickness: i32,
    /// The dielectric below this layer (ignored for the last).
    pub dielectric: Dielectric,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Dielectric {
    pub height: i32,
    pub constant: f64,
    pub material: String,
    /// Altium's `DIELTYPE` (1 core, 2 prepreg); by position when it is not known.
    pub ply: Option<u8>,
}

impl Default for Dielectric {
    fn default() -> Self {
        Dielectric { height: 126_000, constant: 4.8, material: "FR-4".into(), ply: None }
    }
}

/// A length the way Altium writes it in property records (`10mil`, `0.5mil`).
pub fn mil(units: i32) -> String {
    let s = format!("{:.4}", f64::from(units) / 10_000.0);
    format!("{}mil", s.trim_end_matches('0').trim_end_matches('.'))
}

/// The legacy layer names Altium keeps after the 74 drawing layers.
const SYSTEM_LAYERS: [&str; 8] = ["Connections", "Background", "DRC Error Markers", "Selections", "Visible Grid 1", "Visible Grid 2", "Pad Holes", "Via Holes"];

/// Board6 properties for a board with `copper` (top to bottom) and `outline`: the legacy layer
/// table (`LAYERn...` for every layer 1..=82, copper chained by `PREV`/`NEXT`), the outline
/// vertices and the origin.
pub fn board_record(copper: &[CopperLayer], outline: &[OutlineVertex]) -> PropRecord {
    let mut kv: Vec<(String, String)> = vec![("RECORD".into(), "Board".into()), ("ORIGINX".into(), "0mil".into()), ("ORIGINY".into(), "0mil".into())];
    for id in 1..=82u8 {
        let pos = copper.iter().position(|c| c.id == id);
        let name = match pos {
            Some(k) => copper[k].name.clone(),
            None if id <= 74 => Layer::from_id(id).name(),
            None => SYSTEM_LAYERS[usize::from(id - 75)].into(),
        };
        let link = |k: Option<usize>| k.and_then(|k| copper.get(k)).map_or(0, |c| c.id).to_string();
        let (prev, next) = match pos {
            Some(k) => (link(k.checked_sub(1)), link(Some(k + 1))),
            None => ("0".into(), "0".into()),
        };
        let l = format!("LAYER{id}");
        kv.push((format!("{l}NAME"), name));
        kv.push((format!("{l}PREV"), prev));
        kv.push((format!("{l}NEXT"), next));
        kv.push((format!("{l}MECHENABLED"), if id == 57 { "TRUE" } else { "FALSE" }.into()));
        let c = pos.map(|k| &copper[k]);
        kv.push((format!("{l}COPTHICK"), mil(c.map_or(14_000, |c| c.thickness))));
        let d = c.map(|c| c.dielectric.clone()).unwrap_or_default();
        let ply = pos.filter(|k| k + 1 < copper.len()).map_or(0, |k| d.ply.unwrap_or(if k == 0 { 1 } else { 2 }));
        kv.push((format!("{l}DIELTYPE"), ply.to_string()));
        kv.push((format!("{l}DIELCONST"), format!("{:.3}", d.constant)));
        kv.push((format!("{l}DIELHEIGHT"), mil(d.height)));
        kv.push((format!("{l}DIELMATERIAL"), d.material));
    }
    kv.push(("LAYERSETSCOUNT".into(), "1".into()));
    for (i, v) in outline.iter().enumerate() {
        kv.push((format!("KIND{i}"), u8::from(v.arc.is_some()).to_string()));
        kv.push((format!("VX{i}"), mil(v.x)));
        kv.push((format!("VY{i}"), mil(v.y)));
        let a = v.arc.as_ref();
        kv.push((format!("CX{i}"), mil(a.map_or(0, |a| a.cx))));
        kv.push((format!("CY{i}"), mil(a.map_or(0, |a| a.cy))));
        kv.push((format!("SA{i}"), format!("{:.6}", a.map_or(0.0, |a| a.start_angle))));
        kv.push((format!("EA{i}"), format!("{:.6}", a.map_or(0.0, |a| a.end_angle))));
        kv.push((format!("R{i}"), mil(a.map_or(0, |a| a.radius))));
    }
    PropRecord::from_pairs(&kv)
}

/// Every stream a PcbDoc must have (KiCad's importer reports a missing one), in Altium's order.
pub const STREAMS: [&str; 20] = [
    "Board6",
    "Classes6",
    "DifferentialPairs6",
    "Nets6",
    "Components6",
    "ComponentBodies6",
    "Dimensions6",
    "Polygons6",
    "Rules6",
    "Arcs6",
    "Pads6",
    "Vias6",
    "Tracks6",
    "Texts6",
    "Fills6",
    "Regions6",
    "ShapeBasedRegions6",
    "WideStrings6",
    "UniqueIDPrimitiveInformation",
    "ExtendedPrimitiveInformation",
];

impl PcbDoc {
    /// An empty PcbDoc: the file headers, `board` as its Board6 record, and every other stream
    /// empty.
    pub fn blank(board: PropRecord) -> PcbDoc {
        let mut c = Compound::default();
        // "PCB 5.0 Binary File" as Altium writes it: a length of 19 and the first 20 bytes of
        // the UTF-16 text.
        let mut fh = 19u32.to_le_bytes().to_vec();
        fh.extend("PCB 5.0 Binary File".encode_utf16().flat_map(u16::to_le_bytes).take(20));
        c.streams.push(Stream { path: "/FileHeader".into(), data: fh });
        let mut six = 19u32.to_le_bytes().to_vec();
        six.extend_from_slice(b"\x13PCB 6.0 Binary File");
        six.extend_from_slice(&5.01f64.to_le_bytes());
        c.streams.push(Stream { path: "/FileHeaderSix".into(), data: six });
        let mut doc = PcbDoc::from_compound(c);
        for name in STREAMS {
            doc.insert_stream(name, Data::decode(name, &[]));
        }
        doc.board_records_mut().push(board);
        doc
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_records_read_back() {
        let mut d = PcbDoc::blank(board_record(
            &[
                CopperLayer { id: 1, name: "Top".into(), thickness: 14_000, dielectric: Dielectric::default() },
                CopperLayer { id: 32, name: "Bottom".into(), thickness: 14_000, dielectric: Dielectric::default() },
            ],
            &[OutlineVertex { x: 0, y: 0, arc: None }, OutlineVertex { x: 100_000, y: 0, arc: None }, OutlineVertex { x: 100_000, y: 100_000, arc: None }],
        ));
        let mut t = track();
        t.set_x2(5000);
        t.set_layer_id(1);
        d.tracks_mut().push(t);
        let mut p = pad("A12");
        p.set_hole(300);
        set_pad_slot(&mut p, 900, 0.0);
        d.pads_mut().push(p);
        let mut v = via();
        v.set_diameter(1234);
        simple_via(&mut v);
        d.vias_mut().push(v);
        d.texts_mut().push(text("Hé", 0, Some(true)));
        d.wide_strings_mut().push(wide_string(0, "Hé"));
        let back = PcbDoc::from_bytes(&d.to_bytes().unwrap()).unwrap();
        assert_eq!(back.copper_layers().iter().map(|l| (l.id, l.name.as_str())).collect::<Vec<_>>(), vec![(1, "Top"), (32, "Bottom")]);
        assert_eq!(back.board_outline().len(), 3);
        assert_eq!((back.tracks()[0].x2(), back.tracks()[0].net(), back.tracks()[0].component()), (5000, None, None));
        assert_eq!(back.pads()[0].name(), "A12");
        assert_eq!(back.pads()[0].size_and_shape().map(|s| (s.hole_shape(), s.slot_size())), Some((2, 900)));
        assert_eq!(back.vias()[0].diameter(), 1234);
        assert_eq!(back.text_string(&back.texts()[0]), "Hé");
        assert_eq!(back.texts()[0].text(), "H?");
        for s in STREAMS {
            assert!(back.compound.stream(&format!("/{s}/Header")).is_some(), "{s} has a header");
        }
    }

    #[test]
    fn regions_bodies_and_models_read_back() {
        let mut d = PcbDoc::blank(board_record(&[], &[]));
        let arc = super::super::OutlineArc { cx: 0, cy: 0, radius: 1000, start_angle: 0.0, end_angle: 180.0 };
        let half = [OutlineVertex { x: 1000, y: 0, arc: Some(arc) }, OutlineVertex { x: -1000, y: 0, arc: None }];
        let props = PropRecord::from_pairs(&[("V7_LAYER", "TOP"), ("MODELID", "{ABC}")]);
        d.regions_mut().push(region(74, &props, &half, false));
        d.bodies_mut().push(body(1, 3, &props, &half, false));
        d.shape_bodies_mut().push(body(1, 3, &props, &half, true));
        let step: Vec<u8> = (0..70_000u32).map(|i| (i % 251) as u8).collect();
        assert_eq!(add_model(&mut d, PropRecord::from_pairs(&[("ID", "{ABC}"), ("NAME", "x.step")]), &step), 0);
        let back = PcbDoc::from_bytes(&d.to_bytes().unwrap()).unwrap();
        // 180 degrees in 10 degree chords: 18 points from the arc vertex, then the line vertex.
        assert_eq!(back.regions()[0].outline(false).len(), 19);
        let b = &back.bodies()[0];
        assert_eq!((b.component(), b.layer(), b.model_id().as_deref(), b.outline(false).len()), (Some(3), Layer::Top, Some("{ABC}"), 19));
        let shape = back.shape_bodies()[0].shape_outline();
        assert_eq!(shape.iter().map(|v| (v.is_round, v.x)).collect::<Vec<_>>(), vec![(true, 1000), (false, -1000), (false, 1000)]);
        assert_eq!(back.models()[0].name().as_deref(), Some("x.step"));
        assert_eq!(back.model_step(0), Some(step));
        assert_eq!(crate::pcb::zlib_decompress(&zlib_stored(b"")), Some(vec![]));
    }
}
