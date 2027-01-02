//! Tests of sheets used more than once: channels and repeats.

use super::*;

/// Child: port SIG - R2.1, R2.2 - label MID. `tops` are the symbols on Top, one per 2000 mil.
fn repeated(tops: &[(&str, &[&str])]) -> Project {
    let mut p = two_sheets();
    let mut top = named("Top");
    for (i, (name, entries)) in tops.iter().enumerate() {
        let y = 20000.0 - 2000.0 * i as f64;
        symbol(&mut top, "Child", (1600.0, y), entries);
        if let Kind::SheetSymbol(ss) = &mut top.items.last_mut().unwrap().kind {
            ss.name = (*name).into();
        }
    }
    let child = &mut *p.sheets[1];
    wire(child, &[(1200.0, 1000.0), (1400.0, 1000.0)]);
    label(child, "MID", (1400.0, 1000.0));
    p.sheets[0] = top.into();
    p
}
fn parts(p: &Project) -> Vec<String> {
    let d = channels::expand(p);
    let mut v: Vec<String> = d.project.sch_components().map(|(_, c)| c.designator.clone()).collect();
    v.sort();
    v
}

#[test]
fn a_sheet_used_once_compiles_as_drawn() {
    let p = two_sheets();
    let d = channels::expand(&p);
    assert!(matches!(d.project, std::borrow::Cow::Borrowed(_)) && !d.repeated() && d.issues.is_empty());
    let n = netlist(&p);
    assert_eq!(n.net_of("R1", "2"), n.net_of("R2", "1"));
    // Repeat(X, 3, 3) is one channel, and one use keeps the plain name.
    assert_eq!(parts(&repeated(&[("Repeat(Ch, 3, 3)", &[])])), ["R2"]);
}

#[test]
fn two_symbols_for_one_sheet_are_two_channels() {
    let mut p = repeated(&[("A", &["SIG"]), ("B", &["SIG"])]);
    assert_eq!(parts(&p), ["R2.1", "R2.2"]);
    let n = netlist(&p);
    assert_ne!(n.net_of("R2.1", "1"), n.net_of("R2.2", "1"), "{:?}", n.nets);
    assert_eq!((n.net_of("R2.1", "2"), n.net_of("R2.2", "2")), (Some("MID.1"), Some("MID.2")));
    // The drawn part stands for its first channel; the drawn label is on a net in each.
    assert_eq!(n.net_of("R2", "2"), Some("MID.1"));
    let label = p.sheets[1].items.last().unwrap().id;
    assert_eq!(n.nets_at(1, label).collect::<Vec<_>>(), ["MID.1", "MID.2"]);
    assert_eq!(channels::names(&p, "R2"), ["R2.1", "R2.2"]);
    // One wire to both entries joins the channels, on purpose.
    wire(&mut p.sheets[0], &[(1600.0, 19800.0), (1600.0, 17800.0)]);
    let n = netlist(&p);
    assert_eq!(n.net_of("R2.1", "1"), n.net_of("R2.2", "1"));
    // A power port is shared under every scope; a global label too when labels are global.
    power(&mut p.sheets[1], "GND", (800.0, 1000.0));
    assert_eq!(netlist(&p).net_of("R2.1", "1"), Some("GND"));
    p.params.push(coppercraft_model::Param { name: SCOPE_PARAM.into(), value: "Global".into() });
    let n = netlist(&p);
    assert_eq!((n.net_of("R2.1", "2"), n.net_of("R2.2", "2")), (Some("MID"), Some("MID")));
}

#[test]
fn channels_take_the_names_of_the_projects_format() {
    let mut p = repeated(&[("A", &["SIG"]), ("B", &["SIG"])]);
    let format = |p: &mut Project, f: &str| {
        p.params.retain(|q| q.name != channel_names::FORMAT_PARAM);
        p.params.push(coppercraft_model::Param { name: channel_names::FORMAT_PARAM.into(), value: f.into() });
    };
    format(&mut p, "$Component$ChannelAlpha");
    assert_eq!(parts(&p), ["R2A", "R2B"]);
    assert_eq!(channels::names(&p, "R2"), ["R2A", "R2B"]);
    assert_eq!(channels::expand(&p).drawn_names(), [("R2A", "R2"), ("R2B", "R2")].map(|(a, b)| (a.to_string(), b.to_string())).into());
    // Nets keep CopperCraft's own names, and the drawn part still stands for its first channel.
    let n = netlist(&p);
    assert_eq!((n.net_of("R2A", "2"), n.net_of("R2B", "2"), n.net_of("R2", "2")), (Some("MID.1"), Some("MID.2"), Some("MID.1")));
    format(&mut p, "$Component_$ChannelPrefix$ChannelIndex");
    assert_eq!(parts(&p), ["R2_A1", "R2_B2"]);
    let mut p = repeated(&[("Repeat(Ch, 2, 3)", &["SIG"])]);
    format(&mut p, "$Component_$ChannelPrefix$ChannelIndex");
    assert_eq!(parts(&p), ["R2_Ch2", "R2_Ch3"]);
    // A room's name is not known, so such a format changes nothing.
    format(&mut p, "$Component_$RoomName");
    assert_eq!(parts(&p), ["R2.2", "R2.3"]);
}

/// The AFC v3 board: one copy is inside a sheet whose symbol comes first, and is channel A there.
#[test]
fn an_altium_channel_inside_an_earlier_symbol_comes_first() {
    let mut p = repeated(&[]);
    let mut mid = named("Mid");
    for y in [1000.0, 2000.0, 3000.0] {
        wire(&mut mid, &[(1000.0, y), (1200.0, y)]);
    }
    symbol(&mut mid, "Child", (1600.0, 4000.0), &[]);
    symbol(&mut p.sheets[0], "Mid", (1600.0, 4000.0), &[]);
    symbol(&mut p.sheets[0], "Child", (1600.0, 2000.0), &[]);
    p.sheets.push(mid.into());
    let at = |p: &Project| channels::expand(p).instances.iter().filter(|i| i.sheet == 1).map(|i| (i.name("R2"), i.path.clone())).collect::<BTreeMap<_, _>>();
    let want = |v: [(&str, &str); 2]| v.map(|(a, b)| (a.to_string(), b.to_string())).into();
    // CopperCraft's own numbers go by age, so a new copy never renumbers the others.
    assert_eq!(at(&p), want([("R2.1", "2"), ("R2.2", "1/4")]));
    p.params.push(coppercraft_model::Param { name: channel_names::FORMAT_PARAM.into(), value: "$Component$ChannelAlpha".into() });
    assert_eq!(at(&p), want([("R2A", "1/4"), ("R2B", "2")]));
}

#[test]
fn channels_keep_boolean_pair_parameters_and_suffix_pair_names() {
    let mut p = repeated(&[("A", &[]), ("B", &[])]);
    for value in ["True", "False", "CLK"] {
        push(&mut p.sheets[1], Kind::ParameterSet(coppercraft_model::sch::ParameterSet {
            at: pt(0, 0),
            angle: 0.0,
            name: String::new(),
            params: vec![coppercraft_model::Param { name: "DifferentialPair".into(), value: value.into() }],
            ..Default::default()
        }));
    }
    let d = channels::expand(&p);
    let mut values: Vec<String> = d.project.sheets.iter().flat_map(|s| &s.items).filter_map(|i| match &i.kind {
        Kind::ParameterSet(p) => coppercraft_model::param(&p.params, "DifferentialPair").map(str::to_string),
        _ => None,
    }).collect();
    values.sort();
    assert_eq!(values, ["CLK.1", "CLK.2", "False", "False", "True", "True"]);
}

#[test]
fn repeated_sheets_do_not_drop_the_same_warning_from_another_sheet() {
    for scope in [None, Some("KiCad")] {
        let mut p = repeated(&[("A", &[]), ("B", &[])]);
        if let Some(scope) = scope {
            p.params.push(coppercraft_model::Param { name: SCOPE_PARAM.into(), value: scope.into() });
        }
        for name in ["One", "Two"] {
            let mut s = named(name);
            push(&mut s, Kind::ParameterSet(coppercraft_model::sch::ParameterSet {
                at: pt(0, 0),
                angle: 0.0,
                name: String::new(),
                params: vec![coppercraft_model::Param { name: "ClassName".into(), value: "X".into() }],
                ..Default::default()
            }));
            p.sheets.push(s.into());
        }
        let n = netlist(&p);
        let w: Vec<_> = n.warnings.iter().filter(|w| w.contains("touches no net")).collect();
        assert_eq!(w.len(), 2, "{scope:?}: {:?}", n.warnings);
    }
}

#[test]
fn a_diff_pair_directive_on_a_bus_uses_every_channels_nets() {
    let mut p = repeated(&[("A", &[]), ("B", &[])]);
    {
        let child = &mut *p.sheets[1];
        push(child, Kind::Bus { points: vec![pt(mil(3000.0), mil(500.0)), pt(mil(3000.0), mil(2500.0))], style: Default::default() });
        for (i, (net, des)) in [("D0", "R3"), ("D1", "R4")].into_iter().enumerate() {
            let y = 1100.0 + 1000.0 * i as f64;
            place(child, "RES-0603", des, (4000.0, y), 0.0);
            push(child, Kind::BusEntry { a: pt(mil(3000.0), mil(y - 100.0)), b: pt(mil(3100.0), mil(y)) });
            wire(child, &[(3100.0, y), (3800.0, y)]);
            label(child, net, (3300.0, y));
        }
        label(child, "D[0..1]", (3000.0, 2400.0));
        push(child, Kind::ParameterSet(coppercraft_model::sch::ParameterSet {
            at: pt(mil(3000.0), mil(1500.0)),
            angle: 0.0,
            name: "DIFFPAIR".into(),
            params: vec![],
            ..Default::default()
        }));
    }
    let nl = netlist(&p);
    let target = nl.net_of("R3.2", "1").expect("the second channel's part").to_string();
    assert_ne!(Some(target.as_str()), nl.net_of("R3.1", "1"));
    let mut rule = coppercraft_model::pcb::Rule::new(coppercraft_model::pcb::RuleKind::DiffPairsRouting, "r", 1);
    rule.set_scope1(&format!("InNet('{target}')"));
    rule.set("IMPEDANCEPROFILE", "90R");
    let board = coppercraft_model::pcb::Board {
        rules: vec![rule],
        impedance: vec![coppercraft_model::impedance::ImpedanceProfile { name: "90R".into(), differential: true, target: 90.0, ..Default::default() }],
        ..Default::default()
    };
    p.boards.push(board.into());
    let id = p.sheets[1].items.iter().find_map(|i| matches!(i.kind, Kind::ParameterSet(_)).then_some(i.id)).unwrap();
    assert_eq!(crate::directives::diff_pair_values(&p, &nl, 1).get(&id.0).map(String::as_str), Some("90Ω"), "{:?}", crate::directives::diff_pair_values(&p, &nl, 1));
    assert_eq!(crate::directives::diff_pair_value(&p, &nl, 1, id).as_deref(), Some("90Ω"));
}

#[test]
fn a_long_chain_reaches_its_bus_without_repeated_passes() {
    let n = 1000i64;
    let step = 2_540_000i64;
    let mut s = named("Chain");
    for i in 0..n {
        push(&mut s, Kind::Wire { points: vec![pt(i * step, 0), pt((i + 1) * step, 0)], style: Default::default() });
    }
    let end = n * step;
    push(&mut s, Kind::Bus { points: vec![pt(end, 0), pt(end, 1_000_000)], style: Default::default() });
    label(&mut s, "D[1..2]", (end as f64 / 25_400.0, 0.0));
    let started = std::time::Instant::now();
    assert_eq!(crate::bus_names::fan_bus(&s, pt(0, 0), "D").as_deref(), Some("D[1..2]"));
    assert!(started.elapsed() < std::time::Duration::from_secs(2), "took {:?}", started.elapsed());
}

#[test]
fn repeat_names_channels_by_its_range_and_fans_a_bus_out() {
    let mut p = repeated(&[("Repeat(Ch, 2, 4)", &["Repeat(SIG)"])]);
    assert_eq!(parts(&p), ["R2.2", "R2.3", "R2.4"]);
    // Entry at (1600, 19800), on a bus D[1..4]; R9 on D3.
    let top = &mut *p.sheets[0];
    push(top, Kind::Bus { points: vec![pt(mil(1000.0), mil(19800.0)), pt(mil(1600.0), mil(19800.0))], style: Default::default() });
    label(top, "D[1..4]", (1000.0, 19800.0));
    place(top, "RES-0603", "R9", (5000.0, 5000.0), 0.0);
    wire(top, &[(5200.0, 5000.0), (5400.0, 5000.0)]);
    label(top, "D3", (5400.0, 5000.0));
    let n = netlist(&p);
    assert_eq!(n.net_of("R9", "2"), n.net_of("R2.3", "1"), "{:?} {:?}", n.nets, n.warnings);
    assert!(n.net_of("R9", "2").is_some());
    assert_eq!((n.net_of("R2.2", "1"), n.net_of("R2.4", "1")), (Some("SIG.2"), Some("SIG.4")));
    assert_eq!(n.warnings, Vec::<String>::new());
    // A plain entry on a Repeat joins every channel.
    let p = repeated(&[("Repeat(Ch, 1, 2)", &["SIG"])]);
    let n = netlist(&p);
    assert_eq!(n.net_of("R2.1", "1"), n.net_of("R2.2", "1"));
    assert!(n.net_of("R2.1", "1").is_some());
}

#[test]
fn bad_repeats_say_what_is_wrong() {
    let why = |name: &str| {
        let d = channels::expand(&repeated(&[(name, &[])])).issues;
        d.first().map(|i| i.message.clone()).unwrap_or_default()
    };
    assert!(why("Repeat(Ch, 4, 1)").contains("the first channel 4 is after the last 1"), "{}", why("Repeat(Ch, 4, 1)"));
    assert!(why("Repeat(Ch, 1)").contains("needs a name, a first channel and a last"));
    assert!(why("Repeat(Ch, a, b)").contains("whole numbers"));
    assert!(why("Repeat(Ch, -1, 2)").contains("negative"));
    assert!(why("Repeat(Ch, 0, 9000000000000000000)").contains("more than"));
    let p = repeated(&[("Repeat(A, 1, 2)", &[]), ("Repeat(B, 2, 3)", &[])]);
    let d = channels::expand(&p);
    assert!(d.issues.len() == 1 && d.issues[0].message.contains("both make channel 2"), "{:?}", d.issues);
    assert_eq!(parts(&p), ["R2.1", "R2.2"]);
    // A plain symbol takes a number the Repeat leaves free.
    assert_eq!(parts(&repeated(&[("X", &[]), ("Repeat(A, 1, 2)", &[])])), ["R2.1", "R2.2", "R2.3"]);
}

#[test]
fn repeats_nest_and_loops_are_refused() {
    // Top has two Mid; Mid has two Child, whose part is R2.
    let mut p = repeated(&[("A", &[]), ("B", &[])]);
    let mut mid = named("Mid");
    place(&mut mid, "RES-0603", "R5", (9000.0, 9000.0), 0.0);
    symbol(&mut mid, "Child", (1600.0, 4000.0), &[]);
    symbol(&mut mid, "Child", (1600.0, 2000.0), &[]);
    let mut top = named("Top");
    symbol(&mut top, "Mid", (1600.0, 4000.0), &[]);
    symbol(&mut top, "Mid", (1600.0, 2000.0), &[]);
    p.sheets[0] = top.into();
    p.sheets.push(mid.into());
    assert_eq!(parts(&p), ["R2.1.1", "R2.1.2", "R2.2.1", "R2.2.2", "R5.1", "R5.2"]);
    let n = netlist(&p);
    assert_eq!(n.net_of("R2.2.1", "2"), Some("MID.2.1"), "{:?}", n.nets);
    // Child opens Mid again: the loop is cut and reported.
    symbol(&mut p.sheets[1], "Mid", (9000.0, 4000.0), &[]);
    let d = channels::expand(&p);
    assert!(d.issues.iter().any(|i| i.message.contains("would never end")), "{:?}", d.issues);
    // A sheet that opens itself.
    let mut p = two_sheets();
    symbol(&mut p.sheets[1], "Child", (9000.0, 4000.0), &[]);
    assert!(netlist(&p).warnings.iter().any(|w| w.contains("would never end")));
}

#[test]
fn links_stay_when_symbols_move_or_are_added() {
    let link = |p: &Project, name: &str| {
        let d = channels::expand(p);
        d.project.sch_components().find(|(_, c)| c.designator == name).unwrap().1.unique_id.clone()
    };
    let mut p = repeated(&[("A", &[]), ("B", &[])]);
    let (one, two) = (link(&p, "R2.1"), link(&p, "R2.2"));
    assert!(one != two && channels::linked_item(&one).is_some());
    symbol(&mut p.sheets[0], "Child", (9000.0, 30000.0), &[]);
    if let Kind::SheetSymbol(ss) = &mut p.sheets[0].items[0].kind {
        ss.at.x += 1000;
    }
    assert_eq!((link(&p, "R2.1"), link(&p, "R2.2")), (one, two.clone()));
    // Without A, B is channel 1 and its parts keep their link.
    p.sheets[0].items.remove(0);
    assert_eq!(link(&p, "R2.1"), two);
    // Alone, B's part has its plain name and the same link.
    p.sheets[0].items.pop();
    let d = channels::expand(&p);
    assert_eq!(d.link(1, channels::linked_item(&two).unwrap()), two);
}
