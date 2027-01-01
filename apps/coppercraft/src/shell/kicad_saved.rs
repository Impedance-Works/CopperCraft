//! A small card in the bottom right corner after a save into a project's KiCad files: what was
//! written, what KiCad has no place for, and what could not be written.

use super::{Shell, dialog};
use egui::{Align, Align2, Context, Id, Key, Layout, Modifiers, Rect, RichText, Ui, vec2};
use serde_json::Value;

const WIDTH: f32 = 360.0;
const MARGIN: f32 = 14.0;
const FILES_SHOWN: usize = 8;
const KINDS_SHOWN: usize = 6;
/// How long it stays when nothing in it has unwritten kinds.
const STAYS: f64 = 8.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    name: String,
    written: Vec<String>,
    removed: Vec<String>,
    taken_out: Vec<String>,
    settings: Vec<String>,
    unwritten: Vec<(String, usize)>,
    warnings: Vec<String>,
    backup: Option<String>,
    /// When the time was last looked at, and how long is left before it goes by itself.
    since: Option<f64>,
    left: f64,
}

impl Card {
    pub fn from_answer(name: &str, v: &Value) -> Card {
        let strings = |key: &str| v[key].as_array().map_or_else(Vec::new, |a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect());
        let unwritten = v["unwritten_by_kind"].as_array().map_or_else(Vec::new, |a| {
            a.iter().filter_map(|g| Some((g["kind"].as_str()?.to_string(), g["count"].as_u64()? as usize))).collect()
        });
        Card {
            name: name.into(),
            written: strings("written"),
            removed: strings("removed"),
            taken_out: strings("taken_out"),
            settings: strings("settings"),
            unwritten,
            warnings: strings("warnings"),
            backup: v["backup"].as_str().map(String::from),
            since: None,
            left: STAYS,
        }
    }

    /// Whether it should go now; being hovered holds its time.
    fn gone(&mut self, now: f64, hovered: bool) -> bool {
        if !self.unwritten.is_empty() || !self.warnings.is_empty() {
            return false;
        }
        let since = self.since.replace(now).unwrap_or(now);
        if !hovered {
            self.left -= (now - since).max(0.0);
        }
        self.left <= 0.0
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Act {
    Close,
    Reveal(String),
}

impl Shell {
    pub(super) fn kicad_saved(&mut self, v: &Value) {
        self.kicad_saved = Some(Card::from_answer(&self.session.project.name, v));
    }

    /// Draw the card, if there is one, over the bottom right of `area`.
    pub(super) fn kicad_saved_card(&mut self, ctx: &Context, area: Rect) {
        if self.kicad_saved.is_none() {
            return;
        }
        if !ctx.text_edit_focused() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.kicad_saved = None;
            return;
        }
        let now = ctx.input(|i| i.time);
        let Some(card) = self.kicad_saved.as_ref() else { return };
        let place = egui::Area::new(Id::unique("kicad saved card")).order(egui::Order::Tooltip).pivot(Align2::RIGHT_BOTTOM).fixed_pos(area.right_bottom() - vec2(MARGIN, MARGIN)).fade_in(false);
        let shown = place.show(ctx, |ui| draw(ui, card));
        let hovered = shown.response.contains_pointer();
        let act = shown.inner;
        let Some(card) = self.kicad_saved.as_mut() else { return };
        let gone = card.gone(now, hovered);
        let (left, auto) = (card.left, card.unwritten.is_empty());
        if auto && !gone {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left.max(0.0)));
        }
        let close = matches!(&act, Some(Act::Close)) || gone;
        if let Some(Act::Reveal(path)) = act {
            super::outjob_doc::reveal(std::path::Path::new(&path));
        }
        if close {
            self.kicad_saved = None;
        }
    }
}

fn draw(ui: &mut Ui, card: &Card) -> Option<Act> {
    let t = solidcraft_theme::Tokens::get();
    let mut act = None;
    dialog::frame().corner_radius(6).inner_margin(MARGIN).show(ui, |ui| {
        ui.set_width(WIDTH - 2.0 * MARGIN - 2.0);
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(RichText::new("Saved to KiCad files").font(super::eco::view::bold(ui, t.font_label)).color(t.text)).selectable(false));
            ui.add(egui::Label::new(RichText::new(&card.name).size(t.font_label).color(t.text_dim)).selectable(false));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let cross = egui::Button::new(RichText::new("\u{d7}").size(18.0).color(t.text_dim)).frame(false);
                if ui.add(cross).on_hover_text("Close").clicked() {
                    act = Some(Act::Close);
                }
            });
        });
        if card.written.is_empty() && card.removed.is_empty() && card.taken_out.is_empty() {
            ui.add(egui::Label::new(RichText::new("No file needed a change.").size(t.font_label).color(t.text)).selectable(false).wrap());
        } else {
            if !card.written.is_empty() {
                files(ui, &card.written);
            }
            if !card.removed.is_empty() {
                if !card.written.is_empty() {
                    ui.add_space(4.0);
                }
                ui.add(egui::Label::new(RichText::new("Removed").font(super::eco::view::bold(ui, t.font_label)).color(t.text)).selectable(false));
                files(ui, &card.removed);
            }
        }
        if !card.taken_out.is_empty() {
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new("Taken out").font(super::eco::view::bold(ui, t.font_label)).color(t.text)).selectable(false));
            for item in &card.taken_out {
                ui.add(egui::Label::new(RichText::new(item.as_str()).size(t.font_small).color(t.text)).selectable(false).wrap());
            }
        }
        if !card.warnings.is_empty() {
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new("Warnings").font(super::eco::view::bold(ui, t.font_label)).color(t.warning)).selectable(false));
            for warning in &card.warnings {
                ui.add(egui::Label::new(RichText::new(warning.as_str()).size(t.font_small).color(t.text)).selectable(false).wrap());
            }
        }
        if !card.settings.is_empty() {
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new(format!("In {}.ccset", card.name)).font(super::eco::view::bold(ui, t.font_label)).color(t.text)).selectable(false).wrap());
            let line = format!("Settings KiCad has no place for: {}", card.settings.join(", "));
            ui.add(egui::Label::new(RichText::new(line).size(t.font_small).color(t.text_dim)).selectable(false).wrap());
        }
        if !card.unwritten.is_empty() {
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new("Not in the KiCad files").font(super::eco::view::bold(ui, t.font_label)).color(t.text)).selectable(false));
            kinds(ui, &card.unwritten);
        }
        if let Some(backup) = &card.backup {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(RichText::new("The files as they were: ").size(t.font_small).color(t.text_dim)).selectable(false));
                if ui.link(RichText::new("Show Backup").size(t.font_small)).clicked() {
                    act = Some(Act::Reveal(backup.clone()));
                }
            });
        }
    });
    act
}

fn kind(file: &str) -> &'static str {
    match std::path::Path::new(file).extension().and_then(|e| e.to_str()) {
        Some("kicad_sch") => "Schematic (.kicad_sch)",
        Some("kicad_pcb") => "Board (.kicad_pcb)",
        Some("kicad_pro") => "Project (.kicad_pro)",
        Some("kicad_dru") => "Design rules (.kicad_dru)",
        Some("ccset") => "CopperCraft settings (.ccset)",
        _ => "File",
    }
}

fn files(ui: &mut Ui, written: &[String]) {
    let t = solidcraft_theme::Tokens::get();
    egui::Frame::NONE.stroke(egui::Stroke::new(1.0, t.control_border)).corner_radius(6).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        for file in written.iter().take(FILES_SHOWN) {
            row(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(file).size(t.font_small)).selectable(false));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(kind(file)).size(t.font_small).color(t.text_dim)).selectable(false));
                });
            });
        }
        if written.len() > FILES_SHOWN {
            row(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(format!("and {} more", written.len() - FILES_SHOWN)).size(t.font_small).color(t.text_dim)).selectable(false));
            });
        }
    });
}

fn kinds(ui: &mut Ui, kinds: &[(String, usize)]) {
    let t = solidcraft_theme::Tokens::get();
    for (kind, count) in kinds.iter().take(KINDS_SHOWN) {
        ui.horizontal_top(|ui| {
            let width = (ui.available_width() - 32.0).max(40.0);
            ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(width);
                ui.add(egui::Label::new(RichText::new(kind).size(t.font_small)).wrap().selectable(false));
            });
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                ui.add(egui::Label::new(RichText::new(count.to_string()).size(t.font_small).color(t.text_dim)).selectable(false));
            });
        });
    }
    if kinds.len() > KINDS_SHOWN {
        ui.add(egui::Label::new(RichText::new(format!("and {} more kinds", kinds.len() - KINDS_SHOWN)).size(t.font_small).color(t.text_dim)).selectable(false));
    }
}

fn row(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    egui::Frame::NONE.inner_margin(egui::Margin::symmetric(10, 4)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(content);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Pos2, Rect, Shape, pos2};
    use serde_json::json;

    const AREA: Rect = Rect { min: Pos2::ZERO, max: pos2(900.0, 700.0) };

    fn answer() -> Value {
        json!({
            "written": ["small.kicad_pcb", "small.kicad_sch", "small.ccset", "other.txt"],
            "backup": "/tmp/backup",
            "settings": ["impedance 50R", "grid"],
            "unwritten_by_kind": [
                {"kind": "A board that was added here is not in the KiCad files, which hold the one they had", "count": 2, "files": ["small.kicad_pro"], "examples": ["board"]},
                {"kind": "A net has another name in the KiCad files", "count": 1, "files": ["small.kicad_sch"], "examples": ["A"]}
            ],
            "unwritten": [{"file": "small.kicad_pro", "kind": "A board that was added here is not in the KiCad files, which hold the one they had", "object": "board", "what": "said"}]
        })
    }

    fn strings(all: &[&str]) -> Vec<String> {
        all.iter().map(|s| s.to_string()).collect()
    }

    fn paint(ctx: &egui::Context, shell: &mut Shell, time: f64, events: Vec<Event>) -> Vec<String> {
        let mut frame = |events| {
            let input = egui::RawInput { time: Some(time), events, screen_rect: Some(AREA), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| shell.kicad_saved_card(ui.ctx(), AREA));
            out.textures_delta.clear();
            out
        };
        // The first frame only measures the card.
        frame(vec![]);
        let out = frame(events);
        fn walk(shape: &Shape, found: &mut Vec<String>) {
            match shape {
                Shape::Text(t) => found.push(t.galley.job.text.clone()),
                Shape::Vec(all) => all.iter().for_each(|s| walk(s, found)),
                _ => {}
            }
        }
        let mut found = vec![];
        out.shapes.iter().for_each(|s| walk(&s.shape, &mut found));
        found
    }

    #[test]
    fn from_answer_reads_a_full_answer_and_missing_fields() {
        let card = Card::from_answer("small", &answer());
        assert_eq!(card.name, "small");
        assert_eq!(card.written, strings(&["small.kicad_pcb", "small.kicad_sch", "small.ccset", "other.txt"]));
        assert!(card.removed.is_empty());
        assert_eq!(card.settings, strings(&["impedance 50R", "grid"]));
        assert_eq!(card.unwritten, vec![
            ("A board that was added here is not in the KiCad files, which hold the one they had".to_string(), 2),
            ("A net has another name in the KiCad files".to_string(), 1),
        ]);
        assert_eq!(card.backup.as_deref(), Some("/tmp/backup"));

        let card = Card::from_answer("small", &json!({}));
        assert_eq!(card.name, "small");
        assert!(card.written.is_empty() && card.removed.is_empty() && card.settings.is_empty() && card.unwritten.is_empty() && card.warnings.is_empty() && card.backup.is_none());
    }

    #[test]
    fn warnings_are_shown_and_keep_the_card_open() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        let answer = json!({
            "written": ["small.kicad_pcb"],
            "warnings": [
                "the KiCad files were written but could not be read back (bad): import the project again before the next save",
                "the KiCad files were written, but this project was not saved (disk): save it, or it will not know what they hold now"
            ],
            "unwritten_by_kind": []
        });
        let card = Card::from_answer("small", &answer);
        assert_eq!(card.warnings, strings(&[
            "the KiCad files were written but could not be read back (bad): import the project again before the next save",
            "the KiCad files were written, but this project was not saved (disk): save it, or it will not know what they hold now",
        ]));
        shell.kicad_saved = Some(card);
        let seen = paint(&ctx, &mut shell, 1.0, vec![]);
        assert!(seen.iter().any(|t| t == "Warnings"), "{seen:?}");
        for want in ["could not be read back", "was not saved"] {
            assert!(seen.iter().any(|t| t.contains(want)), "{want} in {seen:?}");
        }
        paint(&ctx, &mut shell, 100.0, vec![]);
        assert!(shell.kicad_saved.is_some(), "a warning keeps the card until it is closed");
    }

    #[test]
    fn the_card_paints_the_files_settings_kinds_and_backup() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.kicad_saved = Some(Card::from_answer("small", &answer()));
        let seen = paint(&ctx, &mut shell, 1.0, vec![]);
        for wanted in [
            "Saved to KiCad files",
            "Board (.kicad_pcb)",
            "Schematic (.kicad_sch)",
            "CopperCraft settings (.ccset)",
            "File",
            "In small.ccset",
            "Settings KiCad has no place for: impedance 50R, grid",
            "Not in the KiCad files",
            "A board that was added here is not in the KiCad files, which hold the one they had",
            "A net has another name in the KiCad files",
            "The files as they were: ",
            "Show Backup",
        ] {
            assert!(seen.iter().any(|t| t.contains(wanted)), "{wanted} in {seen:?}");
        }
        assert!(seen.iter().any(|t| t == "small"), "{seen:?}");
        assert!(seen.iter().any(|t| t == "2") && seen.iter().any(|t| t == "1"), "{seen:?}");
    }

    #[test]
    fn nothing_written_says_so_without_a_list() {
        for answer in [json!({"written": [], "settings": [], "unwritten_by_kind": [], "backup": null}), json!({})] {
            let ctx = egui::Context::default();
            let mut shell = Shell::new(&ctx, None);
            shell.kicad_saved = Some(Card::from_answer("small", &answer));
            let seen = paint(&ctx, &mut shell, 1.0, vec![]);
            assert!(seen.iter().any(|t| t == "No file needed a change."), "{seen:?}");
            assert!(!seen.iter().any(|t| t.contains(".kicad_pcb") || t == "Not in the KiCad files" || t == "Show Backup"), "{seen:?}");
        }
    }

    #[test]
    fn removed_files_are_shown_apart_from_written_ones() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        let answer = json!({"written": ["small.kicad_pcb"], "removed": ["small.ccset"], "unwritten_by_kind": []});
        let card = Card::from_answer("small", &answer);
        assert_eq!(card.written, strings(&["small.kicad_pcb"]));
        assert_eq!(card.removed, strings(&["small.ccset"]));
        shell.kicad_saved = Some(card);
        let seen = paint(&ctx, &mut shell, 1.0, vec![]);
        assert!(seen.iter().any(|t| t == "Removed"), "{seen:?}");
        assert!(seen.iter().any(|t| t == "small.ccset"), "{seen:?}");

        let answer = json!({"written": [], "removed": ["small.ccset"], "unwritten_by_kind": []});
        shell.kicad_saved = Some(Card::from_answer("small", &answer));
        let seen = paint(&ctx, &mut shell, 1.0, vec![]);
        assert!(seen.iter().any(|t| t == "Removed") && seen.iter().any(|t| t == "small.ccset"), "{seen:?}");
        assert!(!seen.iter().any(|t| t == "No file needed a change."), "{seen:?}");

        let written: Vec<String> = (0..FILES_SHOWN + 1).map(|i| format!("file{i}.txt")).collect();
        let answer = json!({"written": written, "removed": ["small.ccset"], "unwritten_by_kind": []});
        let card = Card::from_answer("small", &answer);
        assert_eq!(card.written.len(), FILES_SHOWN + 1);
        assert_eq!(card.removed.len(), 1);
        shell.kicad_saved = Some(card);
        let seen = paint(&ctx, &mut shell, 1.0, vec![]);
        assert_eq!(seen.iter().filter(|t| *t == "and 1 more").count(), 1, "{seen:?}");
    }

    #[test]
    fn it_goes_by_itself_only_without_unwritten_kinds_and_not_while_hovered() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.kicad_saved = Some(Card::from_answer("small", &answer()));
        paint(&ctx, &mut shell, 1.0, vec![]);
        paint(&ctx, &mut shell, 100.0, vec![]);
        assert!(shell.kicad_saved.is_some(), "with unwritten kinds it stays");

        let answer = json!({"written": ["small.kicad_pcb"]});
        shell.kicad_saved = Some(Card::from_answer("small", &answer));
        paint(&ctx, &mut shell, 1.0, vec![]);
        paint(&ctx, &mut shell, 8.9, vec![]);
        assert!(shell.kicad_saved.is_some(), "it stays until 8 seconds pass");
        paint(&ctx, &mut shell, 9.1, vec![]);
        assert!(shell.kicad_saved.is_none(), "it goes after 8 seconds");

        let mut card = Card::from_answer("small", &answer);
        assert!(!card.gone(0.0, true));
        assert!(!card.gone(7.0, false));
        assert!(!card.gone(8.0, true));
        assert!(card.gone(16.0, false), "hovering held its time");
    }

    #[test]
    fn taken_out_is_read_and_listed() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        let answer = json!({"written": ["small.kicad_pcb"], "taken_out": ["part R1", "track on /A"], "unwritten_by_kind": []});
        let card = Card::from_answer("small", &answer);
        assert_eq!(card.taken_out, strings(&["part R1", "track on /A"]));
        shell.kicad_saved = Some(card);
        let seen = paint(&ctx, &mut shell, 1.0, vec![]);
        assert!(seen.iter().any(|t| t == "Taken out"), "{seen:?}");
        for want in ["part R1", "track on /A"] {
            assert!(seen.iter().any(|t| t == want), "{want} in {seen:?}");
        }
    }

    #[test]
    fn only_taken_out_does_not_say_no_file_needed_a_change() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        let answer = json!({"written": [], "removed": [], "taken_out": ["part R2"], "unwritten_by_kind": []});
        shell.kicad_saved = Some(Card::from_answer("small", &answer));
        let seen = paint(&ctx, &mut shell, 1.0, vec![]);
        assert!(seen.iter().any(|t| t == "Taken out") && seen.iter().any(|t| t == "part R2"), "{seen:?}");
        assert!(!seen.iter().any(|t| t == "No file needed a change."), "{seen:?}");
    }

    #[test]
    fn empty_and_bad_lists_show_nothing_or_only_their_strings() {
        let bad = json!({
            "written": "small.kicad_pcb",
            "removed": [1, null, "small.ccset", {"file": "x"}],
            "taken_out": [false, null, "part R1"],
            "settings": [2, "grid"],
            "warnings": "bad",
            "backup": 7,
            "unwritten_by_kind": ["bad", {"kind": "K"}, {"kind": "K", "count": "two"}, {"kind": "K", "count": 3}]
        });
        let card = Card::from_answer("small", &bad);
        assert!(card.written.is_empty(), "{:?}", card.written);
        assert_eq!(card.removed, strings(&["small.ccset"]));
        assert_eq!(card.taken_out, strings(&["part R1"]));
        assert_eq!(card.settings, strings(&["grid"]));
        assert!(card.warnings.is_empty());
        assert_eq!(card.backup, None);
        assert_eq!(card.unwritten, vec![("K".to_string(), 3)]);

        for answer in [json!({"written": [], "removed": [], "taken_out": [], "unwritten_by_kind": []}), json!(null), json!([])] {
            let ctx = egui::Context::default();
            let mut shell = Shell::new(&ctx, None);
            shell.kicad_saved = Some(Card::from_answer("small", &answer));
            let seen = paint(&ctx, &mut shell, 1.0, vec![]);
            assert!(seen.iter().any(|t| t == "No file needed a change."), "{seen:?}");
            assert!(!seen.iter().any(|t| t == "Removed" || t == "Taken out"), "{seen:?}");
        }
    }

    #[test]
    fn esc_closes_it() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.kicad_saved = Some(Card::from_answer("small", &answer()));
        let key = egui::Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        paint(&ctx, &mut shell, 1.0, vec![key]);
        assert!(shell.kicad_saved.is_none());
    }
}
