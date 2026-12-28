#[test]
fn the_free_area_avoids_side_and_bottom_panels() {
    let r = |x0: f32, y0: f32, x1: f32, y1: f32| egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1));
    let area = r(0.0, 0.0, 1000.0, 800.0);
    // Projects on the left, Properties floating on the right, Messages along the bottom.
    let free = super::free_area(area, [r(10.0, 10.0, 200.0, 600.0), r(800.0, 40.0, 990.0, 500.0), r(10.0, 650.0, 990.0, 790.0)].into_iter());
    assert_eq!(free, r(200.0, 0.0, 800.0, 650.0));
    assert_eq!(super::free_area(area, std::iter::empty()), area);
    // A list along the bottom of a small window leaves the side panels short.
    let area = r(0.0, 0.0, 1100.0, 590.0);
    let panels = [r(7.0, 7.0, 327.0, 317.0), r(773.0, 7.0, 1093.0, 160.0), r(773.0, 167.0, 1093.0, 317.0), r(7.0, 324.0, 1093.0, 583.0)];
    assert_eq!(super::free_area(area, panels.into_iter()), r(327.0, 0.0, 773.0, 324.0));
}

use super::*;

#[test]
fn wheel_over_a_dock_panel_does_not_zoom_the_document() {
    let ctx = egui::Context::default();
    let mut shell = Shell::new(&ctx, None);
    shell.active = shell.docs.iter().position(|doc| doc.kind == DocKind::Schematic).unwrap();
    let draw = |shell: &mut Shell, events| {
        let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0)));
        let mut over_panel = false;
        let mut out = ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| {
            shell.docks(ui, |shell, ui, _, blocked| {
                over_panel = blocked;
                shell.canvas(ui, blocked);
            });
        });
        out.textures_delta.clear();
        over_panel
    };
    shell.dock_show("view.panel.projects");
    draw(&mut shell, vec![]);
    let frame = shell.docking.as_ref().unwrap().host.frame().unwrap();
    let projects = InstanceId::new("view.panel.projects").unwrap();
    let panel = egui_rect(frame.layout.sections.iter().find(|s| s.instance == projects).unwrap().outer).center();
    let canvas = uncovered().unwrap().center();
    let zoom = shell.docs[shell.active].zoom;
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 100.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: egui::Modifiers::NONE,
    };
    assert!(draw(&mut shell, vec![egui::Event::PointerMoved(panel), wheel.clone()]));
    assert_eq!(shell.docs[shell.active].zoom, zoom);
    assert!(draw(&mut shell, vec![egui::Event::PointerMoved(canvas)]));
    assert_eq!(shell.docs[shell.active].zoom, zoom);
    let precise = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 5.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Trackpad,
        modifiers: egui::Modifiers::NONE,
    };
    assert!(!draw(&mut shell, vec![egui::Event::PointerMoved(canvas), precise]));
    assert_ne!(shell.docs[shell.active].zoom, zoom);
}

#[test]
fn panels_follow_the_document_and_ticks_are_what_is_on_screen() {
    let ctx = egui::Context::default();
    let mut shell = Shell::new(&ctx, None);
    let doc = |shell: &Shell, kind| shell.docs.iter().position(|d| d.kind == kind).unwrap();
    let (sheet, board) = (doc(&shell, DocKind::Schematic), doc(&shell, DocKind::Pcb));
    let see = |shell: &mut Shell, at: usize| {
        shell.active = at;
        let mut drawn = vec![];
        for _ in 0..3 {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0)));
            let mut out = ctx.run_ui(egui::RawInput { screen_rect, ..Default::default() }, |ui| shell.docks(ui, |_, _, _, _| {}));
            out.textures_delta.clear();
            drawn = out.shapes;
        }
        // The titles really painted on tabs and headers.
        let text: Vec<String> = super::super::popout::fake::text(&drawn).into_iter().map(|t| t.0).collect();
        for p in &shell.ui.panels {
            let id = p.command.clone().unwrap();
            let ticked = shell.open_panels.contains(&id);
            assert!(!ticked || text.contains(&p.label), "{} has a tick and is not on screen: {text:?}", p.label);
            assert!(!ticked || panel_works_in(p, if at == board { "pcb" } else { "sch" }), "{} in the wrong editor", p.label);
        }
        shell.open_panels.clone()
    };
    let has = |shown: &[String], p: &str| shown.iter().any(|s| s == &format!("view.panel.{p}"));
    see(&mut shell, sheet);
    for p in ["manufacturer_part_search", "view_configuration", "agents", "sch_list", "sch_filter"] {
        shell.dock_show(&format!("view.panel.{p}"));
        see(&mut shell, sheet);
    }
    let on_sheet = see(&mut shell, sheet);
    assert!(has(&on_sheet, "sch_filter") && has(&on_sheet, "sch_list") && has(&on_sheet, "agents"));
    shell.dock_show("view.panel.pcb");
    assert_eq!(see(&mut shell, sheet), on_sheet, "a board panel waits for a board");
    let on_board = see(&mut shell, board);
    assert!(!has(&on_board, "sch_filter") && !has(&on_board, "sch_list") && has(&on_board, "pcb"));
    assert!(has(&on_board, "agents") && has(&on_board, "projects"));
    for _ in 0..2 {
        assert_eq!(see(&mut shell, sheet), on_sheet, "back with the sheet");
        assert_eq!(see(&mut shell, board), on_board, "and with the board");
    }
    // Agents behind more tabs than fit has no tick; choosing it brings it to the front.
    shell.dock_show("view.panel.properties");
    see(&mut shell, board);
    shell.dock_toggle("view.panel.agents");
    assert!(has(&see(&mut shell, board), "agents"));
    // A panel the user closes on the board stays closed on the sheet.
    shell.dock_toggle("view.panel.agents");
    assert!(!has(&see(&mut shell, board), "agents") && !has(&see(&mut shell, sheet), "agents"));
}

/// Draws `shell` and gives each text painted: what it says, where, and its sizes.
fn texts(ctx: &egui::Context, shell: &mut Shell) -> Vec<(String, egui::Rect, Vec<f32>)> {
    fn collect(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect, Vec<f32>)>) {
        match shape {
            egui::Shape::Text(t) => out.push((t.galley.job.text.clone(), t.galley.rect.translate(t.pos.to_vec2()), t.galley.job.sections.iter().map(|s| s.format.font_id.size).collect())),
            egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
            _ => {}
        }
    }
    let mut out = vec![];
    for _ in 0..3 {
        out.clear();
        let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1400.0)));
        let mut drawn = ctx.run_ui(egui::RawInput { screen_rect, ..Default::default() }, |ui| shell.docks(ui, |_, _, _, _| {}));
        drawn.textures_delta.clear();
        drawn.shapes.iter().for_each(|s| collect(&s.shape, &mut out));
    }
    out
}

#[test]
fn every_side_panel_has_the_same_two_text_sizes() {
    let ctx = egui::Context::default();
    let mut shell = Shell::new(&ctx, None);
    let (mut wrong, mut seen) = (vec![], 0);
    for kind in [DocKind::Schematic, DocKind::Pcb] {
        shell.active = shell.docs.iter().position(|d| d.kind == kind).unwrap();
        let editor = if kind == DocKind::Pcb { "pcb" } else { "sch" };
        let panels: Vec<String> = shell.ui.panels.iter().filter(|p| panel_works_in(p, editor)).filter_map(|p| p.command.clone()).collect();
        for panel in panels {
            shell.dock_show(&panel);
            let drawn = texts(&ctx, &mut shell);
            let frame = shell.docking.as_ref().unwrap().host.frame().unwrap();
            let Some(body) = frame.layout.sections.iter().find(|s| s.instance.0 == panel).and_then(|s| s.body) else { continue };
            seen += 1;
            for (text, _, sizes) in drawn.iter().filter(|t| egui_rect(body).contains(t.1.center())) {
                // 20 is the name at the top of Properties; "Soon" and the agent's state are badges.
                if !sizes.iter().all(|s| [TEXT, NOTE, 20.0].contains(s)) && !["Soon", "Not set up"].contains(&text.as_str()) {
                    wrong.push(format!("{panel} on {editor}: {text:?} at {sizes:?}"));
                }
            }
        }
    }
    assert!(seen > 20, "{seen} panels drawn");
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_panel_alone_has_its_title_where_a_tab_has_it() {
    let ctx = egui::Context::default();
    let mut shell = Shell::new(&ctx, None);
    shell.active = shell.docs.iter().position(|doc| doc.kind == DocKind::Schematic).unwrap();
    let drawn = texts(&ctx, &mut shell);
    let frame = shell.docking.as_ref().unwrap().host.frame().unwrap();
    // How far the first title is from the left of its card, and its size.
    let title = |panel: &str| {
        let s = frame.layout.sections.iter().find(|s| s.instance.0 == format!("view.panel.{panel}") || s.tabs.iter().any(|t| t.instance.0 == format!("view.panel.{panel}"))).unwrap();
        let header = egui_rect(s.header);
        let first = drawn.iter().filter(|t| header.contains(t.1.center())).min_by(|a, b| a.1.left().total_cmp(&b.1.left())).unwrap();
        (s.tabs.len(), (first.1.left() - header.left()).round(), first.2.clone())
    };
    let (alone, tabbed) = (title("projects"), title("components"));
    assert!(alone.0 < 2 && tabbed.0 == 3);
    assert_eq!((alone.1, alone.2), (tabbed.1, tabbed.2));
}

#[test]
fn right_click_on_a_panel_header_opens_our_menu_not_the_hosts() {
    let ctx = egui::Context::default();
    let mut shell = Shell::new(&ctx, None);
    shell.active = shell.docs.iter().position(|doc| doc.kind == DocKind::Schematic).unwrap();
    shell.dock_show("view.panel.projects");
    let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0)));
    ctx.run_ui(egui::RawInput { screen_rect, ..Default::default() }, |ui| shell.docks(ui, |shell, ui, _, blocked| shell.canvas(ui, blocked))).textures_delta.clear();
    let docking = shell.docking.as_mut().unwrap();
    let frame = docking.host.frame().unwrap();
    let projects = InstanceId::new("view.panel.projects").unwrap();
    let header = egui_rect(frame.layout.sections.iter().find(|s| s.instance == projects).unwrap().header).center();
    let click = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE };
    let mut raw = egui::RawInput { events: vec![click(header, true), click(header, false)], ..Default::default() };
    docking.intercept_menu(&mut raw);
    assert!(raw.events.is_empty(), "the host must never see a right-click on a panel header");
    assert_eq!(docking.menu.as_ref().map(|m| m.1.clone()), Some(projects));
    // A right-click on the canvas is left alone.
    let canvas = uncovered().unwrap().center();
    let mut raw = egui::RawInput { events: vec![click(canvas, true)], ..Default::default() };
    docking.menu = None;
    docking.intercept_menu(&mut raw);
    assert_eq!(raw.events.len(), 1);
    assert!(docking.menu.is_none());
}

#[test]
fn allow_dock_removes_the_drop_targets_of_a_barred_side() {
    let ctx = egui::Context::default();
    let mut shell = Shell::new(&ctx, None);
    let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0)));
    ctx.run_ui(egui::RawInput { screen_rect, ..Default::default() }, |ui| shell.docks(ui, |shell, ui, _, blocked| shell.canvas(ui, blocked))).textures_delta.clear();
    let docking = shell.docking.as_mut().unwrap();
    let models = Models("sch");
    let projects = InstanceId::new("view.panel.projects").unwrap();
    let zones = |d: &Docking| d.runtime.layout().registry().get(&PanelKind::new("view.panel.projects").unwrap()).unwrap().allowed_zones.clone();
    let at = egui::pos2(100.0, 100.0);
    assert!(zones(docking).contains(&Zone::Bottom));
    // Projects is docked on the left: barring the bottom edge keeps it there and offers no bottom target.
    docking.set_allow(&models, &projects, at, false, true).unwrap();
    let z = zones(docking);
    assert!(!z.contains(&Zone::Bottom) && z.contains(&Zone::Left) && z.contains(&Zone::Right) && z.contains(&Zone::Floating));
    assert_eq!(docking.runtime.layout().layout().containing(&projects).unwrap().location.zone(), Zone::Left);
    // Barring the left and right edges as well sends it to float, and only floating is left.
    docking.set_allow(&models, &projects, at, false, false).unwrap();
    assert_eq!(zones(docking), [Zone::Floating].into_iter().collect());
    assert_eq!(docking.runtime.layout().layout().containing(&projects).unwrap().location.zone(), Zone::Floating);
    // Other panels are unaffected.
    let props = PanelKind::new("view.panel.properties").unwrap();
    assert!(docking.runtime.layout().registry().get(&props).unwrap().allowed_zones.contains(&Zone::Right));
    // Allowing again restores the sides.
    docking.set_allow(&models, &projects, at, true, true).unwrap();
    assert!(zones(docking).contains(&Zone::Left));
}

fn panels() -> Vec<super::super::outline::Node> {
    super::super::outline::Ui::load().panels
}

#[test]
fn default_layout_puts_projects_left_and_the_rest_right() {
    let registry = registry(&panels());
    let layout = default_layout(&registry).unwrap();
    let sec = |p: &str| layout.containing(&InstanceId::new(format!("view.panel.{p}")).unwrap()).unwrap().clone();
    assert_eq!(sec("projects").location, SectionLocation::Dock { zone: Zone::Left });
    assert_eq!(sec("properties").location, SectionLocation::Dock { zone: Zone::Right });
    assert_eq!(sec("components").location, SectionLocation::Dock { zone: Zone::Right });
    assert_eq!(sec("messages").location, SectionLocation::Dock { zone: Zone::Right });
    // Components, Properties and Messages share one tab group.
    assert_eq!(sec("components").id, sec("properties").id);
    assert_eq!(sec("messages").id, sec("properties").id);
    assert_eq!(layout.sections.len(), 2);
    let open: Vec<_> = layout.instances.iter().filter(|i| i.requested_open).collect();
    assert_eq!(open.len(), 4);
    // Every panel in panels.txt is registered.
    assert_eq!(registry.specs().count(), panels().iter().filter(|p| p.command.is_some()).count());
}

#[test]
fn layout_round_trips_through_layout_json() {
    let registry = registry(&panels());
    let mut service = LayoutService::new(registry.clone(), default_layout(&registry).unwrap(), HostCapabilities { native_windows: false, persistence: true, max_native_hosts: 0 }).unwrap();
    // Move Properties to a floating card and open Snippets on the left.
    let props = InstanceId::new("view.panel.properties").unwrap();
    service
        .dispatch(LayoutAction::Apply {
            expected_revision: None,
            mutations: vec![
                Mutation::Move {
                    instance: props.clone(),
                    destination: Destination::NewSection { section: section("float"), index: 0, location: SectionLocation::Floating { origin: Point { x: 300.0, y: 200.0 } }, size: Size { width: 300.0, height: 320.0 } },
                },
                Mutation::Open {
                    kind: PanelKind::new("view.panel.snippets").unwrap(),
                    instance: InstanceId::new("view.panel.snippets").unwrap(),
                    destination: Some(Destination::JoinTab { section: section("left"), index: 1 }),
                },
                Mutation::Close { instance: InstanceId::new("view.panel.messages").unwrap() },
            ],
        })
        .unwrap();
    let layout = service.inspect().layout;
    let away = Away::from([(InstanceId::new("view.panel.sch_filter").unwrap(), true)]);
    let bytes = save_bytes(&layout, &away, &registry).unwrap();
    let (back, away_back) = load_bytes(Some(&bytes), &registry).unwrap();
    assert_eq!(away_back, away);
    assert_eq!(back, layout);
    assert_eq!(back.containing(&props).unwrap().location.zone(), Zone::Floating);
    assert!(!back.instance(&InstanceId::new("view.panel.messages").unwrap()).unwrap().requested_open);
    // Unreadable bytes give the default layout.
    assert_eq!(load_bytes(Some(b"not json"), &registry).unwrap().0, default_layout(&registry).unwrap());
}

/// Explorer became a part of Projects: a layout that has it keeps its other panels.
#[test]
fn a_saved_layout_with_a_panel_that_is_gone_keeps_the_rest() {
    let mut was = panels();
    let mut explorer = was.iter().find(|p| p.command.as_deref() == Some("view.panel.navigator")).unwrap().clone();
    explorer.command = Some("view.panel.explorer".into());
    was.push(explorer);
    let old = registry(&was);
    let mut service = LayoutService::new(old.clone(), default_layout(&old).unwrap(), HostCapabilities { native_windows: false, persistence: true, max_native_hosts: 0 }).unwrap();
    let (kind, id) = (PanelKind::new("view.panel.explorer").unwrap(), InstanceId::new("view.panel.explorer").unwrap());
    let mutations = vec![
        Mutation::Open { kind, instance: id.clone(), destination: Some(Destination::JoinTab { section: section("left"), index: 0 }) },
        Mutation::Close { instance: InstanceId::new("view.panel.messages").unwrap() },
    ];
    service.dispatch(LayoutAction::Apply { expected_revision: None, mutations }).unwrap();
    let bytes = save_bytes(&service.inspect().layout, &Away::new(), &old).unwrap();
    let back = load_bytes(Some(&bytes), &registry(&panels())).unwrap().0;
    assert!(back.instance(&id).map_or(true, |i| !i.requested_open));
    assert!(!back.instance(&InstanceId::new("view.panel.messages").unwrap()).unwrap().requested_open, "the layout is not put back to the default one");
    assert!(back.instance(&InstanceId::new("view.panel.projects").unwrap()).unwrap().requested_open);
}

/// A layout a beta saved with a panel that is not built opens in a release without it.
#[test]
fn a_layout_with_an_unbuilt_panel_opens_in_a_release() {
    let all = registry(&panels());
    let mut service = LayoutService::new(all.clone(), default_layout(&all).unwrap(), HostCapabilities { native_windows: false, persistence: true, max_native_hosts: 0 }).unwrap();
    let (kind, id) = (PanelKind::new("view.panel.snippets").unwrap(), InstanceId::new("view.panel.snippets").unwrap());
    let mutations = vec![
        Mutation::Open { kind, instance: id, destination: Some(Destination::JoinTab { section: section("left"), index: 0 }) },
        Mutation::Close { instance: InstanceId::new("view.panel.messages").unwrap() },
    ];
    service.dispatch(LayoutAction::Apply { expected_revision: None, mutations }).unwrap();
    let bytes = save_bytes(&service.inspect().layout, &Away::new(), &all).unwrap();
    let _view = super::super::soon::release_view::set();
    let shell = Shell::new(&egui::Context::default(), None);
    let back = load_bytes(Some(&bytes), &registry(&shell.ui.panels)).unwrap().0;
    let open = |id: &str| back.instance(&InstanceId::new(id).unwrap()).is_ok_and(|i| i.requested_open);
    assert!(!open("view.panel.snippets") && !open("view.panel.messages") && open("view.panel.projects"));
}

#[test]
fn side_docks_have_their_default_width_unless_the_user_set_one() {
    let registry = registry(&panels());
    let layout = default_layout(&registry).unwrap();
    assert_eq!(layout.columns.iter().map(|c| c.width).collect::<Vec<_>>(), [320.0, 340.0]);
    // A layout.json from before 0.2: the left dock as it came, the right one dragged to 410.
    let mut old = layout;
    old.columns[0].width = 280.0;
    old.columns[1].width = 410.0;
    let encode_old = |l: &Layout| encode(&LayoutEnvelope::new(l.clone()), &registry).unwrap();
    let widths = |bytes: &[u8]| load_bytes(Some(bytes), &registry).unwrap().0.columns.iter().map(|c| c.width).collect::<Vec<_>>();
    assert_eq!(widths(&encode_old(&old)), [320.0, 410.0]);
    // 280 chosen in this version is the user's own.
    assert_eq!(widths(&save_bytes(&old, &Away::new(), &registry).unwrap()), [280.0, 410.0]);
}

/// Every card on screen, and where the Active Bar is, in a window `size` big.
fn cards_and_bar(kind: DocKind, size: egui::Vec2, list: bool) -> (Vec<egui::Rect>, egui::Rect) {
    let ctx = egui::Context::default();
    let mut shell = Shell::new(&ctx, None);
    shell.active = shell.docs.iter().position(|d| d.kind == kind).unwrap();
    if list {
        shell.dock_show(if kind == DocKind::Pcb { "view.panel.pcb_list" } else { "view.panel.sch_list" });
    }
    for _ in 0..4 {
        let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size));
        ctx.run_ui(egui::RawInput { screen_rect, ..Default::default() }, |ui| shell.docks(ui, |shell, ui, _, blocked| shell.canvas(ui, blocked))).textures_delta.clear();
    }
    let frame = shell.docking.as_ref().unwrap().host.frame().unwrap();
    let name = if kind == DocKind::Pcb { "pcb" } else { "schematic" };
    (frame.layout.sections.iter().map(|s| egui_rect(s.outer)).collect(), ctx.memory(|m| m.area_rect(egui::Id::unique(("active_bar", name)))).unwrap())
}

#[test]
fn the_active_bar_never_covers_a_panel() {
    for kind in [DocKind::Schematic, DocKind::Pcb] {
        for width in [900.0, 1000.0, 1100.0, 1300.0, 1600.0] {
            for list in [false, true] {
                let (cards, bar) = cards_and_bar(kind, egui::vec2(width, 700.0), list);
                assert_eq!(cards.len(), 2 + usize::from(list));
                assert!(cards.iter().all(|c| !c.intersects(bar)), "{width}, list {list}: {bar:?} is over one of {cards:?}");
            }
        }
        // With room for it, one row.
        assert!(cards_and_bar(kind, egui::vec2(1600.0, 750.0), false).1.height() < 40.0);
    }
}

#[test]
fn unbuilt_items_are_folded_under_coming_soon() {
    for id in ["navigator", "components", "pcb", "pcb_filter"] {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.active = shell.docs.iter().position(|d| d.kind == DocKind::Pcb).unwrap();
        let mut see = |events: Vec<egui::Event>| {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 2400.0)));
            let mut out = ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| {
                ui.set_max_height(1000.0);
                shell.panel_content(ui, &format!("view.panel.{id}"));
            });
            out.textures_delta.clear();
            super::super::popout::fake::text(&out.shapes)
        };
        see(vec![]);
        let shut = see(vec![]);
        let kind = super::super::panel_fields::kind(&format!("panel.{id}")).unwrap();
        let unbuilt: Vec<&str> = kind.sections.iter().flat_map(|s| &s.1).filter(|f| !f.1).map(|f| f.0.as_str()).collect();
        let soon = shut.iter().find(|t| t.0 == "Coming soon").unwrap_or_else(|| panic!("{id}: {shut:?}")).clone();
        assert!(shut.iter().any(|t| t.0 == unbuilt.len().to_string()), "{id} counts them");
        assert!(shut.iter().all(|t| t.0 != "Soon"), "{id} keeps them folded");
        let at = soon.1.center();
        let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        see(vec![egui::Event::PointerMoved(at)]);
        see(vec![press(true)]);
        see(vec![press(false)]);
        let open: Vec<String> = see(vec![]).into_iter().map(|t| t.0).collect();
        for name in unbuilt {
            assert!(open.iter().any(|t| t == name), "{id}: {name} is not under Coming soon in {open:?}");
        }
    }
}

#[test]
fn a_new_panel_opens_where_its_dock_was_emptied() {
    let registry = registry(&panels());
    let mut service = LayoutService::new(registry.clone(), default_layout(&registry).unwrap(), HostCapabilities { native_windows: false, persistence: true, max_native_hosts: 0 }).unwrap();
    let apply = |service: &mut LayoutService, m: Mutation| service.dispatch(LayoutAction::Apply { expected_revision: None, mutations: vec![m] });
    apply(&mut service, Mutation::Close { instance: InstanceId::new("view.panel.messages").unwrap() }).unwrap();
    let kind = PanelKind::new("view.panel.sch_list").unwrap();
    let dest = first_destination(&service.inspect().layout, &registry, &kind);
    apply(&mut service, Mutation::Open { kind, instance: InstanceId::new("view.panel.sch_list").unwrap(), destination: Some(dest) }).unwrap();
    let layout = service.inspect().layout;
    let list = InstanceId::new("view.panel.sch_list").unwrap();
    assert!(layout.instance(&list).unwrap().requested_open);
    assert_eq!(layout.containing(&list).unwrap().location.zone(), Zone::Bottom);
}

/// Draw a frame `height` points tall. Gives the gap left under each side column, and the height
/// of the card in `section_name`.
fn gaps_and_height(shell: &mut Shell, ctx: &egui::Context, height: f32, section_name: &str) -> (Vec<f32>, f32) {
    let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, height)));
    ctx.run_ui(egui::RawInput { screen_rect, ..Default::default() }, |ui| shell.docks(ui, |shell, ui, _, blocked| shell.canvas(ui, blocked))).textures_delta.clear();
    let layout = &shell.docking.as_ref().unwrap().host.frame().unwrap().layout;
    let floor = |zone| layout.sections.iter().filter(|s| s.zone == zone).map(|s| egui_rect(s.outer).bottom()).fold(0.0, f32::max);
    let gaps = [Zone::Left, Zone::Right].map(|z| egui_rect(layout.capacity).bottom() - floor(z)).to_vec();
    (gaps, layout.sections.iter().find(|s| s.section == section(section_name)).unwrap().outer.size.height)
}

fn filled(gaps: &[f32]) -> bool {
    gaps.iter().all(|g| g.abs() < 1.0)
}

#[test]
fn log_becomes_the_second_tab_when_messages_is_docked_at_the_bottom() {
    let ctx = egui::Context::default();
    let mut shell = Shell::new(&ctx, None);
    gaps_and_height(&mut shell, &ctx, 800.0, "right");
    let [messages, log] = ["view.panel.messages", "view.panel.log"].map(|p| InstanceId::new(p).unwrap());
    let open = |s: &Shell| s.docking.as_ref().unwrap().runtime.layout().layout().instance(&log).is_ok_and(|i| i.requested_open);
    assert!(!open(&shell));
    let low = Mutation::Move { instance: messages.clone(), destination: Destination::NewSection { section: section("low"), index: 0, location: SectionLocation::Dock { zone: Zone::Bottom }, size: Size { width: 900.0, height: 200.0 } } };
    shell.docking.as_mut().unwrap().apply(&Models("sch"), vec![low]).unwrap();
    gaps_and_height(&mut shell, &ctx, 800.0, "right");
    let layout = shell.docking.as_ref().unwrap().runtime.layout().layout().clone();
    let tabs = layout.containing(&messages).unwrap();
    assert!(open(&shell) && tabs.tabs.iter().eq([&messages, &log]) && tabs.active == messages, "{tabs:?}");
    // Closed again, it stays closed.
    shell.docking.as_mut().unwrap().apply(&Models("sch"), vec![Mutation::Close { instance: log.clone() }]).unwrap();
    gaps_and_height(&mut shell, &ctx, 800.0, "right");
    assert!(!open(&shell));
}

/// A tab that does not fit is only in the strip's menu, where nobody looks for Messages.
#[test]
fn the_default_right_dock_shows_all_its_tabs() {
    let ctx = egui::Context::default();
    let mut shell = Shell::new(&ctx, None);
    for active in 0..shell.docs.len() {
        shell.active = active;
        gaps_and_height(&mut shell, &ctx, 1000.0, "right");
        gaps_and_height(&mut shell, &ctx, 1000.0, "right");
        let shown = shell.docking.as_ref().unwrap().on_screen();
        for p in ["components", "properties", "messages"] {
            assert!(shown.contains(&format!("view.panel.{p}")), "{p} is not among {shown:?}");
        }
    }
}

#[test]
fn side_columns_fill_a_tall_window() {
    let ctx = egui::Context::default();
    let mut shell = Shell::new(&ctx, None);
    for height in [500.0, 800.0, 1500.0, 2400.0] {
        let (gaps, _) = gaps_and_height(&mut shell, &ctx, height, "right");
        assert!(filled(&gaps), "window {height}: gaps {gaps:?}");
    }
}

#[test]
fn a_saved_short_height_does_not_leave_a_side_column_short() {
    let ctx = egui::Context::default();
    let mut shell = Shell::new(&ctx, None);
    gaps_and_height(&mut shell, &ctx, 800.0, "right");
    let nodes = panels();
    let registry = registry(&nodes);
    // As layout.json keeps heights the user dragged: every side card has one.
    let mut service = LayoutService::new(registry.clone(), default_layout(&registry).unwrap(), HostCapabilities { native_windows: false, persistence: true, max_native_hosts: 0 }).unwrap();
    let below = Destination::Relative { section: section("right"), placement: RelativePlacement::Below, new_section: section("right.below"), new_column: None, size: Size { width: RIGHT, height: 220.0 } };
    service.dispatch(LayoutAction::Apply { expected_revision: None, mutations: vec![Mutation::Move { instance: InstanceId::new("view.panel.messages").unwrap(), destination: below }] }).unwrap();
    let mut saved = service.inspect().layout;
    for s in &mut saved.sections {
        (s.preferred_extent, s.extent_priority) = (Some(if s.id == section("right.below") { 300.0 } else { 350.0 }), 1);
    }
    let (layout, _) = load_bytes(Some(&save_bytes(&saved, &Away::new(), &registry).unwrap()), &registry).unwrap();
    assert!(layout.sections.iter().all(|s| s.preferred_extent.is_some()));
    let d = shell.docking.as_mut().unwrap();
    d.runtime = build_runtime(&nodes, &registry, layout).unwrap();
    d.host.invalidate_context();
    // One card takes the spare height; the other keeps the height it was given.
    let (gaps, above) = gaps_and_height(&mut shell, &ctx, 1000.0, "right");
    assert!(filled(&gaps) && (above - 350.0).abs() < 1.0, "gaps {gaps:?}, above {above}");
    // A collapsed card keeps to its header and the open one takes the rest.
    let collapse = Mutation::Collapse { section: section("right.below"), collapsed: true };
    shell.docking.as_mut().unwrap().apply(&Models("sch"), vec![collapse]).unwrap();
    let (gaps, below) = gaps_and_height(&mut shell, &ctx, 1000.0, "right.below");
    assert!(filled(&gaps) && below < 60.0, "gaps {gaps:?}, below {below}");
}

/// The host's own header and footer bands stay off: with them Sheet Properties starts with a
/// blank band, and the last row of a text's Properties (Autoposition) is cut off.
#[test]
fn a_docked_panels_body_starts_under_its_tabs() {
    let ctx = egui::Context::default();
    let mut shell = Shell::new(&ctx, None);
    shell.active = shell.docs.iter().position(|d| d.kind == DocKind::Schematic).unwrap();
    let mut drawn = vec![];
    for _ in 0..3 {
        let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0)));
        let mut out = ctx.run_ui(egui::RawInput { screen_rect, ..Default::default() }, |ui| shell.docks(ui, |_, _, _, _| {}));
        out.textures_delta.clear();
        drawn = out.shapes;
    }
    let words = super::super::popout::fake::text(&drawn);
    let first = words.iter().find(|w| w.0 == "Nothing selected").expect("Sheet Properties is on screen").1;
    let frame = shell.docking.as_ref().unwrap().host.frame().unwrap();
    let card = frame.layout.sections.iter().find(|s| egui_rect(s.outer).contains(first.center())).unwrap();
    let gap = first.top() - egui_rect(card.header).bottom();
    // The sheet's name stands above this line, with 16 points over it.
    assert!((20.0..50.0).contains(&gap), "gap {gap}");
}
