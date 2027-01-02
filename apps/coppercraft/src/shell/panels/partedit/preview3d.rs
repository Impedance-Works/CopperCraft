//! The footprint tab in 3D (View > 3D Layout Mode, or 3): the board editor's 3D view, looking at
//! a blank board a little larger than the footprint's courtyard. The board is made for the view
//! alone. It is never part of the project, so it is not saved, undone or checked.

use super::super::super::Shell;
use super::super::super::view3d::{Source, View};
use coppercraft_engine::{Session, commands::part_3d};
use coppercraft_model::geom::{Coord, Rect, pt};
use coppercraft_model::{Id, Param, pcb};
use coppercraft_parts::Part;
use egui::Ui;

/// A board that holds only `footprint`, at the origin.
pub(in crate::shell) fn one_part_board(designator: String, footprint: pcb::Footprint, params: Vec<Param>) -> pcb::Board {
    let c = pcb::Component { part: Default::default(), id: Id(0), origin: None, designator, placement: Default::default(), footprint, params, unique_id: String::new(), locked: false };
    pcb::Board { components: vec![c.into()], ..Default::default() }
}

/// The blank board's extent: the courtyard and pads, and a margin of a tenth of the longer side.
fn blank_board(fp: &pcb::Footprint) -> Rect {
    let r = coppercraft_3d::bodies::courtyard(fp).union(part_3d::pad_box(fp));
    // A new footprint has nothing yet: a small board round the origin.
    let r = if r.is_empty() { Rect::new(pt(-1_000_000, -1_000_000), pt(1_000_000, 1_000_000)) } else { r };
    r.inflate((r.width().max(r.height()) / 10).clamp(500_000, 5_000_000) as Coord)
}

/// What the 3D view draws for an open part: its footprint, with its 3D model, on a blank board.
pub(in crate::shell) fn footprint_source(s: &Session, part: &Part) -> Source {
    let (mut footprint, project) = part_3d::preview_footprint(s, part);
    let designator = format!("{}?", part.prefix);
    let r = blank_board(&footprint);
    // The placeholder designator often sits beyond the blank board, whose edge would cut it in
    // half: it shows only where all of it fits.
    footprint.items.retain_mut(|item| {
        let pcb::Kind::Text(t) = &mut item.kind else { return true };
        if !t.text.contains(".Designator") {
            return true;
        }
        t.text = t.text.replace(".Designator", &designator);
        coppercraft_gerber::font::board_text(t).iter().all(|(a, b)| r.contains(*a) && r.contains(*b))
    });
    let c = [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)];
    let mut params = part.params.clone();
    // A model in a KiCad folder is linked by its path, not embedded.
    if !part.model3d.is_empty() {
        params.push(Param { name: "3D Model".into(), value: part.model3d.clone() });
    }
    let outline = (0..4).map(|i| pcb::Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
    let board = pcb::Board { outline, ..one_part_board(designator, footprint, params) };
    Source { board: board.into(), project, bare: true }
}

impl Shell {
    /// The footprint tab's canvas while it is in 3D; false when it is not.
    pub(super) fn pe_canvas_3d(&mut self, ui: &mut Ui, wheel_over_panel: bool) -> bool {
        let rect = ui.available_rect_before_wrap();
        if !matches!(self.v3_view(), Some(View::Footprint(_))) || !self.v3_canvas(ui, wheel_over_panel) {
            return false;
        }
        self.fp_wizard(ui.ctx());
        if let Some((_, symbol)) = self.pe_active() {
            self.lib_overlay(ui, rect, symbol);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::DocKind;
    use serde_json::json;

    /// A shell with a new footprint of two pads open, and its courtyard drawn.
    fn footprint_tab() -> Shell {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.pcb_library");
        for x in ["-1mm", "1mm"] {
            s.pe_run("part.pad.add", json!({"at": [x, "0mm"], "size": ["1mm", "1mm"]})).expect("a pad");
        }
        s
    }

    fn source(s: &Shell) -> Source {
        footprint_source(&s.session, &s.pe_active().expect("a part tab").0)
    }

    fn extent(b: &pcb::Board) -> Rect {
        b.outline.iter().map(|e| match e {
            pcb::Edge::Line { a, .. } => *a,
            pcb::Edge::Arc { arc } => arc.centre,
        }).collect()
    }

    fn holds(outer: Rect, inner: Rect) -> bool {
        outer.min.x < inner.min.x && outer.min.y < inner.min.y && outer.max.x > inner.max.x && outer.max.y > inner.max.y
    }

    #[test]
    fn the_blank_board_holds_one_part_and_is_larger_than_its_courtyard() {
        let mut s = footprint_tab();
        // No courtyard yet: the pads and a margin.
        let b = source(&s).board;
        assert_eq!(b.components.len(), 1);
        assert_eq!(extent(&b), Rect::new(pt(-2_000_000, -1_000_000), pt(2_000_000, 1_000_000)));

        s.pe_run("part.courtyard.fit", json!({})).expect("a courtyard");
        let b = source(&s).board;
        let court = coppercraft_3d::bodies::courtyard(&b.components[0].footprint);
        assert!(!court.is_empty() && holds(extent(&b), court), "{:?} round {court:?}", extent(&b));

        // An empty footprint still has a board to look at.
        assert!(!blank_board(&pcb::Footprint::default()).is_empty());
    }

    #[test]
    fn the_designator_is_drawn_whole_or_not_at_all() {
        let mut s = footprint_tab();
        let mut shown = |y: Coord| {
            let t = pcb::Text { layer: pcb::Layer::TopOverlay, at: pt(-500_000, y), text: ".Designator".into(), height: 500_000, width: None, stroke: 100_000, angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false };
            s.session.editing[0].footprint.items = vec![pcb::Item { id: Id(1), origin: None, net: None, kind: pcb::Kind::Text(t) }];
            source(&s).board.components[0].footprint.items.len()
        };
        assert_eq!((shown(0), shown(1_200_000)), (1, 0));
    }

    #[test]
    fn a_part_with_no_model_shows_only_its_footprint() {
        let s = footprint_tab();
        let b = source(&s).board;
        let mut scene = coppercraft_3d::build(&b, &coppercraft_3d::NoModels);
        let bodies = |scene: &coppercraft_3d::Board3d| scene.pieces.iter().filter(|p| matches!(p.what, coppercraft_3d::What::Body(_))).count();
        assert!(bodies(&scene) > 0);
        scene.drop_guessed_bodies(&b);
        assert_eq!(bodies(&scene), 0);
    }

    #[test]
    fn a_step_model_goes_in_the_temporary_project_only() {
        let mut s = footprint_tab();
        let file = std::env::temp_dir().join(format!("coppercraft-preview3d-{}.step", std::process::id()));
        std::fs::write(&file, "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n").unwrap();
        s.session.editing[0].model3d = file.to_string_lossy().into_owned();
        let made = source(&s);
        let _ = std::fs::remove_file(&file);
        assert_eq!(made.project.models.len(), 1);
        assert_eq!(made.board.components[0].footprint.bodies[0].model, Some(made.project.models[0].id));
        assert!(s.session.project.models.is_empty() && s.session.editing[0].footprint.bodies.is_empty());
    }

    #[test]
    fn the_3d_view_of_a_footprint_leaves_the_project_and_the_2d_view_alone() {
        let ctx = egui::Context::default();
        let mut s = footprint_tab();
        let board = s.docs.iter().position(|d| d.board().is_some()).expect("the project's board");
        let tab = s.active;
        s.docs[tab].fit = None;
        (s.docs[tab].centre, s.docs[tab].zoom) = (egui::pos2(12.0, 34.0), 5.0);
        let (boards, edits) = (s.session.project.boards.clone(), s.session.edits);

        s.dispatch("view.3d_layout_mode");
        assert!(s.v3_on());
        let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| assert!(s.pe_canvas(ui, false), "drawn in 3D"));
        });
        frame.textures_delta.clear();
        assert!(s.session.project.boards == boards && s.session.edits == edits);
        // The board's own tab stays in 2D.
        s.active = board;
        assert!(!s.v3_on());

        s.active = tab;
        s.dispatch("view.2d_layout_mode");
        assert!(!s.v3_on());
        assert_eq!((s.docs[tab].centre, s.docs[tab].zoom), (egui::pos2(12.0, 34.0), 5.0));
    }

    #[test]
    fn closing_a_footprint_does_not_turn_the_next_one_to_3d() {
        let mut s = footprint_tab();
        s.dispatch("view.3d_layout_mode");
        let first = s.pe_active().unwrap().0.id;
        s.dispatch("app.new.library.pcb_library");
        let second = s.pe_active().unwrap().0.id;
        assert!(first != second && !s.v3_on());
        s.engine("part.close", json!({"part": first})).expect("closed");
        s.pe_show(&second, DocKind::Pcb);
        assert!(!s.v3_on());
    }
}
