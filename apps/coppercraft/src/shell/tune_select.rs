//! A length tuning pattern selected on the board without a tool: its Properties, where each change
//! is one `pcb.tuning.set`, and its right-click menu. The handles are in tune_grips.rs.

use super::Shell;
use super::tune_tool::{Edit, PatternAction};
use coppercraft_engine::Sel;
use coppercraft_model::Id;
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::tuning::{TuningSettings, TuningSize, TuningStyle};
use coppercraft_route::pattern::run_ends;

/// A refused change: the pattern, how it stays, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct Refused {
    pub board: usize,
    pub id: u64,
    pub stays: TuningSettings,
    pub why: String,
    pub revision: (u64, u64),
}

/// The settings on show for the selected pattern, and what they were when it was selected.
#[derive(Debug)]
pub(super) struct Picked {
    was: TuningSettings,
    pub(super) edit: Edit,
}

/// The shapes a pattern has had, one for each style, so a style chosen again looks as it did.
#[derive(Debug, Default)]
pub(super) struct Styles {
    /// Its run and target when it last changed style here: after another change of either, the
    /// shapes kept are of no use.
    left: Option<Place>,
    had: Vec<Shape>,
}

type Place = ((Point, Point), Option<Coord>);
/// A style, its size, amplitude and space, and the run it was on.
type Shape = (TuningStyle, TuningSize, Coord, Coord, (Point, Point));

impl Shell {
    fn tune_place(&self, board: usize, id: u64) -> Option<(Place, TuningSettings)> {
        let t = self.session.project.boards.get(board)?.tuning(Id(id))?;
        Some(((run_ends(t)?, t.settings.target), t.settings.clone()))
    }

    /// Another style for the pattern of `e`: the shape it had in that style, or sizes worked out
    /// for it. A typed amplitude or space belongs to the style it was typed for.
    pub(super) fn tune_restyle(&mut self, e: &mut Edit, style: TuningStyle) {
        e.settings.style = style;
        e.run = None;
        let Some((place, now)) = self.tune_place(e.board, e.id) else { return };
        let kept = self.tune.styles.entry((e.board, e.id)).or_default();
        if kept.left != Some(place) {
            kept.had.clear();
        }
        kept.left = Some(place);
        kept.had.retain(|h| h.0 != now.style);
        kept.had.push((now.style, now.size, now.amplitude, now.space, place.0));
        let s = &mut e.settings;
        if style == now.style {
            (s.size, s.amplitude, s.space) = (now.size, now.amplitude, now.space);
        } else if let Some(h) = kept.had.iter().find(|h| h.0 == style) {
            (s.size, s.amplitude, s.space, e.run) = (h.1, h.2, h.3, Some(h.4));
        } else {
            s.size = TuningSize::Auto;
        }
    }

    /// After a change of pattern `id` made here: where it now is goes with the shapes kept.
    pub(super) fn tune_styled(&mut self, board: usize, id: u64) {
        let place = self.tune_place(board, id).map(|p| p.0);
        if let Some(kept) = self.tune.styles.get_mut(&(board, id)) {
            kept.left = place;
        }
    }

    /// Picks the whole of pattern `id`: a change to it draws new copper.
    pub(super) fn tune_reselect(&mut self, board: usize, id: u64) {
        let Some(b) = self.session.project.boards.get(board) else { return };
        let of = |i: Id| b.tuning_of(i).is_some_and(|t| t.id == Id(id));
        let items: Vec<Sel> = b.items.iter().filter(|i| of(i.id)).map(|i| Sel::Board { board, id: i.id.0 }).collect();
        self.engine("edit.select", serde_json::json!({"items": items}));
    }

    /// The tuning pattern a track or arc of the board belongs to.
    pub(super) fn tune_pattern_of(&self, board: usize, item: u64) -> Option<u64> {
        let b = self.session.project.boards.get(board)?;
        if b.tunings.is_empty() { None } else { b.tuning_of(Id(item)).map(|t| t.id.0) }
    }

    /// Keeps a change still in its box or slider when something else, or nothing, is picked.
    pub(super) fn tune_keep_left(&mut self) {
        let now = self.tune_one().map(|(board, _, t)| (board, t.id.0));
        let Some(mut p) = self.tune.picked.take_if(|p| now != Some((p.edit.board, p.edit.id))) else { return };
        let unchanged = self.session.project.boards.get(p.edit.board).and_then(|b| b.tuning(Id(p.edit.id))).is_some_and(|t| t.settings == p.was);
        p.edit.drop_unfinished_target(&p.was);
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
        if edit.match_to.is_none() && !edit.target_changed {
            edit.match_to = self.tune.matched.as_ref().and_then(|m| m.name_for(board, id, &was));
        }
        if edit.settings.target_from != was.target_from || edit.settings.target != was.target {
            edit.target_changed = true;
        }
        let help = "Drag the handles on the board, or change it here. Size Auto fits the target; editing amplitude or space selects Manual.";
        if let Some(action) = self.tune_edit_props(ui, "Length Tuning Pattern", help, &mut edit) {
            self.tune_pattern_action(action, board, id);
            return true;
        }
        // A slider or a box in use is one change once it is let go of.
        let busy = ui.input(|i| i.pointer.any_down()) || ui.ctx().egui_wants_keyboard_input();
        if edit.settings != was && !busy && !edit.waits_for_net() {
            self.tune_keep_edit(&edit);
        } else {
            self.tune.picked = Some(Picked { was, edit });
        }
        true
    }

    /// The right-click menu of a pattern.
    pub(super) fn tune_menu(&mut self, resp: &egui::Response, board: usize, id: u64) {
        let mut chosen = None;
        resp.context_menu(|ui| {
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
    use super::super::tune_suggest::tests::{click_properties, click_properties_last, properties_frame};
    use coppercraft_model::Id;
    use coppercraft_model::tuning::{TuningCorners, TuningSize, TuningStyle};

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
        click_properties_last(&ctx, &mut s, "Manual");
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
    fn a_style_chosen_again_looks_as_it_did_and_a_typed_size_stays_with_its_style() {
        let ctx = egui::Context::default();
        let (mut s, id) = shell("26mm", None);
        s.session.run("pcb.tuning.set", serde_json::json!({"board": 0, "id": id, "amplitude": "0.6mm", "space": "0.3mm"})).unwrap();
        let member = s.session.project.boards[0].tuning(Id(id)).unwrap().lanes[0].members[1];
        s.session.run("edit.select", serde_json::json!({"items": [coppercraft_engine::Sel::Board { board: 0, id: member.0 }]})).unwrap();
        let settings = |s: &super::Shell| s.session.project.boards[0].tuning(Id(id)).unwrap().settings.clone();
        let first = (settings(&s), s.session.project.boards[0].items.len());
        click_properties(&ctx, &mut s, "Trombone");
        properties_frame(&ctx, &mut s, vec![]);
        assert_eq!(settings(&s).style, TuningStyle::Trombone, "{:?}", s.messages.last());
        assert_eq!(settings(&s).size, TuningSize::Auto, "the typed size was the other style's");
        click_properties(&ctx, &mut s, &format!("{:?}", first.0.style));
        properties_frame(&ctx, &mut s, vec![]);
        assert_eq!((settings(&s), s.session.project.boards[0].items.len()), first, "{:?}", s.messages.last());
    }

    /// Copper close beside the run on both sides but for a short window, where a trombone of
    /// short runs fits and no longer one does.
    fn box_in(s: &mut super::Shell) {
        for up in [1.0, -1.0] {
            for (from, to, y) in [(0.5, 9.0, 0.9), (9.0, 11.0, 1.25), (11.0, 19.5, 0.9)] {
                let at = |x: f64| [format!("{x}mm"), format!("{}mm", y * up)];
                s.session.run("pcb.place.line", serde_json::json!({"board": 0, "layer": 0, "points": [at(from), at(to)], "width": "0.2mm", "net": "B"})).unwrap();
            }
        }
    }

    #[test]
    fn a_refused_style_says_why_and_a_new_style_stays_wholly_selected() {
        let ctx = egui::Context::default();
        let (mut s, id) = shell("26mm", None);
        let settings = |s: &super::Shell| s.session.project.boards[0].tuning(Id(id)).unwrap().settings.clone();
        let whole = |s: &super::Shell| {
            let b = &s.session.project.boards[0];
            let all = b.items.iter().filter(|i| b.tuning_of(i.id).is_some_and(|t| t.id == Id(id))).count();
            let picked = s.session.selection.iter().filter(|x| matches!(x, coppercraft_engine::Sel::Board { id: i, .. } if b.tuning_of(Id(*i)).is_some())).count();
            (picked, all)
        };
        click_properties(&ctx, &mut s, "Sawtooth");
        properties_frame(&ctx, &mut s, vec![]);
        assert_eq!(settings(&s).style, TuningStyle::Sawtooth, "{:?}", s.messages.last());
        assert_eq!(whole(&s).0, whole(&s).1, "every new bump is highlighted");
        box_in(&mut s);
        click_properties(&ctx, &mut s, "Trombone");
        let seen = properties_frame(&ctx, &mut s, vec![]);
        assert_eq!(settings(&s).style, TuningStyle::Sawtooth);
        assert!(seen.iter().any(|t| t.0.starts_with("No room for a trombone that reaches ") && t.0.ends_with(" mm short. Nothing was changed.")), "the panel says why nothing changed: {seen:?}");
    }

    #[test]
    fn a_refused_change_is_not_shown_after_the_board_changes() {
        let ctx = egui::Context::default();
        let (mut s, id) = shell("26mm", None);
        let member = s.session.project.boards[0].tuning(Id(id)).unwrap().lanes[0].members[1];
        box_in(&mut s);
        s.session.run("edit.select", serde_json::json!({"items": [coppercraft_engine::Sel::Board { board: 0, id: member.0 }]})).unwrap();
        click_properties(&ctx, &mut s, "Trombone");
        let seen = properties_frame(&ctx, &mut s, vec![]);
        assert!(seen.iter().any(|t| t.0.contains("No room for a trombone")), "the panel says why nothing changed: {seen:?}");
        for _ in 0..6 {
            s.session.undo();
        }
        s.session.run("edit.select", serde_json::json!({"items": [coppercraft_engine::Sel::Board { board: 0, id: member.0 }]})).unwrap();
        let seen = properties_frame(&ctx, &mut s, vec![]);
        assert!(!seen.iter().any(|t| t.0.contains("No room for a trombone")), "the old refusal is gone: {seen:?}");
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
