//! A variant names parts, not numbers (#422): whatever renumbers, deletes or adds parts, and
//! whenever each board is updated, a board leaves off and changes the same parts.
//!
//! Random sequences with fixed seeds. Every schematic part carries its own `Tag` parameter,
//! which Update PCB copies to the board, so a board part is known by what it is and not by what
//! it is called.

use crate::spread::spread;
use coppercraft_engine::Session;
use coppercraft_model::sch;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.run(id, p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

pub struct Rng(pub u64);

impl Rng {
    pub fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
    pub fn pick<T: Clone>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())].clone()
    }
}

/// Which part: its tag, and for a part of the repeated sheet the sheet symbol of its channel.
/// No symbol means every channel.
type Part = (String, Option<u64>);

/// The repeated sheet is sheet 1, its symbols are on sheet 0, and its tags start with `c`.
struct Design {
    s: Session,
    /// What each board's channels were when it was last updated.
    boards: Vec<Vec<u64>>,
    off: BTreeSet<Part>,
    changed: BTreeSet<Part>,
    placed: u32,
    log: Vec<String>,
}

fn tag(params: &[coppercraft_model::Param]) -> String {
    params.iter().find(|p| p.name == "Tag").map_or_else(String::new, |p| p.value.clone())
}

impl Design {
    fn new() -> Self {
        let mut d = Design { s: coppercraft_engine::session(), boards: vec![], off: Default::default(), changed: Default::default(), placed: 0, log: vec![] };
        run(&mut d.s, "sch.sheet.add", json!({"name": "Main"}));
        run(&mut d.s, "sch.sheet.add", json!({"name": "Channel"}));
        for (sheet, name) in [(0, "R1"), (0, "R2"), (0, "R3"), (1, "R11"), (1, "R12"), (1, "R13")] {
            d.place(sheet, name);
        }
        for _ in 0..3 {
            d.add_channel();
        }
        run(&mut d.s, "project.variant.add", json!({"name": "Lite", "active": true}));
        d.update(0);
        let symbols = d.symbols();
        for (name, part) in [("R1", ("t1", None)), ("R11.2", ("c4", Some(1)))] {
            run(&mut d.s, "project.variant.fit", json!({"designators": [name], "fitted": false}));
            d.off.insert((part.0.to_string(), part.1.map(|n: usize| symbols[n])));
        }
        for (name, part) in [("R2", ("t2", None)), ("R12.3", ("c5", Some(2)))] {
            run(&mut d.s, "project.variant.set_param", json!({"designator": name, "name": "Value", "value": "OVR"}));
            d.changed.insert((part.0.to_string(), part.1.map(|n: usize| symbols[n])));
        }
        d.log.clear();
        d
    }

    fn place(&mut self, sheet: usize, name: &str) {
        self.placed += 1;
        let at = [format!("{}mil", 1000 + 500 * self.placed), "2000mil".to_string()];
        run(&mut self.s, "sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": at, "designator": name, "value": "10k"}));
        let tag = format!("{}{}", ["t", "c"][sheet], self.placed);
        run(&mut self.s, "sch.set_param", json!({"designator": name, "name": "Tag", "value": tag}));
    }

    fn add_channel(&mut self) {
        self.placed += 1;
        let at = ["4000mil".to_string(), format!("{}mil", 60000 - 1500 * self.placed)];
        run(&mut self.s, "sch.place.sheet_symbol", json!({"sheet": 0, "at": at, "child_sheet": "Channel"}));
    }

    /// The sheet symbols, in the order their channels are numbered at the start.
    fn symbols(&self) -> Vec<u64> {
        let mut v: Vec<(i64, u64)> = self.s.project.sheets[0].items.iter().filter_map(|i| match &i.kind {
            sch::Kind::SheetSymbol(x) => Some((-x.at.y, i.id.0)),
            _ => None,
        }).collect();
        v.sort();
        v.into_iter().map(|x| x.1).collect()
    }

    /// Each drawn part's sheet and name.
    fn drawn(&self) -> Vec<(usize, u64, String)> {
        self.s.project.sheets.iter().enumerate().flat_map(|(n, s)| s.items.iter().filter_map(move |i| match &i.kind {
            sch::Kind::Component(c) => Some((n, i.id.0, c.designator.clone())),
            _ => None,
        })).collect()
    }

    fn free_name(&self, r: &mut Rng) -> String {
        let used: BTreeSet<String> = self.drawn().into_iter().map(|x| x.2).collect();
        let free: Vec<String> = (1..=24).map(|n| format!("R{n}")).filter(|n| !used.contains(n)).collect();
        r.pick(&free)
    }

    fn update(&mut self, board: usize) {
        if board == self.boards.len() {
            run(&mut self.s, "pcb.board.add", json!({"name": format!("B{board}")}));
            self.boards.push(vec![]);
        }
        match self.s.run("pcb.update_from_schematic", json!({"board": board})) {
            Ok(_) => {
                self.boards[board] = self.symbols();
                self.log.push(format!("update board {board}"));
            }
            Err(e) => self.log.push(format!("update board {board} refused: {e}")),
        }
    }

    fn step(&mut self, r: &mut Rng) {
        let drawn = self.drawn();
        let symbols = self.symbols();
        match r.below(12) {
            0 | 1 => {
                let (from, to) = (r.pick(&drawn).2, self.free_name(r));
                run(&mut self.s, "sch.set_param", json!({"designator": from, "name": "Designator", "value": to}));
                self.log.push(format!("rename {from} to {to}"));
            }
            2 => {
                let (a, b) = (r.pick(&drawn).2, r.pick(&drawn).2);
                if a != b {
                    run(&mut self.s, "sch.back_annotate", json!({"mapping": [{"from": a, "to": b}, {"from": b, "to": a}]}));
                    self.log.push(format!("swap {a} and {b}"));
                }
            }
            3 => {
                run(&mut self.s, "sch.tools.annotation.force_annotate_all_schematics", json!({}));
                self.log.push("force annotate".into());
            }
            4 if symbols.len() > 1 => {
                let id = r.pick(&symbols);
                run(&mut self.s, "edit.delete", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}]}));
                self.log.push(format!("delete channel {id}"));
            }
            5 if symbols.len() < 4 => {
                self.add_channel();
                self.log.push(format!("add channel, symbols now {:?}", self.symbols()));
            }
            6 => {
                let (sheet, id, name) = r.pick(&drawn);
                if drawn.iter().filter(|x| x.0 == sheet).count() > 1 {
                    run(&mut self.s, "edit.delete", json!({"items": [{"in": "sheet", "sheet": sheet, "id": id}]}));
                    self.log.push(format!("delete {name}"));
                }
            }
            7 => {
                let (sheet, name) = (r.below(2), self.free_name(r));
                self.place(sheet, &name);
                self.log.push(format!("place {name} on sheet {sheet}"));
            }
            8 => self.fit(r),
            9 | 10 => self.update(0),
            _ => self.update(self.boards.len().min(1)),
        }
    }

    /// Leave off one more part by the name it has on the schematic now. A refusal is fine: a
    /// board that is behind may call another part that.
    fn fit(&mut self, r: &mut Rng) {
        let symbols = self.symbols();
        let design = coppercraft_connect::channels::parts(&self.s.project);
        let parts: Vec<(String, Part)> = design.project.sch_components().map(|(_, c)| {
            let t = tag(&c.params);
            let channel = symbols.iter().copied().find(|id| t.starts_with('c') && c.unique_id.starts_with(&format!("channel:{id}")));
            (c.designator.clone(), (t, channel))
        }).collect();
        drop(design);
        let (name, part) = r.pick(&parts);
        match self.s.run("project.variant.fit", json!({"designators": [name], "fitted": false})) {
            Ok(_) => {
                self.off.insert(part);
                self.log.push(format!("leave off {name}"));
            }
            Err(e) => self.log.push(format!("leave off {name} refused: {e}")),
        }
    }

    /// What board `b` calls the parts that are in `named`.
    fn expected(&self, b: usize, named: &BTreeSet<Part>) -> BTreeSet<String> {
        self.s.project.boards[b].components.iter().filter(|c| {
            let t = tag(&c.params);
            // A part of the repeated sheet used once has no link: it is that one channel's.
            let channel = t.starts_with('c').then(|| match c.unique_id.strip_prefix("channel:") {
                Some(link) => link.split([':', '/']).next().unwrap().parse().unwrap(),
                None => self.boards[b][0],
            });
            named.contains(&(t.clone(), channel)) || named.contains(&(t, None))
        }).map(|c| c.designator.clone()).collect()
    }

    fn check(&mut self) -> Result<(), String> {
        for b in 0..self.boards.len() {
            let r = run(&mut self.s, "reports.bill_of_materials", json!({"board": b, "columns": ["Designator", "Comment"], "group": false}));
            let off: BTreeSet<String> = r["not_fitted"].as_array().map_or_else(Default::default, |a| a.iter().map(|d| d.as_str().unwrap().to_string()).collect());
            let rows: BTreeMap<&str, &str> = r["rows"].as_array().unwrap().iter().map(|r| (r[0].as_str().unwrap(), r[1].as_str().unwrap())).collect();
            let changed: BTreeSet<String> = rows.iter().filter(|(_, v)| **v == "OVR").map(|(d, _)| d.to_string()).collect();
            let want_off = self.expected(b, &self.off);
            let want_changed: BTreeSet<String> = self.expected(b, &self.changed).difference(&want_off).cloned().collect();
            let pnp = run(&mut self.s, "reports.pick_place", json!({"board": b}));
            let listed: BTreeSet<&str> = pnp["rows"].as_array().unwrap().iter().map(|r| r[0].as_str().unwrap()).collect();
            let want_listed: BTreeSet<&str> = self.s.project.boards[b].components.iter().map(|c| c.designator.as_str()).filter(|d| !want_off.contains(*d)).collect();
            if off != want_off || changed != want_changed || listed != want_listed {
                return Err(format!("board {b}: leaves off {off:?}, should be {want_off:?}; changes {changed:?}, should be {want_changed:?}; pick and place lists {} parts, should be {}", listed.len(), want_listed.len()));
            }
        }
        Ok(())
    }
}

/// Runs one seed; the error says what happened.
fn sequence(seed: u64) -> Result<(), String> {
    let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut d = Design::new();
    d.check().map_err(|e| format!("at the start: {e}"))?;
    for _ in 0..14 {
        d.step(&mut r);
        d.check().map_err(|e| format!("{e}\n  {}", d.log.join("\n  ")))?;
    }
    Ok(())
}

#[test]
fn any_order_of_edits_and_updates_leaves_off_the_same_parts() {
    let failed: Vec<(u64, String)> = spread(1..=300, |seed| sequence(seed).err().map(|e| (seed, e))).into_iter().flatten().collect();
    // The shortest story is the easiest to read.
    if let Some((seed, e)) = failed.iter().min_by_key(|(_, e)| e.lines().count()) {
        panic!("{} of 300 seeds fail; seed {seed}: {e}", failed.len());
    }
}
