//! Who has the keyboard. A field takes keys only once it was clicked or tabbed into; a press on
//! the sheet, the board or the 3D view gives them back to the drawing.

/// A press on the drawing takes the keyboard from the field being edited. egui does this only
/// when a click ends: a drag kept the field, and a click selected something else first, which
/// lost the edit. The panels draw after the drawing, so the field still sees it end and commits.
pub(super) fn take_keyboard(drawing: &egui::Response) {
    if drawing.is_pointer_button_down_on() && drawing.ctx.input(|i| i.pointer.any_pressed()) {
        drawing.ctx.memory_mut(|m| m.stop_text_input());
    }
}

#[cfg(test)]
pub(super) mod tests {
    use crate::shell::{DocKind, Shell, docking, tools::Tool};
    use coppercraft_engine::Sel;
    use egui::{Event, Key, Modifiers, PointerButton, Pos2, pos2, vec2};
    use serde_json::json;

    /// The shell in real frames, with its panels.
    pub struct Rig {
        pub ctx: egui::Context,
        pub s: Shell,
        time: f64,
        /// What the last frame told a screen reader: each label and where it is.
        pub said: Vec<(String, egui::Rect)>,
    }

    impl Rig {
        /// The new project's sheet or board, with two resistors on the sheet.
        pub fn new(kind: DocKind) -> Self {
            let ctx = egui::Context::default();
            let mut s = Shell::new(&ctx, None);
            s.set_keymap(crate::shell::presets::builtin(crate::shell::presets::Preset::Altium));
            s.home.active = false;
            s.active = s.docs.iter().position(|d| d.kind == kind).expect("the new project has both");
            for x in [50, 100] {
                s.session.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [format!("{x}mm"), "100mm"]})).unwrap();
            }
            s.session.selection.clear();
            let mut r = Self { ctx, s, time: 0.0, said: vec![] };
            // Past the start, when the panels have settled.
            for _ in 0..35 {
                r.frame(vec![]);
            }
            r
        }

        /// The next frame's time, so all frames on this rig share one monotonic clock.
        pub fn tick(&mut self) -> f64 {
            self.time += 0.05;
            self.time
        }

        /// One frame in the order the app runs it.
        pub fn frame(&mut self, events: Vec<Event>) {
            let time = self.tick();
            let screen_rect = Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 1000.0)));
            let mut raw = egui::RawInput { screen_rect, events, time: Some(time), focused: true, ..Default::default() };
            let s = &mut self.s;
            s.pcb_tab_events(&self.ctx, &mut raw.events);
            let mut out = self.ctx.run_ui(raw, |ui| {
                s.auto_panels();
                s.handle_keys(ui.ctx());
                s.docks(ui, |s, ui, _, blocked| s.canvas(ui, blocked));
                s.search_window(ui.ctx());
            });
            out.textures_delta.clear();
            let nodes = out.platform_output.accesskit_update.map(|u| u.nodes).unwrap_or_default();
            self.said = nodes.iter().filter_map(|(_, n)| {
                let b = n.bounds()?;
                let at = egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32));
                Some((n.label()?.to_string(), at))
            }).collect();
        }

        pub fn press(&mut self, key: Key) {
            let ev = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
            let mut events = vec![ev(true)];
            if key.name().len() == 1 {
                events.push(Event::Text(key.name().to_lowercase()));
            }
            self.frame(events);
            self.frame(vec![ev(false)]);
        }

        pub fn button(&mut self, pos: Pos2, pressed: bool) {
            self.frame(vec![Event::PointerMoved(pos), Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
        }

        pub fn click(&mut self, pos: Pos2) {
            self.frame(vec![Event::PointerMoved(pos)]);
            self.button(pos, true);
            self.button(pos, false);
            self.time += 1.0;
            self.frame(vec![]);
        }

        /// Select a resistor of the sheet, as a click on it does.
        fn select(&mut self, n: usize) -> u64 {
            let id = self.s.session.project.sheets[0].items.iter().filter(|i| matches!(i.kind, coppercraft_model::sch::Kind::Component(_))).nth(n).unwrap().id.0;
            self.s.session.selection = vec![Sel::Sheet { sheet: 0, id }];
            for _ in 0..3 {
                self.frame(vec![]);
            }
            id
        }

        /// Click into a text field of Properties and type.
        pub fn edit(&mut self, text: &str) {
            let right = docking::uncovered().unwrap().right();
            for y in (120..900).step_by(12) {
                self.click(pos2(right + 180.0, y as f32));
                if self.ctx.text_edit_focused() {
                    return self.frame(vec![Event::Text(text.into())]);
                }
            }
            panic!("no field in Properties");
        }

        pub fn empty_canvas(&self) -> Pos2 {
            docking::uncovered().unwrap().center() + vec2(0.0, 200.0)
        }

        /// How often the typed text is in the design.
        fn count(&self, text: &str) -> usize {
            serde_json::to_string(&self.s.session.project.sheets[0]).unwrap().matches(text).count()
        }

        /// Where a point of the active drawing is on screen.
        fn at(&self, p: coppercraft_model::geom::Point) -> Pos2 {
            let doc = &self.s.docs[self.s.active];
            let (canvas, _) = doc.drawn.expect("the drawing has been drawn");
            doc.to_screen(canvas, pos2(p.x as f32 / crate::view::NM_PER_MIL, p.y as f32 / crate::view::NM_PER_MIL))
        }

        /// Drag the pointer from one screen place to another and wait for the edit.
        fn drag(&mut self, from: Pos2, to: Pos2) {
            self.frame(vec![Event::PointerMoved(from)]);
            self.button(from, true);
            for t in [0.25, 0.5, 0.75] {
                self.frame(vec![Event::PointerMoved(from + (to - from) * t)]);
            }
            self.button(to, false);
            self.time += 1.0;
            self.frame(vec![]);
            let start = std::time::Instant::now();
            while self.s.job_running() && start.elapsed().as_secs() < 10 {
                self.frame(vec![]);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            self.frame(vec![]);
        }

        /// P,W starts a wire or a track: the keyboard is the drawing's.
        fn assert_shortcuts_work(&mut self, how: &str) {
            let before = serde_json::to_string(&self.s.session.project.sheets[0]).unwrap();
            assert!(!self.ctx.egui_wants_keyboard_input(), "{how}: something still has the keyboard");
            self.press(Key::P);
            self.press(if self.s.kind() == DocKind::Pcb { Key::T } else { Key::W });
            assert!(self.s.tool != Tool::Select || self.s.st.tool.is_some(), "{how}: the shortcut did not run");
            assert_eq!(before, serde_json::to_string(&self.s.session.project.sheets[0]).unwrap(), "{how}: the keys went into a field");
        }
    }

    #[test]
    fn selecting_a_part_leaves_the_keyboard_with_the_drawing() {
        let mut r = Rig::new(DocKind::Schematic);
        r.select(0);
        r.assert_shortcuts_work("after selecting");
    }

    #[test]
    fn a_click_on_the_sheet_keeps_the_edit_and_takes_the_keyboard() {
        let mut r = Rig::new(DocKind::Schematic);
        r.select(0);
        r.edit("QZX");
        r.click(r.empty_canvas());
        assert_eq!(r.count("QZX"), 1, "the edit is kept, once");
        r.assert_shortcuts_work("after a click on the sheet");
    }

    #[test]
    fn a_drag_on_the_sheet_keeps_the_edit_and_takes_the_keyboard() {
        let mut r = Rig::new(DocKind::Schematic);
        r.select(0);
        r.edit("QZX");
        let at = r.empty_canvas();
        r.button(at, true);
        for d in [10.0, 40.0, 80.0] {
            r.frame(vec![Event::PointerMoved(at + vec2(d, d))]);
        }
        r.button(at + vec2(80.0, 80.0), false);
        assert_eq!(r.count("QZX"), 1, "the edit is kept, once");
        r.assert_shortcuts_work("after a drag on the sheet");
    }

    #[test]
    fn enter_keeps_an_edit_esc_drops_it_and_both_give_the_keyboard_back() {
        for key in [Key::Enter, Key::Escape] {
            let mut r = Rig::new(DocKind::Schematic);
            r.select(0);
            r.edit("QZX");
            r.press(key);
            assert_eq!(r.count("QZX"), usize::from(key == Key::Enter), "{}", key.name());
            r.assert_shortcuts_work(key.name());
        }
    }

    #[test]
    fn one_esc_in_a_field_drops_the_text_and_keeps_the_selection() {
        let mut r = Rig::new(DocKind::Schematic);
        let id = r.select(0);
        r.edit("QZX");
        r.press(Key::Escape);
        assert_eq!(r.count("QZX"), 0);
        assert_eq!(r.s.session.selection, [Sel::Sheet { sheet: 0, id }]);
        assert!(!r.ctx.egui_wants_keyboard_input());
    }

    #[test]
    fn a_panel_that_comes_into_view_does_not_take_the_keyboard() {
        for kind in [DocKind::Schematic, DocKind::Pcb] {
            let mut r = Rig::new(kind);
            for panel in ["view.panel.properties", "view.panel.components"] {
                r.s.show_panel(panel);
                for _ in 0..4 {
                    r.frame(vec![]);
                }
            }
            r.assert_shortcuts_work("after Components came forward");
        }
    }

    #[test]
    fn tab_on_a_selection_does_not_move_the_keyboard_into_a_panel() {
        let mut r = Rig::new(DocKind::Schematic);
        r.select(0);
        r.frame(vec![Event::PointerMoved(r.empty_canvas())]);
        for _ in 0..3 {
            r.press(Key::Tab);
        }
        r.assert_shortcuts_work("after Tab");
    }

    /// A track on the board, selected by a click with Components in front of Properties.
    fn board_with_a_selection() -> Rig {
        let mut r = Rig::new(DocKind::Pcb);
        r.s.session.run("pcb.place.line", serde_json::json!({"board": 0, "layer": 0, "points": [["20mm", "20mm"], ["40mm", "20mm"]], "width": "0.25mm"})).unwrap();
        let id = r.s.session.project.boards[0].items.last().unwrap().id.0;
        r.s.session.selection.clear();
        r.s.show_panel("view.panel.components");
        r.frame(vec![]);
        r.frame(vec![]);
        assert_eq!(r.s.dock_tab[1].as_deref(), Some("view.panel.components"));
        r.s.session.selection = vec![Sel::Board { board: 0, id }];
        r.frame(vec![]);
        r.frame(vec![]);
        assert_eq!(r.s.dock_tab[1].as_deref(), Some("view.panel.properties"), "a selection shows its Properties");
        r
    }

    /// #798: Components came back when the reference point was clicked, as if Copy had covered it.
    #[test]
    fn copying_on_a_board_leaves_the_panels_and_the_keyboard_alone() {
        let mut r = board_with_a_selection();
        r.s.dispatch("edit.copy");
        r.frame(vec![]);
        r.click(r.empty_canvas());
        assert_eq!(r.s.tool, Tool::Select, "the reference point is taken");
        r.frame(vec![]);
        assert_eq!(r.s.dock_tab[1].as_deref(), Some("view.panel.properties"));
        r.assert_shortcuts_work("after copying");
        assert!(r.s.opts.search.is_empty());
        // With Components in front, Copy leaves it there and shows nothing over it.
        let mut r = board_with_a_selection();
        r.s.show_panel("view.panel.components");
        r.frame(vec![]);
        r.s.dispatch("edit.copy");
        for _ in 0..3 {
            r.frame(vec![]);
            assert_eq!(r.s.dock_tab[1].as_deref(), Some("view.panel.components"));
        }
        assert!(!r.ctx.egui_wants_keyboard_input());
    }

    fn select_wire(r: &mut Rig, id: Option<u64>) {
        let items: Vec<Sel> = id.map(|id| Sel::Sheet { sheet: 0, id }).into_iter().collect();
        r.s.session.run("edit.select", json!({"items": items})).unwrap();
        for _ in 0..3 {
            r.frame(vec![]);
        }
    }

    /// A sheet with two parts joined by a three-part wire: pin to 20 mm above, across, down to pin.
    fn rig_with_hooked_wire() -> (Rig, u64, [coppercraft_model::geom::Point; 4]) {
        use coppercraft_engine::sch_snap;
        use coppercraft_model::geom::pt;
        use coppercraft_model::sch;
        let mut r = Rig::new(DocKind::Schematic);
        r.s.session.run("sch.tools.annotate", json!({})).unwrap();
        let mut parts: Vec<sch::Component> = r.s.session.project.sheets[0].items.iter().filter_map(|i| match &i.kind {
            sch::Kind::Component(c) => Some(c.clone()),
            _ => None,
        }).collect();
        parts.sort_by_key(|c| c.placement.at.x);
        let a = sch_snap::pin_ends(&parts[0]).nth(1).expect("R1 pin 2");
        let b = sch_snap::pin_ends(&parts[1]).nth(0).expect("R2 pin 1");
        let up = pt(0, 20_000_000);
        let points = [a, a + up, b + up, b];
        let id = r.s.session.run("sch.place.wire", json!({"sheet": 0, "points": points.map(|p| [p.x, p.y])})).unwrap()["id"].as_u64().unwrap();
        r.s.dispatch("view.zoom_fit");
        for _ in 0..3 {
            r.frame(vec![]);
        }
        (r, id, points)
    }

    /// Dragging a segment of an unselected wire keeps its ends on the pins, as it does when the
    /// wire is selected first, for every segment of the wire.
    #[test]
    fn dragging_an_unselected_wire_segment_stays_on_its_pins_like_a_selected_one() {
        use coppercraft_model::geom::{Point, pt};
        use coppercraft_model::sch;
        let g = 2_540_000;
        let (mut r, wire, pts) = rig_with_hooked_wire();
        let before = coppercraft_connect::netlist(&r.s.session.project);
        let wire_of = |project: &coppercraft_model::Project| project.sheets[0].items.iter().find_map(|i| match &i.kind {
            sch::Kind::Wire { points, .. } if i.id.0 == wire => Some(points.clone()),
            _ => None,
        }).expect("the wire");
        // A plain click selects the wire and moves nothing.
        let was = r.s.session.project.clone();
        let mid = pt((pts[1].x + pts[2].x) / 2, (pts[1].y + pts[2].y) / 2);
        r.click(r.at(mid));
        assert_eq!(r.s.session.selection, [Sel::Sheet { sheet: 0, id: wire }]);
        assert_eq!(r.s.session.project, was);
        for seg in 0..3 {
            let (a, b) = (pts[seg], pts[seg + 1]);
            let start = pt((a.x + b.x) / 2, (a.y + b.y) / 2);
            let by = if a.x == b.x { pt(2 * g, 0) } else { pt(0, 2 * g) };
            let dragged = |r: &mut Rig, selected: bool| -> (coppercraft_model::Project, Vec<Point>) {
                select_wire(r, selected.then_some(wire));
                let (from, to) = (r.at(start), r.at(start + by));
                r.drag(from, to);
                let points = wire_of(&r.s.session.project);
                (r.s.session.project.clone(), points)
            };
            let ends = |points: &[Point]| (points[0], *points.last().unwrap());
            let (unselected, unselected_pts) = dragged(&mut r, false);
            assert_eq!(ends(&unselected_pts), (pts[0], pts[3]), "segment {seg}: ends stay on pins");
            assert_eq!(coppercraft_connect::netlist(&unselected), before, "segment {seg}: netlist is the same");
            r.s.session.undo();
            r.frame(vec![]);
            let (selected, selected_pts) = dragged(&mut r, true);
            assert_eq!(unselected_pts, selected_pts, "segment {seg}: same points as when selected first");
            assert_eq!(unselected, selected, "segment {seg}: same design as when selected first");
            assert_eq!(ends(&selected_pts), (pts[0], pts[3]), "segment {seg}: selected still on pins");
            r.s.session.undo();
            r.frame(vec![]);
            assert_eq!(coppercraft_connect::netlist(&r.s.session.project), before, "segment {seg}: undo puts it back");
        }
    }

    #[test]
    fn a_click_on_the_components_tab_puts_the_keyboard_in_its_search() {
        let mut r = board_with_a_selection();
        let (right, before) = (docking::uncovered().unwrap().right(), r.s.dock_tab[1].clone());
        for (x, y) in (10..60).step_by(10).flat_map(|y| (20..220).step_by(40).map(move |x| (x, y))) {
            r.click(pos2(right + x as f32, y as f32));
            if r.s.dock_tab[1] != before {
                break;
            }
        }
        assert_eq!(r.s.dock_tab[1].as_deref(), Some("view.panel.components"), "the tab was clicked");
        r.frame(vec![Event::Text("RES".into())]);
        assert_eq!(r.s.opts.search, "RES");
    }
}
