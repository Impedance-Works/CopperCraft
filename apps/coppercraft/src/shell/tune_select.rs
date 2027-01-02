//! A length tuning pattern selected on the board without a tool: its Properties, where each change
//! is one `pcb.tuning.set`, and its right-click menu. The handles are in tune_grips.rs.

use super::Shell;
use super::tune_tool::{Edit, PatternAction};
use coppercraft_model::Id;
use coppercraft_model::tuning::TuningSettings;

/// The settings on show for the selected pattern, and what they were when it was selected.
#[derive(Debug)]
pub(super) struct Picked {
    was: TuningSettings,
    edit: Edit,
}

impl Shell {
    /// The tuning pattern a track or arc of the board belongs to.
    pub(super) fn tune_pattern_of(&self, board: usize, item: u64) -> Option<u64> {
        let b = self.session.project.boards.get(board)?;
        if b.tunings.is_empty() { None } else { b.tuning_of(Id(item)).map(|t| t.id.0) }
    }

    /// Keeps a change still in its box or slider when something else, or nothing, is picked.
    pub(super) fn tune_keep_left(&mut self) {
        let now = self.tune_one().map(|(board, _, t)| (board, t.id.0));
        let Some(p) = self.tune.picked.take_if(|p| now != Some((p.edit.board, p.edit.id))) else { return };
        let unchanged = self.session.project.boards.get(p.edit.board).and_then(|b| b.tuning(Id(p.edit.id))).is_some_and(|t| t.settings == p.was);
        if p.edit.settings != p.was && unchanged {
            self.tune_keep_edit(&p.edit);
        }
    }

    /// Properties of the one selected pattern. False when something else is selected.
    pub(super) fn tune_select_props(&mut self, ui: &mut egui::Ui) -> bool {
        let Some((board, id, was)) = self.tune_one().map(|(board, _, t)| (board, t.id.0, t.settings.clone())) else { return false };
        let picked = self.tune.picked.take();
        let kept = picked.filter(|p| (p.edit.board, p.edit.id) == (board, id) && p.was == was);
        let mut edit = kept.map_or_else(|| Edit::new(board, id, was.clone()), |p| p.edit);
        let help = "Drag the handles on the board, or change it here. Size Auto fits the target; editing amplitude or space selects Manual.";
        if let Some(action) = self.tune_edit_props(ui, "Length Tuning Pattern", help, &mut edit) {
            self.tune_pattern_action(action, board, id);
            return true;
        }
        // A slider or a box in use is one change once it is let go of.
        let busy = ui.input(|i| i.pointer.any_down()) || ui.ctx().egui_wants_keyboard_input();
        if edit.settings != was && !busy {
            self.tune_keep_edit(&edit);
        } else {
            self.tune.picked = Some(Picked { was, edit });
        }
        true
    }

    /// The right-click menu of a pattern.
    pub(super) fn tune_menu(&mut self, resp: &egui::Response, board: usize, id: u64) {
        let mut chosen = None;
        let mut comment = None;
        resp.context_menu(|ui| {
            super::libdoc::comment_row(ui, &mut comment);
            ui.separator();
            for (title, tip, action) in [
                ("Properties", "Its length, target and shape", None),
                ("Delete Pattern", "Remove the bumps and put the original straight copper back", Some(PatternAction::Delete)),
                ("Convert to Tracks", "Keep the copper as free tracks and arcs, no longer a pattern", Some(PatternAction::Convert)),
            ] {
                if ui.button(title).on_hover_text(tip).clicked() {
                    chosen = Some(action);
                    ui.close();
                }
            }
        });
        match comment {
            Some("comment_draw") => return self.review_new_drawing(),
            Some(_) => return self.review_new(),
            None => {}
        }
        match chosen {
            Some(Some(action)) => self.tune_pattern_action(action, board, id),
            Some(None) => self.dispatch("edit.properties"),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tune_grips::tests::shell;
    use super::super::tune_suggest::tests::{click_properties, properties_frame};
    use coppercraft_model::Id;
    use coppercraft_model::tuning::{TuningCorners, TuningSize};

    #[test]
    fn a_selected_pattern_shows_its_settings_and_each_change_is_one_undo() {
        let ctx = egui::Context::default();
        let (mut s, id) = shell("26mm", None);
        let seen = properties_frame(&ctx, &mut s, vec![]);
        assert!(seen.iter().any(|t| t.0 == "Length Tuning Pattern"), "{seen:?}");
        assert_eq!(s.session.undo.len(), 0, "showing it changes nothing");
        click_properties(&ctx, &mut s, "Square");
        properties_frame(&ctx, &mut s, vec![]);
        assert_eq!(s.session.project.boards[0].tuning(Id(id)).unwrap().settings.corners, TuningCorners::Square, "{:?}", s.messages.last());
        assert_eq!(s.session.undo.len(), 1);
        click_properties(&ctx, &mut s, "Manual");
        properties_frame(&ctx, &mut s, vec![]);
        assert_eq!(s.session.project.boards[0].tuning(Id(id)).unwrap().settings.size, TuningSize::Manual, "it stays selected: {:?}", s.messages.last());
        assert_eq!(s.session.undo.len(), 2);
    }

    #[test]
    fn a_change_still_in_its_box_is_kept_when_something_else_is_picked() {
        let ctx = egui::Context::default();
        let (mut s, id) = shell("26mm", None);
        properties_frame(&ctx, &mut s, vec![]);
        s.tune.picked.as_mut().unwrap().edit.settings.corners = TuningCorners::Square;
        s.session.selection.clear();
        properties_frame(&ctx, &mut s, vec![]);
        assert_eq!(s.session.project.boards[0].tuning(Id(id)).unwrap().settings.corners, TuningCorners::Square, "{:?}", s.messages.last());
        assert_eq!(s.session.undo.len(), 1);
        properties_frame(&ctx, &mut s, vec![]);
        assert_eq!(s.session.undo.len(), 1, "once");
    }

    #[test]
    fn a_selected_pattern_can_be_deleted_from_properties() {
        let ctx = egui::Context::default();
        let (mut s, _) = shell("26mm", None);
        click_properties(&ctx, &mut s, "Delete Pattern");
        assert!(s.session.project.boards[0].tunings.is_empty(), "{:?}", s.messages.last());
        assert_eq!(s.session.undo.len(), 1);
    }

    #[test]
    fn a_click_on_a_bend_of_a_pattern_finds_one_thing() {
        let (s, id) = shell("26mm", None);
        let b = &s.session.project.boards[0];
        let member = b.tuning(Id(id)).unwrap().lanes[0].members[2];
        let at = match &b.items.iter().find(|i| i.id == member).unwrap().kind {
            coppercraft_model::pcb::Kind::Track { a, .. } => *a,
            coppercraft_model::pcb::Kind::Arc { arc, .. } => arc.flatten(1000)[0],
            k => panic!("{k:?}"),
        };
        assert_eq!(s.choices_at(at, 300_000).len(), 1, "one pattern, not each of its pieces");
    }
}
