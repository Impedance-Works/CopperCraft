//! A rule set: priority resolution and Altium's defaults for a new PCB.

use crate::kind::RuleKind;
use crate::query::ObjectInfo;
use crate::rul::RulFile;
use crate::rule::Rule;
use crate::units::Length;
use crate::values::*;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct RuleSet {
    pub rules: Vec<Rule>,
}

/// Enabled rules of `kind` in `rules`, highest priority (lowest number) first; ties keep order.
pub fn of_kind<'a>(rules: &'a [Rule], kind: &RuleKind) -> Vec<&'a Rule> {
    let mut v: Vec<&Rule> = rules.iter().filter(|r| r.enabled() && r.is_kind(kind)).collect();
    v.sort_by_key(|r| r.priority());
    v
}

/// [`RuleSet::applicable`] over a slice (a board's rules).
pub fn applicable<'a>(rules: &'a [Rule], kind: &RuleKind, a: &dyn ObjectInfo, b: Option<&dyn ObjectInfo>) -> Option<&'a Rule> {
    of_kind(rules, kind).into_iter().find(|r| r.applies(a, b))
}

/// The board-wide rule of `kind` for callers with no object to test (Gerber defaults, KiCad
/// project settings): the best priority rule whose scopes are `All`, else the best priority one.
pub fn board_wide<'a>(rules: &'a [Rule], kind: &RuleKind) -> Option<&'a Rule> {
    let v = of_kind(rules, kind);
    v.iter().find(|r| r.queries().0.is_all() && (!r.kind().is_binary() || r.queries().1.is_all())).or(v.first()).copied()
}

impl RuleSet {
    pub fn new(rules: Vec<Rule>) -> RuleSet {
        RuleSet { rules }
    }

    pub fn from_rul(f: &RulFile) -> RuleSet {
        RuleSet { rules: f.rules().cloned().collect() }
    }

    pub fn to_rul(&self) -> RulFile {
        RulFile::from_rules(self.rules.iter().cloned())
    }

    /// Enabled rules of `kind`, highest priority (lowest number) first; ties keep file order.
    pub fn of_kind(&self, kind: &RuleKind) -> Vec<&Rule> {
        of_kind(&self.rules, kind)
    }

    /// The rule Altium would apply: the highest priority enabled rule of `kind` whose scopes
    /// match (both orders for binary rules).
    pub fn applicable(&self, kind: &RuleKind, a: &dyn ObjectInfo, b: Option<&dyn ObjectInfo>) -> Option<&Rule> {
        applicable(&self.rules, kind, a, b)
    }

    /// Every matching enabled rule of `kind`, highest priority first.
    pub fn all_applicable(&self, kind: &RuleKind, a: &dyn ObjectInfo, b: Option<&dyn ObjectInfo>) -> Vec<&Rule> {
        self.of_kind(kind).into_iter().filter(|r| r.applies(a, b)).collect()
    }

    /// Scope warnings across all rules (unsupported functions, syntax errors).
    pub fn warnings(&self) -> Vec<String> {
        self.rules.iter().flat_map(Rule::warnings).collect()
    }

    /// Altium's default rules for a new PCB document.
    pub fn altium_defaults() -> RuleSet {
        let mil = Length::mil;
        let mut rules = Vec::new();
        let mut add = |kind: RuleKind, name: &str, priority: i64, scope1: &str, values: Option<RuleValues>| {
            let mut r = Rule::new(kind, name, priority);
            r.set_scope1(scope1);
            if let Some(v) = values {
                r.set_values(&v);
            }
            rules.push(r);
        };
        add(
            RuleKind::Clearance,
            "Clearance",
            1,
            "All",
            Some(RuleValues::Clearance(Clearance { gap: Some(mil(10)), generic_clearance: Some(mil(10)), ..Default::default() })),
        );
        add(RuleKind::ShortCircuit, "ShortCircuit", 1, "All", Some(RuleValues::ShortCircuit(ShortCircuit { allowed: Some(false) })));
        add(RuleKind::UnRoutedNet, "UnRoutedNet", 1, "All", None);
        add(RuleKind::ModifiedPolygon, "UnpouredPolygon", 1, "All", None);
        add(
            RuleKind::Width,
            "Width",
            1,
            "All",
            Some(RuleValues::Width(Width {
                limits: WidthLimits {
                    min: Some(mil(10)),
                    max: Some(mil(10)),
                    preferred: Some(mil(10)),
                    min_impedance: Some(50.0),
                    max_impedance: Some(50.0),
                    preferred_impedance: Some(50.0),
                },
                layers: vec![
                    ("TOPLAYER".into(), LayerWidths { min: Some(mil(10)), preferred: Some(mil(10)), max: Some(mil(10)) }),
                    ("BOTTOMLAYER".into(), LayerWidths { min: Some(mil(10)), preferred: Some(mil(10)), max: Some(mil(10)) }),
                ],
            })),
        );
        add(RuleKind::RoutingTopology, "RoutingTopology", 1, "All", Some(RuleValues::RoutingTopology(RoutingTopology { topology: Some(Topology::Shortest) })));
        add(RuleKind::RoutingPriority, "RoutingPriority", 1, "All", Some(RuleValues::RoutingPriority(RoutingPriority { priority: Some(0) })));
        add(
            RuleKind::RoutingLayers,
            "RoutingLayers",
            1,
            "All",
            Some(RuleValues::RoutingLayers(RoutingLayers { layers: vec![("TOP LAYER".into(), true), ("BOTTOM LAYER".into(), true)] })),
        );
        add(
            RuleKind::RoutingCorners,
            "RoutingCorners",
            1,
            "All",
            Some(RuleValues::RoutingCorners(RoutingCorners { style: Some(CornerStyle::Deg45), min_setback: Some(mil(100)), max_setback: Some(mil(100)) })),
        );
        add(
            RuleKind::RoutingVias,
            "RoutingVias",
            1,
            "All",
            Some(RuleValues::RoutingVias(RoutingVias {
                style: Some(ViaStyle::ThroughHole),
                width: Some(mil(50)),
                min_width: Some(mil(50)),
                max_width: Some(mil(50)),
                hole: Some(mil(28)),
                min_hole: Some(mil(28)),
                max_hole: Some(mil(28)),
            })),
        );
        for (i, (name, scope)) in [
            ("Fanout_BGA", "IsBGA"),
            ("Fanout_LCC", "IsLCC"),
            ("Fanout_SOIC", "IsSOIC"),
            ("Fanout_Small", "(CompPinCount < 5)"),
            ("Fanout_Default", "All"),
        ]
        .into_iter()
        .enumerate()
        {
            add(
                RuleKind::FanoutControl,
                name,
                i as i64 + 1,
                scope,
                Some(RuleValues::FanoutControl(FanoutControl {
                    style: Some("Auto".into()),
                    direction: Some("Alternating".into()),
                    bga_direction: Some("Out".into()),
                    bga_via_mode: Some("Centered".into()),
                    via_grid: Some(mil(1)),
                })),
            );
        }
        add(
            RuleKind::DiffPairsRouting,
            "DiffPairsRouting",
            1,
            "All",
            Some(RuleValues::DiffPairsRouting(DiffPairsRouting {
                gaps: DiffPairGaps { min_gap: Some(mil(10)), max_gap: Some(mil(10)), preferred_gap: Some(mil(10)), max_uncoupled_length: Some(mil(500)) },
                layers: vec![
                    ("TOPLAYER".into(), LayerWidths { min: Some(mil(10)), preferred: Some(mil(10)), max: Some(mil(10)) }),
                    ("BOTTOMLAYER".into(), LayerWidths { min: Some(mil(10)), preferred: Some(mil(10)), max: Some(mil(10)) }),
                ],
            })),
        );
        add(RuleKind::SolderMaskExpansion, "SolderMaskExpansion", 1, "All", Some(RuleValues::SolderMaskExpansion(Expansion { expansion: Some(mil(4)) })));
        add(RuleKind::PasteMaskExpansion, "PasteMaskExpansion", 1, "All", Some(RuleValues::PasteMaskExpansion(Expansion { expansion: Some(mil(0)) })));
        add(
            RuleKind::PlaneConnect,
            "PlaneConnect",
            1,
            "All",
            Some(RuleValues::PlaneConnect(PlaneConnect {
                style: Some(ConnectStyle::Relief),
                expansion: Some(mil(20)),
                entries: Some(4),
                conductor_width: Some(mil(10)),
                air_gap: Some(mil(10)),
            })),
        );
        add(RuleKind::PlaneClearance, "PlaneClearance", 1, "All", Some(RuleValues::PlaneClearance(PlaneClearance { clearance: Some(mil(20)) })));
        add(
            RuleKind::PolygonConnect,
            "PolygonConnect",
            1,
            "All",
            Some(RuleValues::PolygonConnect(PolygonConnect {
                style: Some(ConnectStyle::Relief),
                conductor_width: Some(mil(10)),
                entries: Some(4),
                angle: Some(90.0),
                air_gap: Some(mil(10)),
                ..Default::default()
            })),
        );
        let testpoint = || {
            Some(RuleValues::Testpoint(Testpoint {
                side: None,
                under_component: Some(true),
                min_size: Some(mil(40)),
                max_size: Some(mil(100)),
                preferred_size: Some(mil(40)),
                min_hole: Some(mil(0)),
                max_hole: Some(mil(40)),
                preferred_hole: Some(mil(0)),
                grid: Some(mil(1)),
                use_grid: Some(false),
                grid_tolerance: Some(mil(0)),
                allow_top: Some(true),
                allow_bottom: Some(true),
            }))
        };
        add(RuleKind::FabricationTestpoint, "FabricationTestpoint", 1, "All", testpoint());
        add(
            RuleKind::FabricationTestPointUsage,
            "FabricationTestPointUsage",
            1,
            "All",
            Some(RuleValues::TestPointUsage(TestPointUsage { valid: Some("DontCare".into()), allow_multiple: Some(false) })),
        );
        add(RuleKind::AssemblyTestpoint, "AssemblyTestpoint", 1, "All", testpoint());
        add(
            RuleKind::AssemblyTestPointUsage,
            "AssemblyTestPointUsage",
            1,
            "All",
            Some(RuleValues::TestPointUsage(TestPointUsage { valid: Some("DontCare".into()), allow_multiple: Some(false) })),
        );
        add(
            RuleKind::HoleSize,
            "HoleSize",
            1,
            "All",
            Some(RuleValues::HoleSize(HoleSize { absolute: Some(true), min: Some(mil(1)), max: Some(mil(100)), min_percent: Some(20.0), max_percent: Some(80.0) })),
        );
        add(RuleKind::LayerPairs, "LayerPairs", 1, "All", Some(RuleValues::LayerPairs(LayerPairs { enforce: Some(true) })));
        add(
            RuleKind::HoleToHoleClearance,
            "HoleToHoleClearance",
            1,
            "All",
            Some(RuleValues::HoleToHoleClearance(HoleToHoleClearance { gap: Some(mil(10)), allow_stacked_microvias: Some(true) })),
        );
        add(
            RuleKind::MinimumSolderMaskSliver,
            "MinimumSolderMaskSliver",
            1,
            "All",
            Some(RuleValues::MinimumSolderMaskSliver(MinimumSolderMaskSliver { minimum: Some(mil(10)) })),
        );
        add(
            RuleKind::SilkToSolderMaskClearance,
            "SilkToSolderMaskClearance",
            1,
            "IsPad",
            Some(RuleValues::SilkToSolderMaskClearance(SilkToSolderMaskClearance { gap: Some(mil(10)), to_exposed_copper: Some(true) })),
        );
        add(RuleKind::SilkToSilkClearance, "SilkToSilkClearance", 1, "All", Some(RuleValues::SilkToSilkClearance(SilkToSilkClearance { gap: Some(mil(10)) })));
        add(RuleKind::NetAntennae, "NetAntennae", 1, "All", Some(RuleValues::NetAntennae(NetAntennae { tolerance: Some(mil(0)) })));
        add(RuleKind::SilkToBoardRegionClearance, "SilkToBoardRegionClearance", 1, "All", None);
        add(
            RuleKind::ComponentClearance,
            "ComponentClearance",
            1,
            "All",
            Some(RuleValues::ComponentClearance(ComponentClearance {
                gap: Some(mil(10)),
                vertical_gap: Some(mil(10)),
                check_mode: Some("FullCheck".into()),
                show_distances: Some(false),
                ..Default::default()
            })),
        );
        add(
            RuleKind::Height,
            "Height",
            1,
            "All",
            Some(RuleValues::Height(Height { min: Some(mil(0)), max: Some(mil(1000)), preferred: Some(mil(500)) })),
        );
        RuleSet { rules }
    }

    /// Coppercraft's starter rules for a new board: Altium's kinds and names, tuned for common
    /// low-cost fabs (2 layers, 1 oz copper). Kinds not listed keep [`RuleSet::altium_defaults`].
    pub fn starter() -> RuleSet {
        let mm = Length::mm;
        let mut set = RuleSet::altium_defaults();
        for r in &mut set.rules {
            let v = match r.values() {
                RuleValues::Clearance(mut c) => {
                    c.gap = Some(mm(0.15));
                    c.generic_clearance = Some(mm(0.15));
                    RuleValues::Clearance(c)
                }
                RuleValues::Width(mut w) => {
                    let (min, pref, max) = (Some(mm(0.15)), Some(mm(0.25)), Some(mm(3.0)));
                    (w.limits.min, w.limits.preferred, w.limits.max) = (min, pref, max);
                    for (_, l) in &mut w.layers {
                        *l = LayerWidths { min, preferred: pref, max };
                    }
                    RuleValues::Width(w)
                }
                RuleValues::RoutingVias(v) => RuleValues::RoutingVias(RoutingVias {
                    width: Some(mm(0.6)),
                    min_width: Some(mm(0.45)),
                    max_width: Some(mm(1.5)),
                    hole: Some(mm(0.3)),
                    min_hole: Some(mm(0.2)),
                    max_hole: Some(mm(1.0)),
                    ..v
                }),
                RuleValues::HoleSize(mut h) => {
                    (h.absolute, h.min, h.max) = (Some(true), Some(mm(0.2)), Some(mm(6.3)));
                    RuleValues::HoleSize(h)
                }
                RuleValues::PolygonConnect(p) => RuleValues::PolygonConnect(PolygonConnect {
                    style: Some(ConnectStyle::Relief),
                    entries: Some(4),
                    conductor_width: Some(mm(0.25)),
                    air_gap: Some(mm(0.25)),
                    ..p
                }),
                RuleValues::SolderMaskExpansion(_) => RuleValues::SolderMaskExpansion(Expansion { expansion: Some(mm(0.05)) }),
                RuleValues::PasteMaskExpansion(_) => RuleValues::PasteMaskExpansion(Expansion { expansion: Some(Length::ZERO) }),
                // Fabs print silk 0.15 mm from a mask opening; coppercraft-parts' tidy clips footprints to match.
                RuleValues::SilkToSolderMaskClearance(mut v) => {
                    (v.gap, v.to_exposed_copper) = (Some(mm(0.15)), Some(false));
                    RuleValues::SilkToSolderMaskClearance(v)
                }
                // Fabs gang-relieve the thinner dams between fine pitch pads (0.5 mm pitch MSOP and
                // SSOP leave 0.05 mm); thinner webs left elsewhere flake off.
                RuleValues::MinimumSolderMaskSliver(_) => RuleValues::MinimumSolderMaskSliver(MinimumSolderMaskSliver { minimum: Some(mm(0.05)) }),
                _ => continue,
            };
            r.set_values(&v);
        }
        let mut ring = Rule::new(RuleKind::MinimumAnnularRing, "MinimumAnnularRing", 1);
        ring.set_values(&RuleValues::MinimumAnnularRing(MinimumAnnularRing { minimum: Some(mm(0.13)) }));
        let mut edge = Rule::new(RuleKind::BoardOutlineClearance, "BoardOutlineClearance", 1);
        edge.set_values(&RuleValues::OutlineClearance(OutlineClearance { gap: Some(mm(0.3)) }));
        set.rules.extend([ring, edge]);
        set
    }

    /// A named preset: `starter` or `altium`.
    pub fn preset(name: &str) -> Option<RuleSet> {
        match name.to_ascii_lowercase().as_str() {
            "starter" | "coppercraft" => Some(RuleSet::starter()),
            "altium" => Some(RuleSet::altium_defaults()),
            _ => None,
        }
    }
}
