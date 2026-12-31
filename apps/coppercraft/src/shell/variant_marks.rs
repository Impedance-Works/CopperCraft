//! What the active variant does to the parts, on the sheets and the boards: those it leaves off are
//! crossed out, the values it changes are drawn as built on amber, and another part fitted in
//! their place is outlined in amber.

use super::{DocKind, Shell};
use crate::view;
use coppercraft_connect::built::Built;
use coppercraft_connect::{channels, channels::LeftOff, variants};
use coppercraft_model::Project;
use egui::{Align2, Color32, FontId, Stroke, StrokeKind, vec2};
use std::collections::HashSet;

const RED: Color32 = Color32::from_rgb(0xE0, 0x20, 0x20);
/// Words about a change on a sheet, which is light.
const AMBER_INK: Color32 = Color32::from_rgb(0xA0, 0x5A, 0x00);

/// The active variant, worked out once per edit.
#[derive(Default)]
pub(super) struct Marks {
    /// Edits and project.
    key: Option<(u64, u64)>,
    built: Option<Built>,
    /// By board: the parts not fitted, and those with an alternate.
    boards: Vec<[HashSet<String>; 2]>,
}

impl Marks {
    fn ready(&mut self, key: (u64, u64), project: &Project, hide: bool) {
        let Some(def) = project.active_variant().filter(|_| !hide) else {
            *self = Self::default();
            return;
        };
        if self.key == Some(key) {
            return;
        }
        let design = channels::parts(project);
        let index = variants::Index::new(&design);
        let sheets = index.view(project, def, None);
        let off: HashSet<&str> = sheets.not_fitted.iter().map(String::as_str).collect();
        self.built = Some(Built::new(project, &design, &sheets, |d| off.contains(d)));
        self.boards = project.boards.iter().map(|b| {
            let v = index.view(project, def, Some(b));
            let alternates = v.overrides.iter().filter(|(d, _)| v.alternate(d).is_some()).map(|(d, _)| d.clone()).collect();
            [v.not_fitted.into_iter().collect(), alternates]
        }).collect();
        self.key = Some(key);
    }

    /// The sheets as built, or `None` to draw them as they are.
    pub fn built(&self) -> Option<&Built> {
        self.built.as_ref()
    }
}

impl Shell {
    /// Work out the active variant's marks, before anything is drawn from them.
    pub(super) fn ready_variant(&mut self) {
        let key = (self.session.edits, self.session.project_generation());
        self.rep.marks.ready(key, &self.session.project, self.rep.hide_variants);
    }

    pub(super) fn variant_marks(&mut self, p: &egui::Painter, xf: &view::Xf, kind: DocKind, index: usize) {
        self.ready_variant();
        let Some(built) = self.rep.marks.built() else { return };
        let project = &self.session.project;
        let rect = |r: coppercraft_model::geom::Rect| egui::Rect::from_two_pos(xf.p(r.min), xf.p(r.max));
        let amber = Stroke::new(2.0, view::VARIANT);
        let font = |nm| FontId::proportional(xf.len(nm).clamp(8.0, 14.0));
        match kind {
            DocKind::Schematic => {
                for item in project.sheets.get(index).map(|s| s.items.as_slice()).unwrap_or_default() {
                    let coppercraft_model::sch::Kind::Component(c) = &item.kind else { continue };
                    let Some(part) = built.part(index, item.id) else { continue };
                    let r = rect(view::component_box(c).inflate(1_270_000));
                    // The words go below the value, one line each.
                    let mut at = r.center_bottom() + vec2(0.0, xf.len(2_000_000));
                    let mut write = |s: String, colour| {
                        // Readable over what is drawn there.
                        let g = p.layout_no_wrap(s, font(1_270_000), colour);
                        let r = Align2::CENTER_TOP.anchor_size(at, g.size());
                        p.rect_filled(r.expand2(vec2(2.0, 0.0)), 2.0, Color32::from_white_alpha(225));
                        p.galley(r.min, g, colour);
                        at.y = r.bottom();
                    };
                    match &part.off {
                        LeftOff::None => {}
                        // Only some channels leave it out: name them instead of crossing it out.
                        LeftOff::Some(names) => write(format!("not fitted: {names}"), RED),
                        LeftOff::All => {
                            p.line_segment([r.left_top(), r.right_bottom()], Stroke::new(2.0, RED));
                            p.line_segment([r.right_top(), r.left_bottom()], Stroke::new(2.0, RED));
                        }
                    }
                    if part.alternate {
                        p.rect_stroke(r, 2.0, amber, StrokeKind::Middle);
                        write("alternate".into(), AMBER_INK);
                    }
                    if !part.note.is_empty() {
                        write(part.note.clone(), AMBER_INK);
                    }
                }
            }
            DocKind::Pcb => {
                let (Some(board), Some([off, alternates])) = (project.boards.get(index), self.rep.marks.boards.get(index)) else { return };
                if off.is_empty() && alternates.is_empty() {
                    return;
                }
                // Below the part, on a dark plate: clear of its designator and readable over copper.
                let write = |r: egui::Rect, s: String, colour| {
                    let g = p.layout_no_wrap(s, font(1_000_000), colour);
                    let at = r.center_bottom() + vec2(-g.size().x / 2.0, 3.0);
                    p.rect_filled(egui::Rect::from_min_size(at, g.size()).expand(2.0), 2.0, Color32::from_black_alpha(200));
                    p.galley(at, g, colour);
                };
                let [r, g, b, _] = view::palette().workspace().to_array();
                let veil = Color32::from_rgba_unmultiplied(r, g, b, 200);
                for c in &board.components {
                    let r = || rect(view::footprint_box(c).inflate(254_000));
                    if off.contains(&c.designator) {
                        let r = r();
                        p.rect(r, 2.0, veil, Stroke::new(1.0, Color32::from_gray(0x70)), StrokeKind::Inside);
                        write(r, format!("{} not fitted", c.designator), Color32::from_gray(0xC0));
                    } else if alternates.contains(&c.designator) {
                        let r = r();
                        p.rect_stroke(r, 2.0, Stroke::new(2.0, view::on_board(view::VARIANT)), StrokeKind::Outside);
                        write(r, format!("{} alternate", c.designator), view::VARIANT);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use coppercraft_model::{Param, Variant};
    use crate::shell::{DocKind, Shell};
    use crate::view::Xf;
    use serde_json::json;

    #[test]
    fn another_project_does_not_keep_the_marks_of_the_last() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.session.project.variants.push(Variant { name: "Lite".into(), active: true, ..Default::default() }.into());
        s.ready_variant();
        assert!(s.rep.marks.built().is_some());
        s.replace_project_session(coppercraft_engine::session());
        assert!(s.rep.marks.built().is_none());
        s.ready_variant();
        assert!(s.rep.marks.built().is_none());
    }

    #[test]
    fn the_sheet_and_the_board_show_what_the_variant_changes_until_it_is_hidden() {
        use crate::shell::popout::fake;
        let ctx = fake::context();
        let mut s = Shell::new(&ctx, None);
        for (id, p) in [
            ("sch.sheet.add", json!({"name": "Main"})),
            ("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [0, 0], "designator": "R1", "value": "10k"})),
            ("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["20mm", 0], "designator": "R2", "value": "1k"})),
            ("pcb.board.add", json!({"name": "B"})),
            ("pcb.update_from_schematic", json!({"board": 0})),
        ] {
            s.session.run(id, p).unwrap();
        }
        let set = |d: &str, n: &str, v: &str| (d.to_string(), Param { name: n.into(), value: v.into() });
        s.session.project.variants.push(Variant { name: "Lite".into(), active: true, overrides: vec![set("R1", "Value", "4k7"), set("R2", "LibReference", "RES-ALT")], ..Default::default() }.into());
        variants_loaded(&mut s);
        s.ready_variant();
        let texts = |draw: &mut dyn FnMut(&egui::Painter, &Xf)| {
            let xf = Xf { screen: egui::pos2(400.0, 400.0), centre: egui::Pos2::ZERO, zoom: 0.5 };
            fake::pass(&ctx, vec![], |ui| draw(ui.painter(), &xf)).0.into_iter().map(|t| t.0).collect::<Vec<_>>()
        };
        let drawn = |s: &mut Shell| {
            let project = &s.session.project;
            let mut cache = crate::view::SheetCache::default();
            cache.update(0, project, 0, None, s.rep.marks.built());
            let sheet = texts(&mut |p, xf| crate::view::sheet_cached(p, xf, &cache, &project.sheets[0]));
            let mut marks = |kind| texts(&mut |p, xf| s.variant_marks(p, xf, kind, 0));
            [sheet, marks(DocKind::Schematic), marks(DocKind::Pcb)]
        };
        let has = |t: &[String], w: &str| t.iter().any(|t| t == w);
        let [sheet, marks, board] = drawn(&mut s);
        assert!(has(&sheet, "4k7") && !has(&sheet, "10k"), "{sheet:?}");
        assert!(has(&marks, "alternate") && has(&board, "R2 alternate") && board.len() == 1, "{marks:?} {board:?}");
        s.rep.hide_variants = true;
        s.ready_variant();
        let [sheet, marks, board] = drawn(&mut s);
        assert!(has(&sheet, "10k") && marks.is_empty() && board.is_empty());
    }

    #[test]
    fn not_fitted_is_written_below_the_part_clear_of_its_designator() {
        use crate::shell::popout::fake;
        let ctx = fake::context();
        let mut s = Shell::new(&ctx, None);
        for (id, p) in [
            ("sch.sheet.add", json!({"name": "Main"})),
            ("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [0, 0], "designator": "R1", "value": "10k"})),
            ("pcb.board.add", json!({"name": "B"})),
            ("pcb.update_from_schematic", json!({"board": 0})),
        ] {
            s.session.run(id, p).unwrap();
        }
        s.session.project.variants.push(Variant { name: "Lite".into(), active: true, not_fitted: vec!["R1".into()], ..Default::default() }.into());
        variants_loaded(&mut s);
        let xf = Xf { screen: egui::pos2(400.0, 400.0), centre: egui::Pos2::ZERO, zoom: 0.5 };
        let part = xf.p(crate::view::footprint_box(&s.session.project.boards[0].components[0]).min);
        let texts = fake::pass(&ctx, vec![], |ui| s.variant_marks(ui.painter(), &xf, DocKind::Pcb, 0)).0;
        let (_, r) = texts.iter().find(|t| t.0 == "R1 not fitted").expect("it is written");
        assert!(r.top() > part.y, "{r:?} is over the part, which ends at {}", part.y);
    }

    fn variants_loaded(s: &mut Shell) {
        coppercraft_connect::variants::load(&mut s.session.project);
        s.session.edits += 1;
    }
}
