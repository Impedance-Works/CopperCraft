//! Placement rules on parts: RoomDefinition (parts matched by the rule stay inside, or outside,
//! its room) and PermittedLayers (parts may sit only on the sides the rule allows).

use super::*;
use coppercraft_model::rules::{Expr, Func, query::Literal};

impl Ctx<'_> {
    pub(crate) fn placement(&mut self, board: &Board) {
        self.unchecked_scopes();
        let rooms = of_kind(self.rules, &RuleKind::RoomDefinition);
        let sides = of_kind(self.rules, &RuleKind::PermittedLayers);
        if rooms.is_empty() && sides.is_empty() {
            return;
        }
        // Each part's pads, in the world, as its extent.
        let mut extent: HashMap<&str, Rect> = HashMap::new();
        for o in &self.objs {
            if let ItemRef::Pad { designator, .. } = &o.key {
                let e = extent.entry(designator.as_str()).or_insert(Rect::EMPTY);
                *e = e.union(o.geo.bbox);
            }
        }
        let mut found = vec![];
        for c in &board.components {
            let bottom = c.placement.mirror;
            let info = Info::part(board, c);
            let at = c.placement.at;
            if let Some(rule) = applicable(self.rules, &RuleKind::PermittedLayers, &info, None) {
                let (side, keys) = if bottom {
                    ("bottom", ["BOTTOMLAYERPERMITTED", "BOTTOMLAYER", "BOTTOM"])
                } else {
                    ("top", ["TOPLAYERPERMITTED", "TOPLAYER", "TOP"])
                };
                let banned = keys.into_iter().find_map(|key| rule.get(key).and_then(coppercraft_rules::rule::parse_bool)) == Some(false);
                if banned {
                    let message = format!("{}: {} is on the {side} side, which the rule does not permit; move it to the other side (pcb.component.place with \"bottom\": {})", label(rule, ""), c.designator, !bottom);
                    found.push(Violation { kind: Kind::PermittedLayer, message, at, items: vec![ItemRef::Part { designator: c.designator.clone(), id: Id(0) }] });
                }
            }
            let Some(&ext) = extent.get(c.designator.as_str()) else { continue };
            for rule in &rooms {
                if !rule.enabled() || rule.get("DRCCHECK") == Some("FALSE") || !rule.applies(&info, None) {
                    continue;
                }
                let ring = coppercraft_model::rooms::ring(rule);
                if ring.len() < 3 {
                    continue;
                }
                let confine_out = rule.get("CONFINEMENTSTYLE").is_some_and(|s| s.to_ascii_lowercase().contains("out"));
                // A room is on one side of the board: a part on the other side is not in it.
                let layer = rule.get("LAYER").unwrap_or("").to_ascii_uppercase();
                let same = rule.get("LAYERKIND").is_none_or(|k| k.eq_ignore_ascii_case("SameLayer"));
                let other_side = same && ((layer == "TOP" && bottom) || (layer == "BOTTOM" && !bottom));
                let room = rule.name();
                let corners = [ext.min, pt(ext.max.x, ext.min.y), ext.max, pt(ext.min.x, ext.max.y)];
                let why = if other_side {
                    let (part_side, room_side) = if bottom { ("bottom", "top") } else { ("top", "bottom") };
                    (!confine_out).then(|| format!("is on the {part_side} side but room {room} is on the {room_side}; move it to that side (pcb.component.place with \"bottom\": {}) or take it out of the rule's scope (rules.set)", !bottom))
                } else if confine_out {
                    let room_geo = Geo::polygon(vec![ring]);
                    let extent_geo = Geo::polygon(vec![corners.to_vec()]);
                    (geom::distance(&room_geo, &extent_geo).0 <= 0.0).then(|| format!("overlaps room {room}, which keeps its parts outside; move it clear (pcb.component.place) or change the room"))
                } else {
                    let inside = corners.iter().all(|p| coppercraft_geom::ring_contains(&ring, *p));
                    (!inside).then(|| format!("is not inside room {room}; move it in (pcb.component.place), or make the room bigger or take the part out of the rule's scope (rules.set)"))
                };
                if let Some(why) = why {
                    let message = format!("{}: {} {why}", label(rule, ""), c.designator);
                    found.push(Violation { kind: Kind::Room, message, at, items: vec![ItemRef::Part { designator: c.designator.clone(), id: Id(0) }] });
                }
            }
        }
        self.out.extend(found);
    }

    /// One warning for each checked or applied rule whose scope names a component class the board does not
    /// have: that part of the scope matches no part, so the rule checks less than it says (a
    /// room made by pcb.place.room without `parts` checks nothing until its class exists).
    fn unchecked_scopes(&mut self) {
        let has = |class: &String| self.board.component_classes.iter().any(|c| c.name.eq_ignore_ascii_case(class));
        for rule in self.rules.iter().filter(|r| scopes::used(r)) {
            let (a, b) = rule.queries();
            let mut classes = vec![];
            component_classes(&a.expr, &mut classes);
            component_classes(&b.expr, &mut classes);
            classes.retain(|c| !has(c));
            classes.dedup();
            let Some(first) = classes.first() else { continue };
            let at = coppercraft_model::rooms::ring(rule).first().copied().unwrap_or(pt(0, 0));
            let message = format!(
                "{}: the scope names component class {}, which the board does not have, so it matches no part and this rule does not check those parts; make the class (pcb.component_class.set {{\"name\": \"{first}\", \"components\": [\"U1\", \"C1\"]}}) or change the scope (rules.set)",
                label(rule, ""), classes.join(", ")
            );
            self.out.push(Violation { kind: Kind::UncheckedScope, message, at, items: vec![] });
        }
    }
}

/// The component classes a scope names, other than Altium's own `All Components`.
fn component_classes(e: &Expr, out: &mut Vec<String>) {
    match e {
        Expr::Call(Func::InComponentClass, args) => out.extend(args.first().filter(|a| !a.eq_ignore_ascii_case("All Components")).cloned()),
        Expr::Cmp(property, _, Literal::Str(class)) if property.eq_ignore_ascii_case("ComponentClass") && !class.eq_ignore_ascii_case("All Components") => out.push(class.clone()),
        Expr::Not(a) => component_classes(a, out),
        Expr::And(a, b) | Expr::Or(a, b) | Expr::Xor(a, b) => {
            component_classes(a, out);
            component_classes(b, out);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(rules: Vec<Rule>) -> Board {
        let c = [pt(0, 0), pt(mm(40.0), 0), pt(mm(40.0), mm(20.0)), pt(0, mm(20.0))];
        let outline = (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
        let pad = Pad { name: "1".into(), at: pt(0, 0), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: None };
        let items = vec![Item { id: Id(1), origin: None, net: None, kind: pcb::Kind::Pad(pad) }];
        let footprint = Footprint { name: "X".into(), description: String::new(), items, bodies: vec![] };
        let comp = Component { part: Default::default(), id: Id(2), origin: None, designator: "R1".into(), placement: coppercraft_model::geom::BoardPlacement { at: pt(mm(5.0), mm(5.0)), rotation: 0.0, mirror: false }, footprint, params: vec![], unique_id: String::new(), locked: false };
        Board { outline, rules, components: vec![comp.into()], ..Default::default() }
    }

    fn room(style: &str) -> Rule {
        let mut r = Rule::new(RuleKind::RoomDefinition, "Room", 1);
        r.set_scope1("InComponent('R1')");
        r.set("CONFINEMENTSTYLE", style);
        r.set("LAYER", "TOP");
        r.set("LAYERKIND", "SameLayer");
        for (i, (x, y)) in [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)].iter().enumerate() {
            r.set(&format!("VX{i}"), coppercraft_rules::format_length(mm(*x)));
            r.set(&format!("VY{i}"), coppercraft_rules::format_length(mm(*y)));
        }
        r
    }

    fn found(b: &Board, kind: Kind) -> Vec<String> {
        check(b).into_iter().filter(|v| v.kind == kind).map(|v| v.message).collect()
    }

    #[test]
    fn a_part_must_stay_in_or_out_of_its_room() {
        let mut b = board(vec![room("ConfineIn")]);
        assert!(found(&b, Kind::Room).is_empty());
        b.components[0].placement.at = pt(mm(20.0), mm(5.0));
        let v = found(&b, Kind::Room);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].starts_with("RoomDefinition (Room): R1 is not inside room Room; move it in (pcb.component.place)"), "{}", v[0]);
        b.rules = vec![room("ConfineOut")];
        assert!(found(&b, Kind::Room).is_empty());
        b.components[0].placement.at = pt(mm(5.0), mm(5.0));
        assert!(found(&b, Kind::Room)[0].contains("R1 overlaps room Room, which keeps its parts outside"));
    }

    #[test]
    fn a_room_is_on_one_side_and_holds_only_the_parts_in_its_scope() {
        // Inside the outline but on the bottom: not in a top room, and no trouble for a keep-out.
        let mut b = board(vec![room("ConfineIn")]);
        b.components[0].placement.mirror = true;
        let v = found(&b, Kind::Room);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].contains("R1 is on the bottom side but room Room is on the top; move it to that side (pcb.component.place with \"bottom\": false)"), "{}", v[0]);
        b.rules = vec![room("ConfineOut")];
        assert!(found(&b, Kind::Room).is_empty());
        // A part the scope does not name is not the room's, wherever it is.
        let mut other = room("ConfineIn");
        other.set_scope1("InComponent('U9')");
        let mut b = board(vec![other]);
        b.components[0].placement.at = pt(mm(20.0), mm(5.0));
        assert!(found(&b, Kind::Room).is_empty());
        assert!(found(&b, Kind::UncheckedScope).is_empty());
    }

    #[test]
    fn a_scope_on_a_component_class_checks_its_parts_and_a_missing_class_is_reported() {
        // The room pcb.place.room makes without parts: its class does not exist yet.
        let mut class_room = room("ConfineIn");
        class_room.set_scope1("InComponentClass('Room')");
        let mut gap = Rule::new(RuleKind::Clearance, "Tight", 1);
        gap.set_scope1("IsPad and not ComponentClass = 'Analog'");
        gap.set("GAP", "0.3mm");
        let mut everything = Rule::new(RuleKind::Height, "Tall", 1);
        everything.set_scope1("InComponentClass('All Components')");
        let mut off = room("ConfineIn");
        off.set("NAME", "Off");
        off.set_scope1("InComponentClass('Off')");
        off.set_enabled(false);
        let mut b = board(vec![class_room, gap, everything, off]);
        b.components[0].placement.at = pt(mm(20.0), mm(5.0));
        assert!(found(&b, Kind::Room).is_empty());
        let v = found(&b, Kind::UncheckedScope);
        assert_eq!(v.len(), 2, "{v:?}");
        assert!(v.iter().any(|m| m.starts_with("Clearance (Tight): the scope names component class Analog, which the board does not have")), "{v:?}");
        let room = v.iter().find(|m| m.starts_with("RoomDefinition (Room)")).expect("the room's warning");
        assert!(room.contains("pcb.component_class.set {\"name\": \"Room\", \"components\": [\"U1\", \"C1\"]}"), "{room}");
        assert_eq!(Kind::UncheckedScope.severity(), "warning");
        // An empty class is a class: nothing to warn about, and nothing in the room yet.
        b.component_classes = vec![ComponentClass { name: "room".into(), components: vec![] }, ComponentClass { name: "Analog".into(), components: vec![] }];
        assert!(found(&b, Kind::UncheckedScope).is_empty() && found(&b, Kind::Room).is_empty());
        // With R1 in the class the room holds it: outside is reported, back inside passes.
        b.component_classes[0].components = vec!["r1".into()];
        let v = found(&b, Kind::Room);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].starts_with("RoomDefinition (Room): R1 is not inside room Room"), "{}", v[0]);
        b.components[0].placement.at = pt(mm(5.0), mm(5.0));
        assert!(found(&b, Kind::Room).is_empty());
    }

    /// `All Components` is built in by either spelling, so it is never a missing class.
    #[test]
    fn all_components_by_property_is_a_built_in_class() {
        for scope in ["ComponentClass = 'All Components'", "ComponentClass <> 'all components'"] {
            let mut tall = Rule::new(RuleKind::Height, "Tall", 1);
            tall.set_scope1(scope);
            let v = found(&board(vec![tall]), Kind::UncheckedScope);
            assert!(v.is_empty(), "{scope}: {v:?}");
        }
    }

    /// InComponentClass scopes any rule kind, and reaches the pads of the class's parts.
    #[test]
    fn a_component_class_scopes_a_clearance_rule() {
        let mut b = board(vec![]);
        let mut r2 = (*b.components[0]).clone();
        (r2.id, r2.designator, r2.placement.at) = (Id(3), "R2".into(), pt(mm(6.3), mm(5.0)));
        r2.footprint.items[0].id = Id(4);
        b.components.push(r2.into());
        b.nets = vec![Net { name: "A".into() }, Net { name: "B".into() }];
        for (i, c) in b.components.iter_mut().enumerate() {
            c.footprint.items[0].net = Some(NetId(i as u32));
        }
        // The pads are 0.3 mm apart: fine by default, too close for a 0.5 mm rule on class Close.
        let mut rule = Rule::new(RuleKind::Clearance, "Close", 1);
        rule.set_scope1("InComponentClass('Close')");
        rule.set("GAP", "0.5mm");
        b.rules = vec![rule];
        assert!(found(&b, Kind::Clearance).is_empty());
        b.component_classes = vec![ComponentClass { name: "Close".into(), components: vec!["R2".into()] }];
        let v = found(&b, Kind::Clearance);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].starts_with("Clearance (Close) 0.5mm"), "{}", v[0]);
        b.component_classes[0].components.clear();
        assert!(found(&b, Kind::Clearance).is_empty());
    }

    /// Altium's advanced clearances, its pad to pad exemption and its differential pair scopes.
    #[test]
    fn clearance_rules_read_the_table_the_footprint_exemption_and_the_pair() {
        // One part with two surface pads 0.3 mm apart on different nets.
        let mut b = board(vec![]);
        let mut second = b.components[0].footprint.items[0].clone();
        second.id = Id(9);
        if let pcb::Kind::Pad(p) = &mut second.kind {
            p.name = "2".into();
            p.at = p.at + pt(mm(1.3), 0);
        }
        b.components[0].footprint.items.push(second);
        b.nets = vec![Net { name: "A".into() }, Net { name: "B".into() }];
        for (k, i) in b.components[0].footprint.items.iter_mut().enumerate() {
            i.net = Some(NetId(k as u32));
        }
        let with = |scope: &str, more: &[(&str, &str)]| {
            let mut rule = Rule::new(RuleKind::Clearance, "Close", 1);
            rule.set_scope1(scope);
            rule.set_scope2(scope);
            rule.set("GAP", "0.5mm");
            more.iter().for_each(|(k, v)| rule.set(k, *v));
            Board { rules: vec![rule], ..b.clone() }
        };
        assert_eq!(found(&with("All", &[]), Kind::Clearance).len(), 1);
        // Ten thousandths of a mil: 72835 is 0.185 mm, 200000 is 0.508 mm.
        assert!(found(&with("All", &[("OBJECTCLEARANCES", "ClearanceObj_SMDPad-ClearanceObj_SMDPad:72835")]), Kind::Clearance).is_empty());
        assert_eq!(found(&with("All", &[("OBJECTCLEARANCES", "ClearanceObj_SMDPad-ClearanceObj_THPad:72835;ClearanceObj_Via-ClearanceObj_Hole:0")]), Kind::Clearance).len(), 1);
        let v = found(&with("All", &[("GAP", "0.1mm"), ("OBJECTCLEARANCES", "ClearanceObj_SMDPad-ClearanceObj_SMDPad:200000")]), Kind::Clearance);
        assert!(v.len() == 1 && v[0].starts_with("Clearance (Close) 0.508mm"), "a wider pair counts too: {v:?}");
        assert!(found(&with("All", &[("IGNOREPADTOPADCLEARANCEINFOOTPRINT", "TRUE")]), Kind::Clearance).is_empty());
        // The pads of a pair know it, and the scope is not reported as one DRC cannot read.
        let mut pair = with("InAnyDifferentialPair", &[]);
        assert!(found(&pair, Kind::Clearance).is_empty());
        pair.pairs = vec![DiffPair { name: "USB".into(), positive: "A".into(), negative: "B".into() }];
        assert_eq!(found(&pair, Kind::Clearance).len(), 1);
        assert!(found(&pair, Kind::UncheckedScope).is_empty());
        assert_eq!(found(&with("InPadClass('All Pads')", &[]), Kind::Clearance).len(), 1);
    }

    /// What a message says of a bottom part's item is where it is on the board.
    #[test]
    fn a_bottom_parts_items_are_named_by_the_board_layer() {
        let mut b = board(vec![]);
        b.components[0].placement.mirror = true;
        b.components[0].footprint.items = vec![Item { id: Id(7), origin: None, net: None, kind: pcb::Kind::Track { layer: Layer::TopOverlay, a: pt(0, 0), b: pt(mm(1.0), 0), width: 100_000 } }];
        let name = crate::names::describe(&b, &ItemRef::Part { designator: b.components[0].designator.clone(), id: Id(7) });
        assert!(name.ends_with("Track on Bottom Silkscreen"), "{name}");
    }

    #[test]
    fn legacy_room_fully_inside_a_pad_still_flags_keep_out() {
        let mut rule = Rule::new(RuleKind::RoomDefinition, "Legacy", 1);
        rule.set("CONFINEMENTSTYLE", "ConfineOut");
        rule.set("REGION_X1", "4.9mm");
        rule.set("REGION_Y1", "4.9mm");
        rule.set("REGION_X2", "5.1mm");
        rule.set("REGION_Y2", "5.1mm");
        let b = board(vec![rule]);
        assert_eq!(found(&b, Kind::Room).len(), 1);
    }

    #[test]
    fn a_part_on_a_side_the_rule_bans_is_flagged() {
        let mut r = Rule::new(RuleKind::PermittedLayers, "Layers", 1);
        r.set("BOTTOMLAYERPERMITTED", "FALSE");
        let mut b = board(vec![r]);
        assert!(found(&b, Kind::PermittedLayer).is_empty());
        b.components[0].placement.mirror = true;
        let v = found(&b, Kind::PermittedLayer);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].contains("R1 is on the bottom side"), "{}", v[0]);
    }
}
