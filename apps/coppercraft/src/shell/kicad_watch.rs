//! The KiCad files behind an imported design, while it is open: a thread looks at them now and
//! then, and a message says what changed and offers to import it again.

use super::jobs::{Job, Worker};
use coppercraft_model::KicadLink;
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
