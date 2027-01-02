use super::super::popout::fake;
use super::super::{DocKind, Shell};
use super::*;
use egui::{Context, Event, OutputCommand, ViewportId};
use serde_json::{Value, json};

fn row(width: f32) -> Rect {
    Rect::from_min_size(Pos2::ZERO, vec2(width, HEIGHT))
}

fn all(at: &Places) -> Vec<Rect> {
    let mut parts = at.buttons.clone();
    parts.push(at.tabs);
    parts.extend([at.variant, at.search, at.updates, at.preferences, at.panels].into_iter().flatten());
    parts
}

#[test]
fn the_parts_fit_side_by_side_at_every_width() {
    for width in [800.0, 900.0, 1100.0, 1280.0, 1600.0, 2560.0] {
        for (main, variant, full) in [(true, true, false), (true, false, false), (true, true, true), (false, false, false)] {
            let at = places(row(width), main, variant, full);
            let parts = all(&at);
            for (i, a) in parts.iter().enumerate() {
                assert!(row(width).contains_rect(*a), "{width}: {a:?}");
                for b in &parts[i + 1..] {
                    assert!(!a.intersects(*b) || a.right() == b.left() || b.right() == a.left(), "{width}: {a:?} {b:?}");
                }
            }
            assert_eq!(at.buttons.len(), if main { 4 } else { 3 });
            assert!(at.tabs.width() >= 280.0, "{width}: tabs {}", at.tabs.width());
            let after = [at.variant, at.search, at.updates, at.panels].into_iter().flatten().map(|r| r.left()).fold(width, f32::min);
            assert!(after - at.tabs.right() >= DRAG, "{width}: nothing left to drag the window by");
        }
    }
}

#[test]
fn a_narrow_row_gives_the_tabs_the_room() {
    let wide = places(row(1440.0), true, true, false);
    assert_eq!(wide.search.map(|r| r.width()), Some(SEARCH));
    assert!(wide.variant.is_some());
    let narrow = places(row(800.0), true, true, false);
    assert_eq!(narrow.search.map(|r| r.width()), Some(BUTTON), "the icon alone");
    assert_eq!(narrow.variant, None);
    assert!(narrow.preferences.is_some() && narrow.updates.is_some());
}

#[test]
fn full_screen_leaves_no_room_for_the_window_buttons() {
    let windowed = places(row(1280.0), true, true, false);
    let full = places(row(1280.0), true, true, true);
    assert_eq!(windowed.buttons[0].left(), LIGHTS);
    assert_eq!(full.buttons[0].left(), EDGE);
    assert_eq!(full.tabs.width(), windowed.tabs.width() + LIGHTS - EDGE);
}

#[test]
fn a_double_click_follows_the_mac_setting() {
    assert_eq!(double_click_action(None), Some(WindowAction::Toggle));
    assert_eq!(double_click_action(Some("Maximize\n")), Some(WindowAction::Toggle));
    assert_eq!(double_click_action(Some("Minimize\n")), Some(WindowAction::Minimize));
    assert_eq!(double_click_action(Some("None\n")), None);
}

/// A Mac window with the LED board example open.
struct Rig {
    ctx: Context,
    shell: Shell,
    /// What the last passes asked for.
    asked: Vec<&'static str>,
    sent: Vec<ViewportCommand>,
    /// Where the rest of the window starts.
    below: f32,
    text: Vec<(String, Rect)>,
    paths: Vec<Rect>,
}

impl Rig {
    fn new() -> Self {
        let ctx = fake::context();
        ctx.set_os(egui::os::OperatingSystem::Mac);
        let mut shell = Shell::new(&ctx, None);
        let steps: Vec<Value> = serde_json::from_str(include_str!("../../../../../examples/led-board/design.json")).unwrap();
        for s in steps.iter().filter(|s| !s["command"].as_str().unwrap().starts_with("export.")) {
            shell.session.run(s["command"].as_str().unwrap(), s["params"].clone()).unwrap();
        }
        shell.rebuild_docs();
        shell.home.active = false;
        shell.active = shell.docs.iter().position(|d| d.kind == DocKind::Schematic).unwrap();
        let mut rig = Self { ctx, shell, asked: vec![], sent: vec![], below: 0.0, text: vec![], paths: vec![] };
        (0..3).for_each(|_| rig.pass(vec![]));
        rig
    }

    fn pass(&mut self, events: Vec<Event>) {
        let shell = &mut self.shell;
        let (asked, below) = (&mut self.asked, &mut self.below);
        let mut out = self.ctx.run_ui(fake::main(events, false), |ui| {
            panel(ui, "doc_tabs", |ui| asked.extend(shell.top_row_contents(ui)));
            *below = ui.available_rect_before_wrap().top();
        });
        self.paths = out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Path(p) if !p.points.is_empty() => {
                let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
                for q in &p.points {
                    (x0, y0, x1, y1) = (x0.min(q.x), y0.min(q.y), x1.max(q.x), y1.max(q.y));
                }
                Some(Rect::from_min_max(pos2(x0, y0), pos2(x1, y1)))
            }
            _ => None,
        }).collect();
        out.textures_delta.clear();
        self.text = fake::text(&out.shapes);
        assert!(!out.platform_output.commands.iter().any(|c| matches!(c, OutputCommand::CopyText(_))));
        if let Some(v) = out.viewport_output.get(&ViewportId::ROOT) {
            self.sent.extend(v.commands.iter().cloned());
        }
    }

    fn click(&mut self, at: Pos2) -> Vec<&'static str> {
        self.asked.clear();
        fake::click(at).into_iter().for_each(|e| self.pass(e));
        std::mem::take(&mut self.asked)
    }

    fn drag(&mut self, from: Pos2, to: Pos2) -> bool {
        self.sent.clear();
        fake::drag(from, to).into_iter().for_each(|e| self.pass(e));
        self.sent.contains(&ViewportCommand::StartDrag)
    }

    fn at(&self) -> Places {
        places(row(fake::MAIN.width()), true, true, false)
    }

    /// An empty place of the row, between the tabs and the right-hand buttons.
    fn empty(&self) -> Pos2 {
        pos2(self.at().tabs.right() + DRAG / 2.0, HEIGHT / 2.0)
    }
}

#[test]
fn each_button_asks_for_its_command() {
    let mut rig = Rig::new();
    let at = rig.at();
    let buttons = at.buttons.iter().copied().chain([at.search, at.updates, at.preferences].into_iter().flatten());
    let wanted = ["app.home", "app.save", "edit.undo", "app.search_tools", "help.check_for_updates", "app.preferences"];
    // Nothing has been undone, so Redo is off.
    let redo = at.buttons[3];
    assert_eq!(rig.click(redo.center()), Vec::<&str>::new());
    for (rect, command) in buttons.filter(|r| *r != redo).zip(wanted) {
        assert_eq!(rig.click(rect.center()), [command], "{command}");
    }
    rig.shell.engine_now("edit.undo", json!({})).unwrap();
    assert_eq!(rig.click(redo.center()), ["edit.redo"]);
}

#[test]
fn the_rest_of_the_window_starts_under_the_row() {
    let mut rig = Rig::new();
    assert_eq!(rig.below, HEIGHT);
    let home = rig.at().buttons[0].center().x;
    assert_eq!(rig.click(pos2(home, HEIGHT + 2.0)), Vec::<&str>::new(), "a click under the row is not on it");
    assert!(movable(&rig.ctx, row(fake::MAIN.width())));
    rig.pass(vec![Event::PointerMoved(pos2(home, HEIGHT / 2.0))]);
    assert!(!movable(&rig.ctx, row(fake::MAIN.width())), "macOS must not move the window by what is in the row");
}

#[test]
fn only_an_empty_place_moves_the_window() {
    let mut rig = Rig::new();
    let empty = rig.empty();
    assert!(rig.drag(empty, empty + vec2(-60.0, 5.0)), "a drag on the empty row");
    assert!(!rig.ctx.input(|i| i.pointer.any_down()), "the press is let go of, as the system took it");
    let at = rig.at();
    let button = at.buttons[1].center();
    assert!(!rig.drag(button, button + vec2(60.0, 0.0)), "a drag from a button");
    let tab = rig.text.iter().find(|t| t.1.center().y < HEIGHT && t.1.left() > at.tabs.left()).expect("a tab").1.center();
    assert!(!rig.drag(tab, tab + vec2(90.0, 0.0)), "a drag from a tab");
}

#[test]
fn a_double_click_on_the_empty_row_zooms() {
    let mut rig = Rig::new();
    let empty = rig.empty();
    rig.sent.clear();
    rig.click(empty);
    rig.click(empty);
    assert!(rig.sent.contains(&ViewportCommand::Maximized(true)), "{:?}", rig.sent);
}

#[test]
fn unsaved_changes_show_on_the_tab_not_as_a_star() {
    let mut rig = Rig::new();
    let dir = std::env::temp_dir().join(format!("cc-top-row-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    rig.shell.session.track_document_saves();
    rig.shell.engine_now("project.save", json!({"path": dir.join("Led.ccprj")})).unwrap();
    rig.shell.rebuild_docs();
    rig.shell.engine_now("sch.sheet.add", json!({"name": "New"})).unwrap();
    rig.shell.rebuild_docs();
    rig.pass(vec![]);
    let _ = std::fs::remove_dir_all(&dir);
    let changed: Vec<String> = rig.shell.docs.iter().filter(|d| rig.shell.document_changed(d.kind, d.page)).map(|d| d.name.clone()).collect();
    assert!(!changed.is_empty());
    assert!(changed.iter().all(|name| rig.text.iter().any(|t| t.0 == *name)), "{changed:?} {:?}", rig.text);
    assert!(rig.text.iter().all(|t| !t.0.ends_with(" *")), "{:?}", rig.text);
}

#[test]
fn the_front_tab_is_scrolled_into_view_when_the_tabs_do_not_fit() {
    let mut rig = Rig::new();
    for n in 0..8 {
        rig.shell.engine_now("sch.sheet.add", json!({"name": format!("Sheet number {n}")})).unwrap();
    }
    rig.shell.rebuild_docs();
    let last = rig.shell.docs.len() - 1;
    rig.shell.active = last;
    (0..30).for_each(|_| rig.pass(vec![]));
    let at = rig.at();
    let name = rig.shell.docs[last].name.clone();
    let shown = rig.text.iter().find(|t| t.0 == name).expect("its tab");
    assert!(at.tabs.contains_rect(shown.1), "{:?} not in {:?}", shown.1, at.tabs);
    // The buttons on the right are still reached.
    assert_eq!(rig.click(at.preferences.unwrap().center()), ["app.preferences"]);
}

#[test]
fn no_arrows_with_two_tabs() {
    let mut rig = Rig::new();
    rig.pass(vec![]);
    let at = rig.at();
    assert!(rig.paths.iter().all(|r| !at.tabs.intersects(*r)), "two tabs fit without scroll arrows");
    assert_eq!(hidden_sides(at.tabs.width(), at.tabs.width(), 0.0), (false, false));
}

#[test]
fn the_arrows_scroll_the_tabs_one_at_a_time() {
    let mut rig = Rig::new();
    for n in 0..20 {
        rig.shell.engine_now("sch.sheet.add", json!({"name": format!("Sheet number {n}")})).unwrap();
    }
    rig.shell.rebuild_docs();
    rig.shell.active = 0;
    (0..20).for_each(|_| rig.pass(vec![]));
    let at = rig.at();
    assert!(rig.paths.iter().any(|r| at.tabs.intersects(*r)), "an arrow for the tabs hidden to the right");
    let first = rig.shell.docs[0].name.clone();
    let before = rig.text.iter().find(|t| t.0 == first).expect("the first tab").1;
    let right = pos2(at.tabs.right() - ARROW / 2.0 - 2.0, at.tabs.center().y);
    rig.click(right);
    for _ in 0..10 {
        rig.pass(vec![]);
    }
    let after = rig.text.iter().find(|t| t.0 == first).expect("the first tab").1;
    assert!(after.left() < before.left(), "the arrow brought the next tab into view: {:?} -> {:?}", before, after);
}

#[test]
fn the_active_tab_lies_in_view_with_twenty_tabs() {
    let mut rig = Rig::new();
    for n in 0..20 {
        rig.shell.engine_now("sch.sheet.add", json!({"name": format!("Many {n}")})).unwrap();
    }
    rig.shell.rebuild_docs();
    let last = rig.shell.docs.len() - 1;
    rig.shell.active = last;
    (0..10).for_each(|_| rig.pass(vec![]));
    let at = rig.at();
    let name = rig.shell.docs[last].name.clone();
    let shown = rig.text.iter().find(|t| t.0 == name).expect("its tab");
    assert!(at.tabs.contains_rect(shown.1), "{:?} not in {:?}", shown.1, at.tabs);
}
