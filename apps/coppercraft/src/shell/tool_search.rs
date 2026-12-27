//! Search Tools (S): a small box at the mouse that finds any tool of the editor's menus by
//! name and runs it. Empty, it lists the tools used last.

use super::{Shell, outline::Node, prefs, soon};
use coppercraft_keymap::Context;
use egui::{Align2, Color32, FontId, Rect, Sense, Ui, pos2, text::LayoutJob, vec2};
use solidcraft_theme::Tokens;

/// The command that opens the box.
const OPEN: &str = "app.search_tools";
/// How many tools are remembered, and listed at once.
const ROWS: usize = 8;
const WIDTH: f32 = 350.0;
/// Other words a command is found by, `command = words` a line.
const NAMES: &str = include_str!("../../ui/search_names.txt");

/// One tool, as the menus name it.
pub(super) struct Entry {
    command: String,
    title: String,
    /// The menu the row is in, such as "Place".
    path: String,
    icon: Option<String>,
    shortcut: Option<String>,
    help: &'static str,
    names: &'static str,
}

pub(super) struct Search {
    query: String,
    /// The chosen row of what is listed.
    sel: usize,
    /// Where the box opened; None until its first frame.
    at: Option<egui::Pos2>,
    tools: Vec<Entry>,
    /// The commands used last, newest first.
    recent: Vec<String>,
    /// Where the pointer was on the drawing before the box opened.
    pointer: Option<coppercraft_model::geom::Point>,
    cursor_mils: Option<egui::Pos2>,
}

fn other_names(command: &str) -> &'static str {
    NAMES.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once(" = ")).find(|(c, _)| *c == command).map_or("", |(_, words)| words)
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty())
}

/// How well one lower-case `word` finds `e`, the best first; None when it does not.
fn tier(e: &Entry, title: &str, word: &str) -> Option<u8> {
    let starts = |text: &str| words(&text.to_lowercase()).any(|w| w.starts_with(word));
    if title.starts_with(word) {
        Some(0)
    } else if starts(title) {
        Some(1)
    } else if starts(e.names) || starts(&e.path) {
        Some(2)
    } else if title.contains(word) {
        Some(3)
    } else if starts(e.help) {
        Some(4)
    } else {
        None
    }
}

/// The tools `query` finds, best first: every word must be found, then the tools used last,
/// then by title. An empty query lists the tools used last.
fn matches<'a>(tools: &'a [Entry], recent: &[String], query: &str) -> Vec<&'a Entry> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return recent.iter().filter_map(|c| tools.iter().find(|e| &e.command == c)).take(ROWS).collect();
    }
    let used = |e: &Entry| recent.iter().position(|c| c == &e.command).unwrap_or(usize::MAX);
    let mut found: Vec<(u8, usize, String, &Entry)> = tools
        .iter()
        .filter_map(|e| {
            let title = e.title.to_lowercase();
            // The row ranks by its weakest word; a title that starts with all that was typed is first.
            let worst = query.split_whitespace().try_fold(0, |worst, w| tier(e, &title, w).map(|t| t.max(worst)))?;
            Some((if title.starts_with(&query) { 0 } else { worst.max(1) }, used(e), title, e))
        })
        .collect();
    found.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
    found.into_iter().take(ROWS).map(|f| f.3).collect()
}

/// `text` with the parts the typed words find in the accent colour.
fn marked(text: &str, query: &str, font: &FontId, ink: Color32) -> LayoutJob {
    let lower = text.to_ascii_lowercase();
    let mut hit = vec![false; text.len()];
    for w in query.to_lowercase().split_whitespace() {
        for (i, _) in lower.match_indices(w) {
            hit[i..i + w.len()].fill(true);
        }
    }
    let mut job = LayoutJob::default();
    let mut from = 0;
    for (i, c) in text.char_indices() {
        let next = i + c.len_utf8();
        if next == text.len() || hit[next] != hit[from] {
            let color = if hit[from] { Tokens::get().accent } else { ink };
            job.append(&text[from..next], 0.0, egui::TextFormat::simple(font.clone(), color));
            from = next;
        }
    }
    job
}

/// A shortcut as keys, "P V" or "Ctrl M", in a box ending at `right`; returns its left edge.
fn keycap(ui: &Ui, right: f32, cy: f32, chord: &str) -> f32 {
    let t = Tokens::get();
    let text = if chord.len() > 1 { chord.replace([',', '+'], " ") } else { chord.to_string() };
    let galley = ui.painter().layout_no_wrap(text, FontId::monospace(t.font_small), t.form_ink);
    let size = galley.size() + vec2(12.0, 4.0);
    let r = Rect::from_min_size(pos2(right - size.x, cy - size.y / 2.0), size);
    ui.painter().rect(r, t.radius_sm, ui.visuals().extreme_bg_color, ui.visuals().widgets.noninteractive.bg_stroke, egui::StrokeKind::Inside);
    ui.painter().galley(r.center() - galley.size() / 2.0, galley, t.form_ink);
    r.left()
}

fn magnifier(ui: &Ui, c: egui::Pos2) {
    let stroke = egui::Stroke::new(1.4, Tokens::get().form_ink);
    ui.painter().circle_stroke(c - vec2(1.0, 1.0), 4.5, stroke);
    ui.painter().line_segment([c + vec2(2.2, 2.2), c + vec2(5.5, 5.5)], stroke);
}

fn row(ui: &mut Ui, e: &Entry, query: &str, chosen: bool) -> egui::Response {
    let t = Tokens::get();
    let font = FontId::proportional(t.font_label);
    let (r, resp) = ui.allocate_exact_size(vec2(WIDTH, 26.0), Sense::click());
    if chosen {
        ui.painter().rect_filled(r, t.radius_sm, t.accent_soft);
    } else if resp.hovered() {
        ui.painter().rect_filled(r, t.radius_sm, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    if let Some(name) = &e.icon {
        super::icons::paint(ui.painter(), Rect::from_center_size(pos2(r.left() + 14.0, r.center().y), vec2(14.0, 14.0)), name, t.form_ink);
    }
    let mut right = r.right() - 6.0;
    if let Some(chord) = &e.shortcut {
        right = keycap(ui, right, r.center().y, chord) - 8.0;
    }
    // The menu the tool is in, only for what was searched for.
    if !query.is_empty() {
        let galley = ui.painter().layout_job(marked(&e.path, query, &FontId::proportional(t.font_small), t.form_dim));
        let at = Align2::RIGHT_CENTER.anchor_size(pos2(right, r.center().y), galley.size());
        right = at.left() - 8.0;
        ui.painter().galley(at.min, galley, t.form_dim);
    }
    let galley = ui.painter().layout_job(marked(&e.title, query, &font, t.form_ink));
    let room = Rect::from_min_max(pos2(r.left() + 28.0, r.top()), pos2(right, r.bottom()));
    ui.painter().with_clip_rect(room).galley(pos2(room.left(), r.center().y - galley.size().y / 2.0), galley, t.form_ink);
    resp
}

impl Shell {
    /// Keep `command` as the tool used last.
    pub(super) fn note_recent(&mut self, command: &str) {
        if command == "app.cancel" || command == OPEN || !soon::is_built_in(command, self.context()) {
            return;
        }
        let mut p = prefs::get();
        if p.recent_tools.first().is_some_and(|c| c == command) {
            return;
        }
        p.recent_tools.retain(|c| c != command);
        p.recent_tools.insert(0, command.to_string());
        p.recent_tools.truncate(ROWS);
        if let Err(why) = prefs::store(&p) {
            self.messages.push(why);
        }
    }

    /// Every built tool of the active editor's menus, one row a command.
    fn search_entries(&self) -> Vec<Entry> {
        let set = self.menu_set();
        let context: Context = set.context();
        // Icons are mostly on the Active Bar's rows.
        fn icons<'a>(n: &'a Node, out: &mut std::collections::HashMap<&'a str, &'a str>) {
            if let (Some(c), Some(i)) = (&n.command, n.attr("icon")) {
                out.entry(c).or_insert(i);
            }
            n.children.iter().for_each(|c| icons(c, out));
        }
        let mut icon = std::collections::HashMap::new();
        self.ui.all().for_each(|n| icons(n, &mut icon));
        let mut out: Vec<Entry> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut left: Vec<(&Node, &str)> = self.menus_of(set).iter().rev().map(|n| (n, "")).collect();
        while let Some((n, path)) = left.pop() {
            left.extend(n.children.iter().rev().map(|c| (c, n.label.as_str())));
            let Some(c) = n.command.as_deref() else { continue };
            if c == OPEN || super::file_menu::is_recent_entry(c) || !soon::is_built_in(c, context) || !seen.insert(c) {
                continue;
            }
            out.push(Entry {
                command: c.to_string(),
                title: n.label.trim_end_matches('.').to_string(),
                path: path.to_string(),
                icon: icon.get(c).map(|i| i.to_string()),
                shortcut: self.keys.shortcut(c, context),
                // The first sentence says what it does; the rest is for scripts and agents.
                help: self.session.command(c).and_then(|c| c.help.split_inclusive(". ").next()).map_or("", str::trim_end),
                names: other_names(c),
            });
        }
        out
    }

    pub(super) fn search_open(&mut self) {
        self.keys.pending = None;
        self.tool_search = Some(Search {
            query: String::new(),
            sel: 0,
            at: None,
            tools: self.search_entries(),
            recent: prefs::get().recent_tools,
            pointer: self.opts.pointer,
            cursor_mils: self.cursor_mils,
        });
    }

    fn search_run(&mut self, command: &str) {
        if let Some(s) = self.tool_search.take() {
            // The tool starts where the mouse was, not on the box.
            (self.opts.pointer, self.cursor_mils) = (s.pointer, s.cursor_mils);
            self.dispatch(command);
        }
    }

    /// The box's own keys; true while it is open, when no other key is a shortcut.
    pub(super) fn search_keys(&mut self, ctx: &egui::Context) -> bool {
        let Some(s) = &mut self.tool_search else { return false };
        let found = matches(&s.tools, &s.recent, &s.query);
        let n = found.len();
        let key = |k| ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));
        if n > 0 && key(egui::Key::ArrowDown) {
            s.sel = (s.sel + 1) % n;
        }
        if n > 0 && key(egui::Key::ArrowUp) {
            s.sel = (s.sel + n - 1) % n;
        }
        let run = key(egui::Key::Enter).then(|| found.get(s.sel).map(|e| e.command.clone())).flatten();
        // The key that opened the box closes it again while nothing is typed.
        let again = s.query.is_empty()
            && ctx.input(|i| super::keys::strokes_in(&i.events)).iter().any(|stroke| {
                self.keys.map.bindings.iter().any(|b| b.command == OPEN && b.keys.len() == 1 && b.keys[0] == *stroke)
            });
        if again {
            ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Text(_) | egui::Event::Key { .. })));
        }
        if key(egui::Key::Escape) || again {
            self.tool_search = None;
        } else if let Some(c) = run {
            self.search_run(&c);
        }
        true
    }

    pub(super) fn search_window(&mut self, ctx: &egui::Context) {
        let Some(s) = &mut self.tool_search else { return };
        let first = s.at.is_none();
        let at = *s.at.get_or_insert_with(|| ctx.input(|i| i.pointer.latest_pos()).unwrap_or_else(|| ctx.content_rect().center()));
        // The key that opened the box is not part of what is searched for.
        if first {
            ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Text(_))));
        }
        let id = egui::Id::unique("tool_search");
        let mut run = None;
        // What is under the box takes the click outside, so it cannot also place what a tool holds.
        let screen = ctx.content_rect();
        let outside = egui::Area::new(id.with("outside")).order(egui::Order::Foreground).fixed_pos(screen.min).fade_in(false);
        let outside = outside.show(ctx, |ui| ui.allocate_exact_size(screen.size(), Sense::click_and_drag()).1).inner;
        let area = egui::Area::new(id).order(egui::Order::Foreground).fixed_pos(at + vec2(8.0, 8.0)).constrain(true).fade_in(false);
        let shown = area.show(ctx, |ui| egui::Frame::popup(ui.style()).show(ui, |ui| {
            let t = Tokens::get();
            ui.set_width(WIDTH);
            ui.spacing_mut().item_spacing.y = 2.0;
            let field = egui::TextEdit::singleline(&mut s.query)
                .id(id.with("field"))
                .hint_text("Search tools")
                .desired_width(f32::INFINITY)
                .margin(egui::Margin { left: 28, right: 6, top: 6, bottom: 6 });
            let field = ui.add(field);
            ui.painter().rect_stroke(field.rect, t.radius_sm, egui::Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
            magnifier(ui, pos2(field.rect.left() + 14.0, field.rect.center().y));
            field.request_focus();
            if field.changed() {
                s.sel = 0;
            }
            let found = matches(&s.tools, &s.recent, &s.query);
            let query = s.query.trim();
            let small = |ui: &mut Ui, text: String| {
                ui.add(egui::Label::new(egui::RichText::new(text).size(t.font_small).color(t.form_dim)).wrap());
            };
            if query.is_empty() {
                small(ui, if found.is_empty() { "Type to find a tool." } else { "Recent" }.into());
            } else if found.is_empty() {
                small(ui, format!("No tool called \"{query}\"."));
            }
            for (i, e) in found.iter().enumerate() {
                if row(ui, e, query, i == s.sel).clicked() {
                    run = Some(e.command.clone());
                }
            }
            if let Some(help) = found.get(s.sel).map(|e| e.help).filter(|h| !query.is_empty() && !h.is_empty()) {
                ui.separator();
                small(ui, help.replace('`', ""));
            }
        }));
        ctx.move_to_top(shown.response.layer_id);
        if let Some(c) = run {
            self.search_run(&c);
        } else if outside.clicked() || outside.secondary_clicked() || outside.drag_started() {
            self.tool_search = None;
        }
    }
}

#[cfg(test)]
#[path = "tool_search_tests.rs"]
mod tests;
