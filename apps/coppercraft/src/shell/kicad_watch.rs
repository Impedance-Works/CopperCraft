//! The KiCad files behind an imported design, while it is open: a thread looks at them now and
//! then, and a message says what changed and offers to import it again.

use super::dialog::{Part, Popup, Size, button, main_button};
use super::jobs::{Job, Update, Worker};
use super::{Shell, recovery};
use coppercraft_model::KicadLink;
use coppercraft_model::altium_link::base_name;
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

fn watch(link: &KicadLink, worker: &Worker<News>) {
    let dir = link.path.parent().unwrap_or(Path::new(""));
    let files: Vec<PathBuf> = link.files.keys().map(|f| {
        let p = PathBuf::from(f);
        if p.is_absolute() { p } else { dir.join(f) }
    }).collect();
    let look = || -> Sign { files.iter().map(|f| std::fs::metadata(f).ok().and_then(|m| Some((m.modified().ok()?, m.len())))).collect() };
    let (mut read, mut last) = (None, None);
    for _ in 0u64.. {
        if worker.cancelled() {
            return;
        }
        let now = look();
        if read.as_ref() != Some(&now) && last.as_ref() == Some(&now) {
            let differs = link.differs(&link.path);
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
            Some(Act::SaveCopy) => drop(self.file_command("app.save_project_as")),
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
