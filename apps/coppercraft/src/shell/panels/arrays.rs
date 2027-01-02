//! The Embedded Board Arrays of a panel as objects to work with: what a click or a box takes, their
//! outline when selected, and their Properties. Every copy of an array is part of it, so a click on
//! any of them is a click on the array.

use super::len_text;
use crate::shell::props::{Ed, Field, Of, board::deg};
use crate::shell::{Shell, board_props, boxsel};
use coppercraft_engine::Sel;
use coppercraft_model::geom::{Coord, Point, Rect};
use coppercraft_model::{Project, outline, panel, pcb};
use serde_json::json;
use std::ops::Range;

pub(in crate::shell) const TITLE: &str = "Embedded Board Array";

/// Array `id` of a board.
pub(in crate::shell) fn array(p: &Project, board: usize, id: u64) -> Option<&pcb::EmbeddedBoard> {
    p.boards.get(board)?.arrays.iter().find(|a| a.id.0 == id)
}

/// The arrays of a board the Selection Filter `f` lets through (as Components), the last placed first.
fn pickable(p: &Project, board: usize, f: u16) -> impl Iterator<Item = (Sel, Vec<Vec<Point>>)> {
    let arrays = p.boards.get(board).filter(|_| f & 1 != 0).map(|b| b.arrays.as_slice()).unwrap_or_default();
    arrays.iter().rev().map(move |a| (Sel::Board { board, id: a.id.0 }, panel::outlines(p, a)))
}

/// The arrays with a copy under `q`.
pub(in crate::shell) fn under(p: &Project, board: usize, q: Point, tol: Coord, f: u16) -> impl Iterator<Item = Sel> {
    pickable(p, board, f).filter(move |(_, rs)| rs.iter().any(|r| outline::near(r, q, tol))).map(|x| x.0)
}

/// The arrays a box takes: all copies inside it for a window, any copy crossed for touching.
pub(in crate::shell) fn boxed(p: &Project, board: usize, r: Rect, window: bool, f: u16) -> impl Iterator<Item = Sel> {
    let take = move |rs: &[Vec<Point>]| if window { !rs.is_empty() && rs.iter().flatten().all(|q| r.contains(*q)) } else { rs.iter().any(|g| boxsel::ring_hits(g, r, true)) };
    pickable(p, board, f).filter(move |(_, rs)| take(rs)).map(|x| x.0)
}

/// The parts of the panel as it is drawn (`panel::flatten`): the panel's own come first, then those
/// of each array's copies.
pub(in crate::shell) fn part_ranges(p: &Project, board: usize) -> Vec<(Range<usize>, Sel)> {
    let Some(b) = p.boards.get(board) else { return vec![] };
    let mut from = b.components.len();
    b.arrays.iter().map(|a| {
        let n = panel::child(p, a).map_or(0, |(_, c)| c.components.len()) * (a.rows * a.cols) as usize;
        from += n;
        (from - n..from, Sel::Board { board, id: a.id.0 })
    }).collect()
}

/// The rows of an array whose board is called `child` and whose copies together measure `size`.
pub(in crate::shell) fn fields(a: &pcb::EmbeddedBoard, child: String, size: String, mm: bool) -> Vec<Field> {
    let mut out = vec![];
    let mut f = |section: &'static str, label: &str, prop: &str, ed: Ed, now: String| out.push(Field { section, label: label.into(), prop: prop.into(), ed, now, choices: vec![] });
    let g = "General";
    f(g, "Board", "child", Ed::From(Of::Boards), child);
    f(g, "Rows", "rows", Ed::Count, a.rows.to_string());
    f(g, "Columns", "cols", Ed::Count, a.cols.to_string());
    f(g, "Column Spacing", "spacing_x", Ed::Len, len_text(a.spacing.x, mm));
    f(g, "Row Spacing", "spacing_y", Ed::Len, len_text(a.spacing.y, mm));
    f("Location", "Location X", "at_x", Ed::Len, len_text(a.at.x, mm));
    f("Location", "Location Y", "at_y", Ed::Len, len_text(a.at.y, mm));
    f("Location", "Rotation", "rotation", Ed::Deg, deg(a.rotation));
    f("Shape", "Copies", "", Ed::Info, (a.rows * a.cols).to_string());
    f("Shape", "Size", "", Ed::Info, size);
    out
}

impl Shell {
    /// One Properties field of an array as it was typed.
    pub(in crate::shell) fn array_set(&mut self, board: usize, a: &pcb::EmbeddedBoard, key: &str, t: &str) {
        let mut p = json!({"board": board, "id": a.id.0});
        match key {
            "child" => p[key] = json!(t),
            // Turned as Rotate Selection does, so the copies stay clear of each other.
            "rotation" => match t.trim().trim_end_matches('°').parse::<f64>() {
                Ok(to) => return self.engine_start("edit.rotate", json!({"items": [Sel::Board { board, id: a.id.0 }], "angle": to - a.rotation})),
                Err(_) => return self.messages.push(format!("`{t}` is not an angle (try 90)")),
            },
            "rows" | "cols" => match t.trim().parse::<u32>() {
                Ok(n @ 1..=50) => p[key] = json!(n),
                _ => return self.messages.push(format!("`{t}` is not a number of {} (1 to 50)", if key == "rows" { "rows" } else { "columns" })),
            },
            _ => {
                let Some(nm) = self.pn_parse(t) else { return self.messages.push(format!("`{t}` is not a length (try 0.3 or \"12mil\")")) };
                let (field, was) = if key.starts_with("at") { ("at", a.at) } else { ("spacing", a.spacing) };
                p[field] = if key.ends_with('x') { json!([nm, was.y]) } else { json!([was.x, nm]) };
            }
        }
        self.engine_start("pcb.place.embedded_board", p);
    }

    /// The arrays under `raw` on the active board, for a click.
    pub(in crate::shell) fn arrays_under(&self, raw: Point, tol: Coord) -> Vec<Sel> {
        self.board_index().map(|b| under(&self.session.project, b, raw, tol, board_props::filter()).collect()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::tools::Click;
    use coppercraft_model::geom::pt;

    const TOL: Coord = 50_000;

    /// A 2 x 3 panel of the LED board, open: the shell, the panel and its array.
    fn panel() -> (Shell, usize, pcb::EmbeddedBoard) {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.session.run_script(&serde_json::from_str(include_str!("../../../../../examples/led-board/design.json")).unwrap()).unwrap();
        let b = s.session.run("pcb.panel.new", json!({"board": 0, "rows": 2, "cols": 3, "separation": "tab"})).unwrap()["board"].as_u64().unwrap() as usize;
        s.rebuild_docs();
        show(&mut s, b);
        s.session.run("edit.select", json!({"items": []})).unwrap();
        let a = s.session.project.boards[b].arrays[0].clone();
        (s, b, a)
    }

    /// Go to the tab of a board.
    fn show(s: &mut Shell, board: usize) {
        s.active = s.docs.iter().position(|d| d.board() == Some(board)).unwrap();
        assert_eq!(s.board_index(), Some(board));
    }

    fn middles(s: &Shell, a: &pcb::EmbeddedBoard) -> Vec<Point> {
        panel::outlines(&s.session.project, a).into_iter().map(|r| r.into_iter().collect::<Rect>().centre()).collect()
    }

    #[test]
    fn a_click_on_any_copy_selects_the_array_and_the_panels_own_objects_win() {
        let (mut s, board, a) = panel();
        let it = Sel::Board { board, id: a.id.0 };
        for q in middles(&s, &a) {
            s.session.run("edit.select", json!({"items": []})).unwrap();
            s.tool_click(q, Click::Left, TOL);
            assert_eq!(s.session.selection, [it], "{q:?}");
        }
        assert_eq!(panel::outlines(&s.session.project, &a).len(), 6);
        // Off the copies is the panel: its rail holes are picked as before, and empty rail is empty.
        let hole = s.session.project.boards[board].items.iter().find_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some((i.id.0, p.at)) } else { None }).unwrap();
        assert_eq!(s.picks_at(hole.1, TOL), [Sel::Board { board, id: hole.0 }]);
        // Something of the panel over a copy: it is first, the array is next, and there is no list to answer.
        let q = middles(&s, &a)[4];
        let over = s.session.run("pcb.place.line", json!({"board": board, "layer": 0, "points": [[q.x - 1_000_000, q.y], [q.x + 1_000_000, q.y]], "width": "0.2mm"})).unwrap()["ids"][0].as_u64().unwrap();
        let both = [Sel::Board { board, id: over }, it];
        assert_eq!(s.picks_at(q, TOL), both);
        assert!(!s.pick_in_doubt(&both));
        s.session.run("edit.select", json!({"items": []})).unwrap();
        s.tool_click(q, Click::Left, TOL);
        assert_eq!(s.session.selection, both[..1]);
        s.tool_click(q, Click::Left, TOL);
        assert_eq!(s.session.selection, both[1..]);
        // A plain board has none.
        show(&mut s, 0);
        assert!(s.arrays_under(q, TOL).is_empty());
    }

    #[test]
    fn a_box_takes_an_array_whole_or_touched() {
        let (mut s, board, a) = panel();
        let it = Sel::Board { board, id: a.id.0 };
        let all = panel::array_box(&s.session.project, &a);
        let d = pt(100_000, 100_000);
        let mut pull = |from: Point, to: Point| {
            s.session.run("edit.select", json!({"items": []})).unwrap();
            s.box_begin(from);
            s.drag_end(to);
            s.session.selection.contains(&it)
        };
        let mid = all.centre();
        // Left to right is a window, right to left takes what it touches.
        assert!(pull(all.min - d, all.max + d));
        assert!(!pull(all.min - d, mid));
        assert!(pull(mid, all.min - d));
        assert!(!pull(all.min - d, all.min - d - d));
    }

    #[test]
    fn an_array_drags_turns_deletes_and_undoes() {
        let (mut s, board, a) = panel();
        let now = |s: &Shell| s.session.project.boards[board].arrays.first().cloned();
        let items = s.session.project.boards[board].items.clone();
        let (from, d) = (middles(&s, &a)[5], pt(3_000_000, 2_000_000));
        s.drag_begin(from, TOL);
        s.drag_preview(from + d);
        assert_eq!(s.drag_view.as_ref().unwrap().1.boards[board].arrays[0].at, a.at + d);
        s.drag_end(from + d);
        assert_eq!(now(&s).unwrap().at, a.at + d);
        assert_eq!(s.session.project.boards[board].items, items);
        s.dispatch("edit.undo");
        assert_eq!(now(&s), Some(a.clone()));
        s.session.run("edit.select", json!({"items": [Sel::Board { board, id: a.id.0 }]})).unwrap();
        s.dispatch("edit.rotate");
        let t = now(&s).unwrap();
        assert_eq!((t.rows, t.cols, t.rotation), (3, 2, 90.0));
        s.dispatch("edit.undo");
        s.session.run("edit.select", json!({"items": [Sel::Board { board, id: a.id.0 }]})).unwrap();
        s.dispatch("edit.delete");
        assert_eq!(now(&s), None);
        s.dispatch("edit.undo");
        assert_eq!(now(&s), Some(a));
    }

    #[test]
    fn properties_change_one_field_of_an_array() {
        let (mut s, board, a) = panel();
        let now = |s: &Shell| s.session.project.boards[board].arrays[0].clone();
        s.array_set(board, &a, "cols", "4");
        s.array_set(board, &a, "spacing_y", "50mm");
        s.array_set(board, &a, "at_x", "7mm");
        let t = now(&s);
        assert_eq!((t.rows, t.cols, t.spacing, t.at), (a.rows, 4, pt(a.spacing.x, 50_000_000), pt(7_000_000, a.at.y)));
        s.array_set(board, &t, "rotation", "90");
        assert_eq!((now(&s).rotation, now(&s).rows, now(&s).cols), (90.0, 4, 2));
        // Refused in plain words, with nothing changed.
        let t = now(&s);
        for (key, typed, says) in [("rows", "0", "1 to 50"), ("spacing_x", "wide", "not a length"), ("rotation", "x", "not an angle"), ("rotation", "120", "90, 180 or 270")] {
            s.messages.items.clear();
            s.array_set(board, &t, key, typed);
            assert!(s.messages.items.iter().any(|m| m.text.contains(says)), "{key}");
            assert_eq!(now(&s), t);
        }
    }

    #[test]
    fn a_copys_part_in_3d_belongs_to_its_array() {
        let (s, board, a) = panel();
        let flat = panel::flatten(&s.session.project, board).unwrap();
        let ranges = part_ranges(&s.session.project, board);
        let own = s.session.project.boards[board].components.len();
        assert_eq!(ranges, [(own..flat.components.len(), Sel::Board { board, id: a.id.0 })]);
    }
}
