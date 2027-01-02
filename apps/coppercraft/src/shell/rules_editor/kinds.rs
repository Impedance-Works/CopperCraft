//! What the editor knows about each kind of rule: Altium's name for it, its constraints, and the
//! one value that sums a rule up in the tree and the list.

use crate::shell::panels::len_number;
use coppercraft_model::pcb::{Rule, RuleKind};
use coppercraft_model::rules::rule::{COMMON_KEYS, parse_bool};
use coppercraft_model::rules::{Category, SiKind, parse_length};

/// The folders of the tree, in the order shown.
pub const CATEGORIES: &[(Category, &str)] = &[
    (Category::Electrical, "Electrical"),
    (Category::Routing, "Routing"),
    (Category::Smt, "SMT"),
    (Category::Mask, "Mask"),
    (Category::Plane, "Plane"),
    (Category::Testpoint, "Testpoint"),
    (Category::Manufacturing, "Manufacturing"),
    (Category::HighSpeed, "High Speed"),
    (Category::Placement, "Placement"),
    (Category::SignalIntegrity, "Signal Integrity"),
    (Category::Other, "Other"),
];

/// The folder `cat` is drawn as.
pub fn folder(cat: Category) -> &'static str {
    CATEGORIES.iter().find(|c| c.0 == cat).map_or("Other", |c| c.1)
}

/// The kind as Altium's tree names it.
pub fn label(k: &RuleKind) -> &str {
    use RuleKind as K;
    use SiKind as S;
    match k {
        K::ShortCircuit => "Short-Circuit",
        K::UnRoutedNet => "Un-Routed Net",
        K::UnConnectedPin => "Un-Connected Pin",
        K::ModifiedPolygon => "Modified Polygon",
        K::Creepage => "Creepage Distance",
        K::RoutingTopology => "Routing Topology",
        K::RoutingPriority => "Routing Priority",
        K::RoutingLayers => "Routing Layers",
        K::RoutingCorners => "Routing Corners",
        K::RoutingVias => "Routing Via Style",
        K::FanoutControl => "Fanout Control",
        K::DiffPairsRouting => "Differential Pairs Routing",
        K::SmdToCorner => "SMD To Corner",
        K::SmdToPlane => "SMD To Plane",
        K::SmdNeckDown => "SMD Neck-Down",
        K::SmdEntry => "SMD Entry",
        K::SolderMaskExpansion => "Solder Mask Expansion",
        K::PasteMaskExpansion => "Paste Mask Expansion",
        K::PlaneConnect => "Power Plane Connect Style",
        K::PlaneClearance => "Power Plane Clearance",
        K::PolygonConnect => "Polygon Connect Style",
        K::FabricationTestpoint => "Fabrication Testpoint Style",
        K::FabricationTestPointUsage => "Fabrication Testpoint Usage",
        K::AssemblyTestpoint => "Assembly Testpoint Style",
        K::AssemblyTestPointUsage => "Assembly Testpoint Usage",
        K::MinimumAnnularRing => "Minimum Annular Ring",
        K::AcuteAngle => "Acute Angle",
        K::HoleSize => "Hole Size",
        K::LayerPairs => "Layer Pairs",
        K::HoleToHoleClearance => "Hole To Hole Clearance",
        K::MinimumSolderMaskSliver => "Minimum Solder Mask Sliver",
        K::SilkToSolderMaskClearance => "Silk To Solder Mask Clearance",
        K::SilkToSilkClearance => "Silk To Silk Clearance",
        K::NetAntennae => "Net Antennae",
        K::SilkToBoardRegionClearance => "Silk To Board Region Clearance",
        K::BoardOutlineClearance => "Board Outline Clearance",
        K::ParallelSegment => "Parallel Segment",
        K::MatchedLengths => "Matched Lengths",
        K::DaisyChainStubLength => "Daisy Chain Stub Length",
        K::ViasUnderSmd => "Vias Under SMD",
        K::MaximumViaCount => "Maximum Via Count",
        K::MaxViaStubLength => "Max Via Stub Length",
        K::ReturnPath => "Return Path",
        K::RoomDefinition => "Room Definition",
        K::ComponentClearance => "Component Clearance",
        K::ComponentOrientations => "Component Orientations",
        K::PermittedLayers => "Permitted Layers",
        K::NetsToIgnore => "Nets To Ignore",
        K::SignalIntegrity(s) => match s {
            S::SignalStimulus => "Signal Stimulus",
            S::OvershootFalling => "Overshoot - Falling Edge",
            S::OvershootRising => "Overshoot - Rising Edge",
            S::UndershootFalling => "Undershoot - Falling Edge",
            S::UndershootRising => "Undershoot - Rising Edge",
            S::MaxMinImpedance => "Impedance",
            S::SignalTopValue => "Signal Top Value",
            S::SignalBaseValue => "Signal Base Value",
            S::FlightTimeRising => "Flight Time - Rising Edge",
            S::FlightTimeFalling => "Flight Time - Falling Edge",
            S::SlopeRising => "Slope - Rising Edge",
            S::SlopeFalling => "Slope - Falling Edge",
            S::SupplyNets => "Supply Nets",
        },
        _ => k.name(),
    }
}

/// One constraint: its key and label, and for a choice each value with the words for it.
pub enum F {
    Len(&'static str, &'static str),
    Choice(&'static str, &'static str, &'static [(&'static str, &'static str)]),
    Bool(&'static str, &'static str),
    /// A time in picoseconds.
    Time(&'static str, &'static str),
}

const STYLES: &[(&str, &str)] = &[("Relief", "Relief Connect"), ("Direct", "Direct Connect"), ("NoConnect", "No Connect")];
const ENTRIES: &[(&str, &str)] = &[("2", "2"), ("4", "4")];

/// The constraints of the kinds that have a form; the rest show their values by Altium key.
pub fn fields(k: &RuleKind) -> Vec<F> {
    use F::*;
    use RuleKind as K;
    match k {
        K::Clearance => vec![
            Choice("NETSCOPE", "Applies to", &[("DifferentNets", "Different Nets Only"), ("SameNet", "Same Net Only"), ("AnyNet", "Any Net")]),
            Len("GAP", "Minimum Clearance"),
        ],
        K::ShortCircuit => vec![Bool("ALLOWED", "Allow Short Circuit")],
        K::ModifiedPolygon => vec![Bool("ALLOWMODIFIED", "Allow Modified"), Bool("ALLOWSHELVED", "Allow Shelved")],
        K::Width => vec![Len("MINLIMIT", "Min Width"), Len("PREFEREDWIDTH", "Preferred Width"), Len("MAXLIMIT", "Max Width")],
        K::RoutingVias => vec![
            Len("MINWIDTH", "Via Diameter Minimum"),
            Len("WIDTH", "Via Diameter Preferred"),
            Len("MAXWIDTH", "Via Diameter Maximum"),
            Len("MINHOLEWIDTH", "Via Hole Minimum"),
            Len("HOLEWIDTH", "Via Hole Preferred"),
            Len("MAXHOLEWIDTH", "Via Hole Maximum"),
        ],
        K::DiffPairsRouting => vec![Len("MAXUNCOUPLEDLENGTH", "Max Uncoupled Length")],
        K::HoleSize => vec![Len("MINLIMIT", "Minimum"), Len("MAXLIMIT", "Maximum")],
        K::MinimumAnnularRing => vec![Len("MINIMUMRING", "Minimum Annular Ring (x - y)")],
        K::BoardOutlineClearance => vec![Len("GAP", "Minimum Clearance")],
        K::PolygonConnect => vec![
            Choice("CONNECTSTYLE", "Connect Style", STYLES),
            Choice("RELIEFENTRIES", "Conductors", ENTRIES),
            Len("RELIEFCONDUCTORWIDTH", "Conductor Width"),
            Len("AIRGAPWIDTH", "Air Gap Width"),
        ],
        K::PlaneConnect => vec![
            Choice("PLANECONNECTSTYLE", "Connect Style", STYLES),
            Choice("RELIEFENTRIES", "Conductors", ENTRIES),
            Len("RELIEFCONDUCTORWIDTH", "Conductor Width"),
            Len("RELIEFAIRGAP", "Air Gap"),
            Len("RELIEFEXPANSION", "Expansion"),
        ],
        K::SolderMaskExpansion | K::PasteMaskExpansion => vec![Len("EXPANSION", "Expansion")],
        K::PlaneClearance => vec![Len("CLEARANCE", "Clearance")],
        K::SilkToSolderMaskClearance => vec![Len("MINSILKSCREENTOMASKGAP", "Silkscreen Clearance"), Bool("CLEARANCETOEXPOSEDCOPPER", "Check To Exposed Pad Copper, Not The Mask Opening")],
        K::SilkToSilkClearance => vec![Len("SILKTOSILKCLEARANCE", "Silk To Silk Clearance")],
        K::MinimumSolderMaskSliver => vec![Len("MINSOLDERMASKWIDTH", "Minimum Solder Mask Sliver")],
        K::HoleToHoleClearance => vec![Len("GAP", "Hole To Hole Clearance")],
        K::NetAntennae => vec![Len("NETANTENNAETOLERANCE", "Net Antennae Tolerance")],
        K::ComponentClearance => vec![Len("GAP", "Minimum Horizontal Clearance")],
        K::MatchedLengths => vec![Bool("USEDELAYUNITS", "Delay units (ps)"), Len("TOLERANCE", "Tolerance"), Time("DELAYTOLERANCE", "Tolerance"), Bool("CHECKNETSINDIFFPAIR", "Within each differential pair (intra-pair skew)")],
        K::Height => vec![Len("MINHEIGHT", "Minimum"), Len("PREFHEIGHT", "Preferred"), Len("MAXHEIGHT", "Maximum")],
        _ => vec![],
    }
}

/// The prefixes of a connect rule's values for objects apart that it has at least one key for, in
/// Altium's order; empty for a rule without them.
pub fn apart_prefixes(r: &Rule) -> Vec<&'static str> {
    if !r.is_apart() {
        return vec![];
    }
    r.apart().iter().copied().filter(|p| r.props().iter().any(|(k, _)| k.starts_with(p))).collect()
}

/// The values shown by their Altium key: all of them for a kind with no form, and a differential
/// pair's extra values, as its widths and gaps have their own table.
pub fn raw(r: &Rule) -> Vec<(String, String)> {
    let kind = r.kind();
    let form = fields(&kind);
    let apart = r.is_apart();
    if !form.is_empty() && kind != RuleKind::DiffPairsRouting && !apart {
        return vec![];
    }
    // The common values are listed nowhere: the rows show them where a kind has none of its own.
    let mut prefixes = apart_prefixes(r);
    prefixes.push("");
    let pair = kind == RuleKind::DiffPairsRouting;
    let shown = |k: &str| {
        let key = k.to_ascii_uppercase();
        let table = pair && (["_MINWIDTH", "_PREFWIDTH", "_MAXWIDTH"].iter().any(|s| key.ends_with(s)) || ["MINLIMIT", "MOSTFREQGAP", "MAXLIMIT"].iter().any(|g| key == *g));
        table
            || prefixes.iter().any(|p| {
                form.iter().any(|f| {
                    let key = match *f {
                        F::Len(key, _) | F::Choice(key, ..) | F::Bool(key, _) | F::Time(key, _) => key,
                    };
                    k.strip_prefix(*p) == Some(key)
                })
            })
    };
    r.props().iter().filter(|(k, _)| !COMMON_KEYS.contains(&k.as_str()) && !shown(k) && k != coppercraft_model::impedance::BASIS).cloned().collect()
}

/// Whether anything reads rules of `kind`: DRC, or the router, pours, planes and Gerbers. The rest
/// are kept and written back to Altium but say Soon.
pub fn built(k: &RuleKind) -> bool {
    use RuleKind as K;
    coppercraft_drc::checks(k) || matches!(k, K::SolderMaskExpansion | K::PasteMaskExpansion | K::PlaneConnect | K::PlaneClearance)
}

/// What to say of rules of a kind that is not [`built`].
pub fn unused_note() -> &'static str {
    if crate::shell::soon::shown() { "Coming soon: these rules are kept and exported, but nothing checks or uses them yet." } else { "These rules are kept and exported, but nothing checks or uses them." }
}

pub fn kinds_of(cat: Category, draft: &[Rule]) -> Vec<RuleKind> {
    let mut v: Vec<RuleKind> = match cat {
        Category::SignalIntegrity => SiKind::ALL.iter().map(|s| RuleKind::SignalIntegrity(*s)).collect(),
        _ => RuleKind::ALL.iter().filter(|k| k.category() == cat).cloned().collect(),
    };
    for r in draft {
        let k = r.kind();
        if k.category() == cat && !v.contains(&k) {
            v.push(k);
        }
    }
    v
}

/// What the last column of a kind's list holds: the heading for [`summary`].
pub fn measure(k: &RuleKind) -> &'static str {
    use RuleKind as K;
    match k {
        K::Clearance | K::PlaneClearance | K::BoardOutlineClearance | K::HoleToHoleClearance | K::ComponentClearance | K::SilkToSilkClearance | K::SilkToSolderMaskClearance => "Clearance",
        K::Width => "Preferred width",
        K::RoutingVias => "Diameter / hole",
        K::DiffPairsRouting => "Width / gap",
        K::HoleSize | K::Length => "Min to max",
        K::RoutingLayers => "Layers",
        K::PolygonConnect | K::PlaneConnect => "Connect style",
        K::SolderMaskExpansion | K::PasteMaskExpansion => "Expansion",
        K::MatchedLengths => "Tolerance",
        K::Height => "Max height",
        _ => "Constraint",
    }
}

/// Whether a MatchedLengths rule is held to its delay tolerance, not its length one.
pub fn by_delay(r: &Rule) -> bool {
    r.get("USEDELAYUNITS").and_then(parse_bool) == Some(true)
}

/// A time in ps as people write it: Altium's `50.000000` is `50`.
pub fn time(r: &Rule, key: &str) -> Option<String> {
    r.get(key).map(|t| t.trim().parse::<f64>().map_or_else(|_| t.to_string(), |x| x.to_string()))
}

/// Whether `f` under `prefix` has no effect on `r`: the tolerance a MatchedLengths rule does not
/// use, and the relief values of a connect rule that joins directly.
pub fn unused(r: &Rule, f: &F, prefix: &str) -> bool {
    if r.kind() == RuleKind::MatchedLengths && matches!((f, by_delay(r)), (F::Len("TOLERANCE", _), true) | (F::Time(..), false)) {
        return true;
    }
    let direct = |key: &str| r.get(&format!("{prefix}{key}")).or_else(|| r.get(key)).is_some_and(|v| v.eq_ignore_ascii_case("Direct"));
    match r.kind() {
        RuleKind::PolygonConnect => direct("CONNECTSTYLE") && matches!(f, F::Choice("RELIEFENTRIES", ..) | F::Len("RELIEFCONDUCTORWIDTH", _) | F::Len("AIRGAPWIDTH", _)),
        RuleKind::PlaneConnect => direct("PLANECONNECTSTYLE") && matches!(f, F::Choice("RELIEFENTRIES", ..) | F::Len("RELIEFCONDUCTORWIDTH", _) | F::Len("RELIEFAIRGAP", _) | F::Len("RELIEFEXPANSION", _)),
        _ => false,
    }
}

/// A rule in a few words, such as `0.15 mm` or `Not allowed`.
pub fn summary(r: &Rule, mm: bool) -> String {
    use RuleKind as K;
    if !r.enabled() {
        return "Off".into();
    }
    let number = |key: &str| r.length(key).map(|l| len_number(l.0, mm));
    let unit = if mm { "mm" } else { "mil" };
    let one = |key: &str| number(key).map(|n| format!("{n} {unit}"));
    let both = |a: Option<String>, b: Option<String>, sep: &str| Some(format!("{}{sep}{}", a?, b?));
    let allowed = |keys: &[&str]| Some(if keys.iter().any(|k| r.get(k).and_then(parse_bool) == Some(true)) { "Allowed" } else { "Not allowed" }.to_string());
    let kind = r.kind();
    let text = match &kind {
        K::Clearance => one("GAP"),
        K::ShortCircuit | K::ViasUnderSmd => allowed(&["ALLOWED"]),
        K::ModifiedPolygon => allowed(&["ALLOWMODIFIED", "ALLOWSHELVED"]),
        K::Width => one("PREFEREDWIDTH").or_else(|| one("MINLIMIT")),
        K::RoutingVias => both(number("WIDTH"), number("HOLEWIDTH"), " / "),
        K::DiffPairsRouting => {
            let width = r.props().iter().find(|(k, _)| k.ends_with("_PREFWIDTH")).and_then(|(_, v)| parse_length(v)).map(|nm| len_number(nm, mm));
            both(width, number("MOSTFREQGAP"), " / ").or_else(|| one("MOSTFREQGAP"))
        }
        K::HoleSize | K::Length => both(number("MINLIMIT"), number("MAXLIMIT"), " to "),
        K::RoutingLayers => {
            let on: Vec<bool> = r.props().iter().filter(|(k, _)| k.ends_with("_V5")).filter_map(|(_, v)| parse_bool(v)).collect();
            let n = on.iter().filter(|v| **v).count();
            Some(if n == on.len() { "All".into() } else { format!("{n} of {}", on.len()) })
        }
        K::MatchedLengths if by_delay(r) => time(r, "DELAYTOLERANCE").map(|t| format!("{t} ps")),
        K::PolygonConnect | K::PlaneConnect => {
            let key = if kind == K::PolygonConnect { "CONNECTSTYLE" } else { "PLANECONNECTSTYLE" };
            let word = |v: &str| worded(STYLES, v).trim_end_matches(" Connect").to_string();
            if !r.is_apart() {
                r.get(key).map(word)
            } else {
                let styles: Vec<Option<&str>> = apart_prefixes(r).into_iter().map(|p| r.get(&format!("{p}{key}")).or_else(|| r.get(key))).collect();
                match styles.first().copied().flatten() {
                    Some(f) if styles.iter().all(|s| s.is_some_and(|s| s.eq_ignore_ascii_case(f))) => Some(word(f)),
                    Some(_) => Some("Mixed".into()),
                    None => None,
                }
            }
        }
        K::Height => one("MAXHEIGHT"),
        K::ParallelSegment => both(number("PARALLELGAP"), number("PARALLELLIMIT"), " / "),
        K::MaximumViaCount => r.get("LIMIT").map(str::to_string),
        K::SmdNeckDown => r.get("PERCENT").map(|p| format!("{p}%")),
        K::SmdToCorner => one("DISTANCE"),
        _ => fields(&kind).iter().find_map(|f| match f {
            F::Len(key, _) => one(key),
            F::Choice(key, _, choices) => r.get(key).map(|v| worded(choices, v).trim_end_matches(" Connect").to_string()),
            F::Bool(..) | F::Time(..) => None,
        }),
    };
    text.unwrap_or_else(|| "On".into())
}

/// The words for value `v` of a choice; a value it does not know is shown as it is.
pub fn worded<'a>(choices: &[(&'a str, &'a str)], v: &'a str) -> &'a str {
    choices.iter().find(|c| c.0.eq_ignore_ascii_case(v)).map_or(v, |c| c.1)
}
