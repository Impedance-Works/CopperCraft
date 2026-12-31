//! A release leaves out what is not built: every menu, bar, panel and window in its view, next to
//! the development view, which marks the same things Soon.

use super::outline::{Node, Ui};
use super::popout::fake;
use super::soon::{self, release_view};
use super::{DocKind, Shell, accel, file_menu, presets};
use coppercraft_keymap::Context;
use std::collections::BTreeSet;

fn lists(ui: &Ui) -> [(&str, &[Node], Context); 8] {
    use Context::{Any, Pcb, Schematic};
    [
        ("schematic menus", &ui.sch_menus, Schematic), ("PCB menus", &ui.pcb_menus, Pcb), ("schematic library menus", &ui.schlib_menus, Schematic), ("PCB library menus", &ui.pcblib_menus, Pcb),
        ("schematic bar", &ui.sch_bar, Schematic), ("PCB bar", &ui.pcb_bar, Pcb), ("planning bar", &ui.plan_bar, Pcb), ("panels", &ui.panels, Any),
    ]
}

/// Every item with the groups it is in and their underlined letters: (path, command).
fn leaves(nodes: &[Node], at: &str, out: &mut Vec<(String, String)>) {
    for n in nodes {
        let path = format!("{at}/{} {:?} {}", n.label, n.accel, n.attr("path").unwrap_or_default());
        if let Some(c) = &n.command {
            out.push((path.clone(), c.clone()));
        }
        leaves(&n.children, &path, out);
    }
}

/// The empty groups and stray separators below `nodes`.
fn faults(nodes: &[Node], at: &str, out: &mut Vec<String>) {
    if nodes.is_empty() {
        out.push(format!("{at} is empty"));
    }
    let lines: Vec<bool> = nodes.iter().map(|n| n.separator).collect();
    if lines.first() == Some(&true) || lines.last() == Some(&true) || lines.windows(2).any(|w| w[0] && w[1]) {
        out.push(format!("{at} has a stray separator"));
    }
    for n in nodes.iter().filter(|n| !n.separator && n.command.is_none()) {
        faults(&n.children, &format!("{at} > {}", n.label), out);
    }
}

fn shell() -> Shell {
    let mut s = Shell::new(&egui::Context::default(), None);
    s.home.active = false;
    s
}

fn on(s: &mut Shell, kind: DocKind) {
    s.active = s.docs.iter().position(|d| d.kind == kind).unwrap();
}

/// What `draw` paints that says something is still to come.
fn soon_words(ctx: &egui::Context, mut draw: impl FnMut(&mut egui::Ui)) -> Vec<String> {
    fake::pass(ctx, vec![], &mut draw);
    let (main, windows) = fake::pass(ctx, vec![], draw);
    assert!(main.len() + windows.iter().map(|w| w.text.len()).sum::<usize>() > 0, "nothing was drawn");
    main.into_iter().chain(windows.into_iter().flat_map(|w| w.text)).map(|t| t.0).filter(|t| t.to_lowercase().contains("soon")).collect()
}

#[test]
fn a_release_has_every_built_item_and_no_other() {
    let dev = shell();
    let _view = release_view::set();
    let release = shell();
    for ((name, all, ctx), (_, kept, _)) in lists(&dev.ui).into_iter().zip(lists(&release.ui)) {
        let (mut want, mut got, mut wrong) = (vec![], vec![], vec![]);
        leaves(all, "", &mut want);
        let before = want.len();
        want.retain(|(_, c)| soon::is_built_in(c, ctx) || file_menu::is_recent_entry(c));
        leaves(kept, "", &mut got);
        assert_eq!(got, want, "{name}");
        assert!(!got.is_empty() && (before > got.len() || name == "schematic bar"), "{name}: {} of {before}", got.len());
        faults(kept, name, &mut wrong);
        assert!(wrong.is_empty(), "{wrong:#?}");
    }
}

#[test]
fn a_release_has_the_rows_added_since_0_2_0() {
    let _view = release_view::set();
    let s = shell();
    let has = |menus: &[Node], c: &str| {
        let mut all = vec![];
        leaves(menus, "", &mut all);
        all.iter().any(|(_, id)| id == c)
    };
    for menus in [&s.ui.sch_menus, &s.ui.pcb_menus] {
        for c in ["edit.align.increase_horizontal_spacing", "edit.align.decrease_vertical_spacing", "view.workspace_panels.reset_panel_layout"] {
            assert!(has(menus, c), "{c}");
        }
        assert!(!has(menus, "view.panel.snippets") && !has(menus, "view.panel.todo"));
    }
    assert!(has(&s.ui.pcb_menus, "pcb.place.rectangle") && has(&s.ui.pcb_bar, "pcb.place.rectangle"));
}

#[test]
fn the_development_view_has_all_of_the_data() {
    let mut dev = shell();
    accel::reset(&mut dev.ui.sch_menus);
    accel::reset(&mut dev.ui.pcb_menus);
    let data = Ui::load();
    for ((name, shown, _), (_, all, _)) in lists(&dev.ui).into_iter().zip(lists(&data)) {
        assert!(shown == all, "{name}");
    }
    dev.dispatch("view.panel.snippets");
    assert_eq!(dev.dock_requests.len(), 1, "it opens");
}

#[test]
fn a_shortcut_of_an_unbuilt_command_does_nothing_and_is_not_listed() {
    let dev = shell();
    let _view = release_view::set();
    let mut s = shell();
    let known: BTreeSet<&str> = dev.ui.commands().into_iter().collect();
    for again in [false, true] {
        if again {
            s.set_keymap(presets::builtin(presets::Preset::Altium));
        }
        for map in [&s.keys.map, &s.keys.symbol] {
            let left: Vec<&str> = map.bindings.iter().filter(|b| known.contains(b.command.as_str()) && !soon::is_built_in(&b.command, b.context)).map(|b| b.command.as_str()).collect();
            assert!(left.is_empty(), "{left:?}");
        }
        assert!(s.keys.map.bindings.len() > 300, "the others stay");
        assert!(s.keys.base.bindings.iter().any(|b| b.command == "edit.select.board"), "a keymap of the user keeps its line");
        let mut wrong = vec![];
        lists(&s.ui).iter().for_each(|l| faults(l.1, l.0, &mut wrong));
        assert!(wrong.is_empty(), "{wrong:#?}");
    }
    on(&mut s, DocKind::Pcb);
    let ran: Vec<Option<String>> = ["P", "M", "Ctrl+B"].iter().map(|k| s.press_text(k)).collect();
    assert_eq!(ran, [None, None, None]);
}

#[test]
fn an_unbuilt_command_is_silent_in_a_release() {
    let said = |s: &mut Shell| {
        on(s, DocKind::Pcb);
        let (before, open) = (s.messages.len(), s.dock_requests.len());
        for c in ["edit.select.board", "pcb.design.xsignals.create_xsignals", "view.panel.snippets"] {
            s.dispatch(c);
        }
        (s.messages.len() - before, s.dock_requests.len() - open)
    };
    assert_eq!(said(&mut shell()), (2, 1), "a development build says it is coming");
    let _view = release_view::set();
    assert_eq!(said(&mut shell()), (0, 0));
}

#[test]
fn no_panel_or_window_of_a_release_says_soon() {
    let look = |release: bool| {
        let mut found = vec![];
        let mut see = |what: String, words: Vec<String>| if !words.is_empty() { found.push(format!("{what}: {words:?}")) };
        for kind in [DocKind::Schematic, DocKind::Pcb] {
            let ctx = fake::context();
            let mut s = shell();
            on(&mut s, kind);
            let panels: Vec<String> = s.ui.panels.iter().filter_map(|p| p.command.clone()).collect();
            for id in panels {
                see(format!("{id} on {kind:?}"), soon_words(&ctx, |ui| if id == "view.panel.projects" { s.pn_projects(ui) } else { s.panel_content(ui, &id) }));
            }
        }
        let ctx = fake::context();
        let mut s = shell();
        for page in ["general", "autosave", "keys", "navigation", "outputs", "device_sheets", "schematic", "schematic.graphical_editing", "schematic.grids", "schematic.break_wire", "pcb", "colors"] {
            s.prefs_show_page(page);
            see(format!("preferences {page}"), soon_words(&ctx, |ui| s.prefs_dialog(ui.ctx())));
        }
        let ctx = fake::context();
        let mut s = shell();
        s.show_annotation(super::annotation::Scope::All);
        see("annotation".into(), soon_words(&ctx, |ui| s.annotation_dialog(ui.ctx())));
        on(&mut s, DocKind::Pcb);
        s.pn.classes_open = true;
        let ctx = fake::context();
        see("classes".into(), soon_words(&ctx, |ui| s.class_window(ui.ctx())));
        s.open_rules_editor(0);
        let ctx = fake::context();
        see("rules".into(), soon_words(&ctx, |ui| s.rules_editor(ui.ctx())));
        let ctx = fake::context();
        let mut s = super::bom_tests::shell(&ctx);
        s.bom_open();
        see("BOM".into(), soon_words(&ctx, |ui| { s.bom_canvas(ui); }));
        on(&mut s, DocKind::Schematic);
        let part = s.session.project.sheets[0].items.iter().find(|i| matches!(i.kind, coppercraft_model::sch::Kind::Component(_))).unwrap().id.0;
        s.session.selection = vec![coppercraft_engine::Sel::Sheet { sheet: 0, id: part }];
        let ctx = fake::context();
        see("a part's properties".into(), soon_words(&ctx, |ui| s.properties(ui)));
        s.session.selection.clear();
        s.pe_open(serde_json::json!({"part": "RES-0603"}));
        let ctx = fake::context();
        see("the part editor's properties".into(), soon_words(&ctx, |ui| { s.pe_props(ui); }));
        assert!(release || found.len() > 15, "the development view says it: {found:#?}");
        found
    };
    look(false);
    let _view = release_view::set();
    let found = look(true);
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn preferences_list_only_the_pages_with_something_on_them() {
    let pages = || {
        let ctx = fake::context();
        let mut s = shell();
        s.prefs_show_page("general");
        fake::pass(&ctx, vec![], |ui| s.prefs_dialog(ui.ctx()));
        let shown = fake::pass(&ctx, vec![], |ui| s.prefs_dialog(ui.ctx())).0;
        ["Graphical Editing", "Compiler", "AutoFocus", "Library AutoZoom", "Break Wire", "Defaults"].map(|p| shown.iter().any(|t| t.0 == p))
    };
    assert_eq!(pages(), [true; 6]);
    let _view = release_view::set();
    assert_eq!(pages(), [true, false, false, false, true, false]);
}
