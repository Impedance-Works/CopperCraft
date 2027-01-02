//! Parallel Segment checks the cumulative close run length between different nets.

use super::*;
use coppercraft_model::pairs::scoped_pairs;
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
struct Constraint {
    gap: Coord,
    limit: Coord,
    adjacent: bool,
}

impl Constraint {
    fn read(rule: &Rule) -> Option<Self> {
        // Protel ASCII documents GAP, LIMIT and LAYERKIND. Retain the CopperCraft aliases.
        let gap = rule.length("GAP").or_else(|| rule.length("PARALLELGAP"))?.0;
        let limit = rule.length("LIMIT").or_else(|| rule.length("PARALLELLIMIT"))?.0;
        let layers = rule.get("LAYERCHECKING").filter(|v| !v.trim().is_empty()).or_else(|| rule.get("LAYERKIND"))
            .unwrap_or("SameLayer").to_ascii_lowercase().replace(' ', "");
        let adjacent = match layers.as_str() {
            "samelayer" => false,
            "adjacentlayers" => true,
            _ => return None,
        };
        Some(Self { gap, limit, adjacent })
    }
}

/// Integer direction and line offset are shared by every collinear segment on a copper layer.
type TrackLine = (usize, i128, i128, i128);

fn track_line(layer: usize, a: Point, b: Point) -> (TrackLine, bool) {
    let (mut x, mut y) = (i128::from(b.x) - i128::from(a.x), i128::from(b.y) - i128::from(a.y));
    let (mut divisor, mut remainder) = (x.abs(), y.abs());
    while remainder != 0 {
        (divisor, remainder) = (remainder, divisor % remainder);
    }
    x /= divisor;
    y /= divisor;
    let forward = (x, y) > (0, 0);
    if !forward {
        (x, y) = (-x, -y);
    }
    let offset = x * i128::from(a.y) - y * i128::from(a.x);
    ((layer, x, y, offset), forward)
}

fn projected_interval((_, x, y, _): TrackLine, a: Point, forward: bool, start: f64, end: f64) -> (f64, f64) {
    let unit = (x as f64, y as f64);
    let origin = (unit.0 * a.x as f64 + unit.1 * a.y as f64) / unit.0.hypot(unit.1);
    if forward { (origin + start, origin + end) } else { (origin - end, origin - start) }
}

struct Finding {
    intervals: BTreeMap<(TrackLine, TrackLine), Vec<(f64, f64)>>,
    min_space: f64,
    at: Point,
    items: Vec<ItemRef>,
}

impl Finding {
    fn length(&mut self) -> f64 {
        self.intervals.values_mut().map(|intervals| {
            intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
            let (mut total, mut end) = (0.0, f64::NEG_INFINITY);
            for &(start, next) in intervals.iter() {
                total += (next - end.max(start)).max(0.0);
                end = end.max(next);
            }
            total
        }).sum()
    }
}

impl Ctx<'_> {
    pub(crate) fn parallel(&mut self) {
        let rules = of_kind(self.rules, &RuleKind::ParallelSegment);
        if rules.is_empty() {
            return;
        }
        let constraints: Vec<_> = rules.iter().map(|rule| Constraint::read(rule)).collect();
        let pairs: HashSet<_> = scoped_pairs(self.board).into_iter().map(|pair| {
            let (a, b) = (pair.pos.0, pair.neg.0);
            (a.min(b), a.max(b))
        }).collect();
        let tracks: Vec<_> = self.objs.iter()
            .filter(|obj| self.infos[obj.info].kind == ObjectKind::Track).collect();
        let mut findings = BTreeMap::new();

        for (index, &first) in tracks.iter().enumerate() {
            for &second in &tracks[index + 1..] {
                let (Some(first_net), Some(second_net)) = (first.net, second.net) else { continue };
                if first_net == second_net || first.layer.abs_diff(second.layer) > 1 || first.owner == second.owner {
                    continue;
                }
                let (a, b, net_a, net_b) = if first_net.0 < second_net.0 {
                    (first, second, first_net.0, second_net.0)
                } else {
                    (second, first, second_net.0, first_net.0)
                };
                if pairs.contains(&(net_a, net_b)) {
                    continue;
                }
                let layer_distance = a.layer.abs_diff(b.layer);
                let Some((rule_index, constraint)) = rules.iter().zip(&constraints).enumerate().find_map(|(index, (rule, constraint))| {
                    let constraint = (*constraint)?;
                    (layer_distance == usize::from(constraint.adjacent)
                        && rule.applies(&self.infos[a.info], Some(&self.infos[b.info])))
                        .then_some((index, constraint))
                }) else { continue };

                let ((a0, a1), (b0, b1)) = (a.geo.segs[0], b.geo.segs[0]);
                if a0 == a1 || b0 == b1 {
                    continue;
                }
                let (a_line, a_forward) = track_line(a.layer, a0, a1);
                let (b_line, b_forward) = track_line(b.layer, b0, b1);
                let (lines, forward, p, q, r, s) = if a_line <= b_line {
                    ((a_line, b_line), a_forward, a0, a1, b0, b1)
                } else {
                    ((b_line, a_line), b_forward, b0, b1, a0, a1)
                };
                let (dx, dy) = (q.x as f64 - p.x as f64, q.y as f64 - p.y as f64);
                let len = dx.hypot(dy);
                let other_len = r.distance(s);
                let (ux, uy) = (dx / len, dy / len);
                let along = |t: Point| (t.x as f64 - p.x as f64) * ux + (t.y as f64 - p.y as f64) * uy;
                let across = |t: Point| -(t.x as f64 - p.x as f64) * uy + (t.y as f64 - p.y as f64) * ux;
                let (o1, o2) = (across(r), across(s));
                // Apply the angular error over the longer segment, regardless of projection axis.
                if (o1 - o2).abs() * (len / other_len).max(1.0) > 2000.0 {
                    continue;
                }
                let start = along(r).min(along(s)).max(0.0);
                let end = along(r).max(along(s)).min(len);
                let space = ((o1 + o2) / 2.0).abs() - a.geo.r - b.geo.r;
                if end <= start || space > constraint.gap as f64 {
                    continue;
                }

                let finding = findings.entry((rule_index, net_a, net_b)).or_insert_with(|| Finding {
                    intervals: BTreeMap::new(),
                    min_space: space,
                    at: pt((p.x + q.x) / 2, (p.y + q.y) / 2),
                    items: vec![],
                });
                finding.min_space = finding.min_space.min(space);
                let overlap = projected_interval(lines.0, p, forward, start, end);
                finding.intervals.entry(lines).or_default().push(overlap);
                for item in [&a.key, &b.key] {
                    if !finding.items.contains(item) {
                        finding.items.push(item.clone());
                    }
                }
            }
        }

        for ((rule_index, _, _), mut finding) in findings {
            let Some(constraint) = constraints[rule_index] else { continue };
            let length = finding.length();
            if length > constraint.limit as f64 {
                let message = format!(
                    "{}: tracks run parallel for {} with as little as {} between them, the rule allows {} over {}; space them out or shorten the run",
                    label(rules[rule_index], ""),
                    mm_str(length.round() as Coord),
                    mm_str(finding.min_space.max(0.0).round() as Coord),
                    mm_str(constraint.limit),
                    mm_str(constraint.gap)
                );
                self.out.push(Violation { kind: Kind::ParallelSegment, message, at: finding.at, items: finding.items });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn track(id: u64, net: u32, a: (f64, f64), b: (f64, f64)) -> Item {
        Item { id: Id(id), origin: None, net: Some(NetId(net)), kind: pcb::Kind::Track { layer: Layer::Copper(0), a: pt(mm(a.0), mm(a.1)), b: pt(mm(b.0), mm(b.1)), width: mm(0.2) } }
    }

    pub(super) fn board(second: Item) -> Board {
        let c = [pt(0, 0), pt(mm(40.0), 0), pt(mm(40.0), mm(20.0)), pt(0, mm(20.0))];
        let outline = (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
        let mut rule = Rule::new(RuleKind::ParallelSegment, "Parallel", 1);
        rule.set("PARALLELGAP", coppercraft_rules::format_length(mm(1.0)));
        rule.set("PARALLELLIMIT", coppercraft_rules::format_length(mm(10.0)));
        Board { outline, nets: vec![Net { name: "A".into() }, Net { name: "B".into() }], rules: vec![rule], items: vec![track(1, 0, (5.0, 10.0), (30.0, 10.0)).into(), second.into()], ..Default::default() }
    }

    pub(super) fn found(b: &Board) -> Vec<String> {
        check(b).into_iter().filter(|v| v.kind == Kind::ParallelSegment).map(|v| v.message).collect()
    }

    #[test]
    fn named_differential_pairs_are_not_flagged_as_parallel() {
        let mut b = board(track(2, 1, (5.0, 10.5), (30.0, 10.5)));
        b.nets = vec![Net { name: "USB_P".into() }, Net { name: "USB_N".into() }];
        assert!(found(&b).is_empty());
        // A defined pair takes over: nets only named like one are ordinary tracks again.
        b.pairs.push(pcb::DiffPair { name: "Other".into(), positive: "CLK".into(), negative: "RESET".into() });
        assert_eq!(found(&b).len(), 1);
    }

    #[test]
    fn long_close_parallel_runs_are_flagged_and_short_or_wide_ones_are_not() {
        let v = found(&board(track(2, 1, (5.0, 10.5), (30.0, 10.5))));
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].contains("run parallel for 25mm"), "{}", v[0]);
        // Wide apart.
        assert!(found(&board(track(2, 1, (5.0, 13.0), (30.0, 13.0)))).is_empty());
        // Close, but only 5 mm alongside.
        assert!(found(&board(track(2, 1, (25.0, 10.5), (40.0, 10.5)))).is_empty());
        // Same net is not crosstalk.
        assert!(found(&board(track(2, 0, (5.0, 10.5), (30.0, 10.5)))).is_empty());
    }
}

#[cfg(test)]
mod compatibility_tests {
    use super::tests::{board, found, track};
    use super::*;

    #[test]
    fn recorded_parallel_limits_sum_split_segments_without_counting_overlap_twice() {
        let mut b = board(track(2, 1, (5.0, 10.5), (13.0, 10.5)));
        b.rules[0] = Rule::from_props(&[
            ("RULEKIND".into(), "ParallelSegment".into()),
            ("NAME".into(), "Close parallel".into()),
            ("ENABLED".into(), "TRUE".into()),
            ("LAYERKIND".into(), "SameLayer".into()),
            ("GAP".into(), "40mil".into()),
            ("LIMIT".into(), "400mil".into()),
        ]);
        assert!(found(&b).is_empty());
        b.items.push(track(3, 1, (12.0, 10.5), (21.0, 10.5)).into());
        let results = found(&b);
        assert_eq!(results.len(), 1);
        assert!(results[0].contains("run parallel for 16mm"), "{results:?}");

        // Swapping the IDs puts the overlapping pieces on the other side of the comparison.
        for item in &mut b.items {
            item.net = item.net.map(|net| NetId(1 - net.0));
        }
        let results = found(&b);
        assert_eq!(results.len(), 1);
        assert!(results[0].contains("run parallel for 16mm"), "{results:?}");
        b.rules[0].set("LIMIT", "16.5mm");
        assert!(found(&b).is_empty());
    }

    #[test]
    fn distinct_parallel_runs_count_on_both_sides_regardless_of_net_order() {
        let mut b = board(track(2, 1, (5.0, 10.5), (21.0, 10.5)));
        b.items.push(track(3, 1, (5.0, 9.5), (21.0, 9.5)).into());
        b.rules[0].set("LIMIT", "20mm");
        for _ in 0..2 {
            let results = found(&b);
            assert_eq!(results.len(), 1);
            assert!(results[0].contains("run parallel for 32mm"), "{results:?}");
            for item in &mut b.items {
                item.net = item.net.map(|net| NetId(1 - net.0));
            }
        }
    }

    #[test]
    fn near_parallel_tolerance_is_symmetric_for_unequal_track_lengths() {
        let mut b = board(track(2, 1, (5.0, 10.5), (6.0, 10.501)));
        b.rules[0].set("LIMIT", "0.5mm");
        assert!(found(&b).is_empty());
        for item in &mut b.items {
            item.net = item.net.map(|net| NetId(1 - net.0));
        }
        assert!(found(&b).is_empty());
    }

    #[test]
    fn adjacent_layer_setting_and_diff_pair_exclusion_are_applied() {
        let mut other = track(2, 1, (5.0, 10.5), (30.0, 10.5));
        let pcb::Kind::Track { layer, .. } = &mut other.kind else { unreachable!() };
        *layer = Layer::Copper(1);
        let mut b = board(other);
        assert!(found(&b).is_empty());
        let mut adjacent = Rule::new(RuleKind::ParallelSegment, "Adjacent", 2);
        adjacent.set("LAYERKIND", "AdjacentLayers");
        adjacent.set("GAP", "1mm");
        adjacent.set("LIMIT", "10mm");
        b.rules.push(adjacent);
        let violations = found(&b);
        assert_eq!(violations.len(), 1);
        assert!(violations[0].contains("Adjacent"));
        b.pairs.push(pcb::DiffPair { name: "Pair".into(), positive: "A".into(), negative: "B".into() });
        assert!(found(&b).is_empty());
    }

    #[test]
    fn layer_checking_setting_overrides_the_default_layer_kind() {
        let mut other = track(2, 1, (5.0, 10.5), (30.0, 10.5));
        let pcb::Kind::Track { layer, .. } = &mut other.kind else { unreachable!() };
        *layer = Layer::Copper(1);
        let mut b = board(other);
        b.rules[0].set("LAYERCHECKING", "AdjacentLayers");
        let violations = found(&b);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert!(violations[0].contains("run parallel"), "{}", violations[0]);
    }
}
