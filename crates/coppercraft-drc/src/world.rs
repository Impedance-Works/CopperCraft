//! The board's copper as the checker sees it, with the rule lookups, for tools that must agree
//! with DRC exactly (the interactive router).

use super::*;
use crate::keepout::{Kept, keeps_out, kept_out, net_of};
pub use crate::drills::Drill;
pub use crate::SLACK;
pub use crate::geom::{Geo as Shape, distance, distance_within, nearer};
use coppercraft_model::copper::rule_layers;
use coppercraft_rules::values::{DiffPairsRouting, LayerWidths};
pub use shapes::Info;

/// One copper primitive on one copper layer.
#[derive(Debug, Clone)]
pub struct Copper {
    /// Copper layer position, top first (index into [`World::layers`]).
    pub layer: usize,
    pub net: Option<NetId>,
    pub key: ItemRef,
    pub is_pad: bool,
    /// Index into [`World::infos`]; shared by the copies of one primitive on several layers.
    pub info: usize,
    pub shape: Shape,
}

/// [`World::layers`] of a board alone, for what asks nothing else of it.
pub fn copper_layers(board: &Board) -> Vec<Layer> {
    shapes::Copper::of(board).0
}

/// Every copper primitive of a board, flattened to world coordinates.
#[derive(Debug, Clone)]
pub struct World {
    pub layers: Vec<Layer>,
    pub objs: Vec<Copper>,
    pub infos: Vec<Info>,
    /// Every drilled hole and slot, plated or not.
    pub holes: Vec<Drill>,
    nets: Nets,
    /// The pads, by [`Copper::info`], whose hole is not plated: their sides are not joined.
    unplated: HashSet<usize>,
    /// The rules DRC uses ([`effective_rules`]).
    pub rules: Vec<Rule>,
    /// Board outline and cutouts as segments.
    pub edges: Vec<(Point, Point)>,
    /// Keepouts and board cutout regions: no copper inside.
    pub keepouts: Vec<KeepOut>,
    /// What the rules' per-layer values call each of `layers`.
    rule_layers: Vec<Option<String>>,
    /// The layer stack and impedance profiles, for rules that name a profile.
    pub stack: coppercraft_model::pcb::LayerStack,
    pub impedance: Vec<coppercraft_model::impedance::ImpedanceProfile>,
}

/// A hole a new one would come too close to (HoleToHoleClearance).
#[derive(Debug, Clone, PartialEq)]
pub struct HoleClash {
    pub key: ItemRef,
    pub net: Option<NetId>,
    /// Edge to edge; not positive when they overlap.
    pub distance: f64,
    /// What the rule asks for.
    pub gap: Coord,
}

/// An area copper must stay out of.
#[derive(Debug, Clone)]
pub struct KeepOut {
    /// Copper layer positions it applies to.
    pub layers: Vec<usize>,
    pub shape: Shape,
    pub key: ItemRef,
    /// The net of a keepout, whose own copper it lets in.
    pub net: Option<NetId>,
    pub keep: Keep,
    /// The kinds of object it keeps out; none for all of them.
    pub only: Option<Vec<pcb::KeptOut>>,
}

impl KeepOut {
    /// Whether this keepout takes the kind of object `info` is for.
    pub fn keeps_out(&self, info: &Info) -> bool {
        pcb::keeps_out(self.only.as_deref(), kept_out(info))
    }
}

/// How far copper keeps from a [`KeepOut`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    /// Just out of it: a keepout region.
    Out,
    /// The board edge clearance: a board cutout region.
    Cutout,
    /// The Clearance rule's gap, and none lets copper cross it: anything else on the KeepOut layer.
    /// The index is into [`World::infos`].
    Line(usize),
}

/// The keepouts and board cutouts of `cx`'s board. What the Clearance rules see of a line is added to
/// `cx.infos`.
fn keepouts(cx: &mut Ctx) -> Vec<KeepOut> {
    let board = cx.board;
    let all: Vec<usize> = (0..cx.copper.count()).collect();
    let mut out = vec![];
    let mut add = |item: &Item, comp: Option<&Component>| {
        let place = comp.map_or(Place::FREE, Place::of);
        let key = || comp.map_or(ItemRef::Item(item.id), |c| ItemRef::Part { designator: c.designator.clone(), id: item.id });
        let only = board.kept_out(comp.map(|c| c.id), item.id).map(|kinds| kinds.to_vec());
        let (layers, rings, keep, net) = match keeps_out(item, place, &cx.copper) {
            Some((on, Kept::Area(area))) => {
                let rings = std::iter::once(area.outline).chain(area.holes).collect::<Vec<_>>();
                (on, rings, Keep::Out, net_of(item))
            }
            Some((on, Kept::Line(geos))) => {
                cx.infos.push(cx.info(item, comp));
                let keep = Keep::Line(cx.infos.len() - 1);
                out.extend(geos.into_iter().map(|shape| KeepOut { layers: on.clone(), shape, key: key(), net: net_of(item), keep, only: only.clone() }));
                return;
            }
            None => {
                let pcb::Kind::Region { polygon, kind: RegionKind::BoardCutout, .. } = &item.kind else { return };
                (all.clone(), vec![polygon.outline.iter().map(|p| place.p(*p)).collect()], Keep::Cutout, None)
            }
        };
        if !layers.is_empty() && rings.first().is_some_and(|r| r.len() >= 3) {
            out.push(KeepOut { layers, shape: Shape::polygon(rings), key: key(), net, keep, only });
        }
    };
    for item in &board.items {
        add(item, None);
    }
    for c in &board.components {
        for item in &c.footprint.items {
            add(item, Some(c));
        }
    }
    out
}

/// Whether `o` is of one of the free items `ids`.
fn of(o: &Copper, ids: &HashSet<Id>) -> bool {
    matches!(&o.key, ItemRef::Item(id) if ids.contains(id))
}

impl World {
    pub fn new(board: &Board) -> World {
        let mut cx = Ctx::flatten(board, &[]);
        let keepouts = keepouts(&mut cx);
        let holes = cx.drills();
        let objs = cx.objs.into_iter().map(|o| Copper { layer: o.layer, net: o.net, key: o.key, is_pad: o.is_pad, info: o.info, shape: o.geo }).collect();
        World { objs, holes, infos: cx.infos, unplated: cx.unplated, edges: crate::material::Material::of(board).edges(), keepouts, ..World::rules_only(board) }
    }

    /// The board's layers, nets and rules with none of its copper, keepouts or edges: all it takes
    /// to ask what the rules say of a net, and quick enough for each move of a drag.
    pub fn rules_only(board: &Board) -> World {
        World { layers: shapes::Copper::of(board).0, objs: vec![], infos: vec![], holes: vec![], nets: Nets::of(board), unplated: HashSet::new(), rules: effective_rules(board), edges: Default::default(), keepouts: vec![], rule_layers: rule_layers(board), stack: board.stack.clone(), impedance: board.impedance.clone() }
    }

    /// How many separate pieces of copper the pads of `net` are on once the free items `without` are
    /// gone. DRC reports one unrouted connection less than that.
    pub fn pad_pieces(&self, net: NetId, without: &HashSet<Id>) -> usize {
        self.pieces(net, &|o| !of(&self.objs[o], without)).1
    }

    /// Whether copper of `net` that stays (pads, vias, tracks, areas) and is joined would no longer be
    /// once the free items `without` are gone. DRC tells only of pads.
    pub fn cuts_off(&self, net: NetId, without: &HashSet<Id>) -> bool {
        self.parts(net, &|_| true, &|o| !of(&self.objs[o], without))
    }

    /// [`cuts_off`](World::cuts_off), but the pours `old` are out of date, so what their fills join
    /// may not be joined. Those that touch what goes may have joined it to all they touch, and join
    /// nothing afterwards. The pours `lost` join what they touch, and may not once `without` is gone.
    pub fn may_cut_off(&self, net: NetId, without: &HashSet<Id>, old: &HashSet<Id>, lost: &HashSet<Id>) -> bool {
        let (piece, _) = self.pieces(net, &|o| of(&self.objs[o], without) || of(&self.objs[o], old));
        let met: HashSet<usize> = piece.iter().filter(|(o, _)| of(&self.objs[**o], without)).map(|(_, p)| *p).collect();
        let known = |o: usize| !of(&self.objs[o], old);
        self.parts(net, &|o| known(o) || piece.get(&o).is_some_and(|p| met.contains(p)), &|o| known(o) && !of(&self.objs[o], lost) && !of(&self.objs[o], without))
    }

    /// Whether copper of `net` that is joined with the objects `before` is not with those `after`.
    fn parts(&self, net: NetId, before: &dyn Fn(usize) -> bool, after: &dyn Fn(usize) -> bool) -> bool {
        let ((was, pads), (now, left)) = (self.pieces(net, before), self.pieces(net, after));
        let mut part = HashMap::new();
        left > pads || now.iter().any(|(i, piece)| part.insert(was[i], piece).is_some_and(|p| p != piece))
    }

    /// The piece of copper each object of `net` is on, by its place in `objs`, with only the objects
    /// `there`, and how many of the pieces have pads.
    fn pieces(&self, net: NetId, there: &dyn Fn(usize) -> bool) -> (HashMap<usize, usize>, usize) {
        let (at, objs): (Vec<usize>, Vec<&Copper>) = self.objs.iter().enumerate().filter(|(i, o)| o.net == Some(net) && there(*i)).unzip();
        let mut uf = Uf::new(objs.len());
        let pads: Vec<_> = objs.iter().enumerate().filter(|(_, o)| o.is_pad).map(|(i, o)| (o.info, i)).collect();
        // The copies of one via or plated pad on several layers are one.
        let whole = |o: &Copper| connected::whole(self.infos[o.info].kind) && !self.unplated.contains(&o.info);
        connected::join_copies(&mut uf, objs.iter().enumerate().filter(|(_, o)| whole(o)).map(|(i, o)| (o.info, i)));
        connected::join_touching(&mut uf, objs.iter().enumerate().map(|(at, o)| connected::Piece { at, layer: o.layer, group: net, geo: &o.shape }).collect());
        let roots: HashSet<usize> = pad_islands(&pads, &self.unplated, &mut uf).into_iter().map(|p| p.0).collect();
        ((0..objs.len()).map(|i| (at[i], uf.find(i))).collect(), roots.len())
    }

    /// Position of a copper layer in the stack (top is 0).
    pub fn layer_pos(&self, l: Layer) -> Option<usize> {
        shapes::layer_pos(&self.layers, l)
    }

    /// What the rules see of a new free track (`layer` is a position) or, with `layer` None, a
    /// through via, on `net`.
    pub fn info(&self, board: &Board, kind: ObjectKind, net: Option<NetId>, layer: Option<usize>, hole: Option<Coord>) -> Info {
        Info { layer: Some(layer.map_or("MultiLayer".into(), |p| layer_name(p, self.layers.len()))), hole, through: kind == ObjectKind::Via, ..Info::new(kind).on(board, &self.nets, net) }
    }

    /// The clearance DRC asks between two objects on different nets.
    pub fn clearance(&self, a: &Info, b: &Info) -> Coord {
        copper_clearance(&self.rules, a, b)
    }

    /// The hole of a new through via of `net` at `at`; `info` is the via's.
    pub fn via_hole(&self, at: Point, hole: Coord, info: &Info, net: Option<NetId>) -> Drill {
        Drill { geo: Shape::capsule(at, at, hole), net, key: ItemRef::Item(Id::default()), info: info.clone(), span: (0, self.layers.len().saturating_sub(1)), plated: true }
    }

    /// The first of `others` that DRC would call too close to the hole `new`, on any net.
    pub fn hole_clash<'a>(&self, new: &Drill, others: impl IntoIterator<Item = &'a Drill>) -> Option<HoleClash> {
        let near = new.geo.bbox.inflate(mfg::widest(&self.rules, &RuleKind::HoleToHoleClearance, "GAP"));
        others.into_iter().filter(|o| near.intersects(&o.geo.bbox)).find_map(|o| {
            let c = crate::drills::too_close(&self.rules, new, o)?;
            Some(HoleClash { key: o.key.clone(), net: o.net, distance: c.distance, gap: c.gap })
        })
    }

    /// The clearance DRC asks between an object and the board edge.
    pub fn edge_clearance(&self, a: &Info) -> Coord {
        applicable(&self.rules, &RuleKind::BoardOutlineClearance, a, None).and_then(|r| r.length("GAP")).map_or(0, |l| l.0)
    }

    /// The preferred track width for an object, from its Width rule: the width its impedance
    /// profile solves to, else the rule's preferred or smallest width.
    pub fn preferred_width(&self, a: &Info) -> Option<Coord> {
        let (w, solved) = width_of(&self.rules, &self.rule_layers, &self.stack, &self.impedance, &self.layers, a)?;
        solved.or_else(|| w.preferred.or(w.min).map(|l| round10(l.0)))
    }

    /// The width for new track on copper layer position `l`: the width the Width rule's impedance
    /// profile solves to there (Altium's impedance-driven width), else its preferred width.
    pub fn width_on(&self, a: &Info, l: usize) -> Option<Coord> {
        let r = applicable(&self.rules, &RuleKind::Width, a, None)?;
        self.layers.get(l).and_then(|&layer| profile_width(r, &self.stack, &self.impedance, layer)).or_else(|| self.preferred_width(a))
    }

    /// The smallest and largest track width the Width rule allows an object: the width its
    /// impedance profile solves to, else the rule's own limits.
    pub fn width_range(&self, a: &Info) -> (Option<Coord>, Option<Coord>) {
        width_range_of(&self.rules, &self.rule_layers, &self.stack, &self.impedance, &self.layers, a)
    }

    /// The widths a DiffPairsRouting rule gives copper layer position `l`, as DRC looks them up.
    pub fn pair_widths<'d>(&self, d: &'d DiffPairsRouting, l: usize) -> Option<&'d LayerWidths> {
        routing::on_layer(&d.layers, self.rule_layers.get(l)?.as_ref())
    }

    /// The smallest and largest via (diameter, hole) the RoutingVias rule allows an object.
    pub fn via_range(&self, a: &Info) -> [(Option<Coord>, Option<Coord>); 2] {
        let Some(RuleValues::RoutingVias(v)) = applicable(&self.rules, &RuleKind::RoutingVias, a, None).map(|r| r.values()) else { return [(None, None); 2] };
        let nm = |l: Option<coppercraft_rules::Length>| l.map(|l| round10(l.0));
        [(nm(v.min_width), nm(v.min_hole)), (nm(v.max_width), nm(v.max_hole))]
    }

    /// The preferred via (diameter, hole) for an object, from its RoutingVias rule.
    pub fn preferred_via(&self, a: &Info) -> Option<(Coord, Coord)> {
        let RuleValues::RoutingVias(v) = applicable(&self.rules, &RuleKind::RoutingVias, a, None)?.values() else { return None };
        Some((round10(v.width.or(v.min_width)?.0), round10(v.hole.or(v.min_hole)?.0)))
    }
}

/// What the rules call copper layer position `p` of `n`.
fn layer_name(p: usize, n: usize) -> String {
    match p {
        0 => "Top Layer".into(),
        p if p + 1 == n => "Bottom Layer".into(),
        p => format!("Mid-Layer {p}"),
    }
}

/// The Width rule's limits on `a`'s layer, which `rule_layers` names as the rules do, and the
/// width its impedance profile solves to there.
fn width_of(rules: &[Rule], rule_layers: &[Option<String>], stack: &LayerStack, profiles: &[coppercraft_model::impedance::ImpedanceProfile], copper: &[Layer], a: &Info) -> Option<(LayerWidths, Option<Coord>)> {
    let r = applicable(rules, &RuleKind::Width, a, None)?;
    let RuleValues::Width(w) = r.values() else { return None };
    let on = (0..rule_layers.len()).find(|&p| a.layer() == Some(&layer_name(p, rule_layers.len())));
    let solved = on.and_then(|p| copper.get(p).and_then(|&layer| profile_width(r, stack, profiles, layer)));
    Some((routing::width_there(&w, on.and_then(|p| rule_layers[p].as_ref())), solved))
}

fn width_range_of(rules: &[Rule], rule_layers: &[Option<String>], stack: &LayerStack, profiles: &[coppercraft_model::impedance::ImpedanceProfile], copper: &[Layer], a: &Info) -> (Option<Coord>, Option<Coord>) {
    match width_of(rules, rule_layers, stack, profiles, copper, a) {
        Some((_, Some(w))) => (Some(w), Some(w)),
        Some((w, None)) => (w.min.map(|l| round10(l.0)), w.max.map(|l| round10(l.0))),
        None => (None, None),
    }
}

/// The smallest and largest width the Width rule allows a track of `net` on `layer`, without
/// building a [`World`].
pub fn track_width_range(board: &Board, net: Option<NetId>, layer: Layer) -> (Option<Coord>, Option<Coord>) {
    let layers = shapes::Copper::of(board).0;
    let on = shapes::layer_pos(&layers, layer).map(|p| layer_name(p, layers.len()));
    let rules = effective_rules(board);
    let names = rule_layers(board);
    let info = Info { layer: on, ..Info::new(ObjectKind::Track).on(board, &Nets::of(board), net) };
    width_range_of(&rules, &names, &board.stack, &board.impedance, &layers, &info)
}

pub(crate) fn copper_clearance(rules: &[Rule], a: &Info, b: &Info) -> Coord {
    Clearances::of(rules).between(a, b).map_or(0, |(_, gap)| gap)
}

/// The impedance-driven width used for new tracks and by the Width rule checker.
pub(crate) fn profile_width(rule: &Rule, stack: &LayerStack, profiles: &[coppercraft_model::impedance::ImpedanceProfile], layer: Layer) -> Option<Coord> {
    coppercraft_model::impedance::asked(rule, stack, profiles).iter().find(|s| s.layer == layer).map(|s| round10(s.width))
}

/// Sizes written in mil come back a nanometre off; new copper gets the round number.
fn round10(c: Coord) -> Coord {
    (c + 5).div_euclid(10) * 10
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_short_way_to_a_width_range_agrees_with_the_world() {
        let mut b = Board { nets: vec![pcb::Net { name: "VIN".into() }], ..Default::default() };
        let mut r = Rule::new(RuleKind::Width, "Power", 1);
        r.set("SCOPE1EXPRESSION", "InNet('VIN')");
        r.set("MINLIMIT", coppercraft_rules::format_length(500_000));
        r.set("MAXLIMIT", coppercraft_rules::format_length(2_000_000));
        b.rules.push(r);
        let w = World::new(&b);
        for net in [None, Some(NetId(0))] {
            for (p, l) in w.layers.iter().enumerate() {
                assert_eq!(track_width_range(&b, net, *l), w.width_range(&w.info(&b, ObjectKind::Track, net, Some(p), None)));
            }
        }
        assert_eq!(track_width_range(&b, Some(NetId(0)), w.layers[0]), (Some(500_000), Some(2_000_000)));
    }

    /// The layers the router keeps off must be the ones the rule check does.
    #[test]
    fn keepouts_are_on_the_layers_the_board_has() {
        let mut b = Board::default();
        let row = |layer| pcb::StackLayer { layer: Some(layer), name: format!("{layer:?}"), kind: if matches!(layer, Layer::Plane(_)) { pcb::StackKind::Plane } else { pcb::StackKind::Signal }, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
        b.stack.layers = [Layer::Copper(0), Layer::Plane(0), Layer::Plane(1), Layer::Copper(1)].map(row).into();
        assert_eq!(shapes::Copper::of(&b).0.len(), 4);
        let square = coppercraft_geom::Polygon::new(vec![Point { x: 0, y: 0 }, Point { x: 1_000_000, y: 0 }, Point { x: 1_000_000, y: 1_000_000 }]);
        let on = |b: &Board| World::new(b).keepouts.into_iter().map(|k| k.layers).collect::<Vec<_>>();
        for (layer, top, bottom) in [(Layer::Copper(0), vec![vec![0]], vec![vec![3]]), (Layer::Plane(0), vec![vec![1]], vec![vec![2]]), (Layer::Copper(9), vec![], vec![]), (Layer::KeepOut, vec![vec![0, 1, 2, 3]], vec![vec![0, 1, 2, 3]])] {
            let zone = Item { id: Id(1), origin: None, net: None, kind: pcb::Kind::Region { layer, polygon: square.clone(), kind: RegionKind::KeepOut } };
            let mut free = b.clone();
            free.items.push(zone.clone().into());
            assert_eq!(on(&free), top, "{layer:?}");
            for (mirror, want) in [(false, &top), (true, &bottom)] {
                let mut b = b.clone();
                let footprint = pcb::Footprint { name: "X".into(), description: String::new(), items: vec![zone.clone()], bodies: vec![] };
                b.components.push(Component { part: Default::default(), id: Id(0), origin: None, designator: "J1".into(), placement: coppercraft_model::geom::BoardPlacement { at: Point { x: 0, y: 0 }, rotation: 0.0, mirror }, footprint, params: vec![], unique_id: String::new(), locked: false }.into());
                assert_eq!(on(&b), *want, "{layer:?} mirror {mirror}");
            }
        }
    }
}
