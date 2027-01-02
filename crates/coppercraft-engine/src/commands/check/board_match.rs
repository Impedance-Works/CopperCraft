//! The board against the schematic: every part there, and every pad on the net of its pin. Parts
//! are paired by the link they carry and nets by their pins, so that a channel's own part names
//! and another name for a net are not taken for wrong wiring.

use crate::Session;
use crate::commands::{channels, choosefp, needs};
use coppercraft_connect::spelling::same;
use coppercraft_connect::{channels as compiled, variants::Index};
use coppercraft_model::{Project, pcb};
use serde_json::{Value, json};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Other names are listed one by one up to this many, then as one line.
const LISTED: usize = 10;

type Pin<'a> = (&'a str, &'a str);
/// The drawn designator of each channel part.
type Drawn = BTreeMap<String, String>;

/// A pad of a board part, with the nets (by their places in the two lists of names) it is on.
struct Pad<'a> {
    part: usize,
    name: &'a str,
    pin: Pin<'a>,
    board: Option<usize>,
    sheet: Option<usize>,
}

/// What differs, and the nets that only have another name on the board.
pub(super) struct Found {
    pub wrong: Vec<Value>,
    pub names: Vec<Value>,
}

/// `parts` are the parts the board should have; `sch_name` is the name on the sheets of a
/// panel copy's part or net.
pub(super) fn compare(s: &Session, p: &Project, b: &pcb::Board, parts: &Project, sch_name: &dyn Fn(&str) -> String) -> Found {
    let wants = channels::wanted(&compiled::expand(p));
    let index = Index::new(&compiled::parts(p));
    let sheets: BTreeSet<&str> = parts.sch_components().map(|(_, c)| c.designator.as_str()).collect();
    let is = pair_parts(b, &index, &sheets, sch_name);
    let mut wrong = missing(s, parts, &sheets, &is.iter().flatten().copied().collect());

    let netlist = coppercraft_connect::netlist(p);
    let on_sheet: HashMap<Pin, usize> = netlist.nets.iter().enumerate().flat_map(|(n, net)| net.pins.iter().map(move |x| ((x.designator.as_str(), x.pin.as_str()), n))).collect();
    let sheet_names: Vec<&str> = netlist.nets.iter().map(|n| n.name.as_str()).collect();
    let (net_of, board_names) = board_nets(b, sch_name);
    let pins = choosefp::pin_numbers(parts);
    let mut pads = pads(b, &is, &pins, &net_of, &on_sheet);
    forget_unconnected(&mut pads, &board_names, &netlist.drawn_names);
    let pairs = pair_nets(&pads, &board_names, &sheet_names);
    let mut off: HashMap<usize, Vec<&Pad>> = HashMap::new();
    for pad in pads.iter().filter(|x| x.board.and_then(|n| pairs[n]) != x.sheet || x.board.is_some() != x.sheet.is_some()) {
        off.entry(pad.part).or_default().push(pad);
    }

    for (k, c) in b.components.iter().enumerate() {
        let Some(d) = is[k] else {
            wrong.push(json!(format!("{} is on the board but not in the schematic{}", c.designator, from_nowhere(p, c).map(|w| format!(": its schematic part is {w}")).unwrap_or_default())));
            continue;
        };
        let want = wants.iter().find(|w| w.part.designator == d);
        if sch_name(&c.designator) != d && !want.is_some_and(|w| w.channel && is_channel_name(&c.designator, &w.drawn)) {
            wrong.push(json!(format!("{} on the board is called {d} in the schematic", c.designator)));
        }
        if let Some(off) = off.get(&k) {
            if let Some(why) = index.is_another(c).then(|| from_nowhere(p, c)).flatten() {
                wrong.push(json!(format!("{} on the board was made from a schematic part that is {why}, so it is compared with the {d} there is, which is another part", c.designator)));
            }
            wrong.extend(off.iter().map(|x| json!(format!("{} is on {} on the board but {} in the schematic", coppercraft_drc::names::pad_name(&c.designator, x.name), x.board.map_or("no net", |n| &board_names[n]), x.sheet.map_or("no net", |n| sheet_names[n])))));
        }
        // A field the board lacks is fine: the BOM takes the schematic's.
        for (name, old, new) in want.map(|w| coppercraft_outjob::behind(&c.params, &w.part)).unwrap_or_default() {
            let show = |v: &str| if v.is_empty() { "empty".to_string() } else { format!("`{v}`") };
            wrong.push(json!(format!("{}: {name} is {} on the board but {} in the schematic", c.designator, show(&old), show(&new))));
        }
    }
    Found { wrong, names: other_names(&pads, &pairs, (&board_names, &sheet_names), &netlist.drawn_names) }
}

/// The schematic part each board part is: the one it is linked to, else the one with its name if
/// no board part of another name is linked to that.
fn pair_parts<'a>(b: &pcb::Board, index: &'a Index, sheets: &BTreeSet<&'a str>, sch_name: &dyn Fn(&str) -> String) -> Vec<Option<&'a str>> {
    let linked: Vec<Option<&str>> = b.components.iter().map(|c| index.name_of(&c.part).filter(|d| sheets.contains(d))).collect();
    let names: Vec<String> = b.components.iter().map(|c| sch_name(&c.designator)).collect();
    let taken: HashSet<&str> = linked.iter().zip(&names).filter_map(|(d, name)| d.filter(|d| d != name)).collect();
    linked.iter().zip(&names).map(|(d, name)| d.or_else(|| sheets.get(name.as_str()).copied().filter(|d| !taken.contains(d)))).collect()
}

/// The schematic's parts that no board part is.
fn missing(s: &Session, parts: &Project, sheets: &BTreeSet<&str>, have: &HashSet<&str>) -> Vec<Value> {
    let lands = needs::Lands::new(s);
    sheets.iter().filter(|d| !d.ends_with('?') && !have.contains(*d)).filter_map(|d| {
        let (_, c) = parts.sch_components().find(|(_, c)| c.designator == *d)?;
        // Updating the board would not add one with no footprint: it has to be given one first.
        c.attrs.kind.on_board().then(|| json!(match lands.of(c) {
            None => format!("{}, so it is not on the board: {}", choosefp::lacking(c, d), needs::fix(s, d)),
            Some(_) => format!("{d} is in the schematic but not on the board"),
        }))
    }).collect()
}

/// Whether `name` can be a name Altium gives a channel's part drawn as `drawn` (R1, R1A, R1_CH1),
/// and is not the one CopperCraft gives another channel's (R1.2).
fn is_channel_name(name: &str, drawn: &str) -> bool {
    name.strip_prefix(drawn).is_some_and(|rest| !rest.starts_with(|x: char| x == '.' || x.is_ascii_digit())) || name.strip_suffix(drawn).is_some_and(|rest| rest.ends_with(|x: char| !x.is_alphanumeric()))
}

/// Where the schematic part is that Altium made board part `c` from, when the design has none.
fn from_nowhere(p: &Project, c: &pcb::Component) -> Option<String> {
    let id = c.unique_id.strip_prefix('\\')?.rsplit('\\').next()?;
    let id = id.split('@').next().unwrap_or(id);
    let on = p.sheets.iter().find(|s| s.items.iter().any(|i| matches!(&i.kind, coppercraft_model::sch::Kind::Component(c) if c.unique_id == id)));
    Some(match on {
        Some(sheet) => format!("on sheet {}, which is not used in the design in that place (no sheet symbol opens it there)", sheet.name),
        None => "on no sheet of this project (it was deleted, or its sheet is not listed in the project: add that sheet)".into(),
    })
}

/// The place of each board net in the list of their names on the sheets, which panel copies share.
fn board_nets(b: &pcb::Board, sch_name: &dyn Fn(&str) -> String) -> (Vec<usize>, Vec<String>) {
    let mut names: Vec<String> = vec![];
    let mut at: HashMap<String, usize> = HashMap::new();
    let of = b.nets.iter().map(|n| {
        let name = sch_name(&n.name);
        *at.entry(name.clone()).or_insert_with(|| { names.push(name); names.len() - 1 })
    }).collect();
    (of, names)
}

fn pads<'a>(b: &'a pcb::Board, is: &[Option<&'a str>], pins: &'a HashMap<String, BTreeSet<String>>, net_of: &[usize], on_sheet: &HashMap<Pin<'a>, usize>) -> Vec<Pad<'a>> {
    let mut out = vec![];
    for (part, c) in b.components.iter().enumerate() {
        let Some(d) = is[part] else { continue };
        let of = c.footprint.pins_of_pads(pins.get(d).into_iter().flatten().map(String::as_str));
        for i in &c.footprint.items {
            let pcb::Kind::Pad(pad) = &i.kind else { continue };
            let pin = (d, of.get(pad.name.as_str()).copied().unwrap_or(&pad.name));
            out.push(Pad { part, name: &pad.name, pin, board: pad.net.and_then(|n| net_of.get(n.0 as usize)).copied(), sheet: on_sheet.get(&pin).copied() });
        }
    }
    out
}

/// Altium gives a pin that is on nothing a net of its own (NetR1_2). It joins nothing, so a pad
/// on it is on no net, like its pin.
fn forget_unconnected(pads: &mut [Pad], board: &[String], drawn: &Drawn) {
    let mut pins: Vec<BTreeSet<Pin>> = vec![BTreeSet::new(); board.len()];
    for x in pads.iter() {
        if let Some(n) = x.board { pins[n].insert(x.pin); }
    }
    for x in pads.iter_mut().filter(|x| x.sheet.is_none()) {
        if x.board.is_some_and(|n| pins[n].len() == 1 && automatic(&board[n], &[x.pin], drawn)) { x.board = None }
    }
}

/// The schematic net each board net is, no two the same: the one with exactly its pins, else the
/// one with its name, else the one it shares most pins with, at least half of each. A pad whose
/// two nets are not such a pair is on the wrong net, so when none is, both sides join the same pins.
fn pair_nets(pads: &[Pad], board: &[String], sheet: &[&str]) -> Vec<Option<usize>> {
    let mut have: Vec<BTreeSet<Pin>> = vec![BTreeSet::new(); board.len()];
    let mut want: Vec<BTreeSet<Pin>> = vec![BTreeSet::new(); sheet.len()];
    let mut both: BTreeMap<(usize, usize), BTreeSet<Pin>> = BTreeMap::new();
    for x in pads {
        if let Some(n) = x.board { have[n].insert(x.pin); }
        if let Some(n) = x.sheet { want[n].insert(x.pin); }
        if let (Some(h), Some(w)) = (x.board, x.sheet) { both.entry((h, w)).or_default().insert(x.pin); }
    }
    let half = |h: usize, w: usize| 2 * both[&(h, w)].len() >= have[h].len().max(want[w].len());
    let mut order: Vec<(usize, usize)> = both.keys().copied().filter(|&(h, w)| same(&board[h], sheet[w]) || half(h, w)).collect();
    order.sort_by_cached_key(|&(h, w)| (Reverse(have[h] == want[w]), Reverse(same(&board[h], sheet[w])), Reverse(both[&(h, w)].len()), h, w));
    let (mut pairs, mut taken) = (vec![None; board.len()], vec![false; sheet.len()]);
    for (h, w) in order {
        if pairs[h].is_none() && !taken[w] { (pairs[h], taken[w]) = (Some(w), true) }
    }
    pairs
}

/// Whether `name` is the one a net without a label gets from one of its pins, by any name the
/// part has in a channel: NetR1_2, NetR1.1_2, NetR1A_2.
fn automatic(name: &str, pins: &[Pin], drawn: &Drawn) -> bool {
    let Some((d, pin)) = name.strip_prefix("Net").and_then(|n| n.rsplit_once('_')) else { return false };
    pins.iter().any(|(part, number)| same(pin, number) && (d.starts_with(part) || drawn.get(*part).is_some_and(|x| d.starts_with(x.as_str()))))
}

/// The pairs of nets with two names, unless nobody typed either. Those whose name on the sheet is
/// another net's on the board come first, each on its own line.
fn other_names(pads: &[Pad], pairs: &[Option<usize>], (board, sheet): (&[String], &[&str]), drawn: &Drawn) -> Vec<Value> {
    let mut pins: BTreeMap<usize, Vec<Pin>> = BTreeMap::new();
    for x in pads.iter().filter(|x| x.sheet.is_some()) {
        if let Some(h) = x.board.filter(|h| pairs[*h] == x.sheet) { pins.entry(h).or_default().push(x.pin) }
    }
    let (mut crossed, mut plain) = (vec![], vec![]);
    for (h, pins) in &pins {
        let Some(w) = pairs[*h] else { continue };
        let (old, new) = (board[*h].as_str(), sheet[w]);
        if same(old, new) || automatic(old, pins, drawn) && automatic(new, pins, drawn) { continue }
        if board.iter().enumerate().any(|(n, name)| n != *h && same(name, new)) {
            crossed.push(json!(format!("{old} on the board is called {new} in the schematic, and the board has another net called {new}: rules and net classes go by name, so those for {new} now apply to the wrong copper")));
        } else {
            plain.push((old, new));
        }
    }
    if plain.len() > LISTED {
        let some: Vec<String> = plain.iter().take(LISTED).map(|(old, new)| format!("{old} is {new}")).collect();
        crossed.push(json!(format!("{} nets have another name on the board than in the schematic: {} and {} more", plain.len(), some.join(", "), plain.len() - LISTED)));
    } else {
        crossed.extend(plain.iter().map(|(old, new)| json!(format!("{old} on the board is called {new} in the schematic"))));
    }
    crossed
}
