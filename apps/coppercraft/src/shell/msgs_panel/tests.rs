use super::*;
use crate::shell::DocKind;
use crate::shell::msgs::{Msgs, Sev, tests::msgs};

/// One frame of the panel at a size, and the texts it painted: what, where, and whether all of it shows.
fn texts(ctx: &egui::Context, shell: &mut Shell, size: egui::Vec2, time: f64, events: Vec<egui::Event>) -> Vec<(String, Rect, bool)> {
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), size)), time: Some(time), events, ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| shell.messages_panel(ui));
    out.textures_delta.clear();
    out.shapes.iter().filter_map(|s| match &s.shape {
        egui::Shape::Text(t) => {
            let r = t.galley.rect.translate(t.pos.to_vec2());
            Some((t.galley.job.text.clone(), r, s.clip_rect.contains_rect(r)))
        }
        _ => None,
    }).collect()
}

/// The message rows of one frame.
fn frame(ctx: &egui::Context, shell: &mut Shell, time: f64, events: Vec<egui::Event>) -> Vec<(String, Rect)> {
    let mut rows: Vec<_> = texts(ctx, shell, vec2(400.0, 400.0), time, events).into_iter().filter(|t| t.0.starts_with("row ")).map(|t| (t.0, t.1)).collect();
    // The hover tooltip repeats a row's text, outside the list's column.
    let column = rows[0].1.left();
    rows.retain(|(_, r)| r.left() == column);
    rows
}

#[test]
fn a_wrapped_row_among_thousands_paints_only_the_visible_ones() {
    const N: usize = 5000;
    let ctx = egui::Context::default();
    let mut shell = Shell::new(&ctx, None);
    shell.messages = Msgs::default();
    shell.msg_view.sort = (6, true);
    for i in 1..=N {
        let (kind, text) = if i == 3 { (Kind::Transfer, format!("row {i} {}", "a long warning ".repeat(40))) } else { (Kind::Drc, format!("row {i}")) };
        shell.messages.note(Sev::Warning, kind, "", text);
    }
    let mut time = 0.0;
    let mut step = |shell: &mut Shell, events| {
        time += 0.1;
        frame(&ctx, shell, time, events)
    };
    let at = pos2(200.0, 250.0);
    let click = |p: egui::Pos2, pressed| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    let wheel = |y: f32| egui::Event::MouseWheel { source: egui::MouseWheelSource::Wheel, unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, y), phase: egui::TouchPhase::Move, modifiers: Default::default() };
    step(&mut shell, vec![egui::Event::PointerMoved(at)]);
    for (scroll, has) in [(0.0, "row 1"), (-40_000.0, ""), (-1e6, "row 5000")] {
        step(&mut shell, vec![egui::Event::PointerMoved(at), wheel(scroll)]);
        for _ in 0..30 {
            step(&mut shell, vec![]);
        }
        let rows = step(&mut shell, vec![]);
        assert!((3..=20).contains(&rows.len()), "{} rows painted", rows.len());
        assert!(has.is_empty() || rows.iter().any(|(t, r)| t == has && r.bottom() <= 400.0), "{has} is not in view");
        assert!(rows.windows(2).all(|w| w[0].1.bottom() <= w[1].1.top()), "rows overlap");
        // A click on a row chooses that row.
        let (text, place) = rows[rows.len() / 2].clone();
        let no: u32 = text.split(' ').nth(1).unwrap().parse().unwrap();
        let p = pos2(at.x, place.center().y);
        step(&mut shell, vec![egui::Event::PointerMoved(p)]);
        step(&mut shell, vec![click(p, true)]);
        step(&mut shell, vec![click(p, false)]);
        assert_eq!(shell.msg_view.sel, Some(no));
        shell.msg_view.sel = None;
    }
}

#[test]
fn everything_fits_the_panel_at_any_dock_width() {
    let ctx = egui::Context::default();
    let mut shell = Shell::new(&ctx, None);
    shell.messages = msgs();
    for _ in 0..2000 {
        shell.messages.note(Sev::Error, Kind::Drc, "", "Short".into());
    }
    shell.messages.note(Sev::Warning, Kind::Transfer, "", "a long warning ".repeat(20));
    shell.msg_view.sort = (6, false);
    for width in [240.0, 264.0, 320.0, 459.0, 700.0, 1080.0] {
        texts(&ctx, &mut shell, vec2(width, 400.0), 0.0, vec![]);
        let painted = texts(&ctx, &mut shell, vec2(width, 400.0), 0.1, vec![]);
        for want in ["Clear", "Search messages", "Errors", "Info", "Check again", "a long warning"] {
            let found: Vec<_> = painted.iter().filter(|t| t.0.starts_with(want)).collect();
            assert!(!found.is_empty() && found.iter().all(|t| t.1.right() <= width), "{want} in a panel {width} wide: {found:?}");
        }
    }
}

#[test]
fn a_wide_panel_is_altiums_table_and_a_narrow_one_a_list() {
    let ctx = egui::Context::default();
    let mut shell = Shell::new(&ctx, None);
    shell.messages = msgs();
    let day = date(shell.messages.items[3].secs, utc_offset());
    let shown = |shell: &mut Shell, width| texts(&ctx, shell, vec2(width, 300.0), 0.0, vec![]).into_iter().filter(|t| t.2).map(|t| t.0).collect::<Vec<_>>();
    for width in [WIDE, 1080.0] {
        let table = shown(&mut shell, width);
        for want in COLS.into_iter().chain(["A.ccpcb", "Clearance", "Track too close to pad", &day]) {
            assert!(table.iter().any(|t| t == want), "{want} should show {width} wide: {table:?}");
        }
    }
    let list = shown(&mut shell, 320.0);
    assert!(list.iter().any(|t| t == "Clearance, A.ccpcb") && !list.contains(&day) && !list.iter().any(|t| t == "Document"), "{list:?}");
}

#[test]
fn fifty_thousand_messages_are_counted_and_sorted_once() {
    let ctx = egui::Context::default();
    let mut shell = Shell::new(&ctx, None);
    shell.messages = Msgs::default();
    for i in 0..50_000 {
        shell.messages.note(if i % 2 == 0 { Sev::Error } else { Sev::Warning }, Kind::Drc, "Clearance Constraint", format!("row {i}"));
    }
    let size = vec2(320.0, 400.0);
    texts(&ctx, &mut shell, size, 0.0, vec![]);
    let kept = |s: &Shell| (s.msg_lists.order.now().unwrap().clone(), s.msg_lists.tops.now().unwrap().clone(), s.msg_lists.counts.now().unwrap().chips);
    let first = kept(&shell);
    assert_eq!((first.0.len(), first.2[0], first.2[1]), (50_000, 25_000, 25_000));
    for i in 1..20 {
        // Choosing a row and pointing at rows ask for nothing new.
        shell.msg_view.sel = Some(i);
        let painted = texts(&ctx, &mut shell, size, i as f64 * 0.1, vec![egui::Event::PointerMoved(pos2(100.0, 150.0 + i as f32))]);
        assert!(painted.len() < 60, "{} texts painted", painted.len());
    }
    let last = kept(&shell);
    assert!(Rc::ptr_eq(&first.0, &last.0) && Rc::ptr_eq(&first.1, &last.1));
    shell.msg_view.on[1] = false;
    texts(&ctx, &mut shell, size, 3.0, vec![]);
    assert_eq!(kept(&shell).0.len(), 25_000);
}

#[test]
fn an_empty_panel_offers_both_checks_and_a_rerun_replaces_their_rows() {
    let ctx = egui::Context::default();
    let mut shell = Shell::new(&ctx, None);
    shell.messages = Msgs::default();
    shell.engine("sch.place.part", serde_json::json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "3000mil"], "designator": "R1"})).unwrap();
    shell.engine("sch.place.net_label", serde_json::json!({"sheet": 0, "at": ["1000mil", "1000mil"], "text": "LOST"})).unwrap();
    let sheet = shell.session.project.sheets[0].name.clone();
    let size = vec2(320.0, 500.0);
    let painted = texts(&ctx, &mut shell, size, 0.0, vec![]);
    assert!(painted.iter().any(|t| t.0 == "No messages") && painted.iter().any(|t| t.0 == "Design Rule Check"), "{painted:?}");
    let at = painted.iter().find(|t| t.0 == "Validate Project").unwrap().1.center();
    let button = |pressed| egui::Event::PointerButton { pos: at, pressed, button: egui::PointerButton::Primary, modifiers: Default::default() };
    for (i, event) in [egui::Event::PointerMoved(at), button(true), button(false)].into_iter().enumerate() {
        texts(&ctx, &mut shell, size, 0.1 * (i + 1) as f64, vec![event]);
    }
    let rows = |s: &Shell| s.messages.items.iter().filter(|m| m.kind == Kind::Erc).count();
    let first = rows(&shell);
    assert!(first > 0 && !sheet.is_empty() && shell.messages.items.iter().any(|m| m.kind == Kind::Erc && m.doc == sheet));
    shell.check_project();
    let (erc, all) = (rows(&shell), shell.messages.design_len());
    shell.check_project();
    assert_eq!((erc, all), (first, shell.messages.design_len()));
}
/// A board with a clearance and a width violation, checked and listed in Messages.
fn two_drc_messages(ctx: &egui::Context) -> Shell {
    let mut shell = Shell::new(ctx, None);
    shell.active = shell.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("a board");
    shell.engine("pcb.outline.rect", serde_json::json!({"board": 0, "a": [0, 0], "b": ["80mm", "50mm"]})).unwrap();
    for (y, net) in [("5mm", "A"), ("5.25mm", "B")] {
        shell.engine("pcb.place.line", serde_json::json!({"board": 0, "layer": 0, "points": [["5mm", y], ["15mm", y]], "width": "0.2mm", "net": net})).unwrap();
    }
    shell.engine("pcb.place.line", serde_json::json!({"board": 0, "layer": 0, "points": [["30mm", "20mm"], ["40mm", "20mm"]], "width": "0.01mm", "net": "C"})).unwrap();
    shell.run_drc_then(0, false, |_, _| {});
    shell
}

#[test]
fn the_menu_of_a_drc_message_waives_the_right_violation() {
    let ctx = egui::Context::default();
    let mut shell = two_drc_messages(&ctx);
    let target = shell.messages.items.iter().find(|m| m.kind == Kind::Drc && m.violation.as_ref().is_some_and(|v| v["kind"] == "clearance")).expect("a clearance message").text.clone();
    let mut time = 0.0;
    let mut step = |shell: &mut Shell, events: Vec<egui::Event>| -> Vec<(String, Rect)> {
        time += 0.1;
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1080.0, 500.0))), time: Some(time), focused: true, events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| shell.messages_panel(ui));
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some((t.galley.job.text.clone(), t.galley.rect.translate(t.pos.to_vec2()))),
            _ => None,
        }).collect()
    };
    for _ in 0..2 {
        step(&mut shell, vec![]);
    }
    let shown = step(&mut shell, vec![]);
    let at = shown.iter().find(|t| t.0 == target).unwrap_or_else(|| panic!("no {target:?} in {shown:?}")).1.center();
    macro_rules! click {
        ($shell:expr, $at:expr, $button:expr) => {{
            let at = $at;
            step(&mut $shell, vec![egui::Event::PointerMoved(at)]);
            for pressed in [true, false] {
                step(&mut $shell, vec![egui::Event::PointerButton { pos: at, pressed, button: $button, modifiers: egui::Modifiers::NONE }]);
            }
            step(&mut $shell, vec![])
        }};
    }
    let menu = click!(shell, at, egui::PointerButton::Secondary);
    let item = menu.iter().find(|t| t.0 == "Waive...").unwrap_or_else(|| panic!("no Waive... in {menu:?}")).1.center();
    click!(shell, item, egui::PointerButton::Primary);
    for _ in 0..3 {
        step(&mut shell, vec![]);
    }
    let popup = step(&mut shell, vec![]);
    assert!(popup.iter().any(|t| t.0 == "Why is this violation acceptable?"), "{popup:?}");
    step(&mut shell, vec![egui::Event::Text("Checked with fab".into())]);
    let shown = step(&mut shell, vec![]);
    let waive = shown.iter().find(|t| t.0 == "Waive").unwrap_or_else(|| panic!("no Waive button in {shown:?}")).1.center();
    click!(shell, waive, egui::PointerButton::Primary);
    for _ in 0..2 {
        step(&mut shell, vec![]);
    }
    let waivers = &shell.session.project.boards[0].options.as_ref().unwrap().waivers;
    assert_eq!(waivers.len(), 1, "{:?}", shell.messages.last());
    assert_eq!((waivers[0].kind.as_str(), waivers[0].reason.as_str()), ("clearance", "Checked with fab"));
    assert!(shell.messages.items.iter().any(|m| m.kind == Kind::Drc && m.violation.as_ref().is_some_and(|v| v["kind"] == "width")), "the other violation stays");
    assert!(shell.messages.items.iter().all(|m| m.kind != Kind::Drc || m.violation.as_ref().is_none_or(|v| v["kind"] != "clearance")), "the waived row is gone");
}
