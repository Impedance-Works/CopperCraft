//! Keyboard: egui key events become `coppercraft_keymap` strokes; chords resolve to commands, and while a
//! chord is half typed its next keys show in a hint popup, like Altium's accelerator menus.

use super::{Doc, DocKind, Shell};
use serde_json::json;
use coppercraft_engine::Sel;
use coppercraft_model::{geom::segment_distance, pcb::{Kind, Layer}};
use coppercraft_keymap::{ChordState, Context, Keymap, Outcome, Stroke, chord_text};

#[cfg(test)]
pub use super::presets::ALTIUM;

pub struct Keys {
    /// The active preset plus the chords the menus make (Place > Wire is P,W).
    pub map: Keymap,
    /// The active preset alone.
    pub base: Keymap,
    /// `map` with the symbol editor's own chords in place of the schematic's (see [`SYMBOL_CHORDS`]).
    pub symbol: Keymap,
    /// A part's symbol tab is active, so `symbol` resolves the chords.
    pub in_symbol: bool,
    chord: ChordState,
    /// The typed prefix and the keys that may follow it.
    pub pending: Option<(String, Vec<String>)>,
    typed: Vec<String>,
    /// The last copy (engine clipboard JSON), kept here and on the system clipboard.
    pub clip: Option<serde_json::Value>,
    /// Text waiting to go to the system clipboard on the next frame.
    pub to_system: Option<String>,
    /// Save after focused editor widgets have committed this frame.
    pending_save: Option<PendingSave>,
    /// The text box that last had the keyboard.
    typing_in: Option<egui::Id>,
    pcb_tab_selection: Option<PcbTabSelection>,
    /// Menu paths and their labels, from `accel::labels`.
    pub labels: Vec<(Context, String, String)>,
    /// Shortcut feedback: what the last shortcut or chord ran (see `key_toast`).
    pub toast: Option<super::key_toast::KeyToast>,
}

struct PcbTabSelection {
    seed: Sel,
    previous: Vec<Sel>,
    next: usize,
    layer: Option<Layer>,
    edits: u64,
    generation: u64,
}

struct PendingSave {
    command: String,
    chord: Option<String>,
    release_focus: bool,
}

impl Keys {
    #[cfg(test)]
    pub fn altium() -> Self {
        Self::new(super::presets::builtin(super::presets::Preset::Altium))
    }

    pub fn new(base: Keymap) -> Self {
        Self { map: base.clone(), symbol: with_symbol_chords(&base), in_symbol: false, base, chord: ChordState::default(), pending: None, typed: Vec::new(), clip: None, to_system: None, pending_save: None, typing_in: None, pcb_tab_selection: None, labels: Vec::new(), toast: None }
    }

    /// Feed one stroke given as text (dev hook and tests); returns a resolved command.
    pub fn press_text(&mut self, stroke: &str, ctx: Context, active: bool) -> Option<String> {
        let s: Stroke = stroke.parse().ok()?;
        let label = s.to_string();
        match self.chord.press_in(if self.in_symbol { &self.symbol } else { &self.map }, s, ctx, active) {
            Outcome::Command(c) => {
                self.typed.clear();
                self.pending = None;
                Some(c)
            }
            Outcome::Pending(next) => {
                self.typed.push(label);
                self.pending = Some((self.typed.join(","), next));
                None
            }
            Outcome::NoMatch => {
                self.typed.clear();
                self.pending = None;
                None
            }
        }
    }

    /// What a typed chord prefix leads to: the command it runs, or "..." for a deeper menu.
    pub fn describe(&self, prefix: &str, ctx: Context) -> String {
        if let Some((_, _, l)) = self.labels.iter().find(|(c, p, _)| *c == ctx && p == prefix) {
            return l.clone();
        }
        let keys = |b: &coppercraft_keymap::Binding| b.keys.iter().map(|s| s.to_string()).collect::<Vec<_>>().join(",");
        let ok = |b: &&coppercraft_keymap::Binding| b.context == ctx || b.context == Context::Any;
        if let Some(b) = self.map.bindings.iter().filter(ok).find(|b| keys(b) == prefix) {
            return humanize(&b.command);
        }
        "...".into()
    }

    /// The right-hand column of a menu row: a direct shortcut (Ctrl+S, Q), or a chord that is not
    /// already the item's underlined path.
    pub fn column(&self, command: &str, ctx: Context, path: Option<&str>) -> Option<String> {
        let mut all: Vec<&coppercraft_keymap::Binding> = self
            .map
            .bindings
            .iter()
            .filter(|b| b.command == command && (b.context == ctx || b.context == Context::Any))
            .filter(|b| path.is_none_or(|p| chord_text(&b.keys) != p))
            .collect();
        all.sort_by_key(|b| chord_text(&b.keys).contains(','));
        all.into_iter().next().map(|b| shortcut_text(&b.keys, mac()))
    }

    /// The shortcut text a menu shows for a command in a context, e.g. "P,W" or "Page Up".
    pub fn shortcut(&self, command: &str, ctx: Context) -> Option<String> {
        self.map
            .bindings
            .iter()
            .filter(|b| b.command == command && (b.context == ctx || b.context == Context::Any))
            .max_by_key(|b| b.context != Context::Any)
            .map(|b| shortcut_text(&b.keys, mac()))
    }

    /// A command's shown shortcut, or `fallback` (a stroke such as "Ctrl+C") when it has none.
    pub fn shortcut_or(&self, command: &str, ctx: Context, fallback: &str) -> String {
        self.shortcut(command, ctx).unwrap_or_else(|| {
            let stroke: Stroke = fallback.parse().expect("a fallback stroke");
            shortcut_text(std::slice::from_ref(&stroke), mac())
        })
    }
}

/// Whether this build shows the Mac's Command key where the keymap says Ctrl.
pub(super) fn mac() -> bool {
    cfg!(target_os = "macos")
}

/// A chord as people read it: named keys such as "Page Up" instead of "PAGEUP", and Cmd in place
/// of Ctrl on a Mac, except for the strokes that really need the Mac's Control key.
pub(super) fn shortcut_text(keys: &[Stroke], mac: bool) -> String {
    keys.iter()
        .map(|s| {
            let raw = s.to_string();
            let at = raw.rfind('+').map_or(0, |i| i + 1);
            let key = &raw[at..];
            let name = match key {
                "PAGEUP" => "Page Up",
                "PAGEDOWN" => "Page Down",
                "HOME" => "Home",
                "END" => "End",
                "DELETE" => "Delete",
                "SPACE" => "Space",
                "INSERT" => "Insert",
                "ESC" | "ESCAPE" => "Esc",
                "ENTER" => "Enter",
                "TAB" => "Tab",
                "BACKSPACE" => "Backspace",
                "UP" | "ARROWUP" => "Up",
                "DOWN" | "ARROWDOWN" => "Down",
                "LEFT" | "ARROWLEFT" => "Left",
                "RIGHT" | "ARROWRIGHT" => "Right",
                _ => "",
            };
            let text = if name.is_empty() { raw.clone() } else { format!("{}{name}", &raw[..at]) };
            // Cmd+Tab belongs to macOS, and Cmd+W closes the document: those strokes use Control.
            let control = key == "TAB" || (key == "W" && !s.shift && !s.alt);
            if mac && s.ctrl && !control { text.replacen("Ctrl+", "Cmd+", 1) } else { text }
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn command_stroke(key: &str) -> Stroke {
    let mut s = Stroke::new(key);
    s.ctrl = true;
    s
}

/// The stroke a key press makes.
pub fn stroke_of(key: egui::Key, modifiers: &egui::Modifiers) -> Stroke {
    // Keep the platform close gesture distinct from physical Control wiring.
    if is_cmd_w(key, modifiers) {
        return "Ctrl+F4".parse().expect("close shortcut");
    }
    let mut s = Stroke::new(key_name(key));
    // Cmd+Tab belongs to the OS on macOS, so Tab chords use the physical Ctrl key.
    // Elsewhere the physical Ctrl key and Cmd both count as Ctrl, so Ctrl+S works on a Mac.
    s.ctrl = if key == egui::Key::Tab { modifiers.ctrl } else { modifiers.command || modifiers.ctrl || modifiers.mac_cmd };
    s.shift = modifiers.shift && key != egui::Key::Plus;
    s.alt = modifiers.alt;
    s
}

pub(super) fn is_cmd_w(key: egui::Key, modifiers: &egui::Modifiers) -> bool {
    key == egui::Key::W && modifiers.mac_cmd && !modifiers.ctrl && !modifiers.shift && !modifiers.alt
}

/// Every stroke typed this frame, as the shortcut engine and the rebinding box see them.
pub fn strokes_in(events: &[egui::Event]) -> Vec<Stroke> {
    let mut out = Vec::new();
    for e in events {
        match e {
            egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } => out.push(stroke_of(*key, modifiers)),
            egui::Event::Text(t) if t == "*" => out.push(Stroke::new("*")),
            egui::Event::Copy => out.push(command_stroke("C")),
            egui::Event::Cut => out.push(command_stroke("X")),
            egui::Event::Paste(_) => out.push(command_stroke("V")),
            _ => {}
        }
    }
    out
}

/// egui's key name for a key, in the keymap's spelling.
fn key_name(key: egui::Key) -> &'static str {
    match key {
        egui::Key::Escape => "Esc",
        other => other.name(),
    }
}

/// The symbol editor's chords, as in Altium's schematic library editor's Place menu: P,P places a
/// pin, P,R a rectangle, P,O a rounded one, P,L a line, P,A an arc, P,Y a polygon, P,E an ellipse,
/// P,B a bezier and P,T text. They replace the schematic's own while a symbol tab is active.
pub const SYMBOL_CHORDS: [(&str, &str); 9] = [
    ("P,P", "part.tool.pin"),
    ("P,R", "part.tool.rect"),
    ("P,O", "schlib.place.rounded_rectangle"),
    ("P,L", "part.tool.line"),
    ("P,A", "part.tool.arc"),
    ("P,Y", "schlib.place.polygon"),
    ("P,E", "schlib.place.ellipse"),
    ("P,B", "schlib.place.bezier"),
    ("P,T", "part.tool.text"),
];

/// `map` with [`SYMBOL_CHORDS`] taking over those keys in the schematic.
fn with_symbol_chords(map: &Keymap) -> Keymap {
    let toml: String = SYMBOL_CHORDS.iter().map(|(k, c)| format!("[[bind]]\nkeys = \"{k}\"\ncommand = \"{c}\"\ncontext = \"schematic\"\n")).collect();
    let extra = Keymap::from_toml(&toml).expect("the symbol chords parse");
    let mut out = map.clone();
    out.bindings.retain(|b| !extra.bindings.iter().any(|x| x.keys == b.keys && b.context.overlaps(Context::Schematic)));
    out.bindings.extend(extra.bindings);
    out
}

/// Give the menus their underlined letters and menu-path chords from `keys.base`, and rebuild `keys.map`.
/// A release then drops what is not built from both, so the letters are the same in every build.
pub(super) fn bind_menus(ui: &mut super::outline::Ui, keys: &mut Keys) {
    use coppercraft_keymap::Context::{Pcb, Schematic};
    if super::soon::shown() {
        super::accel::reset(&mut ui.sch_menus);
        super::accel::reset(&mut ui.pcb_menus);
    } else {
        *ui = super::outline::Ui::load();
    }
    keys.map = keys.base.clone();
    let made = [super::accel::assign(&mut ui.sch_menus, &keys.base, Schematic), super::accel::assign(&mut ui.pcb_menus, &keys.base, Pcb)];
    keys.map.bindings.extend(made.into_iter().flatten());
    if !super::soon::shown() {
        ui.leave_out_soon();
        keys.map.bindings.retain(|b| !ui.leaves_out(&b.command, b.context));
    }
    keys.symbol = with_symbol_chords(&keys.map);
    keys.labels.clear();
    super::accel::labels(&ui.sch_menus, Schematic, &mut keys.labels);
    super::accel::labels(&ui.pcb_menus, Pcb, &mut keys.labels);
}

pub(super) fn is_save_shortcut(command: &str) -> bool {
    matches!(command, "app.save" | "app.save_all" | "app.save_project")
}

impl Shell {
    /// Switch to another keymap now: shortcuts, menu shortcut text and accelerator underlines follow it.
    pub(super) fn set_keymap(&mut self, base: Keymap) {
        self.keys.base = base;
        self.keys.chord = ChordState::default();
        self.keys.pending = None;
        self.keys.typed.clear();
        self.keys.pcb_tab_selection = None;
        bind_menus(&mut self.ui, &mut self.keys);
        self.fm.menu_built_from = None;
        self.invalidate_native_menu();
    }

    pub(super) fn context(&self) -> Context {
        if !self.doc_open() {
            return Context::Any;
        }
        match self.kind() {
            DocKind::Schematic => Context::Schematic,
            DocKind::Pcb => Context::Pcb,
        }
    }

    /// An object is being dragged or placed, so X, Y, Space and L act on it instead of starting chords.
    pub(super) fn tool_active(&self) -> bool {
        self.tool != super::tools::Tool::Select || self.drag.is_some() || self.opts.carry != 0
    }

    /// One stroke typed as text (the dev hook): a resolved command, if any.
    pub(super) fn press_text(&mut self, stroke: &str) -> Option<String> {
        if self.via_pick_key(stroke) || self.size_pick_key(stroke) || self.pick_list_key(stroke) {
            return None;
        }
        if self.keys.pending.is_none() && self.tune_suggest_key(stroke) {
            return None;
        }
        if self.keys.pending.is_none() && self.tune_key(stroke) {
            return None;
        }
        let (ctx, active) = (self.context(), self.tool_active());
        self.keys.in_symbol = self.pe_symbol_active();
        self.keys.press_text(stroke, ctx, active)
    }

    pub(super) fn queue_key_save(&mut self, ctx: &egui::Context, command: String, chord: Option<String>) {
        if let Some(save) = &self.keys.pending_save
            && save.command == command
            && chord.is_none()
        {
            return;
        }
        self.keys.pending_save = Some(PendingSave { command, chord, release_focus: ctx.egui_wants_keyboard_input() });
    }

    pub(super) fn finish_key_save(&mut self, ctx: &egui::Context) {
        let Some(mut save) = self.keys.pending_save.take() else { return };
        if save.release_focus {
            // Let the field process this frame's text first. Its lost-focus edit commits next frame.
            ctx.memory_mut(|memory| memory.stop_text_input());
            save.release_focus = false;
            self.keys.pending_save = Some(save);
            ctx.request_repaint();
        } else if let Some(chord) = save.chord {
            self.key_run(&save.command, &chord);
        } else {
            self.key_command(&save.command);
        }
    }

    /// Tab opens Properties for the selection when the pointer is over the sheet or board. Over a
    /// dialog or a panel it moves between fields as usual.
    fn tab_is_the_drawings(&self) -> bool {
        self.cursor_mils.is_some() && !self.in_part_tab() && !self.session.selection.is_empty()
    }

    /// An editor-owned Tab still goes through the keymap and egui's repeat detection. Give it
    /// the synthetic command-only modifier so egui does not treat it as widget focus navigation.
    /// Native key events always accompany `command` with the physical Ctrl or Cmd flag.
    pub(super) fn pcb_tab_events(&self, ctx: &egui::Context, events: &mut [egui::Event]) -> bool {
        if self.tune_suggest_takes_tab() {
            return false;
        }
        let tab = |event: &egui::Event| matches!(event, egui::Event::Key { key: egui::Key::Tab, modifiers, .. } if !modifiers.any());
        if !events.iter().any(tab) || self.home.active || self.annotation.is_some()
            || ctx.egui_wants_keyboard_input() || self.prefs_capturing() || !self.keys.typed.is_empty()
            || !(self.pick_list_live() || self.pcb_tab_seed().is_some() || self.tab_is_the_drawings() || self.can_pause() || self.opts.paused)
            || !self.pick_list_live() && !matches!(ChordState::default().press_in(&self.keys.map, Stroke::new("Tab"), self.context(), false),
                Outcome::Command(command) if command == "edit.properties")
        {
            return false;
        }
        for event in events.iter_mut().filter(|e| tab(e)) {
            if let egui::Event::Key { modifiers, .. } = event {
                *modifiers = egui::Modifiers::COMMAND;
            }
        }
        true
    }

    pub(super) fn handle_keys(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.pointer.any_pressed()) {
            self.keys.pcb_tab_selection = None;
        }
        // The tool search box has the keyboard while it is open.
        if self.search_keys(ctx) {
            return;
        }
        // A list at the cursor (via net, width or via size) has the keyboard while it is open.
        if self.via_pick_keys(ctx) || self.size_pick_keys(ctx) || self.pick_list_keys(ctx) {
            return;
        }
        if let Some(text) = self.keys.to_system.take() {
            ctx.copy_text(text);
        }
        if self.pause_keys(ctx) {
            return;
        }
        // egui has by now taken the keyboard from a box that Esc leaves. That Esc was the box's:
        // it must not also drop the selection or end a tool.
        if ctx.text_edit_focused() {
            self.keys.typing_in = ctx.memory(|m| m.focused());
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && self.keys.typing_in.is_some_and(|id| ctx.memory(|m| m.had_focus_last_frame(id))) {
            return;
        }
        // Tab while the suggestion preview is opted in cycles viable tuning suggestions.
        if self.tune_suggest_tab(ctx) {
            return;
        }
        // Tab while a tool runs pauses it, even when a field (the Components search after P,P) has the keyboard.
        if !self.opts.paused && self.can_pause() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab)) {
            self.tab_pause();
            return;
        }
        if self.prefs_capturing() {
            return;
        }
        // Esc gives up picking a net from the canvas; the popup that asked stays open.
        if super::net_pick::active() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            super::net_pick::cancel();
            return;
        }
        // Esc only closes the move dialog: it must not also run Cancel and drop the selection.
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && self.close_move_dialog() {
            return;
        }
        if ctx.egui_wants_keyboard_input() || self.opts.paused {
            // A project can still be saved while the keyboard is in an editor field or a tool is paused.
            let context = self.context();
            let active = self.tool_active();
            let map = if self.pe_symbol_active() { &self.keys.symbol } else { &self.keys.map };
            let save = ctx.input(|input| {
                strokes_in(&input.events).into_iter().filter(|stroke| stroke.ctrl).find_map(|stroke| {
                    match ChordState::default().press_in(map, stroke, context, active) {
                        Outcome::Command(command) if is_save_shortcut(&command) => Some(command),
                        _ => None,
                    }
                })
            });
            if let Some(command) = save {
                self.queue_key_save(ctx, command, None);
            }
            return;
        }
        let mut strokes = Vec::new();
        let mut pasted = None;
        let pin_table = self.wiz.takes_paste(ctx);
        ctx.input(|i| {
            for e in &i.events {
                match e {
                    egui::Event::Key { key: egui::Key::Tab, pressed: true, repeat: false, modifiers, .. }
                        if *modifiers == egui::Modifiers::COMMAND => strokes.push(Stroke::new("Tab")),
                    egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } => {
                        strokes.push(stroke_of(*key, modifiers));
                    }
                    // Keys with no egui::Key of their own, such as `*` for the next signal layer.
                    egui::Event::Text(t) if t == "*" => strokes.push(Stroke::new("*")),
                    // egui turns Ctrl/Cmd+C/X/V into these events and sends no key event for them.
                    egui::Event::Copy => strokes.push(command_stroke("C")),
                    egui::Event::Cut => strokes.push(command_stroke("X")),
                    egui::Event::Paste(_) if pin_table => {}
                    egui::Event::Paste(text) => {
                        // Another Coppercraft window's copy arrives as JSON text.
                        if let Some(v) = serde_json::from_str::<serde_json::Value>(text).ok().filter(|v| v["kind"].is_string() && v["at"].is_array()) {
                            pasted = Some(v);
                        }
                        strokes.push(command_stroke("V"));
                    }
                    _ => {}
                }
            }
        });
        if pasted.is_some() {
            self.keys.clip = pasted;
        }
        let (context, active) = (self.context(), self.tool_active());
        let symbol = self.pe_symbol_active();
        let popup = super::dialog::takes_keys(ctx);
        for s in strokes {
            let label = s.to_string();
            // They answer the popup in front, and must not also cancel or finish on the board.
            if popup && self.keys.pending.is_none() && matches!(label.as_str(), "Esc" | "Enter") {
                continue;
            }
            // Tab and Esc drive the tuning suggestion preview while it is opted in.
            if self.keys.pending.is_none() && self.tune_suggest_key(&label) {
                continue;
            }
            // 1-4 set a tuning tool's amplitude and gap, not the 3D view.
            if self.keys.pending.is_none() && self.tune_key(&label) {
                continue;
            }
            let map = if symbol { &self.keys.symbol } else { &self.keys.map };
            match self.keys.chord.press_in(map, s, context, active) {
                Outcome::Command(c) => {
                    self.keys.typed.push(label);
                    let chord = std::mem::take(&mut self.keys.typed).join(",");
                    self.keys.pending = None;
                    if is_save_shortcut(&c) {
                        self.queue_key_save(ctx, c, Some(chord));
                    } else if !(c == "edit.properties" && chord == "Tab" && self.expand_pcb_tab_selection()) {
                        self.key_run(&c, &chord);
                    }
                }
                Outcome::Pending(next) => {
                    self.keys.typed.push(label);
                    self.keys.pending = Some((self.keys.typed.join(","), next));
                }
                Outcome::NoMatch => {
                    self.keys.typed.clear();
                    self.keys.pending = None;
                }
            }
        }
    }

    /// Clipboard and arrange commands that need the shell (the clipboard, the paste tool). False for others.
    pub(super) fn clip_command(&mut self, command: &str) -> bool {
        let align = |mode: &str| json!({"mode": mode});
        match command {
            "edit.copy" | "edit.cut" | "edit.rubber_stamp" => {
                match self.session.run("edit.copy", json!({})) {
                    Ok(v) => {
                        self.keys.to_system = Some(v["clipboard"].to_string());
                        self.keys.clip = Some(v["clipboard"].clone());
                        self.messages.push(format!("Copy: {} object{}", v["count"], if v["count"] == 1 { "" } else { "s" }));
                        match command {
                            "edit.cut" => {
                                self.engine_start("edit.delete", json!({}));
                            }
                            "edit.rubber_stamp" => self.paste_tool(),
                            _ => {}
                        }
                    }
                    Err(e) => self.messages.push(format!("edit.copy: {e}")),
                }
            }
            "edit.move.move_selection" | "edit.move.move" | "edit.move.drag" => {
                let plain = command == "edit.move.move_selection";
                (self.opts.plain_move, self.opts.carry) = (plain, 1);
                self.messages.push(if plain { "Move Selection: click the object, move, click to put it down; wires stay where they are (Esc cancels)" } else { "Move: click the object, move, click to put it down; wires follow (Esc cancels)" }.into());
            }
            "edit.paste" => self.paste_tool(),
            "edit.duplicate" => {
                self.engine_start("edit.duplicate", json!({"inline": true}));
            }
            "edit.move.rotate_selection_clockwise" => {
                if self.session.selection.is_empty() {
                    self.messages.push("Rotate Selection Clockwise: select something first".into());
                } else {
                    self.engine_start("edit.rotate", json!({"angle": 270}));
                }
            }
            "edit.move.bring_to_front" | "edit.move.send_to_back" => {
                self.engine(command, json!({}));
            }
            "edit.mirror_x" | "edit.mirror_y" => {
                self.engine_start("edit.mirror", json!({"axis": &command[command.len() - 1..]}));
            }
            "edit.find" => self.open_find(false),
            "edit.replace_text" => self.open_find(true),
            "edit.find_next" => self.find_go(),
            "sch.design.create_sheet_from_symbol" => {
                let sel = self.session.selection.iter().find_map(|x| if let coppercraft_engine::Sel::Sheet { sheet, id } = x { Some((*sheet, *id)) } else { None });
                match sel {
                    Some((sheet, id)) => { self.engine("sch.design.create_sheet_from_symbol", json!({"sheet": sheet, "id": id})); }
                    None => self.messages.push("Create Sheet From Sheet Symbol: select a sheet symbol first".into()),
                }
            }
            "sch.design.create_symbol_from_sheet" => {
                // The first other sheet no sheet symbol stands for yet, placed at the sheet's origin area.
                let p = &self.session.project;
                let here = self.sheet_index().unwrap_or(0);
                let used: Vec<usize> = p.sheets.iter().flat_map(|sh| sh.items.iter()).filter_map(|i| if let coppercraft_model::sch::Kind::SheetSymbol(ss) = &i.kind { coppercraft_connect::child_sheet(p, ss) } else { None }).collect();
                match (0..p.sheets.len()).find(|i| *i != here && !used.contains(i)) {
                    Some(c) => { self.engine("sch.design.create_symbol_from_sheet", json!({"sheet": here, "at": ["1000mil", "3000mil"], "child_sheet": c})); }
                    None => self.messages.push("Create Sheet Symbol From Sheet: every other sheet already has a sheet symbol".into()),
                }
            }
            "sch.tools.annotation.reset_schematic_designators" | "sch.tools.annotation.reset_duplicate_schematic_designators" => {
                self.engine(command, json!({}));
            }
            "sch.labels.tidy" => {
                if let Some(sheet) = self.sheet_index() {
                    self.engine("sch.labels.tidy", json!({"sheet": sheet}));
                }
            }
            "sch.tools.reset_schematic_designators" => {
                self.engine("sch.tools.annotation.reset_schematic_designators", json!({}));
            }
            c if self.page_setup_command(c) => {}
            "app.print" | "app.print_preview" => self.print_pdf(),
            "view.show_hidden_pins" => {
                use std::sync::atomic::Ordering::Relaxed;
                let on = !crate::view::SHOW_HIDDEN_PINS.fetch_xor(true, Relaxed);
                self.messages.push(format!("Show Hidden Pins: {}", if on { "on" } else { "off" }));
            }
            "view.show_hidden_fields" | "view.show_net_colors" | "view.show_parameters" | "view.compile_mask" | "view.show_differential_pair_identifiers" => {
                use std::sync::atomic::Ordering::Relaxed;
                let (flag, name) = match command {
                    "view.show_net_colors" => (&crate::view::SHOW_NET_COLORS, "Show Net Colors"),
                    "view.show_parameters" => (&crate::view::SHOW_PARAMETERS, "Show Parameters"),
                    "view.compile_mask" => (&crate::view::SHOW_COMPILE_MASKS, "Compile Mask"),
                    "view.show_differential_pair_identifiers" => (&crate::view::SHOW_DIFF_PAIRS, "Show Differential Pair Identifiers"),
                    _ => (&crate::view::SHOW_HIDDEN_FIELDS, "Show Hidden Fields"),
                };
                let on = !flag.fetch_xor(true, Relaxed);
                self.messages.push(format!("{name}: {}", if on { "on" } else { "off" }));
            }
            "edit.copy_as_text" => {
                if let Some(v) = self.engine(command, json!({})) {
                    let n = v["lines"].as_u64().unwrap_or(0);
                    self.keys.to_system = v["text"].as_str().map(String::from);
                    self.messages.push(format!("Copy as Text: {n} line{} on the clipboard", if n == 1 { "" } else { "s" }));
                }
            }
            "edit.select.selected_net_labels" => {
                self.engine(command, json!({}));
            }
            "edit.deselect.all_on_current_document" => {
                let p = if let Some(i) = self.board_index() {
                    json!({"board": i})
                } else if let Some(i) = self.sheet_index() {
                    json!({"sheet": i})
                } else {
                    return true;
                };
                self.st.selected_entry = None;
                self.engine(command, p);
            }
            "edit.deselect.all_open_documents" => {
                let sheets: Vec<usize> = self.docs.iter().filter_map(Doc::sheet).collect();
                let boards: Vec<usize> = self.docs.iter().filter_map(Doc::board).collect();
                let p = json!({"sheets": sheets, "boards": boards});
                self.st.selected_entry = None;
                self.engine(command, p);
            }
            // On a board, Change edits the selected object in Properties.
            "edit.change" if self.kind() == DocKind::Pcb => match self.session.selection.len() {
                1 => self.show_panel("view.panel.properties"),
                _ => self.messages.push("Change: select one object, then Edit > Change shows it in Properties".into()),
            },
            "edit.deselect.all" => {
                self.st.selected_entry = None;
                let _ = self.session.run("edit.select", json!({"items": []}));
            }
            "pcb.tools.reset_error_markers" => {
                let n = self.drc.take().map_or(0, |d| d.1.len());
                self.messages.push(format!("Reset Error Markers: {n} marker{} cleared", if n == 1 { "" } else { "s" }));
            }
            "edit.select.connected_copper" => {
                self.engine("pcb.select_connected", json!({}));
            }
            "edit.align.align_left" => { self.engine_start("edit.align", align("left")); }
            "edit.align.align_right" => { self.engine_start("edit.align", align("right")); }
            "edit.align.align_top" => { self.engine_start("edit.align", align("top")); }
            "edit.align.align_bottom" => { self.engine_start("edit.align", align("bottom")); }
            "edit.align.align_horizontal_centers" if self.kind() == DocKind::Pcb => self.align_reference_start(super::tools::Ref::AlignH),
            "edit.align.align_vertical_centers" if self.kind() == DocKind::Pcb => self.align_reference_start(super::tools::Ref::AlignV),
            "edit.align.align_horizontal_centers" => { self.engine_start("edit.align", align("hcenter")); }
            "edit.align.align_vertical_centers" => { self.engine_start("edit.align", align("vcenter")); }
            "edit.align.distribute_horizontally" => { self.engine_start("edit.align", align("distribute_h")); }
            "edit.align.distribute_vertically" => { self.engine_start("edit.align", align("distribute_v")); }
            "edit.align.increase_horizontal_spacing" | "edit.align.decrease_horizontal_spacing" | "edit.align.increase_vertical_spacing" | "edit.align.decrease_vertical_spacing" => {
                let (mode, axis) = command.trim_start_matches("edit.align.").split_once('_').map_or(("increase", "h"), |(m, rest)| (m, if rest.starts_with("horizontal") { "h" } else { "v" }));
                // One grid step, as Altium does; a board with no grid on falls back to 0.25 mm.
                let step = if self.board_index().is_some() { super::board_props::step() } else { super::viewcmds::sheet_step() };
                let step = if step < 10_000 { coppercraft_model::geom::mm(0.25) } else { step };
                self.engine_start("edit.spacing", json!({"axis": axis, "mode": mode, "step": step}));
            }
            "pcb.tools.component_placement.arrange_within_room" => { self.engine_start("pcb.arrange.by_sheet", json!({})); }
            "pcb.tools.component_placement.lock" => { self.engine("pcb.lock", json!({})); }
            "pcb.tools.component_placement.unlock" => { self.engine("pcb.unlock", json!({})); }
            _ => return false,
        }
        true
    }

    /// Start pasting: the clipboard follows the cursor until a click, if it fits this editor.
    fn paste_tool(&mut self) {
        let want = match self.kind() {
            DocKind::Schematic => "sheet",
            DocKind::Pcb => "board",
        };
        match self.keys.clip.clone() {
            Some(clip) if clip["kind"] == want => self.tool = super::tools::Tool::Paste { clip },
            Some(_) => self.messages.push(format!("Paste: the clipboard holds objects from the other editor, not a {want}")),
            None => {
                let copy = self.keys.shortcut_or("edit.copy", self.context(), "Ctrl+C");
                self.messages.push(format!("Paste: nothing copied yet (select objects and press {copy})"));
            }
        }
    }

    /// A command from the keymap (or a dev hook's key): the keys that act on the tool in hand.
    pub(super) fn key_command(&mut self, c: &str) {
        if !self.doc_open() && matches!(c, "place.backspace" | "place.enter") {
            return;
        }
        if c != "edit.properties" {
            self.keys.pcb_tab_selection = None;
        }
        match c {
            "place.backspace" => self.place_backspace(),
            "place.enter" => self.place_enter(),
            "edit.properties" if self.lib_tab() => {}
            "edit.properties" => self.tab_pause(),
            c => self.dispatch(c),
        }
    }

    /// With a drawing tool in hand, Tab pauses it and shows its placement properties.
    fn tab_pause(&mut self) {
        if self.can_pause() {
            self.keys.pcb_tab_selection = None;
            self.opts.paused = true;
            self.opts.focus = matches!(self.tool, super::tools::Tool::PlacePart { .. })
                || self.st.tool.as_ref().is_some_and(super::sch_tools::Tool::has_directive_name_field);
            self.dispatch("edit.properties");
        } else if !self.expand_pcb_tab_selection()
            && (self.selected_sheet_entry().is_some() || !self.session.selection.is_empty())
        {
            self.dispatch("edit.properties");
        }
    }

    fn pcb_tab_seed(&self) -> Option<(Sel, usize, Option<Layer>)> {
        let board = self.board_index()?;
        if self.tool_active() || self.st.tool.is_some() {
            return None;
        }
        if let Some(state) = self.keys.pcb_tab_selection.as_ref().filter(|state| {
            state.edits == self.session.edits && state.generation == self.session.project_generation()
                && state.previous == self.session.selection
                && matches!(state.seed, Sel::Board { board: b, .. } if b == board)
        }) {
            return Some((state.seed, state.next, state.layer));
        }
        let sel = &self.session.selection;
        let first = *sel.first()?;
        let b = self.session.project.boards.get(board)?;
        if !sel.iter().all(|&s| matches!(s, Sel::Board { board: index, id } if index == board
            && b.items.iter().any(|i| i.id.0 == id && matches!(i.kind, Kind::Track { .. } | Kind::Arc { .. } | Kind::Via(_)))))
        {
            return None;
        }
        let layer = self.layers.get(self.active_layer).map(|l| l.id)
            .filter(|l| matches!(l, Layer::Copper(_) | Layer::Plane(_)));
        Some((first, 0, layer))
    }

    /// The routing beside `seed` on the other net of its differential pair: the nearest track or
    /// arc, on the same layer if there is one. Tab selects both halves of a pair together.
    fn pair_mate(&self, board: usize, seed: Sel) -> Option<Sel> {
        let b = self.session.project.boards.get(board)?;
        let Sel::Board { id, .. } = seed else { return None };
        let from = b.items.iter().find(|i| i.id.0 == id)?;
        let net = from.net?;
        let other = coppercraft_model::pairs::diff_pairs(b).into_iter()
            .find_map(|p| if p.pos == net { Some(p.neg) } else { (p.neg == net).then_some(p.pos) })?;
        let place = |k: &Kind| match k {
            Kind::Track { layer, a, b, .. } => Some((Some(*layer), *a, *b)),
            Kind::Arc { layer, arc, .. } => Some((Some(*layer), arc.start_point(), arc.end_point())),
            Kind::Via(v) => Some((None, v.at, v.at)),
            _ => None,
        };
        let (layer, a, c) = place(&from.kind)?;
        b.items.iter().filter(|i| i.net == Some(other) && !matches!(i.kind, Kind::Via(_))).filter_map(|i| {
            let (l, p, q) = place(&i.kind)?;
            Some((layer.is_some() && l != layer, segment_distance(a, c, p, q), i.id.0))
        }).min_by(|x, y| x.0.cmp(&y.0).then(x.1.total_cmp(&y.1))).map(|(_, _, id)| Sel::Board { board, id })
    }

    fn expand_pcb_tab_selection(&mut self) -> bool {
        let next = self.pcb_tab_seed();
        self.keys.pcb_tab_selection = None;
        let Some((seed @ Sel::Board { board, .. }, step, layer)) = next else { return false };
        let mate = self.pair_mate(board, seed);
        let scope = ["layer", "vias", "all"][step];
        let mut run = |item: Sel, replace: bool| {
            let mut args = json!({"board": board, "item": item, "scope": scope, "replace": replace});
            if let Some(layer) = layer {
                args["layer"] = self.layer_arg(layer);
            }
            self.engine("edit.select.physical_connection", args).is_some()
        };
        if run(seed, true) {
            if let Some(mate) = mate {
                run(mate, false);
            }
            self.keys.pcb_tab_selection = Some(PcbTabSelection {
                seed, previous: self.session.selection.clone(), next: (step + 1) % 3, layer,
                edits: self.session.edits, generation: self.session.project_generation(),
            });
        }
        true
    }

    /// Enter: finish the wire, route, pour, board shape or lasso being drawn, as a right click does.
    /// With nothing in progress it does nothing.
    fn place_enter(&mut self) {
        use super::tools::Tool;
        let drawing = match &self.tool {
            Tool::Wire { points, .. } | Tool::Route { points, .. } | Tool::Pour { points } | Tool::Lasso { points } | Tool::Shape { points, rect: false } => !points.is_empty(),
            Tool::Pair => self.live_pair.is_some(),
            _ => false,
        };
        if drawing {
            self.cancel();
        }
    }

    /// Backspace: drop the last wire or route point while placing, otherwise delete the selection.
    fn place_backspace(&mut self) {
        if self.tool_key("place.backspace") || self.snap_backspace() {
            return;
        }
        match &mut self.tool {
            super::tools::Tool::Route { points, .. } if !points.is_empty() => {
                points.pop();
            }
            _ => self.dispatch("edit.delete"),
        }
    }

    /// The half-typed chord as the real menu: the menu for its first letter (P is Place, T is Tools),
    /// or the submenu its letters lead to, opened at the mouse. A chord that is no menu path shows
    /// the plain list of what comes next. Choosing a row, or the next letter, runs it; Esc or a
    /// click elsewhere closes it.
    pub(super) fn chord_hint(&mut self, ctx: &egui::Context, at: egui::Pos2) {
        // Where the menu opened: it stays there while the chord is typed, so the mouse can reach it.
        let held = egui::Id::unique("chord_hint_at");
        let Some((typed, next)) = self.keys.pending.clone() else {
            ctx.data_mut(|d| d.remove::<egui::Pos2>(held));
            return;
        };
        let context = self.context();
        let mouse = ctx.input(|i| i.pointer.latest_pos()).unwrap_or(at);
        let pos = ctx.data_mut(|d| *d.get_temp_mut_or(held, mouse));
        let mut chosen: Option<String> = None;
        let layer = {
            let (keys, open) = (&self.keys, &self.open_panels[..]);
            let menu = chord_menu(self.menus(), &typed);
            let area = egui::Area::new(egui::Id::unique("chord_hint")).fixed_pos(pos).constrain(true).order(egui::Order::Tooltip).fade_in(false);
            let r = area.show(ctx, |ui| {
                egui::Frame::menu(ui.style()).show(ui, |ui| match menu {
                    Some(rows) => super::show_entries(ui, rows, &mut chosen, keys, context, open),
                    None => {
                        let room = super::menu_room(ui);
                        ui.set_max_height(room);
                        egui::ScrollArea::vertical().id_salt("chord_rows_scroll").min_scrolled_height(0.0).max_height(room).show(ui, |ui| {
                            ui.set_min_width(220.0);
                            ui.strong(format!("{typed} ..."));
                            ui.separator();
                            egui::Grid::new("chord_rows").num_columns(2).spacing([14.0, 4.0]).show(ui, |ui| {
                                for k in &next {
                                    ui.monospace(k);
                                    ui.label(keys.describe(&format!("{typed},{k}"), context));
                                    ui.end_row();
                                }
                            });
                        });
                    }
                });
            });
            r.response.layer_id
        };
        let outside = ctx.input(|i| i.pointer.any_pressed()) && ctx.pointer_interact_pos().is_some_and(|p| ctx.layer_id_at(p) != Some(layer));
        if chosen.is_some() || outside {
            self.keys.pending = None;
            self.keys.typed.clear();
            self.keys.chord = ChordState::default();
        }
        if let Some(c) = chosen {
            self.dispatch(&c);
        }
    }
}

/// The menu rows a typed chord prefix such as "P" or "P,A" opens: each letter picks the menu or
/// submenu whose underlined accelerator it is. A opens Edit > Align (see `accel::popup`).
pub(super) fn chord_menu<'a>(menus: &'a [super::outline::Node], typed: &str) -> Option<&'a [super::outline::Node]> {
    if let Some(rows) = typed.parse().ok().and_then(|key| super::accel::popup(menus, key)) {
        return Some(rows);
    }
    let mut rows = menus;
    for part in typed.split(',') {
        let mut c = part.chars();
        let (letter, None) = (c.next()?, c.next()) else { return None };
        rows = &rows.iter().find(|n| !n.children.is_empty() && n.accel.and_then(|a| n.label.chars().nth(a)).is_some_and(|l| l.eq_ignore_ascii_case(&letter)))?.children;
    }
    Some(rows)
}

/// "sch.place.net_label" -> "Net Label".
pub fn humanize(command: &str) -> String {
    let last = command.rsplit('.').next().unwrap_or(command);
    last.split('_').map(|w| {
        let mut c = w.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
    }).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_keymap::When;

    fn resolves(k: &mut Keys, stroke: &str, ctx: Context) -> Option<String> {
        k.press_text(stroke, ctx, false)
    }

    #[test]
    fn a_chord_menu_stays_where_it_opened() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        let mut frame = |typed: Option<&str>, mouse: egui::Pos2| {
            shell.keys.pending = typed.map(|t| (t.to_string(), vec![]));
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1200.0)));
            let mut out = ctx.run_ui(egui::RawInput { screen_rect, events: vec![egui::Event::PointerMoved(mouse)], ..Default::default() }, |ui| {
                shell.chord_hint(&ui.ctx().clone(), egui::Pos2::ZERO);
            });
            out.textures_delta.clear();
            ctx.memory(|m| m.area_rect(egui::Id::unique("chord_hint"))).map(|r| r.min)
        };
        let (a, b) = (egui::pos2(100.0, 100.0), egui::pos2(140.0, 160.0));
        assert_eq!(frame(Some("P"), a), Some(a));
        assert_eq!(frame(Some("P"), b), Some(a), "moving the mouse to a row leaves the menu alone");
        assert_eq!(frame(Some("P,A"), b), Some(a), "its submenu opens in the same place");
        frame(None, b);
        assert_eq!(frame(Some("P"), b), Some(b), "the next menu opens at the mouse");
    }

    #[test]
    fn a_symbol_tab_takes_the_altium_library_chords() {
        let mut k = Keys::altium();
        let chord = |k: &mut Keys, a: &str, b: &str| {
            resolves(k, a, Context::Schematic);
            resolves(k, b, Context::Schematic)
        };
        assert_eq!(chord(&mut k, "P", "P").as_deref(), Some("sch.place.part"));
        k.in_symbol = true;
        for (keys, command) in SYMBOL_CHORDS {
            let (a, b) = keys.split_once(',').unwrap();
            assert_eq!(chord(&mut k, a, b).as_deref(), Some(command), "{keys}");
        }
        // Other schematic chords still work in the symbol editor.
        assert_eq!(chord(&mut k, "P", "W").as_deref(), Some("sch.place.wire"));
    }

    #[test]
    fn physical_ctrl_w_starts_wiring_and_cmd_w_closes() {
        use super::super::presets::{Preset, builtin};
        let ctrl = stroke_of(egui::Key::W, &egui::Modifiers::CTRL).to_string();
        let cmd = egui::Modifiers { mac_cmd: true, command: true, ..Default::default() };
        let cmd = stroke_of(egui::Key::W, &cmd).to_string();
        for preset in [Preset::Altium, Preset::KiCad] {
            let mut keys = Keys::new(builtin(preset));
            for (context, tool) in [(Context::Schematic, "sch.place.wire"), (Context::Pcb, "pcb.route.interactive")] {
                assert_eq!(resolves(&mut keys, &ctrl, context).as_deref(), Some(tool));
                assert_eq!(resolves(&mut keys, &cmd, context).as_deref(), Some("window.close_document"));
            }
        }
        let mut k = Keys::altium();
        assert_eq!(resolves(&mut k, "Ctrl+Shift+L", Context::Pcb).as_deref(), Some("edit.align.align_left"));
    }

    #[test]
    fn the_plus_key_matches_the_next_layer_chord() {
        let mut k = Keys::altium();
        let shift = egui::Modifiers { shift: true, ..Default::default() };
        let stroke = stroke_of(egui::Key::Plus, &shift).to_string();
        assert_eq!(resolves(&mut k, &stroke, Context::Pcb).as_deref(), Some("view.switch_layer.next_layer"));
    }

    #[test]
    fn pcb_single_and_pair_routing_keep_their_own_chords() {
        let mut k = Keys::altium();
        for (keys, command) in [(["U", "I"], "pcb.route.diff_pair"), (["P", "I"], "pcb.route.diff_pair"), (["U", "T"], "pcb.route.interactive"), (["P", "T"], "pcb.route.interactive")] {
            assert_eq!(resolves(&mut k, keys[0], Context::Pcb), None);
            assert_eq!(resolves(&mut k, keys[1], Context::Pcb).as_deref(), Some(command), "{},{}", keys[0], keys[1]);
        }
        assert_eq!(resolves(&mut k, "Ctrl+W", Context::Pcb).as_deref(), Some("pcb.route.interactive"));
    }

    #[test]
    fn macos_command_s_resolves_to_save_for_both_editors() {
        use super::super::presets::{Preset, builtin};
        let modifiers = egui::Modifiers { mac_cmd: true, ..Default::default() };
        let stroke = stroke_of(egui::Key::S, &modifiers).to_string();
        for preset in [Preset::Altium, Preset::KiCad] {
            let mut keys = Keys::new(builtin(preset));
            for context in [Context::Schematic, Context::Pcb] {
                assert_eq!(resolves(&mut keys, &stroke, context).as_deref(), Some("app.save"));
            }
        }
    }

    /// Every direct Ctrl chord of both presets arrives the same from a macOS Command key and from a
    /// physical Control key, so Cmd+S saves and Ctrl+S still works. Cmd+W (close) and Tab are the two
    /// deliberate exceptions.
    #[test]
    fn macos_command_and_control_resolve_every_direct_chord_alike() {
        use super::super::presets::{Preset, builtin};
        let mut checked = 0;
        for preset in [Preset::Altium, Preset::KiCad] {
            let map = builtin(preset);
            for b in &map.bindings {
                let [stroke] = b.keys.as_slice() else { continue };
                let name = stroke.to_string();
                let key_name = name.rsplit('+').next().unwrap_or_default();
                let Some(key) = egui::Key::from_name(key_name).filter(|k| stroke.ctrl && *k != egui::Key::Tab) else { continue };
                if key == egui::Key::W && name == "Ctrl+W" {
                    continue;
                }
                let (shift, alt) = (stroke.shift, stroke.alt);
                let cmd = egui::Modifiers { mac_cmd: true, command: true, shift, alt, ..Default::default() };
                let ctrl = egui::Modifiers { ctrl: true, shift, alt, ..Default::default() };
                assert_eq!(&stroke_of(key, &cmd), stroke, "Cmd on {name}");
                assert_eq!(&stroke_of(key, &ctrl), stroke, "Ctrl on {name}");
                checked += 1;
            }
        }
        assert!(checked > 20, "only {checked} chords checked");
        // Cmd+W closes the document tab; physical Ctrl+W stays the wiring chord.
        let cmd = egui::Modifiers { mac_cmd: true, command: true, ..Default::default() };
        assert_eq!(stroke_of(egui::Key::W, &cmd).to_string(), "Ctrl+F4");
        assert_eq!(stroke_of(egui::Key::W, &egui::Modifiers::CTRL).to_string(), "Ctrl+W");
    }

    #[test]
    fn shown_shortcuts_use_cmd_on_a_mac_except_control_keys() {
        let one = |text: &str, mac: bool| shortcut_text(std::slice::from_ref(&text.parse::<Stroke>().unwrap()), mac);
        assert_eq!(one("Ctrl+Z", true), "Cmd+Z");
        assert_eq!(one("Ctrl+Shift+S", true), "Cmd+Shift+S");
        assert_eq!(one("Ctrl+Alt+S", true), "Cmd+Alt+S");
        assert_eq!(one("Ctrl+PageUp", true), "Cmd+Page Up");
        assert_eq!(one("Ctrl+Z", false), "Ctrl+Z");
        assert_eq!(one("Ctrl+Tab", true), "Ctrl+Tab");
        assert_eq!(one("Ctrl+Shift+Tab", true), "Ctrl+Shift+Tab");
        assert_eq!(one("Ctrl+W", true), "Ctrl+W");
        let chord: Vec<Stroke> = ["Ctrl+Alt+K", "Ctrl+,"].iter().map(|s| s.parse().unwrap()).collect();
        assert_eq!(shortcut_text(&chord, true), "Cmd+Alt+K,Cmd+,");
        let keys = Keys::altium();
        let save = keys.shortcut_or("app.save", Context::Pcb, "Ctrl+S");
        assert_eq!(save, if cfg!(target_os = "macos") { "Cmd+S" } else { "Ctrl+S" });
    }

    /// Choosing a menu item and typing its shortcut run the same command id, for every item of both menus.
    #[test]
    fn every_menu_item_and_its_chord_run_the_same_command() {
        use super::super::outline::{Node, Ui};
        fn leaves<'a>(ns: &'a [Node], out: &mut Vec<&'a str>) {
            for n in ns {
                match &n.command {
                    Some(c) if n.children.is_empty() => out.push(c),
                    _ => leaves(&n.children, out),
                }
            }
        }
        let mut ui = Ui::load();
        let mut keys = Keys::altium();
        bind_menus(&mut ui, &mut keys);
        let (mut checked, mut bad) = (0, Vec::new());
        for (menus, ctx) in [(&ui.sch_menus, Context::Schematic), (&ui.pcb_menus, Context::Pcb)] {
            let mut commands = Vec::new();
            leaves(menus, &mut commands);
            for command in commands {
                for b in keys.map.bindings.iter().filter(|b| b.command == command && (b.context == ctx || b.context == Context::Any)) {
                    let mut k = Keys::new(keys.map.clone());
                    // X, Y and Space act only while something is held (`when = "active"`).
                    let active = b.when == When::Active;
                    let got = b.keys.iter().fold(None, |_, s| k.press_text(&s.to_string(), ctx, active));
                    let chord = b.keys.iter().map(|s| s.to_string()).collect::<Vec<_>>().join(",");
                    if got.as_deref() != Some(command) {
                        bad.push(format!("{chord} in {ctx:?} must run {command}, the id its menu item runs, but runs {got:?}"));
                    }
                    checked += 1;
                }
            }
        }
        bad.sort();
        bad.dedup();
        assert!(bad.is_empty(), "{} menu chords run another command:\n{}", bad.len(), bad.join("\n"));
        assert!(checked > 100, "only {checked} menu chords checked");
    }

    #[test]
    fn save_preserves_text_queued_in_the_same_frame() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.set_keymap(super::super::presets::builtin(super::super::presets::Preset::Altium));
        let mut draft = String::new();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            ui.text_edit_singleline(&mut draft).request_focus();
        });
        output.textures_delta.clear();

        let modifiers = egui::Modifiers { mac_cmd: true, command: true, ..Default::default() };
        let input = egui::RawInput {
            events: vec![
                egui::Event::Text("Z".into()),
                egui::Event::Key { key: egui::Key::S, physical_key: None, pressed: true, repeat: false, modifiers },
            ],
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            shell.handle_keys(ui.ctx());
            ui.text_edit_singleline(&mut draft);
            shell.finish_key_save(ui.ctx());
        });
        output.textures_delta.clear();
        assert_eq!(draft, "Z");
        let save = shell.keys.pending_save.unwrap();
        assert_eq!(save.command, "app.save");
        assert!(!save.release_focus);
    }

    #[test]
    fn pcb_tab_expands_in_three_stages_round_and_round_and_delete_keeps_canvas_focus() {
        for delete_key in [egui::Key::Delete, egui::Key::Backspace] {
            let ctx = egui::Context::default();
            let mut shell = Shell::new(&ctx, None);
            shell.set_keymap(Keys::altium().base);
            shell.home.active = false;
            shell.active = shell.docs.iter().position(|d| d.board().is_some()).unwrap();
            let run = |shell: &mut Shell, id, args| shell.session.run(id, args).unwrap();
            run(&mut shell, "pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, 0], ["5mm", "2mm"], ["10mm", 0]], "width": "0.25mm"}));
            run(&mut shell, "pcb.place.via", json!({"board": 0, "at": ["10mm", 0], "diameter": "0.6mm", "hole": "0.3mm"}));
            run(&mut shell, "pcb.place.line", json!({"board": 0, "layer": 1, "points": [["10mm", 0], ["15mm", 0]], "width": "0.25mm"}));
            run(&mut shell, "pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, "5mm"], ["5mm", "5mm"]], "width": "0.25mm"}));
            let ids: Vec<_> = shell.session.project.boards[0].items.iter().map(|i| i.id).collect();
            assert_eq!(ids.len(), 5);
            let sel = |ids: &[coppercraft_model::Id]| -> Vec<_> {
                ids.iter().map(|id| Sel::Board { board: 0, id: id.0 }).collect()
            };
            shell.session.selection = sel(&ids[..1]);

            let mut panel_field = String::new();
            let mut frame = |shell: &mut Shell, keys: &[(egui::Key, bool)]| {
                let mut input = egui::RawInput {
                    events: keys.iter().map(|&(key, pressed)| egui::Event::Key {
                        key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE,
                    }).collect(),
                    ..Default::default()
                };
                shell.pcb_tab_events(&ctx, &mut input.events);
                let mut output = ctx.run_ui(input, |ui| {
                    shell.handle_keys(ui.ctx());
                    ui.text_edit_singleline(&mut panel_field);
                });
                output.textures_delta.clear();
            };
            let tab = egui::Key::Tab;
            let mut assert_stage = |shell: &mut Shell, events: &[(egui::Key, bool)], count| {
                frame(shell, events);
                let expected = sel(&ids[..count]);
                assert_eq!(shell.session.selection.len(), count);
                assert!(expected.iter().all(|s| shell.session.selection.contains(s)));
                assert!(!ctx.egui_wants_keyboard_input(), "Tab must leave focus on the canvas");
            };
            assert_stage(&mut shell, &[(tab, true)], 2);
            assert_stage(&mut shell, &[(tab, true)], 2);
            assert_stage(&mut shell, &[(tab, false)], 2);
            for count in [3, 4, 2, 3, 4] {
                assert_stage(&mut shell, &[(tab, true), (tab, false)], count);
            }
            frame(&mut shell, &[(delete_key, true), (delete_key, false)]);
            assert_eq!(shell.session.project.boards[0].items.iter().map(|i| i.id).collect::<Vec<_>>(), [ids[4]]);
            assert!(shell.session.selection.is_empty());
        }
    }

    #[test]
    fn x_and_g_depend_on_whether_a_tool_is_active() {
        let mut k = Keys::altium();
        // Dragging or placing: X mirrors.
        assert_eq!(k.press_text("X", Context::Pcb, true).as_deref(), Some("edit.mirror_x"));
        // Idle: X starts a chord, X,A deselects everything.
        assert_eq!(k.press_text("X", Context::Pcb, false), None);
        assert_eq!(k.press_text("A", Context::Pcb, false).as_deref(), Some("edit.deselect.all"));
        assert_eq!(k.press_text("X", Context::Schematic, false), None);
        assert_eq!(k.press_text("A", Context::Schematic, false).as_deref(), Some("edit.deselect.all"));
        // PCB: G,G sets the grid; T,M clears the error markers.
        assert_eq!(k.press_text("G", Context::Pcb, false), None);
        assert_eq!(k.press_text("G", Context::Pcb, false).as_deref(), Some("view.grids.set_snap_grid"));
        assert_eq!(k.press_text("T", Context::Pcb, false), None);
        assert_eq!(k.press_text("M", Context::Pcb, false).as_deref(), Some("pcb.tools.reset_error_markers"));
        // L flips the layer while a part is in hand and otherwise opens Layers and Display.
        assert_eq!(k.press_text("L", Context::Pcb, true).as_deref(), Some("pcb.layer.flip"));
        assert_eq!(k.press_text("L", Context::Pcb, false).as_deref(), Some("view.view_configuration"));
    }

    #[test]
    fn a_half_typed_chord_opens_the_menu_for_its_letters() {
        let s = super::super::Shell::new(&egui::Context::default(), None);
        for ctx_menus in [&s.ui.sch_menus, &s.ui.pcb_menus] {
            let place = chord_menu(ctx_menus, "P").expect("P opens the Place menu");
            assert!(place.iter().any(|n| n.command.is_some()), "it lists the Place items");
            let sub = place.iter().find(|n| !n.children.is_empty()).expect("Place has a submenu");
            let letter = sub.label.chars().nth(sub.accel.expect("the submenu has an accelerator")).unwrap();
            assert_eq!(chord_menu(ctx_menus, &format!("P,{letter}")).map(<[_]>::len), Some(sub.children.len()), "P,{letter} opens {}", sub.label);
            assert!(chord_menu(ctx_menus, "T").is_some(), "T opens Tools");
            assert!(chord_menu(ctx_menus, "Shift+P").is_none());
        }
    }

    /// A opens Edit > Align on a sheet and a board, and every row's underlined letter runs that row.
    #[test]
    fn a_opens_the_align_menu_and_its_letters_run_the_rows() {
        let s = Shell::new(&egui::Context::default(), None);
        let mut k = Keys::altium();
        bind_menus(&mut super::super::outline::Ui::load(), &mut k);
        for (menus, ctx, count) in [(&s.ui.sch_menus, Context::Schematic, 14), (&s.ui.pcb_menus, Context::Pcb, 18)] {
            let rows: Vec<_> = chord_menu(menus, "A").expect("A opens a menu").iter().filter(|n| !n.separator).collect();
            assert_eq!(rows.len(), count);
            assert_eq!(rows.last().unwrap().command.as_deref(), Some("edit.align.align"), "the dialog is last");
            for row in rows {
                let letter = row.label.chars().nth(row.accel.expect("every row has a letter")).unwrap().to_string();
                assert_eq!(resolves(&mut k, "A", ctx), None);
                assert_eq!(k.pending.as_ref().unwrap().1.len(), count, "no chord without a row");
                assert_eq!(resolves(&mut k, &letter, ctx), row.command, "A,{letter}");
            }
            for (letter, command) in [("L", "edit.align.align_left"), ("R", "edit.align.align_right")] {
                resolves(&mut k, "A", ctx);
                assert_eq!(resolves(&mut k, letter, ctx).as_deref(), Some(command));
            }
            resolves(&mut k, "A", ctx);
            assert_eq!(resolves(&mut k, "Esc", ctx), None);
            assert!(k.pending.is_none(), "Esc closes the menu");
        }
    }

    /// Real key events: A then L in one frame lines up the selection, A then Esc changes nothing,
    /// and an A typed in a text field stays there.
    #[test]
    fn a_then_l_aligns_the_selection_at_once_and_a_field_keeps_its_a() {
        use super::super::DocKind;
        for kind in [DocKind::Schematic, DocKind::Pcb] {
            let ctx = egui::Context::default();
            let mut shell = Shell::new(&ctx, None);
            shell.set_keymap(Keys::altium().base);
            shell.home.active = false;
            shell.active = shell.docs.iter().position(|d| d.kind == kind).unwrap();
            for (x, y) in [(0, 0), (5, 5)] {
                let points = json!([[format!("{x}mm"), format!("{y}mm")], [format!("{}mm", x + 10), format!("{y}mm")]]);
                match kind {
                    DocKind::Schematic => shell.session.run("sch.place.wire", json!({"sheet": 0, "points": points})),
                    DocKind::Pcb => shell.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": points, "width": "0.25mm"})),
                }.unwrap();
            }
            shell.session.selection = match kind {
                DocKind::Schematic => shell.session.project.sheets[0].items.iter().map(|i| Sel::Sheet { sheet: 0, id: i.id.0 }).collect(),
                DocKind::Pcb => shell.session.project.boards[0].items.iter().map(|i| Sel::Board { board: 0, id: i.id.0 }).collect(),
            };
            let mut field = String::new();
            let mut press = |shell: &mut Shell, keys: &[egui::Key], typing: bool| {
                let key = |key, pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
                let mut events: Vec<_> = keys.iter().flat_map(|&k| [key(k, true), key(k, false)]).collect();
                if typing {
                    events.push(egui::Event::Text("a".into()));
                }
                // The field takes or gives up the keyboard before the keys arrive.
                for input in [Default::default(), Default::default(), egui::RawInput { events, ..Default::default() }] {
                    let mut out = ctx.run_ui(input, |ui| {
                        shell.handle_keys(ui.ctx());
                        let r = ui.text_edit_singleline(&mut field);
                        if typing { r.request_focus() } else { r.surrender_focus() }
                    });
                    out.textures_delta.clear();
                }
            };
            let edits = shell.session.edits;
            press(&mut shell, &[egui::Key::A], true);
            assert!(shell.keys.pending.is_none(), "{kind:?}: a field keeps its letters");
            press(&mut shell, &[egui::Key::A], false);
            assert!(shell.keys.pending.is_some(), "{kind:?}: the menu is open");
            press(&mut shell, &[egui::Key::Escape], false);
            assert!(shell.keys.pending.is_none());
            assert_eq!((shell.session.edits, shell.session.selection.len()), (edits, 2), "{kind:?}: Esc only closes the menu");
            press(&mut shell, &[egui::Key::A, egui::Key::L], false);
            assert_ne!(shell.session.edits, edits, "{kind:?}: A, L runs Align Left");
            assert_eq!(field, "a");
        }
    }

    #[test]
    fn j_is_the_jump_chord() {
        let mut k = Keys::altium();
        assert_eq!(k.press_text("J", Context::Pcb, false), None);
        assert_eq!(k.press_text("C", Context::Pcb, false).as_deref(), Some("edit.jump.jump_to_component"));
        assert_eq!(k.press_text("J", Context::Schematic, false), None);
        assert_eq!(k.press_text("C", Context::Schematic, false).as_deref(), Some("edit.jump.jump_to_component"));
        assert_eq!(k.press_text("J", Context::Schematic, false), None);
        assert_eq!(k.press_text("N", Context::Schematic, false).as_deref(), Some("edit.jump.jump_to_net"));
    }

    /// Every chord in the Altium keymap runs something: a built command (soon::BUILT), an engine
    /// command, or one of the keyboard-only ids the key handler itself takes. The only exceptions are
    /// shortcuts of features not built yet; they show a Soon badge and are listed here on purpose,
    /// so a typo in the keymap (or a feature that gets built) shows up as a failure.
    #[test]
    fn every_chord_resolves_to_a_registered_command() {
        const NOT_BUILT_YET: &[&str] = &[
            "edit.select.board", "pcb.route.interactive_multi_routing",
            "pcb.design.board_shape.define_from_3d_body", "pcb.design.board_shape.move_board_vertices", "pcb.design.board_shape.auto_position_sheet",
        ];
        let engine: std::collections::HashSet<&str> = coppercraft_engine::commands::all().iter().map(|c| c.id).collect();
        let map = Keymap::from_toml(ALTIUM).unwrap();
        let known = |c: &str| matches!(c, "app.cancel" | "place.backspace" | "place.enter") || crate::shell::soon::is_built(c) || engine.contains(c);
        let mut bad: Vec<String> = map.bindings.iter().filter(|b| !known(&b.command) && !NOT_BUILT_YET.contains(&b.command.as_str())).map(|b| format!("{} -> {}", b.keys.iter().map(|s| s.to_string()).collect::<Vec<_>>().join(","), b.command)).collect();
        bad.sort();
        bad.dedup();
        assert!(bad.is_empty(), "chords whose command is neither built nor an engine command ({}):\n{}", bad.len(), bad.join("\n"));
        let stale: Vec<_> = NOT_BUILT_YET.iter().filter(|c| known(c)).collect();
        assert!(stale.is_empty(), "built now, remove from NOT_BUILT_YET: {stale:?}");
    }
}
