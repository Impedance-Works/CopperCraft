use coppercraft_rules::query::{Expr, Func};
use coppercraft_rules::values::*;
use coppercraft_rules::*;

#[derive(Default)]
struct Obj {
    kind: Option<ObjectKind>,
    net: Option<&'static str>,
    classes: Vec<String>,
    comp: Option<&'static str>,
    layer: Option<&'static str>,
    hole: bool,
    footprint: Option<&'static str>,
    pair: Option<&'static str>,
    hole_d: Option<f64>,
}

impl ObjectInfo for Obj {
    fn kind(&self) -> ObjectKind {
        self.kind.unwrap_or(ObjectKind::Track)
    }
    fn net(&self) -> Option<&str> {
        self.net
    }
    fn net_classes(&self) -> &[String] {
        &self.classes
    }
    fn component(&self) -> Option<&str> {
        self.comp
    }
    fn layer(&self) -> Option<&str> {
        self.layer
    }
    fn has_hole(&self) -> bool {
        self.hole
    }
    fn footprint(&self) -> Option<&str> {
        self.footprint
    }
    fn diff_pair(&self) -> Option<&str> {
        self.pair
    }
    fn number(&self, p: &str) -> Option<f64> {
        p.eq_ignore_ascii_case("HoleDiameter").then_some(self.hole_d?)
    }
    fn flag(&self, f: &str) -> Option<bool> {
        f.eq_ignore_ascii_case("IsBGA").then_some(self.footprint == Some("BGA64"))
    }
}

fn track(net: &'static str) -> Obj {
    Obj { kind: Some(ObjectKind::Track), net: Some(net), layer: Some("Top Layer"), ..Default::default() }
}

fn m(q: &str, o: &Obj) -> bool {
    let q = Query::parse(q).unwrap_or_else(|e| panic!("{q}: {e}"));
    q.matches(o)
}

#[test]
fn built_in_classes_match_through_property_comparisons_too() {
    let pad = Obj { kind: Some(ObjectKind::Pad), net: Some("GND"), comp: Some("U1"), ..Default::default() };
    let bare = Obj { kind: Some(ObjectKind::Track), ..Default::default() };
    for q in ["InNetClass('All Nets')", "NetClass = 'All Nets'", "NetClass Like 'all*'"] {
        assert!(m(q, &pad), "{q}");
    }
    for q in ["not InNetClass('All Nets')", "NetClass <> 'All Nets'", "NetClass <> 'all nets'"] {
        assert!(!m(q, &pad), "{q}");
    }
    for q in ["InComponentClass('All Components')", "ComponentClass = 'All Components'", "ComponentClass Like 'all*'"] {
        assert!(m(q, &pad), "{q}");
    }
    for q in ["not InComponentClass('All Components')", "ComponentClass <> 'All Components'"] {
        assert!(!m(q, &pad), "{q}");
    }
    assert!(!m("NetClass = 'All Nets'", &bare) && m("NetClass <> 'All Nets'", &bare));
    assert!(!m("ComponentClass = 'All Components'", &bare) && m("ComponentClass <> 'All Components'", &bare));
}

#[test]
fn board_wide_clearance_is_between_different_nets() {
    let mut same = clearance("Same", 1, "All", "All", 5);
    same.set("NETSCOPE", "SameNetOnly");
    let mut pair = clearance("Pair", 2, "All", "All", 4);
    pair.set("NETSCOPE", "SameDiffPairs");
    let rules = [same, pair, clearance("General", 3, "All", "All", 10)];
    let wide = board_wide(&rules, &RuleKind::Clearance).expect("a clearance for different nets");
    assert_eq!((wide.name(), wide.length("GAP")), ("General", Some(Length::mil(10))));
    assert!(board_wide(&rules[..2], &RuleKind::Clearance).is_none());
}

#[test]
fn query_parse_and_eval() {
    let gnd = track("GND");
    let pad = Obj {
        kind: Some(ObjectKind::Pad),
        net: Some("VCC"),
        comp: Some("U1"),
        layer: Some("MultiLayer"),
        hole: true,
        classes: vec!["Power".into()],
        footprint: Some("BGA64"),
        hole_d: Some(254_000.0),
        ..Default::default()
    };
    let smd = Obj { kind: Some(ObjectKind::Pad), layer: Some("Top Layer"), comp: Some("R1"), pair: Some("USB"), ..Default::default() };

    assert!(m("All", &gnd));
    assert!(m("", &gnd));
    assert!(m("InNet('GND')", &gnd));
    assert!(m("innet('gnd')", &gnd));
    assert!(!m("InNet('VCC')", &gnd));
    assert!(m("InNetClass('Power')", &pad));
    assert!(m("InComponent('U1') and IsPad", &pad));
    assert!(m("OnLayer('TopLayer')", &gnd));
    assert!(m("OnLayer('Top Layer') AND NOT IsVia", &gnd));
    assert!(m("IsThruPad", &pad) && !m("IsSMDPad", &pad));
    assert!(m("IsSMDPad", &smd) && !m("IsThruPad", &smd));
    assert!(m("(InNet('A') or InNet('GND')) and IsTrack", &gnd));
    assert!(m("not (InNet('A') || InNet('B'))", &gnd));
    assert!(m("IsTrack && !IsArc", &gnd));
    assert!(m("InNet('GND') xor IsVia", &gnd));
    assert!(m("Net = 'GND'", &gnd));
    assert!(m("Net <> 'VCC'", &gnd));
    assert!(m("Net Like 'G*'", &gnd));
    assert!(m("NetClass = 'power'", &pad));
    assert!(m("ObjectKind = 'Pad'", &pad));
    assert!(m("Layer = 'MultiLayer'", &pad));
    assert!(m("HoleDiameter >= 10mil", &pad));
    assert!(!m("HoleDiameter > 0.3mm", &pad));
    assert!(m("HasFootprint('BGA64')", &pad));
    assert!(m("InDifferentialPair('USB')", &smd));
    assert!(m("InDifferentialPair", &smd));
    assert!(m("Net('GND')", &gnd), "Protel-style shorthand");
    assert!(m("InNet('it''s')", &track("it's")));
    assert!(m("IsBGA", &pad), "unsupported function answered by ObjectInfo::flag");
    assert!(!m("IsBGA", &gnd));

    let q = Query::parse("InNet('GND') and FrobnicateNet('x')").unwrap();
    assert_eq!(q.warnings.len(), 1);
    assert!(!q.matches(&gnd));
    assert!(matches!(&q.expr, Expr::And(a, b) if matches!(**a, Expr::Call(Func::InNet, _)) && matches!(**b, Expr::Unsupported(_))));

    assert!(Query::parse("InNet('GND'").is_err());
    assert!(Query::parse("InNet('GND') and").is_err());
    let lenient = Query::parse_lenient("InNet('GND' and");
    assert!(!lenient.matches(&gnd));
    assert_eq!(lenient.warnings.len(), 1);
}

fn clearance(name: &str, prio: i64, s1: &str, s2: &str, gap: i64) -> Rule {
    let mut r = Rule::new(RuleKind::Clearance, name, prio);
    r.set_scope1(s1);
    r.set_scope2(s2);
    r.set_values(&RuleValues::Clearance(Clearance { gap: Some(Length::mil(gap)), ..Default::default() }));
    r
}

fn gap(r: Option<&Rule>) -> Option<Length> {
    match r?.values() {
        RuleValues::Clearance(c) => c.gap,
        _ => None,
    }
}

#[test]
fn priority_resolution() {
    let mut disabled = clearance("Off", 1, "All", "All", 1);
    disabled.set_enabled(false);
    let set = RuleSet {
        rules: vec![
            clearance("Generic", 4, "All", "All", 10),
            clearance("HV", 2, "InNet('HV')", "All", 40),
            clearance("GndVcc", 3, "InNet('GND')", "InNet('VCC')", 6),
            disabled,
        ],
    };
    let (gnd, vcc, hv, sig) = (track("GND"), track("VCC"), track("HV"), track("SIG"));
    assert_eq!(gap(applicable(&set.rules, &RuleKind::Clearance, &gnd, Some(&sig))), Some(Length::mil(10)));
    assert_eq!(gap(applicable(&set.rules, &RuleKind::Clearance, &gnd, Some(&vcc))), Some(Length::mil(6)));
    // Scope order does not matter for binary rules.
    assert_eq!(gap(applicable(&set.rules, &RuleKind::Clearance, &vcc, Some(&gnd))), Some(Length::mil(6)));
    assert_eq!(gap(applicable(&set.rules, &RuleKind::Clearance, &sig, Some(&hv))), Some(Length::mil(40)));
    // HV and Generic both match; HV wins on priority and both are listed.
    assert_eq!(of_kind(&set.rules, &RuleKind::Clearance).into_iter().filter(|r| r.applies(&hv, Some(&gnd))).count(), 2);
    assert!(applicable(&set.rules, &RuleKind::Width, &gnd, None).is_none());

    // Unary rules use scope 1 only.
    let mut w1 = Rule::new(RuleKind::Width, "PowerWidth", 1);
    w1.set_scope1("InNet('VCC')");
    let w2 = Rule::new(RuleKind::Width, "Width", 2);
    let set = RuleSet { rules: vec![w2, w1] };
    assert_eq!(applicable(&set.rules, &RuleKind::Width, &vcc, None).unwrap().name(), "PowerWidth");
    assert_eq!(applicable(&set.rules, &RuleKind::Width, &gnd, None).unwrap().name(), "Width");
}

const SAMPLE: &str = "|SELECTION=FALSE|LAYER=UNKNOWN|LOCKED=FALSE|POLYGONOUTLINE=FALSE|USERROUTED=TRUE|UNIONINDEX=0|RULEKIND=Clearance|NETSCOPE=DifferentNets|LAYERKIND=SameLayer|SCOPE1EXPRESSION=InNetClass('Mains')|SCOPE2EXPRESSION=All|NAME=Mains Clearance|ENABLED=TRUE|PRIORITY=1|COMMENT=Creepage per IEC 62368|UNIQUEID=ABCDEFGH|DEFINEDBYLOGICALDOCUMENT=FALSE|GAP=78.74mil|GENERICCLEARANCE=78.74mil|OBJECTCLEARANCES=|FUTUREKEY=keep me\r\n\
|SELECTION=FALSE|LAYER=UNKNOWN|RULEKIND=Width|NAME=Width|ENABLED=TRUE|PRIORITY=2|SCOPE1EXPRESSION=All|MINLIMIT=0.2mm|MAXLIMIT=1.0mm|PREFEREDWIDTH=0.25mm|TOPLAYER_MINWIDTH=0.2mm|TOPLAYER_PREFWIDTH=0.25mm|TOPLAYER_MAXWIDTH=1.0mm|\r\n\
|RULEKIND=SignalStimulus|NAME=Stim|ENABLED=FALSE|PRIORITY=1|SCOPE1EXPRESSION=All|STIMULUSKIND=Single Pulse\r\n\
\r\n\
|RULEKIND=RoutingLayers|NAME=RL|PRIORITY=1|SCOPE1EXPRESSION=All|TOP LAYER_V5=TRUE|BOTTOM LAYER_V5=FALSE";

#[test]
fn rul_round_trip() {
    let f = RulFile::parse(SAMPLE.as_bytes());
    assert_eq!(f.to_bytes(), SAMPLE.as_bytes());
    let rules: Vec<_> = f.rules().collect();
    assert_eq!(rules.len(), 4);
    assert_eq!(rules[0].kind(), RuleKind::Clearance);
    assert_eq!(rules[0].name(), "Mains Clearance");
    assert_eq!(rules[0].comment(), "Creepage per IEC 62368");
    assert_eq!(rules[0].unique_id(), "ABCDEFGH");
    assert_eq!(rules[0].scope1(), "InNetClass('Mains')");
    assert_eq!(rules[0].get("FUTUREKEY"), Some("keep me"));
    assert_eq!(gap(Some(rules[0])), Some(Length::nm(1_999_996)));
    assert_eq!(rules[2].kind(), RuleKind::SignalIntegrity(SiKind::SignalStimulus));
    assert!(!rules[2].enabled());
    match rules[1].values() {
        RuleValues::Width(w) => {
            assert_eq!(w.limits.min, Some(Length::mm(0.2)));
            assert_eq!(w.layers.len(), 1);
            assert_eq!(w.layers[0].1.max, Some(Length::mm(1.0)));
        }
        v => panic!("{v:?}"),
    }
    match rules[3].values() {
        RuleValues::RoutingLayers(l) => assert_eq!(l.layers, vec![("TOP LAYER".to_string(), true), ("BOTTOM LAYER".to_string(), false)]),
        v => panic!("{v:?}"),
    }

    // Writing back unchanged typed values changes nothing; a real change edits only that key.
    let mut f2 = f.clone();
    for r in f2.rules_mut() {
        let v = r.values();
        r.set_values(&v);
    }
    assert_eq!(f2.to_bytes(), SAMPLE.as_bytes());
    let r = f2.rules_mut().next().unwrap();
    let RuleValues::Clearance(mut c) = r.values() else { panic!() };
    c.gap = Some(Length::mil(100));
    r.set_values(&RuleValues::Clearance(c));
    let out = String::from_utf8(f2.to_bytes()).unwrap();
    assert_eq!(out, SAMPLE.replacen("GAP=78.74mil", "GAP=100mil", 1));

    // Non UTF-8 (ANSI) bytes survive.
    let mut ansi = b"|RULEKIND=Clearance|NAME=Caf".to_vec();
    ansi.extend_from_slice(&[0xE9, b'\r', b'\n']);
    assert_eq!(RulFile::parse(&ansi).to_bytes(), ansi);
}

#[test]
fn rule_set_to_rul_and_back() {
    let set = RuleSet::altium_defaults();
    let bytes = RulFile::from_rules(set.rules.clone()).to_bytes();
    let back = RuleSet { rules: RulFile::parse(&bytes).rules().cloned().collect() };
    assert_eq!(back, set);
    assert!(String::from_utf8(bytes).unwrap().starts_with("|SELECTION=FALSE|"));
}

/// The starter gap is the fab's, from the mask opening; Altium's own default measures to the copper.
#[test]
fn starter_silk_is_measured_from_the_mask_opening() {
    for (set, copper) in [(RuleSet::starter(), "FALSE"), (RuleSet::altium_defaults(), "TRUE")] {
        assert_eq!(of_kind(&set.rules, &RuleKind::SilkToSolderMaskClearance)[0].get("CLEARANCETOEXPOSEDCOPPER"), Some(copper));
    }
}

#[test]
fn defaults_sanity() {
    let set = RuleSet::altium_defaults();
    let one = |k: RuleKind| {
        let v = of_kind(&set.rules, &k);
        assert!(!v.is_empty(), "missing {k}");
        v[0].values()
    };
    let RuleValues::Clearance(c) = one(RuleKind::Clearance) else { panic!() };
    assert_eq!(c.gap, Some(Length::mil(10)));
    let RuleValues::Width(w) = one(RuleKind::Width) else { panic!() };
    assert_eq!((w.limits.min, w.limits.preferred, w.limits.max), (Some(Length::mil(10)), Some(Length::mil(10)), Some(Length::mil(10))));
    let RuleValues::RoutingVias(v) = one(RuleKind::RoutingVias) else { panic!() };
    assert_eq!((v.width, v.hole), (Some(Length::mil(50)), Some(Length::mil(28))));
    let RuleValues::HoleSize(h) = one(RuleKind::HoleSize) else { panic!() };
    assert_eq!((h.min, h.max), (Some(Length::mil(1)), Some(Length::mil(100))));
    let RuleValues::SolderMaskExpansion(e) = one(RuleKind::SolderMaskExpansion) else { panic!() };
    assert_eq!(e.expansion, Some(Length::mil(4)));
    let RuleValues::PasteMaskExpansion(e) = one(RuleKind::PasteMaskExpansion) else { panic!() };
    assert_eq!(e.expansion, Some(Length::ZERO));
    let RuleValues::PlaneConnect(p) = one(RuleKind::PlaneConnect) else { panic!() };
    assert_eq!(p.style, Some(ConnectStyle::Relief));
    assert_eq!(of_kind(&set.rules, &RuleKind::FanoutControl).len(), 5);
    assert_eq!(of_kind(&set.rules, &RuleKind::FanoutControl).last().unwrap().name(), "Fanout_Default");

    // Every rule is enabled, has a unique id, and the clearance applies to anything.
    let mut ids = std::collections::HashSet::new();
    for r in &set.rules {
        assert!(r.enabled());
        assert!(ids.insert(r.unique_id().to_string()), "duplicate id {}", r.unique_id());
        assert!(r.kind().rules6_code().is_some(), "{}", r.kind());
    }
    let (a, b) = (track("A"), track("B"));
    assert_eq!(applicable(&set.rules, &RuleKind::Clearance, &a, Some(&b)).unwrap().name(), "Clearance");
    // Only the fanout scopes use functions outside this crate (IsBGA and friends).
    let warnings: Vec<String> = set.rules.iter().flat_map(Rule::warnings).collect();
    assert!(warnings.iter().all(|w| w.contains("Fanout_")), "{warnings:?}");
}

#[test]
fn corpus_rules6_round_trip() {
    let files = coppercraft_altium::corpus_files(&["PcbDoc"]);
    if files.is_empty() {
        coppercraft_skips::skip("corpus_rules6_round_trip", "COPPERCRAFT_CORPUS");
        return;
    }
    let mut n = 0;
    for f in files {
        let doc = coppercraft_altium::pcb::PcbDoc::read(&f).unwrap();
        for rec in doc.rules() {
            let pairs = rec.pairs();
            let mut rule = Rule::from_props(&pairs);
            // Typed read then write is a no-op on real data.
            let v = rule.values();
            rule.set_values(&v);
            assert_eq!(rule.props(), pairs.as_slice(), "{}", rule.kind());
            assert!(!matches!(rule.kind(), RuleKind::Other(_)), "unknown kind {}", rule.kind());
            // The Rules6 prefix code agrees with the kind where known.
            let code = u16::from_le_bytes([rec.prefix()[0], rec.prefix()[1]]);
            if let Some(c) = rule.kind().rules6_code() {
                assert_eq!(c, code, "{}", rule.kind());
            }
            // Re-emitted record is byte identical.
            let back = coppercraft_altium::pcb::RuleRecord::from_pairs(rule.props());
            assert_eq!(back.body(), rec.body());
            // .RUL round trip of the same rule.
            let rul = RulFile::from_rules([rule.clone()]).to_bytes();
            assert_eq!(RulFile::parse(&rul).rules().next(), Some(&rule));
            n += 1;
        }
    }
    assert!(n > 0);
}

/// A PlaneConnect rule with values for pads and vias apart takes a value given for both in each,
/// or the change would do nothing.
#[test]
fn a_value_for_both_reaches_pads_and_vias_apart() {
    let mut r = Rule::new(RuleKind::PlaneConnect, "PlaneConnect", 1);
    r.set("PAD.PLANECONNECTSTYLE", "Relief");
    r.set("VIA.PLANECONNECTSTYLE", "Direct");
    r.set_everywhere("PLANECONNECTSTYLE", "NoConnect");
    for k in ["PLANECONNECTSTYLE", "PAD.PLANECONNECTSTYLE", "VIA.PLANECONNECTSTYLE"] {
        assert_eq!(r.get(k), Some("NoConnect"), "{k}");
    }
    let mut r = Rule::new(RuleKind::PolygonConnect, "PolygonConnect", 1);
    r.set("SMDPAD.AIRGAPWIDTH", "8mil");
    r.set_everywhere("AIRGAPWIDTH", "12mil");
    assert_eq!((r.get("SMDPAD.AIRGAPWIDTH"), r.get("VIA.AIRGAPWIDTH")), (Some("12mil"), None));
    let mut old = Rule::new(RuleKind::PlaneConnect, "Old", 1);
    old.set_everywhere("PLANECONNECTSTYLE", "Direct");
    assert!(old.get("VIA.PLANECONNECTSTYLE").is_none(), "a rule with one value for both keeps one");
}

/// Every value of a connect rule can be given for pads and vias apart, and goes before the one for
/// all. What it does not give apart is the one for all.
#[test]
fn every_connect_value_is_read_for_its_own_object() {
    use coppercraft_rules::values::{ConnectStyle, Joins, PlaneConnect, PolygonConnect};
    let mil = |v: f64| Some(Length((v * 25_400.0) as i64));
    let all = [Joins::Pad, Joins::SmdPad, Joins::Via];
    let set = |r: &mut Rule, own: &str, style: &str, gap: &str, n: f64| {
        for (k, v) in [(style, "Direct".to_string()), ("RELIEFCONDUCTORWIDTH", format!("{n}mil")), ("RELIEFENTRIES", "2".into()), (gap, format!("{}mil", n + 1.0)), ("RELIEFEXPANSION", format!("{}mil", n + 2.0)), ("POLYGONRELIEFANGLE", "45 Angle".into())] {
            r.set(&format!("{own}{k}"), v);
        }
    };
    let mut plane = Rule::new(RuleKind::PlaneConnect, "Plane", 1);
    let mut polygon = Rule::new(RuleKind::PolygonConnect, "Polygon", 1);
    for (own, n) in [("", 10.0), ("PAD.", 20.0), ("VIA.", 40.0)] {
        set(&mut plane, own, "PLANECONNECTSTYLE", "RELIEFAIRGAP", n);
    }
    for (own, n) in [("", 10.0), ("THPAD.", 20.0), ("SMDPAD.", 30.0), ("VIA.", 40.0)] {
        set(&mut polygon, own, "CONNECTSTYLE", "AIRGAPWIDTH", n);
    }
    for (what, n) in all.into_iter().zip([20.0, 30.0, 40.0]) {
        let p = PolygonConnect::of(&polygon, what);
        assert_eq!((p.style, p.conductor_width, p.entries, p.air_gap), (Some(ConnectStyle::Direct), mil(n), Some(2), mil(n + 1.0)), "{what:?}");
        // An SMD pad does not reach a plane.
        let n = if what == Joins::SmdPad { 20.0 } else { n };
        let p = PlaneConnect::of(&plane, what);
        assert_eq!((p.style, p.conductor_width, p.entries, p.air_gap, p.expansion), (Some(ConnectStyle::Direct), mil(n), Some(2), mil(n + 1.0), mil(n + 2.0)), "{what:?}");
    }
    polygon.remove("VIA.AIRGAPWIDTH");
    let p = PolygonConnect::of(&polygon, Joins::Via);
    assert_eq!((p.conductor_width, p.air_gap), (mil(40.0), mil(11.0)));
}
