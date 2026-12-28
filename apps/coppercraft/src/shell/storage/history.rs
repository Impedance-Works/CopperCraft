//! What History lists: the project's revisions, change orders and releases in one
//! history. Git is read off the window's thread, as for the marks in Projects: when files are
//! saved, on coming back to the window, and now and then while a panel that shows it is open.

use crate::shell::jobs::Job;
use coppercraft_engine::commands::vcs::{Release, releases};
use coppercraft_model::change_order::ChangeOrder;
use coppercraft_vcs::{Commit, FileChange};
use jiff::civil::Date;
use jiff::{Timestamp, tz::TimeZone};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Git is read again when what is shown is older than this.
const OLD: Duration = Duration::from_secs(30);
/// The most revisions listed.
const LIMIT: usize = 500;

/// The project's repository as it was last read.
#[derive(Clone, Default, PartialEq)]
pub struct History {
    pub branch: String,
    /// The files that differ from the last revision.
    pub changes: Vec<FileChange>,
    /// Newest first.
    pub commits: Vec<Commit>,
    pub releases: Vec<Release>,
    pub remote: Option<String>,
}

type Read = Result<Arc<History>, String>;

/// Reads the history of one project and keeps it.
#[derive(Default)]
pub struct Reader {
    /// The project's path it is for.
    file: Option<PathBuf>,
    /// Nothing until the first read is over, then the history or why there is none.
    pub now: Option<Read>,
    /// Goes up each time `now` changes.
    pub revision: u64,
    job: Option<Job<Read>>,
    stale: bool,
    saves: u64,
    focused: bool,
    read: Option<Instant>,
}

impl Reader {
    /// Something here may have changed git: read it again.
    pub fn changed(&mut self) {
        self.stale = true;
    }

    #[cfg(test)]
    pub fn reading(&self) -> bool {
        self.job.is_some() || self.stale
    }

    pub fn get(&self) -> Option<&Arc<History>> {
        self.now.as_ref()?.as_ref().ok()
    }

    /// Each frame a panel that shows it is drawn: take what was read, and read again when it may
    /// have changed. `saves` counts the project's saves.
    pub fn poll(&mut self, ctx: &egui::Context, file: Option<&Path>, saves: u64) {
        if self.file.as_deref() != file {
            *self = Reader { file: file.map(Path::to_path_buf), stale: file.is_some(), revision: self.revision + 1, ..Reader::default() };
        }
        if let Some(done) = self.job.as_mut().and_then(Job::poll_done) {
            (self.job, self.read) = (None, Some(Instant::now()));
            let now = Some(done.and_then(|r| r));
            if self.now != now {
                self.now = now;
                self.revision += 1;
            }
        }
        let Some(file) = &self.file else { return };
        let focused = ctx.input(|i| i.focused);
        self.stale |= saves != self.saves || (focused && !self.focused) || self.read.is_some_and(|at| at.elapsed() > OLD);
        (self.saves, self.focused) = (saves, focused);
        if self.stale && self.job.is_none() {
            let (file, before) = (file.clone(), self.get().cloned());
            (self.stale, self.read) = (false, None);
            self.job = Some(Job::start("Reading the project's history", ctx, move |_| read(&file, before.as_deref())));
        }
    }
}

/// `before` is what was read last: listing what each revision changed takes time, and is not done
/// again while the newest is the same.
fn read(path: &Path, before: Option<&History>) -> Read {
    let file = coppercraft_model::file::locate(path).map_err(|e| e.to_string())?;
    let repo = coppercraft_vcs::open(&file).map_err(|e| e.to_string())?;
    let newest = repo.log(1).map_err(|e| e.to_string())?;
    let commits = match before {
        Some(b) if b.commits.first() == newest.first() => b.commits.clone(),
        _ => repo.log(LIMIT).map_err(|e| e.to_string())?,
    };
    Ok(Arc::new(History {
        branch: repo.branch().unwrap_or_default(),
        changes: repo.status().map_err(|e| e.to_string())?,
        commits,
        releases: releases(&repo, &file).map_err(|e| e.to_string())?,
        remote: repo.remote_url(),
    }))
}

/// The history by kind, with All first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    All,
    Revision,
    Order,
    Release,
}

/// One line of the history, and what picks it: a revision's id, a change order's, a release's tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    Revision(String),
    Order(u64),
    Release(String),
}

impl Pick {
    pub fn kind(&self) -> Kind {
        match self {
            Pick::Revision(_) => Kind::Revision,
            Pick::Order(_) => Kind::Order,
            Pick::Release(_) => Kind::Release,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Row {
    pub pick: Pick,
    pub what: String,
    pub size: String,
    pub who: String,
    pub when: String,
    pub id: String,
    /// A change order that was undone.
    pub undone: bool,
    time: i64,
}

/// "3 files", "1 file".
pub fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

pub fn today() -> Date {
    Timestamp::now().to_zoned_datetime(TimeZone::system()).date()
}

/// When something was, as a table has it: "Today 7:45", "Yesterday 16:20", "3 May 14:05".
pub fn when(seconds: i64, today: Date) -> String {
    let Ok(at) = Timestamp::from_second(seconds) else { return String::new() };
    let at = at.to_zoned_datetime(TimeZone::system());
    let day = at.date();
    if day == today {
        at.strftime("Today %-H:%M").to_string()
    } else if today.yesterday().is_ok_and(|y| y == day) {
        at.strftime("Yesterday %-H:%M").to_string()
    } else if day.year() == today.year() {
        at.strftime("%-d %b %-H:%M").to_string()
    } else {
        at.strftime("%-d %b %Y").to_string()
    }
}

/// [`when`] inside a sentence: "today 7:45".
pub fn when_in(seconds: i64, today: Date) -> String {
    let text = when(seconds, today);
    if text.starts_with(['T', 'Y']) { text.to_lowercase() } else { text }
}

/// The seconds of a date such as `2026-12-19T14:03:00+09:00`.
pub fn seconds(date: &str) -> i64 {
    date.parse::<Timestamp>().map_or(0, |t| t.as_second())
}

/// Every line, newest first. A release stands for the revision that holds its outputs.
pub fn rows(history: Option<&History>, orders: &[ChangeOrder], today: Date) -> Vec<Row> {
    let mut out: Vec<Row> = orders
        .iter()
        .enumerate()
        .rev()
        .map(|(i, o)| Row {
            pick: Pick::Order(o.id),
            what: o.title(),
            size: if o.undone { "Undone".into() } else { count(o.changes.len(), "change") },
            who: o.by.clone(),
            when: when(o.time(), today),
            id: format!("#{}", i + 1),
            undone: o.undone,
            time: o.time(),
        })
        .collect();
    if let Some(h) = history {
        out.extend(h.releases.iter().map(|r| {
            let (time, notes) = (seconds(&r.date), r.notes.lines().next().unwrap_or_default());
            let what = if notes.is_empty() { r.name.clone() } else { format!("{}, {notes}", r.name) };
            Row { pick: Pick::Release(r.tag.clone()), what, size: "Fab files".into(), who: r.author.clone(), when: when(time, today), id: r.name.clone(), undone: false, time }
        }));
        out.extend(h.commits.iter().filter(|c| !h.releases.iter().any(|r| r.id == c.id)).map(|c| Row {
            pick: Pick::Revision(c.id.clone()),
            what: c.message.lines().next().unwrap_or_default().to_string(),
            size: count(c.files.len(), "file"),
            who: c.author.clone(),
            when: when(c.time, today),
            id: c.short.clone(),
            undone: false,
            time: c.time,
        }));
    }
    // A change order of the same second as a revision was saved in it. Two of one second stay in
    // the order they were made, the later first.
    out.sort_by_key(|r| (std::cmp::Reverse(r.time), r.pick.kind() == Kind::Order));
    out
}

/// Whether a line is of `kind` and has every word of `find`.
pub fn shown(r: &Row, kind: Kind, find: &str) -> bool {
    let has = || {
        let text = [&r.what, &r.who, &r.when, &r.id, &r.size].map(|s| s.to_lowercase()).join(" ");
        find.to_lowercase().split_whitespace().all(|w| text.contains(w))
    };
    (kind == Kind::All || r.pick.kind() == kind) && (find.is_empty() || has())
}
