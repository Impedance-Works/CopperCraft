//! The record of change orders: what each one changed, when, which way it went and how
//! it ended. It is kept in `<project>.cceco` beside the `.ccprj`: a header line, then one
//! `{"order":{...}}` line for each, oldest first. An order is never taken out: one that was undone
//! stays and says so.

use crate::file::{Doc, Error, parse_doc};
use crate::{Id, Shared};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const EXT: &str = "cceco";
pub const FORMAT: &str = "cceco 1";

/// Which side was brought in line with the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// The schematic's changes were made on the board.
    ToBoard,
    /// The board's changes were made on the schematic.
    ToSchematic,
}

/// One change an order made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Made {
    /// What kind of change, by its name in the engine: `add_component`.
    pub kind: String,
    pub object: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeOrder {
    /// Microseconds since the Unix epoch when it was made, so orders sort by age and two people's
    /// do not meet in one id.
    pub id: u64,
    /// The same moment where it was made: `2026-12-19T14:03:00+09:00`.
    pub date: String,
    pub by: String,
    pub direction: Direction,
    /// The board, and its name then.
    pub board: Id,
    pub board_name: String,
    /// The last revision when it was made (its short id), if there was one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub after: String,
    /// It was undone: the design no longer has its changes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub undone: bool,
    pub changes: Vec<Made>,
    /// The ids of the changes that were offered and left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

impl ChangeOrder {
    /// Seconds since the Unix epoch.
    pub fn time(&self) -> i64 {
        (self.id / 1_000_000) as i64
    }

    /// "Schematic to Main", or "Main to schematic".
    pub fn title(&self) -> String {
        match self.direction {
            Direction::ToBoard => format!("Schematic to {}", self.board_name),
            Direction::ToSchematic => format!("{} to schematic", self.board_name),
        }
    }
}

/// The id and date of an order made now, after those in `orders`.
pub fn now(orders: &[ChangeOrder]) -> (u64, String) {
    let now = jiff::Timestamp::now();
    let id = (now.as_microsecond().max(0) as u64).max(orders.last().map_or(0, |o| o.id.saturating_add(1)));
    (id, now.to_zoned_datetime(jiff::tz::TimeZone::system()).strftime("%Y-%m-%dT%H:%M:%S%:z").to_string())
}

/// Put `restored`, the orders of a design that Undo or Redo brings back, in step with `now`: an
/// order it does not know was undone with the rest, and stays in the list as that.
pub fn carry(now: &Shared<Vec<ChangeOrder>>, restored: &mut Shared<Vec<ChangeOrder>>) {
    if Shared::same(now, restored) {
        return;
    }
    let gone: Vec<ChangeOrder> = now.iter().filter(|o| !restored.iter().any(|r| r.id == o.id)).map(|o| ChangeOrder { undone: true, ..o.clone() }).collect();
    if !gone.is_empty() {
        restored.extend(gone);
        restored.sort_by_key(|o| o.id);
    }
}

/// The file with the change orders of the project at `project` (its `.ccprj`).
pub fn path_of(project: &Path) -> PathBuf {
    project.with_extension(EXT)
}

#[derive(Serialize, Deserialize)]
struct Header {
    format: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Line {
    Order(ChangeOrder),
}

pub fn text(orders: &[ChangeOrder]) -> Result<String, Error> {
    let mut doc = Doc::default();
    doc.header(&Header { format: FORMAT.into() })?;
    let mut orders: Vec<&ChangeOrder> = orders.iter().collect();
    orders.sort_by_key(|o| o.id);
    for o in orders {
        doc.line("order", o)?;
    }
    Ok(doc.0)
}

/// Read a change order file's text; `path` is for the error.
pub fn parse(text: &str, path: &str) -> Result<Vec<ChangeOrder>, Error> {
    let (_, lines) = parse_doc::<Header, Line>(text, FORMAT, path)?;
    let by_id: BTreeMap<u64, ChangeOrder> = lines.into_iter().map(|Line::Order(o)| (o.id, o)).collect();
    Ok(by_id.into_values().collect())
}

/// The change orders recorded for the project at `project`: none when there is no file.
pub fn load(project: &Path) -> Result<Vec<ChangeOrder>, Error> {
    load_with(project, &|p| std::fs::read(p))
}

pub(crate) fn load_with(project: &Path, read: crate::file::Read) -> Result<Vec<ChangeOrder>, Error> {
    let file = path_of(project);
    match read(&file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(e.into()),
        Ok(bytes) => parse(&String::from_utf8_lossy(&bytes), &file.file_name().unwrap_or_default().to_string_lossy()),
    }
}

/// The text to save for `orders` beside `project`, or `None` when there is nothing to write.
/// Orders the file has and `orders` has not (another person's, after a pull) are kept.
pub(crate) fn to_save(project: &Path, orders: &[ChangeOrder], keep: bool) -> Result<Option<String>, Error> {
    if orders.is_empty() {
        return Ok(None);
    }
    let mut all: BTreeMap<u64, ChangeOrder> = BTreeMap::new();
    if keep {
        let old = load(project).map_err(|e| crate::file::format_err(format!("nothing was saved: cannot read {} ({e}), and saving would lose the change orders in it. Mend the file (a merge conflict, or a newer CopperCraft wrote it) or move it elsewhere, then save again", path_of(project).display())))?;
        all.extend(old.into_iter().map(|o| (o.id, o)));
    }
    all.extend(orders.iter().map(|o| (o.id, o.clone())));
    text(&all.into_values().collect::<Vec<_>>()).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Project;

    fn order(id: u64, object: &str) -> ChangeOrder {
        ChangeOrder { id, date: "2026-12-19T14:03:00+09:00".into(), by: "Sam Field".into(), direction: Direction::ToBoard, board: Id(2), board_name: "Main".into(), after: String::new(), undone: false, changes: vec![Made { kind: "add_component".into(), object: object.into(), from: None, to: Some("R_0402".into()) }], left_out: vec![], warnings: vec![] }
    }

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn dir(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("coppercraft-eco-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    #[test]
    fn saved_beside_the_project_one_line_each_and_the_same_twice() {
        let d = dir("save");
        let file = d.0.join("Demo.ccprj");
        let mut p = Project::new("Demo");
        crate::file::save(&p, &file).unwrap();
        assert!(!path_of(&file).exists(), "no orders, no file");
        p.change_orders = vec![order(20, "R2"), order(10, "R1")].into();
        crate::file::save(&p, &file).unwrap();
        let first = std::fs::read_to_string(path_of(&file)).unwrap();
        let lines: Vec<&str> = first.lines().collect();
        assert_eq!(lines[0], r#"{"format":"cceco 1"}"#);
        assert_eq!(lines[1], r#"{"order":{"id":10,"date":"2026-12-19T14:03:00+09:00","by":"Sam Field","direction":"to_board","board":2,"board_name":"Main","changes":[{"kind":"add_component","object":"R1","to":"R_0402"}]}}"#);
        assert_eq!(lines.len(), 3);
        let back = crate::file::open(&file).unwrap();
        assert_eq!(back.change_orders.iter().map(|o| o.id).collect::<Vec<_>>(), [10, 20]);
        crate::file::save(&back, &file).unwrap();
        assert_eq!(std::fs::read_to_string(path_of(&file)).unwrap(), first);
        assert_eq!(crate::file::canonical(&format!("{}\n{}\n{}\n", lines[0], lines[2], lines[1])).unwrap(), first, "a merge puts them back in order");
        assert!(!std::fs::read_to_string(&file).unwrap().contains("cceco"), "an older CopperCraft reads the .ccprj as before");
    }

    #[test]
    fn a_save_keeps_the_orders_someone_else_added_and_never_replaces_a_file_it_cannot_read() {
        let d = dir("union");
        let file = d.0.join("Demo.ccprj");
        let mut p = Project::new("Demo");
        p.change_orders = vec![order(10, "R1")].into();
        crate::file::save(&p, &file).unwrap();
        std::fs::write(path_of(&file), text(&[order(10, "R1"), order(15, "C1")]).unwrap()).unwrap();
        p.change_orders[0].undone = true;
        crate::file::save(&p, &file).unwrap();
        assert_eq!(load(&file).unwrap().iter().map(|o| (o.id, o.undone)).collect::<Vec<_>>(), [(10, true), (15, false)]);
        std::fs::write(path_of(&file), "<<<<<<< ours\n").unwrap();
        let was = std::fs::read(&file).unwrap();
        p.name = "Other".into();
        let e = crate::file::save(&p, &file).unwrap_err().to_string();
        assert!(e.contains("Mend the file"), "{e}");
        assert_eq!(std::fs::read(&file).unwrap(), was, "refused before anything was written");
        assert!(crate::file::open(&file).unwrap().change_orders.is_empty(), "the design still opens");
        crate::file::save_replacing(&p, &file).unwrap();
        assert_eq!(load(&file).unwrap().len(), 1, "another project's orders are not taken over");
        crate::file::save_replacing(&Project::new("New"), &file).unwrap();
        assert!(!path_of(&file).exists());
    }

    #[test]
    fn undo_keeps_the_order_and_says_so() {
        let before: Shared<Vec<ChangeOrder>> = vec![order(10, "R1")].into();
        let after: Shared<Vec<ChangeOrder>> = vec![order(10, "R1"), order(20, "R2")].into();
        let mut undone = before.clone();
        carry(&after, &mut undone);
        assert_eq!(undone.iter().map(|o| (o.id, o.undone)).collect::<Vec<_>>(), [(10, false), (20, true)]);
        let mut redone = after.clone();
        carry(&undone, &mut redone);
        assert!(redone.iter().all(|o| !o.undone));
        let (id, date) = now(&after);
        assert!(id > 20 && date.len() == 25, "{date}");
        assert_eq!(now(&[order(u64::MAX / 4, "")]).0, u64::MAX / 4 + 1);
        assert_eq!(now(&[order(u64::MAX, "")]).0, u64::MAX);
    }
}
