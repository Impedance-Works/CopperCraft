//! What Properties shows of the objects on a board, read in one pass over the selection.

use super::super::panels::{arrays, dimprops, len_text};
use super::super::{Shell, areas};
use super::view::{Extra, Group, Run, View};
use super::{Ed, Field, Lists, MIXED, NO_NET, Of, plural};
use crate::view;
use coppercraft_engine::Sel;
use coppercraft_engine::commands::polygon_vertex::corners_of;
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::pcb::{self, Kind, Layer, NetId};
use coppercraft_model::{Id, panel, part_text};
use serde_json::{Value, json};
use std::collections::HashMap;

/// Pad shapes: the name on screen and in commands.
const SHAPES: &[(&str, &str)] = &[("Round", "\"round\""), ("Rectangular", "\"rect\""), ("Octagonal", "\"octagon\""), ("Rounded Rectangle", "\"roundrect\"")];
const CONNECT: &[(&str, &str)] = &[("Board rule", "\"rule\""), ("Relief", "\"relief\""), ("Relief, 45 degrees", "\"relief45\""), ("Direct", "\"direct\""), ("No Connect", "\"none\"")];
const MASK: &[(&str, &str)] = &[("Covered both sides", "\"covered\""), ("Open on top", "\"open_top\""), ("Open on bottom", "\"open_bottom\""), ("Open both sides", "\"open\"")];
const SIDES: &[(&str, &str, &str)] = &[("\"top\"", "Top", "On the top side"), ("\"bottom\"", "Bottom", "On the bottom side")];
pub(super) const PROTECTION: &[(&str, &str)] = &[
    ("None", "null"),
    ("Type Ia, tented, one side", "\"Ia\""),
    ("Type Ib, tented, both sides", "\"Ib\""),
    ("Type IIa, tented and covered, one side", "\"IIa\""),
    ("Type IIb, tented and covered, both sides", "\"IIb\""),
    ("Type IIIa, plugged, one side", "\"IIIa\""),
    ("Type IIIb, plugged, both sides", "\"IIIb\""),
    ("Type IVa, plugged and covered, one side", "\"IVa\""),
    ("Type IVb, plugged and covered, both sides", "\"IVb\""),
    ("Type V, filled", "\"V\""),
    ("Type VIa, filled and covered, one side", "\"VIa\""),
    ("Type VIb, filled and covered, both sides", "\"VIb\""),
    ("Type VII, filled and capped", "\"VII\""),
];

fn mask_word(open: pcb::Sides) -> &'static str {
    MASK[match (open.top, open.bottom) {
        (false, false) => 0,
        (true, false) => 1,
        (false, true) => 2,
        (true, true) => 3,
    }].1
}

fn protection_word(p: Option<pcb::ViaProtection>) -> &'static str {
    match p {
        None => PROTECTION[0].1,
        Some(p) => pcb::ViaProtection::ALL.iter().position(|&x| x == p).map_or(PROTECTION[0].1, |n| PROTECTION[n + 1].1),
    }
}

/// A value before it is written out, so that many objects are compared without making text.
#[derive(Clone, PartialEq)]
enum V {
    Len(Coord),
    Deg(f64),
    On(bool),
    Layer(Layer),
    Net(Option<NetId>),
    Str(&'static str),
    Word(String),
}

/// One row of an object. `now` is None once two objects differ.
struct Row {
    section: &'static str,
    label: &'static str,
    prop: &'static str,
    ed: Ed,
    now: Option<V>,
}

#[derive(Default)]
struct Rows(Vec<Row>);

impl Rows {
    fn add(&mut self, section: &'static str, label: &'static str, prop: &'static str, ed: Ed, now: V) {
        self.0.push(Row { section, label, prop, ed, now: Some(now) });
    }

    fn len(&mut self, label: &'static str, prop: &'static str, now: Coord) {
        self.add("General", label, prop, Ed::Len, V::Len(now));
    }

    fn at(&mut self, section: &'static str, labels: [&'static str; 2], props: [&'static str; 2], p: Point) {
        self.add(section, labels[0], props[0], Ed::Len, V::Len(p.x));
        self.add(section, labels[1], props[1], Ed::Len, V::Len(p.y));
    }

    /// Keep the rows `next` has too, and forget the values that differ.
    fn meet(&mut self, next: &Rows) {
        let mut n = 0;
        self.0.retain_mut(|r| {
            let same = |t: &&Row| t.prop == r.prop && t.label == r.label;
            let Some(t) = next.0.get(n).filter(same).or_else(|| next.0.iter().find(same)) else { return false };
            if t.now != r.now {
                r.now = None;
            }
            n += 1;
            true
        });
    }
}

/// One kind of object on a board, in the order the chips have.
#[derive(Clone, Copy, PartialEq)]
enum What {
    Component,
    Track,
    Arc,
    Via,
    Pad,
    Polygon,
    Region,
    Text,
    Dimension,
    Array,
    /// Of a part's footprint, so only to look at.
    Primitive,
}

const ALL: [(What, &str); 11] = [
    (What::Component, "component"), (What::Track, "track"), (What::Arc, "arc"), (What::Via, "via"), (What::Pad, "pad"), (What::Polygon, "polygon"),
    (What::Region, "region"), (What::Text, "text"), (What::Dimension, "dimension"), (What::Array, "board array"), (What::Primitive, "pad or shape of a part"),
];

fn what(k: &Kind) -> What {
    match k {
        Kind::Track { .. } => What::Track,
        Kind::Arc { .. } => What::Arc,
        Kind::Via(_) => What::Via,
        Kind::Pad(_) => What::Pad,
        Kind::Pour(_) => What::Polygon,
        Kind::Region { .. } | Kind::Fill { .. } => What::Region,
        Kind::Text(_) => What::Text,
        Kind::Dimension(_) => What::Dimension,
    }
}

/// The rows of a primitive. Where it is only shows for `one`; `editable` is false inside a part,
/// and `last` is the board's bottom copper layer.
fn kind_rows(k: &Kind, net: Option<NetId>, one: bool, editable: bool, last: u8, f: &mut Rows) {
    const G: &str = "General";
    if !matches!(k, Kind::Text(_) | Kind::Dimension(_) | Kind::Pad(_) | Kind::Pour(_)) {
        f.add(G, "Net", "net", Ed::Net, V::Net(net));
    }
    match k {
        Kind::Track { layer, width, a, b } => {
            f.add(G, "Layer", "layer", Ed::From(Of::Copper), V::Layer(*layer));
            f.len("Width", "width", *width);
            if one {
                f.at("Location", ["Start X", "Start Y"], ["start_x", "start_y"], *a);
                f.at("Location", ["End X", "End Y"], ["end_x", "end_y"], *b);
            }
        }
        Kind::Arc { layer, width, arc } => {
            f.add(G, "Layer", "layer", Ed::From(Of::Copper), V::Layer(*layer));
            f.len("Width", "width", *width);
            if one {
                f.at("Location", ["Center X", "Center Y"], ["centre_x", "centre_y"], arc.centre);
            }
            f.add("Location", "Radius", "radius", Ed::Len, V::Len(arc.radius));
            f.add("Location", "Start Angle", "start_angle", Ed::Deg, V::Deg(arc.start));
            f.add("Location", "End Angle", "end_angle", Ed::Deg, V::Deg((arc.start + arc.sweep).rem_euclid(360.0)));
        }
        Kind::Via(v) => {
            f.len("Hole Size", "hole", v.hole);
            f.len("Diameter", "diameter", v.diameter);
            if one {
                f.at("Location", ["Location X", "Location Y"], ["at_x", "at_y"], v.at);
            }
            f.add("Location", "Start Layer", "from", Ed::From(Of::Copper), V::Layer(v.from));
            f.add("Location", "End Layer", "to", Ed::From(Of::Copper), V::Layer(v.to));
            if editable {
                f.add("Solder mask", "Openings", "mask", Ed::Pick(MASK), V::Str(mask_word(v.mask.open)));
                f.add("Solder mask", "Protection", "protection", Ed::Pick(PROTECTION), V::Str(protection_word(v.mask.protection)));
                f.add("Solder mask", "Past pad", "mask_expansion", Ed::Len, v.mask.expansion.map_or(V::Str("rule"), V::Len));
            }
        }
        Kind::Pad(p) => {
            f.add(G, "Designator", "name", Ed::Text, V::Word(p.name.clone()));
            match &p.hole {
                None => f.add(G, "Layer", "layer", Ed::From(Of::Copper), V::Layer(p.layer)),
                Some(_) => f.add(G, "Layer", "", Ed::Info, V::Layer(p.layer)),
            }
            f.add(G, "Net", "net", Ed::Net, V::Net(net));
            if one {
                f.at("Location", ["Location X", "Location Y"], ["at_x", "at_y"], p.at);
            }
            f.add("Location", "Rotation", "angle", Ed::Deg, V::Deg(p.angle));
            if let Some(h) = &p.hole {
                f.add("Shape", "Hole Size", "hole", Ed::Len, V::Len(h.diameter));
                f.add("Shape", "Plated", "plated", Ed::Check, V::On(h.plated));
            }
            let same = |s: &pcb::PadShape| std::mem::discriminant(s) == std::mem::discriminant(&p.shape);
            let shapes = [pcb::PadShape::Round, pcb::PadShape::Rect, pcb::PadShape::Octagon, pcb::PadShape::RoundRect(25)];
            f.add("Shape", "Shape", "shape", Ed::Pick(SHAPES), V::Str(shapes.iter().position(same).map_or("", |n| SHAPES[n].1)));
            f.at("Shape", ["Size X", "Size Y"], ["size_x", "size_y"], p.size);
            if editable {
                let (top, bottom) = (p.layer == Layer::Copper(0), p.layer == Layer::Copper(last));
                let open = if p.hole.is_some() {
                    pcb::Sides { top: !p.expansion.tented.top, bottom: !p.expansion.tented.bottom }
                } else if top {
                    pcb::Sides { top: !p.expansion.tented.top, bottom: false }
                } else if bottom {
                    pcb::Sides { top: false, bottom: !p.expansion.tented.bottom }
                } else {
                    Default::default()
                };
                f.add("Solder mask", "Openings", "mask", Ed::Pick(MASK), V::Str(mask_word(open)));
                f.add("Solder mask", "Past pad", "mask_expansion", Ed::Len, p.expansion.mask.map_or(V::Str("rule"), V::Len));
            }
        }
        Kind::Pour(p) => {
            f.add(G, "Net", "net", Ed::Net, V::Net(net));
            f.add(G, "Layer", "layer", Ed::From(Of::Copper), V::Layer(p.layer));
            f.add(G, "Name", "name", Ed::Text, V::Word(p.name.clone()));
            let connect = match p.settings.pads {
                None => 0,
                Some(pcb::PourConnect::Relief { angle, .. }) => 1 + usize::from(angle != 0.0),
                Some(pcb::PourConnect::Direct) => 3,
                Some(pcb::PourConnect::None) => 4,
            };
            f.add("Shape", "Connect Style", "connect", Ed::Pick(CONNECT), V::Str(CONNECT[connect].1));
            f.add("Shape", "Remove dead copper", "remove_islands", Ed::Check, V::On(p.remove_islands));
            f.add("Shape", "Remove necks", "min_width", Ed::Len, p.settings.min_width.map_or(V::Str("rule"), V::Len));
            if one {
                f.add("Shape", "Filled", "", Ed::Info, V::Word(plural(p.fill.len(), "piece")));
            }
        }
        Kind::Region { layer, kind, .. } => {
            f.add(G, "Layer", "", Ed::Info, V::Layer(*layer));
            f.add(G, "Kind", "", Ed::Info, V::Str(match kind {
                pcb::RegionKind::Copper => "Copper",
                pcb::RegionKind::Cutout => "Polygon cutout",
                pcb::RegionKind::BoardCutout => "Board cutout",
                pcb::RegionKind::KeepOut => "Keepout",
                pcb::RegionKind::Teardrop => "Teardrop",
            }));
        }
        Kind::Fill { layer, .. } => {
            f.add(G, "Layer", "", Ed::Info, V::Layer(*layer));
            f.add(G, "Kind", "", Ed::Info, V::Str("Fill"));
        }
        Kind::Text(t) => {
            if one {
                f.add(G, "Text", "text", Ed::Text, V::Word(t.text.clone()));
            }
            f.add(G, "Layer", "layer", Ed::From(Of::Print), V::Layer(t.layer));
            f.len("Text Height", "height", t.height);
            f.len("Text Width", "width", t.wide());
            f.len("Stroke Width", "stroke", t.stroke);
            f.add(G, "Font", "font", Ed::Font("Stroke"), V::Word(json!(t.font).to_string()));
            f.at("Location", ["Location X", "Location Y"], ["x", "y"], t.at);
            f.add("Location", "Rotation", "rotation", Ed::Deg, V::Deg(t.angle));
        }
        Kind::Dimension(_) => {}
    }
}

/// The ticks of a keepout for what it keeps out.
fn keepout_rows(kept: Option<&[pcb::KeptOut]>, f: &mut Rows) {
    use pcb::KeptOut as K;
    const ROWS: [(K, &str, &str); 5] = [
        (K::Via, "Vias", "keeps_out.via"), (K::Track, "Tracks", "keeps_out.track"), (K::Copper, "Fills and pours", "keeps_out.copper"),
        (K::SmdPad, "SMD pads", "keeps_out.smd_pad"), (K::ThroughPad, "Through-hole pads", "keeps_out.through_pad"),
    ];
    for (kind, label, prop) in ROWS {
        f.add("Keeps out", label, prop, Ed::Check, V::On(pcb::keeps_out(kept, kind)));
    }
}

fn component_rows(c: &pcb::Component, one: bool, f: &mut Rows) {
    const G: &str = "General";
    if one {
        f.add(G, "Designator", "new_designator", Ed::Text, V::Word(c.designator.clone()));
    }
    let param = |n| coppercraft_model::param(&c.params, n);
    f.add(G, "Comment", "comment", Ed::Text, V::Word(param("Comment").or(param("Value")).unwrap_or_default().into()));
    f.add(G, "Footprint", "footprint", if one { Ed::Opener } else { Ed::Info }, V::Word(c.footprint.name.clone()));
    f.add("Location", "Layer", "layer", Ed::Seg(SIDES), V::Str(SIDES[usize::from(c.placement.mirror)].0));
    if one {
        f.at("Location", ["X", "Y"], ["x", "y"], c.placement.at);
    }
    f.add("Location", "Rotation", "rotation", Ed::Deg, V::Deg(c.placement.rotation));
    f.add("Location", "Locked", "locked", Ed::Check, V::On(c.locked));
    if one {
        f.add("Library", "Part", "verified", Ed::Trust, V::Word(param("Verified").unwrap_or_default().into()));
    }
}

pub fn deg(a: f64) -> String {
    format!("{}", (a * 1000.0).round() / 1000.0)
}

/// Where the primitives, parts and arrays of a board are, for a selection of many.
struct Places<'a> {
    b: &'a pcb::Board,
    items: HashMap<Id, usize>,
    parts: HashMap<Id, usize>,
}

impl<'a> Places<'a> {
    /// Only the ids asked for go in the map.
    fn new(b: &'a pcb::Board, sel: &[Sel]) -> Places<'a> {
        let mut wanted: Vec<u64> = sel.iter().map(|s| match *s {
            Sel::Board { id, .. } | Sel::Part { id, .. } | Sel::Sheet { id, .. } => id,
        }).collect();
        wanted.sort_unstable();
        let has = |id: &Id| wanted.binary_search(&id.0).is_ok();
        Places {
            b,
            items: b.items.iter().enumerate().filter(|(_, i)| has(&i.id)).map(|(n, i)| (i.id, n)).collect(),
            parts: b.components.iter().enumerate().filter(|(_, c)| has(&c.id)).map(|(n, c)| (c.id, n)).collect(),
        }
    }

    fn item(&self, id: u64) -> Option<&'a pcb::Item> {
        self.items.get(&Id(id)).map(|n| &*self.b.items[*n])
    }

    fn part(&self, id: u64) -> Option<&'a pcb::Component> {
        self.parts.get(&Id(id)).map(|n| &*self.b.components[*n])
    }
}

/// The net a primitive is on.
fn net_of(i: &pcb::Item) -> Option<NetId> {
    if let Kind::Pad(p) = &i.kind { p.net.or(i.net) } else { i.net }
}

#[derive(Default)]
struct Bucket {
    items: Vec<Sel>,
    rows: Rows,
    parts: Vec<String>,
    /// Whether Tidy Designators may move every text of it. None when it has one that is no part's.
    auto: Option<bool>,
}

impl Shell {
    fn layer_name(&self, l: Layer) -> String {
        self.layers.iter().find(|x| x.id == l).map_or_else(|| l.word(), |x| x.name.to_string())
    }

    /// The layers and nets the lists of the panel offer for `board`.
    fn board_lists(&self, board: usize) -> Lists {
        let Some(b) = self.session.project.boards.get(board) else { return Lists::default() };
        let copper = coppercraft_model::copper::layers(b);
        let of = |keep: &dyn Fn(Layer) -> bool| self.layers.iter().filter(|l| keep(l.id)).map(|l| (l.name.to_string(), areas::layer_arg(l.id, &copper))).collect();
        Lists {
            nets: b.nets.iter().map(|n| n.name.clone()).collect(),
            copper: of(&|l| matches!(l, Layer::Copper(_))),
            print: of(&|l| matches!(l, Layer::Copper(_) | Layer::TopOverlay | Layer::BottomOverlay)),
            drawing: of(&|l| !matches!(l, Layer::Copper(_) | Layer::Plane(_) | Layer::MultiLayer)),
            boards: self.session.project.boards.iter().enumerate().filter(|(n, b)| *n != board && b.arrays.is_empty()).map(|(_, b)| (b.name.clone(), json!(b.file))).collect(),
            ..Default::default()
        }
    }

    fn write(&self, b: &pcb::Board, r: &Row, read_only: bool) -> Field {
        let now = match &r.now {
            None => MIXED.into(),
            Some(V::Len(v)) => len_text(*v, self.units_mm),
            Some(V::Deg(v)) => deg(*v),
            Some(V::On(v)) if read_only => if *v { "Yes" } else { "No" }.into(),
            Some(V::On(v)) => v.to_string(),
            Some(V::Layer(l)) => self.layer_name(*l),
            Some(V::Net(n)) => n.and_then(|n| b.net_name(n)).unwrap_or(NO_NET).into(),
            Some(V::Str(v)) => match r.ed {
                Ed::Pick(choices) if read_only => choices.iter().find(|c| c.1 == *v).map_or("", |c| c.0).into(),
                _ => (*v).into(),
            },
            Some(V::Word(v)) => v.clone(),
        };
        // What a footprint draws is not the text's own to change either.
        let now = if now == MIXED && (read_only || r.ed == Ed::Info) { "Mixed".into() } else { now };
        Field { section: r.section, label: r.label.into(), prop: r.prop.into(), ed: if read_only { Ed::Info } else { r.ed }, now }
    }

    /// The view of a selection on a board.
    pub(super) fn board_view(&mut self, board: usize, sel: &[Sel]) -> Option<View> {
        let board_ref = self.session.project.boards.get(board)?.clone();
        let b = &*board_ref;
        let last = b.stack.copper_count().max(2) as u8 - 1;
        let places = Places::new(b, sel);
        let one = sel.len() == 1;
        let mut buckets: Vec<Bucket> = ALL.iter().map(|_| Bucket { auto: Some(true), ..Default::default() }).collect();
        let mut buf = Rows::default();
        for &s in sel.iter().filter(|s| s.board() == Some(board)) {
            buf.0.clear();
            let mut auto = None;
            let mut name = None;
            let kind = match s {
                Sel::Part { id, item, .. } => {
                    let Some((c, k)) = places.part(id).and_then(|c| Some((c, view::part_item_of(b, c, item)?))) else { continue };
                    let net = if let Kind::Pad(p) = &k { p.net } else { None };
                    kind_rows(&k, net, one, false, last, &mut buf);
                    if c.footprint.items.iter().any(|i| i.id.0 == item && i.is_keepout()) {
                        keepout_rows(b.kept_out(Some(c.id), Id(item)), &mut buf);
                    }
                    if matches!(k, Kind::Text(_)) {
                        // Its words are the part's own.
                        if let Some(r) = buf.0.iter_mut().find(|r| r.prop == "text") {
                            r.ed = Ed::Info;
                        }
                        auto = c.footprint.items.iter().find(|i| i.id.0 == item).and_then(|i| if let Kind::Text(t) = &i.kind { part_text::silk_text(c, t) } else { None }).map(|t| !part_text::by_hand(c, t));
                        What::Text
                    } else {
                        if !matches!(k, Kind::Pad(_)) {
                            buf.0.retain(|r| r.prop != "net");
                        }
                        What::Primitive
                    }
                }
                Sel::Board { id, .. } => {
                    if let Some(i) = places.item(id) {
                        kind_rows(&i.kind, net_of(i), one, true, last, &mut buf);
                        if i.is_keepout() && !matches!(i.kind, Kind::Pour(_)) {
                            keepout_rows(b.kept_out(None, i.id), &mut buf);
                        }
                        what(&i.kind)
                    } else if let Some(c) = places.part(id) {
                        component_rows(c, one, &mut buf);
                        name = Some(c.designator.clone());
                        What::Component
                    } else if b.arrays.iter().any(|a| a.id.0 == id) {
                        What::Array
                    } else {
                        continue;
                    }
                }
                Sel::Sheet { .. } => continue,
            };
            let to = &mut buckets[ALL.iter().position(|a| a.0 == kind).unwrap_or(0)];
            to.auto = to.auto.zip(auto).map(|(a, b)| a && b);
            to.parts.extend(name);
            if to.items.is_empty() {
                std::mem::swap(&mut to.rows, &mut buf);
            } else {
                to.rows.meet(&buf);
            }
            to.items.push(s);
        }
        let groups = buckets.into_iter().zip(ALL).filter(|(k, _)| !k.items.is_empty()).map(|(mut k, (kind, one))| {
            if kind == What::Text && let Some(on) = k.auto {
                k.rows.add("Location", "Autoposition", "autoposition", Ed::Check, V::On(on));
            }
            let run = match kind {
                What::Component => Run::Parts(board, k.parts),
                What::Polygon => Run::Pours(board),
                What::Text => Run::Texts,
                What::Dimension => Run::Dimension,
                What::Array => Run::Array,
                What::Primitive => Run::Nothing,
                _ => Run::Items,
            };
            Group { one, rows: k.rows.0.into_iter().map(|r| self.write(b, &r, kind == What::Primitive)).collect(), items: k.items, run }
        }).collect();
        let mut v = View { groups, lists: self.board_lists(board), ..Default::default() };
        if let [s] = *sel {
            self.one_on_board(&mut v, b, s, &places);
        }
        Some(v)
    }

    /// The title, notes and folds of one object on a board.
    fn one_on_board(&mut self, v: &mut View, b: &pcb::Board, s: Sel, places: &Places) {
        let len = |c: Coord| len_text(c, self.units_mm);
        let spaced = |c: Coord| super::spaced(c, self.units_mm);
        v.under = format!("On {}", b.name);
        match s {
            Sel::Part { board, id, item } => {
                let Some(c) = places.part(id) else { return };
                let Some(k) = view::part_item_of(b, c, item) else { return };
                (v.title, v.under) = (title(&k).into(), format!("Of {}, {}", c.designator, c.footprint.name));
                v.extra = Extra::Owner { designator: c.designator.clone(), part: Sel::Board { board, id }, text: matches!(k, Kind::Text(_)) };
                v.fixed = !matches!(k, Kind::Text(_));
            }
            Sel::Board { board, id } if let Some(i) = places.item(id) => {
                v.title = title(&i.kind).into();
                let net = net_of(i).and_then(|n| Some((n, b.net_name(n)?)));
                let mut under = vec![net.map_or(NO_NET.to_string(), |n| n.1.to_string())];
                match &i.kind {
                    Kind::Track { layer, a, b: e, .. } => {
                        v.points = vec![("start", *a), ("end", *e)];
                        under.push(format!("{} long", spaced(a.distance(*e) as Coord)));
                        v.note = width_note(b, net.map(|n| n.0), *layer, self.units_mm);
                    }
                    Kind::Arc { layer, arc, .. } => {
                        v.points = vec![("centre", arc.centre)];
                        under.push(format!("{} long", spaced((arc.radius as f64 * arc.sweep.abs().to_radians()) as Coord)));
                        v.note = width_note(b, net.map(|n| n.0), *layer, self.units_mm);
                    }
                    Kind::Via(p) => {
                        v.points = vec![("at", p.at)];
                        under.push(format!("{} to {}", self.layer_name(p.from), self.layer_name(p.to)));
                    }
                    Kind::Pad(p) => {
                        v.points = vec![("at", p.at), ("size", p.size)];
                        if !p.name.is_empty() {
                            v.title = format!("Pad {}", p.name);
                        }
                    }
                    Kind::Pour(p) => {
                        under.push(format!("{} Layer", self.layer_name(p.layer).trim_end_matches(" Layer")));
                        let ids = self.pour_order(board);
                        order_row(v, ids.as_slice(), i.id);
                    }
                    Kind::Text(_) => under = vec![format!("On {}", b.name)],
                    Kind::Dimension(d) => {
                        under = vec![format!("On {}", b.name)];
                        v.points = d.points.iter().map(|p| ("point", *p)).collect();
                        v.groups[0].rows = dimprops::fields(d, &|l| self.layer_name(l), self.units_mm);
                        v.foot = "Move a point and the value measures again; leave Override Text empty to show the measurement.".into();
                    }
                    _ => {}
                }
                corners_row(v, &i.kind);
                v.under = under.join(", ");
                if let (Some((n, name)), Kind::Track { .. } | Kind::Arc { .. } | Kind::Via(_)) = (net, &i.kind) {
                    let on = |i: &&pcb::Item| matches!(i.kind, Kind::Pad(_)) && net_of(i) == Some(n);
                    let pads = b.items.iter().map(|i| &**i).chain(b.components.iter().flat_map(|c| &c.footprint.items)).filter(on).count();
                    let key = super::net_len::Key { board, net: n, edits: self.session.edits, project: self.session.project_replacement() };
                    v.extra = Extra::Net { key, name: name.into(), pads, length: None };
                }
            }
            Sel::Board { id, .. } if let Some(c) = places.part(id) => {
                v.title = c.designator.clone();
                let comment = coppercraft_model::param(&c.params, "Comment").or_else(|| coppercraft_model::param(&c.params, "Value")).unwrap_or_default();
                v.under = if comment.is_empty() { format!("On {}", b.name) } else { format!("{comment}, on {}", b.name) };
                let pads = c.footprint.items.iter().filter_map(|i| match &i.kind {
                    Kind::Pad(p) => Some([p.name.clone(), p.net.or(i.net).and_then(|n| b.net_name(n)).unwrap_or(NO_NET).into()]),
                    _ => None,
                }).collect();
                let params = c.params.iter().filter(|p| !p.name.starts_with('_')).map(|p| [p.name.clone(), p.value.clone()]).collect();
                v.extra = Extra::Placed { pads, params };
                v.trust(coppercraft_model::param(&c.params, "Verified"));
            }
            Sel::Board { board, id } => {
                let Some(a) = arrays::array(&self.session.project, board, id) else { return };
                let child = panel::child(&self.session.project, a).map_or(a.child.clone(), |(_, b)| b.name.clone());
                let r = panel::array_box(&self.session.project, a);
                (v.title, v.under) = (arrays::TITLE.into(), format!("{child}, on {}", b.name));
                v.groups[0].rows = arrays::fields(a, child, format!("{} x {}", len(r.width()), len(r.height())), self.units_mm);
                v.foot = "The panel's rails, slots and tabs stay where they are: use Design > Panelization to lay them out again.".into();
            }
            Sel::Sheet { .. } => {}
        }
    }
}

/// How many corners a polygon has, and what its grips do.
fn corners_row(v: &mut View, k: &Kind) {
    let Some((ring, _)) = corners_of(k) else { return };
    let rows = &mut v.groups[0].rows;
    let at = rows.iter().position(|r| r.label == "Layer").map_or(rows.len(), |n| n + 1);
    rows.insert(at, Field { section: "General", label: "Corners".into(), prop: String::new(), ed: Ed::Info, now: ring.len().to_string() });
    v.corner_help = "Round grip: slide the edge. Its neighbours keep their angle.\nSquare grip: move one corner.\nShift with a round grip, or Ctrl-click an edge: add a corner. Delete while holding a square one: remove it.\nCtrl: off the grid. Esc: put it back.".into();
}

/// The pour's place among all of the board's, as Polygon Pour Manager numbers them.
fn order_row(v: &mut View, ids: &[Id], id: Id) {
    let place = |n: usize| format!("{} of {}", n + 1, ids.len());
    let Some(now) = ids.iter().position(|i| *i == id).map(place) else { return };
    let rows = &mut v.groups[0].rows;
    let at = rows.iter().position(|r| r.prop == "name").map_or(rows.len(), |n| n + 1);
    rows.insert(at, Field { section: "General", label: "Pour order".into(), prop: "order".into(), ed: Ed::From(Of::Order), now });
    v.lists.order = (0..ids.len()).map(|n| (place(n), json!(n))).collect();
}

/// What the Width rule asks of copper on `net`.
fn width_note(b: &pcb::Board, net: Option<NetId>, layer: Layer, mm: bool) -> Option<(&'static str, String)> {
    let len = |c| super::super::panels::len_number(c, mm);
    let unit = if mm { "mm" } else { "mil" };
    let text = match coppercraft_drc::world::track_width_range(b, net, layer) {
        (None, None) => return None,
        (Some(a), Some(b)) => format!("The Width rule allows {} to {} {unit}.", len(a), len(b)),
        (Some(a), None) => format!("The Width rule asks for {} {unit} or more.", len(a)),
        (None, Some(b)) => format!("The Width rule allows up to {} {unit}.", len(b)),
    };
    Some(("width", text))
}

fn title(k: &Kind) -> &'static str {
    match k {
        Kind::Track { .. } => "Track",
        Kind::Arc { .. } => "Arc",
        Kind::Via(_) => "Via",
        Kind::Pad(_) => "Pad",
        Kind::Fill { .. } => "Fill",
        Kind::Region { kind, .. } => match kind {
            pcb::RegionKind::KeepOut => "Keepout",
            pcb::RegionKind::Cutout => "Polygon Pour Cutout",
            pcb::RegionKind::BoardCutout => "Board Cutout",
            pcb::RegionKind::Copper | pcb::RegionKind::Teardrop => "Region",
        },
        Kind::Text(_) => "Text",
        Kind::Pour(_) => "Polygon Pour",
        Kind::Dimension(d) => d.kind.title(),
    }
}

/// `value` for the half `prop` ("start_x") of one of `points`, with the other half as it is.
pub fn half(points: &[(&'static str, Point)], prop: &str, value: &Value) -> Option<(&'static str, Value)> {
    let (name, axis) = prop.rsplit_once('_')?;
    let (key, was) = *points.iter().find(|p| p.0 == name)?;
    Some((key, if axis == "x" { json!([value, was.y]) } else { json!([was.x, value]) }))
}
