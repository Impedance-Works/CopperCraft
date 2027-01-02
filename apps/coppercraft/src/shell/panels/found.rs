//! What a design rule check found, in short words: the problem, the value that was measured and
//! the one the rule asks for, and the layer. Worked out once when a check ends, for the PCB Rules
//! and Violations panel and for Messages.

use super::tables::{kind_layer, kind_name};
use super::{Shell, len_number, view};
use crate::shell::keys::humanize;
use crate::shell::rules_editor::kinds;
use crate::shell::sheet_marks::capital;
use crate::view::Owner;
use coppercraft_engine::Sel;
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::pcb::{self, RuleKind};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

/// One violation.
#[derive(Clone)]
pub(in crate::shell) struct Found {
    /// The class of rule it breaks, as the Rules Editor names it: "Clearance".
    pub class: String,
    /// The rule of the board that it breaks, when the check says which.
    pub rule: Option<String>,
    pub problem: String,
    /// The two objects, when what was measured is how far apart they are.
    pair: Option<(String, String)>,
    /// The value that was measured.
    pub is: Option<Coord>,
    /// What the rule asks for as the check writes it, such as `0.15mm` or `min 0.1mm`.
    should: String,
    pub layer: String,
    pub at: Point,
    pub warning: bool,
    /// Why it was waived, if it was.
    pub waived: Option<String>,
    /// `kind`, `items` and `message` as pcb.drc gave them: what pcb.drc.waive takes, or a list of them.
    pub raw: Value,
}

/// The last check of a board.
#[derive(Clone)]
pub(in crate::shell) struct Checked {
    pub board: usize,
    /// The edit count it holds for.
    pub edits: u64,
    /// Goes up with every check and every waiver, for the lists made from it.
    pub serial: u64,
    /// When it ended, in seconds since the epoch.
    pub secs: u64,
    /// The waived ones come last.
    pub found: Vec<Found>,
    pub waived: usize,
    /// How many there are of each class, listed or not.
    pub classes: BTreeMap<String, usize>,
}

impl Checked {
    /// How many violations there are, listed or not.
    pub fn total(&self) -> usize {
        self.classes.values().sum()
    }

    /// Violations `ids` were waived for `reason`, at edit `edits`, as one change to the list.
    pub(super) fn waive_many(&mut self, ids: &[usize], reason: &str, edits: u64) {
        let mut idx: Vec<usize> = ids.iter().copied().filter(|&i| i < self.found.len()).collect();
        idx.sort_unstable();
        idx.dedup();
        if idx.is_empty() {
            return;
        }
        let mut waived = vec![];
        for i in idx.into_iter().rev() {
            let f = Found { waived: Some(reason.into()), ..self.found.remove(i) };
            if let Some(n) = self.classes.get_mut(&f.class) {
                *n = n.saturating_sub(1);
            }
            waived.push(f);
        }
        waived.reverse();
        self.classes.retain(|_, n| *n > 0);
        self.waived += waived.len();
        self.found.extend(waived);
        (self.edits, self.serial) = (edits, self.serial + 1);
    }
}

/// `5.91 mil`.
pub(super) fn length(nm: Coord, mm: bool) -> String {
    format!("{} {}", len_number(nm, mm), if mm { "mm" } else { "mil" })
}

impl Found {
    /// What the rule asks for, in the units shown: `5.91 mil`, `min 4 mil`, `4 to 8 mil`.
    pub fn should_be(&self, mm: bool) -> String {
        let read = |s: &str| coppercraft_model::rules::parse_length(s.trim());
        for side in ["min ", "max "] {
            if let Some(nm) = self.should.strip_prefix(side).and_then(read) {
                return format!("{side}{}", length(nm, mm));
            }
        }
        if let Some((a, b)) = self.should.split_once("..").and_then(|(a, b)| Some((read(a)?, read(b)?))) {
            return format!("{} to {}", len_number(a, mm), length(b, mm));
        }
        read(&self.should).map_or_else(|| self.should.clone(), |nm| length(nm, mm))
    }

    /// All of it in one line: `Track on A is 2 mil from pad R1.2 on B, the rule is 6 mil`.
    fn sentence(&self, mm: bool) -> String {
        let limit = self.should_be(mm);
        match (self.is, &self.pair) {
            (Some(is), Some((a, b))) => format!("{a} is {} from {b}, the rule is {limit}", length(is, mm)),
            (Some(is), None) if !limit.is_empty() => format!("{} is {}, the rule is {limit}", self.problem, length(is, mm)),
            _ => self.problem.clone(),
        }
    }

    pub fn message(&self) -> &str {
        self.raw["message"].as_str().unwrap_or_default()
    }

    /// The objects it names: to select, and to light up and zoom to.
    pub fn objects(&self, b: &pcb::Board, board: usize) -> (Vec<Sel>, HashSet<Owner>) {
        let part = |v: &Value| b.components.iter().find(|c| Some(c.designator.as_str()) == v["designator"].as_str());
        let sels: Vec<Sel> = self.raw["items"].as_array().into_iter().flatten().filter_map(|o| {
            if let Some(id) = o["item"].as_u64() {
                return b.items.iter().any(|i| i.id.0 == id).then_some(Sel::Board { board, id });
            }
            let (c, item) = if let Some(p) = o.get("pad") {
                let c = part(p)?;
                (c, c.footprint.items.iter().find(|i| matches!(&i.kind, pcb::Kind::Pad(x) if Some(x.name.as_str()) == p["pad"].as_str())).map(|i| i.id.0))
            } else {
                let p = o.get("part")?;
                (part(p)?, p["id"].as_u64().filter(|id| *id != 0))
            };
            Some(match item {
                Some(item) => Sel::Part { board, id: c.id.0, item },
                None => Sel::Board { board, id: c.id.0 },
            })
        }).collect();
        let ids = sels.iter().filter_map(super::query::owner).collect();
        (sels, ids)
    }
}

/// The classes as the Rules Editor names them, by the kind of violation, and the rules' own names.
struct Rules {
    class: HashMap<String, &'static str>,
    names: HashMap<String, Vec<String>>,
}

impl Rules {
    fn of(b: &pcb::Board) -> Self {
        let class = RuleKind::ALL.iter().filter_map(|k| Some((json!(coppercraft_drc::violation_kind(k)?).as_str()?.to_string(), kinds::label(k)))).collect();
        let mut names: HashMap<String, Vec<String>> = HashMap::new();
        for r in coppercraft_drc::effective_rules(b) {
            names.entry(kinds::label(&r.kind()).into()).or_default().push(format!("{} ({})", r.kind(), r.name()));
        }
        // The longest first: "Clearance (a) (b)" is not the rule "a".
        names.values_mut().for_each(|v| v.sort_by_key(|n| std::cmp::Reverse(n.len())));
        Self { class, names }
    }

    fn class(&self, kind: &str) -> String {
        match (kind, self.class.get(kind)) {
            ("pour_out_of_date", _) => kinds::label(&RuleKind::ModifiedPolygon).into(),
            ("no_net", _) => kinds::label(&RuleKind::UnRoutedNet).into(),
            (_, Some(name)) => (*name).into(),
            _ => humanize(kind),
        }
    }

    /// A message without its `Clearance (Name) 0.15mm: ` start: the rule, the value and the rest.
    fn split<'a>(&self, class: &str, message: &'a str) -> (Option<String>, &'a str, &'a str) {
        let hit = self.names.get(class).into_iter().flatten().find_map(|n| message.strip_prefix(n.as_str()).map(|rest| (n, rest)));
        let Some((name, rest)) = hit else { return (None, "", message) };
        let (value, tail) = rest.split_once(": ").unwrap_or(("", rest));
        let rule = name.split_once(" (").map(|(_, n)| n.trim_end_matches(')').to_string());
        (rule, value.trim(), tail)
    }
}

/// The first length a message gives as `0.090 mm`; an object's place is written `0.09mm`.
fn measured(text: &str) -> Option<Coord> {
    let mut last = "";
    for w in text.split(' ') {
        if w.trim_end_matches([',', ';', ':', '.']) == "mm" && let Ok(v) = last.parse::<f64>() {
            return Some((v * 1e6).round() as Coord);
        }
        last = w;
    }
    None
}

/// The objects of a board by what a check calls them.
struct Objects<'a> {
    b: &'a pcb::Board,
    items: HashMap<u64, &'a pcb::Item>,
    parts: HashMap<&'a str, &'a pcb::Component>,
}

impl<'a> Objects<'a> {
    fn of(b: &'a pcb::Board) -> Self {
        Self { b, items: b.items.iter().map(|i| (i.id.0, &**i)).collect(), parts: b.components.iter().map(|c| (c.designator.as_str(), &**c)).collect() }
    }

    fn net(&self, n: Option<pcb::NetId>) -> Option<&'a str> {
        self.b.net_name(n?)
    }

    /// An object as (name, net, layer): "pad C16.2", "track", "polygon GND".
    fn name(&self, o: &Value) -> Option<(String, Option<&'a str>, Option<pcb::Layer>)> {
        let words = |k: &pcb::Kind| match k {
            pcb::Kind::Text(t) => format!("text {:?}", t.text),
            pcb::Kind::Pour(p) if !p.name.is_empty() => format!("polygon {}", p.name),
            k => kind_name(k).to_lowercase(),
        };
        if let Some(i) = o["item"].as_u64() {
            let i = self.items.get(&i)?;
            return Some((words(&i.kind), self.net(i.net), kind_layer(&i.kind)));
        }
        let of = o.get("pad").or_else(|| o.get("part"))?;
        let c = self.parts.get(of["designator"].as_str()?)?;
        let side = |l: pcb::Layer| if c.placement.mirror { l.other_side(self.b.flip()) } else { l };
        if let Some(pad) = of["pad"].as_str() {
            let i = c.footprint.items.iter().find_map(|i| match &i.kind {
                pcb::Kind::Pad(p) if p.name == pad => Some((p, p.net.or(i.net))),
                _ => None,
            });
            return Some((format!("pad {}.{pad}", c.designator), i.and_then(|i| self.net(i.1)), i.map(|i| side(i.0.layer))));
        }
        let item = c.footprint.items.iter().find(|i| Some(i.id.0) == of["id"].as_u64());
        Some(match item {
            Some(i) => (format!("{} of {}", words(&i.kind), c.designator), None, kind_layer(&i.kind).map(side)),
            None => (c.designator.clone(), None, Some(if c.bottom() { pcb::Layer::Copper(self.b.stack.copper_count().max(2) as u8 - 1) } else { pcb::Layer::Copper(0) })),
        })
    }
}

/// Every violation of a `pcb.drc` result of `b`, the waived ones last.
fn read(b: &pcb::Board, v: &Value) -> Vec<Found> {
    let (rules, objects) = (Rules::of(b), Objects::of(b));
    let copper = b.stack.copper_count();
    let one = |x: &Value| {
        let text = |key: &str| x[key].as_str().unwrap_or_default();
        let class = rules.class(text("kind"));
        let (rule, should, tail) = rules.split(&class, text("message"));
        let names: Vec<_> = x["items"].as_array().into_iter().flatten().map(|o| objects.name(o)).collect();
        let is = measured(tail);
        let on = |(name, net, _): &(String, Option<&str>, Option<pcb::Layer>)| net.map_or_else(|| name.clone(), |n| format!("{name} on {n}"));
        let pair = match names.as_slice() {
            [Some(a), Some(b)] if is.is_some() && !should.is_empty() => Some((capital(&on(a)), on(b))),
            _ => None,
        };
        let problem = match names.as_slice() {
            [Some(a), Some(b)] if text("kind") == "short" => format!("{} is touching {}", on(a), on(b)),
            [Some(a), Some(b)] if text("kind") == "unrouted" && tail.contains(" is not connected to ") => {
                let bare = |n: &(String, Option<&str>, _)| n.0.strip_prefix("pad ").unwrap_or(&n.0).to_string();
                format!("{} is not finished: {} is not joined to {}", a.1.or(b.1).unwrap_or("The net"), bare(b), bare(a))
            }
            [Some(a)] if text("kind") == "net_antenna" => format!("{} ends without joining anything", on(a)),
            [Some(a), Some(b)] if pair.is_some() => format!("{} and {}", on(a), on(b)),
            [Some(a)] if is.is_some() && !should.is_empty() => on(a),
            // The check names an object with its place and layer: what it is and its net will do.
            _ => names.iter().zip(x["objects"].as_array().into_iter().flatten()).fold(tail.to_string(), |t, (name, full)| match (name, full.as_str()) {
                (Some(name), Some(full)) => t.replacen(full, &on(name), 1),
                _ => t,
            }),
        };
        // What it is on: a pad or via that goes through says less than the track beside it.
        let layers = || names.iter().flatten().filter_map(|n| n.2);
        let layer = layers().find(|l| *l != pcb::Layer::MultiLayer).or_else(|| layers().next()).map(|l| view::layer_name(l, copper)).unwrap_or_default();
        Found {
            class,
            rule,
            // How to fix it stays in the full message, which the row shows on hover.
            problem: capital(problem.split("; ").next().unwrap_or(&problem)),
            pair,
            is,
            should: should.into(),
            layer,
            at: serde_json::from_value(x["at"].clone()).unwrap_or_default(),
            warning: x["severity"] == "warning",
            waived: x["reason"].as_str().map(String::from),
            raw: json!({"kind": x["kind"], "items": x["items"], "message": x["message"]}),
        }
    };
    ["violations", "waived"].iter().flat_map(|key| v[*key].as_array().into_iter().flatten()).map(one).collect()
}

impl Shell {
    /// Keep what pcb.drc found on `board` for the PCB Rules and Violations panel and for Messages.
    pub(super) fn found_keep(&mut self, board: usize, seen: &super::Seen, v: &Value) {
        let Some(b) = seen.board(board) else { return };
        let rules = Rules::of(b);
        let mut classes = BTreeMap::new();
        for (kind, n) in v["kinds"].as_object().into_iter().flatten() {
            *classes.entry(rules.class(kind)).or_default() += n.as_u64().unwrap_or(0) as usize;
        }
        let serial = self.pn.checked.as_ref().map_or(0, |c| c.serial) + 1;
        let found = read(b, v);
        let waived = found.iter().filter(|f| f.waived.is_some()).count();
        self.pn.checked = Some(Rc::new(Checked { board, edits: seen.edits, serial, secs: crate::shell::msgs::now(), found, waived, classes }));
    }

    /// The violations of the last check in words, by the message pcb.drc gave.
    pub(in crate::shell) fn found_words(&self, board: usize) -> HashMap<String, String> {
        let mm = self.units_mm;
        let list = self.pn.checked.as_ref().filter(|c| c.board == board);
        list.into_iter().flat_map(|c| &c.found).map(|f| {
            (f.message().to_string(), f.sentence(mm))
        }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_violation_says_what_is_wrong_what_was_measured_and_what_the_rule_asks_for() {
        let mut s = coppercraft_engine::session();
        for (id, p) in [
            ("pcb.board.add", json!({"name": "T"})),
            ("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["40mm", "30mm"]})),
            ("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["5mm", "5mm"], ["15mm", "5mm"]], "width": "0.2mm", "net": "A"})),
            ("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["5mm", "5.25mm"], ["15mm", "5.25mm"]], "width": "0.2mm", "net": "B"})),
            ("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["20mm", "5mm"], ["30mm", "5mm"]], "width": "0.01mm", "net": "A"})),
            ("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["20mm", "15mm"], ["30mm", "15mm"]], "width": "0.2mm", "net": "A"})),
            ("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["25mm", "12mm"], ["25mm", "18mm"]], "width": "0.2mm", "net": "B"})),
            ("pcb.place.pad", json!({"board": 0, "at": ["5mm", "25mm"], "net": "OPEN"})),
            ("pcb.place.pad", json!({"board": 0, "at": ["35mm", "25mm"], "net": "OPEN"})),
        ] {
            s.run(id, p).unwrap();
        }
        let v = s.run("pcb.drc", json!({"board": 0, "limit": 0})).unwrap();
        let list = read(&s.project.boards[0], &v);
        let of = |class: &str| list.iter().find(|f| f.class == class).unwrap_or_else(|| panic!("no {class}: {v}"));
        let near = of("Clearance");
        assert_eq!((near.problem.as_str(), near.is, near.layer.as_str()), ("Track on A and track on B", Some(50_000), "Top Layer"));
        assert!(near.rule.is_some() && near.should_be(true).ends_with(" mm"), "{}", near.message());
        assert_eq!(near.sentence(true), format!("Track on A is 0.05 mm from track on B, the rule is {}", near.should_be(true)));
        assert_eq!(near.objects(&s.project.boards[0], 0).0.len(), 2);
        let thin = of("Width");
        assert_eq!((thin.problem.as_str(), thin.is), ("Track on A", Some(10_000)));
        assert!(!thin.should_be(false).is_empty(), "{}", thin.message());
        let short = of("Short-Circuit");
        assert!(short.problem.starts_with("Track on ") && short.problem.contains(" is touching track on "), "{}", short.problem);
        let open = of("Un-Routed Net");
        assert!(open.problem.starts_with("OPEN is not finished: ") && open.problem.contains(" is not joined to "), "{}", open.problem);
        let stub = of("Net Antennae");
        assert!(stub.problem.starts_with("Track on ") && stub.problem.ends_with(" ends without joining anything") && stub.is.is_none(), "{}", stub.problem);
    }

    #[test]
    fn a_limit_shows_in_the_units_of_the_board() {
        let f = |should: &str| Found { class: String::new(), rule: None, problem: String::new(), pair: None, is: None, should: should.into(), layer: String::new(), at: Point::default(), warning: false, waived: None, raw: Value::Null };
        assert_eq!(f("0.15mm").should_be(false), "5.91 mil");
        assert_eq!(f("min 0.1mm").should_be(true), "min 0.1 mm");
        assert_eq!(f("0.1mm..0.3mm").should_be(true), "0.1 to 0.3 mm");
        assert_eq!(f("").should_be(true), "");
    }
}
