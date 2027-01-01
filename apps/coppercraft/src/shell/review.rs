//! Review comments in the app, the part with no look of its own: reading the project's file when
//! it changes on disk, and what a right-click attaches a comment to.

use coppercraft_engine::{Sel, Session};
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::review::{self, Comment};
use coppercraft_model::{pcb, sch};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

/// How often the file is looked at.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// The project's comments as last read. Where they are now is worked out from the design
/// (`coppercraft_engine::commands::review::shown`), so pins follow what moves.
#[derive(Default)]
pub struct Comments {
    pub list: Vec<Comment>,
    pub unreadable: usize,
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
            return Ok(!std::mem::take(&mut self.list).is_empty());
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
    use coppercraft_engine::commands::review::shown;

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
