//! Long chains of edits picked at random, here and in Altium, sent there and loaded again: nothing
//! done on either side is lost, and nothing else changes. The seeds are fixed, so a chain that
//! fails does so each time.

use super::rounds::{in_altium, no_id_twice};
use super::*;
use coppercraft_altium::pcb::{PcbDoc, Primitive};
use coppercraft_model::sch::Kind;
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct Random(pub(super) u64);

impl Random {
    pub(super) fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % n
    }

    pub(super) fn one<T: Clone>(&mut self, of: &[T]) -> Option<T> {
        (!of.is_empty()).then(|| of[self.below(of.len())].clone())
    }
}

/// What a part on Main is, as far as somebody can change it here.
#[derive(Debug, Clone, PartialEq)]
struct Part {
    library: String,
    value: String,
    at: [i64; 2],
    hidden: bool,
    /// What Altium's files do not hold: its lock, and the name and flag of a pin.
    ours: (bool, Option<String>, bool),
}

/// Everything the chains change, and what is beside it.
#[derive(Debug, Clone, PartialEq, Default)]
struct Seen {
    parts: BTreeMap<String, Part>,
    labels: BTreeMap<String, [i64; 2]>,
    others: usize,
    board: BTreeMap<String, (String, [i64; 2])>,
    /// The width of each track, by how far up it is.
    tracks: BTreeMap<i64, i64>,
}

/// A length as Altium counts it on a board.
fn units(nm: i64) -> i64 {
    (nm as f64 / 2.54).round() as i64
}

fn seen(s: &Session) -> Seen {
    let mut out = Seen::default();
    for i in &s.project.sheets[0].items {
        match &i.kind {
            Kind::Component(c) => {
                let pin = c.symbol.pins.iter().find(|p| p.number == "1").unwrap();
                let value = coppercraft_model::param(&c.params, "Value").unwrap_or_default().to_string();
                let p = Part { library: c.lib_ref.clone(), value, at: [c.placement.at.x, c.placement.at.y], hidden: pin.hidden, ours: (c.attrs.locked, pin.own_name.clone(), pin.no_connect) };
                assert!(out.parts.insert(c.designator.clone(), p).is_none(), "two {}", c.designator);
            }
            Kind::NetLabel(l) => assert!(out.labels.insert(l.text.clone(), [l.at.x, l.at.y]).is_none(), "two {}", l.text),
            _ => out.others += 1,
        }
    }
    let b = &s.project.boards[0];
    for c in &b.components {
        assert!(out.board.insert(c.designator.clone(), (c.footprint.name.clone(), [units(c.placement.at.x), units(c.placement.at.y)])).is_none(), "two {} on the board", c.designator);
    }
    for i in &b.items {
        if let pcb::Kind::Track { a, width, .. } = &i.kind {
            assert!(out.tracks.insert(units(a.y), units(*width)).is_none(), "two tracks at {}", a.y);
        }
    }
    out
}

/// Whether two are the same, with only what is not in the message.
fn same(got: &Seen, want: &Seen, what: &str) {
    let lines = |s: &Seen| -> Vec<String> {
        let mut out: Vec<String> = s.parts.iter().map(|(d, p)| format!("{d} {p:?}")).collect();
        out.extend(s.labels.iter().map(|l| format!("label {l:?}")).chain(s.board.iter().map(|c| format!("on the board {c:?}"))).chain(s.tracks.iter().map(|t| format!("track {t:?}"))));
        out.push(format!("{} other things", s.others));
        out
    };
    let (got, want) = (lines(got), lines(want));
    assert!(got == want, "{what}:\n  is {:?}\n  and not {:?}", minus(&got, &want), minus(&want, &got));
}

/// A change made in Altium, to be found here after the reload.
enum There {
    Text(String, String),
    Moved(String, [i64; 2]),
    Label(String, [i64; 2]),
    Value(String, String),
    Width(i64, i64),
}

struct Chain {
    s: Session,
    dir: PathBuf,
    random: Random,
    /// For names and places that nothing else has.
    next: i64,
    log: Vec<String>,
}

impl Chain {
    fn new(seed: u64) -> Chain {
        let (mut s, dir) = drawn(&format!("chain-{seed}"));
        imported(&mut s, &dir);
        Chain { s: opened(&dir), dir, random: Random(seed), next: 20, log: vec![] }
    }

    fn number(&mut self) -> i64 {
        self.next += 1;
        self.next
    }

    fn id(&self, is: impl Fn(&Kind) -> bool) -> u64 {
        self.s.project.sheets[0].items.iter().find(|i| is(&i.kind)).unwrap().id.0
    }

    /// One edit here, on nothing in `but`.
    fn edit(&mut self, but: &BTreeSet<String>) {
        let now = seen(&self.s);
        let part = self.random.one(&now.parts.keys().filter(|d| !but.contains(*d)).cloned().collect::<Vec<_>>());
        let label = self.random.one(&now.labels.keys().filter(|d| !but.contains(*d)).cloned().collect::<Vec<_>>());
        let track = self.random.one(&now.tracks.keys().filter(|y| !but.contains(&y.to_string())).copied().collect::<Vec<_>>());
        let n = self.number();
        let what = self.random.below(15);
        let s = &mut self.s;
        let name = |s: &mut Session, d: &str, name: &str, value: String| _ = run(s, "sch.set_param", json!({"designator": d, "name": name, "value": value}));
        let said = match (what, part, label, track) {
            (0 | 1, Some(d), ..) if !now.parts[&d].ours.0 => {
                let with = ["RES-0603", "RES-0805", "RES-1206"][self.random.below(3)];
                replace(s, &d, with);
                format!("replace {d} with {with}")
            }
            (2, ..) => {
                res(s, 0, &format!("R{n}"), 1000 + 1000 * (n % 7), 5000 + 200 * n);
                format!("add R{n}")
            }
            (3, Some(d), ..) if now.parts.len() > 2 => {
                delete(s, &d);
                format!("delete {d}")
            }
            (4, Some(d), ..) => {
                name(s, &d, "Designator", format!("R{n}"));
                format!("rename {d} to R{n}")
            }
            (5, Some(d), ..) if !now.parts[&d].ours.0 => {
                let id = self.id(|k| matches!(k, Kind::Component(c) if c.designator == d));
                run(&mut self.s, "edit.move", json!({"dx": "100mil", "dy": "300mil", "items": [{"in": "sheet", "sheet": 0, "id": id}]}));
                format!("move {d}")
            }
            (6 | 7, Some(d), ..) => {
                let id = self.id(|k| matches!(k, Kind::Component(c) if c.designator == d));
                run(&mut self.s, "sch.set_property", json!({"sheet": 0, "id": id, "name": "locked", "value": !now.parts[&d].ours.0}));
                format!("lock or unlock {d}")
            }
            (8, Some(d), ..) => {
                run(s, "sch.component.set_pin", json!({"designator": d, "pin": "1", "hidden": !now.parts[&d].hidden}));
                format!("show or hide a pin of {d}")
            }
            (9, Some(d), ..) => {
                super::rounds::change_part(s, &d, |c| {
                    let pin = c.symbol.pins.iter_mut().find(|p| p.number == "1").unwrap();
                    (pin.own_name, pin.no_connect) = (Some(format!("P{n}")), n % 2 == 0);
                });
                format!("name a pin of {d}")
            }
            (10, Some(d), ..) => {
                name(s, &d, "Value", format!("{n}k"));
                format!("value of {d}")
            }
            (11, ..) => {
                super::label(s, 0, 500, 5000 + 200 * n, &format!("N{n}"));
                format!("add label N{n}")
            }
            (12, _, Some(l), _) => {
                let id = self.id(|k| matches!(k, Kind::NetLabel(x) if x.text == l));
                run(&mut self.s, "edit.delete", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}]}));
                format!("delete label {l}")
            }
            (13, _, _, Some(y)) => {
                let id = self.s.project.boards[0].items.iter().find(|i| matches!(&i.kind, pcb::Kind::Track { a, .. } if units(a.y) == y)).unwrap().id;
                run(&mut self.s, "edit.delete", json!({"items": [{"in": "board", "board": 0, "id": id}]}));
                format!("delete the track at {y}")
            }
            _ => {
                let y = format!("{}mil", 40 * n);
                run(s, "pcb.place.line", json!({"board": 0, "layer": 0, "points": [["100mil", y], ["200mil", y]], "width": "10mil"}));
                format!("add a track at {y}")
            }
        };
        self.log.push(said);
    }

    /// One edit in Altium, on nothing in `but`, where it goes. `file` is what the files have. None
    /// when there is nothing left to edit.
    fn altium(&mut self, file: &Seen, but: &mut BTreeSet<String>) -> Option<There> {
        let n = self.number();
        let free = |v: Vec<String>| v.into_iter().filter(|x| !but.contains(x)).collect::<Vec<_>>();
        let part = self.random.one(&free(file.parts.keys().cloned().collect()));
        let label = self.random.one(&free(file.labels.keys().cloned().collect()));
        let track = self.random.one(&free(file.tracks.keys().map(i64::to_string).collect()));
        let at = |r: &coppercraft_altium::sch::Record| [r.get_i64("LOCATION.X").unwrap() * 254_000, r.get_i64("LOCATION.Y").unwrap() * 254_000];
        let (dir, what) = (self.dir.clone(), if file.labels.is_empty() { 2 } else { self.random.below(5) });
        if file.labels.is_empty() && part.is_none() {
            return None;
        }
        let (on, said, there) = match (what, part, label, track) {
            (0, _, Some(l), _) => {
                in_altium(&dir, |doc| super::rounds::relabel(doc, &l, &format!("A{n}")));
                (l.clone(), format!("label {l} is A{n}"), There::Text(l, format!("A{n}")))
            }
            (1, _, Some(l), _) => {
                let mut to = [0; 2];
                in_altium(&dir, |doc| {
                    let r = doc.objects_mut().iter_mut().find(|r| r.get_str("RECORD").as_deref() == Some("25") && r.get_str("TEXT").as_deref() == Some(&l)).unwrap();
                    r.set("LOCATION.Y", (r.get_i64("LOCATION.Y").unwrap() + 10).to_string());
                    to = at(r);
                });
                (l.clone(), format!("move label {l}"), There::Moved(l, to))
            }
            (2, Some(d), ..) => {
                in_altium(&dir, |doc| super::rounds::revalue(doc, &d, &format!("{n}M")));
                (d.clone(), format!("value of {d}"), There::Value(d, format!("{n}M")))
            }
            (3, _, _, Some(y)) => {
                let path = dir.join("altium/Board.PcbDoc");
                let mut doc = PcbDoc::read(&path).unwrap();
                let track = doc.tracks_mut().iter_mut().find(|t| t.component().is_none() && t.y1().to_string() == y).unwrap();
                track.set_width(100_000 + 1_000 * n as i32);
                doc.to_compound().write(&path).unwrap();
                (y.clone(), format!("width of the track at {y}"), There::Width(y.parse().unwrap(), 100_000 + 1_000 * n))
            }
            _ => {
                let mut to = [0; 2];
                in_altium(&dir, |doc| {
                    let mut r = doc.objects().iter().find(|r| r.get_str("RECORD").as_deref() == Some("25")).unwrap().clone();
                    r.set("TEXT", format!("A{n}"));
                    r.set("UNIQUEID", format!("AAAA{n:04}"));
                    r.set("LOCATION.Y", (500 + 20 * n).to_string());
                    to = at(&r);
                    doc.header.records.push(r);
                });
                (format!("A{n}"), format!("add label A{n}"), There::Label(format!("A{n}"), to))
            }
        };
        self.log.push(format!("in Altium: {said}"));
        but.insert(on);
        Some(there)
    }

    /// Some edits, an export, the files in the place of the originals, some edits on both sides,
    /// and a reload.
    fn round(&mut self, k: usize) {
        self.log.push(format!("-- round {k}"));
        for _ in 0..1 + self.random.below(5) {
            self.edit(&BTreeSet::new());
        }
        run(&mut self.s, UPDATE, json!({}));
        no_id_twice(&self.s, "edited");
        let want = seen(&self.s);
        let (back, _) = sent_back(&mut self.s, &self.dir);
        let file = seen(&back);
        let mut held = want.clone();
        held.parts.values_mut().for_each(|p| p.ours = Default::default());
        same(&file, &held, "in the files");
        assert_eq!(doubled(&self.dir.join("out")), [""; 0]);
        same(&seen(&self.s), &want, "an export changes nothing here");
        over_the_originals(&self.dir);

        let mut but = BTreeSet::new();
        let there: Vec<There> = (0..self.random.below(4)).filter_map(|_| self.altium(&file, &mut but)).collect();
        for _ in 0..self.random.below(3) {
            self.edit(&but);
        }
        let mut want = seen(&self.s);
        for t in there {
            match t {
                There::Text(from, to) => { let at = want.labels.remove(&from).unwrap(); want.labels.insert(to, at); }
                There::Moved(l, at) | There::Label(l, at) => _ = want.labels.insert(l, at),
                There::Value(d, v) => want.parts.get_mut(&d).unwrap().value = v,
                There::Width(y, w) => _ = want.tracks.insert(y, w),
            }
        }
        if run(&mut self.s, "project.altium_changes", json!({}))["state"] == "changed" {
            // It asks when the one thing that was sent was changed again there.
            if let Err(e) = self.s.run("project.reload_altium", json!({"keep": true})) {
                assert!(e.to_string().contains("from_export"), "{e}");
                self.log.push("said that they come from the export".into());
                run(&mut self.s, "project.reload_altium", json!({"keep": true, "from_export": true}));
            }
        }
        same(&seen(&self.s), &want, "loaded again");
        no_id_twice(&self.s, "loaded again");
    }
}

/// Says which chain it was, and what was done, when one fails.
impl Drop for Chain {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("{}: {:#?}", self.dir.display(), self.log);
        }
        _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn no_chain_of_edits_loses_anything() {
    let chain = |seed| {
        let mut c = Chain::new(seed);
        (1..=5).for_each(|k| c.round(k));
    };
    // Each of these once found something that was lost.
    std::thread::scope(|t| [23, 69, 92, 117, 258, 303, 833, 1484].into_iter().for_each(|seed| _ = t.spawn(move || chain(seed))));
}
