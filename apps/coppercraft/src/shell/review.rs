//! Review comments in the app: reading the project's file when it changes on disk, what a
//! right-click attaches a comment to, and what is open. The pins and drawings on the canvas are
//! in `review/canvas.rs`, the drawing tools in `review/draw.rs`, the popup in `review/popup.rs` and
//! the panel in `review/panel.rs`.
//! Every change is a `review.*` command.

mod canvas;
mod draw;
mod panel;
mod popup;

use super::{Shell, prefs};
use coppercraft_engine::commands::review::{Nets, Shown, called, shape_json, shown};
use coppercraft_engine::{Sel, Session};
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::review::{self, Comment, Markup, Status};
use coppercraft_model::{pcb, sch};
use egui::Color32;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

/// The colour of each status: its pin, dot and chip.
fn colour(status: Status) -> Color32 {
    let hex = match status {
        Status::Open => coppercraft_render::REVIEW_COLOR,
        Status::Accepted => 0x2f7de1,
        Status::Done => 0x2e9e5b,
        Status::Declined => 0xd64545,
        Status::Closed => 0x7a8191,
    };
    crate::view::rgb(hex)
}

fn title(status: Status) -> &'static str {
    match status {
        Status::Open => "Open",
        Status::Accepted => "Accepted",
        Status::Declined => "Declined",
        Status::Done => "Done",
        Status::Closed => "Closed",
    }
}

/// A comment ready to draw and list.
struct Item {
    shown: Shown,
    /// What it is about, as a person says it: `R4`, `net RESET_N`, `deleted object`, `spot`.
    about: String,
}

impl Item {
    /// `R4 on USB Hub`.
    fn place(&self) -> String {
        let a = &self.shown.comment.anchor;
        format!("{} on {}", self.about, a.doc_name)
    }
}

/// What to call what `s` is about.
fn about(s: &Shown, called: Option<(String, String)>) -> String {
    if s.spot.deleted {
        return "deleted object".into();
    }
    match called {
        // A track or wire is known by its net.
        Some((label, net)) if !net.is_empty() && matches!(label.as_str(), "track" | "arc" | "via" | "wire" | "net label" | "power port" | "port" | "pour") => format!("{label} on {net}"),
        Some((label, _)) => label,
        None => "spot".into(),
    }
}

/// What the popup shows.
enum Open {
    /// A comment being written: its `review.add` parameters, less the text, and where it is.
    New { params: Value, place: String, board: bool, doc: usize, at: Point, shapes: Vec<Markup> },
    /// A comment, by id.
    Thread { id: String, declining: bool },
}

/// The last right-click on a sheet or board.
struct RightClick {
    target: Option<Sel>,
    at: Point,
    tol: Coord,
}

/// What the list was made from: the design's edits and replacements, and the file's changes.
type Made = (u64, u64, u64);

pub struct State {
    comments: Comments,
    items: Rc<Vec<Item>>,
    made: Option<Made>,
    open: Option<Open>,
    pencil: Option<draw::Pencil>,
    /// The text being typed in the popup.
    draft: String,
    /// Counts popups opened, so each starts beside its own pin.
    popups: u64,
    /// Where the open popup's pin was drawn this frame, and the canvas it is in.
    beside: Option<(egui::Rect, egui::Rect)>,
    /// The pins drawn last frame, for the click.
    pins: Vec<(String, egui::Rect)>,
    /// Which statuses the panel lists, in [`Status::ALL`] order.
    filter: [bool; 5],
    click: Option<RightClick>,
    /// The name field while it is typed in.
    name: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            comments: Default::default(),
            items: Default::default(),
            made: None,
            open: None,
            pencil: None,
            draft: String::new(),
            popups: 0,
            beside: None,
            pins: vec![],
            filter: Status::ALL.map(|s| s != Status::Closed),
            click: None,
            name: None,
        }
    }
}

impl State {
    pub(super) fn right_clicked(&mut self, target: Option<Sel>, at: Point, tol: Coord) {
        self.click = Some(RightClick { target, at, tol });
    }

    /// Close the popup and put the pencil down.
    fn close(&mut self) {
        (self.open, self.pencil) = (None, None);
    }

    /// Done with drawing: a popup comes back, without the text left half typed.
    fn put_down(&mut self) {
        self.pencil = None;
    }

    /// Esc: drop the shape or text in hand, then the pencil, then the popup. True when there
    /// was one.
    pub(super) fn escape(&mut self) -> bool {
        match &mut self.pencil {
            Some(p) if p.text.is_some() || !p.stroke.is_empty() => (p.text, p.stroke) = (None, vec![]),
            Some(_) => self.put_down(),
            None => return self.open.take().is_some(),
        }
        true
    }

    fn show(&mut self, open: Open) {
        self.open = Some(open);
        self.pencil = None;
        self.draft.clear();
        self.popups += 1;
    }

    fn open_thread(&mut self, id: &str) {
        if !matches!(&self.open, Some(Open::Thread { id: now, .. }) if now == id) {
            self.show(Open::Thread { id: id.into(), declining: false });
        }
    }

    fn item(&self, id: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.shown.comment.id == id)
    }
}

impl Shell {
    /// Read the comments again when the file or the design has changed.
    pub(super) fn review_frame(&mut self, ctx: &egui::Context) {
        self.review.beside = None;
        // A file that cannot be read keeps the last list; review.list says what is wrong with it.
        let _ = self.review.comments.refresh(self.session.path.as_deref(), Instant::now());
        let made = (self.session.edits, self.session.project_replacement(), self.review.comments.version);
        if self.review.made != Some(made) {
            if self.review.made.is_some_and(|m| m.1 != made.1) {
                self.review.close();
            }
            let (project, nets) = (&self.session.project, Nets::new());
            let items = self.review.comments.list.iter().map(|c| {
                let shown = shown(project, c.clone());
                let about = about(&shown, called(project, &nets, &shown));
                Item { shown, about }
            });
            self.review.items = Rc::new(items.collect());
            self.review.made = Some(made);
        }
        // Another program may write a comment while the window is idle.
        if self.session.path.is_some() {
            ctx.request_repaint_after(LOOK_EVERY);
        }
    }

    /// Add Comment, on what was right-clicked.
    pub(super) fn review_new(&mut self) {
        let Some(click) = self.review.click.take() else { return };
        let (board, doc) = match (self.board_index(), self.sheet_index()) {
            (Some(b), _) => (true, b),
            (_, Some(s)) => (false, s),
            _ => return,
        };
        let params = add_params(&self.session, board, doc, click.target, click.at, click.tol);
        let project = &self.session.project;
        let name = if board { project.boards.get(doc).map(|b| b.name.clone()) } else { project.sheets.get(doc).map(|s| s.name.clone()) };
        let on = params["pin"].as_str().map(str::to_string).or_else(|| {
            let id = params["object"].as_u64()?;
            let part = if board {
                project.boards.get(doc)?.components.iter().find(|c| c.id.0 == id).map(|c| c.designator.clone())
            } else {
                project.sheets.get(doc)?.items.iter().find_map(|i| match &i.kind {
                    sch::Kind::Component(c) if i.id.0 == id => Some(c.designator.clone()),
                    _ => None,
                })
            };
            Some(part.unwrap_or_else(|| "object".into()))
        });
        let place = format!("{} on {}", on.unwrap_or_else(|| "spot".into()), name.unwrap_or_default());
        self.review.show(Open::New { params, place, board, doc, at: click.at, shapes: vec![] });
    }

    /// Run a `review.*` command and read the file again. True when it worked; when it did not,
    /// Messages says why and what was typed stays.
    fn review_run(&mut self, command: &str, mut params: Value) -> bool {
        params["author"] = json!(prefs::get().review_name);
        let done = self.engine(command, params).is_some();
        if done {
            self.review.comments.looked = None;
            self.review.made = None;
        }
        done
    }
}

/// How often the file is looked at.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// The project's comments as last read. Where they are now is worked out from the design
/// (`coppercraft_engine::commands::review::shown`), so pins follow what moves.
#[derive(Default)]
pub struct Comments {
    pub list: Vec<Comment>,
    pub unreadable: usize,
    /// Counts changes to the list.
    version: u64,
    seen: Option<(PathBuf, Option<(SystemTime, u64)>)>,
    looked: Option<Instant>,
}

impl Comments {
    /// Read the file again if another program, or a command here, has written to it. True when
    /// the list changed. A file that cannot be read keeps the last list and is tried again.
    pub fn refresh(&mut self, project: Option<&std::path::Path>, now: Instant) -> std::io::Result<bool> {
        let Some(project) = project else {
            self.looked = None;
            self.seen = None;
            let had = !std::mem::take(&mut self.list).is_empty();
            self.version += u64::from(had);
            return Ok(had);
        };
        let same = self.seen.as_ref().is_some_and(|(p, _)| p == project);
        if same && self.looked.is_some_and(|t| now.duration_since(t) < LOOK_EVERY) {
            return Ok(false);
        }
        self.looked = Some(now);
        let stamp = std::fs::metadata(review::path_of(project)).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
        let seen = (project.to_path_buf(), stamp);
        if self.seen.as_ref() == Some(&seen) {
            return Ok(false);
        }
        let file = review::load(project)?;
        let list = review::comments(&file.entries);
        let changed = list != self.list;
        (self.list, self.unreadable, self.seen) = (list, file.unreadable, Some(seen));
        self.version += u64::from(changed);
        Ok(changed)
    }
}

/// The `review.add` parameters, without the text, for a right-click at `at` on sheet or board
/// `index` with `target` under the pointer; a pad, or a pin end within `tol`, is taken as the pin.
pub fn add_params(session: &Session, board: bool, index: usize, target: Option<Sel>, at: Point, tol: Coord) -> Value {
    let mut params = json!({"at": [at.x, at.y]});
    params[if board { "board" } else { "sheet" }] = json!(index);
    match target {
        Some(Sel::Sheet { sheet, id }) => {
            let item = session.project.sheets.get(sheet).and_then(|s| s.items.iter().find(|i| i.id.0 == id));
            let pin = item.and_then(|i| match &i.kind {
                sch::Kind::Component(c) => c
                    .symbol
                    .pins
                    .iter()
                    .filter(|q| q.part == 0 || q.part == c.part)
                    .map(|q| (c.placement.apply(q.hot()).distance(at), q))
                    .filter(|(d, _)| *d <= tol as f64)
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(_, q)| format!("{}.{}", c.designator, q.number)),
                _ => None,
            });
            match pin {
                Some(pin) => params["pin"] = json!(pin),
                None => params["object"] = json!(id),
            }
        }
        Some(Sel::Board { id, .. }) => params["object"] = json!(id),
        Some(Sel::Part { board, id, item }) => {
            let component = session.project.boards.get(board).and_then(|b| b.components.iter().find(|c| c.id.0 == id));
            let pad = component.and_then(|c| {
                c.footprint.items.iter().find_map(|i| match &i.kind {
                    pcb::Kind::Pad(p) if i.id.0 == item => Some(format!("{}.{}", c.designator, p.name)),
                    _ => None,
                })
            });
            match pad {
                Some(pin) => params["pin"] = json!(pin),
                None => params["object"] = json!(id),
            }
        }
        None => {}
    }
    params
}

#[cfg(test)]
mod tests {
    use super::*;
    fn saved(name: &str) -> (Session, PathBuf) {
        let dir = std::env::temp_dir().join(format!("coppercraft-comments-app-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = coppercraft_engine::session();
        s.run_script(&serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap()).unwrap();
        s.run("project.save", json!({"path": dir.join("led.ccprj")})).unwrap();
        (s, dir)
    }

    fn add(s: &mut Session, mut params: Value) -> Value {
        params["text"] = json!("look");
        s.run("review.add", params).unwrap()
    }

    #[test]
    fn a_right_click_attaches_to_the_pad_pin_or_part_under_it() {
        let (mut s, dir) = saved("click");
        let b = &s.project.boards[0];
        let c = b.components.iter().find(|c| c.designator == "R1").unwrap();
        let (id, at) = (c.id.0, c.placement.at);
        let pad = c.footprint.items.iter().find_map(|i| match &i.kind {
            pcb::Kind::Pad(p) if p.name == "1" => Some((i.id.0, c.placement.apply(p.at))),
            _ => None,
        });
        let (item, pad_at) = pad.unwrap();
        let on_pad = add_params(&s, true, 0, Some(Sel::Part { board: 0, id, item }), pad_at, 0);
        assert_eq!(on_pad["pin"], "R1.1");
        assert_eq!(add(&mut s, on_pad)["object"]["label"], "R1.1");
        let on_part = add_params(&s, true, 0, Some(Sel::Board { board: 0, id }), at, 0);
        assert_eq!(add(&mut s, on_part)["object"]["label"], "R1");
        let (id, at, hot) = s.project.sheets[0].items.iter().find_map(|i| match &i.kind {
            sch::Kind::Component(c) if c.designator == "R1" => Some((i.id.0, c.placement.at, c.placement.apply(c.symbol.pins[0].hot()))),
            _ => None,
        }).unwrap();
        let on_pin = add_params(&s, false, 0, Some(Sel::Sheet { sheet: 0, id }), hot, 1000);
        assert_eq!(add(&mut s, on_pin)["object"]["kind"], "pin");
        let on_body = add_params(&s, false, 0, Some(Sel::Sheet { sheet: 0, id }), at, 1000);
        assert_eq!(add(&mut s, on_body)["object"]["label"], "R1");
        let spot = add_params(&s, true, 0, None, pt(1_000_000, 2_000_000), 0);
        assert_eq!(add(&mut s, spot)["position"], json!([1_000_000, 2_000_000]));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn another_programs_comments_appear_and_pins_follow_the_part() {
        let (mut s, dir) = saved("disk");
        let start = Instant::now();
        let later = |n: u32| start + LOOK_EVERY * n;
        let mut comments = Comments::default();
        assert!(!comments.refresh(s.path.as_deref(), start).unwrap());
        let mut agent = coppercraft_engine::session();
        agent.run("project.open", json!({"path": dir.join("led.ccprj")})).unwrap();
        add(&mut agent, json!({"board": 0, "part": "R1"}));
        assert!(!comments.refresh(s.path.as_deref(), start).unwrap(), "not looked at again at once");
        assert!(comments.refresh(s.path.as_deref(), later(1)).unwrap());
        assert!(!comments.refresh(s.path.as_deref(), later(2)).unwrap());
        let before = shown(&s.project, comments.list[0].clone()).spot.at;
        let to = pt(before.x + 2_000_000, before.y);
        s.run("pcb.component.place", json!({"board": 0, "designator": "R1", "at": [to.x, to.y]})).unwrap();
        assert_eq!(shown(&s.project, comments.list[0].clone()).spot.at, to);
        assert!(comments.refresh(None, later(3)).unwrap() && comments.list.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    fn pt(x: i64, y: i64) -> Point {
        coppercraft_model::geom::pt(x, y)
    }
}
