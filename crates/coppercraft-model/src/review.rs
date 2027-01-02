//! Review comments and their markup, kept in `<project>.ccreview` beside the `.ccprj`: a header
//! line, then one line for each entry (a comment, a reply, a status step, a drawn shape). The file
//! only ever grows: an entry is added under a lock and no line is rewritten, so two programs with
//! the project open cannot lose each other's entries, and git can merge two copies by keeping the
//! lines of both (`merge=union`). The design's own files and exports know nothing of it.

use crate::Id;
use coppercraft_geom::Point;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::File;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

pub const EXT: &str = "ccreview";
pub const FORMAT: &str = "ccreview 1";

/// Where the comments of the project at `project` are.
pub fn path_of(project: &Path) -> PathBuf {
    project.with_extension(EXT)
}

/// What a comment is attached to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Anchor {
    /// On a board, else on a sheet.
    pub board: bool,
    /// The id and name of that board or sheet.
    pub doc: Id,
    pub doc_name: String,
    /// The spot, when the comment was made.
    pub at: Point,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object: Option<Target>,
}

/// The object under a comment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub id: Id,
    /// The pin or pad of a part, by number.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pin: String,
    /// `part`, `pin`, `pad`, `track`, `wire`...
    pub kind: String,
    /// What a person calls it: `R4`, `R4.1`, `track`.
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub net: String,
    /// What the spot is measured from, so that it follows the object: for a part the spot in the
    /// part's own frame, for another object the point the object was at.
    pub base: Point,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Markup {
    Pen { points: Vec<Point> },
    Arrow { a: Point, b: Point },
    Box { a: Point, b: Point },
    Cloud { a: Point, b: Point },
    Text { at: Point, text: String },
}

impl Markup {
    /// The same shape moved by `d`.
    pub fn moved(&self, d: Point) -> Markup {
        match self {
            Self::Pen { points } => Self::Pen { points: points.iter().map(|p| *p + d).collect() },
            Self::Arrow { a, b } => Self::Arrow { a: *a + d, b: *b + d },
            Self::Box { a, b } => Self::Box { a: *a + d, b: *b + d },
            Self::Cloud { a, b } => Self::Cloud { a: *a + d, b: *b + d },
            Self::Text { at, text } => Self::Text { at: *at + d, text: text.clone() },
        }
    }

    /// The lines to draw for it, for any view; none for text. `unit` is the height of review
    /// text there, which sizes the arrow head and the cloud's bumps.
    pub fn paths(&self, unit: i64) -> Vec<Vec<Point>> {
        match self {
            Self::Pen { points } => vec![points.clone()],
            Self::Arrow { a, b } => {
                let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
                let len = dx.hypot(dy).max(1.0);
                let head = (unit as f64).min(len / 2.0) / len;
                let wing = |side: f64| Point { x: b.x - ((dx - side * dy / 2.0) * head).round() as i64, y: b.y - ((dy + side * dx / 2.0) * head).round() as i64 };
                vec![vec![*a, *b], vec![wing(1.0), *b, wing(-1.0)]]
            }
            Self::Box { a, b } => vec![vec![*a, Point { x: b.x, y: a.y }, *b, Point { x: a.x, y: b.y }, *a]],
            Self::Cloud { a, b } => vec![cloud(*a, *b, unit)],
            Self::Text { .. } => vec![],
        }
    }

    /// The points that bound it.
    pub fn points(&self) -> Vec<Point> {
        match self {
            Self::Pen { points } => points.clone(),
            Self::Arrow { a, b } | Self::Box { a, b } | Self::Cloud { a, b } => vec![*a, *b],
            Self::Text { at, .. } => vec![*at],
        }
    }
}

/// A closed outline of outward bumps round the rectangle with corners `a` and `b`.
fn cloud(a: Point, b: Point, unit: i64) -> Vec<Point> {
    let (x0, x1, y0, y1) = (a.x.min(b.x), a.x.max(b.x), a.y.min(b.y), a.y.max(b.y));
    // Anticlockwise, so that outward is to the right of the way round.
    let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| (x as f64, y as f64));
    let mut out = vec![Point { x: x0, y: y0 }];
    for i in 0..4 {
        let (p, q) = (corners[i], corners[(i + 1) % 4]);
        let (dx, dy) = (q.0 - p.0, q.1 - p.1);
        let bumps = (dx.hypot(dy) / (unit.max(1) as f64 * 1.5)).ceil().clamp(1.0, 64.0);
        let (ex, ey) = (dx / bumps, dy / bumps);
        for n in 0..bumps as u32 {
            for step in 1..=8 {
                let t = std::f64::consts::PI * f64::from(step) / 8.0;
                let along = f64::from(n) + (1.0 - t.cos()) / 2.0;
                let bulge = t.sin() / 3.0;
                out.push(Point { x: (p.0 + ex * along + ey * bulge).round() as i64, y: (p.1 + ey * along - ex * bulge).round() as i64 });
            }
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Open,
    Accepted,
    Declined,
    Done,
    Closed,
}

impl Status {
    pub const ALL: [Status; 5] = [Self::Open, Self::Accepted, Self::Declined, Self::Done, Self::Closed];

    pub fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Accepted => "accepted",
            Self::Declined => "declined",
            Self::Done => "done",
            Self::Closed => "closed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    Comment { text: String, anchor: Anchor },
    Reply { text: String },
    Status { status: Status, #[serde(default, skip_serializing_if = "String::is_empty")] note: String },
    Markup { shape: Markup },
    Erase { markup: String },
    /// Where the spot was when the design was saved, shown if its object is deleted later.
    Moved { to: Point },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Unique, and in the order of time when sorted as text.
    pub id: String,
    pub at: String,
    pub by: String,
    /// The id of the comment it belongs to; empty for a comment itself.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comment: String,
    pub what: What,
}

impl Entry {
    pub fn new(by: &str, comment: &str, what: What) -> Entry {
        use std::hash::{BuildHasher as _, RandomState};
        use std::sync::atomic::{AtomicU16, Ordering};
        static SEQ: AtomicU16 = AtomicU16::new(0);
        let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let random = RandomState::new().hash_one(seq) as u32;
        let at = jiff::Timestamp::now().to_zoned_datetime(jiff::tz::TimeZone::system()).strftime("%Y-%m-%dT%H:%M:%S%:z").to_string();
        Entry { id: format!("{ms:012x}-{seq:04x}{random:08x}"), at, by: by.into(), comment: comment.into(), what }
    }
}

/// A reply or status step in a comment's thread.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub by: String,
    pub at: String,
    /// `None` for a reply.
    pub status: Option<Status>,
    pub text: String,
}

/// One comment with everything said and drawn on it.
#[derive(Debug, Clone, PartialEq)]
pub struct Comment {
    /// 1, 2, 3... in the order they were made.
    pub number: usize,
    pub id: String,
    pub by: String,
    pub at: String,
    pub text: String,
    pub anchor: Anchor,
    pub status: Status,
    pub thread: Vec<Step>,
    /// The shapes on it, each with its entry id.
    pub markup: Vec<(String, Markup)>,
    /// Where the spot was at the last save, when that is not `anchor.at`.
    pub last: Point,
}

/// The comments that `entries` add up to, oldest first. The latest status step wins.
pub fn comments(entries: &[Entry]) -> Vec<Comment> {
    let mut sorted: Vec<&Entry> = entries.iter().collect();
    sorted.sort_by(|a, b| a.id.cmp(&b.id));
    sorted.dedup_by(|a, b| a.id == b.id);
    let mut out: Vec<Comment> = sorted.iter().filter_map(|e| match &e.what {
        What::Comment { text, anchor } => Some(Comment { number: 0, id: e.id.clone(), by: e.by.clone(), at: e.at.clone(), text: text.clone(), anchor: anchor.clone(), status: Status::Open, thread: vec![], markup: vec![], last: anchor.at }),
        _ => None,
    }).collect();
    for (i, c) in out.iter_mut().enumerate() {
        c.number = i + 1;
    }
    let erased: HashSet<&str> = sorted.iter().filter_map(|e| match &e.what {
        What::Erase { markup } => Some(markup.as_str()),
        _ => None,
    }).collect();
    let index: std::collections::HashMap<String, usize> = out.iter().enumerate().map(|(i, c)| (c.id.clone(), i)).collect();
    for e in sorted {
        let Some(c) = index.get(&e.comment).map(|&i| &mut out[i]) else { continue };
        let step = |status, text: &str| Step { by: e.by.clone(), at: e.at.clone(), status, text: text.into() };
        match &e.what {
            What::Reply { text } => c.thread.push(step(None, text)),
            What::Status { status, note } => {
                c.status = *status;
                c.thread.push(step(Some(*status), note));
            }
            What::Markup { shape } if !erased.contains(e.id.as_str()) => c.markup.push((e.id.clone(), shape.clone())),
            What::Moved { to } => c.last = *to,
            _ => {}
        }
    }
    out
}

/// What a review file holds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Loaded {
    pub entries: Vec<Entry>,
    /// Lines that could not be read: half written, a merge conflict's markers, or from a newer
    /// CopperCraft. They stay in the file.
    pub unreadable: usize,
}

#[derive(Serialize, Deserialize)]
struct Header {
    format: String,
}

fn invalid(m: String) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, m)
}

fn parse(text: &str) -> std::io::Result<Loaded> {
    let mut out = Loaded::default();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Ok(e) = serde_json::from_str::<Entry>(line) {
            out.entries.push(e);
        } else if let Ok(h) = serde_json::from_str::<Header>(line) {
            if h.format != FORMAT {
                return Err(invalid(format!("the comments are in the format \"{}\", from a newer CopperCraft; update CopperCraft", h.format)));
            }
        } else {
            out.unreadable += 1;
        }
    }
    Ok(out)
}

fn read_all(file: &mut File) -> std::io::Result<String> {
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// The whole file at `path`, under a shared lock, or `None` when there is none.
fn read_file(path: &Path) -> std::io::Result<Option<String>> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    file.lock_shared()?;
    Ok(Some(read_all(&mut file)?))
}

/// The comments file of the project at `project`: empty when there is none.
pub fn load(project: &Path) -> std::io::Result<Loaded> {
    match read_file(&path_of(project))? {
        Some(text) => parse(&text),
        None => Ok(Loaded::default()),
    }
}

/// Write `lines` after `have`, adding the header to an empty file.
fn append(file: &mut File, have: &str, lines: Vec<String>) -> std::io::Result<()> {
    let mut out = String::new();
    if have.is_empty() {
        out = format!("{{\"format\":\"{FORMAT}\"}}\n");
    } else if !have.ends_with('\n') {
        out.push('\n');
    }
    for l in lines {
        out.push_str(&l);
        out.push('\n');
    }
    file.write_all(out.as_bytes())?;
    file.sync_data()
}

/// Add lines to the end of the file, choosing them while it is locked so that no other program's
/// entry can come in between. Nothing is written when `choose` gives none or refuses, and a
/// missing file is not created until there is a line to put in it.
fn add_lines<E: From<std::io::Error>>(project: &Path, choose: impl FnOnce(&str) -> Result<Vec<String>, E>) -> Result<(), E> {
    let path = path_of(project);
    let mut file = match File::options().read(true).append(true).open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // There is nothing to read: choose before making the file so a refusal leaves none.
            let lines = choose("")?;
            if lines.is_empty() {
                return Ok(());
            }
            let mut file = File::options().read(true).append(true).create(true).open(&path)?;
            file.lock()?;
            let have = read_all(&mut file)?;
            return append(&mut file, &have, lines).map_err(E::from);
        }
        Err(e) => return Err(e.into()),
    };
    file.lock()?;
    let have = read_all(&mut file)?;
    let lines = choose(&have)?;
    if lines.is_empty() {
        return Ok(());
    }
    append(&mut file, &have, lines).map_err(E::from)
}

/// How far ahead of this clock an entry's time may be and still be followed.
const FOLLOWED_AHEAD_MS: u64 = 24 * 60 * 60 * 1000;

/// The milliseconds an entry id starts with.
fn ms_of(id: &str) -> Option<u64> {
    u64::from_str_radix(id.get(..12)?, 16).ok()
}

/// Entries take effect in the order of their ids, which start with the writer's clock. So that a
/// step made after reading the file also sorts after it, each new id is moved past the latest one
/// there (`at` keeps the real time). An id more than a day ahead of this clock is not followed, or
/// one computer set to 2099 would carry every later id with it: its status steps then stay in
/// effect over later ones until this time catches up.
fn after(have: &[Entry], new: &mut [Entry]) {
    let Some(now) = new.first().and_then(|e| ms_of(&e.id)) else { return };
    let mut next = have.iter().filter_map(|e| ms_of(&e.id)).filter(|&ms| ms <= now + FOLLOWED_AHEAD_MS).max().map_or(0, |ms| ms + 1);
    let mut renamed = std::collections::HashMap::new();
    for e in new {
        // A comment drawn on in the same step is referred to by the id it had.
        if let Some(id) = renamed.get(&e.comment) {
            e.comment = String::clone(id);
        }
        let Some(ms) = ms_of(&e.id) else { continue };
        if ms < next {
            let id = format!("{next:012x}{}", &e.id[12..]);
            renamed.insert(std::mem::replace(&mut e.id, id.clone()), id);
        }
        next = ms.max(next) + 1;
    }
}

/// Add the entries that `choose` makes from what the file already holds.
pub fn update<E: From<std::io::Error>>(project: &Path, choose: impl FnOnce(&Loaded) -> Result<Vec<Entry>, E>) -> Result<Vec<Entry>, E> {
    let mut added = vec![];
    add_lines(project, |have| {
        let file = parse(have)?;
        added = choose(&file)?;
        after(&file.entries, &mut added);
        added.iter().map(|e| serde_json::to_string(e).map_err(|e| E::from(invalid(e.to_string())))).collect()
    })?;
    Ok(added)
}

/// A project saved to a new place takes its comments along: every line of the old file that the
/// new one lacks is added to it.
pub fn carry(from: &Path, to: &Path) -> std::io::Result<()> {
    let (from_path, to_path) = (path_of(from), path_of(to));
    if from_path == to_path {
        return Ok(());
    }
    let Some(old) = read_file(&from_path)? else { return Ok(()) };
    if std::fs::canonicalize(&from_path).ok().is_some_and(|a| std::fs::canonicalize(&to_path).ok() == Some(a)) {
        return Ok(());
    }
    add_lines(to, |have| {
        let seen: HashSet<&str> = have.lines().collect();
        Ok::<_, std::io::Error>(old.lines().filter(|l| !seen.contains(l) && serde_json::from_str::<Header>(l).is_err()).map(str::to_string).collect())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_geom::pt;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn dir(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("coppercraft-comments-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    fn comment(text: &str) -> Entry {
        let anchor = Anchor { board: true, doc: Id(1), doc_name: "Main".into(), at: pt(1, 2), object: None };
        Entry::new("Reviewer", "", What::Comment { text: text.into(), anchor })
    }

    fn add(project: &Path, e: Entry) {
        update(project, |_| Ok::<_, std::io::Error>(vec![e])).unwrap();
    }

    #[test]
    fn entries_add_up_to_threads() {
        let (c, d) = (comment("one"), comment("two"));
        let reply = Entry::new("Agent", &c.id, What::Reply { text: "ok".into() });
        let accept = Entry::new("Agent", &c.id, What::Status { status: Status::Accepted, note: String::new() });
        let shape = Entry::new("Reviewer", &d.id, What::Markup { shape: Markup::Arrow { a: pt(0, 0), b: pt(5, 5) } });
        let erase = Entry::new("Reviewer", &d.id, What::Erase { markup: shape.id.clone() });
        // Any order in the file, a line twice (a git merge can do both): the same comments.
        let all = [erase, accept.clone(), shape, reply, d, c.clone(), accept, c];
        let got = comments(&all);
        assert_eq!(got.iter().map(|c| (c.number, c.text.as_str(), c.status)).collect::<Vec<_>>(), [(1, "one", Status::Accepted), (2, "two", Status::Open)]);
        assert_eq!(got[0].thread.iter().map(|s| (s.status, s.text.as_str())).collect::<Vec<_>>(), [(None, "ok"), (Some(Status::Accepted), "")]);
        assert!(got[1].markup.is_empty());
    }

    #[test]
    fn a_refused_or_empty_change_leaves_no_file() {
        let d = dir("none");
        let project = d.0.join("Demo.ccprj");
        assert!(update(&project, |_| Err::<Vec<Entry>, std::io::Error>(std::io::Error::other("refused"))).is_err());
        assert!(!path_of(&project).exists());
        update(&project, |_| Ok::<_, std::io::Error>(vec![])).unwrap();
        assert!(!path_of(&project).exists());
    }

    #[test]
    fn lines_are_only_added_and_a_broken_one_is_kept() {
        let d = dir("add");
        let project = d.0.join("Demo.ccprj");
        assert_eq!(load(&project).unwrap(), Loaded::default());
        add(&project, comment("one"));
        let first = std::fs::read_to_string(path_of(&project)).unwrap();
        assert!(first.starts_with("{\"format\":\"ccreview 1\"}\n"), "{first}");
        // A half-written line from a program that was stopped, then another entry.
        std::fs::write(path_of(&project), format!("{first}<<<<<<< HEAD\n{{\"id\":\"half")).unwrap();
        add(&project, comment("two"));
        let text = std::fs::read_to_string(path_of(&project)).unwrap();
        assert!(text.starts_with(&first) && text.ends_with('\n'), "{text}");
        let got = load(&project).unwrap();
        assert_eq!((comments(&got.entries).len(), got.unreadable), (2, 2));
    }

    #[test]
    fn a_cloud_closes_round_its_box_and_an_arrow_points_at_its_end() {
        let at = |x, y| Point { x, y };
        let cloud = &Markup::Cloud { a: at(100, 60), b: at(0, 0) }.paths(10)[0];
        assert_eq!(cloud.first(), cloud.last());
        assert!(cloud.iter().any(|p| p.x < 0) && cloud.iter().any(|p| p.x > 100) && cloud.iter().any(|p| p.y < 0) && cloud.iter().any(|p| p.y > 60));
        let arrow = Markup::Arrow { a: at(0, 0), b: at(100, 0) }.paths(10);
        assert_eq!(arrow[1], [at(90, -5), at(100, 0), at(90, 5)]);
    }

    #[test]
    fn a_newer_format_is_not_written_into() {
        let d = dir("newer");
        let project = d.0.join("Demo.ccprj");
        std::fs::write(path_of(&project), "{\"format\":\"ccreview 2\"}\n").unwrap();
        assert!(load(&project).unwrap_err().to_string().contains("newer"));
        assert!(update(&project, |_| Ok::<_, std::io::Error>(vec![comment("x")])).is_err());
        assert_eq!(std::fs::read_to_string(path_of(&project)).unwrap(), "{\"format\":\"ccreview 2\"}\n");
    }

    #[test]
    fn writers_at_the_same_time_lose_nothing() {
        let d = dir("race");
        let project = d.0.join("Demo.ccprj");
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| (0..25).for_each(|i| add(&project, comment(&i.to_string()))));
            }
        });
        let got = load(&project).unwrap();
        assert_eq!((got.entries.len(), got.unreadable), (200, 0));
        assert_eq!(std::fs::read_to_string(path_of(&project)).unwrap().lines().count(), 201);
    }

    #[test]
    fn a_later_step_wins_over_one_from_a_clock_that_is_ahead() {
        let d = dir("clock");
        let project = d.0.join("Demo.ccprj");
        let ahead = |mut e: Entry, ms: u64| {
            e.id = format!("{:012x}{}", ms_of(&e.id).unwrap() + ms, &e.id[12..]);
            e
        };
        let step = |c: &str, status| Entry::new("Reviewer", c, What::Status { status, note: String::new() });
        let c = comment("one");
        add(&project, c.clone());
        add(&project, ahead(step(&c.id, Status::Done), 2 * 60 * 1000));
        add(&project, step(&c.id, Status::Open));
        let now = |project: &Path| comments(&load(project).unwrap().entries)[0].status;
        assert_eq!(now(&project), Status::Open);
        // A comment drawn on in one step keeps its shape when its id is moved on.
        let two = comment("two");
        let shape = Entry::new("Reviewer", &two.id, What::Markup { shape: Markup::Arrow { a: pt(0, 0), b: pt(5, 5) } });
        update(&project, |_| Ok::<_, std::io::Error>(vec![two, shape])).unwrap();
        assert_eq!(comments(&load(&project).unwrap().entries)[1].markup.len(), 1);
        // Years ahead is not followed.
        add(&project, ahead(step(&c.id, Status::Closed), 70 * 365 * 24 * 60 * 60 * 1000));
        let added = update(&project, |_| Ok::<_, std::io::Error>(vec![step(&c.id, Status::Open)])).unwrap();
        assert!(ms_of(&added[0].id).unwrap() < ms_of(&comment("now").id).unwrap() + FOLLOWED_AHEAD_MS);
        assert_eq!(now(&project), Status::Closed);
    }

    #[test]
    fn a_last_line_cut_off_inside_a_letter_does_not_keep_the_comments_from_coming_along() {
        let d = dir("carry-cut");
        let (a, b) = (d.0.join("A.ccprj"), d.0.join("B.ccprj"));
        add(&a, comment("one"));
        let mut bytes = std::fs::read(path_of(&a)).unwrap();
        // A stopped write in the middle of a comment and of its last character.
        bytes.extend_from_slice(b"{\"id\":\"\xe2\x82");
        std::fs::write(path_of(&a), &bytes).unwrap();
        carry(&a, &b).unwrap();
        let got = load(&b).unwrap();
        assert_eq!((got.entries.len(), got.unreadable), (1, 1));
    }

    #[test]
    fn a_new_place_takes_the_comments_along_once() {
        let d = dir("carry");
        let (a, b) = (d.0.join("A.ccprj"), d.0.join("B.ccprj"));
        carry(&a, &b).unwrap();
        assert!(!path_of(&b).exists());
        add(&a, comment("one"));
        add(&b, comment("two"));
        carry(&a, &b).unwrap();
        carry(&a, &b).unwrap();
        carry(&a, &a).unwrap();
        assert_eq!(load(&b).unwrap().entries.len(), 2);
        assert_eq!(load(&a).unwrap().entries.len(), 1);
    }
}
