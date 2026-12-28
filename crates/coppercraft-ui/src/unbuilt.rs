//! Whether what is not built yet is shown, and how a control says so.

use coppercraft_update::Channel;
use egui::{FontId, Rect, Sense, Ui, vec2};
use solidcraft_theme::Tokens;

/// Whether what is not built yet is shown, marked Soon. A development or beta build shows it; a
/// release (or a candidate for one) leaves it out. `COPPERCRAFT_RELEASE_VIEW=1` gives a development
/// build the release's view. It goes by the build, not by the update channel picked in Preferences.
pub fn shown() -> bool {
    #[cfg(any(test, feature = "test-helpers"))]
    if release_view::on() {
        return false;
    }
    static SHOWN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SHOWN.get_or_init(|| shown_in(Channel::built(), std::env::var("COPPERCRAFT_RELEASE_VIEW").is_ok_and(|v| v == "1")))
}

fn shown_in(built: Option<Channel>, release_view: bool) -> bool {
    match built {
        Some(Channel::Main) => false,
        Some(Channel::Staging) => true,
        None => !release_view,
    }
}

/// The release's view for one test: [`shown`] says no on this thread until the guard goes.
#[cfg(any(test, feature = "test-helpers"))]
pub mod release_view {
    thread_local!(static ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

    pub struct Guard;

    impl Drop for Guard {
        fn drop(&mut self) {
            ON.set(false);
        }
    }

    #[must_use]
    pub fn set() -> Guard {
        ON.set(true);
        Guard
    }

    pub fn on() -> bool {
        ON.get()
    }
}

/// A small "Soon" pill ending at `right`, vertically centred on `cy`; returns its width.
pub fn pill(ui: &Ui, right: f32, cy: f32) -> f32 {
    let t = Tokens::get();
    let font = FontId::proportional((t.font_small - 1.0).max(9.0));
    let galley = ui.painter().layout_no_wrap("Soon".into(), font, t.accent);
    let size = galley.size() + vec2(10.0, 2.0);
    let r = Rect::from_min_size(egui::pos2(right - size.x, cy - size.y / 2.0), size);
    ui.painter().rect_filled(r, size.y / 2.0, t.accent_soft);
    ui.painter().galley(r.center() - galley.size() / 2.0, galley, t.accent);
    size.x
}

/// A field that is not built yet: its label greyed, a Soon pill at the right, and no editor.
/// The row stays inside the visible part of the panel (its clip rect, left of a floating scroll
/// bar) and a label too long for it ends in an ellipsis, so the pill is never cut off. A release draws nothing.
pub fn field_row(ui: &mut Ui, label: &str) {
    if !shown() {
        return;
    }
    let t = Tokens::get();
    let right = ui.available_rect_before_wrap().right().min(ui.clip_rect().right() - 8.0);
    let (r, resp) = ui.allocate_exact_size(vec2((right - ui.cursor().left()).max(80.0), 20.0), Sense::hover());
    let pill_w = pill(ui, r.right() - 4.0, r.center().y);
    let mut job = egui::text::LayoutJob::simple_singleline(label.into(), FontId::proportional(t.font_label), t.form_dim);
    job.wrap = egui::text::TextWrapping::truncate_at_width((r.width() - pill_w - 16.0).max(10.0));
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(egui::pos2(r.left() + 4.0, r.center().y - galley.size().y / 2.0), galley, t.form_dim);
    resp.on_hover_text(format!("{label}: coming soon"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_release_leaves_out_what_is_not_built() {
        assert!(!shown_in(Some(Channel::Main), false), "a release or a candidate");
        assert!(shown_in(Some(Channel::Staging), false) && shown_in(Some(Channel::Staging), true), "a beta, whatever is asked");
        assert!(shown_in(None, false) && !shown_in(None, true), "a development build does as asked");
    }
}
