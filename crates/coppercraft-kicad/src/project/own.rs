//! What pads say for themselves: a clearance, and how zones join them. Each becomes a pad class
//! with a rule for it.

use super::board::Cx;
use super::pad::number;
use crate::import::child_text;
use crate::sexpr::Node;
use coppercraft_model::geom::Point;
use coppercraft_model::pcb::{Layer, NetId, PadClass, Rule, RuleKind};
use std::collections::BTreeMap;

/// How zones join a pad, where it does not leave that to them. Lengths are nanometres.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Joins {
    style: Option<&'static str>,
    width: Option<i64>,
    gap: Option<i64>,
    diagonal: bool,
}

/// Where a pad is: its net, point and copper layers.
pub(super) type Spot = (Option<NetId>, Point, Vec<Layer>);

/// What one pad says, and whether it has no name or its part none, which others of its like share.
type Said = (Option<i64>, Option<Joins>, Spot, bool);

#[derive(Default)]
pub(super) struct Own {
    /// The designator, clearance and way of joining of the part being read.
    part: (String, Option<f64>, Option<String>),
    /// What the pads of each full name (`U1-3`) say, once for every pad of that name.
    pads: BTreeMap<String, Vec<Said>>,
}

fn nm(mm: f64) -> i64 {
    coppercraft_model::geom::mm(mm)
}

/// The rules made of what pads say, and the classes they are for.
#[derive(Default)]
pub(super) struct Made {
    pub classes: Vec<PadClass>,
    pub clearances: Vec<Rule>,
    pub joins: Vec<Rule>,
}

impl Cx<'_> {
    pub fn part_says(&mut self, n: &Node, designator: &str) {
        self.own.part = (designator.into(), number(n, "clearance").filter(|c| *c > 0.0), child_text(n, "zone_connect").map(String::from));
    }

    /// Keeps what the copper pad `n` says; `drilled` ones and those of an odd form differ.
    pub fn pad_says(&mut self, n: &Node, who: &str, drilled: bool, drawn: bool, spot: Spot) {
        let name = n.arg(0).unwrap_or("");
        let (part, gap, way) = &self.own.part;
        let gap = number(n, "clearance").filter(|c| *c > 0.0).or(*gap).map(nm);
        let style = match child_text(n, "zone_connect").or(way.as_deref()) {
            Some("0") => Some("NoConnect"),
            Some("1") => Some("Relief"),
            Some("2") => Some("Direct"),
            Some("3") => Some(if drilled { "Relief" } else { "Direct" }),
            _ => None,
        };
        let length = |name: &str| number(n, name).filter(|v| *v > 0.0).map(nm);
        let joins = Joins {
            style, width: length("thermal_bridge_width"), gap: length("thermal_gap"),
            diagonal: number(n, "thermal_bridge_angle").is_some_and(|a| (a.rem_euclid(90.0) - 45.0).abs() < 0.5),
        };
        let joins = (joins.style.is_some() || joins.width.is_some() || joins.gap.is_some() || joins.diagonal).then_some(joins);
        if drawn && gap.is_some() {
            self.notes.note("a pad's own clearance is kept for its main shape only, not for the copper drawn onto it", who);
        }
        let member = format!("{part}-{name}");
        let weak = part.is_empty() || name.is_empty();
        self.own.pads.entry(member).or_default().push((gap, joins, spot, weak));
    }

    /// The classes and rules of what the pads read say. No gap is below `least` millimetres.
    pub fn own_rules(&mut self, least: f64) -> Made {
        let (mut gaps, mut ways): (BTreeMap<i64, Vec<String>>, BTreeMap<Joins, Vec<String>>) = Default::default();
        for (pad, said) in std::mem::take(&mut self.own.pads) {
            let who = pad.replacen('-', ".", 1);
            let weak = said.iter().any(|s| s.3);
            // Pads of one name are one here.
            if weak {
                let gap = said[0].0;
                if said.iter().any(|s| s.0 != gap) {
                    self.notes.note("pads with no name, or of a part with none, have different clearances of their own, so none is kept; add a rule for them", &who);
                } else if let Some(gap) = gap {
                    gaps.entry(gap.max(nm(least))).or_default().push(pad.clone());
                }
            } else if let Some(gap) = said.iter().filter_map(|s| s.0).max() {
                if said.iter().any(|s| s.0 != Some(gap)) {
                    self.notes.note("pads of one name have different clearances of their own, or only some have one, and all keep the largest", &who);
                }
                gaps.entry(gap.max(nm(least))).or_default().push(pad.clone());
            }
            let first = &said[0].1;
            if said.iter().any(|s| s.1 != *first) {
                self.notes.note("pads of one name join zones in different ways, so they join as the polygon says when that is poured again", &who);
            } else if let Some(way) = first {
                let mut way = way.clone();
                if way.style == Some("Relief") && (way.width.is_none() || way.gap.is_none()) {
                    // A zone that joins no other pad so has the sizes for this one all the same.
                    let mut sizes: Vec<_> = said.iter().flat_map(|s| self.pours.reliefs(&s.2)).collect();
                    if sizes.iter().any(|(relieved, _)| !relieved) {
                        sizes.sort_by_key(|(relieved, _)| *relieved);
                        let (width, gap) = sizes[0].1;
                        if sizes.iter().any(|s| s.1 != sizes[0].1) {
                            self.notes.note("zones with different thermal reliefs join a pad that asks for one, and all use those of one zone when they are poured again", &who);
                        }
                        (way.width, way.gap) = (way.width.or(Some(width)), way.gap.or(Some(gap)));
                    }
                }
                ways.entry(way).or_default().push(pad);
            }
        }
        let mut out = Made::default();
        let mut class = |name: String, pads: Vec<String>| {
            let scope = format!("InPadClass('{name}')");
            out.classes.push(PadClass { name, pads });
            scope
        };
        let text = |nm: i64| format!("{}mm", nm as f64 / 1e6);
        // Of two pads the larger gap decides, so it goes first.
        for (gap, pads) in gaps.into_iter().rev() {
            let name = format!("PadClearance_{}", text(gap));
            let mut r = Rule::new(RuleKind::Clearance, &name, 1);
            r.set_scope1(&class(name, pads));
            r.set_scope2("All");
            ["GAP", "GENERICCLEARANCE"].iter().for_each(|k| r.set(k, text(gap)));
            out.clearances.push(r);
        }
        for (i, (way, pads)) in ways.into_iter().enumerate() {
            let name = format!("PadConnect_{}", i + 1);
            let mut r = Rule::new(RuleKind::PolygonConnect, &name, 1);
            r.set_scope1(&class(name, pads));
            r.set("OVERPOUR", "TRUE");
            if let Some(style) = way.style {
                r.set("CONNECTSTYLE", style);
            }
            for (key, v) in [("RELIEFCONDUCTORWIDTH", way.width), ("AIRGAPWIDTH", way.gap)] {
                if let Some(v) = v {
                    r.set(key, text(v));
                }
            }
            if way.diagonal {
                r.set("POLYGONRELIEFANGLE", "45 Angle");
            }
            out.joins.push(r);
        }
        out
    }
}
