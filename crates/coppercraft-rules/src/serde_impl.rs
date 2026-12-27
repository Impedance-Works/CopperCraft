//! Serde for [`Rule`]: a list of `"KEY=VALUE"` strings in record order, so a rule is one compact,
//! readable, lossless line in Coppercraft's text formats (`{"rule":["RULEKIND=Clearance",...]}`).
//!
//! Reading also accepts the rule shape Coppercraft wrote before this crate existed
//! (`{"name","enabled","priority","scope","kind":{"rule":"clearance","min":...}}`) and converts
//! it to an Altium record.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::kind::RuleKind;
use crate::rule::Rule;
use crate::units::Length;
use crate::values::*;

impl Serialize for Rule {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let v: Vec<String> = self.props().iter().map(|(k, v)| format!("{k}={v}")).collect();
        v.serialize(s)
    }
}

impl<'de> Deserialize<'de> for Rule {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Rule, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Pairs(Vec<String>),
            Legacy(LegacyRule),
        }
        match Repr::deserialize(d)? {
            Repr::Pairs(v) => {
                let mut pairs = Vec::with_capacity(v.len());
                for s in v {
                    let (k, val) = s.split_once('=').ok_or_else(|| serde::de::Error::custom(format!("rule property `{s}` has no `=`")))?;
                    pairs.push((k.to_string(), val.to_string()));
                }
                Ok(Rule::from_props(&pairs))
            }
            Repr::Legacy(l) => Ok(l.into_rule()),
        }
    }
}

#[derive(Deserialize)]
struct LegacyRule {
    name: String,
    #[serde(default = "yes")]
    enabled: bool,
    #[serde(default)]
    priority: i64,
    #[serde(default)]
    scope: Vec<String>,
    kind: LegacyKind,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(tag = "rule", rename_all = "snake_case")]
enum LegacyKind {
    Clearance { min: i64 },
    Width { min: i64, preferred: i64, max: i64 },
    RoutingVia { diameter: i64, hole: i64, min_diameter: i64, min_hole: i64 },
    HoleSize { min: i64, max: i64 },
    PlaneClearance { clearance: i64 },
    PolygonConnect { conductor_width: i64, spokes: u8, air_gap: i64, direct: bool },
    SolderMaskExpansion { expansion: i64 },
    PasteMaskExpansion { expansion: i64 },
    Other { kind: String },
}

impl LegacyRule {
    fn into_rule(self) -> Rule {
        let l = |v: i64| Some(Length(v));
        let (kind, values) = match self.kind {
            LegacyKind::Clearance { min } => {
                (RuleKind::Clearance, RuleValues::Clearance(Clearance { gap: l(min), generic_clearance: l(min), ..Default::default() }))
            }
            LegacyKind::Width { min, preferred, max } => (
                RuleKind::Width,
                RuleValues::Width(Width { limits: WidthLimits { min: l(min), preferred: l(preferred), max: l(max), ..Default::default() }, layers: vec![] }),
            ),
            LegacyKind::RoutingVia { diameter, hole, min_diameter, min_hole } => (
                RuleKind::RoutingVias,
                RuleValues::RoutingVias(RoutingVias {
                    style: Some(ViaStyle::ThroughHole),
                    width: l(diameter),
                    min_width: l(min_diameter),
                    max_width: l(diameter.max(min_diameter)),
                    hole: l(hole),
                    min_hole: l(min_hole),
                    max_hole: l(hole.max(min_hole)),
                }),
            ),
            LegacyKind::HoleSize { min, max } => {
                (RuleKind::HoleSize, RuleValues::HoleSize(HoleSize { absolute: Some(true), min: l(min), max: l(max), ..Default::default() }))
            }
            LegacyKind::PlaneClearance { clearance } => (RuleKind::PlaneClearance, RuleValues::PlaneClearance(PlaneClearance { clearance: l(clearance) })),
            LegacyKind::PolygonConnect { conductor_width, spokes, air_gap, direct } => (
                RuleKind::PolygonConnect,
                RuleValues::PolygonConnect(PolygonConnect {
                    style: Some(if direct { ConnectStyle::Direct } else { ConnectStyle::Relief }),
                    conductor_width: l(conductor_width),
                    entries: Some(i64::from(spokes)),
                    angle: Some(90.0),
                    air_gap: l(air_gap),
                    ..Default::default()
                }),
            ),
            LegacyKind::SolderMaskExpansion { expansion } => (RuleKind::SolderMaskExpansion, RuleValues::SolderMaskExpansion(Expansion { expansion: l(expansion) })),
            LegacyKind::PasteMaskExpansion { expansion } => (RuleKind::PasteMaskExpansion, RuleValues::PasteMaskExpansion(Expansion { expansion: l(expansion) })),
            LegacyKind::Other { kind } => (RuleKind::parse(&kind), RuleValues::Raw),
        };
        let binary = kind.is_binary();
        let mut r = Rule::new(kind, &self.name, self.priority.max(1));
        r.set_enabled(self.enabled);
        r.set_scope1(self.scope.first().map_or("All", String::as_str));
        if binary {
            r.set_scope2(self.scope.get(1).map_or("All", String::as_str));
        }
        r.set_values(&values);
        r
    }
}
