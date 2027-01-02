//! Tests of how names join across sheets.

use super::*;

#[test]
fn a_sheet_entry_joins_the_port_below_it() {
    let p = two_sheets();
    let n = netlist(&p);
    assert_eq!(n.net_of("R1", "2"), Some("SIG"), "{:#?}", n);
    assert_eq!(n.net_of("R2", "1"), Some("SIG"));
    assert_ne!(n.net_of("R1", "1"), Some("SIG"));
    assert!(n.warnings.is_empty(), "{:?}", n.warnings);
}

/// `two_sheets` numbered 1 and 2 with the options in `on`, after `draw` on the top sheet and the child.
fn names_with(on: &[&str], draw: impl Fn(&mut sch::Sheet, &mut sch::Sheet)) -> Netlist {
    let mut p = two_sheets();
    let (top, child) = p.sheets.split_at_mut(1);
    draw(&mut top[0], &mut child[0]);
    for (sheet, number) in p.sheets.iter_mut().zip(["1", "2"]) {
        sheet.params.push(coppercraft_model::Param { name: "SheetNumber".into(), value: number.into() });
    }
    p.params = on.iter().map(|o| o.split_once('=').unwrap_or((o, "1"))).map(|(name, value)| coppercraft_model::Param { name: name.into(), value: value.into() }).collect();
    netlist(&p)
}

#[test]
fn a_net_that_stays_on_its_sheet_takes_the_sheets_number() {
    // The child's R2.2 is at (1200,1000), and the net of both sheets passes (1400,1200) above and (600,1000) below.
    let low = |on: &[&str], text: &str| names_with(on, |_, c| label(c, text, (1200.0, 1000.0))).net_of("R2", "2").map(str::to_string).unwrap_or_default();
    let single = |text: &str| {
        let n = names_with(&[NUMBERS_PARAM], |_, c| {
            wire(c, &[(1200.0, 1000.0), (1400.0, 1000.0)]);
            place(c, "RES-0603", "R3", (1600.0, 1000.0), 0.0);
            label(c, text, (1300.0, 1000.0));
        });
        n.net_of("R2", "2").unwrap().to_string()
    };
    assert_eq!([single("CLK"), single("CLK_P"), single("clk_n"), single("A+")], ["CLK_2", "CLK_2_P", "clk_2_n", "A+_2"]);
    for on in [&[][..], &["AppendSheetNumberToLocalNets=0"], &[NUMBERS_PARAM, "NetIdentifierScope=Global"]] {
        assert_eq!(low(on, "CLK"), "CLK", "{on:?}");
    }
    assert_eq!(low(&[NUMBERS_PARAM], "CLK"), "CLK_2");
    let both = |draw: fn(&mut sch::Sheet, &mut sch::Sheet)| {
        let n = names_with(&[NUMBERS_PARAM], draw);
        assert_eq!(n.net_of("R1", "2"), n.net_of("R2", "1"));
        n.net_of("R1", "2").unwrap().to_string()
    };
    assert_eq!(both(|_, _| ()), "SIG", "a port names it");
    assert_eq!(both(|t, _| label(t, "TOP", (1400.0, 1200.0))), "TOP_1", "a sheet entry below does not take it off the sheet");
    assert_eq!(both(|_, c| label(c, "LOW", (600.0, 1000.0))), "LOW", "it reaches a higher sheet");
    assert_eq!(both(|t, _| { label(t, "TOP", (1400.0, 1200.0)); power(t, "VCC", (1400.0, 1200.0)); }), "TOP", "a power port reaches every sheet");
    // A member of a labelled bus keeps its name.
    let bus = names_with(&[NUMBERS_PARAM], |_, c| {
        push(c, Kind::Bus { points: vec![pt(mil(3000.0), mil(3000.0)), pt(mil(4000.0), mil(3000.0))], style: Default::default() });
        label(c, "D[0..3]", (3500.0, 3000.0));
        label(c, "D2", (1200.0, 1000.0));
    });
    assert_eq!(bus.net_of("R2", "2"), Some("D2"));
}

#[test]
fn automatic_global_scope_does_not_number_labels() {
    let names = |scope: Option<&str>| {
        let mut p = Project::new("t");
        for (sheet_name, designator, text, number) in [("One", "R1", "A", "1"), ("Two", "R2", "B", "2")] {
            let mut s = named(sheet_name);
            place(&mut s, "RES-0603", designator, (1000.0, 1000.0), 0.0);
            wire(&mut s, &[(1200.0, 1000.0), (1400.0, 1000.0)]);
            label(&mut s, text, (1400.0, 1000.0));
            s.params.push(coppercraft_model::Param { name: "SheetNumber".into(), value: number.into() });
            p.sheets.push(s.into());
        }
        p.params.push(coppercraft_model::Param { name: NUMBERS_PARAM.into(), value: "1".into() });
        if let Some(scope) = scope {
            p.params.push(coppercraft_model::Param { name: SCOPE_PARAM.into(), value: scope.into() });
        }
        let n = netlist(&p);
        [n.net_of("R1", "2").unwrap().to_string(), n.net_of("R2", "2").unwrap().to_string()]
    };
    assert_eq!(names(None), ["A".to_string(), "B".to_string()]);
    assert_eq!(names(Some("Global")), names(None));
}

#[test]
fn the_project_says_whether_a_power_port_or_the_higher_sheet_names_a_net() {
    let name = |on: &[&str], draw: fn(&mut sch::Sheet, &mut sch::Sheet)| names_with(on, draw).net_of("R1", "2").unwrap().to_string();
    let powered = |t: &mut sch::Sheet, c: &mut sch::Sheet| { label(t, "TOP", (1400.0, 1200.0)); power(c, "VCC", (600.0, 1000.0)); };
    assert_eq!([name(&[], powered), name(&[POWER_PARAM], powered)], ["TOP", "VCC"]);
    let labelled = |t: &mut sch::Sheet, c: &mut sch::Sheet| { label(t, "TOP", (1400.0, 1200.0)); label(c, "LOW", (600.0, 1000.0)); };
    assert_eq!([name(&[], labelled), name(&[HIGHER_PARAM], labelled)], ["LOW", "TOP"]);
    // A label below still beats the sheet entry above it.
    assert_eq!(name(&[HIGHER_PARAM], |_, c| label(c, "LOW", (600.0, 1000.0))), "LOW");
}

#[test]
fn off_sheet_connectors_join_by_name_even_when_hierarchical() {
    let mut p = two_sheets();
    // Two unrelated sheets under a hierarchical project: plain ports stay apart, off sheet connectors join.
    let mut a = named("A");
    place(&mut a, "RES-0603", "R5", (1000.0, 1000.0), 0.0);
    wire(&mut a, &[(800.0, 1000.0), (600.0, 1000.0)]);
    port(&mut a, "FAR", (600.0, 1000.0));
    let mut b = named("B");
    place(&mut b, "RES-0603", "R6", (1000.0, 1000.0), 0.0);
    wire(&mut b, &[(800.0, 1000.0), (600.0, 1000.0)]);
    port(&mut b, "FAR", (600.0, 1000.0));
    p.sheets.push(a.into());
    p.sheets.push(b.into());
    let n = netlist(&p);
    assert_ne!(n.net_of("R5", "1"), n.net_of("R6", "1"), "plain ports in a hierarchy stay apart");
    for sh in p.sheets.iter_mut().skip(2) {
        for it in &mut sh.items {
            if let Kind::Port(x) = &mut it.kind { x.io = sch::PortIo::OffSheet }
        }
    }
    let n = netlist(&p);
    assert_eq!(n.net_of("R5", "1"), n.net_of("R6", "1"));
    assert!(n.net_of("R5", "1").is_some());
}

#[test]
fn a_missing_port_is_a_warning() {
    let mut p = two_sheets();
    p.sheets[1].items.retain(|i| !matches!(i.kind, Kind::Port(_)));
    let n = netlist(&p);
    assert_ne!(n.net_of("R1", "2"), n.net_of("R2", "1"));
    assert!(n.warnings.iter().any(|w| w.contains("no port SIG")), "{:?}", n.warnings);
}

#[test]
fn flat_scope_joins_ports_only_and_strict_hierarchical_keeps_power_ports_local() {
    let build = |scope: &str| {
        let mut a = named("A");
        place(&mut a, "RES-0603", "R1", (1000.0, 1000.0), 0.0);
        wire(&mut a, &[(800.0, 1000.0), (600.0, 1000.0)]);
        label(&mut a, "L", (600.0, 1000.0));
        place(&mut a, "RES-0603", "R3", (1000.0, 2000.0), 0.0);
        wire(&mut a, &[(800.0, 2000.0), (600.0, 2000.0)]);
        port(&mut a, "P", (600.0, 2000.0));
        place(&mut a, "RES-0603", "R5", (1000.0, 3000.0), 0.0);
        wire(&mut a, &[(800.0, 3000.0), (600.0, 3000.0)]);
        power(&mut a, "VCC", (600.0, 3000.0));
        let mut b = named("B");
        place(&mut b, "RES-0603", "R2", (1000.0, 1000.0), 0.0);
        wire(&mut b, &[(800.0, 1000.0), (600.0, 1000.0)]);
        label(&mut b, "L", (600.0, 1000.0));
        place(&mut b, "RES-0603", "R4", (1000.0, 2000.0), 0.0);
        wire(&mut b, &[(800.0, 2000.0), (600.0, 2000.0)]);
        port(&mut b, "P", (600.0, 2000.0));
        place(&mut b, "RES-0603", "R6", (1000.0, 3000.0), 0.0);
        wire(&mut b, &[(800.0, 3000.0), (600.0, 3000.0)]);
        power(&mut b, "VCC", (600.0, 3000.0));
        let mut p = Project::new("t");
        p.sheets = vec![a.into(), b.into()];
        p.params.push(coppercraft_model::Param { name: SCOPE_PARAM.into(), value: scope.into() });
        let n = netlist(&p);
        // (label net spans both sheets, port net does, power net does)
        (n.net_of("R1", "1") == n.net_of("R2", "1"), n.net_of("R3", "1") == n.net_of("R4", "1"), n.net_of("R5", "1") == n.net_of("R6", "1"))
    };
    assert_eq!(build("Global"), (true, true, true));
    assert_eq!(build("Flat"), (false, true, true));
    assert_eq!(build("Automatic"), (true, true, true));
    assert_eq!(build("Hierarchical"), (false, false, true));
    assert_eq!(build("Strict Hierarchical"), (false, false, false));
}

#[test]
fn automatic_scope_with_symbols_but_no_entries_joins_ports() {
    let build = |ports: bool, entries: &[&str]| {
        let sheet = |name: &str, part: [&str; 2]| {
            let mut s = named(name);
            for (r, y) in part.iter().zip([1000.0, 2000.0]) {
                place(&mut s, "RES-0603", r, (1000.0, y), 0.0);
                wire(&mut s, &[(800.0, y), (600.0, y)]);
            }
            label(&mut s, "L", (600.0, 1000.0));
            if ports {
                port(&mut s, "P", (600.0, 2000.0));
            }
            s
        };
        let mut top = named("Top");
        symbol(&mut top, "A", (3000.0, 3000.0), entries);
        symbol(&mut top, "B", (6000.0, 3000.0), entries);
        let mut p = Project::new("t");
        p.sheets = vec![top.into(), sheet("A", ["R1", "R3"]).into(), sheet("B", ["R2", "R4"]).into()];
        let n = netlist(&p);
        // (the label joins the two sheets, the port does)
        (n.net_of("R1", "1") == n.net_of("R2", "1"), n.net_of("R3", "1").is_some() && n.net_of("R3", "1") == n.net_of("R4", "1"))
    };
    assert_eq!(build(true, &[]), (false, true)); // Flat
    assert!(build(false, &[]).0); // Global
    assert_eq!(build(true, &["P"]), (false, false)); // Hierarchical, the entries not wired together
}

#[test]
fn automatic_scope_with_off_sheet_connectors_alone_joins_labels_across_sheets() {
    // Off-sheet connectors are not ports for Automatic, so with a symbol but no entries Altium
    // picks Global and the labels on the two sheets are one net. The connectors join by name too.
    let mut top = named("Top");
    symbol(&mut top, "A", (3000.0, 3000.0), &[]);
    symbol(&mut top, "B", (6000.0, 3000.0), &[]);
    let sheet = |name: &str, label_part: &str, port_part: &str| {
        let mut s = named(name);
        place(&mut s, "RES-0603", label_part, (1000.0, 1000.0), 0.0);
        wire(&mut s, &[(800.0, 1000.0), (600.0, 1000.0)]);
        label(&mut s, "L", (600.0, 1000.0));
        place(&mut s, "RES-0603", port_part, (1000.0, 2000.0), 0.0);
        wire(&mut s, &[(800.0, 2000.0), (600.0, 2000.0)]);
        port(&mut s, "P", (600.0, 2000.0));
        if let Kind::Port(p) = &mut s.items.last_mut().unwrap().kind { p.io = sch::PortIo::OffSheet }
        s
    };
    let mut p = Project::new("t");
    p.sheets = vec![top.into(), sheet("A", "R1", "R3").into(), sheet("B", "R2", "R4").into()];
    let n = netlist(&p);
    assert_eq!(n.net_of("R1", "1"), Some("L"), "{:?} {:?}", n.nets, n.warnings);
    assert_eq!(n.net_of("R2", "1"), Some("L"));
    assert_eq!(n.net_of("R3", "1"), n.net_of("R4", "1"));
    assert_eq!(n.net_of("R3", "1"), Some("P"));
}

#[test]
fn strict_hierarchical_keeps_hidden_pins_global() {
    let mut project = Project::new("Hidden supply");
    project.params.push(coppercraft_model::Param {
        name: SCOPE_PARAM.into(),
        value: "Strict Hierarchical".into(),
    });
    for (name, hidden, visible) in [("A", "R1", "R3"), ("B", "R2", "R4")] {
        let mut sheet = named(name);
        place(&mut sheet, "RES-0603", hidden, (1000.0, 1000.0), 0.0);
        let Kind::Component(component) = &mut sheet.items[0].kind else { unreachable!() };
        let pin = component.symbol.pins.iter_mut().find(|pin| pin.number == "1").unwrap();
        pin.hidden = true;
        pin.name = "VCC".into();
        place(&mut sheet, "RES-0603", visible, (1000.0, 2000.0), 0.0);
        wire(&mut sheet, &[(800.0, 2000.0), (600.0, 2000.0)]);
        power(&mut sheet, "VCC", (600.0, 2000.0));
        project.sheets.push(sheet.into());
    }

    let nets = netlist(&project);
    let hidden_net = nets.net_of("R1", "1").unwrap();
    assert_eq!(nets.net_of("R2", "1").unwrap(), hidden_net);
    assert_ne!(nets.net_of("R3", "1").unwrap(), hidden_net);
    assert_ne!(nets.net_of("R4", "1").unwrap(), hidden_net);
    assert_ne!(nets.net_of("R3", "1").unwrap(), nets.net_of("R4", "1").unwrap());
}

#[test]
fn scope_decides_whether_labels_reach_other_sheets() {
    let mut a = named("A");
    place(&mut a, "RES-0603", "R1", (1000.0, 1000.0), 0.0);
    wire(&mut a, &[(800.0, 1000.0), (600.0, 1000.0)]);
    label(&mut a, "X", (600.0, 1000.0));
    let mut b = named("B");
    place(&mut b, "RES-0603", "R2", (1000.0, 1000.0), 0.0);
    wire(&mut b, &[(800.0, 1000.0), (600.0, 1000.0)]);
    label(&mut b, "X", (600.0, 1000.0));
    let mut p = Project::new("t");
    p.sheets = vec![a.into(), b.into()];
    // With no sheet symbols, Automatic uses Global, so X is one net.
    let n = netlist(&p);
    assert_eq!(n.get("X").unwrap().pins.len(), 2);
    // Hierarchical keeps each label on its sheet; the second net is named after its sheet.
    p.params.push(coppercraft_model::Param { name: SCOPE_PARAM.into(), value: "Hierarchical".into() });
    let n = netlist(&p);
    assert_eq!(n.get("X").unwrap().pins.len(), 1);
    assert_eq!(n.net_of("R2", "1"), Some("B_X"));
    // Global joins them again even with a sheet symbol present.
    p.params[0].value = "Global".into();
    symbol(&mut p.sheets[0], "B", (3000.0, 3000.0), &[]);
    assert_eq!(netlist(&p).get("X").unwrap().pins.len(), 2);
    assert_eq!(NetScope::parse("Strict Hierarchical"), Some(NetScope::StrictHierarchical));
    assert_eq!(NetScope::parse("Flat"), Some(NetScope::Flat));
    assert_eq!(net_scope(&p), NetScope::Global);
}

#[test]
fn flat_bus_ports_join_only_the_matching_members() {
    let mut project = Project::new("Flat bus ports");
    for (name, port_name, parts) in [
        ("A", "D[0..9223372036854775807]", ["R1", "R2"]),
        ("B", "D[0..9223372036854775807]", ["R3", "R4"]),
        ("C", "P", ["R5", "R6"]),
    ] {
        let mut sheet = named(name);
        port(&mut sheet, port_name, (500.0, 600.0));
        push(&mut sheet, Kind::Bus {
            points: vec![pt(mil(600.0), mil(600.0)), pt(mil(600.0), mil(2100.0))],
            style: Default::default(),
        });
        for (designator, name, y) in [(parts[0], "D0", 1000.0), (parts[1], "D1", 2000.0)] {
            place(&mut sheet, "RES-0603", designator, (1000.0, y), 0.0);
            wire(&mut sheet, &[(800.0, y), (700.0, y)]);
            label(&mut sheet, name, (700.0, y));
            push(&mut sheet, Kind::BusEntry { a: pt(mil(700.0), mil(y)), b: pt(mil(600.0), mil(y - 100.0)) });
        }
        project.sheets.push(sheet.into());
    }

    project.params = vec![coppercraft_model::Param { name: SCOPE_PARAM.into(), value: "Flat".into() }];
    let nets = netlist(&project);
    let d0 = nets.net_of("R1", "1").unwrap();
    let d1 = nets.net_of("R2", "1").unwrap();
    assert_eq!(nets.net_of("R3", "1").unwrap(), d0);
    assert_eq!(nets.net_of("R4", "1").unwrap(), d1);
    assert_ne!(d0, d1);
    assert_ne!(nets.net_of("R5", "1").unwrap(), d0);
    assert_ne!(nets.net_of("R6", "1").unwrap(), d1);
}

/// One label must not be able to ask for a billion nets.
#[test]
fn an_absurd_bus_range_is_one_name() {
    assert_eq!(expand("D[0..4095]").len(), 4096);
    for name in ["D[0..4096]", "D[99999..0]", "D[-9223372036854775808..9223372036854775807]"] {
        assert_eq!(expand(name), [name]);
    }
    // A channel still finds its own net in one.
    let ch = channels::Repeat { first: 1, last: 4, index: 3 };
    assert_eq!(["D[0..999999999]", "D[4..1]", "D[0..3]", "D[0..1]"].map(|b| fan_member(b, &ch)), [Some("D3".into()), Some("D3".into()), Some("D2".into()), None]);
}
