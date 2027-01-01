//! "Pours out of date: N" in the status bar. No edit refills a pour here, so the window says how
//! many wait for it, and a click repours those.

use super::Shell;
use super::jobs::Job;
use coppercraft_model::{Id, Shared, pcb};
use egui::{Color32, RichText};
use serde_json::json;

/// The pours that are out of date, and every pour in the order they are poured.
type StaleAndOrder = (Vec<Id>, Vec<Id>);

/// The boards last counted and being counted. Comparing a pour with the copper around it takes a
/// while on a big board, so it is done on a thread of its own, once for each change to the board
/// and one at a time; the last count stands until the next is ready.
#[derive(Default)]
pub(super) struct StalePours {
    counted: Option<(Shared<pcb::Board>, Vec<Id>, Vec<Id>)>,
    job: Option<(Shared<pcb::Board>, Job<StaleAndOrder>)>,
    fresh: bool,
    /// How often the pours' order was worked out, for tests.
    #[cfg(test)]
    pub(super) order_work: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl StalePours {
    /// The pours of `b` that are out of date, as far as is known now. Never waits.
    fn count(&mut self, b: &Shared<pcb::Board>, ctx: &egui::Context) -> &[Id] {
        if let Some(done) = self.job.as_mut().and_then(|j| j.1.poll_done()) {
            // A count that failed is not tried again on the same board.
            let (stale, order) = done.unwrap_or_default();
            self.counted = self.job.take().map(|(board, _)| (board, stale, order));
            self.fresh = true;
        }
        if self.job.is_none() && self.counted.as_ref().is_none_or(|c| !Shared::same(&c.0, b)) {
            let board = b.clone();
            #[cfg(test)]
            let work = self.order_work.clone();
            self.job = Some((b.clone(), Job::start("Checking pours", ctx, move |_| {
                #[cfg(test)]
                work.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                coppercraft_pour::stale_and_order(&board)
            })));
        }
        self.counted.as_ref().filter(|c| c.0.id == b.id).map_or(&[], |c| &c.1)
    }

    /// Whether pour `id` of `b` was out of date when last counted.
    pub(super) fn has(&self, b: &pcb::Board, id: u64) -> bool {
        self.counted.as_ref().is_some_and(|c| c.0.id == b.id && c.1.contains(&Id(id)))
    }

    /// The pours of `b` that are out of date, when that is known of the board as it is.
    pub(super) fn now(&self, b: &Shared<pcb::Board>) -> Option<&[Id]> {
        self.counted.as_ref().filter(|c| Shared::same(&c.0, b)).map(|c| &c.1[..])
    }

    /// The board's pours in pour order, when that was worked out for the board as it is.
    pub(super) fn order(&self, b: &Shared<pcb::Board>) -> Option<&[Id]> {
        self.counted.as_ref().filter(|c| Shared::same(&c.0, b)).map(|c| &c.2[..])
    }

    /// Whether the pours of `b` are being checked now.
    pub(super) fn pending(&self, b: &Shared<pcb::Board>) -> bool {
        self.job.as_ref().is_some_and(|j| Shared::same(&j.0, b))
    }

    /// Whether a check just finished, so what shows its result is worked out again.
    pub(super) fn took(&mut self) -> bool {
        std::mem::take(&mut self.fresh)
    }
}

impl Shell {
    pub(super) fn stale_pours_label(&mut self, ui: &mut egui::Ui) {
        let Some(board) = self.command_board() else { return };
        let Some(b) = self.session.project.boards.get(board) else { return };
        let stale: Vec<Id> = self.stale_pours.count(b, ui.ctx()).to_vec();
        let current = self.stale_pours.now(b).is_some();
        if self.stale_pours.took() {
            self.pn.props = None;
        }
        if let Some(old) = self.stale_pours.now(b) {
            self.poly.poured(old);
        }
        let n = stale.len();
        if n == 0 {
            return;
        }
        ui.separator();
        let text = RichText::new(format!("Pours out of date: {n}")).monospace().color(Color32::from_rgb(0xF0, 0xB0, 0x40));
        let label = ui.add(egui::Label::new(text).sense(egui::Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand);
        if label.on_hover_text("The copper around these pours has changed since they were filled. Click to repour them (Tools > Polygon Pours > Repour Modified).").clicked() {
            if current {
                let ids: Vec<u64> = stale.iter().map(|i| i.0).collect();
                self.engine_start("pcb.pour.repour", json!({"board": board, "ids": ids}));
            } else {
                self.engine_start("pcb.tools.polygon_pours.repour_modified", json!({"board": board}));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::popout::fake;
    use super::super::{DocKind, Shell};
    use coppercraft_engine::Sel;
    use coppercraft_model::{geom::Polygon, pcb};
    use serde_json::json;
    use std::time::{Duration, Instant};

    /// A board with a poured ground pour and a VCC track through it, and the track's id.
    fn board(ctx: &egui::Context) -> (Shell, u64) {
        let mut s = Shell::new(ctx, None);
        let mut run = |id: &str, v| s.session.run(id, v).unwrap();
        run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["40mm", "30mm"]}));
        for (x, net) in [("5mm", "GND"), ("20mm", "VCC")] {
            run("pcb.place.via", json!({"board": 0, "at": [x, "5mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": net}));
        }
        let id = run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["20mm", "5mm"], ["20mm", "20mm"]], "width": "0.25mm", "net": "VCC"}))["ids"][0].as_u64().unwrap();
        run("pcb.pour.add", json!({"board": 0, "layer": 0, "net": "GND", "points": [["1mm", "1mm"], ["39mm", "1mm"], ["39mm", "29mm"], ["1mm", "29mm"]]}));
        s.rebuild_docs();
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).unwrap();
        s.home.active = false;
        (s, id)
    }

    fn fill(s: &Shell) -> Vec<Polygon> {
        s.session.project.boards[0].items.iter().filter_map(|i| if let pcb::Kind::Pour(p) = &i.kind { Some(p.fill.to_vec()) } else { None }).flatten().collect()
    }

    /// The status bar's text with `events`, once the count is of the board as it is.
    fn bar(ctx: &egui::Context, s: &mut Shell, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
        let start = Instant::now();
        let mut events = Some(events);
        loop {
            let busy = s.job_running();
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 40.0)));
            let mut out = ctx.run_ui(egui::RawInput { screen_rect, events: events.take().unwrap_or_default(), ..Default::default() }, |ui| {
                s.status_bar(ui);
                s.jobs_frame(ui.ctx());
            });
            out.textures_delta.clear();
            if s.stale_pours.job.is_none() && !busy && !s.job_running() {
                return out.shapes.iter().filter_map(|x| if let egui::Shape::Text(t) = &x.shape { Some((t.galley.job.text.clone(), t.visual_bounding_rect())) } else { None }).collect();
            }
            assert!(start.elapsed().as_secs() < 60, "the pours were never counted");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn an_edit_leaves_the_fill_and_the_status_bar_counts_it_until_it_is_repoured() {
        let ctx = egui::Context::default();
        let (mut s, track) = board(&ctx);
        s.jobs.wait_not_at_all();
        let shown = |bar: &[(String, egui::Rect)]| bar.iter().find(|t| t.0.starts_with("Pours")).cloned();
        assert_eq!(shown(&bar(&ctx, &mut s, vec![])), None, "nothing is said when every pour is current");
        let poured = fill(&s);
        s.session.run("edit.select", json!({"items": [Sel::Board { board: 0, id: track }]})).unwrap();
        s.dispatch("edit.delete");
        let (text, at) = shown(&bar(&ctx, &mut s, vec![])).expect("the count shows");
        assert!(!s.session.project.boards[0].items.iter().any(|i| i.id.0 == track));
        assert_eq!((text.as_str(), fill(&s) == poured), ("Pours out of date: 1", true));
        s.dispatch("edit.undo");
        assert_eq!((shown(&bar(&ctx, &mut s, vec![])), fill(&s) == poured), (None, true), "undo of an edit leaves the fill, which fits again");
        s.dispatch("edit.redo");
        assert!(shown(&bar(&ctx, &mut s, vec![])).is_some());
        for events in fake::click(at.center()) {
            bar(&ctx, &mut s, events);
        }
        assert_eq!(shown(&bar(&ctx, &mut s, vec![])), None);
        assert!(fill(&s) != poured, "a click repours it");
    }

    #[test]
    fn repour_selected_leaves_the_other_pours() {
        let ctx = egui::Context::default();
        let (mut s, track) = board(&ctx);
        let bottom = s.session.run("pcb.pour.add", json!({"board": 0, "layer": 1, "net": "GND", "points": [["1mm", "1mm"], ["39mm", "1mm"], ["39mm", "29mm"], ["1mm", "29mm"]]})).unwrap()["id"].as_u64().unwrap();
        let repour = |s: &mut Shell| {
            s.dispatch("pcb.tools.polygon_pours.repour_selected");
            bar(&ctx, s, vec![]);
        };
        for id in [track, s.session.project.boards[0].items.iter().find(|i| matches!(i.kind, pcb::Kind::Via(_)) && i.net == Some(pcb::NetId(1))).unwrap().id.0] {
            s.session.run("edit.select", json!({"items": [Sel::Board { board: 0, id }]})).unwrap();
            s.session.run("edit.delete", json!({})).unwrap();
        }
        let old = coppercraft_pour::stale(&s.session.project.boards[0]);
        assert_eq!(old.len(), 2);
        s.session.run("edit.select", json!({"items": []})).unwrap();
        repour(&mut s);
        assert_eq!(coppercraft_pour::stale(&s.session.project.boards[0]), old, "nothing is selected");
        assert!(s.messages.last().unwrap().contains("select a polygon pour"), "{:?}", s.messages.last());
        s.session.run("edit.select", json!({"items": [Sel::Board { board: 0, id: bottom }]})).unwrap();
        repour(&mut s);
        let left: Vec<u64> = coppercraft_pour::stale(&s.session.project.boards[0]).iter().map(|i| i.0).collect();
        assert_eq!(left, old.iter().map(|i| i.0).filter(|i| *i != bottom).collect::<Vec<_>>());
    }

    fn count(ctx: &egui::Context, s: &mut Shell) -> Option<String> {
        bar(ctx, s, vec![]).into_iter().map(|t| t.0).find(|t| t.starts_with("Pours"))
    }

    fn click_label(ctx: &egui::Context, s: &mut Shell) {
        let (_, at) = bar(ctx, s, vec![]).into_iter().find(|t| t.0.starts_with("Pours")).expect("the count shows");
        for events in fake::click(at.center()) {
            bar(ctx, s, events);
        }
    }

    fn via(x: &str) -> serde_json::Value {
        json!({"board": 0, "at": [x, "20mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "VCC"})
    }

    #[test]
    fn the_windows_edit_leaves_the_check_to_the_status_bar_and_an_agent_is_still_told() {
        let ctx = egui::Context::default();
        let (mut s, _) = board(&ctx);
        s.jobs.wait_not_at_all();
        let pour = s.session.project.boards[0].items.iter().find(|i| matches!(i.kind, pcb::Kind::Pour(_))).unwrap().id.0;
        let route = |from: &str, to: &str| json!({"board": 0, "from": [from, "20mm"], "to_points": [[to, "20mm"]]});

        assert_eq!(s.engine("pcb.place.via", via("30mm")).unwrap()["stale_pours"], json!([]));
        assert_eq!(count(&ctx, &mut s).as_deref(), Some("Pours out of date: 1"), "after a via");
        s.dispatch("edit.undo");
        assert_eq!(count(&ctx, &mut s), None, "after an undo");
        s.dispatch("edit.redo");
        assert_eq!(count(&ctx, &mut s).as_deref(), Some("Pours out of date: 1"), "after a redo");
        s.dispatch("edit.undo");
        assert_eq!(s.engine("pcb.route.interactive", route("20mm", "25mm")).unwrap()["stale_pours"], json!([]));
        assert_eq!(count(&ctx, &mut s).as_deref(), Some("Pours out of date: 1"), "after a route");
        s.dispatch("edit.undo");

        let mut ask = |method: &str, p: serde_json::Value| s.control_request(method, &p, false).unwrap();
        let said = ask("command.run", json!({"id": "pcb.place.via", "params": via("30mm")}));
        assert_eq!(said["stale_pours"], json!([pour]));
        ask("command.run", json!({"id": "edit.undo"}));
        let said = ask("command.script", json!({"steps": [{"command": "pcb.route.interactive", "params": route("20mm", "25mm")}]}));
        assert_eq!(said["results"][0]["stale_pours"], json!([pour]));
        assert!(s.session.watches_pours, "the window's own edits still skip it");
    }

    #[test]
    fn stale_marks_follow_an_edit_an_undo_and_a_repour() {
        let ctx = egui::Context::default();
        let (mut s, track) = board(&ctx);
        s.jobs.wait_not_at_all();
        let pour = s.session.project.boards[0].items.iter().find(|i| matches!(i.kind, pcb::Kind::Pour(_))).unwrap().id.0;
        let drc_flags = |s: &mut Shell| -> usize {
            let v = s.session.run("pcb.drc", json!({"board": 0})).unwrap();
            v["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == "pour_out_of_date" || v["kind"] == "unpoured_polygon").count()
        };
        s.session.run("edit.select", json!({"items": [Sel::Board { board: 0, id: track }]})).unwrap();
        s.dispatch("edit.delete");
        assert_eq!(count(&ctx, &mut s).as_deref(), Some("Pours out of date: 1"));
        assert!(s.stale_pours.has(&s.session.project.boards[0], pour));
        assert_eq!(drc_flags(&mut s), 1);
        s.dispatch("edit.undo");
        assert_eq!(count(&ctx, &mut s), None);
        assert!(!s.stale_pours.has(&s.session.project.boards[0], pour));
        assert_eq!(drc_flags(&mut s), 0);
        s.dispatch("edit.redo");
        assert_eq!(count(&ctx, &mut s).as_deref(), Some("Pours out of date: 1"));
        s.dispatch("pcb.tools.polygon_pours.repour_modified");
        bar(&ctx, &mut s, vec![]);
        assert_eq!(count(&ctx, &mut s), None);
        assert!(!s.stale_pours.has(&s.session.project.boards[0], pour));
        assert_eq!(drc_flags(&mut s), 0);
    }

    #[test]
    fn stale_order_is_worked_out_once_over_frames_and_a_panel_click() {
        let ctx = egui::Context::default();
        let mut s = Shell::new(&ctx, None);
        let mut run = |id: &str, v| s.session.run(id, v).unwrap();
        run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["40mm", "30mm"]}));
        for i in 0..12 {
            let (x0, x1) = (format!("{}mm", 1 + i * 3), format!("{}mm", 3 + i * 3));
            run("pcb.pour.add", json!({"board": 0, "layer": 0, "net": format!("POUR{i}"), "points": [[x0.as_str(), "1mm"], [x1.as_str(), "1mm"], [x1.as_str(), "29mm"], [x0.as_str(), "29mm"]], "settings": {"remove_islands": false}}));
        }
        run("pcb.place.via", json!({"board": 0, "at": ["0.5mm", "15mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "SIG"}));
        run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["0mm", "15mm"], ["40mm", "15mm"]], "width": "0.25mm", "net": "SIG"}));
        assert_eq!(coppercraft_pour::stale(&s.session.project.boards[0]).len(), 12, "every pour is out of date");
        s.rebuild_docs();
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).unwrap();
        s.home.active = false;
        s.jobs.wait_not_at_all();
        use std::sync::atomic::Ordering;
        s.stale_pours.order_work.store(0, Ordering::Relaxed);
        // Several frames start one background check and keep its answer.
        for _ in 0..3 {
            bar(&ctx, &mut s, vec![]);
        }
        let over_frames = s.stale_pours.order_work.load(Ordering::Relaxed);
        assert_eq!(over_frames, 1, "the pours and their order are checked once");
        // One click in the PCB panel selects a pour; Properties asks for its order.
        let screen = |w: f32, h: f32| Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h)));
        let mut panel = |s: &mut Shell, events: Vec<egui::Event>| -> Vec<(String, egui::Rect)> {
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: screen(320.0, 900.0), events, ..Default::default() }, |ui| s.pn_pcb(ui));
            out.textures_delta.clear();
            fake::text(&out.shapes)
        };
        let shown = panel(&mut s, vec![]);
        let at = shown.iter().find(|t| t.0 == "POUR0").unwrap_or_else(|| panic!("no POUR0 in {:?}", shown.iter().map(|t| &t.0).collect::<Vec<_>>())).1;
        for events in fake::click(at.center()) {
            panel(&mut s, events);
        }
        assert_eq!(s.session.selection.len(), 1, "the panel click picked the pour: {:?}", s.session.selection);
        for _ in 0..4 {
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: screen(360.0, 900.0), ..Default::default() }, |ui| { s.view_props(ui); });
            out.textures_delta.clear();
        }
        assert_eq!(s.stale_pours.order_work.load(Ordering::Relaxed), over_frames, "the click reuses the background order");
        let order = s.prop("order");
        assert!(order.as_deref().is_some_and(|s| s.ends_with(" of 12")), "{order:?}");
    }

    #[test]
    fn the_count_is_right_after_two_quick_edits() {
        let ctx = egui::Context::default();
        let (mut s, _) = board(&ctx);
        s.session.run("pcb.pour.add", json!({"board": 0, "layer": 1, "net": "GND", "points": [["1mm", "1mm"], ["39mm", "1mm"], ["39mm", "29mm"], ["1mm", "29mm"]]})).unwrap();
        s.jobs.wait_not_at_all();
        assert_eq!(count(&ctx, &mut s), None);
        let line = |layer: u8, y: &str| json!({"board": 0, "layer": layer, "points": [["5mm", y], ["15mm", y]], "width": "0.25mm", "net": "VCC"});
        s.engine("pcb.place.line", line(0, "20mm")).unwrap();
        // One frame, which starts counting the board with only the first edit.
        ctx.run_ui(Default::default(), |ui| s.status_bar(ui)).textures_delta.clear();
        assert!(s.stale_pours.job.is_some());
        s.engine("pcb.place.line", line(1, "25mm")).unwrap();
        assert_eq!(count(&ctx, &mut s).as_deref(), Some("Pours out of date: 2"));
    }

    #[test]
    fn a_click_with_the_report_tab_in_front_repours_the_board() {
        let ctx = egui::Context::default();
        let (mut s, _) = board(&ctx);
        s.jobs.wait_not_at_all();
        let poured = fill(&s);
        s.engine("pcb.place.via", via("30mm")).unwrap();
        let report = s.drc_report(0, &json!({"violations": []}));
        s.add_check_report(report);
        assert!(s.dr_is(s.active), "the report tab is in front");
        assert_eq!(count(&ctx, &mut s).as_deref(), Some("Pours out of date: 1"));
        click_label(&ctx, &mut s);
        assert_eq!(count(&ctx, &mut s), None);
        assert!(coppercraft_pour::stale(&s.session.project.boards[0]).is_empty());
        assert!(fill(&s) != poured, "the click refills the pour");
    }

    #[test]
    fn a_click_after_a_keepout_is_added_repours_and_names_a_pour_that_cannot_fill() {
        let ctx = egui::Context::default();
        let (mut s, _) = board(&ctx);
        s.jobs.wait_not_at_all();
        let poured = fill(&s);
        s.engine("pcb.place.keepout", json!({"board": 0, "layer": 0, "a": ["10mm", "10mm"], "b": ["30mm", "20mm"]})).unwrap();
        assert_eq!(count(&ctx, &mut s).as_deref(), Some("Pours out of date: 1"));
        click_label(&ctx, &mut s);
        assert_eq!(count(&ctx, &mut s), None);
        assert!(fill(&s) != poured && !fill(&s).is_empty(), "the keepout is cut out of the fill");

        s.engine("pcb.place.keepout", json!({"board": 0, "layer": "all", "a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
        assert_eq!(count(&ctx, &mut s).as_deref(), Some("Pours out of date: 1"));
        click_label(&ctx, &mut s);
        assert_eq!(count(&ctx, &mut s), None);
        assert!(fill(&s).is_empty());
        let said: Vec<&str> = s.messages.items.iter().map(|m| m.text.as_str()).collect();
        assert!(said.iter().any(|t| t.contains("Polygon 1") && t.contains("empty") && t.contains("keepout")), "{said:?}");
    }

    #[test]
    fn an_erc_report_does_not_show_or_repour_a_boards_pours() {
        let ctx = egui::Context::default();
        let (mut s, _) = board(&ctx);
        s.jobs.wait_not_at_all();
        let poured = fill(&s);
        s.engine("pcb.place.via", via("30mm")).unwrap();
        let report = s.erc_report(&json!({"violations": []}));
        s.add_check_report(report);
        assert!(s.dr_is(s.active) && s.check_reports.iter().any(|r| r.erc), "the ERC report is in front");
        assert_eq!(count(&ctx, &mut s), None, "an ERC report is not a board's");
        assert_eq!(coppercraft_pour::stale(&s.session.project.boards[0]).len(), 1);
        assert!(fill(&s) == poured, "nothing was repoured");
    }

    #[test]
    fn a_click_before_the_count_catches_up_repours_every_pour_out_of_date_now() {
        let ctx = egui::Context::default();
        let mut s = Shell::new(&ctx, None);
        {
            let mut run = |id: &str, v| s.session.run(id, v).unwrap();
            run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["40mm", "30mm"]}));
            run("pcb.place.via", json!({"board": 0, "at": ["5mm", "5mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "GND"}));
            for (x0, x1) in [("1mm", "18mm"), ("22mm", "39mm")] {
                run("pcb.pour.add", json!({"board": 0, "layer": 0, "net": "GND", "points": [[x0, "1mm"], [x1, "1mm"], [x1, "29mm"], [x0, "29mm"]], "settings": {"remove_islands": false}}));
            }
        }
        s.rebuild_docs();
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).unwrap();
        s.home.active = false;
        s.jobs.wait_not_at_all();
        let other = |x: &str| json!({"board": 0, "at": [x, "15mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "VCC"});
        s.engine("pcb.place.via", other("10mm")).unwrap();
        assert_eq!(coppercraft_pour::stale(&s.session.project.boards[0]).len(), 1);
        let (_, at) = bar(&ctx, &mut s, vec![]).into_iter().find(|t| t.0.starts_with("Pours")).expect("the count shows");
        s.engine("pcb.place.via", other("30mm")).unwrap();
        assert_eq!(coppercraft_pour::stale(&s.session.project.boards[0]).len(), 2, "both pours are out of date now");
        for events in fake::click(at.center()) {
            bar(&ctx, &mut s, events);
        }
        assert_eq!(count(&ctx, &mut s), None);
        assert!(coppercraft_pour::stale(&s.session.project.boards[0]).is_empty(), "the click refills both pours out of date now");
    }

    #[test]
    fn a_click_refills_the_board_whose_pours_are_counted() {
        let ctx = egui::Context::default();
        let mut s = Shell::new(&ctx, None);
        {
            let mut run = |id: &str, v| s.session.run(id, v).unwrap();
            for b in 0..2 {
                if b == 1 {
                    run("pcb.board.add", json!({"name": "B2"}));
                }
                run("pcb.outline.rect", json!({"board": b, "a": [0, 0], "b": ["40mm", "30mm"]}));
                run("pcb.place.via", json!({"board": b, "at": ["5mm", "5mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "GND"}));
                run("pcb.pour.add", json!({"board": b, "layer": 0, "net": "GND", "points": [["1mm", "1mm"], ["39mm", "1mm"], ["39mm", "29mm"], ["1mm", "29mm"]]}));
                run("pcb.place.via", json!({"board": b, "at": ["30mm", "20mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "VCC"}));
            }
        }
        s.rebuild_docs();
        s.active = s.docs.iter().position(|d| d.board() == Some(1)).unwrap();
        s.home.active = false;
        s.jobs.wait_not_at_all();
        assert_eq!(coppercraft_pour::stale(&s.session.project.boards[1]).len(), 1);
        assert_eq!(count(&ctx, &mut s).as_deref(), Some("Pours out of date: 1"));
        click_label(&ctx, &mut s);
        assert_eq!(count(&ctx, &mut s), None);
        assert!(coppercraft_pour::stale(&s.session.project.boards[1]).is_empty());
        assert_eq!(coppercraft_pour::stale(&s.session.project.boards[0]).len(), 1, "the other board is left alone");
    }
}
