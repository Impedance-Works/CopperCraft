//! Help > Report a Bug and Help > Request a Feature: a window with what is written on the left and
//! exactly what Copy puts on the clipboard on the right. Builds with a report service can also
//! send it in the background; the fields stay until the app closes.

mod send;

use super::dialog::{self, Part, Popup, Size};
use super::jobs::Job;
use super::Shell;
use egui::{Frame, Margin, RichText, Stroke, Ui, UiBuilder, vec2};
use send::Outcome;
use solidcraft_theme::Tokens;
use std::time::{Duration, Instant};

/// How long the footer says "Copied" after Copy.
const COPIED: Duration = Duration::from_secs(2);
/// Space between the fields and the preview.
const GAP: f32 = 24.0;
/// A field of several lines is this many rows tall before the column scrolls.
const ROWS: usize = 8;

/// Which report the window is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Bug,
    Feature,
}

#[derive(Default)]
struct Fields {
    title: String,
    first: String,
    second: String,
}

pub struct State {
    open: Option<Kind>,
    bug: Fields,
    feature: Fields,
    copied: Option<Instant>,
    /// Where reports go in this build; none leaves the window as it was.
    pub(super) address: Option<String>,
    sending: Option<(Kind, Job<Outcome>)>,
    done: Option<Kind>,
    failed: Option<(Kind, &'static str)>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            open: None,
            bug: Fields::default(),
            feature: Fields::default(),
            copied: None,
            address: option_env!("COPPERCRAFT_REPORT_URL").filter(|u| u.starts_with("https://")).map(str::to_owned),
            sending: None,
            done: None,
            failed: None,
        }
    }
}

impl State {
    fn fields_mut(&mut self, kind: Kind) -> &mut Fields {
        match kind {
            Kind::Bug => &mut self.bug,
            Kind::Feature => &mut self.feature,
        }
    }
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Bug => "bug",
            Self::Feature => "feature",
        }
    }

    fn window_title(self) -> &'static str {
        match self {
            Self::Bug => "Report a Bug",
            Self::Feature => "Request a Feature",
        }
    }

    fn labels(self) -> [&'static str; 3] {
        match self {
            Self::Bug => ["Title", "What happened", "What you expected"],
            Self::Feature => ["Title", "What you want", "Why"],
        }
    }

    fn leads(self) -> [&'static str; 2] {
        match self {
            Self::Bug => ["What happened: ", "What I expected: "],
            Self::Feature => ["What I want: ", "Why: "],
        }
    }
}

/// The system as people know it.
fn system() -> &'static str {
    match std::env::consts::OS {
        "macos" => "macOS",
        "windows" => "Windows",
        "linux" => "Linux",
        os => os,
    }
}

/// The last line of a report: which CopperCraft, and on what.
fn signature() -> String {
    let built = crate::version::built_line().map(|line| format!(", {}", line.replacen('B', "b", 1))).unwrap_or_default();
    format!("CopperCraft {}{built}, {}", crate::version::label(), system())
}

/// The version sent with a report, with the build where the version alone does not name it.
fn sent_version() -> String {
    use crate::version::{NUMBER, identity, label};
    let build = identity();
    if build == NUMBER { label().into() } else { format!("{} ({build})", label()) }
}

/// The report as plain text: the preview shows it and Copy puts it on the clipboard.
fn report_text(kind: Kind, fields: &Fields) -> String {
    let mut lines = Vec::new();
    let title = fields.title.trim();
    if !title.is_empty() {
        lines.push(title.to_string());
    }
    for (lead, body) in kind.leads().into_iter().zip([&fields.first, &fields.second]) {
        let body = body.trim();
        if !body.is_empty() {
            lines.push(format!("{lead}{body}"));
        }
    }
    lines.push(signature());
    lines.join("\n")
}

impl Shell {
    /// Help > Report a Bug or Request a Feature: open the window for `kind`, keeping what was typed.
    pub(super) fn report_show(&mut self, kind: Kind) {
        self.report.open = Some(kind);
        self.report.copied = None;
        if self.report.sending.is_none() {
            self.report.done = None;
            self.report.failed = None;
        }
    }

    /// Draw the report window while it is open.
    pub(super) fn report_window(&mut self, ctx: &egui::Context) {
        let finished = self.report.sending.as_mut().and_then(|(kind, job)| job.poll_done().map(|result| (*kind, result)));
        if let Some((kind, result)) = finished {
            self.report.sending = None;
            match result {
                Ok(Outcome::Sent) => {
                    self.report.done = Some(kind);
                    self.report.failed = None;
                    *self.report.fields_mut(kind) = Fields::default();
                }
                Ok(outcome) => self.report.failed = Some((kind, outcome.message())),
                Err(_) => self.report.failed = Some((kind, Outcome::Failed.message())),
            }
        }
        let State { open, bug, feature, copied, address, sending, done, failed } = &mut self.report;
        let Some(kind) = *open else { return };
        let fields = match kind {
            Kind::Bug => bug,
            Kind::Feature => feature,
        };
        let sending_now = sending.is_some();
        let sent = *done == Some(kind);
        let direct = address.as_deref();
        let can_copy = !fields.title.trim().is_empty();
        let (mut copy, mut close, mut go) = (false, false, false);
        let shown = Popup { id: "report", title: kind.window_title(), subtitle: "", size: Size::Edge(1080, 700) }.show(ctx, |ui, part| match part {
            Part::Body if sent => {
                ui.label(Outcome::Sent.message());
            }
            Part::Body => body(ui, kind, &mut *fields, direct.is_some()),
            Part::Buttons if sent => {
                close |= dialog::button(ui, "Close").clicked();
            }
            Part::Buttons => {
                if direct.is_some() {
                    let label = if sending_now { "Sending..." } else { "Send Report" };
                    go |= dialog::main_button(ui, label, !sending_now && send::sendable(kind, fields)).clicked();
                    copy |= dialog::button_when(ui, "Copy", can_copy).clicked();
                    close |= dialog::button(ui, "Cancel").clicked();
                } else {
                    copy |= dialog::main_button(ui, "Copy", can_copy).clicked();
                    close |= dialog::button(ui, "Cancel").clicked();
                }
            }
            Part::Status if sent => {}
            Part::Status => {
                let too_long = if direct.is_some() { send::too_long(kind, fields) } else { None };
                if let Some(text) = too_long {
                    dialog::problem(ui, &text);
                } else {
                    let left = if copy {
                        Some(COPIED)
                    } else {
                        (*copied).and_then(|at| {
                            let left = COPIED.saturating_sub(at.elapsed());
                            (!left.is_zero()).then_some(left)
                        })
                    };
                    match left {
                        Some(left) => {
                            ui.label("Copied");
                            ui.ctx().request_repaint_after(left);
                        }
                        None => {
                            *copied = None;
                            let failure = match failed.as_ref() {
                                Some((k, why)) if *k == kind => Some(*why),
                                _ => None,
                            };
                            match (direct, failure) {
                                (None, _) => {}
                                (Some(_), Some(why)) => dialog::problem(ui, why),
                                (Some(_), None) => drop(ui.label("It goes to the CopperCraft team.")),
                            }
                        }
                    }
                }
            }
        });
        if direct.is_none() {
            copy |= shown.enter && can_copy;
        }
        if copy {
            ctx.copy_text(report_text(kind, fields));
            *copied = Some(Instant::now());
        }
        if go && let Some(url) = direct {
            let body = send::body(kind, fields, &sent_version(), system());
            let url = url.to_string();
            *sending = Some((kind, Job::start("Sending the report", ctx, move |_| send::post(&url, &body))));
            *failed = None;
            ctx.request_repaint();
        }
        if close || shown.close {
            *open = None;
        }
    }
}

/// The two columns, each scrolling when the window is smaller than what it holds.
fn body(ui: &mut Ui, kind: Kind, fields: &mut Fields, sends: bool) {
    let outer = ui.available_rect_before_wrap();
    let area = outer.shrink2(vec2(24.0, 16.0));
    let left_w = ((area.width() - GAP) * 0.5).max(120.0);
    let right_x = area.left() + left_w + GAP;
    let right_w = (area.right() - right_x).max(80.0);
    let height = area.height().max(40.0);
    let mut left = ui.new_child(UiBuilder::new().max_rect(egui::Rect::from_min_size(area.min, vec2(left_w, height))).id_salt("report_fields"));
    let mut right = ui.new_child(UiBuilder::new().max_rect(egui::Rect::from_min_size(egui::pos2(right_x, area.top()), vec2(right_w, height))).id_salt("report_preview"));
    egui::ScrollArea::vertical().id_salt("report_fields_scroll").max_height(height).auto_shrink([false, false]).show(&mut left, |ui| fields_column(ui, kind, fields));
    egui::ScrollArea::vertical().id_salt("report_preview_scroll").max_height(height).auto_shrink([false, false]).show(&mut right, |ui| preview(ui, kind, fields, height, sends));
    ui.advance_cursor_after_rect(outer);
}

fn fields_column(ui: &mut Ui, kind: Kind, fields: &mut Fields) {
    let labels = kind.labels();
    ui.spacing_mut().item_spacing.y = 8.0;
    ui.label(labels[0]);
    dialog::field(ui, &mut fields.title, ui.available_width());
    ui.add_space(4.0);
    ui.label(labels[1]);
    multiline(ui, &mut fields.first);
    ui.add_space(4.0);
    ui.label(labels[2]);
    multiline(ui, &mut fields.second);
}

fn multiline(ui: &mut Ui, text: &mut String) {
    let t = Tokens::get();
    let frame = Frame::NONE.fill(t.control_fill).corner_radius(6).inner_margin(Margin::symmetric(8, 5)).stroke(Stroke::new(1.0, t.control_border));
    ui.add(egui::TextEdit::multiline(text).desired_rows(ROWS).desired_width(f32::INFINITY).frame(frame));
}

/// `height` is that of the column, which the box fills.
fn preview(ui: &mut Ui, kind: Kind, fields: &Fields, height: f32, sends: bool) {
    let t = Tokens::get();
    let bottom = ui.cursor().top() + height;
    ui.spacing_mut().item_spacing.y = 8.0;
    ui.label(if sends { "Exactly what will be sent" } else { "Exactly what will be copied" });
    Frame::NONE.fill(t.control_fill).stroke(Stroke::new(1.0, t.control_border)).corner_radius(6).inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        // Less the margin and the line round it.
        ui.set_min_height((bottom - ui.cursor().top() - 12.0).max(0.0));
        ui.spacing_mut().item_spacing.y = 6.0;
        let has_title = !fields.title.trim().is_empty();
        for (i, line) in report_text(kind, fields).lines().enumerate() {
            let text = if i == 0 && has_title { RichText::new(line).strong() } else { RichText::new(line) };
            ui.add(egui::Label::new(text).wrap());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_bug_report_has_every_answer_and_the_app_line() {
        let f = Fields { title: "Crash on route".into(), first: "It closed after a via.".into(), second: "A via on the board.".into() };
        let want = format!("Crash on route\nWhat happened: It closed after a via.\nWhat I expected: A via on the board.\n{}", signature());
        assert_eq!(report_text(Kind::Bug, &f), want);
    }

    #[test]
    fn a_report_with_only_a_title_leaves_the_empty_lines_out() {
        let f = Fields { title: "Crash".into(), ..Default::default() };
        assert_eq!(report_text(Kind::Bug, &f), format!("Crash\n{}", signature()));
    }

    #[test]
    fn a_feature_request_says_what_is_wanted_and_why() {
        let f = Fields { title: "Dark board".into(), first: "A dark canvas.".into(), second: "Less glare.".into() };
        let want = format!("Dark board\nWhat I want: A dark canvas.\nWhy: Less glare.\n{}", signature());
        assert_eq!(report_text(Kind::Feature, &f), want);
    }

    #[test]
    fn both_commands_open_the_window() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("help.report_bug");
        assert_eq!(s.report.open, Some(Kind::Bug));
        s.dispatch("help.request_feature");
        assert_eq!(s.report.open, Some(Kind::Feature));
    }

    fn texts(shapes: &[egui::epaint::ClippedShape]) -> Vec<String> {
        fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(text) => out.push(text.galley.job.text.clone()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        shapes.iter().for_each(|s| walk(&s.shape, &mut out));
        out
    }

    fn draw(ctx: &egui::Context, s: &mut Shell) -> Vec<String> {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| s.report_window(ui.ctx()));
        out.textures_delta.clear();
        texts(&out.shapes)
    }

    #[test]
    fn without_an_address_the_window_has_no_send_report() {
        let ctx = egui::Context::default();
        let mut s = Shell::new(&ctx, None);
        s.report.address = None;
        s.dispatch("help.report_bug");
        let _ = draw(&ctx, &mut s);
        let seen = draw(&ctx, &mut s);
        assert!(!seen.iter().any(|t| t == "Send Report"), "{seen:?}");
        assert!(seen.iter().any(|t| t == "Copy"), "{seen:?}");
        assert!(seen.iter().any(|t| t == "Exactly what will be copied"), "{seen:?}");
    }

    #[test]
    fn with_an_address_the_window_offers_to_send() {
        let ctx = egui::Context::default();
        let mut s = Shell::new(&ctx, None);
        s.report.address = Some("https://reports.example".into());
        s.dispatch("help.report_bug");
        let _ = draw(&ctx, &mut s);
        let seen = draw(&ctx, &mut s);
        for text in ["Send Report", "Copy", "Cancel", "Exactly what will be sent", "It goes to the CopperCraft team."] {
            assert!(seen.iter().any(|t| t == text), "{text} missing from {seen:?}");
        }
        assert!(!seen.iter().any(|t| t == "Exactly what will be copied"), "{seen:?}");
    }
}
