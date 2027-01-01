use super::super::popout;
use super::*;
use coppercraft_model::geom::{mm, pt};

#[test]
fn form_values_read_as_datasheet_numbers() {
    assert_eq!(dim_value("0.3, 0.5"), json!([0.3, 0.5]));
    assert_eq!(dim_value("36"), json!(36));
    assert_eq!(dim_value("0.5"), json!(0.5));
    assert_eq!(dim_value("0603"), json!("0603"));
    assert_eq!(dim_value("EP"), json!("EP"));
    assert_eq!(dim_text(&json!([2.9, 3.1])), "2.9, 3.1");
}

/// A USB-C's package pin count is 16 whatever the merged contact labels in its pin table say;
/// and the example part's name is not carried into every new USB-C footprint.
#[test]
fn the_usbc_wizard_keeps_its_package_pin_count_and_default_name() {
    let pins: Vec<Value> = ["A1B12", "A4B9", "B8", "A5", "B7", "A6", "A7", "B6", "A8", "B5", "B4A9", "B1A12", "S1"].iter().map(|n| json!({"number": n, "name": "P"})).collect();
    let mut w = Wizard::from_params(&json!({"mpn": "USB-C", "pins": pins}));
    w.generator = ipc_choice("usbc").unwrap();
    w.reset_vals();
    w.count_pins();
    let p = w.params();
    assert_eq!(p["footprint"]["dims"]["pins"], json!(16));
    assert!(p["footprint"]["dims"].get("name").is_none(), "{p}");
    let (part, _) = coppercraft_engine::commands::library::build_part(&coppercraft_engine::session(), &p).unwrap();
    assert_eq!(part.footprint.name, "USB_C_Receptacle_16P");
}

/// Look Up on a QFN, then the datasheet's numbers: the form makes an IPC QFN part.
#[test]
fn a_looked_up_qfn_becomes_an_ipc_part() {
    let mut w = Wizard { mpn: "usb2514b-i/m2".into(), ..Default::default() };
    w.fill_from_hit(&json!({"mpn": "USB2514B-I/M2", "manufacturer": "Microchip Tech", "description": "USB HUB Controllers: USB2.0", "package": "SQFN-36-EP(6x6)", "lcsc": "C220679", "datasheet": "https://example.com/ds.pdf"}));
    assert_eq!((w.mpn.as_str(), w.manufacturer.as_str(), w.generator_name()), ("USB2514B-I/M2", "Microchip Tech", "qfn"));
    assert_eq!((w.vals["pins"].as_str(), w.vals["body"].as_str()), ("36", "6"));
    assert!(w.params.contains("LCSC = C220679"));
    for (k, v) in [("pitch", "0.5"), ("body", "5.9, 6.1"), ("lead_len", "0.3, 0.5"), ("lead_w", "0.18, 0.3"), ("ep_w", "3.6, 3.8"), ("ep_h", "3.6, 3.8")] {
        w.vals.insert(k.into(), v.into());
    }
    w.pins.paste(&(1..=36).map(|n| format!("{n}, P{n}, bidir\n")).collect::<String>());
    let p = w.params();
    assert_eq!(p["footprint"]["ipc"], "qfn");
    assert_eq!(p["footprint"]["dims"]["lead_w"], json!([0.18, 0.3]));
    let (part, _) = coppercraft_engine::commands::library::build_part(&coppercraft_engine::session(), &p).unwrap();
    assert_eq!(part.footprint.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Pad(_))).count(), 37);
    assert_eq!(part.param("LCSC"), Some("C220679"));
    // The form reads its own params back.
    let back = Wizard::from_params(&p);
    assert_eq!(back.generator_name(), "qfn");
    assert_eq!(back.vals["ep_w"], "3.7");
    assert_eq!(back.vals["ep_h"], "3.7");
    assert_eq!(p["footprint"]["dims"]["ep"], json!([3.7, 3.7]));
    assert!(part.footprint.items.iter().any(|item| matches!(&item.kind,
        pcb::Kind::Pad(p) if p.name == "37" && p.size == pt(mm(3.7), mm(3.7)))));
    // A quick generator still works.
    let mut q = Wizard::default();
    q.generator = coppercraft_parts::ipc::KINDS.len();
    q.reset_vals();
    assert_eq!(q.params()["footprint"]["generator"], "soic");
    q.generator = coppercraft_parts::ipc::KINDS.len() + GENERATORS.iter().position(|g| g.0 == "qfn").unwrap();
    q.reset_vals();
    q.vals.insert("ep_w".into(), "1.4, 1.6".into());
    q.vals.insert("ep_h".into(), "1.3".into());
    assert_eq!(q.params()["footprint"]["ep"], json!([1.5, 1.3]));
}

/// Pasted rows join the typed ones by pin number, and a type nobody gave is only a guess.
#[test]
fn a_pasted_table_fills_the_pins() {
    let mut w = Wizard::from_params(&json!({"mpn": "X", "pins": [{"number": "1", "name": "A", "type": "in"}, {"number": "2", "name": "B", "type": "out", "side": "top"}]}));
    w.pins.paste("Pin\tName\tType\n2\tGND\n3\tVOUT\tpower_out");
    let names: Vec<String> = w.pins.specs().into_iter().map(|p| p.name).collect();
    assert_eq!((names.join(" "), w.pins.guessed()), ("A GND VOUT".into(), vec!["2".to_string()]));
    assert_eq!(w.params()["pins"][1]["type"], "power_in");
    w.pins.accept_guesses();
    assert!(w.pins.guessed().is_empty());
    w.pins.paste("4, D, wobble");
    assert_eq!(w.pins.specs().len(), 3, "a table that cannot be read changes nothing");
}

/// Next walks the steps, and Create Part waits for what is missing.
#[test]
fn the_steps_lead_to_a_part_that_can_be_made() {
    let ctx = popout::fake::context();
    let mut shell = Shell::new(&ctx, None);
    shell.wiz = Wizard::from_params(&json!({"pins_csv": "1, A, in\n2, B, in\n3, C, in\n4, GND\n5, D, in\n6, E, in\n7, F, in\n8, VCC, power_in"}));
    let enter = || vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }];
    let show = |shell: &mut Shell, events| popout::fake::pass(&ctx, events, |ui| shell.part_wizard(ui.ctx())).0;
    show(&mut shell, vec![]);
    for step in [window::Step::Pins, window::Step::Footprint, window::Step::Check] {
        show(&mut shell, enter());
        assert_eq!(shell.wiz.step, step);
        show(&mut shell, vec![]);
    }
    let issues = |shell: &Shell| shell.wiz.built.as_ref().unwrap().issues.iter().map(|i| (i.step, i.stops, i.text.clone())).collect::<Vec<_>>();
    assert_eq!(issues(&shell), [(window::Step::Part, true, "Type the part number".into()), (window::Step::Pins, false, "Check the type of pin 4".into())]);
    show(&mut shell, enter());
    assert!(shell.wiz.open && shell.wiz.status.is_none(), "nothing was made");
    shell.wiz.mpn = "LM358DR".into();
    shell.wiz.pins.accept_guesses();
    show(&mut shell, vec![]);
    assert!(issues(&shell).is_empty());
    assert_eq!(shell.wiz.package(), "SOIC-8");
}

/// Enter in the pin table goes to the next pin, not to the next step; a paste goes in the table.
#[test]
fn enter_in_the_pin_table_adds_the_next_pin() {
    let ctx = popout::fake::context();
    let mut shell = Shell::new(&ctx, None);
    shell.wiz = Wizard { open: true, step: window::Step::Pins, ..Default::default() };
    let show = |shell: &mut Shell, events| popout::fake::pass(&ctx, events, |ui| shell.part_wizard(ui.ctx())).0;
    show(&mut shell, vec![]);
    let add = show(&mut shell, vec![]).into_iter().find(|t| t.0 == "Add Pin").unwrap().1.center();
    for events in popout::fake::click(add) {
        show(&mut shell, events);
    }
    show(&mut shell, vec![egui::Event::Text("GND".into())]);
    show(&mut shell, vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]);
    show(&mut shell, vec![]);
    show(&mut shell, vec![egui::Event::Text("VCC".into())]);
    let pins = |shell: &Shell| shell.wiz.pins.specs().into_iter().map(|p| format!("{} {}", p.number, p.name)).collect::<Vec<_>>();
    assert_eq!(pins(&shell), ["1 GND", "2 VCC"]);
    assert_eq!(shell.wiz.step, window::Step::Pins);
    show(&mut shell, vec![egui::Event::Paste("2, A, in\n3, B, out".into())]);
    assert_eq!(pins(&shell), ["1 GND", "2 A", "3 B"]);
}
