//! Set Up CopperCraft: the first-start screen asking for the theme, keyboard preset, units and update
//! channel. Every choice is in Preferences too; closing it in any way remembers that it was shown.

use super::dialog::{Part, Popup, Size, button, main_button};
use super::keys::Keys;
use super::presets::{self, Preset};
use super::prop_rows::segmented_in;
use super::{Shell, prefs};
use coppercraft_keymap::Context;
use coppercraft_update::Channel;
use egui::{Align2, Color32, CursorIcon, FontId, Frame, Margin, Painter, Rect, RichText, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2};
use solidcraft_theme::Tokens;

const EXAMPLES: [(&str, &str); 2] = [("Place a part", "sch.place.part"), ("Rotate", "edit.rotate")];
const COLOR_CARD: f32 = 96.0;
const KEY_CARD: f32 = 78.0;
const GAP: f32 = 10.0;

#[derive(Default)]
pub struct State {
    /// The draft while the screen is open.
    pub(super) open: Option<prefs::Prefs>,
    /// To open by itself on a first start, once nothing is in its way.
    due: bool,
}

impl Shell {
    /// Remember whether this start is a new install, so the screen opens once unless already seen.
    pub(super) fn set_up_after_start(&mut self, first_start: bool) {
        self.set_up.due = first_start && !prefs::get().set_up_done;
    }

    /// Help > Set Up CopperCraft: open it again at any time.
    pub(super) fn set_up_show(&mut self) {
        self.set_up.due = false;
        self.whats_new.open = None;
        if self.set_up.open.is_none() {
            self.set_up.open = Some(prefs::get());
        }
    }

    /// Each frame, before the keys go to the document.
    pub(super) fn set_up_window(&mut self, ctx: &egui::Context) {
        if self.rec.waits() || self.altium.asks() {
            return;
        }
        if self.set_up.open.is_none() && self.set_up.due && self.rec.started && !self.job_running() && self.whats_new.open.is_none() && !prefs::get().set_up_done {
            self.set_up.due = false;
            self.set_up.open = Some(prefs::get());
        }
        let Some(mut p) = self.set_up.open.take() else { return };
        let update_built = match self.update_view().kind {
            super::updates::Kind::Itself { built, .. } => Some(built),
            _ => None,
        };
        let (mut start, mut skip, mut theme) = (false, false, None);
        let shown = Popup { id: "set_up", title: "Set Up CopperCraft", subtitle: "All of this is in Preferences too", size: Size::Edge(540, 412) }.show_blocking(ctx, |ui, part| match part {
            Part::Body => _ = Frame::NONE.inner_margin(Margin { left: 24, right: 24, top: 16, bottom: 12 }).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                heading(ui, "Colors");
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = GAP;
                    let width = ((ui.available_width() - GAP) / 2.0).max(1.0);
                    for dark in [true, false] {
                        if color_card(ui, width, dark, p.dark == dark) {
                            p.dark = dark;
                            theme = Some(dark);
                        }
                    }
                });
                ui.add_space(4.0);
                heading(ui, "Keyboard shortcuts");
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = GAP;
                    let width = ((ui.available_width() - GAP) / 2.0).max(1.0);
                    for preset in [Preset::Altium, Preset::KiCad] {
                        if keyboard_card(ui, width, preset, p.keymap == preset) {
                            p.keymap = preset;
                        }
                    }
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(RichText::new("Units").color(Tokens::get().text_dim));
                    if let Some(mm) = segmented_in(ui, vec2(92.0, 30.0), p.units_mm, &[(true, "mm", "Millimeters"), (false, "mil", "Thousandths of an inch")]) {
                        p.units_mm = mm;
                    }
                    if let Some(built) = update_built {
                        ui.add_space(14.0);
                        ui.label(RichText::new("Updates").color(Tokens::get().text_dim));
                        let now = p.update_channel.unwrap_or(built);
                        if let Some(channel) = segmented_in(ui, vec2(206.0, 30.0), now, &[(Channel::Main, "Releases only", "Finished releases only"), (Channel::Staging, "Betas too", "Every change, as soon as it lands")]) {
                            p.update_channel = Some(channel);
                        }
                    }
                });
            }),
            Part::Buttons => {
                start |= main_button(ui, "Start", true).clicked();
                skip |= button(ui, "Skip").clicked();
            }
            Part::Status => {}
        });
        start |= shown.enter;
        skip |= shown.close;
        if start {
            p.set_up_done = true;
            self.prefs_apply(&p);
            prefs::apply_theme(ctx);
        } else if skip {
            solidcraft_theme::set_dark(prefs::get().dark);
            prefs::apply_theme(ctx);
            if let Err(e) = prefs::set_set_up_done(true) {
                self.messages.push(e);
            }
        } else {
            if let Some(dark) = theme {
                solidcraft_theme::set_dark(dark);
                prefs::apply_theme(ctx);
            }
            self.set_up.open = Some(p);
        }
    }
}

fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(13.5).strong());
}

/// A card with a focus ring and accessible name; `add` draws its contents. True when chosen.
fn card(ui: &mut Ui, size: egui::Vec2, on: bool, name: &str, add: impl FnOnce(&Painter, Rect, &Tokens)) -> bool {
    let t = Tokens::get();
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, name));
    let fill = if on { t.accent_soft } else if r.hovered() { t.hover } else { Color32::TRANSPARENT };
    ui.painter().rect(rect, 8.0, fill, Stroke::new(1.0, if on { t.accent } else { t.control_border }), StrokeKind::Inside);
    if r.has_focus() && !on {
        ui.painter().rect_stroke(rect.shrink(2.0), 6.0, Stroke::new(1.0, t.accent), StrokeKind::Inside);
    }
    add(ui.painter(), rect, &t);
    r.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn color_card(ui: &mut Ui, width: f32, dark: bool, on: bool) -> bool {
    let name = if dark { "Dark" } else { "Light" };
    card(ui, vec2(width, COLOR_CARD), on, name, |p, rect, t| {
        let shown = if dark { Tokens::dark() } else { Tokens::light() };
        let frame = Rect::from_min_size(pos2(rect.left() + 16.0, rect.top() + 12.0), vec2(rect.width() - 32.0, 46.0));
        p.rect(frame, 6.0, shown.panel, Stroke::new(1.0, shown.border), StrokeKind::Inside);
        let inset = frame.shrink(4.0);
        let side = (inset.width() * 0.22).max(12.0);
        for x in [inset.left(), inset.right() - side] {
            p.rect(Rect::from_min_size(pos2(x, inset.top()), vec2(side, inset.height())), 3.0, shown.panel_header, Stroke::new(1.0, shown.border), StrokeKind::Inside);
        }
        _ = p.text(pos2(rect.center().x, rect.top() + 76.0), Align2::CENTER_CENTER, name, FontId::proportional(13.5), t.text);
    })
}

fn keyboard_card(ui: &mut Ui, width: f32, preset: Preset, on: bool) -> bool {
    let name = if preset == Preset::KiCad { "KiCad style" } else { "Altium style" };
    let map = Keys::new(presets::builtin(preset));
    let rows: Vec<(&str, Vec<String>)> = EXAMPLES.iter().map(|&(label, command)| (label, shortcut_keys(&map, command))).collect();
    card(ui, vec2(width, KEY_CARD), on, name, |p, rect, t| {
        _ = p.text(pos2(rect.left() + 14.0, rect.top() + 17.0), Align2::LEFT_CENTER, name, FontId::proportional(14.0), t.text);
        for (i, (label, keys)) in rows.iter().enumerate() {
            let cy = rect.top() + 41.0 + i as f32 * 22.0;
            _ = p.text(pos2(rect.left() + 14.0, cy), Align2::LEFT_CENTER, *label, FontId::proportional(13.0), t.text_dim);
            paint_keys(p, rect.right() - 14.0, cy, keys, t);
        }
    })
}

fn shortcut_keys(map: &Keys, command: &str) -> Vec<String> {
    map.shortcut(command, Context::Schematic).map(|keys| keys.split(',').map(str::to_string).collect()).unwrap_or_default()
}

fn paint_keys(p: &Painter, right: f32, cy: f32, keys: &[String], t: &Tokens) {
    let font = FontId::proportional(12.0);
    if keys.is_empty() {
        _ = p.text(pos2(right, cy), Align2::RIGHT_CENTER, "-", font, t.text_dim);
        return;
    }
    let caps: Vec<_> = keys.iter().map(|key| {
        let galley = p.layout_no_wrap(key.clone(), font.clone(), t.text);
        (galley.size().x + 12.0, galley)
    }).collect();
    let gap = 4.0;
    let total: f32 = caps.iter().map(|c| c.0).sum::<f32>() + gap * caps.len().saturating_sub(1) as f32;
    let mut x = right - total;
    for (w, galley) in caps {
        let r = Rect::from_min_size(pos2(x, cy - 10.0), vec2(w, 20.0));
        p.rect(r, 4.0, t.control_fill, Stroke::new(1.0, t.control_border), StrokeKind::Inside);
        p.galley(r.center() - galley.size() / 2.0, galley, t.text);
        x += w + gap;
    }
}

#[cfg(test)]
mod tests {
    use super::super::popout::fake;
    use super::super::whats_new;
    use super::*;
    use egui::{Event, Key, Modifiers};

    type Seen = Vec<(String, Rect)>;

    fn frame(ctx: &egui::Context, s: &mut Shell, events: Vec<Event>) -> Seen {
        fake::pass(ctx, events, |ui| s.set_up_window(ui.ctx())).0
    }

    fn click(ctx: &egui::Context, s: &mut Shell, text: &str) {
        frame(ctx, s, vec![]);
        let seen = frame(ctx, s, vec![]);
        let at = seen.iter().find(|t| t.0 == text).unwrap_or_else(|| panic!("no {text} in {seen:?}")).1.center();
        for events in fake::click(at) {
            frame(ctx, s, events);
        }
    }

    fn press(ctx: &egui::Context, s: &mut Shell, key: Key) {
        frame(ctx, s, vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    }

    #[test]
    fn a_new_install_opens_it_once_and_not_again_after_skip() {
        let ctx = fake::context();
        let mut s = Shell::new(&ctx, None);
        let last = whats_new::last_ran(&prefs::get(), None, false);
        assert_eq!(last, None, "a new install");
        s.set_up_after_start(last.is_none());
        s.rec.started = true;
        frame(&ctx, &mut s, vec![]);
        let seen = frame(&ctx, &mut s, vec![]);
        assert!(s.set_up.open.is_some());
        for text in ["Set Up CopperCraft", "All of this is in Preferences too", "Colors", "Keyboard shortcuts", "Skip", "Start"] {
            assert!(seen.iter().any(|t| t.0 == text), "{text} is not in {seen:?}");
        }
        click(&ctx, &mut s, "Skip");
        assert!(s.set_up.open.is_none());
        assert!(prefs::get().set_up_done);

        let mut next = Shell::new(&ctx, None);
        next.set_up_after_start(whats_new::last_ran(&prefs::get(), None, false).is_none());
        next.rec.started = true;
        frame(&ctx, &mut next, vec![]);
        assert!(next.set_up.open.is_none(), "not again");
    }

    #[test]
    fn an_update_from_0_2_0_never_opens_it() {
        let ctx = fake::context();
        let mut s = Shell::new(&ctx, None);
        let last = whats_new::last_ran(&prefs::get(), Some("0.2.0\n"), true);
        assert_eq!(last.as_deref(), Some("0.2.0"));
        s.set_up_after_start(last.is_none());
        s.rec.started = true;
        frame(&ctx, &mut s, vec![]);
        assert!(s.set_up.open.is_none());
        assert!(!prefs::get().set_up_done);
    }

    #[test]
    fn skip_changes_no_setting_other_than_set_up_done() {
        let ctx = fake::context();
        let mut s = Shell::new(&ctx, None);
        let before = prefs::get();
        assert!(!before.set_up_done);
        s.dispatch("help.set_up");
        click(&ctx, &mut s, "Light");
        assert!(!solidcraft_theme::is_dark(), "the card shows the theme at once");
        click(&ctx, &mut s, "Skip");
        let mut want = before.clone();
        want.set_up_done = true;
        // The tool search lists what was used last; that is not a setting.
        want.recent_tools = vec!["help.set_up".into()];
        assert!(prefs::get() == want);
        assert!(solidcraft_theme::is_dark(), "the theme is back");
        assert!(s.set_up.open.is_none());
        s.dispatch("help.set_up");
        frame(&ctx, &mut s, vec![]);
        assert!(s.set_up.open.is_some(), "Help > Set Up opens it again");
        press(&ctx, &mut s, Key::Escape);
        assert!(s.set_up.open.is_none(), "Escape closes it");
    }

    #[test]
    fn start_saves_units_and_keymap() {
        let ctx = fake::context();
        let mut s = Shell::new(&ctx, None);
        s.dispatch("help.set_up");
        click(&ctx, &mut s, "mm");
        click(&ctx, &mut s, "KiCad style");
        click(&ctx, &mut s, "Start");
        assert!(s.set_up.open.is_none());
        let p = prefs::get();
        assert!(p.units_mm);
        assert_eq!(p.keymap, Preset::KiCad);
        assert!(p.set_up_done);
        assert!(s.units_mm);
        assert_eq!(s.keys.base.bindings, presets::builtin(Preset::KiCad).bindings);
    }

    #[test]
    fn the_two_examples_in_each_keyboard_card_have_keys_in_both_presets() {
        for preset in [Preset::Altium, Preset::KiCad] {
            let map = Keys::new(presets::builtin(preset));
            for (label, command) in EXAMPLES {
                let keys = shortcut_keys(&map, command);
                assert!(!keys.is_empty(), "{} has no keys for {label} ({command})", preset.id());
            }
        }
    }
}
