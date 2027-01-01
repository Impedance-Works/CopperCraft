//! The solder mask and paste expansion each pad and via gets: its own, else the one its rule gives
//! it, and the sides the mask covers.

use crate::copper;
use crate::pcb::{Board, Component, Expansion, Item, Kind, Layer, Rule, RuleKind, Sides};
use crate::geom::Coord;
use crate::rules::{ObjectInfo, ObjectKind, of_kind};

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
}

impl<'a> Expansions<'a> {
    pub fn of(board: &'a Board) -> Expansions<'a> {
        Expansions { board, layers: copper::layers(board), mask: of_kind(&board.rules, &RuleKind::SolderMaskExpansion), paste: of_kind(&board.rules, &RuleKind::PasteMaskExpansion) }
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
        let (kind, name, hole, own, on) = match &item.kind {
            Kind::Pad(p) => (ObjectKind::Pad, Some(p.name.as_str()), p.hole.as_ref().map(|h| h.diameter), p.net, p.layer),
            Kind::Via(v) => (ObjectKind::Via, None, Some(v.hole), None, Layer::MultiLayer),
            Kind::Region { layer, .. } => (ObjectKind::Region, None, None, None, *layer),
            Kind::Fill { layer, .. } => (ObjectKind::Fill, None, None, None, *layer),
            _ => (ObjectKind::Other, None, None, None, Layer::MultiLayer),
        };
        let net = own.or(item.net).and_then(|n| self.board.net_name(n));
        let classes = net.map_or_else(Vec::new, |n| self.board.classes.iter().filter(|c| c.nets.iter().any(|x| x.eq_ignore_ascii_case(n))).map(|c| c.name.clone()).collect());
        let layer = copper::name(&self.layers, on, part.is_some_and(|c| c.placement.mirror));
        let part_classes = part.map_or_else(Vec::new, |c| self.board.component_classes_of(&c.designator));
        let own = name.zip(part).map_or_else(Vec::new, |(n, c)| self.board.pad_classes_of(&c.designator, n));
        let pad_classes = name.map(|_| "All Pads".to_string()).into_iter().chain(own).collect();
        let through = matches!(&item.kind, Kind::Via(v) if copper::through(&self.layers, v));
        Scope { kind, name, hole, part, net, copied: &self.board.copied, classes, part_classes, pad_classes, through, layer }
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
    use crate::pcb::{Net, NetClass, NetId, Pad, PadShape};

    #[test]
    fn a_net_class_member_matches_its_net_without_case() {
        let mut rule = Rule::new(RuleKind::SolderMaskExpansion, "Mask", 1);
        rule.set_scope1("InNetClass('Power')");
        rule.set("EXPANSION", "0.2mm");
        let board = Board {
            nets: vec![Net { name: "GND".into() }],
            classes: vec![NetClass { name: "Power".into(), nets: vec!["gnd".into()] }],
            rules: vec![rule],
            ..Default::default()
        };
        let pad = Item {
            id: crate::Id(1),
            origin: None,
            net: Some(NetId(0)),
            kind: Kind::Pad(Pad { name: "1".into(), at: crate::geom::pt(0, 0), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Round, size: crate::geom::pt(1_000_000, 1_000_000), bottom: None, mid: None, expansion: Default::default(), hole: None, net: None }),
        };
        assert_eq!(Expansions::of(&board).of_item(&pad, None).mask, Some(200_000));
    }
}
