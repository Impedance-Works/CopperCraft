use super::history::{History, rows, shown, when, when_in};
use super::*;
use crate::shell::{DocKind, home, new_project};
use coppercraft_model::change_order::Direction;
use coppercraft_vcs::Commit;
use egui::{Event, PointerButton, Pos2};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde_json::Value;
use std::path::PathBuf;

/// A folder of its own for one test, gone when the test ends.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("coppercraft-store-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        Folder(dir)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn led() -> Shell {
    let mut s = Shell::new(&egui::Context::default(), None);
    let example = home::EXAMPLES.iter().find(|e| e.path.contains("led-board")).unwrap();
    s.session = new_project::session_from(&new_project::script(example.source)).unwrap();
    s.session.track_document_saves();
    s.rebuild_docs();
    s.home.active = false;
    s
}

fn run(s: &mut Shell, id: &str, p: Value) -> Value {
    s.session.run(id, p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// A saved project with two revisions, and a change order after each.
fn saved(dir: &Folder) -> Shell {
    let mut s = led();
    run(&mut s, "project.save_as", json!({"path": dir.0.join("led.ccprj")}));
    run(&mut s, "vcs.commit", json!({"message": "First board"}));
    let value = |s: &mut Shell, v: &str| {
        run(s, "sch.set_param", json!({"designator": "R1", "name": "Value", "value": v}));
        run(s, "pcb.update_from_schematic", json!({}));
    };
    value(&mut s, "2k2");
    run(&mut s, "vcs.commit", json!({"message": "Bigger resistor\n\nThe LED was too bright."}));
    value(&mut s, "3k3");
    // Git keeps whole seconds: say that the last one was a minute later.
    s.session.project.change_orders.last_mut().unwrap().id += 60_000_000;
    s
}

fn frame(ctx: &egui::Context, s: &mut Shell, size: egui::Vec2, events: Vec<Event>) -> Vec<(String, Rect)> {
    let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, size));
    let mut out = ctx.run_ui(egui::RawInput { screen_rect, events, focused: true, ..Default::default() }, |ui| s.store_panel(ui));
    out.textures_delta.clear();
    out.shapes.iter().filter_map(|c| if let egui::Shape::Text(t) = &c.shape { Some((t.galley.text().to_string(), t.galley.rect.translate(t.pos.to_vec2()))) } else { None }).collect()
}

/// Draw until git is read, and what is picked with it.
fn settle(ctx: &egui::Context, s: &mut Shell, size: egui::Vec2) -> Vec<(String, Rect)> {
    for _ in 0..1000 {
        let texts = frame(ctx, s, size, vec![]);
        let detail = !matches!(s.store.picked, Some(Pick::Revision(_))) || s.store.detail.changed().is_some();
        if !s.store.history.reading() && s.store.history.now.is_some() && detail {
            return texts;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("the history was never read");
}

fn click(ctx: &egui::Context, s: &mut Shell, size: egui::Vec2, texts: &[(String, Rect)], name: &str) {
    let pos = texts.iter().find(|t| t.0 == name).unwrap_or_else(|| panic!("no {name} in {:?}", texts.iter().map(|t| &t.0).collect::<Vec<_>>())).1.center();
    frame(ctx, s, size, vec![Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        frame(ctx, s, size, vec![Event::PointerButton { pos, pressed, button: PointerButton::Primary, modifiers: egui::Modifiers::NONE }]);
    }
}

fn has(texts: &[(String, Rect)], part: &str) -> bool {
    texts.iter().any(|t| t.0.contains(part))
}

const WIDE: egui::Vec2 = vec2(1080.0, 500.0);
const NARROW: egui::Vec2 = vec2(320.0, 700.0);

#[test]
fn a_time_is_said_as_a_person_would() {
    let zone = TimeZone::system();
    let at = |y, mo, d, h, mi| jiff::civil::date(y, mo, d).at(h, mi, 0, 0).to_zoned_datetime(zone.clone()).unwrap().timestamp().as_second();
    let today = jiff::civil::date(2026, 12, 19);
    assert_eq!(when(at(2026, 12, 19, 7, 45), today), "Today 7:45");
    assert_eq!(when(at(2026, 12, 18, 16, 20), today), "Yesterday 16:20");
    assert_eq!(when(at(2026, 5, 3, 14, 5), today), "3 May 14:05");
    assert_eq!(when(at(2025, 5, 3, 14, 5), today), "3 May 2025");
    assert_eq!((when_in(at(2026, 12, 19, 7, 45), today), when_in(at(2026, 5, 3, 14, 5), today)), ("today 7:45".into(), "3 May 14:05".into()));
}

#[test]
fn the_history_is_one_list_newest_first_by_kind_and_by_words() {
    let commit = |id: &str, time, message: &str| Commit { id: id.into(), short: id.into(), message: message.into(), author: "Ana".into(), email: String::new(), time, date: String::new(), files: vec![] };
    let release = coppercraft_engine::commands::vcs::Release { name: "v1".into(), tag: "led-v1".into(), id: "c3".into(), short: "c3".into(), date: Timestamp::from_second(400).unwrap().to_string(), author: "Ana".into(), notes: "First order".into(), exists: true, dir: "out".into() };
    let h = History { commits: vec![commit("c3", 400, "Release v1"), commit("c2", 300, "Bigger caps"), commit("c1", 100, "First")], releases: vec![release], ..Default::default() };
    let mut order = led().session.project.change_orders[0].clone();
    order.id = 200_000_000;
    let mut undone = order.clone();
    (undone.id, undone.undone, undone.direction) = (300_000_000, true, Direction::ToSchematic);
    let all = rows(Some(&h), &[order, undone], jiff::civil::date(2026, 12, 19));
    // The release stands for the revision it made; an order of a revision's second is under it.
    assert_eq!(all.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["v1", "c2", "#2", "#1", "c1"]);
    assert_eq!((all[0].what.as_str(), all[2].size.as_str(), all[2].undone), ("v1, First order", "Undone", true));
    let of = |kind, find: &str| all.iter().filter(|r| shown(r, kind, find)).map(|r| r.id.as_str()).collect::<Vec<_>>();
    assert_eq!(of(Kind::Order, ""), ["#2", "#1"]);
    assert_eq!(of(Kind::Revision, ""), ["c2", "c1"]);
    assert_eq!(of(Kind::Release, ""), ["v1"]);
    assert_eq!(of(Kind::All, "BIGGER ana"), ["c2"]);
    assert!(of(Kind::Order, "bigger").is_empty());
}

#[test]
fn the_panel_lists_everything_and_shows_what_is_picked() {
    let (dir, ctx) = (Folder::new("panel"), egui::Context::default());
    let mut s = saved(&dir);
    for size in [WIDE, NARROW] {
        (s.store.chip, s.store.picked) = (Kind::All, None);
        let texts = settle(&ctx, &mut s, size);
        for part in ["Revisions", "Change orders", "Releases", "Bigger resistor", "First board", "Save revision", "New release", "Push", "Pull", "Branch "] {
            assert!(has(&texts, part), "{part} at {size}: {texts:?}");
        }
        // The newest is the change order made after the last revision.
        assert!(has(&texts, "Change Order 3: Schematic to"), "{texts:?}");
        assert!(texts.iter().any(|t| t.0 == "3k3"), "{texts:?}");
        assert!(texts.iter().all(|t| t.1.right() <= size.x + 1.0), "nothing is past the edge at {size}: {:?}", texts.iter().filter(|t| t.1.right() > size.x + 1.0).collect::<Vec<_>>());
        click(&ctx, &mut s, size, &texts, "Bigger resistor");
        assert!(matches!(s.store.picked, Some(Pick::Revision(_))));
        let texts = settle(&ctx, &mut s, size);
        assert!(has(&texts, "The LED was too bright.") && has(&texts, "Compare with now") && has(&texts, "Open a copy"), "{texts:?}");
        let changed = s.store.detail.changed().unwrap();
        assert!(changed.rows.iter().any(|r| r.object == "R1 Value" && r.after == "2k2"), "{:?}", changed.rows);
    }
    // Nothing is made again while nothing changes.
    let settled = (s.store.history.revision, s.store.listed.now().map(|l| l.rows.as_ptr()));
    for _ in 0..5 {
        frame(&ctx, &mut s, WIDE, vec![]);
    }
    assert_eq!((s.store.history.revision, s.store.listed.now().map(|l| l.rows.as_ptr())), settled);
    assert!(!s.store.history.reading());
}

#[test]
fn view_all_ecos_opens_the_change_orders() {
    let (dir, ctx) = (Folder::new("ecos"), egui::Context::default());
    let mut s = saved(&dir);
    s.store.find = "nothing has this".into();
    s.store_show_orders();
    let texts = settle(&ctx, &mut s, WIDE);
    assert_eq!(s.store.chip, Kind::Order);
    assert!(!has(&texts, "First board") && s.store.find.is_empty(), "{texts:?}");
    let orders = s.session.project.change_orders.clone();
    assert_eq!(s.store.picked, Some(Pick::Order(orders.last().unwrap().id)));
    // Show on board selects the part that changed.
    s.store_on_board(orders.last().unwrap().id);
    assert_eq!(s.docs[s.active].kind, DocKind::Pcb);
    assert_eq!(s.session.selection.len(), 1);
}

#[test]
fn a_change_order_exports_as_csv_and_text() {
    let s = led();
    let order = &s.session.project.change_orders[0];
    let csv = detail::export(1, order, false);
    assert!(csv.starts_with("Action,Affected Object,From,To\r\n") && csv.lines().count() == order.changes.len() + 1, "{csv}");
    let text = detail::export(1, order, true);
    assert!(text.starts_with("Change Order 1: Schematic to ") && text.contains("Add Components"), "{text}");
}

#[test]
fn the_menu_entries_open_the_panel_and_its_windows() {
    let dir = Folder::new("menu");
    let mut s = led();
    assert!(s.vc_command("project.version_control.commit") && s.store.popup.is_none());
    assert!(s.messages.last().unwrap().contains("save the project first"), "{:?}", s.messages.last());
    run(&mut s, "project.save_as", json!({"path": dir.0.join("led.ccprj")}));
    assert!(s.vc_command("project.version_control.commit"));
    assert!(matches!(s.store.popup, Some(Open::Revision { .. })));
    assert!(s.vc_command("project.release_project") && matches!(s.store.popup, Some(Open::Release { .. })));
    // Push asks where to first.
    assert!(s.vc_command("project.version_control.push") && matches!(s.store.popup, Some(Open::Remote { then: Some("vcs.push"), .. })));
    assert!(!s.vc_command("project.version_control.something_else"));
}

#[test]
fn a_folder_without_git_says_so_and_still_lists_change_orders() {
    let (dir, ctx) = (Folder::new("plain"), egui::Context::default());
    let mut s = led();
    run(&mut s, "project.save_as", json!({"path": dir.0.join("led.ccprj")}));
    std::fs::remove_dir_all(dir.0.join(".git")).unwrap();
    if coppercraft_vcs::open(&dir.0).is_ok() {
        coppercraft_skips::skip("a_folder_without_git_says_so_and_still_lists_change_orders", "a temporary folder outside a git repository");
        return;
    }
    let texts = settle(&ctx, &mut s, WIDE);
    assert!(has(&texts, "This project has no history yet.") && !has(&texts, "not in a git repository"), "{texts:?}");
    assert!(has(&texts, "Start version control") && has(&texts, "Schematic to") && !has(&texts, "Save revision"), "{texts:?}");
    click(&ctx, &mut s, WIDE, &texts, "Start version control");
    let texts = settle(&ctx, &mut s, WIDE);
    assert!(has(&texts, "Save revision"), "{texts:?}");
}

/// A remote can take as long as its network, so the window must not wait for it (#652).
#[test]
fn push_and_pull_run_off_the_windows_thread() {
    let git = |dir: &std::path::Path, args: &[&str]| {
        let out = std::process::Command::new("git").current_dir(dir).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let (dir, ctx) = (Folder::new("remote"), egui::Context::default());
    let (work, hub) = (dir.0.join("led"), dir.0.join("hub.git"));
    std::fs::create_dir_all(&work).unwrap();
    git(&dir.0, &["init", "-q", "--bare", &hub.display().to_string()]);
    let mut s = led();
    run(&mut s, "project.save_as", json!({"path": work.join("led.ccprj")}));
    run(&mut s, "vcs.commit", json!({"message": "First"}));
    run(&mut s, "vcs.remote.set", json!({"url": hub}));
    s.jobs.wait_not_at_all();
    for item in ["push", "pull"] {
        assert!(s.vc_command(&format!("project.version_control.{item}")) && s.job_running(), "{item}: the window waited for it");
        let start = std::time::Instant::now();
        while s.job_running() {
            assert!(start.elapsed().as_secs() < 60, "{item} never finished");
            ctx.run_ui(egui::RawInput::default(), |ui| s.jobs_frame(ui.ctx())).textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(s.store.problem.is_none(), "{item}: {:?}", s.store.problem);
    }
    assert_eq!(git(&dir.0, &["--git-dir", &hub.display().to_string(), "rev-list", "--all", "--count"]), git(&work, &["rev-list", "--all", "--count"]));
}
