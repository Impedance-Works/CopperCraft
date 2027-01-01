//! The macOS menu bar. On macOS the File, Edit, View... menus live in the system menu bar, built
//! from the same `ui/menus/*.txt` data as the in-window bar (which is then hidden); Windows and
//! Linux keep the in-window bar. The menus follow the active document type and are rebuilt when it
//! changes. Choosing an entry runs the same command id as the in-window menu.
//!
//! Items not built yet are disabled and end in " (Soon)"; a release has none. A direct shortcut with Cmd (Ctrl in our
//! keymap) or a function key becomes the item's key equivalent; chords and single keys (P, W) stay
//! in our keymap and are written in the title ("Wire    P, W"). Dev: `COPPERCRAFT_NATIVE_MENU=out.json`
//! writes the menu tree both document types would get (any OS), for the test and for checking.

use super::outline::Node;
use super::{DocKind, Shell, keys::{Keys, is_cmd_w}, soon};
use coppercraft_keymap::Context;
use serde_json::{Value, json};
use solidcraft_ui_kit::Item;
use solidcraft_ui_kit::window_chrome::native_menu::MenuBar;

/// The last Cmd+W: when it came and whether Close Document already ran for it (the menu did).
static CMD_W: std::sync::Mutex<Option<(std::time::Instant, bool)>> = std::sync::Mutex::new(None);
/// A window close request this frame was a Cmd+W and has been turned into Close Document.
static SWALLOWED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const CMD_W_WINDOW: std::time::Duration = std::time::Duration::from_millis(500);

/// Remember a Cmd+W in this frame's raw input (the key reached us, not the menu).
pub(super) fn note_cmd_w(events: &[egui::Event]) {
    let w = events.iter().any(|e| matches!(e, egui::Event::Key { key, pressed: true, modifiers, .. } if is_cmd_w(*key, modifiers)));
    if w {
        *CMD_W.lock().unwrap_or_else(|e| e.into_inner()) = Some((std::time::Instant::now(), false));
    }
}

/// Whether a close request at `now` follows a Cmd+W stamped `at`, and if Close Document still has to run.
fn cmd_w_close(at: Option<(std::time::Instant, bool)>, now: std::time::Instant) -> Option<bool> {
    at.filter(|(t, _)| now.saturating_duration_since(*t) <= CMD_W_WINDOW).map(|(_, handled)| !handled)
}

/// True when this frame's close request is the swallowed Cmd+W: recovery must not prompt for it.
pub(super) fn close_swallowed() -> bool {
    SWALLOWED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Keys the system or a focused text field needs for itself.
const RESERVED: &[&str] = &["C", "X", "V", "A", "Z", "Y", "Q", "H", "M", ","];

/// The key equivalent for a command's one-stroke shortcut, such as "Cmd+Shift+S" or "F5".
fn accelerator(keys: &Keys, command: &str, ctx: Context, used: &mut Vec<String>) -> Option<String> {
    if command == "window.close_document" {
        used.push("Cmd+W".into());
        return Some("Cmd+W".into());
    }
    let b = keys.map.bindings.iter().filter(|b| b.command == command && (b.context == ctx || b.context == Context::Any)).find(|b| b.keys.len() == 1)?;
    let s = &b.keys[0];
    let mut key = s.to_string();
    for p in ["Ctrl+", "Shift+", "Alt+"] {
        if let Some(rest) = key.strip_prefix(p) {
            key = rest.to_string();
        }
    }
    let key = key.to_ascii_uppercase();
    let function = key.len() >= 2 && key.starts_with('F') && key[1..].parse::<u8>().is_ok_and(|n| (1..=12).contains(&n));
    let plain = key.len() == 1 && key.chars().all(|c| c.is_ascii_alphanumeric());
    if (s.ctrl && key == "W") || !(function || plain) || (!function && !s.ctrl) || (s.ctrl && RESERVED.contains(&key.as_str())) {
        return None;
    }
    let mut out = String::new();
    for (on, name) in [(s.ctrl, "Cmd+"), (s.shift, "Shift+"), (s.alt, "Alt+")] {
        if on {
            out.push_str(name);
        }
    }
    out.push_str(&key);
    if used.contains(&out) {
        return None;
    }
    used.push(out.clone());
    Some(out)
}

fn item(node: &Node, path: &str, keys: &Keys, ctx: Context, used: &mut Vec<String>) -> Item {
    if node.separator {
        return Item::sep();
    }
    let label = node.label.as_str();
    if !node.children.is_empty() {
        let mut m = Item::action(&format!("menu.{path}"), label, "");
        m.children = node.children.iter().enumerate().map(|(i, c)| item(c, &format!("{path}.{i}"), keys, ctx, used)).collect();
        return m;
    }
    let Some(c) = node.command.as_deref() else { return Item::heading(label) };
    let ok = soon::works(c, ctx);
    let mut it = Item::action(c, &if ok { label.to_string() } else { format!("{label} (Soon)") }, "").on(ok);
    if let Some(a) = accelerator(keys, c, ctx, used).filter(|_| ok) {
        it.shortcut = a;
    } else if let Some(k) = keys.shortcut(c, ctx) {
        it.label = format!("{}    {}", it.label, k.replace(',', ", "));
    }
    it
}

/// Tick the `open` panels in View > Panels. The kit's native items have no check mark, so it is
/// written in the title; the other rows get a gap as wide as the mark in the system menu font.
fn tick_panels(items: &mut [Item], open: &[String]) {
    let panels = items.iter().any(|i| i.id.starts_with("view.panel."));
    for i in items {
        tick_panels(&mut i.children, open);
        if panels && !i.is_sep() {
            i.label.insert_str(0, if open.contains(&i.id) { "\u{2713} " } else { "\u{2003}\u{2009}" });
        }
    }
}

/// Tick View > Frame Times when the timer is shown.
fn tick_frame_times(items: &mut [Item]) {
    for i in items {
        tick_frame_times(&mut i.children);
        if !i.is_sep() && i.id.as_str() == super::frame_times::COMMAND {
            i.label.insert_str(0, if super::frame_times::ticked(&i.id) { "\u{2713} " } else { "\u{2003}\u{2009}" });
        }
    }
}

/// The bar for one document type: the app menu, then each menu of `menus`.
pub fn bar(menus: &[Node], keys: &Keys, ctx: Context) -> MenuBar {
    let mut used = vec!["Cmd+,".to_string(), "Cmd+Q".to_string()];
    MenuBar {
        title: "CopperCraft".into(),
        version: crate::version::label().into(),
        app: vec![Item::action("app.preferences", "Preferences\u{2026}", "").key("Cmd+,")],
        quit: Item::action("app.exit", "Quit CopperCraft", "").key("Cmd+Q"),
        menus: menus.iter().enumerate().map(|(i, m)| item(m, &i.to_string(), keys, ctx, &mut used)).collect(),
    }
}

fn dump_item(i: &Item) -> Value {
    if i.is_sep() {
        return json!("-");
    }
    let mut v = json!({"id": i.id, "label": i.label, "enabled": i.enabled});
    if !i.shortcut.is_empty() {
        v["shortcut"] = json!(i.shortcut);
    }
    if !i.children.is_empty() {
        v["children"] = i.children.iter().map(dump_item).collect();
    }
    v
}

/// The bar as JSON: what a test (or a person) can check without seeing the system menu bar.
pub fn dump(bar: &MenuBar) -> Value {
    json!({
        "title": bar.title,
        "app": bar.app.iter().map(dump_item).collect::<Vec<_>>(),
        "quit": dump_item(&bar.quit),
        "menus": bar.menus.iter().map(dump_item).collect::<Vec<_>>(),
    })
}

/// Which menu bar a document shows: the editor's, or the library editor's on a part's symbol
/// (Schematic Library) or footprint (PCB Library) tab.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuSet {
    Schematic,
    Pcb,
    SchLib,
    PcbLib,
}

impl MenuSet {
    /// The set for a document of `kind`; `in_part` is true on a part's tab (its symbol is a
    /// schematic-kind document, its footprint a board-kind one), false on sheets and boards.
    pub fn of(kind: DocKind, in_part: bool) -> Self {
        match (in_part, kind) {
            (true, DocKind::Schematic) => Self::SchLib,
            (true, DocKind::Pcb) => Self::PcbLib,
            (false, DocKind::Schematic) => Self::Schematic,
            (false, DocKind::Pcb) => Self::Pcb,
        }
    }

    /// The keymap context its shortcuts are shown for.
    pub fn context(self) -> Context {
        match self {
            Self::Schematic | Self::SchLib => Context::Schematic,
            Self::Pcb | Self::PcbLib => Context::Pcb,
        }
    }
}

#[cfg(target_os = "macos")]
struct InstalledMenu {
    kind: MenuSet,
    _bar: solidcraft_ui_kit::window_chrome::native_menu::NativeMenu,
    entries: solidcraft_ui_kit::window_chrome::native_menu::MenuTable,
    recent: Vec<std::path::PathBuf>,
}

#[cfg(target_os = "macos")]
fn menu_events(ctx: &egui::Context) -> Vec<muda::MenuEvent> {
    use std::sync::{Mutex, OnceLock, mpsc::{Receiver, sync_channel}};
    static EVENTS: OnceLock<Mutex<Receiver<muda::MenuEvent>>> = OnceLock::new();

    EVENTS.get_or_init(|| {
        // Muda installs its process callback once. A temporary receiver owned by
        // the old menu bar would disappear as soon as an editor changes.
        let (sender, receiver) = sync_channel(64);
        let ctx = ctx.clone();
        muda::MenuEvent::set_event_handler(Some(move |event| {
            let _ = sender.try_send(event);
            ctx.request_repaint();
        }));
        Mutex::new(receiver)
    }).lock().unwrap_or_else(|e| e.into_inner()).try_iter().take(64).collect()
}

/// The system menu bar while it lives, and the document type it was built for.
#[derive(Default)]
pub struct Native {
    #[cfg(target_os = "macos")]
    menu: Option<InstalledMenu>,
    #[cfg(target_os = "macos")]
    changed: bool,
    dumped: bool,
    #[cfg(target_os = "macos")]
    can_update: Option<bool>,
}

impl Shell {
    /// Whether this app carries an updater, and it runs.
    #[cfg(target_os = "macos")]
    pub(super) fn updating(&self) -> bool {
        self.native.can_update == Some(true)
    }

    pub(super) fn invalidate_native_menu(&mut self) {
        #[cfg(target_os = "macos")]
        {
            self.native.changed = true;
        }
    }

    /// The menu set the active document shows.
    pub(super) fn menu_set(&self) -> MenuSet {
        MenuSet::of(self.kind(), self.in_part_tab())
    }

    pub(super) fn menus_of(&self, set: MenuSet) -> &[Node] {
        match set {
            MenuSet::Schematic => &self.ui.sch_menus,
            MenuSet::Pcb => &self.ui.pcb_menus,
            MenuSet::SchLib => &self.ui.schlib_menus,
            MenuSet::PcbLib => &self.ui.pcblib_menus,
        }
    }

    fn native_bar(&self, set: MenuSet) -> MenuBar {
        let mut bar = bar(self.menus_of(set), &self.keys, set.context());
        tick_panels(&mut bar.menus, &self.open_panels);
        tick_frame_times(&mut bar.menus);
        #[cfg(target_os = "macos")]
        if self.updating() {
            bar.app.push(Item::action("app.check_updates", "Check for Updates…", ""));
        }
        bar
    }

    /// Once a frame: dev dump, then (macOS) rebuild the menus when the document type changes and
    /// run the entries chosen.
    /// Cmd+W must close the document, never the window: a close request right after one is turned
    /// into Close Document (once), and logged so a terminal shows this path ran.
    pub(super) fn cmd_w_guard(&mut self, ctx: &egui::Context) {
        SWALLOWED.store(false, std::sync::atomic::Ordering::Relaxed);
        if !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        let at = CMD_W.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(run) = cmd_w_close(at, std::time::Instant::now()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            SWALLOWED.store(true, std::sync::atomic::Ordering::Relaxed);
            eprintln!("COPPERCRAFT: Cmd+W close request turned into Close Document");
            if run && self.annotation.is_none() {
                self.dispatch("window.close_document");
            }
        }
    }

    /// Process native menus and return whether the system menu bar is installed.
    pub(super) fn native_menu_frame(&mut self, ctx: &egui::Context) -> bool {
        if !self.native.dumped
            && let Some(path) = std::env::var_os("COPPERCRAFT_NATIVE_MENU")
        {
            self.native.dumped = true;
            let both = json!({"schematic": dump(&self.native_bar(MenuSet::Schematic)), "pcb": dump(&self.native_bar(MenuSet::Pcb)), "schlib": dump(&self.native_bar(MenuSet::SchLib)), "pcblib": dump(&self.native_bar(MenuSet::PcbLib))});
            let _ = std::fs::write(path, serde_json::to_string_pretty(&both).unwrap_or_default());
        }
        #[cfg(target_os = "macos")]
        {
            use solidcraft_ui_kit::window_chrome::native_menu::{MenuTable, NativeMenu};
            if std::env::var_os("COPPERCRAFT_MENU").is_some() || super::recovery::automated() || crate::splash::headless() {
                return false;
            }
            self.native.can_update.get_or_insert_with(|| coppercraft_update::channel(super::prefs::get().update_channel).is_some_and(coppercraft_update::start));
            // Resolve the queued keys with the bar that produced them before a tab
            // switch or keymap change replaces its menu table.
            let events = menu_events(ctx);
            let chosen: Vec<_> = self.native.menu.as_ref().map(|menu| {
                events.iter().filter_map(|event| menu.entries.find(event.id.as_ref()))
                    .map(|(id, _)| {
                        let recent = super::file_menu::recent_entry_index(id).and_then(|i| menu.recent.get(i)).cloned();
                        (id.to_owned(), recent)
                    }).collect()
            }).unwrap_or_default();
            for (id, recent) in chosen {
                if self.annotation.is_some() && id != "app.exit" {
                    continue;
                }
                if let Some(path) = recent {
                    self.guard(super::recovery::After::Open(path));
                    continue;
                }
                if id == "window.close_document" {
                    *CMD_W.lock().unwrap_or_else(|e| e.into_inner()) = Some((std::time::Instant::now(), true));
                }
                if id == "app.check_updates" {
                    self.check_for_updates();
                } else if super::keys::is_save_shortcut(&id) {
                    if !self.prefs_capturing() {
                        self.queue_key_save(ctx, id, None);
                    }
                } else {
                    self.dispatch(&id);
                }
            }
            self.sync_recent_menus();
            let kind = self.menu_set();
            if self.native.changed || self.native.menu.as_ref().is_none_or(|menu| menu.kind != kind) {
                // Only one AppKit menu may be installed. The event relay remains
                // live while the native menu is dropped and replaced.
                self.native.menu = None;
                let bar = self.native_bar(kind);
                let mut entries = MenuTable::default();
                entries.layout(&bar);
                match NativeMenu::new(&bar, ctx) {
                    Ok(bar) => {
                        self.native.menu = Some(InstalledMenu { kind, _bar: bar, entries, recent: self.home.recent().to_vec() });
                        self.native.changed = false;
                    }
                    Err(error) => self.messages.push(format!("menu bar: {error}")),
                }
            }
            self.native.menu.is_some()
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = ctx;
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::outline::Ui;

    fn flat(items: &[Value], out: &mut Vec<(String, String, bool)>) {
        for i in items {
            if let Some(c) = i.get("children").and_then(Value::as_array) {
                flat(c, out);
            } else if *i != "-" {
                out.push((i["id"].as_str().unwrap_or_default().into(), i["label"].as_str().unwrap_or_default().into(), i["enabled"].as_bool().unwrap_or(false)));
            }
        }
    }

    fn nodes(ns: &[Node], out: &mut Vec<(String, String)>) {
        for n in ns {
            if !n.children.is_empty() {
                nodes(&n.children, out);
            } else if let Some(c) = &n.command {
                out.push((c.clone(), n.label.clone()));
            }
        }
    }

    #[test]
    fn the_native_menu_matches_the_menu_data() {
        let ui = Ui::load();
        let keys = Keys::altium();
        for (menus, ctx) in [(&ui.sch_menus, Context::Schematic), (&ui.pcb_menus, Context::Pcb)] {
            let d = dump(&bar(menus, &keys, ctx));
            let tops: Vec<&str> = d["menus"].as_array().unwrap().iter().map(|m| m["label"].as_str().unwrap()).collect();
            assert_eq!(tops, menus.iter().map(|m| m.label.as_str()).collect::<Vec<_>>());
            let (mut got, mut want) = (vec![], vec![]);
            flat(d["menus"].as_array().unwrap(), &mut got);
            nodes(menus, &mut want);
            assert_eq!(got.len(), want.len());
            for ((id, label, enabled), (cmd, text)) in got.iter().zip(&want) {
                assert_eq!(id, cmd);
                assert_eq!(*enabled, soon::works(cmd, ctx), "{cmd}");
                assert!(label.starts_with(text.as_str()), "{label} vs {text}");
                assert_eq!(label.contains(" (Soon)"), !soon::works(cmd, ctx), "{label}");
            }
            assert_eq!(d["app"][0]["shortcut"], "Cmd+,");
            assert_eq!(d["quit"]["id"], "app.exit");
        }
    }

    #[test]
    fn ticked_menu_rows_are_selected_for_screen_readers() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.open_panels = vec!["view.panel.log".into()];
        let rows = shell.menus_of(MenuSet::Pcb).iter().flat_map(|m| &m.children).find(|n| n.label == "Panels").unwrap();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 1200.0));
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
            super::super::show_entries(ui, &rows.children, &mut None, &shell.keys, Context::Pcb, &shell.open_panels);
        });
        out.textures_delta.clear();
        let update = out.platform_output.accesskit_update.expect("accesskit update");
        let node = |label: &str| update.nodes.iter().find_map(|(_, n)| (n.label() == Some(label)).then_some(n)).unwrap_or_else(|| panic!("{label} has no accessibility node"));
        assert_eq!(node("Log").toggled(), Some(egui::accesskit::Toggled::True), "an open panel is ticked");
        assert_eq!(node("Projects").toggled(), Some(egui::accesskit::Toggled::False), "a closed panel is not ticked");
        assert!(node("Snippets").is_disabled(), "a Soon row is disabled");
    }

    /// Only an open panel and the frame timer have the tick, and only a panel that is not built says Soon.
    #[test]
    fn view_panels_ticks_the_open_panels() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.open_panels = vec!["view.panel.log".into()];
        for set in [MenuSet::Schematic, MenuSet::Pcb, MenuSet::SchLib, MenuSet::PcbLib] {
            let mut rows = vec![];
            flat(dump(&shell.native_bar(set))["menus"].as_array().unwrap(), &mut rows);
            assert_eq!(rows.iter().filter(|r| r.1.contains('\u{2713}')).map(|r| r.0.as_str()).collect::<Vec<_>>(), ["view.panel.log", "view.frame_times"], "{set:?}");
            let soon: Vec<_> = rows.iter().filter(|r| r.0.starts_with("view.panel.") && !r.2).map(|r| r.0.as_str()).collect();
            assert_eq!(soon, ["view.panel.snippets", "view.panel.todo"], "{set:?}");
        }
        // The in-window menu: one tick (a line of three points) and two Soon badges.
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let rows = shell.menus_of(MenuSet::Pcb).iter().flat_map(|m| &m.children).find(|n| n.label == "Panels").unwrap();
            super::super::show_entries(ui, &rows.children, &mut None, &shell.keys, Context::Pcb, &shell.open_panels);
        });
        out.textures_delta.clear();
        let ticks = out.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Path(p) if p.points.len() == 3)).count();
        let soon = super::super::popout::fake::text(&out.shapes).iter().filter(|t| t.0 == "Soon").count();
        assert_eq!((ticks, soon), (1, 2));
    }

    /// View > Panels of a release, in the native menu and in the window: every built panel, no other.
    #[test]
    fn a_release_lists_only_the_built_panels() {
        let panels = |shell: &Shell, set| {
            let mut rows = vec![];
            flat(dump(&shell.native_bar(set))["menus"].as_array().unwrap(), &mut rows);
            let native: Vec<_> = rows.into_iter().map(|r| r.0).filter(|id| id.starts_with("view.panel.")).collect();
            let menu = shell.menus_of(set).iter().flat_map(|m| &m.children).find(|n| n.label == "Panels").unwrap();
            let ctx = egui::Context::default();
            let mut out = ctx.run_ui(Default::default(), |ui| super::super::show_entries(ui, &menu.children, &mut None, &shell.keys, set.context(), &[]));
            out.textures_delta.clear();
            let window: Vec<_> = super::super::popout::fake::text(&out.shapes).into_iter().map(|t| t.0).collect();
            (native, window)
        };
        let sets = [MenuSet::Schematic, MenuSet::Pcb, MenuSet::SchLib, MenuSet::PcbLib];
        let dev = Shell::new(&egui::Context::default(), None);
        let all = sets.map(|set| panels(&dev, set));
        let _view = soon::release_view::set();
        let release = Shell::new(&egui::Context::default(), None);
        for (set, (mut native, window)) in sets.into_iter().zip(all) {
            let unbuilt = ["Snippets", "To-Do", "Soon"];
            assert!(unbuilt.iter().all(|u| window.iter().any(|t| t == u)), "{set:?}: {window:?}");
            native.retain(|id| id != "view.panel.snippets" && id != "view.panel.todo");
            let (kept, window) = panels(&release, set);
            assert_eq!(kept, native, "{set:?}");
            assert!(window.len() >= kept.len() && !unbuilt.iter().any(|u| window.iter().any(|t| t == u)), "{set:?}: {window:?}");
        }
    }

    /// Draw the board's View menu in `screen`, returning its text, outer rect, widest row and frame width.
    fn draw_view_menu(screen: egui::Rect) -> (Vec<(String, egui::Rect)>, egui::Rect, f32, f32) {
        let shell = Shell::new(&egui::Context::default(), None);
        let menu = shell.menus_of(MenuSet::Pcb).iter().find(|n| n.label == "View").unwrap();
        let ctx = egui::Context::default();
        let (mut frame_rect, mut widest, mut margin) = (egui::Rect::NOTHING, 0.0_f32, 0.0_f32);
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
            let frame = egui::Frame::menu(ui.style()).show(ui, |ui| {
                margin = egui::Frame::menu(ui.style()).total_margin().sum().x;
                let shortcut = |c: &str, path: Option<&str>| shell.keys.column(c, Context::Pcb, path);
                let built = |c: &str| soon::works(c, Context::Pcb);
                for e in &menu.children {
                    let w = match &e.command {
                        Some(c) => soon::row_width(ui, &e.label, shortcut(c, e.attr("path")).as_deref(), built(c)),
                        None => soon::row_width(ui, &e.label, None, true),
                    };
                    widest = widest.max(w);
                }
                super::super::show_entries(ui, &menu.children, &mut None, &shell.keys, Context::Pcb, &shell.open_panels);
            });
            frame_rect = frame.response.rect;
        });
        out.textures_delta.clear();
        (super::super::popout::fake::text(&out.shapes), frame_rect, widest, margin)
    }

    #[test]
    fn board_view_menu_rows_line_up_and_fit_their_widest_row() {
        let (text, frame, widest, margin) = draw_view_menu(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 2400.0)));
        assert!(frame.width() <= widest + margin + 1.0, "menu is {} wide, widest row {widest} plus frame {margin}", frame.width());
        let shell = Shell::new(&egui::Context::default(), None);
        let rows = &shell.menus_of(MenuSet::Pcb).iter().find(|n| n.label == "View").unwrap().children;
        let (mut left, mut last_y) = (None::<f32>, None::<f32>);
        for e in rows {
            if e.separator {
                last_y = None;
                continue;
            }
            let (_, r) = text.iter().find(|(t, _)| t == &e.label).unwrap_or_else(|| panic!("{} not drawn", e.label));
            if let Some(x) = left {
                assert!((r.left() - x).abs() < 0.01, "{} starts at {}, not {x}", e.label, r.left());
            } else {
                left = Some(r.left());
            }
            if let Some(y) = last_y {
                assert!((r.top() - y - 22.0).abs() < 0.01, "{} row is {} high", e.label, r.top() - y);
            }
            last_y = Some(r.top());
        }
    }

    #[test]
    fn a_short_window_scrolls_the_board_view_menu() {
        let (_, short, _, _) = draw_view_menu(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 400.0)));
        assert!(short.top() >= 0.0 && short.bottom() <= 400.0 + 1.0, "menu {short:?} leaves the 400 point window");
        let (_, tall, _, _) = draw_view_menu(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 2400.0)));
        assert!(tall.height() > short.height() + 100.0, "a menu that fits keeps its full height");
    }

    #[test]
    fn named_keys_show_as_people_read_them() {
        let keys = Keys::altium();
        assert_eq!(keys.column("view.zoom_in", Context::Pcb, None).as_deref(), Some("Page Up"));
        assert_eq!(keys.shortcut("view.zoom_in", Context::Pcb).as_deref(), Some("Page Up"));
        assert_eq!(keys.column("view.zoom_out", Context::Pcb, None).as_deref(), Some("Page Down"));
        assert_eq!(keys.column("edit.delete", Context::Pcb, None).as_deref(), Some("Delete"));
        assert_eq!(keys.column("app.cancel", Context::Pcb, None).as_deref(), Some("Esc"));
    }

    #[test]
    fn a_release_has_no_soon_in_the_native_menu() {
        let _view = soon::release_view::set();
        let s = Shell::new(&egui::Context::default(), None);
        for (menus, ctx) in [(&s.ui.sch_menus, Context::Schematic), (&s.ui.pcb_menus, Context::Pcb), (&s.ui.schlib_menus, Context::Schematic), (&s.ui.pcblib_menus, Context::Pcb)] {
            let mut items = vec![];
            flat(dump(&bar(menus, &s.keys, ctx))["menus"].as_array().unwrap(), &mut items);
            assert!(items.len() > 50 && items.iter().all(|(_, label, on)| *on && !label.contains("Soon")), "{items:?}");
        }
    }

    #[test]
    fn chords_are_in_the_title_and_cmd_shortcuts_are_key_equivalents() {
        let ui = Ui::load();
        let keys = Keys::altium();
        let d = dump(&bar(&ui.pcb_menus, &keys, Context::Pcb));
        let mut all = vec![];
        flat(d["menus"].as_array().unwrap(), &mut all);
        assert!(all.iter().any(|(_, l, _)| l.contains("    P, ")), "a placing chord shows in its title");
        // No two items share a key equivalent, and none takes a text field's own keys.
        let mut seen = vec![];
        fn walk(v: &[Value], seen: &mut Vec<String>) {
            for i in v {
                if let Some(s) = i.get("shortcut").and_then(Value::as_str) {
                    assert!(!seen.contains(&s.to_string()), "{s} twice");
                    assert!(!["Cmd+C", "Cmd+V", "Cmd+X", "Cmd+A", "Cmd+Z"].contains(&s), "{s}");
                    seen.push(s.into());
                }
                if let Some(c) = i.get("children").and_then(Value::as_array) {
                    walk(c, seen);
                }
            }
        }
        walk(d["menus"].as_array().unwrap(), &mut seen);
        assert!(seen.iter().any(|s| s.starts_with("Cmd+")), "{seen:?}");
    }

    /// The Command key equivalent a native menu item shows resolves, through the app's own key handler,
    /// to that item's command: the menu and the keyboard cannot disagree (Cmd+S is Save either way).
    #[test]
    fn a_native_key_equivalent_resolves_to_its_own_command() {
        fn walk(v: &[Value], out: &mut Vec<(String, String)>) {
            for i in v {
                if let (Some(s), Some(id)) = (i.get("shortcut").and_then(Value::as_str), i.get("id").and_then(Value::as_str)) {
                    out.push((id.into(), s.into()));
                }
                if let Some(c) = i.get("children").and_then(Value::as_array) {
                    walk(c, out);
                }
            }
        }
        let ui = Ui::load();
        let (mut seen, mut bad) = (0, Vec::<String>::new());
        for (menus, ctx) in [(&ui.sch_menus, Context::Schematic), (&ui.pcb_menus, Context::Pcb)] {
            let d = dump(&bar(menus, &Keys::altium(), ctx));
            let mut items = vec![];
            walk(d["menus"].as_array().unwrap(), &mut items);
            items.extend(d["app"].as_array().into_iter().flatten().filter_map(|i| Some((i["id"].as_str()?.into(), i["shortcut"].as_str()?.into()))));
            for (id, shortcut) in items {
                let Some(rest) = shortcut.strip_prefix("Cmd+") else { continue };
                let mut keys = Keys::altium();
                // What AppKit sends the app for this key equivalent.
                let mut stroke: coppercraft_keymap::Stroke = format!("Ctrl+{rest}").parse().unwrap_or_else(|_| panic!("{shortcut}"));
                if rest == "W" {
                    stroke = "Ctrl+F4".parse().unwrap();
                }
                let got = keys.press_text(&stroke.to_string(), ctx, false);
                if got.as_deref() != Some(id.as_str()) {
                    bad.push(format!("{shortcut} in {ctx:?} must run {id} but runs {got:?}"));
                }
                seen += 1;
            }
        }
        bad.sort();
        bad.dedup();
        assert!(bad.is_empty(), "{} native key equivalents run another command:\n{}", bad.len(), bad.join("\n"));
        assert!(seen >= 10, "only {seen} key equivalents checked");
    }

    #[test]
    fn cmd_w_closes_the_document_and_nothing_else() {
        fn find(v: &[Value], key: &str, out: &mut Vec<String>) {
            for i in v {
                if i.get("shortcut").and_then(Value::as_str) == Some(key) {
                    // Never greyed out: a disabled key equivalent falls through to AppKit's own action.
                    assert_eq!(i["enabled"], true, "{key} must stay enabled");
                    out.push(i["id"].as_str().unwrap_or_default().into());
                }
                if let Some(c) = i.get("children").and_then(Value::as_array) {
                    find(c, key, out);
                }
            }
        }
        let ui = Ui::load();
        let keys = Keys::altium();
        for (menus, ctx) in [(&ui.sch_menus, Context::Schematic), (&ui.pcb_menus, Context::Pcb)] {
            let d = dump(&bar(menus, &keys, ctx));
            let mut on = vec![];
            find(d["menus"].as_array().unwrap(), "Cmd+W", &mut on);
            assert_eq!(on, ["window.close_document"]);
            // The app menu carries Quit and Settings only.
            assert_eq!(d["quit"]["shortcut"], "Cmd+Q");
        }
    }

    #[test]
    fn a_close_request_right_after_cmd_w_becomes_close_document() {
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let key = |m: egui::Modifiers| egui::Event::Key { key: egui::Key::W, physical_key: None, pressed: true, repeat: false, modifiers: m };
        *CMD_W.lock().unwrap() = None;
        note_cmd_w(&[key(egui::Modifiers::NONE), key(egui::Modifiers::CTRL)]);
        assert!(CMD_W.lock().unwrap().is_none(), "bare W and physical Ctrl+W do not close a document");
        note_cmd_w(&[key(egui::Modifiers { mac_cmd: true, command: true, ..Default::default() })]);
        let at = CMD_W.lock().unwrap().take();
        assert!(at.is_some());
        assert_eq!(cmd_w_close(at, now), Some(true), "the key reached us: Close Document still has to run");
        assert_eq!(cmd_w_close(Some((now, true)), now), Some(false), "the menu already ran it");
        assert_eq!(cmd_w_close(Some((now, false)), now + Duration::from_millis(900)), None, "an old Cmd+W does not stop a real close");
        assert_eq!(cmd_w_close(None, now), None, "the red button, Cmd+Q and app.exit are untouched");
    }

    #[test]
    fn a_part_tab_picks_its_library_editors_menus() {
        use MenuSet::*;
        // Sheets and boards keep their editors' bars; the part's symbol tab (a Schematic-kind
        // document) and footprint tab (a Pcb-kind one) get the library editors'.
        assert_eq!(MenuSet::of(DocKind::Schematic, false), Schematic);
        assert_eq!(MenuSet::of(DocKind::Pcb, false), Pcb);
        assert_eq!(MenuSet::of(DocKind::Schematic, true), SchLib);
        assert_eq!(MenuSet::of(DocKind::Pcb, true), PcbLib);
        assert_eq!((SchLib.context(), PcbLib.context()), (Context::Schematic, Context::Pcb));
    }

    #[test]
    fn the_shell_shows_the_menu_set_of_the_active_tab() {
        let mut s = Shell::new(&egui::Context::default(), None);
        assert_eq!(s.menu_set(), MenuSet::of(s.kind(), false));
        s.dispatch("app.new.library.pcb_library");
        assert_eq!(s.menu_set(), MenuSet::PcbLib);
        let labels = |s: &Shell| s.menus_of(s.menu_set()).iter().map(|n| n.label.clone()).collect::<Vec<_>>();
        assert_eq!(labels(&s), ["File", "Edit", "View", "Project", "Place", "Tools", "Reports", "Window", "Help"]);
        let tools = s.menus_of(MenuSet::PcbLib).iter().find(|n| n.label == "Tools").unwrap();
        assert!(tools.children.iter().any(|n| n.command.as_deref() == Some("part.wizard")));
        s.dispatch("app.new.library.schematic_library");
        assert_eq!(s.menu_set(), MenuSet::SchLib);
        assert_eq!(labels(&s), ["File", "Edit", "View", "Project", "Place", "Tools", "Reports", "Window", "Help"]);
        // The native bar built for each set carries that set's own Place menu.
        let place = |set| dump(&s.native_bar(set))["menus"].as_array().unwrap().iter().find(|m| m["label"] == "Place").cloned().unwrap();
        assert_ne!(place(MenuSet::PcbLib), place(MenuSet::Pcb));
        assert_ne!(place(MenuSet::SchLib), place(MenuSet::Schematic));
    }
}
