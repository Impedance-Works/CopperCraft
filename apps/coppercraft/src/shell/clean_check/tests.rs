use super::*;
use crate::shell::DocKind;
use coppercraft_connect::erc_options::{KINDS, Level};
use serde_json::json;

fn shell() -> Shell {
    let mut s = Shell::new(&egui::Context::default(), None);
    s.engine("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s.engine("pcb.board.add", json!({"name": "T"})).unwrap();
    s.rebuild_docs();
    s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the board has a tab");
    s
}

fn popup(s: &Shell) -> bool {
    s.clean.is_some()
}

/// A resistor with both pins unconnected: ERC has something to say.
fn loose_part(s: &mut Shell) {
    s.engine("sch.erc.set_level", json!({"kind": "unconnected_pin", "level": "Warning"})).unwrap();
    s.engine("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "3000mil"], "designator": "R1"})).unwrap();
}

#[test]
fn a_clean_drc_shows_the_popup_and_no_tab() {
    let mut s = shell();
    s.dispatch("pcb.drc.run");
    assert!(popup(&s) && s.check_reports.is_empty());
    assert!(s.messages.items.iter().any(|m| m.text.starts_with("DRC passed")), "Messages keeps its rows");
}

#[test]
fn a_warning_or_a_rough_judgement_opens_the_report() {
    let mut s = shell();
    let clean = s.session.run("pcb.drc", json!({"board": 0})).unwrap();
    assert!(drc_clean(&clean));
    let one = json!({"kind": "width", "severity": "warning", "message": "thin"});
    for (key, value) in [("violations", json!([one])), ("capped", json!(true)), ("judged_by_box", json!({"message": "rough"}))] {
        let mut v = clean.clone();
        v[key] = value;
        if key == "violations" {
            v["count"] = json!(1);
        }
        s.check_reports.clear();
        s.drc_result(0, &v);
        assert!(!popup(&s) && s.check_reports.len() == 1, "{key}");
    }
    // Waived ones are counted in the popup, unless something else is there to report.
    s.check_reports.clear();
    let mut v = clean.clone();
    v["waived"] = json!([one, one]);
    s.drc_result(0, &v);
    assert!(s.check_reports.is_empty() && s.clean.take().is_some_and(|c| c.waived == 2));
    (v["violations"], v["count"]) = (json!([one]), json!(1));
    s.drc_result(0, &v);
    assert!(!popup(&s) && s.check_reports.len() == 1);
}

#[test]
fn a_board_with_every_rule_off_opens_the_report() {
    let mut s = shell();
    let off = coppercraft_drc::effective_rules(&s.session.project.boards[0]).into_iter().map(|mut r| { r.set_enabled(false); r }).collect();
    s.session.project.boards[0].rules = off;
    s.dispatch("pcb.drc.run");
    assert!(!popup(&s) && s.check_reports.len() == 1);
}

#[test]
fn a_clean_erc_shows_the_popup_with_the_waived_count_and_violations_open_the_report() {
    let mut s = shell();
    s.run_erc();
    assert!(popup(&s) && s.check_reports.is_empty());
    loose_part(&mut s);
    s.run_erc();
    assert!(!popup(&s) && s.check_reports.len() == 1);
    // Waive every one of them: the popup says how many.
    let found = s.session.run("sch.erc", json!({})).unwrap();
    for x in found["violations"].as_array().unwrap() {
        s.engine("sch.place.no_erc", json!({"sheet": 0, "at": [x["at"]["x"], x["at"]["y"]]})).unwrap();
    }
    let left = s.session.run("sch.erc", json!({"show_suppressed": true})).unwrap();
    assert!(left["violations"].as_array().unwrap().is_empty() && !left["suppressed"].as_array().unwrap().is_empty(), "{left}");
    s.check_reports.clear();
    s.run_erc();
    assert!(s.check_reports.is_empty() && s.clean.take().is_some_and(|c| c.waived == left["suppressed"].as_array().unwrap().len()));
}

#[test]
fn an_erc_that_reports_nothing_at_all_opens_the_report() {
    let mut s = shell();
    let mut o = ErcOptions::from_params(&s.session.project.params);
    o.levels.extend(KINDS.iter().map(|k| (k.id.to_string(), Level::NoReport)));
    o.matrix.iter_mut().flatten().for_each(|l| *l = Level::NoReport);
    o.store(&mut s.session.project.params);
    s.run_erc();
    assert!(!popup(&s) && s.check_reports.len() == 1);
}

#[test]
fn reports_design_rule_check_still_opens_the_tab_of_a_clean_board() {
    let mut s = shell();
    let dir = std::env::temp_dir().join(format!("cc-clean-report-{}", std::process::id()));
    s.session.path = Some(dir.join("t.ccprj"));
    s.dispatch("reports.design_rule_check");
    assert!(!popup(&s) && s.check_reports.len() == 1 && s.dr_is(s.active));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_old_report_tab_is_refreshed_where_it_is() {
    let mut s = shell();
    loose_part(&mut s);
    s.run_erc();
    assert!(!s.check_reports[0].rows.is_empty());
    for x in s.session.run("sch.erc", json!({})).unwrap()["violations"].as_array().unwrap() {
        s.engine("sch.erc.set_level", json!({"kind": x["kind"], "level": "No Report"})).unwrap();
    }
    s.rebuild_docs();
    s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).unwrap();
    s.run_erc();
    assert!(popup(&s) && s.check_reports.len() == 1 && s.check_reports[0].rows.is_empty());
    assert!(!s.dr_is(s.active), "not brought to the front");
}

#[test]
fn the_popup_goes_with_time_a_key_or_a_click_and_stops_repainting() {
    let ctx = egui::Context::default();
    let mut s = shell();
    let work = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let frame = |s: &mut Shell, time: f64, events: Vec<egui::Event>| {
        let input = egui::RawInput { time: Some(time), events, screen_rect: Some(work), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            s.clean_keys(ui.ctx());
            s.clean_popup(ui.ctx(), work);
        });
        out.textures_delta.clear();
    };
    let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    let click = |pressed| egui::Event::PointerButton { pos: Pos2::new(5.0, 5.0), button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    for gone in [vec![key(Key::Escape)], vec![key(Key::Enter)], vec![click(true), click(false)]] {
        s.run_erc();
        frame(&mut s, 1.0, vec![]);
        frame(&mut s, 1.1, vec![]);
        assert!(popup(&s));
        frame(&mut s, 1.2, gone);
        assert!(!popup(&s));
    }
    s.run_erc();
    frame(&mut s, 10.0, vec![]);
    frame(&mut s, 12.9, vec![]);
    assert!(popup(&s));
    frame(&mut s, 13.1, vec![]);
    assert!(!popup(&s));
}

#[test]
fn an_out_of_date_pour_is_said_in_the_popup_and_messages() {
    let mut s = shell();
    let mut v = s.session.run("pcb.drc", json!({"board": 0})).unwrap();
    v["stale_note"] = json!("1 pour is out of date");
    s.drc_result(0, &v);
    assert!(s.clean.take().is_some_and(|c| c.report.note == "1 pour is out of date"));
}
