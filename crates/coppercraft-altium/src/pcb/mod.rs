//! Lossless codec for Altium PcbDoc (and PcbLib) files.
//!
//! A PcbDoc is an OLE compound file (see [`crate::ole`]) with one storage per object kind, each
//! holding a `Header` stream (record count) and a `Data` stream (the records). Every `Data`
//! stream decodes to a [`Records`] list whose items keep their exact bytes, plus an opaque tail
//! for anything that could not be framed, so `encode(decode(bytes)) == bytes` always holds.
//!
//! Typed views ([`Track`], [`Arc`], [`Via`], [`Pad`], [`Fill`], [`Text`], [`Region`], [`Body`],
//! [`Model`], [`PropRecord`]) read fields at fixed offsets and patch them in place, so an edited
//! record re-encodes with every byte it was not asked to change intact.
//!
//! Coordinates are `i32` in 1/10000 mil (see [`units`]); angles are `f64` degrees; net and
//! component indices are `u16` with `0xFFFF` meaning none (exposed as `Option<u16>`).

pub mod arcs;
pub mod bodies;
pub mod build;
pub mod fills;
pub mod layer;
pub mod lib;
pub mod models;
pub mod pads;
pub mod prim;
pub mod props;
pub mod record;
pub mod regions;
pub mod stack;
pub mod texts;
pub mod tracks;
pub mod unions;
pub mod units;
pub mod vias;
pub mod wide;

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

pub use arcs::Arc;
pub use bodies::Body;
pub use fills::Fill;
pub use layer::Layer;
pub use lib::{LibFootprint, PcbLib};
pub use models::{Model, zlib_decompress, zlib_decompress_within};
pub use pads::{Pad, PadSizeShape};
pub use prim::{Prim, Primitive};
pub use props::{PropRec, PropRecord, RuleRecord};
pub use record::{Record, Records};
pub use regions::{Region, Rigid, ShapeVertex, Vertex};
pub use texts::Text;
pub use tracks::Track;
pub use unions::UnionNames;
pub use units::{nm_to_units, units_to_nm};
pub use vias::Via;
pub use wide::WideString;

use crate::ole::{Compound, Stream};

/// A decoded `Data` stream.
#[derive(Debug, Clone, PartialEq)]
pub enum Data {
    Tracks(Records<Track>),
    Arcs(Records<Arc>),
    Vias(Records<Via>),
    Pads(Records<Pad>),
    Fills(Records<Fill>),
    Texts(Records<Text>),
    /// Regions6, ShapeBasedRegions6 and BoardRegions.
    Regions(Records<Region>),
    /// ComponentBodies6 and ShapeBasedComponentBodies6.
    Bodies(Records<Body>),
    WideStrings(Records<WideString>),
    Models(Records<Model>),
    /// Rules6 and Dimensions6: properties after the `u16` kind of rule or dimension.
    Rules(Records<RuleRecord>),
    /// Every other text property stream (Board6, Components6, Nets6, Classes6, Polygons6, ...).
    Props(Records<PropRecord>),
    UnionNames(UnionNames),
    /// Streams with no record structure we know (embedded fonts).
    Opaque(Vec<u8>),
}

impl Data {
    /// Decode the `Data` stream of storage `name` (`"Tracks6"`, `"Board6"`, ...).
    pub fn decode(name: &str, bytes: &[u8]) -> Data {
        match name {
            "Tracks6" => Data::Tracks(Records::decode(bytes)),
            "Arcs6" => Data::Arcs(Records::decode(bytes)),
            "Vias6" => Data::Vias(Records::decode(bytes)),
            "Pads6" => Data::Pads(Records::decode(bytes)),
            "Fills6" => Data::Fills(Records::decode(bytes)),
            "Texts6" | "Texts" => Data::Texts(Records::decode(bytes)),
            "Regions6" | "ShapeBasedRegions6" | "BoardRegions" => Data::Regions(Records::decode(bytes)),
            "ComponentBodies6" | "ShapeBasedComponentBodies6" => Data::Bodies(Records::decode(bytes)),
            "WideStrings6" => Data::WideStrings(Records::decode(bytes)),
            "Models" => Data::Models(Records::decode(bytes)),
            "Rules6" | "Dimensions6" => Data::Rules(Records::decode(bytes)),
            "UnionNames" => UnionNames::decode(bytes).map_or_else(|| Data::Opaque(bytes.to_vec()), Data::UnionNames),
            "EmbeddedFonts6" => Data::Opaque(bytes.to_vec()),
            _ => Data::Props(Records::decode(bytes)),
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        match self {
            Data::Tracks(r) => r.encode(),
            Data::Arcs(r) => r.encode(),
            Data::Vias(r) => r.encode(),
            Data::Pads(r) => r.encode(),
            Data::Fills(r) => r.encode(),
            Data::Texts(r) => r.encode(),
            Data::Regions(r) => r.encode(),
            Data::Bodies(r) => r.encode(),
            Data::WideStrings(r) => r.encode(),
            Data::Models(r) => r.encode(),
            Data::Rules(r) => r.encode(),
            Data::Props(r) => r.encode(),
            Data::UnionNames(n) => n.encode(),
            Data::Opaque(b) => b.clone(),
        }
    }

    /// Number of framed records (0 for opaque streams).
    pub fn record_count(&self) -> usize {
        match self {
            Data::Tracks(r) => r.len(),
            Data::Arcs(r) => r.len(),
            Data::Vias(r) => r.len(),
            Data::Pads(r) => r.len(),
            Data::Fills(r) => r.len(),
            Data::Texts(r) => r.len(),
            Data::Regions(r) => r.len(),
            Data::Bodies(r) => r.len(),
            Data::WideStrings(r) => r.len(),
            Data::Models(r) => r.len(),
            Data::Rules(r) => r.len(),
            Data::Props(r) => r.len(),
            // Its header says 1 however many names there are.
            Data::UnionNames(_) => 1,
            Data::Opaque(_) => 0,
        }
    }

    /// Bytes that could not be framed into records (the whole stream for opaque data).
    pub fn tail_len(&self) -> usize {
        match self {
            Data::Tracks(r) => r.tail.len(),
            Data::Arcs(r) => r.tail.len(),
            Data::Vias(r) => r.tail.len(),
            Data::Pads(r) => r.tail.len(),
            Data::Fills(r) => r.tail.len(),
            Data::Texts(r) => r.tail.len(),
            Data::Regions(r) => r.tail.len(),
            Data::Bodies(r) => r.tail.len(),
            Data::WideStrings(r) => r.tail.len(),
            Data::Models(r) => r.tail.len(),
            Data::Rules(r) => r.tail.len(),
            Data::Props(r) => r.tail.len(),
            Data::UnionNames(_) => 0,
            Data::Opaque(b) => b.len(),
        }
    }
}

/// What a stream's `Header` counts: its records, but in PrimitiveParameters the lists, each a record
/// that names its part (`PRIMITIVEID`) and then the parameters. With another number there Altium says
/// the section has a wrong format and leaves the parameters out.
fn header_count(name: &str, data: &Data) -> usize {
    match data {
        Data::Props(r) if name == "PrimitiveParameters" => r.items.iter().filter(|r| r.get("PRIMITIVEID").is_some()).count(),
        _ => data.record_count(),
    }
}

/// Storage name of a `/Name/Data` stream path.
fn data_storage(path: &str) -> Option<&str> {
    let rest = path.strip_prefix('/')?;
    let (name, leaf) = rest.split_once('/')?;
    (leaf == "Data" && !name.contains('/')).then_some(name)
}

/// A PcbDoc: the original compound file plus every `Data` stream decoded.
#[derive(Debug, Clone)]
pub struct PcbDoc {
    pub compound: Compound,
    /// Decoded streams keyed by storage name, in file order in `order`.
    pub streams: BTreeMap<String, Data>,
    order: Vec<String>,
    /// Record count each stream decoded to, to know when a Header needs rewriting.
    loaded_counts: BTreeMap<String, usize>,
}

macro_rules! accessors {
    ($($get:ident, $get_mut:ident, $variant:ident, $T:ty, $stream:expr;)*) => {$(
        pub fn $get(&self) -> &[$T] {
            match self.streams.get($stream) {
                Some(Data::$variant(r)) => &r.items,
                _ => &[],
            }
        }

        pub fn $get_mut(&mut self) -> &mut Vec<$T> {
            if !matches!(self.streams.get($stream), Some(Data::$variant(_))) {
                self.insert_stream($stream, Data::$variant(Records::default()));
            }
            match self.streams.get_mut($stream) {
                Some(Data::$variant(r)) => &mut r.items,
                _ => unreachable!(),
            }
        }
    )*};
}

impl PcbDoc {
    pub fn read(path: &Path) -> crate::Result<PcbDoc> {
        Ok(PcbDoc::from_compound(Compound::read(path)?))
    }

    pub fn from_bytes(bytes: &[u8]) -> crate::Result<PcbDoc> {
        Ok(PcbDoc::from_compound(Compound::from_bytes(bytes)?))
    }

    pub fn from_compound(compound: Compound) -> PcbDoc {
        let mut streams = BTreeMap::new();
        let mut order = vec![];
        let mut loaded_counts = BTreeMap::new();
        for s in &compound.streams {
            if let Some(name) = data_storage(&s.path) {
                let d = Data::decode(name, &s.data);
                loaded_counts.insert(name.to_string(), header_count(name, &d));
                order.push(name.to_string());
                streams.insert(name.to_string(), d);
            }
        }
        PcbDoc { compound, streams, order, loaded_counts }
    }

    fn insert_stream(&mut self, name: &str, d: Data) {
        if !self.streams.contains_key(name) {
            self.order.push(name.to_string());
        }
        self.streams.insert(name.to_string(), d);
    }

    /// Re-encode every decoded stream into a copy of the compound file. A `Header` is rewritten
    /// only when the count it holds ([`header_count`]) changed since the stream was loaded.
    pub fn to_compound(&self) -> Compound {
        let mut c = self.compound.clone();
        for name in &self.order {
            let data = &self.streams[name];
            let bytes = data.encode();
            let path = format!("/{name}/Data");
            let hpath = format!("/{name}/Header");
            let count = header_count(name, data);
            let changed = self.loaded_counts.get(name) != Some(&count);
            match c.streams.iter_mut().find(|s| s.path == path) {
                Some(s) => {
                    if s.data != bytes {
                        s.data = bytes;
                    }
                }
                None => {
                    let storage = format!("/{name}");
                    if !c.storages.contains(&storage) {
                        c.storages.push(storage);
                    }
                    c.streams.push(Stream { path: path.clone(), data: bytes });
                }
            }
            if changed {
                let h = (count as u32).to_le_bytes().to_vec();
                match c.streams.iter_mut().find(|s| s.path == hpath) {
                    Some(s) => s.data = h,
                    None => c.streams.push(Stream { path: hpath, data: h }),
                }
            }
        }
        c
    }

    /// Replace (or add) the decoded stream `name`, for [`Self::to_compound`] to write.
    pub fn put_stream(&mut self, name: &str, data: Data) {
        self.insert_stream(name, data);
    }

    pub fn to_bytes(&self) -> crate::Result<Vec<u8>> {
        self.to_compound().to_bytes()
    }

    pub fn write(&self, path: &Path) -> crate::Result<()> {
        self.to_compound().write(path)
    }

    accessors! {
        tracks, tracks_mut, Tracks, Track, "Tracks6";
        arcs, arcs_mut, Arcs, Arc, "Arcs6";
        vias, vias_mut, Vias, Via, "Vias6";
        pads, pads_mut, Pads, Pad, "Pads6";
        fills, fills_mut, Fills, Fill, "Fills6";
        texts, texts_mut, Texts, Text, "Texts6";
        regions, regions_mut, Regions, Region, "Regions6";
        shape_regions, shape_regions_mut, Regions, Region, "ShapeBasedRegions6";
        board_regions, board_regions_mut, Regions, Region, "BoardRegions";
        bodies, bodies_mut, Bodies, Body, "ComponentBodies6";
        shape_bodies, shape_bodies_mut, Bodies, Body, "ShapeBasedComponentBodies6";
        wide_strings, wide_strings_mut, WideStrings, WideString, "WideStrings6";
        models, models_mut, Models, Model, "Models";
        rules, rules_mut, Rules, RuleRecord, "Rules6";
        board_records, board_records_mut, Props, PropRecord, "Board6";
        components, components_mut, Props, PropRecord, "Components6";
        nets, nets_mut, Props, PropRecord, "Nets6";
        classes, classes_mut, Props, PropRecord, "Classes6";
        polygons, polygons_mut, Props, PropRecord, "Polygons6";
        diff_pairs, diff_pairs_mut, Props, PropRecord, "DifferentialPairs6";
        smart_unions, smart_unions_mut, Props, PropRecord, "SmartUnions";
    }

    /// The names of the unions, by union index.
    pub fn union_names(&self) -> &[(u32, String)] {
        match self.streams.get("UnionNames") {
            Some(Data::UnionNames(n)) => &n.0,
            _ => &[],
        }
    }

    /// The same to change; None when the file has names in a form we do not know.
    pub fn union_names_mut(&mut self) -> Option<&mut Vec<(u32, String)>> {
        if !self.streams.contains_key("UnionNames") {
            self.insert_stream("UnionNames", Data::UnionNames(UnionNames::default()));
        }
        match self.streams.get_mut("UnionNames") {
            Some(Data::UnionNames(n)) => Some(&mut n.0),
            _ => None,
        }
    }

    /// The board properties record (Board6, first and only record).
    pub fn board(&self) -> Option<&PropRecord> {
        self.board_records().first()
    }

    /// The layers the board opens without: those its saved 2D view hides.
    pub fn hidden_layers(&self) -> Vec<Layer> {
        let all = |k: &str| self.board_records().iter().find_map(|r| r.get(k));
        let view = all("2DCONFIGURATION");
        let set = view.as_deref().and_then(|v| v.split('`').find_map(|p| p.strip_prefix("CFG2D.TOGGLELAYERS.SET=")));
        Layer::hidden(set, all("TOGGLELAYERS").as_deref())
    }

    /// Text of a Texts6 record: the WideStrings6 copy when present, else the narrow string.
    pub fn text_string(&self, t: &Text) -> String {
        let wide = t.wide_index().and_then(|i| self.wide_strings().iter().find(|w| w.index() == i));
        if let Some(s) = wide.map(WideString::text).filter(|s| !s.is_empty()) {
            return s;
        }
        t.text()
    }

    /// Decompressed STEP data of embedded model `n` (`Models/N`).
    pub fn model_step(&self, n: usize) -> Option<Vec<u8>> {
        self.model_step_within(n, crate::MAX_UNPACKED)
    }

    /// [`Self::model_step`], `None` when it comes to more than `max` bytes.
    pub fn model_step_within(&self, n: usize, max: usize) -> Option<Vec<u8>> {
        zlib_decompress_within(self.compound.stream(&format!("/Models/{n}"))?, max)
    }

    /// Designator of component `i` (`SOURCEDESIGNATOR`), if set.
    pub fn designator(&self, i: usize) -> Option<String> {
        self.components().get(i)?.get("SOURCEDESIGNATOR").filter(|s| !s.is_empty())
    }

    /// The board outline: vertices with optional arc data, from Board6 `VXn/VYn/KINDn`.
    pub fn board_outline(&self) -> Vec<OutlineVertex> {
        self.board().map(PropRecord::outline).unwrap_or_default()
    }

    /// The layer stack of the Board6 record, empty when it gives none.
    pub fn stack(&self) -> stack::Stack {
        self.board().map(stack::Stack::read).unwrap_or_default()
    }

    /// Copper layers of the [`stack`](Self::stack) in order, top to bottom. Just the top layer
    /// for a board record with no stack.
    pub fn copper_layers(&self) -> Vec<StackLayer> {
        if self.board().is_none() {
            return vec![];
        }
        let named = |l: Layer, name: Option<String>| Some(StackLayer { id: l.id()?, name: name.unwrap_or_else(|| l.name()) });
        let out: Vec<StackLayer> = self.stack().copper().filter_map(|(l, r)| named(l, r.name.value.clone())).collect();
        if out.is_empty() { named(Layer::Top, None).into_iter().collect() } else { out }
    }

    /// Every layer of the V9 layer stack (copper, dielectric-less board layers such as paste and
    /// overlay) with its V7 layer id. Empty for files without `V9_STACK_LAYERn_*` keys.
    pub fn stack_layers(&self) -> Vec<StackLayer> {
        let Some(b) = self.board() else { return vec![] };
        let mut out = vec![];
        for i in 0..256 {
            let Some(name) = b.get(&format!("V9_STACK_LAYER{i}_NAME")) else { break };
            let id = b.get_i64(&format!("V9_STACK_LAYER{i}_LAYERID")).map(|v| Layer::from_v7_id(v as u32).id().unwrap_or(0)).unwrap_or(0);
            out.push(StackLayer { id, name });
        }
        out
    }

    pub fn summary(&self) -> Summary {
        Summary {
            tracks: self.tracks().len(),
            arcs: self.arcs().len(),
            vias: self.vias().len(),
            pads: self.pads().len(),
            fills: self.fills().len(),
            texts: self.texts().len(),
            regions: self.regions().len(),
            shape_regions: self.shape_regions().len(),
            bodies: self.bodies().len(),
            shape_bodies: self.shape_bodies().len(),
            polygons: self.polygons().len(),
            components: self.components().len(),
            components_with_designator: (0..self.components().len()).filter(|&i| self.designator(i).is_some()).count(),
            nets: self.nets().len(),
            classes: self.classes().len(),
            rules: self.rules().len(),
            models: self.models().len(),
            copper_layers: self.copper_layers().len(),
            stack_layers: self.stack_layers().len(),
            outline_vertices: self.board_outline().len(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StackLayer {
    /// One byte layer id, 0 when it has none.
    pub id: u8,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OutlineArc {
    pub cx: i32,
    pub cy: i32,
    pub radius: i32,
    pub start_angle: f64,
    pub end_angle: f64,
}

/// One vertex of the Board6 outline, in Altium units.
#[derive(Debug, Clone, PartialEq)]
pub struct OutlineVertex {
    pub x: i32,
    pub y: i32,
    pub arc: Option<OutlineArc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Summary {
    pub tracks: usize,
    pub arcs: usize,
    pub vias: usize,
    pub pads: usize,
    pub fills: usize,
    pub texts: usize,
    pub regions: usize,
    pub shape_regions: usize,
    pub bodies: usize,
    pub shape_bodies: usize,
    pub polygons: usize,
    pub components: usize,
    pub components_with_designator: usize,
    pub nets: usize,
    pub classes: usize,
    pub rules: usize,
    pub models: usize,
    pub copper_layers: usize,
    pub stack_layers: usize,
    pub outline_vertices: usize,
}

impl fmt::Display for Summary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "tracks {}  arcs {}  vias {}  pads {}  fills {}  texts {}", self.tracks, self.arcs, self.vias, self.pads, self.fills, self.texts)?;
        writeln!(f, "regions {} (shape based {})  polygons {}  bodies {} (shape based {})  models {}", self.regions, self.shape_regions, self.polygons, self.bodies, self.shape_bodies, self.models)?;
        writeln!(f, "components {} ({} with designator)  nets {}  classes {}  rules {}", self.components, self.components_with_designator, self.nets, self.classes, self.rules)?;
        write!(f, "copper layers {}  stack layers {}  board outline vertices {}", self.copper_layers, self.stack_layers, self.outline_vertices)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A header: layer, flags, net, polygon, component, 4 unknown bytes.
    fn header(layer: u8, net: u16, comp: u16) -> Vec<u8> {
        let mut h = vec![layer, 0x0C, 0x00];
        h.extend_from_slice(&net.to_le_bytes());
        h.extend_from_slice(&0xFFFFu16.to_le_bytes());
        h.extend_from_slice(&comp.to_le_bytes());
        h.extend_from_slice(&[0xFF; 4]);
        h
    }

    fn sub(data: &[u8]) -> Vec<u8> {
        let mut v = (data.len() as u32).to_le_bytes().to_vec();
        v.extend_from_slice(data);
        v
    }

    fn track(net: u16, x1: i32) -> Vec<u8> {
        let mut d = header(1, net, 0xFFFF);
        for v in [x1, 20, 30, 40, 500] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        d.extend_from_slice(&[7; 12]);
        let mut r = vec![prim::kind::TRACK];
        r.extend(sub(&d));
        r
    }

    #[test]
    fn track_fields_and_patch() {
        let raw = track(5, 10);
        assert_eq!(Track::frame(&raw), Some(raw.len()));
        let mut t = Track::from_raw(raw.clone());
        assert_eq!((t.x1(), t.y1(), t.x2(), t.y2(), t.width()), (10, 20, 30, 40, 500));
        assert_eq!(t.layer(), Layer::Top);
        assert_eq!((t.net(), t.component(), t.polygon()), (Some(5), None, None));
        t.set_x1(-77);
        t.set_net(None);
        assert_eq!(t.x1(), -77);
        assert_eq!(t.net(), None);
        let diff = t.raw().iter().zip(&raw).filter(|(a, b)| a != b).count();
        assert!(diff <= 6 && t.raw().len() == raw.len());
        // a wrong type byte does not frame as a track
        let mut bad = raw;
        bad[0] = prim::kind::VIA;
        assert_eq!(Track::frame(&bad), None);
    }

    #[test]
    fn unknown_trailing_bytes_survive() {
        let mut stream = track(1, 1);
        stream.extend(track(2, 2));
        stream.extend_from_slice(&[0xEE, 0x01, 0x02]);
        let r = Records::<Track>::decode(&stream);
        assert_eq!(r.len(), 2);
        assert_eq!(r.tail, vec![0xEE, 0x01, 0x02]);
        assert_eq!(r.encode(), stream);
        // truncated mid record: everything from there is tail
        let cut = &stream[..stream.len() - 10];
        let r = Records::<Track>::decode(cut);
        assert_eq!(r.len(), 1);
        assert_eq!(r.encode(), cut);
    }

    #[test]
    fn pad_name_edit_resizes_subrecord() {
        let mut main = header(1, 1, 2);
        main.extend_from_slice(&[0; 60]);
        let mut raw = vec![prim::kind::PAD];
        raw.extend(sub(&[1, b'1']));
        raw.extend(sub(&[0]));
        raw.extend(sub(&[1, b'x']));
        raw.extend(sub(&[0]));
        raw.extend(sub(&main));
        raw.extend(sub(&[]));
        assert_eq!(Pad::frame(&raw), Some(raw.len()));
        let mut p = Pad::from_raw(raw);
        assert_eq!(p.name(), "1");
        p.set_x(1234);
        p.set_shapes(2, 2, 2);
        p.set_name("A12");
        assert_eq!(p.name(), "A12");
        assert_eq!((p.x(), p.top_shape(), p.net(), p.component()), (1234, 2, Some(1), Some(2)));
        assert!(p.size_and_shape().is_none());
        assert_eq!(Pad::frame(p.raw()), Some(p.raw().len()));
    }

    #[test]
    fn text_uses_wide_string() {
        let mut main = header(33, 0xFFFF, 0xFFFF);
        main.resize(232, 0);
        main[115..119].copy_from_slice(&0u32.to_le_bytes());
        let mut raw = vec![prim::kind::TEXT];
        raw.extend(sub(&main));
        raw.extend(sub(&[2, b'?', b'?']));
        let t = Text::from_raw(raw);
        let mut w = WideString::from_raw({
            let mut v = 0u32.to_le_bytes().to_vec();
            v.extend_from_slice(&2u32.to_le_bytes());
            v.extend_from_slice(&[0, 0]);
            v
        });
        w.set_text("caf\u{e9}");
        assert_eq!(w.text(), "caf\u{e9}");
        assert_eq!(WideString::frame(w.raw()), Some(w.raw().len()));
        let mut doc = PcbDoc::from_compound(Compound::default());
        doc.texts_mut().push(t.clone());
        doc.wide_strings_mut().push(w);
        assert_eq!(doc.text_string(&doc.texts()[0].clone()), "caf\u{e9}");
        assert_eq!(t.text(), "??");
        assert_eq!(WideString::frame(&{
            // empty string whose NUL bytes are absent: only the 8 byte header
            let mut v = 5u32.to_le_bytes().to_vec();
            v.extend_from_slice(&2u32.to_le_bytes());
            v.extend_from_slice(&[9, 0, 0, 0]);
            v
        }), Some(8));
    }

    fn region_bytes(shape: bool, holes: &[usize]) -> Vec<u8> {
        let props = b"|V7_LAYER=MECHANICAL12|KIND=2\0";
        let mut m = header(1, 0xFFFF, 0xFFFF);
        m.extend_from_slice(&[0; 5]);
        m.extend_from_slice(&(props.len() as u32).to_le_bytes());
        m.extend_from_slice(props);
        m.extend_from_slice(&3u32.to_le_bytes());
        let pts = [(0i32, 0i32), (100, 0), (100, 50)];
        if shape {
            for &(x, y) in pts.iter().chain(&pts[..1]) {
                m.push(0);
                for v in [x, y, 0, 0, 0] {
                    m.extend_from_slice(&v.to_le_bytes());
                }
                m.extend_from_slice(&[0; 16]);
            }
        } else {
            for &(x, y) in &pts {
                m.extend_from_slice(&f64::from(x).to_le_bytes());
                m.extend_from_slice(&f64::from(y).to_le_bytes());
            }
        }
        for &n in holes {
            m.extend_from_slice(&(n as u32).to_le_bytes());
            for i in 0..n {
                m.extend_from_slice(&(i as f64).to_le_bytes());
                m.extend_from_slice(&1.5f64.to_le_bytes());
            }
        }
        let mut r = vec![prim::kind::REGION];
        r.extend(sub(&m));
        r
    }

    #[test]
    fn region_outline_and_holes() {
        for shape in [false, true] {
            let raw = region_bytes(shape, &[4, 5]);
            assert_eq!(Region::frame(&raw), Some(raw.len()));
            let mut r = Region::from_raw(raw);
            assert_eq!(r.kind(), Some(2));
            assert_eq!(r.v7_layer(), Some(Layer::Mechanical(12)));
            let o = r.outline(shape);
            assert_eq!(o.len(), 3);
            assert_eq!((o[2].x, o[2].y), (100.0, 50.0));
            let holes = r.holes(shape).unwrap();
            assert_eq!(holes.iter().map(Vec::len).collect::<Vec<_>>(), vec![4, 5]);
            assert_eq!(holes[1][4], Vertex { x: 4.0, y: 1.5 });
            assert!(r.set_vertex(shape, 0, 7.0, 8.0));
            assert_eq!((r.outline(shape)[0].x, r.outline(shape)[0].y), (7.0, 8.0));
            assert!(!r.set_vertex(shape, 3, 0.0, 0.0));
            if shape {
                let sv = r.shape_outline();
                assert_eq!(sv.len(), 4);
                assert_eq!((sv[3].x, sv[3].y), (7, 8), "closing vertex follows the first");
            }
        }
        // ragged trailing bytes are reported, not guessed
        let mut raw = region_bytes(false, &[]);
        raw.extend_from_slice(&[1, 2, 3]);
        let n = raw.len() as u32 - 5;
        raw[1..5].copy_from_slice(&n.to_le_bytes());
        assert!(Region::from_raw(raw).holes(false).is_none());
    }

    #[test]
    fn doc_edit_updates_header_only_when_count_changes() {
        let mut c = Compound::default();
        let mut data = track(1, 1);
        data.extend(track(2, 2));
        c.storages.push("/Tracks6".into());
        c.streams.push(Stream { path: "/Tracks6/Header".into(), data: vec![9, 0, 0, 0] });
        c.streams.push(Stream { path: "/Tracks6/Data".into(), data });
        let mut doc = PcbDoc::from_compound(c);
        assert_eq!(doc.tracks().len(), 2);
        // unchanged count keeps the (odd) header bytes untouched
        doc.tracks_mut()[1].set_y1(99);
        let out = doc.to_compound();
        assert_eq!(out.stream("/Tracks6/Header"), Some(&[9, 0, 0, 0][..]));
        let t = doc.tracks()[0].clone();
        doc.tracks_mut().push(t);
        let out = doc.to_compound();
        assert_eq!(out.stream("/Tracks6/Header"), Some(&[3, 0, 0, 0][..]));
        // a stream that did not exist before gets a Header too
        doc.arcs_mut();
        let out = doc.to_compound();
        assert_eq!(out.stream("/Arcs6/Data"), Some(&[][..]));
        assert_eq!(out.stream("/Arcs6/Header"), Some(&[0, 0, 0, 0][..]));
    }
}
