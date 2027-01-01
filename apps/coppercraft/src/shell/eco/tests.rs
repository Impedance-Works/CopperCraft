use super::*;
use coppercraft_engine::commands::eco::Kind;
use list::Entry;

/// A 10k resistor on a sheet and, updated from it, on a board.
fn placed(s: &mut Session) {
    // A symbol with no footprint, for the parts the board never gets.
    let mut tie = s.library.get("RES-0603").unwrap().clone();
    (tie.id, tie.footprint, tie.mpn) = ("NET-TIE".into(), Default::default(), String::new());
    s.library.add([tie]);
    part(s, "RES-0603", "R1", 1000);
    s.run("sch.set_param", json!({"designator": "R1", "name": "Value", "value": "10k"})).unwrap();
    s.run("sch.set_param", json!({"designator": "R1", "name": "MPN", "value": "OLD-MPN"})).unwrap();
    if s.project.boards.is_empty() {
        s.run("pcb.board.add", json!({"name": "PCB1"})).unwrap();
    }
    s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
}

fn part(s: &mut Session, id: &str, designator: &str, x: i64) {
    s.run("sch.place.part", json!({"sheet": 0, "part": id, "at": [format!("{x}mil"), "1000mil"], "designator": designator})).unwrap();
}

fn shell() -> Shell {
    let mut shell = Shell::new(&egui::Context::default(), None);
    placed(&mut shell.session);
    shell
}

fn lines(shell: &Shell) -> Vec<(String, String, String)> {
    shell.eco.list.rows.iter().map(|r| (r.line.action.clone(), r.line.object.clone(), r.line.detail())).collect()
}

fn row(shell: &Shell, action: &str, object: &str) -> usize {
    shell.eco.list.rows.iter().position(|r| r.line.action == action && r.line.object == object).unwrap_or_else(|| panic!("no {action} {object} in {:?}", lines(shell)))
}

/// Each group's title, its rows and its ticked rows.
fn groups(shell: &Shell) -> Vec<(String, usize, usize)> {
    let l = &shell.eco.list;
    l.entries(Show::All, "").into_iter().filter_map(|e| if let Entry::Group { group, rows, on } = e { Some((l.groups[group].title.clone(), rows, on)) } else { None }).collect()
}

/// Change one parameter on the sheet, check the change order lists it, execute, read the BOM.
fn follows(name: &str, action: &str, object: &str, was: &str, now: &str, column: &str) {
    let mut s = shell();
    s.session.run("sch.set_param", json!({"designator": "R1", "name": name, "value": now})).unwrap();
    s.open_eco(0);
    assert_eq!(lines(&s), [(action.to_string(), object.to_string(), format!("{was} to {now}"))]);
    s.eco_execute();
    assert!(s.eco.done && s.eco.list.rows[0].done);
    let bom = s.session.run("reports.bill_of_materials", json!({"columns": [column]})).unwrap();
    assert_eq!(bom["rows"][0][0], now, "{bom}");
    s.open_eco(0);
    assert!(s.eco.list.rows.is_empty() && !s.eco.can_execute());
}

#[test]
fn a_changed_value_is_listed_and_reaches_the_bom() {
    follows("Value", "Change Component Comment", "R1", "10k", "47k", "Comment");
}

#[test]
fn a_changed_mpn_is_listed_and_reaches_the_bom() {
    follows("MPN", "Change Component Parameter", "R1.MPN", "OLD-MPN", "NEW-MPN", "MPN");
}

#[test]
fn a_part_with_no_footprint_is_said_even_with_nothing_to_change() {
    let mut s = shell();
    s.open_eco(0);
    assert!(s.eco.list.rows.is_empty() && s.eco.notes.is_empty(), "{:?} {:?}", lines(&s), s.eco.notes);
    part(&mut s.session, "NET-TIE", "NT1", 3000);
    s.open_eco(0);
    let note = &s.eco.notes[0];
    assert_eq!((note.text().as_str(), &note.fix), ("NT1 has no footprint, so it will not go on the board.", &Some(Fix::ChooseFootprint("NT1".into()))));
}

/// R1 with a new value, R2 and R3 to add, on the nets A and B.
fn changed() -> Shell {
    let mut s = shell();
    part(&mut s.session, "RES-0603", "R2", 3000);
    part(&mut s.session, "RES-0603", "R3", 5000);
    s.session.run("sch.set_param", json!({"designator": "R1", "name": "Value", "value": "47k"})).unwrap();
    for (from, to) in [("R1.2", "R2.1"), ("R2.2", "R3.1")] {
        s.session.run("sch.connect", json!({"from": from, "to": to})).unwrap();
    }
    s.open_eco(0);
    s
}

#[test]
fn changes_come_in_groups_with_ticks_that_the_update_follows() {
    let mut s = changed();
    let titles: Vec<String> = groups(&s).into_iter().map(|g| g.0).collect();
    assert_eq!(titles, ["Add Components", "Change Component Comments", "Add Nets", "Change Pad Nets"], "{:?}", lines(&s));
    assert!(groups(&s).iter().all(|g| g.1 == g.2), "all ticked at first");
    let all = s.eco.list.rows.len();
    assert!(!s.eco.list.rows.iter().any(|r| r.checked), "nothing is checked yet");
    assert_eq!(s.eco.status().2, format!("{all} changes, not checked yet."));

    // The new part R2 off: its pads go with it, visibly, and the group is mixed.
    let r2 = row(&s, "Add Component", "R2");
    s.eco.set(&[r2], false);
    assert_eq!(groups(&s)[0], ("Add Components".into(), 2, 1));
    let pad = &s.eco.list.rows[row(&s, "Change Pad Net", "R2.1")];
    assert!(!pad.on && pad.followed);
    assert_eq!(s.eco.list.waits_for(row(&s, "Change Pad Net", "R2.1")), "Add R2");
    // Ticked again, they come back with it.
    s.eco.set(&[r2], true);
    assert_eq!(s.eco.list.ticked().count(), all);
    // A pad ticked by itself brings the part and the net it needs.
    s.eco.set(&[r2], false);
    let p1 = row(&s, "Change Pad Net", "R2.1");
    s.eco.set(&[p1], true);
    let p2 = row(&s, "Change Pad Net", "R2.2");
    let net = s.eco.list.rows[p1].line.to.clone().expect("R2.1 is given a net");
    assert!(s.eco.list.rows[r2].on, "ticking a pad brings its part back");
    assert!(s.eco.list.rows[row(&s, "Add Net", net.as_str())].on, "and the net the pad needs");
    assert!(s.eco.list.rows[p1].on && !s.eco.list.rows[p1].followed);
    assert!(s.eco.list.rows[p2].on && !s.eco.list.rows[p2].followed, "R2.2 comes back with R2");

    // The whole group off by its tick, checked, and executed without it.
    let comments = s.eco.list.rows_of(1, Show::All, "");
    s.eco.set(&comments, false);
    s.eco_validate();
    assert!(s.eco.list.rows.iter().all(|r| r.checked == r.on && r.problem.is_none()), "{:?}", s.eco.list.rows);
    assert_eq!(s.eco.status(), (Some(true), format!("{} changes checked.", all - 1), " 1 is turned off.".into()));
    let mut before = s.session.project.clone();
    s.eco_execute();
    assert!(s.eco.done && s.eco.list.rows.iter().all(|r| r.done == r.on));
    let r1 = |s: &Shell| coppercraft_model::param(&s.session.project.boards[0].components[0].params, "Value").map(String::from);
    assert_eq!(r1(&s).as_deref(), Some("10k"), "the unticked change was not made");
    assert_eq!(s.session.project.boards[0].components.len(), 3);
    s.session.run("edit.undo", json!({})).unwrap();
    // The history keeps the change order, marked undone.
    assert!(s.session.project.change_orders.last().unwrap().undone);
    before.change_orders = s.session.project.change_orders.clone();
    assert!(s.session.project == before, "one Undo takes it all back");
}

#[test]
fn a_change_that_cannot_be_made_stops_execute_until_it_is_unticked() {
    let mut s = shell();
    // A footprint with only one of the two pads the symbol needs.
    let mut one = s.session.library.get("RES-0805").unwrap().clone();
    (one.id, one.footprint.name) = ("ONE".into(), "ONE-PAD".into());
    one.footprint.items.retain(|i| !matches!(&i.kind, coppercraft_model::pcb::Kind::Pad(p) if p.name == "2"));
    s.session.library.add([one]);
    s.session.run("sch.component.replace", json!({"designators": ["R1"], "part": "ONE"})).unwrap();
    s.open_eco(0);
    s.eco_validate();
    let i = row(&s, "Change Footprint", "R1");
    assert!(s.eco.list.rows[i].problem.is_some() && !s.eco.can_execute(), "{:?}", s.eco.list.rows);
    assert_eq!(s.eco.status(), (Some(false), "1 problem.".into(), " Fix it, or untick R1 to go on without it.".into()));
    let before = s.session.project.clone();
    s.eco_execute();
    assert!(s.session.project == before && !s.eco.done);
    s.eco.set(&[i], false);
    assert_eq!(s.eco.list.count(Show::Errors), 0);
    assert!(s.eco.can_execute() || s.eco.list.ticked().next().is_none());
}

#[test]
fn a_design_changed_behind_the_list_is_listed_again_with_the_ticks_kept() {
    let mut s = changed();
    let r3 = row(&s, "Add Component", "R3");
    s.eco.set(&[r3], false);
    part(&mut s.session, "RES-0603", "R4", 7000);
    let before = s.session.project.clone();
    s.eco_execute();
    assert!(s.session.project == before && !s.eco.done, "what was not shown is not executed");
    assert!(s.eco.notes[0].text().contains("nothing was executed"));
    assert!(s.eco.list.rows[row(&s, "Add Component", "R4")].on && !s.eco.list.rows[row(&s, "Add Component", "R3")].on);
}

#[test]
fn the_board_to_schematic_order_has_ticks_too() {
    let mut s = shell();
    s.session.run("pcb.component.set", json!({"designator": "R1", "footprint": "RES-0805"})).unwrap();
    s.open_eco_back(0);
    assert_eq!(groups(&s), [("Change Footprints".to_string(), 1, 1)]);
    assert!(s.eco.list.rows[0].document.ends_with(".ccsch"), "{:?}", s.eco.list.rows);
    s.eco.set(&[0], false);
    assert!(!s.eco.can_execute(), "nothing is ticked");
    s.eco.set(&[0], true);
    s.eco_validate();
    assert!(s.eco.list.rows[0].checked);
    s.eco_execute();
    assert!(s.eco.done && s.eco.list.rows[0].done);
}

#[test]
fn the_report_has_every_change_and_quotes_commas() {
    let mut s = changed();
    s.eco.set(&[row(&s, "Change Component Comment", "R1")], false);
    let csv = report::csv(&s.eco.list);
    assert!(csv.starts_with("Enable,Action,Affected Object,From,To,Affected Document,Check,Done\r\n"));
    assert!(csv.contains("No,Change Component Comment,R1,10k,47k,"), "{csv}");
    assert!(csv.contains("Yes,Add Component,R2,,\""), "{csv}");
    assert_eq!(csv.lines().count(), s.eco.list.rows.len() + 1);
    let text = report::text("a", &s.eco.list, &["w".into()]);
    assert!(text.contains("  R1: 10k to 47k, in ") && text.ends_with("Warnings\n  w\n"), "{text}");
    s.eco_report();
    assert!(s.notice.starts_with("Report Changes: wrote"), "{}", s.notice);
}

/// A long list draws only the rows in view, and filters by name and by kind.
#[test]
fn two_thousand_changes_draw_only_the_rows_in_view() {
    let changes = (0..2000).map(|i| Change { id: format!("add_component:R{i}"), kind: Kind::AddComponent, object: format!("R{i}"), from: None, to: Some("10k".into()), needs: vec![], problem: None }).collect();
    let mut e = Eco { open: true, list: List::design(changes, |_| "A.ccpcb".into()), ..Eco::default() };
    assert_eq!(e.list.entries(Show::All, "r199").len(), 1 + 11);
    assert_eq!(e.list.entries(Show::Only(super::super::dialog::Mark::Removed), "").len(), 0);
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0));
    let mut texts = vec![];
    for _ in 0..3 {
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| drop(view::show(&mut e, ui.ctx())));
        out.textures_delta.clear();
        texts = out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect();
    }
    let rows = texts.iter().filter(|t| t.starts_with('R') && t[1..].parse::<u32>().is_ok()).count();
    assert!((10..40).contains(&rows), "{rows} rows drawn");
    assert!(texts.iter().any(|t| t == "Execute 2000 Changes"), "{texts:?}");
}
