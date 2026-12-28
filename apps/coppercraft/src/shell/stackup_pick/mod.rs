//! Choose a Stackup, opened by Preset in the Layer Stack Manager: the published stackups and the
//! portable ones, filtered on the left, and on the right the chosen one with its cross-section,
//! track widths, source, and what it does to this board. That last part is the engine's own
//! [`Plan`], the one `pcb.stackup.preview` returns and `pcb.stackup.apply` carries out.

mod view;

use super::Shell;
use coppercraft_engine::commands::stackup_apply::{Plan, plan};
use coppercraft_engine::stackups::{self as cat, Filter, Stackup, Status, Widths};
use coppercraft_model::geom::Coord;
use coppercraft_model::pcb;
use serde_json::json;
use std::collections::{BTreeSet, HashMap};

const ANY: &str = "any";

/// The copper layer choices: all, one count, and ten or more.
const LAYERS: [(Option<(usize, usize)>, &str); 6] = [(None, "All"), (Some((2, 2)), "2"), (Some((4, 4)), "4"), (Some((6, 6)), "6"), (Some((8, 8)), "8"), (Some((10, usize::MAX)), "10+")];

/// The chosen stackup, worked out once.
struct Chosen {
    stackup: &'static Stackup,
    outer: Widths,
    /// The inner signal layer and its widths.
    inner: Option<(usize, Widths)>,
    /// The least and the most each width comes to on the fabs' own builds of a portable one.
    across: [Option<(Coord, Coord)>; 3],
    made_by: Vec<(&'static Stackup, f64)>,
}

impl Chosen {
    fn new(s: &'static Stackup) -> Self {
        let made_by: Vec<(&Stackup, f64)> = s.made_by.iter().filter_map(|(id, d)| Some((cat::find(id).ok()?, *d))).collect();
        // Builds whose Dk the fab gives, unless there are none.
        let known: Vec<Widths> = made_by.iter().filter(|m| !m.0.guessed(0)).map(|m| m.0.widths(0)).collect();
        let builds = if known.is_empty() { made_by.iter().map(|m| m.0.widths(0)).collect() } else { known };
        let across = [0, 1, 2].map(|i| {
            let w = || builds.iter().filter_map(|b| b[i]);
            w().min().zip(w().max())
        });
        Chosen { stackup: s, outer: s.widths(0), inner: s.inner().map(|i| (i, s.widths(i))), across, made_by }
    }
}

/// The board as it was when a plan was made: its edits and which project it is in.
type Seen = (u64, (u64, u64), &'static str);

#[derive(Default)]
pub struct Picker {
    open: bool,
    board: usize,
    /// The project the picker was opened on.
    project: u64,
    filter: Filter,
    /// The rows for `listed`.
    rows: Vec<&'static Stackup>,
    listed: Option<Filter>,
    /// Where else the filters match, for an empty list.
    elsewhere: Vec<(&'static str, usize)>,
    chosen: Option<Chosen>,
    /// 50 ohm widths on the top layer, by id: worked out for the rows that have been on screen.
    widths: HashMap<&'static str, Option<Coord>>,
    plan: Option<(Seen, Plan)>,
    /// Scroll the list to the chosen row.
    reveal: bool,
}

/// What was pressed in the window.
#[derive(Default)]
struct Act {
    close: bool,
    apply: bool,
    show: bool,
}

/// What the picker lists: everything but the old generic preset, which Everyday 4-layer replaces.
fn offered(f: &Filter) -> impl Iterator<Item = &'static Stackup> + use<> {
    f.list().into_iter().filter(|s| s.status != Status::Unsourced || s.fab.is_some())
}

impl Picker {
    fn choose(&mut self, s: &'static Stackup) {
        if self.chosen.as_ref().is_none_or(|c| c.stackup.id != s.id) {
            self.chosen = Some(Chosen::new(s));
        }
    }

    fn any_fab(&self) -> bool {
        self.filter.fab.as_deref() == Some(ANY)
    }

    /// Make the list again when a filter has changed, and keep the choice inside it.
    fn refresh(&mut self) {
        if self.listed.as_ref() == Some(&self.filter) {
            return;
        }
        self.rows = offered(&self.filter).collect();
        self.listed = Some(self.filter.clone());
        self.elsewhere.clear();
        if self.rows.is_empty() {
            let all = offered(&Filter { fab: None, ..self.filter.clone() }).collect::<Vec<_>>();
            let fabs = cat::catalogue().fabs.iter().map(|f| (f.name, all.iter().filter(|s| s.fab == Some(f.name)).count()));
            self.elsewhere = fabs.filter(|f| f.1 > 0).collect();
        }
        if !self.chosen.as_ref().is_some_and(|c| self.rows.iter().any(|s| s.id == c.stackup.id)) {
            self.chosen = None;
            if let Some(s) = self.rows.first() {
                self.choose(s);
            }
        }
        self.reveal = true;
    }

    /// Move the choice `by` rows.
    fn step(&mut self, by: isize) {
        let at = self.chosen.as_ref().and_then(|c| self.rows.iter().position(|s| s.id == c.stackup.id));
        let to = at.map_or(0, |i| i.saturating_add_signed(by).min(self.rows.len().saturating_sub(1)));
        if let Some(s) = self.rows.get(to) {
            self.choose(s);
            self.reveal = true;
        }
    }

    fn width(&mut self, s: &'static Stackup) -> Option<Coord> {
        *self.widths.entry(s.id).or_insert_with(|| s.widths(0)[0])
    }

    /// The board thicknesses and outer copper weights the chosen fab has.
    fn thicknesses(&self) -> Vec<Coord> {
        let of = offered(&Filter { fab: self.filter.fab.clone(), ..Default::default() });
        // An 0.062 in board is a 1.6 mm one.
        of.map(|s| (s.nominal + 50_000) / 100_000 * 100_000).collect::<BTreeSet<_>>().into_iter().collect()
    }

    fn weights(&self) -> Vec<f64> {
        let of = offered(&Filter { fab: self.filter.fab.clone(), ..Default::default() });
        let mut v: Vec<f64> = of.map(|s| s.outer_oz()).collect();
        v.sort_by(f64::total_cmp);
        v.dedup();
        v
    }

    fn plan(&self) -> Option<&Plan> {
        self.plan.as_ref().map(|p| &p.1)
    }

    fn can_apply(&self) -> bool {
        self.chosen.is_some() && self.plan().is_some_and(|p| p.blocked.is_empty())
    }
}

/// What is in the way, each once, and in words: `2 polygons`.
fn in_the_way(p: &Plan) -> (Vec<u64>, String) {
    let mut ids: Vec<u64> = vec![];
    for x in &p.blocked {
        if !ids.contains(&x.id) {
            ids.push(x.id);
        }
    }
    let n = ids.len();
    let what = if p.blocked.iter().all(|x| x.pour) { "polygon" } else { "object" };
    (ids, format!("{n} {what}{}", if n == 1 { "" } else { "s" }))
}

impl Shell {
    /// Open the picker for `board`, on the stackup it has or a portable one with as many layers.
    pub(super) fn stackup_open(&mut self, board: usize) {
        let Some(b) = self.session.project.boards.get(board) else { return };
        let now = b.stackup.as_ref().and_then(|s| cat::find(&s.id).ok());
        let fab = now.and_then(|s| s.fab).unwrap_or(ANY);
        let n = b.stack.copper_count();
        let p = &mut self.stackup_pick;
        *p = Picker { open: true, board, project: self.session.project_replacement(), filter: Filter { fab: Some(fab.into()), ..Default::default() }, widths: std::mem::take(&mut p.widths), ..Default::default() };
        p.refresh();
        if let Some(s) = now.or_else(|| p.rows.iter().copied().find(|s| s.copper() == n)) {
            p.choose(s);
        }
    }

    /// Draw the window and act on its buttons.
    pub(super) fn stackup_window(&mut self, ctx: &egui::Context) {
        let p = &mut self.stackup_pick;
        p.open &= p.project == self.session.project_replacement();
        let Some(b) = self.session.project.boards.get(p.board).filter(|_| p.open) else { return };
        p.refresh();
        p.plan_for(b, (self.session.edits, self.session.project_generation()));
        let act = view::show(p, b, ctx);
        if act.close {
            p.open = false;
        }
        if act.show {
            self.stackup_show_blocked();
        } else if act.apply && self.stackup_pick.can_apply() {
            self.stackup_apply();
        }
    }

    fn stackup_apply(&mut self) {
        let p = &mut self.stackup_pick;
        let Some(id) = p.chosen.as_ref().map(|c| c.stackup.id) else { return };
        let board = p.board;
        p.open = false;
        self.engine_start("pcb.stackup.apply", json!({"board": board, "stackup": id}));
    }

    /// Select what is in the way and show it on the board.
    fn stackup_show_blocked(&mut self) {
        let board = self.stackup_pick.board;
        let Some(plan) = self.stackup_pick.plan() else { return };
        let ids = in_the_way(plan).0;
        self.stackup_pick.open = false;
        let Some(b) = self.session.project.boards.get(board) else { return };
        let there: Vec<u64> = ids.into_iter().filter(|id| !b.shelved.iter().any(|s| s.id.0 == *id)).collect();
        let boxes = there.iter().filter_map(|id| crate::view::board_item_box(b, *id)).filter(|r| !r.is_empty()).reduce(|a, r| a.union(r));
        let items: Vec<_> = there.iter().map(|id| json!({"in": "board", "board": board, "id": id})).collect();
        if there.is_empty() {
            return self.messages.push("Only shelved polygons are in the way: unshelve them with Tools > Polygon Pours > Polygon Manager, then delete or move them".into());
        }
        self.engine("edit.select", json!({"items": items}));
        let Some(d) = self.docs.iter().position(|d| d.board() == Some(board)) else {
            return self.messages.push("They are selected; open the board from the Projects panel to see them".into());
        };
        self.active = d;
        if let Some(r) = boxes {
            self.docs[d].look_at(r);
        }
    }
}

impl Picker {
    /// Work out what the chosen stackup does to `b`, when either has changed.
    fn plan_for(&mut self, b: &pcb::Board, (edits, generation): (u64, u64)) {
        let Some(c) = &self.chosen else {
            self.plan = None;
            return;
        };
        let seen = (edits, (generation, self.board as u64), c.stackup.id);
        if self.plan.as_ref().is_none_or(|p| p.0 != seen) {
            self.plan = Some((seen, plan(b, c.stackup)));
        }
    }
}

#[cfg(test)]
mod tests;
