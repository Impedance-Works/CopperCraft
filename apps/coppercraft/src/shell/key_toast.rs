//! Shortcut feedback: a command run from a shortcut or chord (not a menu click) shows a brief
//! pill at the bottom centre of the canvas with its icon, its title and the keys, such as
//! "Toggle Units · Q", or the result's short summary. A failure shows its error in a red pill
//! (Messages gets it as before). While a chord is part typed the pill shows the keys so far
//! ("P, …"). It fades in fast, holds 1.2 s and fades out over 0.4 s; a new one replaces it. It is
//! painted on its own layer, so it never takes input or focus. Preferences > Keyboard Shortcuts
//! > "Show shortcut feedback" turns it off.

use super::Shell;
use super::msgs::Sev;
use egui::{Color32, FontId, LayerId, Order, Rect, Stroke, StrokeKind, pos2, vec2};
use std::time::{Duration, Instant};

const FADE_IN: f32 = 0.08;
const HOLD: f32 = 1.2;
const FADE_OUT: f32 = 0.4;
/// Result summaries longer than this are left to Messages.
const SHORT: usize = 60;

/// What a shortcut ran, for the pill.
#[derive(Clone, Debug)]
pub struct KeyToast {
    pub title: String,
    /// The keys as typed: "Q", "T,G,A".
    pub chord: String,
    pub icon: Option<String>,
    /// The result's short summary, or the error.
    pub text: Option<String>,
    pub error: bool,
    pub at: Instant,
}

impl KeyToast {
    /// Opacity `elapsed` after it appeared, or None once it has faded out.
    fn alpha(elapsed: f32) -> Option<f32> {
        match elapsed {
            e if e < FADE_IN => Some(e / FADE_IN),
            e if e < FADE_IN + HOLD => Some(1.0),
            e if e < FADE_IN + HOLD + FADE_OUT => Some(1.0 - (e - FADE_IN - HOLD) / FADE_OUT),
            _ => None,
        }
    }
}

impl Shell {
    /// Run a command from a shortcut or chord and show what it did.
    pub(super) fn key_run(&mut self, command: &str, chord: &str) {
        let before = self.messages.items.last().map_or(0, |m| m.no);
        let routing = matches!(self.tool, super::tools::Tool::Route { .. } | super::tools::Tool::Pair);
        let wiring = self.kind() == super::DocKind::Schematic && self.wiring();
        let holding = self.hold_name().is_some();
        use super::tools::Tool;
        let placing = matches!(self.tool, Tool::PlacePart { .. } | Tool::Power { .. } | Tool::Label { .. } | Tool::Paste { .. });
        self.key_command(command);
        // The keys that act on the tool in hand (Backspace, Enter while placing) need no pill.
        if !super::prefs::get().key_feedback || command.starts_with("place.") {
            return;
        }
        let new = || self.messages.items.iter().rev().take_while(|m| m.no > before);
        let error = new().find(|m| m.sev == Sev::Error && !m.suppressed).map(|m| m.text.clone());
        let summary = new().find(|m| m.sev == Sev::Info).map(|m| m.text.clone()).filter(|t| t != "done" && t.chars().count() <= SHORT);
        let icon = self.ui.all().find_map(|n| find_icon(n, command));
        let title = self.label_of(command).or_else(|| self.session.command(command).map(|c| c.title.to_string())).unwrap_or_else(|| super::keys::humanize(command));
        // While routing or wiring, Space flips the corner and Shift+Space picks its style: say so, with the
        // posture they leave, not "Rotate Selection".
        let (title, summary) = match command {
            "edit.rotate" if self.vias_riding() => ("Turn Vias".to_string(), None),
            "edit.rotate" if routing => ("Flip Corner".to_string(), Some(self.route_posture())),
            "edit.cycle_corner_mode" if routing => ("Corner Mode".to_string(), Some(self.route_posture())),
            "edit.cycle_corner_mode" if holding => ("Corner Mode".to_string(), self.hold_name().map(str::to_string)),
            // While placing, Space turns what is on the cursor: nothing selected is rotated.
            "edit.rotate" | "edit.cycle_corner_mode" if placing => ("Rotate".to_string(), None),
            "edit.rotate" if wiring => ("Flip Corner".to_string(), Some(coppercraft_engine::sch_snap::CORNERS[self.ssnap.corner as usize].to_string())),
            "edit.cycle_corner_mode" if wiring => ("Corner Mode".to_string(), Some(coppercraft_engine::sch_snap::CORNERS[self.ssnap.corner as usize].to_string())),
            // A summary that already starts with the title ("Copy: 3 objects") is not said twice.
            _ => {
                let summary = summary.map(|t| t.strip_prefix(&format!("{title}: ")).map_or(t.clone(), str::to_string));
                (title, summary)
            }
        };
        self.keys.toast = Some(KeyToast { title, chord: chord.into(), icon, error: error.is_some(), text: error.or(summary), at: Instant::now() });
    }

    /// One typed stroke as the scripted runs give it ("P", "Ctrl+Z"): a finished chord runs with
    /// the pill, like a real key press.
    pub(super) fn press_run(&mut self, stroke: &str) {
        let before = self.keys.pending.as_ref().map(|(typed, _)| typed.clone());
        if let Some(c) = self.press_text(stroke) {
            let last = stroke.parse::<coppercraft_keymap::Stroke>().map_or(stroke.to_string(), |s| s.to_string());
            self.key_run(&c, &before.map_or(last.clone(), |t| format!("{t},{last}")));
        }
    }

    /// The pill, over the bottom centre of the canvas `rect`.
    pub(super) fn key_toast(&mut self, ctx: &egui::Context, rect: Rect) {
        self.keys.pill = None;
        if !super::prefs::get().key_feedback {
            return;
        }
        let painter = ctx.layer_painter(LayerId::new(Order::Foreground, egui::Id::unique("key_toast")));
        let (title, chord, icon, text, error, alpha) = if let Some((typed, _)) = &self.keys.pending {
            (String::new(), format!("{}, \u{2026}", typed.replace(',', ", ")), None, None, false, 1.0)
        } else {
            let Some(k) = &self.keys.toast else { return };
            let Some(a) = KeyToast::alpha(k.at.elapsed().as_secs_f32()) else {
                self.keys.toast = None;
                return;
            };
            ctx.request_repaint_after(Duration::from_millis(16));
            (k.title.clone(), k.chord.clone(), k.icon.clone(), k.text.clone(), k.error, a)
        };
        let fade = |c: Color32| c.gamma_multiply(alpha);
        let ink = fade(Color32::from_gray(0xF2));
        let dim = fade(Color32::from_gray(0xB8));
        let main = FontId::proportional(14.0);
        let small = FontId::proportional(10.5);
        // Title (or the summary or error), then the keys in small capitals.
        let lead = match (&text, error) {
            (Some(e), true) => e.clone(),
            (Some(s), false) => format!("{title}: {s}"),
            (None, _) => title,
        };
        let lead = painter.layout_no_wrap(lead, main, ink);
        let keys = painter.layout_no_wrap(chord.to_uppercase(), small, dim);
        let dot = painter.layout_no_wrap(if lead.size().x > 0.0 { "\u{b7}".into() } else { String::new() }, FontId::proportional(13.0), dim);
        let icon_w = if icon.is_some() { 22.0 } else { 0.0 };
        let gap = if lead.size().x > 0.0 { 8.0 } else { 0.0 };
        let w = 32.0 + icon_w + lead.size().x + gap + dot.size().x + gap + keys.size().x;
        let h = 32.0;
        // The pair tool has its keys and its refusals along the bottom: the pill goes above both.
        let floor = match self.tool {
            super::tools::Tool::Pair => super::docking::bar_area(rect).bottom() - 128.0,
            _ => rect.bottom() - 20.0,
        };
        let pill = Rect::from_center_size(pos2(rect.center().x, floor - h / 2.0), vec2(w.min(rect.width() - 24.0), h));
        self.keys.pill = Some(pill);
        let (fill, edge) = if error { (Color32::from_rgba_unmultiplied(120, 24, 28, 200), Color32::from_rgba_unmultiplied(230, 90, 90, 160)) } else { (Color32::from_rgba_unmultiplied(18, 20, 24, 190), Color32::from_rgba_unmultiplied(255, 255, 255, 40)) };
        painter.rect(pill, h / 2.0, fade(fill), Stroke::new(1.0, fade(edge)), StrokeKind::Inside);
        let mut x = pill.left() + 16.0;
        if let Some(name) = icon {
            super::icons::paint(&painter, Rect::from_min_size(pos2(x, pill.center().y - 8.0), vec2(16.0, 16.0)), &name, ink);
            x += icon_w;
        }
        for (g, after) in [(lead, gap), (dot, gap), (keys, 0.0)] {
            let y = pill.center().y - g.size().y / 2.0;
            let gw = g.size().x;
            painter.galley(pos2(x, y), g, ink);
            x += gw + after;
        }
    }
}

fn find_icon(n: &super::outline::Node, command: &str) -> Option<String> {
    if n.command.as_deref() == Some(command) {
        return n.attr("icon").map(String::from);
    }
    n.children.iter().find_map(|c| find_icon(c, command))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortcut_shows_what_it_ran_and_a_menu_click_does_not() {
        let mut s = Shell::new(&egui::Context::default(), None);
        if !super::super::prefs::get().key_feedback {
            return;
        }
        s.dispatch("view.toggle_units");
        assert!(s.keys.toast.is_none(), "a menu click shows no pill");
        s.key_run("view.toggle_units", "Q");
        let k = s.keys.toast.clone().expect("a shortcut shows a pill");
        assert_eq!((k.chord.as_str(), k.error), ("Q", false));
        assert!(!k.title.is_empty());
        // A command that refuses shows its error in the pill, and Messages has it too.
        s.key_run("edit.undo", "Ctrl+Z");
        let k = s.keys.toast.clone().unwrap();
        if k.error {
            let e = k.text.clone().unwrap();
            assert!(s.messages.items.iter().any(|m| m.sev == Sev::Error && m.text == e));
        }
        // Keys that act on the tool in hand show nothing new.
        s.keys.toast = None;
        s.key_run("place.enter", "Enter");
        assert!(s.keys.toast.is_none());
    }

    #[test]
    fn space_and_shift_space_while_routing_name_the_corner_not_rotate() {
        let mut s = Shell::new(&egui::Context::default(), None);
        if !super::super::prefs::get().key_feedback {
            return;
        }
        s.tool = super::super::tools::Tool::Route { points: vec![], net: None, layer: 0 };
        for (cmd, chord, title) in [("edit.rotate", "Space", "Flip Corner"), ("edit.cycle_corner_mode", "Shift+Space", "Corner Mode")] {
            s.key_run(cmd, chord);
            let k = s.keys.toast.clone().unwrap();
            assert_eq!(k.title, title);
            if !k.error {
                assert_eq!(k.text, Some(s.route_posture()));
            }
        }
    }

    #[test]
    fn space_while_placing_says_rotate_not_rotate_selection() {
        let mut s = Shell::new(&egui::Context::default(), None);
        if !super::super::prefs::get().key_feedback {
            return;
        }
        s.tool = super::super::tools::Tool::Power { net: "GND".into(), style: None };
        s.key_run("edit.rotate", "Space");
        assert_eq!(s.keys.toast.clone().unwrap().title, "Rotate");
    }

    #[test]
    fn the_pill_fades_in_holds_and_fades_out() {
        assert_eq!(KeyToast::alpha(0.0), Some(0.0));
        assert_eq!(KeyToast::alpha(0.5), Some(1.0));
        assert!(KeyToast::alpha(FADE_IN + HOLD + FADE_OUT / 2.0).is_some_and(|a| (a - 0.5).abs() < 1e-3));
        assert_eq!(KeyToast::alpha(2.0), None);
    }
}
