//! The KiCad files behind an imported design, while it is open: a thread looks at them now and
//! then, and a message says what changed and offers to import it again.

use super::dialog::{Part, Popup, Size, button, main_button};
use super::jobs::{Job, Update, Worker};
use super::{Shell, recovery};
use coppercraft_model::KicadLink;
use coppercraft_model::altium_link::{Differs, base_name, fingerprint};
use egui::{Context, Label, Ui};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// How often the files are looked at. One is read only when its time or size changed, and only
/// once two looks agree, so a file KiCad is still writing is left alone.
const EVERY: Duration = Duration::from_secs(2);
/// The rows of a list that are shown; the rest are counted.
const SHOWN: usize = 8;

/// What the files look like against the link they were compared with.
#[derive(Default)]
struct News {
    /// The link the files were compared with: news is left out when the project's link moved on.
    link: KicadLink,
    changed: Vec<String>,
    missing: Vec<String>,
}

#[derive(Default)]
pub struct State {
    link: Option<KicadLink>,
    watch: Option<Job<News>>,
    changed: Vec<String>,
    missing: Vec<String>,
    /// The message is to be shown as soon as nothing is in its way.
    due: bool,
    /// The message is on the screen.
    open: bool,
}

type Sign = Vec<Option<(SystemTime, u64)>>;

fn differences(link: &KicadLink) -> Differs {
    let mut differs = link.differs(&link.path);
    let settings = link.path.with_extension("ccset");
    let now = std::fs::read(&settings).ok().map(|b| fingerprint(&b));
    if now != link.settings {
        let name = settings.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if !differs.changed.contains(&name) {
            differs.changed.push(name);
        }
    }
    differs
}

fn watch(link: &KicadLink, worker: &Worker<News>) {
    let dir = link.path.parent().unwrap_or(Path::new(""));
    let files: Vec<PathBuf> = link.files.keys().map(|f| {
        let p = PathBuf::from(f);
        if p.is_absolute() { p } else { dir.join(f) }
    }).chain(std::iter::once(link.path.with_extension("ccset"))).collect();
    let look = || -> Sign { files.iter().map(|f| std::fs::metadata(f).ok().and_then(|m| Some((m.modified().ok()?, m.len())))).collect() };
    let (mut read, mut last) = (None, None);
    for _ in 0u64.. {
        if worker.cancelled() {
            return;
        }
        let now = look();
        if read.as_ref() != Some(&now) && last.as_ref() == Some(&now) {
            let differs = differences(link);
            // One that is there and cannot be read is held by KiCad: try again.
            if look() == now {
                if !worker.part(News { link: link.clone(), changed: differs.changed, missing: differs.missing }) {
                    return;
                }
                read = Some(now.clone());
            }
        }
        last = Some(now);
        for _ in 0..10 {
            if worker.cancelled() {
                return;
            }
            std::thread::sleep(EVERY / 10);
        }
    }
}

enum Act {
    Reload,
    SaveCopy,
    NotNow,
}

impl Shell {
    /// Each frame: follow the design's KiCad files, and show the message when it is due.
    pub(super) fn kicad_window(&mut self, ctx: &Context) {
        if self.job_running() {
            self.kicad.open = false;
            return;
        }
        if self.kicad.link != self.session.project.kicad {
            self.kicad = State { link: self.session.project.kicad.clone(), ..Default::default() };
            if let Some(link) = self.session.project.kicad.clone().filter(|l| !l.elsewhere && l.there() && !recovery::automated()) {
                self.kicad.watch = Some(Job::start("Watching the KiCad files", ctx, move |w| {
                    watch(&link, w);
                    News { link, changed: vec![], missing: vec![] }
                }));
            }
        }
        while let Some(Update::Part(news)) = self.kicad.watch.as_mut().and_then(Job::poll) {
            self.kicad_news(news);
        }
        // It does not open under a drag; once open, a press is for its own buttons.
        let clear = !self.rec.asks() && !self.altium.asks();
        let free = clear && !ctx.input(|i| i.pointer.any_down());
        if self.kicad.due && free {
            self.kicad.due = false;
            self.kicad.open = true;
        }
        self.kicad.open = self.kicad.open && clear;
        if self.kicad.open {
            self.kicad_message(ctx);
        }
    }

    /// What the look found: files changed or gone, or as they were. The link as it is now decides.
    fn kicad_news(&mut self, news: News) {
        if self.session.project.kicad.as_ref() != Some(&news.link) {
            return;
        }
        let (changed, missing) = (news.changed, news.missing);
        let some = !changed.is_empty() || !missing.is_empty();
        (self.kicad.changed, self.kicad.missing) = (changed, missing);
        if !some {
            self.kicad.open = false;
        }
        self.kicad.due = some;
    }

    fn kicad_message(&mut self, ctx: &Context) {
        let (changed, missing, dirty) = (self.kicad.changed.clone(), self.kicad.missing.clone(), self.session.dirty);
        if changed.is_empty() && missing.is_empty() {
            return;
        }
        let mut act = None;
        let shown = Popup { id: "kicad_changed", title: "KiCad Files Changed", subtitle: "", size: Size::Note { width: 640, foot: "" } }.show_modal(ctx, |ui, part| match part {
            Part::Body => {
                if !changed.is_empty() {
                    ui.add(Label::new("These files were changed by another program since this project was opened:").wrap());
                    ui.add_space(4.0);
                    names(ui, &changed);
                }
                if !missing.is_empty() {
                    if !changed.is_empty() {
                        ui.add_space(8.0);
                    }
                    ui.add(Label::new("These KiCad files are gone:").wrap());
                    ui.add_space(4.0);
                    names(ui, &missing);
                }
                if dirty {
                    ui.add_space(8.0);
                    ui.add(Label::new("Reload loses the changes you made here.").wrap());
                }
            }
            Part::Buttons => {
                if missing.is_empty() {
                    if main_button(ui, "Reload", true).clicked() {
                        act = Some(Act::Reload);
                    }
                    if button(ui, "Save a Copy").clicked() {
                        act = Some(Act::SaveCopy);
                    }
                } else if main_button(ui, "Save a Copy", true).clicked() {
                    act = Some(Act::SaveCopy);
                }
                if button(ui, "Not Now").clicked() {
                    act = Some(Act::NotNow);
                }
            }
            Part::Status => {}
        });
        if act.is_none() && !shown.close {
            return;
        }
        self.kicad.open = false;
        self.kicad.due = false;
        match act {
            Some(Act::Reload) => {
                if let Some(path) = self.kicad.link.as_ref().map(|l| l.path.clone()) {
                    self.open_reporting(&path);
                }
            }
            Some(Act::SaveCopy) => drop(self.view_cmd("app.save_copy_as")),
            Some(Act::NotNow) | None => {}
        }
    }
}

fn names(ui: &mut Ui, files: &[String]) {
    for f in files.iter().take(SHOWN) {
        ui.add(Label::new(base_name(f)));
    }
    if files.len() > SHOWN {
        ui.add(Label::new(format!("and {} more", files.len() - SHOWN)));
    }
}

#[cfg(test)]
mod tests {
    use super::super::popout::fake;
    use super::*;

    fn link() -> KicadLink {
        let files = [("Demo.kicad_pro", "pro"), ("Demo.kicad_pcb", "pcb"), ("Demo.kicad_sch", "sch")].into_iter().map(|(f, h)| (f.to_string(), h.to_string())).collect();
        KicadLink { path: PathBuf::from("/tmp/cc-kicad-watch/Demo.kicad_pro"), files, ..Default::default() }
    }

    fn news(link: &KicadLink, changed: &[&str], missing: &[&str]) -> News {
        News { link: link.clone(), changed: changed.iter().map(|s| s.to_string()).collect(), missing: missing.iter().map(|s| s.to_string()).collect() }
    }

    fn open(link: KicadLink) -> (egui::Context, Shell) {
        let ctx = fake::context();
        let mut s = Shell::new(&ctx, None);
        s.session.project.kicad = Some(link.clone());
        s.kicad.link = Some(link);
        (ctx, s)
    }

    fn frame(ctx: &egui::Context, s: &mut Shell, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
        fake::pass(ctx, events, |ui| s.kicad_window(ui.ctx())).0
    }

    fn shown(ctx: &egui::Context, s: &mut Shell) -> Vec<(String, egui::Rect)> {
        frame(ctx, s, vec![]);
        frame(ctx, s, vec![])
    }

    fn press(ctx: &egui::Context, s: &mut Shell, text: &str) {
        let at = shown(ctx, s).iter().find(|t| t.0 == text).unwrap_or_else(|| panic!("no {text}")).1.center();
        for events in fake::click(at) {
            frame(ctx, s, events);
        }
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cc-kicad-watch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_changed_file_shows_the_window_with_its_name() {
        let l = link();
        let (ctx, mut s) = open(l.clone());
        s.kicad_news(news(&l, &["Demo.kicad_pcb"], &[]));
        let text = shown(&ctx, &mut s);
        for want in ["KiCad Files Changed", "These files were changed by another program since this project was opened:", "Demo.kicad_pcb", "Reload", "Save a Copy", "Not Now"] {
            assert!(text.iter().any(|t| t.0 == want), "missing {want:?} in {text:?}");
        }
        assert!(!text.iter().any(|t| t.0.contains("loses")), "{text:?}");
    }

    #[test]
    fn an_unchanged_file_opens_no_window() {
        let l = link();
        let (ctx, mut s) = open(l.clone());
        s.kicad_news(news(&l, &[], &[]));
        let text = shown(&ctx, &mut s);
        assert!(!text.iter().any(|t| t.0 == "KiCad Files Changed"), "{text:?}");
    }

    #[test]
    fn not_now_hides_it_until_the_files_change_again() {
        let l = link();
        let (ctx, mut s) = open(l.clone());
        s.kicad_news(news(&l, &["Demo.kicad_pcb"], &[]));
        shown(&ctx, &mut s);
        press(&ctx, &mut s, "Not Now");
        let text = shown(&ctx, &mut s);
        assert!(!text.iter().any(|t| t.0 == "KiCad Files Changed"), "{text:?}");
        s.kicad_news(news(&l, &["Demo.kicad_pcb"], &[]));
        let text = shown(&ctx, &mut s);
        assert!(text.iter().any(|t| t.0 == "KiCad Files Changed"), "{text:?}");
    }

    #[test]
    fn our_own_changed_link_does_not_show_the_window() {
        let l = link();
        let mut now = l.clone();
        now.files.insert("Demo.kicad_pcb".into(), "saved here".into());
        let (ctx, mut s) = open(l.clone());
        s.session.project.kicad = Some(now);
        s.kicad_news(news(&l, &["Demo.kicad_pcb"], &[]));
        assert!(!s.kicad.due, "news from before our own save is left out");
        let text = shown(&ctx, &mut s);
        assert!(!text.iter().any(|t| t.0 == "KiCad Files Changed"), "{text:?}");
    }

    #[test]
    fn a_missing_file_has_no_reload_button() {
        let l = link();
        let (ctx, mut s) = open(l.clone());
        s.kicad_news(news(&l, &[], &["Demo.kicad_sch"]));
        let text = shown(&ctx, &mut s);
        for want in ["KiCad Files Changed", "These KiCad files are gone:", "Demo.kicad_sch", "Save a Copy", "Not Now"] {
            assert!(text.iter().any(|t| t.0 == want), "missing {want:?} in {text:?}");
        }
        assert!(!text.iter().any(|t| t.0 == "Reload"), "{text:?}");
    }

    #[test]
    fn a_dirty_project_is_warned_that_reload_loses_its_changes() {
        let l = link();
        let (ctx, mut s) = open(l.clone());
        s.session.dirty = true;
        s.kicad_news(news(&l, &["Demo.kicad_pcb"], &[]));
        let text = shown(&ctx, &mut s);
        assert!(text.iter().any(|t| t.0 == "Reload loses the changes you made here."), "{text:?}");
    }

    #[test]
    fn a_changed_settings_file_is_told_apart() {
        let dir = temp("settings");
        let pro = dir.join("Demo.kicad_pro");
        let l = KicadLink { path: pro, ..Default::default() };
        assert!(differences(&l).is_empty());
        let set = dir.join("Demo.ccset");
        std::fs::write(&set, "one\n").unwrap();
        assert_eq!(differences(&l).changed, vec!["Demo.ccset".to_string()]);
        let mut with = l.clone();
        with.settings = Some(fingerprint(&std::fs::read(&set).unwrap()));
        assert!(differences(&with).is_empty(), "as it was at import");
        std::fs::write(&set, "two\n").unwrap();
        assert_eq!(differences(&with).changed, vec!["Demo.ccset".to_string()]);
        std::fs::remove_file(&set).unwrap();
        assert_eq!(differences(&with).changed, vec!["Demo.ccset".to_string()]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn save_a_copy_keeps_working_on_the_imported_project() {
        let dir = temp("save-copy");
        let mut l = link();
        l.path = dir.join("Demo.kicad_pro");
        let (ctx, mut s) = open(l.clone());
        s.session.run("sch.sheet.add", serde_json::json!({"name": "Main"})).unwrap();
        s.kicad_news(news(&l, &["Demo.kicad_pcb"], &[]));
        let _ = super::super::dialog::take_log();
        press(&ctx, &mut s, "Save a Copy");
        let start = std::time::Instant::now();
        while s.job_running() {
            assert!(start.elapsed().as_secs() < 60, "the copy never finished");
            ctx.run_ui(egui::RawInput::default(), |ui| s.jobs_frame(ui.ctx())).textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(s.session.path.is_none(), "Save a Copy leaves the imported project open");
        let log = super::super::dialog::take_log();
        assert!(log.iter().any(|l| l.contains("Save a copy of the project")), "{log:?}");
        std::fs::remove_dir_all(&dir).ok();
    }
}
