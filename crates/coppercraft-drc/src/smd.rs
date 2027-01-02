//! SMD entry rules: SMDToCorner (a track leaving an SMD pad runs straight for at least a
//! distance before its first corner) and SMDNeckDown (a track at an SMD pad is no wider than a
//! percentage of the pad).

use super::*;

/// Endpoints this close meet.
const MEET: i64 = 1000;

fn near(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() <= MEET && (a.y - b.y).abs() <= MEET
}

impl Ctx<'_> {
    pub(crate) fn smd_entry(&mut self) {
        let corner = !of_kind(self.rules, &RuleKind::SmdToCorner).is_empty();
        let neck = !of_kind(self.rules, &RuleKind::SmdNeckDown).is_empty();
        if !corner && !neck {
            return;
        }
        let mut found = vec![];
        let mut seen: HashSet<(usize, usize, bool)> = HashSet::new();
        let tracks = self.near(|t| self.infos[t.info].kind == ObjectKind::Track);
        for p in &self.objs {
            if !p.is_pad || self.infos[p.info].has_hole() || p.net.is_none() {
                continue;
            }
            let pc = p.geo.bbox;
            let pad_min = self.pad_narrow.get(&p.owner).copied().unwrap_or_else(|| pc.width().min(pc.height())) as f64;
            let pi = &self.infos[p.info];
            for t in tracks.at(p.layer, pc.inflate(1)).into_iter().map(|j| &self.objs[j]) {
                if t.net != p.net {
                    continue;
                }
                if distance(&t.geo, &p.geo).0 > 0.0 {
                    continue;
                }
                let (a, b) = t.geo.segs[0];
                if neck && let Some(rule) = applicable(self.rules, &RuleKind::SmdNeckDown, pi, None)
                    // unverified key: no corpus sample
                    && let Some(percent) = rule.get("PERCENT").and_then(|v| v.trim().parse::<f64>().ok())
                    && seen.insert((p.owner, t.owner, true))
                {
                    let width = t.geo.r * 2.0;
                    if percent > 0.0 && width > pad_min * percent / 100.0 + 1.0 {
                        let message = format!(
                            "{}: track of {} at {} is wider than {percent}% of the pad ({}); neck the track down where it meets the pad",
                            label(rule, ""),
                            mm_str(width.round() as Coord),
                            p.key,
                            mm_str((pad_min * percent / 100.0).round() as Coord)
                        );
                        found.push(Violation { kind: Kind::SmdNeckDown, message, at: pt((a.x + b.x) / 2, (a.y + b.y) / 2), items: vec![t.key.clone(), p.key.clone()] });
                    }
                }
                if corner && let Some(rule) = applicable(self.rules, &RuleKind::SmdToCorner, pi, None)
                    // unverified key: no corpus sample
                    && let Some(min) = rule.length("DISTANCE").map(|l| l.0)
                    && seen.insert((p.owner, t.owner, false))
                {
                    // The end of the track away from the pad is where its first corner would be.
                    let da = distance(&Geo::capsule(a, a, 0), &p.geo).0;
                    let db = distance(&Geo::capsule(b, b, 0), &p.geo).0;
                    let far = if da > db { a } else { b };
                    let around = Rect::new(far, far).inflate(MEET);
                    let turns = tracks.at(t.layer, around).into_iter().map(|j| &self.objs[j]).any(|o| {
                        o.owner != t.owner && o.net == t.net && {
                            let (c, d) = o.geo.segs[0];
                            let other = if near(c, far) { d } else if near(d, far) { c } else { return false };
                            (far - if far == a { b } else { a }).cross(other - far) != 0
                        }
                    });
                    let gap = da.max(db);
                    if turns && gap < min as f64 {
                        let message = format!("{}: the first corner of the track leaving {} is {} from the pad, the rule asks for {}; run the track straight for longer before it turns", label(rule, ""), p.key, mm_str(gap.round() as Coord), mm_str(min));
                        found.push(Violation { kind: Kind::SmdToCorner, message, at: far, items: vec![t.key.clone(), p.key.clone()] });
                    }
                }
            }
        }
        self.out.extend(found);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(rules: Vec<Rule>) -> Board {
        let c = [pt(0, 0), pt(mm(20.0), 0), pt(mm(20.0), mm(20.0)), pt(0, mm(20.0))];
        let outline = (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
        let pad = Pad { name: "1".into(), at: pt(mm(5.0), mm(10.0)), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(0)) };
        let items = vec![Item { id: Id(1), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Pad(pad) }];
        Board { outline, nets: vec![Net { name: "A".into() }], rules, items: items.into_iter().map(Into::into).collect::<Vec<_>>(), ..Default::default() }
    }

    fn track(id: u64, a: (f64, f64), b: (f64, f64), w: f64) -> Item {
        Item { id: Id(id), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Track { layer: Layer::Copper(0), a: pt(mm(a.0), mm(a.1)), b: pt(mm(b.0), mm(b.1)), width: mm(w) } }
    }

    fn found(b: &Board, kind: Kind) -> Vec<String> {
        check(b).into_iter().filter(|v| v.kind == kind).map(|v| v.message).collect()
    }

    #[test]
    fn a_track_wider_than_the_neck_down_percent_of_its_pad_is_flagged() {
        let mut rule = Rule::new(RuleKind::SmdNeckDown, "SMDNeckDown", 1);
        rule.set("PERCENT", "50");
        let mut b = board(vec![rule]);
        b.items.push(track(2, (5.0, 10.0), (10.0, 10.0), 0.4).into());
        assert!(found(&b, Kind::SmdNeckDown).is_empty());
        b.items.push(track(3, (5.0, 10.0), (5.0, 15.0), 0.8).into());
        let v = found(&b, Kind::SmdNeckDown);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].contains("wider than 50% of the pad"), "{}", v[0]);
    }

    #[test]
    fn smd_rules_scope_the_pad_in_a_part() {
        let mut neck = Rule::new(RuleKind::SmdNeckDown, "Neck", 1);
        neck.set("PERCENT", "50");
        neck.set_scope1("InComponent('U1')");
        let mut corner = Rule::new(RuleKind::SmdToCorner, "Corner", 1);
        corner.set("DISTANCE", coppercraft_rules::format_length(mm(1.0)));
        corner.set_scope1("InComponent('U1')");
        let pad = Pad { name: "1".into(), at: pt(0, 0), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(0)) };
        let part = Component {
            part: Default::default(),
            id: Id(0),
            origin: None,
            designator: "U1".into(),
            placement: coppercraft_model::geom::BoardPlacement { at: pt(mm(5.0), mm(10.0)), rotation: 0.0, mirror: false },
            footprint: pcb::Footprint { name: "X".into(), description: String::new(), items: vec![Item { id: Id(1), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Pad(pad) }], bodies: vec![] },
            params: vec![],
            unique_id: String::new(),
            locked: false,
        };
        let mut b = board(vec![neck, corner]);
        b.items.clear();
        b.components = vec![part.into()];
        b.items.push(track(2, (5.0, 10.0), (5.9, 10.0), 0.8).into());
        b.items.push(track(3, (5.9, 10.0), (5.9, 14.0), 0.2).into());
        let v = found(&b, Kind::SmdNeckDown);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].contains("SMDNeckDown (Neck)"), "{}", v[0]);
        let v = found(&b, Kind::SmdToCorner);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].contains("SMDToCorner (Corner)"), "{}", v[0]);
    }

    #[test]
    fn neck_down_measures_a_rotated_pad_by_its_own_short_side() {
        let mut rule = Rule::new(RuleKind::SmdNeckDown, "Neck", 1);
        rule.set("PERCENT", "50");
        let mut b = board(vec![rule]);
        let pcb::Kind::Pad(p) = &mut b.items[0].kind else { unreachable!() };
        (p.size, p.angle) = (pt(mm(1.0), mm(0.6)), 45.0);
        b.items.push(track(2, (5.0, 10.0), (8.0, 10.0), 0.5).into());
        let v = found(&b, Kind::SmdNeckDown);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].contains("wider than 50% of the pad"), "{}", v[0]);
    }

    #[test]
    fn a_corner_too_close_to_the_pad_is_flagged() {
        let mut rule = Rule::new(RuleKind::SmdToCorner, "SMDToCorner", 1);
        rule.set("DISTANCE", coppercraft_rules::format_length(mm(1.0)));
        let mut b = board(vec![rule]);
        // The track leaves the pad edge at x = 5.5 and turns 0.4 mm on.
        b.items.push(track(2, (5.0, 10.0), (5.9, 10.0), 0.2).into());
        b.items.push(track(3, (5.9, 10.0), (5.9, 14.0), 0.2).into());
        let v = found(&b, Kind::SmdToCorner);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].contains("the rule asks for 1mm"), "{}", v[0]);
        // Run on to 7 mm before turning and it passes.
        b.items[1] = track(2, (5.0, 10.0), (7.0, 10.0), 0.2).into();
        b.items[2] = track(3, (7.0, 10.0), (7.0, 14.0), 0.2).into();
        assert!(found(&b, Kind::SmdToCorner).is_empty());
    }
}
