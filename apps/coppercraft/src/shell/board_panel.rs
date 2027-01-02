//! Properties for a board with nothing selected, as in Altium: board information, the Selection
//! Filter, Snap Options, the objects to snap to, the Grid Manager, then what is not built. The
//! filter and snap settings are the editor's own (`board_props`); the grid and the font new texts
//! get are the board's, set by `pcb.board.options`.

use super::board_props::{self as state, ALL, ALL_KINDS, COARSE, FILTER, FINE, KINDS, MULT, MULTS, OBJECTS, SNAP_KINDS};
use super::panels::len_number;
use super::prop_rows as rows;
use super::props::{self, dim, fold};
use super::{Shell, font_pick, prefs, sel_filter};
use coppercraft_drc::Rat;
use coppercraft_model::geom::Coord;
use coppercraft_model::pcb::{self, Kind};
use egui::Ui;
use serde_json::{Value, json};
use solidcraft_theme::Tokens;
use std::collections::HashMap;
use std::sync::atomic::Ordering::Relaxed;

/// What a snap length may be: 0 turns it off.
const RANGE: std::ops::RangeInclusive<Coord> = 0..=10_000_000;

type Key = (u64, u64, usize, bool);

/// What the panel says about the board, worked out once per edit.
pub(super) struct Facts {
    /// The edit count, project, board and units it is for.
    key: Key,
    size: String,
    /// Nets with two pads or more, the ones there is something to route on.
    nets: usize,
    /// How many of them are routed, once the canvas has the ratsnest.
    routed: Option<usize>,
}

impl Facts {
    fn of(b: &pcb::Board, key: Key) -> Self {
        let (r, mm) = (coppercraft_model::panel::outline_box(b), key.3);
        let size = if r.is_empty() { "No outline".into() } else { format!("{} \u{d7} {}", len_number(r.width(), mm), props::spaced(r.height(), mm)) };
        let mut pads: HashMap<pcb::NetId, usize> = HashMap::new();
        for i in b.items.iter().map(|i| &**i).chain(b.components.iter().flat_map(|c| &c.footprint.items)) {
            if let Kind::Pad(p) = &i.kind && let Some(net) = p.net.or(i.net) {
                *pads.entry(net).or_default() += 1;
            }
        }
        Self { key, size, nets: pads.values().filter(|n| **n > 1).count(), routed: None }
    }

    /// Count the nets `rats` has a line of as not routed.
    fn count(&mut self, rats: &[Rat]) {
        let mut open: Vec<_> = rats.iter().map(|r| r.net).collect();
        open.sort_unstable();
        open.dedup();
        self.routed = Some(self.nets.saturating_sub(open.len()));
    }
}

/// How much of a filter of `n` kinds is on, in a few words.
fn some_of(f: u16, n: usize) -> String {
    match f.count_ones() as usize {
        0 => "None".into(),
        on if on == n => "All".into(),
        on => format!("{on} of {n}"),
    }
}

/// The link of a filter, as Altium's "All - On": it turns every kind on, or off when they all are.
const ALL_ON: &str = "All on";

fn all_or_none(f: u16, all: u16) -> u16 {
    if f == all { 0 } else { all }
}

impl Shell {
    /// The facts about board `bi`, worked out again only after an edit.
    fn board_facts(&mut self, bi: usize) -> Option<&Facts> {
        let b = self.session.project.boards.get(bi)?;
        let key = (self.session.edits, self.session.project_replacement(), bi, self.units_mm);
        if self.pn.board_facts.as_ref().is_none_or(|f| f.key != key) {
            #[cfg(test)]
            props::tests::BUILT.with(|n| n.set(n.get() + 1));
            self.pn.board_facts = Some(Facts::of(b, key));
        }
        let f = self.pn.board_facts.as_mut()?;
        if f.routed.is_none() && self.pn.show.rats && let Some(rats) = self.rats.lines_of(b) {
            f.count(rats);
        }
        Some(f)
    }

    /// The board's own Properties.
    pub(super) fn bp_props(&mut self, ui: &mut Ui) {
        let Some(bi) = self.board_index() else { return };
        rows::body(ui, |ui| {
            self.bp_board(ui, bi);
            let f = FILTER.load(Relaxed);
            if fold(ui, ("bp-filter", "Selection Filter"), (&some_of(f, OBJECTS.len()), dim()), true, Some(ALL_ON), |ui| {
                if let Some(f) = sel_filter::chips(ui, OBJECTS.into_iter().enumerate(), "Whether clicks and box selection pick", f) {
                    FILTER.store(f, Relaxed);
                }
            }) {
                FILTER.store(all_or_none(f, ALL), Relaxed);
            }
            fold(ui, ("bp-snap", "Snap Options"), ("", dim()), true, None, |ui| self.bp_snap(ui));
            let f = KINDS.load(Relaxed);
            if fold(ui, ("bp-kinds", "Objects to snap to"), (&some_of(f, SNAP_KINDS.len()), dim()), false, Some(ALL_ON), |ui| {
                if let Some(f) = sel_filter::chips(ui, SNAP_KINDS.into_iter().enumerate(), "Whether Snap to objects snaps to", f) {
                    KINDS.store(f, Relaxed);
                }
            }) {
                KINDS.store(all_or_none(f, ALL_KINDS), Relaxed);
            }
            fold(ui, ("bp-grids", "Grid Manager"), (&prefs::grid_label(prefs::board_grid()), dim()), false, None, |ui| self.bp_grids(ui, bi));
            self.bp_font(ui, bi);
            props::coming_soon(ui, "pcb.board");
        });
    }

    /// Board Information.
    fn bp_board(&mut self, ui: &mut Ui, bi: usize) {
        let Some(b) = self.session.project.boards.get(bi) else { return };
        let (name, layers, parts) = (b.name.clone(), b.stack.copper_count(), b.components.len());
        if rows::header(ui, &name, "Nothing selected", Some(("Report", "Board Information: what is on the board, counted, with its size and holes"))) {
            self.dispatch("reports.board_information");
        }
        let Some(f) = self.board_facts(bi) else { return };
        let (size, nets, routed) = (f.size.clone(), f.nets, f.routed);
        let t = Tokens::get();
        rows::section(ui, |ui| {
            let mut say = |label: &str, tip: &str, text: String, colour| rows::say(ui, label, tip, &text, colour);
            say("Size", "Board Size", size, t.text);
            say("Layers", "Copper layers", layers.to_string(), t.text);
            say("Parts", "Components", parts.to_string(), t.text);
            match routed {
                Some(n) => say("Routed", "Nets with every pad joined, of those with two pads or more", format!("{n} of {nets} nets"), if n == nets { t.form_success } else { t.text }),
                None => say("Nets", "Nets with two pads or more. How many are routed shows while the ratsnest does.", nets.to_string(), t.text),
            };
            let mm = self.units_mm;
            if let Some(mm) = rows::row(ui, "Units", "", |ui| rows::segmented(ui, ui.available_width(), mm, &[(true, "mm", "Millimetres"), (false, "mil", "Thousandths of an inch")])) {
                self.units_mm = mm;
                if let Err(e) = prefs::set_units(mm) {
                    self.messages.push(e);
                }
            }
        });
    }

    fn bp_snap(&mut self, ui: &mut Ui) {
        let was = state::snap();
        let mut s = was;
        for (on, label, tip) in [
            (&mut s.grids, "Snap to grid", "Points land on the snap grid (Snap To Grids)"),
            (&mut s.axes, "Snap to axes", "Line up with the centres, edges and equal gaps of nearby objects, shown by thin lines (Snap To Axes). Hold Ctrl to place freely"),
            (&mut s.objects, "Snap to objects", "Jump onto the centres, ends, corners and edges of objects (Snap To Objects)"),
        ] {
            if let Some(now) = rows::toggle(ui, label, tip, *on) {
                *on = now;
            }
        }
        if let Some(nm) = self.step_row(ui, "Snap within", "Snap Distance: how near an object the cursor jumps onto it", s.distance, RANGE) {
            s.distance = nm;
        }
        if was.axes && let Some(nm) = self.step_row(ui, "Axes within", "Axis Snap Range: how near in x or y the cursor lines up", s.axis_range, RANGE) {
            s.axis_range = nm;
        }
        if s != was {
            state::set_snap(s);
        }
    }

    /// The board's snap grid and whether its fine and coarse lines show.
    fn bp_grids(&mut self, ui: &mut Ui, bi: usize) {
        let now = prefs::board_grid();
        let step = rows::row(ui, "Step", "Global Board Snap Grid", |ui| props::choose(ui, ui.available_width(), &prefs::grid_label(now), prefs::BOARD_GRIDS.iter().map(|(g, name)| (*name, *g == now, g))));
        if let Some(grid) = step {
            self.engine("pcb.board.options", json!({"board": bi, "grid": grid}));
        }
        if let Some(on) = rows::toggle(ui, "Fine lines", "Lines at the step", FINE.load(Relaxed)) {
            FINE.store(on, Relaxed);
        }
        let coarse = COARSE.load(Relaxed);
        if let Some(on) = rows::toggle(ui, "Coarse lines", "Heavier lines at a multiple of the step", coarse) {
            COARSE.store(on, Relaxed);
        }
        if coarse {
            let now = MULT.load(Relaxed);
            let choices = MULTS.map(|m| (m, format!("{m} steps")));
            if let Some(m) = rows::row(ui, "Coarse every", "", |ui| props::choose(ui, ui.available_width(), &format!("{now} steps"), choices.iter().map(|(m, name)| (name.as_str(), *m == now, m)))) {
                MULT.store(*m, Relaxed);
            }
        }
    }

    /// The font new texts on the board get.
    fn bp_font(&mut self, ui: &mut Ui, bi: usize) {
        let Some(b) = self.session.project.boards.get(bi) else { return };
        let now = b.options.as_ref().map(|o| o.text_font.clone()).unwrap_or_default();
        let mut pick = None;
        fold(ui, ("bp-font", "Default Font"), (font_pick::name(&now, "Stroke"), dim()), false, None, |ui| pick = props::font_rows(ui, ("New texts", "Stroke"), Some(&now), "text_"));
        if let Some(mut p) = pick {
            p["board"] = Value::from(bi);
            self.engine("pcb.board.options", p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::geom::pt;

    #[test]
    fn routed_counts_nets_not_lines() {
        let mut f = Facts { key: (0, 0, 0, true), size: String::new(), nets: 3, routed: None };
        let rat = |n| Rat { net: pcb::NetId(n), a: pt(0, 0), b: pt(1, 1) };
        f.count(&[rat(1), rat(2), rat(1)]);
        assert_eq!(f.routed, Some(1));
        f.count(&[]);
        assert_eq!(f.routed, Some(3));
    }

    #[test]
    fn the_filter_in_words() {
        assert_eq!((some_of(ALL, OBJECTS.len()), some_of(0, 9), some_of(0b101, 9)), ("All".into(), "None".into(), "2 of 9".into()));
        assert_eq!((all_or_none(ALL, ALL), all_or_none(1, ALL)), (0, ALL));
    }
}
