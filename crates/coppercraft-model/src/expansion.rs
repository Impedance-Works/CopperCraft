//! The solder mask and paste expansion each pad and via gets: its own, else the one its rule gives
//! it, and the sides the mask covers.

use crate::copper;
use crate::pcb::{Board, Component, Expansion, Item, Kind, Layer, NetId, RegionKind, Rule, RuleKind, Sides};
use crate::geom::Coord;
use crate::rules::{ObjectInfo, ObjectKind, of_kind};
use std::collections::HashMap;

/// How far a solder mask opening grows past its copper where neither the pad or via nor a rule says.
pub const MASK_GROWTH: Coord = 50_000;
/// The same for a paste opening.
pub const PASTE_GROWTH: Coord = 0;

/// A board's enabled SolderMaskExpansion and PasteMaskExpansion rules, best priority first.
pub struct Expansions<'a> {
    board: &'a Board,
    layers: Vec<Layer>,
    mask: Vec<&'a Rule>,
    paste: Vec<&'a Rule>,
    pairs: HashMap<NetId, (String, Vec<String>)>,
}

/// What a rule's scope sees of a pad or via.
struct Scope<'a> {
    kind: ObjectKind,
    /// A pad's name.
    name: Option<&'a str>,
    hole: Option<Coord>,
    part: Option<&'a Component>,
    net: Option<&'a str>,
    copied: &'a crate::panel::Copied,
    classes: Vec<String>,
    part_classes: Vec<String>,
    /// Altium's built-in `All Pads` class holds every pad.
    pad_classes: Vec<String>,
    /// A via that goes right through the board.
    through: bool,
    layer: Option<String>,
    pair: Option<String>,
    pair_classes: Vec<String>,
    polygon: Option<&'a str>,
    polygon_classes: Vec<String>,
    rooms: Vec<String>,
    keepout: bool,
}

impl ObjectInfo for Scope<'_> {
    fn kind(&self) -> ObjectKind {
        self.kind
    }
    fn net(&self) -> Option<&str> {
        self.net
    }
    fn net_classes(&self) -> &[String] {
        &self.classes
    }
    fn net_on_board(&self) -> Option<&str> {
        self.net.and_then(|n| self.copied.nets.get(n)).map(String::as_str)
    }
    fn component_on_board(&self) -> Option<&str> {
        self.part.and_then(|c| self.copied.parts.get(&c.designator)).map(String::as_str)
    }
    fn component_classes(&self) -> &[String] {
        &self.part_classes
    }
    fn pad_classes(&self) -> &[String] {
        &self.pad_classes
    }
    fn component(&self) -> Option<&str> {
        self.part.map(|c| c.designator.as_str())
    }
    fn footprint(&self) -> Option<&str> {
        self.part.map(|c| c.footprint.name.as_str())
    }
    fn layer(&self) -> Option<&str> {
        self.layer.as_deref()
    }
    fn name(&self) -> Option<&str> {
        self.name
    }
    fn has_hole(&self) -> bool {
        self.hole.is_some()
    }
    fn is_through(&self) -> bool {
        self.through
    }
    fn number(&self, property: &str) -> Option<f64> {
        let hole = property.eq_ignore_ascii_case("HoleDiameter") || property.eq_ignore_ascii_case("HoleSize");
        self.hole.filter(|_| hole).map(|h| h as f64)
    }
    fn polygon(&self) -> Option<&str> {
        self.polygon
    }
    fn diff_pair(&self) -> Option<&str> {
        self.pair.as_deref()
    }
    fn diff_pair_classes(&self) -> &[String] {
        &self.pair_classes
    }
    fn polygon_classes(&self) -> &[String] {
        &self.polygon_classes
    }
    fn rooms(&self) -> &[String] {
        &self.rooms
    }
    fn is_keepout(&self) -> bool {
        self.keepout
    }
}

impl<'a> Expansions<'a> {
    pub fn of(board: &'a Board) -> Expansions<'a> {
        let mut pairs: HashMap<NetId, (String, Vec<String>)> = HashMap::new();
        for pair in crate::pairs::scoped_pairs(board) {
            let classes: Vec<String> = std::iter::once("All Differential Pairs".to_string())
                .chain(board.pair_classes.iter().filter(|c| c.pairs.iter().any(|p| p.eq_ignore_ascii_case(&pair.name))).map(|c| c.name.clone()))
                .collect();
            for net in [pair.pos, pair.neg] {
                pairs.entry(net).or_insert_with(|| (pair.name.clone(), classes.clone()));
            }
        }
        Expansions { board, layers: copper::layers(board), mask: of_kind(&board.rules, &RuleKind::SolderMaskExpansion), paste: of_kind(&board.rules, &RuleKind::PasteMaskExpansion), pairs }
    }

    /// The expansions of the pad or via `item` is, in `part` or free on the board: its own, else
    /// that of the best priority rule whose scope matches it (a scoped rule beats a board-wide
    /// one of lower priority). `None` where neither says, and for any other item.
    pub fn of_item(&self, item: &Item, part: Option<&Component>) -> Expansion {
        let mut scope = None;
        let mut rule = |rules: &[&'a Rule]| self.rule(rules, &mut scope, item, part);
        match &item.kind {
            Kind::Pad(p) => Expansion { mask: p.expansion.mask.or_else(|| rule(&self.mask)), paste: p.expansion.paste.or_else(|| rule(&self.paste)), tented: p.expansion.tented },
            // Nearly every via is covered, and then no rule needs asking.
            Kind::Via(v) if !v.mask.open.is_none() => Expansion { mask: v.mask.expansion.or_else(|| rule(&self.mask)), paste: None, tented: Sides { top: !v.mask.open.top, bottom: !v.mask.open.bottom } },
            Kind::Via(_) => Expansion { tented: Sides { top: true, bottom: true }, ..Default::default() },
            _ => Expansion::default(),
        }
    }

    /// What the rules say of any item, such as a region or fill left bare of mask.
    pub fn of_rules(&self, item: &Item, part: Option<&Component>) -> Expansion {
        let mut scope = None;
        Expansion { mask: self.rule(&self.mask, &mut scope, item, part), paste: self.rule(&self.paste, &mut scope, item, part), ..Default::default() }
    }

    /// The solder mask rule `item` comes under.
    pub fn mask_rule(&self, item: &Item, part: Option<&Component>) -> Option<&'a Rule> {
        self.find(&self.mask, &mut None, item, part)
    }

    fn rule<'p>(&'p self, rules: &[&'a Rule], scope: &mut Option<Scope<'p>>, item: &'p Item, part: Option<&'p Component>) -> Option<Coord> {
        self.find(rules, scope, item, part)?.length("EXPANSION").map(|l| l.0)
    }

    fn find<'p>(&'p self, rules: &[&'a Rule], scope: &mut Option<Scope<'p>>, item: &'p Item, part: Option<&'p Component>) -> Option<&'a Rule> {
        // Most boards have one rule for every pad: no need to describe the pad for it. Asked of
        // each kind's rules: the paste rules can name parts where the mask's do not.
        if rules.iter().all(|r| r.queries().0.is_all()) {
            rules.first().copied()
        } else {
            let scope = scope.get_or_insert_with(|| self.scope(item, part));
            rules.iter().copied().find(|r| r.applies(scope, None))
        }
    }

    fn scope<'p>(&'p self, item: &'p Item, part: Option<&'p Component>) -> Scope<'p> {
        let (kind, name, hole, own, on, polygon, polygon_classes, keepout, at) = match &item.kind {
            Kind::Pad(p) => (ObjectKind::Pad, Some(p.name.as_str()), p.hole.as_ref().map(|h| h.diameter), p.net, p.layer, None, Vec::new(), false, Some(part.map_or(p.at, |c| c.placement.apply(p.at)))),
            Kind::Via(v) => (ObjectKind::Via, None, Some(v.hole), None, Layer::MultiLayer, None, Vec::new(), false, Some(part.map_or(v.at, |c| c.placement.apply(v.at)))),
            Kind::Region { layer, kind, .. } => (ObjectKind::Region, None, None, None, *layer, None, Vec::new(), *kind == RegionKind::KeepOut, None),
            Kind::Fill { layer, .. } => (ObjectKind::Fill, None, None, None, *layer, None, Vec::new(), false, None),
            Kind::Pour(p) => (ObjectKind::Polygon, Some(p.name.as_str()), None, p.net, p.layer, Some(p.name.as_str()), self.board.polygon_classes_of(&p.name), false, None),
            _ => (ObjectKind::Other, None, None, None, Layer::MultiLayer, None, Vec::new(), false, None),
        };
        let net_id = own.or(item.net);
        let net = net_id.and_then(|n| self.board.net_name(n));
        let classes = net.map_or_else(Vec::new, |n| self.board.classes.iter().filter(|c| c.nets.iter().any(|x| x == n)).map(|c| c.name.clone()).collect());
        let (pair, pair_classes) = net_id.and_then(|n| self.pairs.get(&n)).map(|(p, c)| (Some(p.clone()), c.clone())).unwrap_or_default();
        let layer = copper::name(&self.layers, on, part.is_some_and(|c| c.placement.mirror));
        let part_classes = part.map_or_else(Vec::new, |c| self.board.component_classes_of(&c.designator));
        let own = name.zip(part).map_or_else(Vec::new, |(n, c)| self.board.pad_classes_of(&c.designator, n));
        let pad_classes = name.map(|_| "All Pads".to_string()).into_iter().chain(own).collect();
        let through = matches!(&item.kind, Kind::Via(v) if copper::through(&self.layers, v));
        let keepout = keepout || on == Layer::KeepOut;
        let rooms = at.map_or_else(Vec::new, |p| {
            self.board.rules.iter().filter(|r| r.kind() == RuleKind::RoomDefinition).filter(|r| {
                if part.is_none() {
                    return true;
                }
                let bottom = part.is_some_and(|c| c.placement.mirror);
                let layer = r.get("LAYER").unwrap_or("").to_ascii_uppercase();
                let same = r.get("LAYERKIND").is_none_or(|k| k.eq_ignore_ascii_case("SameLayer"));
                !(same && ((layer == "TOP" && bottom) || (layer == "BOTTOM" && !bottom)))
            }).filter_map(|r| {
                let ring = crate::rooms::ring(r);
                (ring.len() >= 3 && crate::outline::contains(&ring, p)).then(|| r.name().to_string())
            }).collect()
        });
        Scope { kind, name, hole, part, net, copied: &self.board.copied, classes, part_classes, pad_classes, through, layer, pair, pair_classes, polygon, polygon_classes, rooms, keepout }
    }
}

/// `board` with each pad and open via carrying the expansions its rules give it, for a use that
/// keeps them but not the rules or the parts they name.
pub fn applied(board: &Board) -> Board {
    let expansions = Expansions::of(board);
    let set = |to: &mut Item, from: &Item, part: Option<&Component>| match &mut to.kind {
        Kind::Pad(p) => p.expansion = expansions.of_item(from, part),
        Kind::Via(v) if !v.mask.open.is_none() => v.mask.expansion = expansions.of_item(from, part).mask,
        _ => {}
    };
    let mut out = board.clone();
    for (to, from) in out.items.iter_mut().zip(&board.items).filter(|(_, i)| matches!(&i.kind, Kind::Pad(_)) || matches!(&i.kind, Kind::Via(v) if !v.mask.open.is_none())) {
        set(to, from, None);
    }
    for (to, from) in out.components.iter_mut().zip(&board.components) {
        for (to, item) in to.footprint.items.iter_mut().zip(&from.footprint.items) {
            set(to, item, Some(from));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{mm, pt, Polygon};
    use crate::pcb::{DiffPair, Net, Pad, PadShape, PairClass, PolygonClass, Pour};
    use crate::{Id, Shared};

    fn board() -> Board {
        let mut b = Board::default();
        b.nets = vec![Net { name: "USB_P".into() }, Net { name: "USB_N".into() }];
        b.pairs = vec![DiffPair { name: "USB".into(), positive: "USB_P".into(), negative: "USB_N".into() }];
        b.pair_classes = vec![PairClass { name: "HighSpeed".into(), pairs: vec!["USB".into()] }];
        b
    }

    fn expansion_rule(name: &str, priority: i64, scope: &str, value: &str) -> Rule {
        let mut r = Rule::new(RuleKind::SolderMaskExpansion, name, priority);
        r.set_scope1(scope);
        r.set("EXPANSION", value);
        r
    }

    fn pad(net: Option<NetId>) -> Item {
        Item {
            id: Id(1), origin: None, net: None,
            kind: Kind::Pad(Pad { name: "1".into(), at: pt(0, 0), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net }),
        }
    }

    #[test]
    fn mask_rules_follow_differential_pairs_pair_classes_and_rooms() {
        let mut b = board();
        b.rules = vec![expansion_rule("Pair", 1, "InDifferentialPair('USB') or InDifferentialPairClass('HighSpeed')", "0.1mm"), expansion_rule("All", 2, "All", "0.05mm")];
        let p = pad(Some(NetId(0)));
        assert_eq!(Expansions::of(&b).of_item(&p, None).mask, Some(mm(0.1)));
        assert_eq!(Expansions::of(&b).of_item(&pad(Some(NetId(1))), None).mask, Some(mm(0.1)));
        assert_eq!(Expansions::of(&b).of_item(&pad(None), None).mask, Some(mm(0.05)));

        let corners = [pt(-mm(5.0), -mm(5.0)), pt(mm(5.0), -mm(5.0)), pt(mm(5.0), mm(5.0)), pt(-mm(5.0), mm(5.0))];
        crate::rooms::add(&mut b, "MaskRoom", false, &corners).unwrap();
        b.rules.push(expansion_rule("Room", 0, "InRoom('MaskRoom')", "0.2mm"));
        assert_eq!(Expansions::of(&b).of_item(&pad(None), None).mask, Some(mm(0.2)));
        let mut outside = pad(None);
        if let Kind::Pad(p) = &mut outside.kind {
            p.at = pt(mm(10.0), 0);
        }
        assert_eq!(Expansions::of(&b).of_item(&outside, None).mask, Some(mm(0.05)));
    }

    #[test]
    fn mask_rules_see_polygons_and_keepouts() {
        let mut b = Board::default();
        b.polygon_classes = vec![PolygonClass { name: "PourClass".into(), polygons: vec!["GND".into()] }];
        b.rules = vec![expansion_rule("Scoped", 1, "InPolygon('GND') or InPolygonClass('PourClass') or IsKeepOut", "0.2mm"), expansion_rule("All", 2, "All", "0.05mm")];
        let pour = Item {
            id: Id(1), origin: None, net: None,
            kind: Kind::Pour(Pour { name: "GND".into(), layer: Layer::Copper(0), outline: vec![pt(0, 0), pt(mm(1.0), 0), pt(0, mm(1.0))], net: None, order: 0, remove_islands: false, settings: Default::default(), fill: Shared::default(), poured: 0 }),
        };
        let keepout = Item {
            id: Id(2), origin: None, net: None,
            kind: Kind::Region { layer: Layer::Copper(0), polygon: Polygon::new(vec![pt(0, 0), pt(mm(1.0), 0), pt(0, mm(1.0))]), kind: RegionKind::KeepOut },
        };
        assert_eq!(Expansions::of(&b).of_rules(&pour, None).mask, Some(mm(0.2)));
        assert_eq!(Expansions::of(&b).of_rules(&keepout, None).mask, Some(mm(0.2)));
    }
}
