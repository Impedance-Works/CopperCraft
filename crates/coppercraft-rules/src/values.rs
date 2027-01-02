//! Typed rule values. Each struct maps fields to Altium keys; reading parses whatever is there
//! (missing or unparsable keys read as `None`) and writing only touches keys whose value changed,
//! so unchanged text (and its exact spelling) survives.
//!
//! Keys marked "unverified" are from documentation and memory, not checked against real files.

use crate::rule::{Rule, fmt_bool, parse_bool};
use crate::units::{Length, format_length, parse_length};

/// A value that lives in one rule property.
pub trait Field: Sized + PartialEq + Clone {
    fn parse(s: &str) -> Option<Self>;
    fn emit(&self) -> String;
}

impl Field for Length {
    fn parse(s: &str) -> Option<Self> {
        parse_length(s).map(Length)
    }
    fn emit(&self) -> String {
        format_length(self.0)
    }
}

impl Field for bool {
    fn parse(s: &str) -> Option<Self> {
        parse_bool(s)
    }
    fn emit(&self) -> String {
        fmt_bool(*self).to_string()
    }
}

impl Field for i64 {
    fn parse(s: &str) -> Option<Self> {
        s.trim().parse().ok()
    }
    fn emit(&self) -> String {
        self.to_string()
    }
}

impl Field for f64 {
    fn parse(s: &str) -> Option<Self> {
        s.split_whitespace().next()?.parse().ok()
    }
    fn emit(&self) -> String {
        let s = format!("{self:.6}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

impl Field for String {
    fn parse(s: &str) -> Option<Self> {
        Some(s.to_string())
    }
    fn emit(&self) -> String {
        self.clone()
    }
}

fn read<T: Field>(r: &Rule, key: &str) -> Option<T> {
    r.get(key).and_then(T::parse)
}

fn write<T: Field>(r: &mut Rule, key: &str, v: &Option<T>) {
    if let Some(v) = v
        && read::<T>(r, key).as_ref() != Some(v)
    {
        r.set(key, v.emit());
    }
}

macro_rules! str_enum {
    ($(#[$m:meta])* $name:ident { $($v:ident = $s:literal),* $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub enum $name { $($v,)* Other(String) }

        impl Field for $name {
            fn parse(s: &str) -> Option<Self> {
                let t = s.trim();
                $(if t.eq_ignore_ascii_case($s) { return Some($name::$v); })*
                Some($name::Other(t.to_string()))
            }
            fn emit(&self) -> String {
                match self { $($name::$v => $s.to_string(),)* $name::Other(s) => s.clone() }
            }
        }
    };
}

str_enum!(
    /// Which net relationship a clearance applies to.
    NetScope { DifferentNets = "DifferentNets", SameNet = "SameNet", AnyNet = "AnyNet" }
);
str_enum!(
    /// Which layer relationship a clearance applies to.
    LayerKind { SameLayer = "SameLayer", AdjacentLayers = "AdjacentLayers" }
);
str_enum!(
    /// Plane and polygon connect style.
    ConnectStyle { Relief = "Relief", Direct = "Direct", NoConnect = "NoConnect" }
);
str_enum!(
    /// Routing corner style.
    CornerStyle { Deg45 = "45-Degree", Deg90 = "90-Degree", Rounded = "Rounded" }
);
str_enum!(
    /// Via style for RoutingVias.
    ViaStyle { ThroughHole = "Through Hole", BlindBuriedAdjacent = "Blind Buried [Adjacent Layer]", BlindBuriedAny = "Blind Buried [Any Layer Pair]" }
);
str_enum!(
    /// Net topology.
    Topology {
        Shortest = "Shortest",
        Horizontal = "Horizontal",
        Vertical = "Vertical",
        DaisySimple = "Daisy-Simple",
        DaisyMidDriven = "Daisy-MidDriven",
        DaisyBalanced = "Daisy-Balanced",
        Starburst = "Starburst",
    }
);

macro_rules! values {
    ($(#[$m:meta])* $name:ident { $($f:ident : $t:ty = $key:literal),* $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq, Default)]
        pub struct $name { $(#[doc = concat!("`", $key, "`")] pub $f: Option<$t>,)* }

        impl $name {
            /// Each key with the name of its value's type.
            const KEYS: &[(&str, &str)] = &[$(($key, stringify!($t))),*];

            pub fn read(r: &Rule) -> Self {
                $name { $($f: read(r, $key),)* }
            }
            /// [`read`](Self::read), where a value whose key has `own` before it goes first.
            pub fn read_own(r: &Rule, own: &str) -> Self {
                $name { $($f: read(r, &format!("{own}{}", $key)).or_else(|| read(r, $key)),)* }
            }
            pub fn write(&self, r: &mut Rule) {
                $(write(r, $key, &self.$f);)*
            }
        }
    };
}

values!(
    /// Clearance. `OBJECTCLEARANCES` is the gap by object types, as text:
    /// `ClearanceObj_THPad-ClearanceObj_Poly:118504;...` in 1/10000 mil. Types it leaves out get
    /// `GAP`; [`Clearances`](crate::Clearances) reads both.
    Clearance {
        gap: Length = "GAP",
        generic_clearance: Length = "GENERICCLEARANCE",
        object_clearances: String = "OBJECTCLEARANCES",
        net_scope: NetScope = "NETSCOPE",
        layer_kind: LayerKind = "LAYERKIND",
        ignore_pad_to_pad_in_footprint: bool = "IGNOREPADTOPADCLEARANCEINFOOTPRINT",
    }
);
values!(ShortCircuit { allowed: bool = "ALLOWED" });
values!(
    /// Modified Polygon (keys unverified).
    ModifiedPolygon { allow_shelved: bool = "ALLOWSHELVED", allow_modified: bool = "ALLOWMODIFIED" }
);
values!(
    WidthLimits {
        min: Length = "MINLIMIT",
        max: Length = "MAXLIMIT",
        preferred: Length = "PREFEREDWIDTH",
        min_impedance: f64 = "MINIMP",
        max_impedance: f64 = "MAXIMP",
        preferred_impedance: f64 = "FAVIMP",
    }
);
values!(RoutingTopology { topology: Topology = "TOPOLOGY" });
values!(RoutingPriority { priority: i64 = "ROUTINGPRIORITY" });
values!(RoutingCorners { style: CornerStyle = "CORNERSTYLE", min_setback: Length = "MINSETBACK", max_setback: Length = "MAXSETBACK" });
values!(
    RoutingVias {
        style: ViaStyle = "VIASTYLE",
        width: Length = "WIDTH",
        min_width: Length = "MINWIDTH",
        max_width: Length = "MAXWIDTH",
        hole: Length = "HOLEWIDTH",
        min_hole: Length = "MINHOLEWIDTH",
        max_hole: Length = "MAXHOLEWIDTH",
    }
);
values!(
    FanoutControl {
        style: String = "FANOUTSTYLE",
        direction: String = "FANOUTDIRECTION",
        bga_direction: String = "BGADIR",
        bga_via_mode: String = "BGAVIAMODE",
        via_grid: Length = "VIAGRID",
    }
);
values!(
    DiffPairGaps {
        min_gap: Length = "MINLIMIT",
        max_gap: Length = "MAXLIMIT",
        preferred_gap: Length = "MOSTFREQGAP",
        max_uncoupled_length: Length = "MAXUNCOUPLEDLENGTH",
    }
);
values!(
    /// SMD To Corner / SMD To Plane (key unverified).
    SmdDistance { distance: Length = "DISTANCE" }
);
values!(
    /// SMD Neck-Down (key unverified).
    SmdNeckDown { percent: f64 = "PERCENT" }
);
values!(Expansion { expansion: Length = "EXPANSION" });
values!(
    PlaneConnect {
        style: ConnectStyle = "PLANECONNECTSTYLE",
        expansion: Length = "RELIEFEXPANSION",
        entries: i64 = "RELIEFENTRIES",
        conductor_width: Length = "RELIEFCONDUCTORWIDTH",
        air_gap: Length = "RELIEFAIRGAP",
    }
);

/// What joins a plane or a polygon. Newer Altium files give its connect rule values for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Joins {
    /// A pad with a hole. Only those reach an internal plane.
    Pad,
    SmdPad,
    Via,
}

impl PlaneConnect {
    /// What goes before the keys of the values for pads, and of those for vias.
    pub const APART: &[&str] = &["PAD.", "VIA."];

    /// The values of `r` for `what`: its own where the rule has them, else those for all.
    pub fn of(r: &Rule, what: Joins) -> Self {
        Self::read_own(r, Self::APART[usize::from(what == Joins::Via)])
    }
}
values!(PlaneClearance { clearance: Length = "CLEARANCE" });
values!(
    PolygonConnect {
        style: ConnectStyle = "CONNECTSTYLE",
        conductor_width: Length = "RELIEFCONDUCTORWIDTH",
        entries: i64 = "RELIEFENTRIES",
        angle: f64 = "POLYGONRELIEFANGLE",
        air_gap: Length = "AIRGAPWIDTH",
        // Ours: the check asks for this many spokes, where the pour makes `entries`.
        min_entries: i64 = "MINIMUMENTRIES",
        // Ours: it holds even where the pour itself says how pads join. What it leaves out is as
        // the pour says.
        over_pour: bool = "OVERPOUR",
    }
);

impl PolygonConnect {
    /// What goes before the keys of the values for each of [`Joins`], in its order.
    pub const APART: &[&str] = &["THPAD.", "SMDPAD.", "VIA."];

    /// The values of `r` for `what`: its own where the rule has them, else those for all.
    pub fn of(r: &Rule, what: Joins) -> Self {
        Self::read_own(r, Self::APART[what as usize])
    }
}
values!(
    Testpoint {
        side: String = "SIDE",
        under_component: bool = "TESTPOINTUNDERCOMPONENT",
        min_size: Length = "MINSIZE",
        max_size: Length = "MAXSIZE",
        preferred_size: Length = "PREFEREDSIZE",
        min_hole: Length = "MINHOLESIZE",
        max_hole: Length = "MAXHOLESIZE",
        preferred_hole: Length = "PREFEREDHOLESIZE",
        grid: Length = "TESTPOINTGRID",
        use_grid: bool = "USEGRID",
        grid_tolerance: Length = "GRIDTOLERANCE",
        allow_top: bool = "ALLOWSIDETOP",
        allow_bottom: bool = "ALLOWSIDEBOTTOM",
    }
);
values!(TestPointUsage { valid: String = "VALID", allow_multiple: bool = "ALLOWMULTIPLE" });
values!(
    /// Minimum Annular Ring (key unverified).
    MinimumAnnularRing { minimum: Length = "MINIMUMRING" }
);
values!(
    /// Acute Angle in degrees (key unverified).
    AcuteAngle { minimum: f64 = "MINIMUM" }
);
values!(
    HoleSize {
        absolute: bool = "ABSOLUTEVALUES",
        min: Length = "MINLIMIT",
        max: Length = "MAXLIMIT",
        min_percent: f64 = "MINPERCENT",
        max_percent: f64 = "MAXPERCENT",
    }
);
values!(LayerPairs { enforce: bool = "ENFORCE" });
values!(HoleToHoleClearance { gap: Length = "GAP", allow_stacked_microvias: bool = "ALLOWSTACKEDMICROVIAS" });
values!(MinimumSolderMaskSliver { minimum: Length = "MINSOLDERMASKWIDTH" });
values!(SilkToSolderMaskClearance { gap: Length = "MINSILKSCREENTOMASKGAP", to_exposed_copper: bool = "CLEARANCETOEXPOSEDCOPPER" });
values!(SilkToSilkClearance { gap: Length = "SILKTOSILKCLEARANCE" });
values!(NetAntennae { tolerance: Length = "NETANTENNAETOLERANCE" });
values!(
    /// Board outline / silk to board region clearance (key unverified).
    OutlineClearance { gap: Length = "GAP" }
);
values!(
    /// Parallel Segment (keys unverified).
    ParallelSegment { layer_checking: String = "LAYERCHECKING", gap: Length = "PARALLELGAP", limit: Length = "PARALLELLIMIT" }
);
values!(
    /// Length (keys unverified).
    LengthLimits { min: Length = "MINLIMIT", max: Length = "MAXLIMIT" }
);
values!(
    /// Matched Lengths (keys read from Rules6 records). With `use_delay` the nets are compared by the time a signal
    /// takes along them, `delay_tolerance` is in picoseconds and `tolerance` is a leftover. `within_pair` checks each differential pair's two nets
    /// against each other (intra-pair skew) instead of every net in scope against the longest.
    MatchedLengths { tolerance: Length = "TOLERANCE", within_pair: bool = "CHECKNETSINDIFFPAIR", use_delay: bool = "USEDELAYUNITS", delay_tolerance: f64 = "DELAYTOLERANCE" }
);
values!(
    /// Daisy Chain Stub Length (key unverified).
    StubLength { limit: Length = "LIMIT" }
);
values!(
    /// Vias Under SMD (key unverified).
    ViasUnderSmd { allowed: bool = "ALLOWED" }
);
values!(
    /// Maximum Via Count (key unverified).
    MaximumViaCount { limit: i64 = "LIMIT" }
);
values!(
    ComponentClearance {
        gap: Length = "GAP",
        vertical_gap: Length = "VERTICALGAP",
        check_mode: String = "COLLISIONCHECKMODE",
        show_distances: bool = "SHOWDISTANCES",
        // Ours: FALSE compares courtyards as they are drawn, and neither 3D bodies nor parts without one.
        bodies: bool = "CHECKBODIES",
    }
);
values!(Height { min: Length = "MINHEIGHT", max: Length = "MAXHEIGHT", preferred: Length = "PREFHEIGHT" });

/// Per layer widths: keys `{LAYER}_MINWIDTH`, `{LAYER}_PREFWIDTH`, `{LAYER}_MAXWIDTH`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LayerWidths {
    pub min: Option<Length>,
    pub preferred: Option<Length>,
    pub max: Option<Length>,
}

/// Layer prefix (as written, e.g. `TOPLAYER`) to its widths, in file order.
pub type LayerWidthMap = Vec<(String, LayerWidths)>;

fn read_layer_widths(r: &Rule) -> LayerWidthMap {
    let mut out: LayerWidthMap = Vec::new();
    for (k, v) in r.props() {
        let (layer, which) = if let Some(l) = k.strip_suffix("_MINWIDTH") {
            (l, 0)
        } else if let Some(l) = k.strip_suffix("_PREFWIDTH") {
            (l, 1)
        } else if let Some(l) = k.strip_suffix("_MAXWIDTH") {
            (l, 2)
        } else {
            continue;
        };
        let idx = match out.iter().position(|(l, _)| l == layer) {
            Some(i) => i,
            None => {
                out.push((layer.to_string(), LayerWidths::default()));
                out.len() - 1
            }
        };
        let val = parse_length(v).map(Length);
        let w = &mut out[idx].1;
        match which {
            0 => w.min = val,
            1 => w.preferred = val,
            _ => w.max = val,
        }
    }
    out
}

fn write_layer_widths(r: &mut Rule, layers: &LayerWidthMap) {
    for (layer, w) in layers {
        write(r, &format!("{layer}_MINWIDTH"), &w.min);
        write(r, &format!("{layer}_PREFWIDTH"), &w.preferred);
        write(r, &format!("{layer}_MAXWIDTH"), &w.max);
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Width {
    pub limits: WidthLimits,
    pub layers: LayerWidthMap,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct DiffPairsRouting {
    pub gaps: DiffPairGaps,
    pub layers: LayerWidthMap,
}

/// RoutingLayers: `{LAYER NAME}_V5 = TRUE/FALSE`, in file order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RoutingLayers {
    pub layers: Vec<(String, bool)>,
}

/// Typed values of a rule, by kind. `Raw` is used for kinds without typed fields
/// (UnRoutedNet, UnConnectedPin, Creepage, SMDEntry, MaxViaStubLength, ReturnPath,
/// RoomDefinition, ComponentOrientations, PermittedLayers, NetsToIgnore, signal integrity,
/// unknown kinds); their properties are still available through [`Rule::get`].
#[derive(Debug, Clone, PartialEq)]
pub enum RuleValues {
    Clearance(Clearance),
    ShortCircuit(ShortCircuit),
    ModifiedPolygon(ModifiedPolygon),
    Width(Width),
    RoutingTopology(RoutingTopology),
    RoutingPriority(RoutingPriority),
    RoutingLayers(RoutingLayers),
    RoutingCorners(RoutingCorners),
    RoutingVias(RoutingVias),
    FanoutControl(FanoutControl),
    DiffPairsRouting(DiffPairsRouting),
    SmdToCorner(SmdDistance),
    SmdToPlane(SmdDistance),
    SmdNeckDown(SmdNeckDown),
    SolderMaskExpansion(Expansion),
    PasteMaskExpansion(Expansion),
    PlaneConnect(PlaneConnect),
    PlaneClearance(PlaneClearance),
    PolygonConnect(PolygonConnect),
    Testpoint(Testpoint),
    TestPointUsage(TestPointUsage),
    MinimumAnnularRing(MinimumAnnularRing),
    AcuteAngle(AcuteAngle),
    HoleSize(HoleSize),
    LayerPairs(LayerPairs),
    HoleToHoleClearance(HoleToHoleClearance),
    MinimumSolderMaskSliver(MinimumSolderMaskSliver),
    SilkToSolderMaskClearance(SilkToSolderMaskClearance),
    SilkToSilkClearance(SilkToSilkClearance),
    NetAntennae(NetAntennae),
    OutlineClearance(OutlineClearance),
    ParallelSegment(ParallelSegment),
    Length(LengthLimits),
    MatchedLengths(MatchedLengths),
    DaisyChainStubLength(StubLength),
    ViasUnderSmd(ViasUnderSmd),
    MaximumViaCount(MaximumViaCount),
    ComponentClearance(ComponentClearance),
    Height(Height),
    Raw,
}

impl RuleValues {
    /// The keys a kind of rule has typed values for, each with whether it is a length. Empty for
    /// kinds without typed values. Per layer keys (`{LAYER}_MINWIDTH`, `{LAYER}_V5`) are not listed.
    pub fn keys(kind: &crate::kind::RuleKind) -> Vec<(&'static str, bool)> {
        use crate::kind::RuleKind as K;
        let list: &[(&str, &str)] = match kind {
            K::Clearance => Clearance::KEYS,
            K::ShortCircuit => ShortCircuit::KEYS,
            K::ModifiedPolygon => ModifiedPolygon::KEYS,
            K::Width => WidthLimits::KEYS,
            K::RoutingTopology => RoutingTopology::KEYS,
            K::RoutingPriority => RoutingPriority::KEYS,
            K::RoutingCorners => RoutingCorners::KEYS,
            K::RoutingVias => RoutingVias::KEYS,
            K::FanoutControl => FanoutControl::KEYS,
            K::DiffPairsRouting => DiffPairGaps::KEYS,
            K::SmdToCorner | K::SmdToPlane => SmdDistance::KEYS,
            K::SmdNeckDown => SmdNeckDown::KEYS,
            K::SolderMaskExpansion | K::PasteMaskExpansion => Expansion::KEYS,
            K::PlaneConnect => PlaneConnect::KEYS,
            K::PlaneClearance => PlaneClearance::KEYS,
            K::PolygonConnect => PolygonConnect::KEYS,
            K::FabricationTestpoint | K::AssemblyTestpoint => Testpoint::KEYS,
            K::FabricationTestPointUsage | K::AssemblyTestPointUsage => TestPointUsage::KEYS,
            K::MinimumAnnularRing => MinimumAnnularRing::KEYS,
            K::AcuteAngle => AcuteAngle::KEYS,
            K::HoleSize => HoleSize::KEYS,
            K::LayerPairs => LayerPairs::KEYS,
            K::HoleToHoleClearance => HoleToHoleClearance::KEYS,
            K::MinimumSolderMaskSliver => MinimumSolderMaskSliver::KEYS,
            K::SilkToSolderMaskClearance => SilkToSolderMaskClearance::KEYS,
            K::SilkToSilkClearance => SilkToSilkClearance::KEYS,
            K::NetAntennae => NetAntennae::KEYS,
            K::SilkToBoardRegionClearance | K::BoardOutlineClearance => OutlineClearance::KEYS,
            K::ParallelSegment => ParallelSegment::KEYS,
            K::Length => LengthLimits::KEYS,
            K::MatchedLengths => MatchedLengths::KEYS,
            K::DaisyChainStubLength => StubLength::KEYS,
            K::ViasUnderSmd => ViasUnderSmd::KEYS,
            K::MaximumViaCount => MaximumViaCount::KEYS,
            K::ComponentClearance => ComponentClearance::KEYS,
            K::Height => Height::KEYS,
            _ => &[],
        };
        list.iter().map(|&(k, t)| (k, t == "Length")).collect()
    }

    pub fn read(r: &Rule) -> RuleValues {
        use crate::kind::RuleKind as K;
        match r.kind() {
            K::Clearance => RuleValues::Clearance(Clearance::read(r)),
            K::ShortCircuit => RuleValues::ShortCircuit(ShortCircuit::read(r)),
            K::ModifiedPolygon => RuleValues::ModifiedPolygon(ModifiedPolygon::read(r)),
            K::Width => RuleValues::Width(Width { limits: WidthLimits::read(r), layers: read_layer_widths(r) }),
            K::RoutingTopology => RuleValues::RoutingTopology(RoutingTopology::read(r)),
            K::RoutingPriority => RuleValues::RoutingPriority(RoutingPriority::read(r)),
            K::RoutingLayers => RuleValues::RoutingLayers(RoutingLayers {
                layers: r
                    .props()
                    .iter()
                    .filter_map(|(k, v)| Some((k.strip_suffix("_V5")?.to_string(), parse_bool(v)?)))
                    .collect(),
            }),
            K::RoutingCorners => RuleValues::RoutingCorners(RoutingCorners::read(r)),
            K::RoutingVias => RuleValues::RoutingVias(RoutingVias::read(r)),
            K::FanoutControl => RuleValues::FanoutControl(FanoutControl::read(r)),
            K::DiffPairsRouting => RuleValues::DiffPairsRouting(DiffPairsRouting { gaps: DiffPairGaps::read(r), layers: read_layer_widths(r) }),
            K::SmdToCorner => RuleValues::SmdToCorner(SmdDistance::read(r)),
            K::SmdToPlane => RuleValues::SmdToPlane(SmdDistance::read(r)),
            K::SmdNeckDown => RuleValues::SmdNeckDown(SmdNeckDown::read(r)),
            K::SolderMaskExpansion => RuleValues::SolderMaskExpansion(Expansion::read(r)),
            K::PasteMaskExpansion => RuleValues::PasteMaskExpansion(Expansion::read(r)),
            K::PlaneConnect => RuleValues::PlaneConnect(PlaneConnect::read(r)),
            K::PlaneClearance => RuleValues::PlaneClearance(PlaneClearance::read(r)),
            K::PolygonConnect => RuleValues::PolygonConnect(PolygonConnect::read(r)),
            K::FabricationTestpoint | K::AssemblyTestpoint => RuleValues::Testpoint(Testpoint::read(r)),
            K::FabricationTestPointUsage | K::AssemblyTestPointUsage => RuleValues::TestPointUsage(TestPointUsage::read(r)),
            K::MinimumAnnularRing => RuleValues::MinimumAnnularRing(MinimumAnnularRing::read(r)),
            K::AcuteAngle => RuleValues::AcuteAngle(AcuteAngle::read(r)),
            K::HoleSize => RuleValues::HoleSize(HoleSize::read(r)),
            K::LayerPairs => RuleValues::LayerPairs(LayerPairs::read(r)),
            K::HoleToHoleClearance => RuleValues::HoleToHoleClearance(HoleToHoleClearance::read(r)),
            K::MinimumSolderMaskSliver => RuleValues::MinimumSolderMaskSliver(MinimumSolderMaskSliver::read(r)),
            K::SilkToSolderMaskClearance => RuleValues::SilkToSolderMaskClearance(SilkToSolderMaskClearance::read(r)),
            K::SilkToSilkClearance => RuleValues::SilkToSilkClearance(SilkToSilkClearance::read(r)),
            K::NetAntennae => RuleValues::NetAntennae(NetAntennae::read(r)),
            K::SilkToBoardRegionClearance | K::BoardOutlineClearance => RuleValues::OutlineClearance(OutlineClearance::read(r)),
            K::ParallelSegment => RuleValues::ParallelSegment(ParallelSegment::read(r)),
            K::Length => RuleValues::Length(LengthLimits::read(r)),
            K::MatchedLengths => RuleValues::MatchedLengths(MatchedLengths::read(r)),
            K::DaisyChainStubLength => RuleValues::DaisyChainStubLength(StubLength::read(r)),
            K::ViasUnderSmd => RuleValues::ViasUnderSmd(ViasUnderSmd::read(r)),
            K::MaximumViaCount => RuleValues::MaximumViaCount(MaximumViaCount::read(r)),
            K::ComponentClearance => RuleValues::ComponentClearance(ComponentClearance::read(r)),
            K::Height => RuleValues::Height(Height::read(r)),
            _ => RuleValues::Raw,
        }
    }

    pub fn write(&self, r: &mut Rule) {
        match self {
            RuleValues::Clearance(v) => v.write(r),
            RuleValues::ShortCircuit(v) => v.write(r),
            RuleValues::ModifiedPolygon(v) => v.write(r),
            RuleValues::Width(v) => {
                v.limits.write(r);
                write_layer_widths(r, &v.layers);
            }
            RuleValues::RoutingTopology(v) => v.write(r),
            RuleValues::RoutingPriority(v) => v.write(r),
            RuleValues::RoutingLayers(v) => {
                for (layer, on) in &v.layers {
                    write(r, &format!("{layer}_V5"), &Some(*on));
                }
            }
            RuleValues::RoutingCorners(v) => v.write(r),
            RuleValues::RoutingVias(v) => v.write(r),
            RuleValues::FanoutControl(v) => v.write(r),
            RuleValues::DiffPairsRouting(v) => {
                v.gaps.write(r);
                write_layer_widths(r, &v.layers);
            }
            RuleValues::SmdToCorner(v) | RuleValues::SmdToPlane(v) => v.write(r),
            RuleValues::SmdNeckDown(v) => v.write(r),
            RuleValues::SolderMaskExpansion(v) | RuleValues::PasteMaskExpansion(v) => v.write(r),
            RuleValues::PlaneConnect(v) => v.write(r),
            RuleValues::PlaneClearance(v) => v.write(r),
            RuleValues::PolygonConnect(v) => v.write(r),
            RuleValues::Testpoint(v) => v.write(r),
            RuleValues::TestPointUsage(v) => v.write(r),
            RuleValues::MinimumAnnularRing(v) => v.write(r),
            RuleValues::AcuteAngle(v) => v.write(r),
            RuleValues::HoleSize(v) => v.write(r),
            RuleValues::LayerPairs(v) => v.write(r),
            RuleValues::HoleToHoleClearance(v) => v.write(r),
            RuleValues::MinimumSolderMaskSliver(v) => v.write(r),
            RuleValues::SilkToSolderMaskClearance(v) => v.write(r),
            RuleValues::SilkToSilkClearance(v) => v.write(r),
            RuleValues::NetAntennae(v) => v.write(r),
            RuleValues::OutlineClearance(v) => v.write(r),
            RuleValues::ParallelSegment(v) => v.write(r),
            RuleValues::Length(v) => v.write(r),
            RuleValues::MatchedLengths(v) => v.write(r),
            RuleValues::DaisyChainStubLength(v) => v.write(r),
            RuleValues::ViasUnderSmd(v) => v.write(r),
            RuleValues::MaximumViaCount(v) => v.write(r),
            RuleValues::ComponentClearance(v) => v.write(r),
            RuleValues::Height(v) => v.write(r),
            RuleValues::Raw => {}
        }
    }
}
