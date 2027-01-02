//! Nets as KiCad makes and names them ([`NetScope::KiCad`](crate::NetScope::KiCad)), so that a
//! KiCad project has the same nets here. The rules come from running KiCad on small sheets:
//!
//! - One name on a sheet is one net, whatever carries it: a net label, a port (hierarchical label),
//!   an off-sheet connector (global label), a power port or a hidden power pin. Capitals count.
//! - Global labels, power ports and hidden power pins join on every sheet. A sheet entry joins only
//!   the port of exactly its name on the sheet below.
//! - A bus is `D[0..7]`, or a group `{SDA SCL}` or `USB{DP DM}` (nets `USB.DP` and `USB.DM`). Two
//!   ranges on one bus join place by place, a group by the names of its members.
//! - A net is called by its strongest name, with the path of its sheet in front unless it is global.
//!   A net of a bus takes the name it has in the strongest name of the bus, on whichever sheet that
//!   is, before the labels on the wires that leave the bus. Only names that count everywhere, and
//!   labels on sheets the bus does not reach, compete with it.
//! - Of names that count alike, a power port goes before a hidden pin on its sheet, then the name on
//!   the highest of the sheets that entries join. Sheets joined only by a name that counts everywhere
//!   are then equals: the first by the alphabet names the net.
//! - A part that is not on the board joins its wires but does not name a net.
//! - With more than one top sheet, each one's name is the first step of its paths.

use crate::joints::{self, Joints};
use crate::{MAX_BUS, Net, NetIssue, Netlist, PinRef, Uf, Unsure, channels, child_sheet, directives, entry_point, port_ends};
use coppercraft_model::contact::Lines;
use coppercraft_model::geom::Point;
use coppercraft_model::sch::{Component, Kind, Pin, PortIo, Sheet, SheetSymbol, unit_letters};
use coppercraft_model::{Id, Param, Project};
use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The project parameters that hold KiCad's bus aliases: `BusAlias.USB` is the members of `USB`,
/// with spaces between them.
pub const ALIAS_PARAM: &str = "BusAlias.";

/// The sheet parameter with KiCad's name of a top sheet, where the project has more than one.
pub const TOP_PARAM: &str = "TopSheetName";

/// The project parameters that say what a text variable in the name of a net stands for in one use of
/// a sheet: `SheetText.12/34.CH`, where 12 and 34 are the sheet symbols that lead to it. Only for
/// what differs by use, and not for `SHEETNAME` and `SHEETPATH`, which are known here.
pub const TEXT_PARAM: &str = "SheetText.";

/// What a name is on, weakest first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Rank {
    Entry,
    Port,
    Label,
    /// A hidden power pin.
    Pin,
    Power,
    Global,
}

impl Rank {
    fn everywhere(self) -> bool {
        self >= Rank::Pin
    }

    /// A pin counts as much as a power port on another sheet.
    fn level(self) -> Rank {
        if self == Rank::Pin { Rank::Power } else { self }
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
    /// A name on one compiled sheet.
    Sheet(usize, String),
    Global(String),
    /// One net of the bus that a node (a port or a sheet entry) carries.
    Member(usize, usize),
}

/// The nets of a bus: each one's name, and its name inside a group.
#[derive(Debug, Clone, PartialEq, Default)]
struct Bus {
    range: bool,
    members: Vec<(String, String)>,
}

type Aliases<'a> = HashMap<&'a str, Vec<&'a str>>;

fn aliases(project: &Project) -> Aliases<'_> {
    project.params.iter().filter_map(|p| Some((p.name.strip_prefix(ALIAS_PARAM)?, p.value.split_whitespace().collect()))).collect()
}

/// `D[0..7]`, which counts up whichever way it is written.
fn range(name: &str) -> Option<Vec<String>> {
    let (prefix, rest) = name.strip_suffix(']')?.rsplit_once('[')?;
    let (a, b) = rest.split_once("..")?;
    let (a, b): (i64, i64) = (a.parse().ok()?, b.parse().ok()?);
    (!prefix.is_empty() && a.abs_diff(b) < MAX_BUS).then(|| (a.min(b)..=a.max(b)).map(|i| format!("{prefix}{i}")).collect())
}

/// The prefix and members of `USB{DP DM}`. The braces of `~{RST}`, `^{2}` and `_{IN}` are only how a
/// text is drawn, and those of `${NAME}` are a variable's.
fn braces(name: &str) -> Option<(&str, Vec<&str>)> {
    let inner = name.strip_suffix('}')?;
    let marks = |c: char| matches!(c, '~' | '^' | '_' | '$');
    let open = inner.match_indices('{').map(|m| m.0).find(|&i| !inner[..i].ends_with(marks))?;
    let (mut depth, mut from, mut out) = (0i32, open + 1, vec![]);
    for (i, c) in inner.char_indices().skip_while(|x| x.0 <= open) {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            ' ' if depth == 0 => {
                out.push(&inner[from..i]);
                from = i + 1;
            }
            _ => {}
        }
        if depth < 0 {
            return None;
        }
    }
    if depth != 0 {
        return None;
    }
    out.push(&inner[from..]);
    out.retain(|m| !m.is_empty());
    Some((&inner[..open], out))
}

/// The bus that `name` stands for; `None` for the name of one net.
fn bus(name: &str, aliases: &Aliases) -> Option<Bus> {
    if let Some(members) = range(name) {
        return Some(Bus { range: true, members: members.into_iter().map(|m| (m.clone(), m)).collect() });
    }
    let (prefix, listed) = braces(name)?;
    let dot = if prefix.is_empty() { "" } else { "." };
    let listed = listed.into_iter().flat_map(|m| aliases.get(m).cloned().unwrap_or_else(|| vec![m]));
    let members = listed.flat_map(|m| range(m).unwrap_or_else(|| vec![m.to_string()])).take(MAX_BUS as usize).map(|m| (format!("{prefix}{dot}{m}"), m)).collect();
    Some(Bus { range: false, members })
}

/// The places in two buses that are one net where the buses meet.
fn matched(a: &Bus, b: &Bus) -> Vec<(usize, usize)> {
    if a.range && b.range {
        return (0..a.members.len().min(b.members.len())).map(|i| (i, i)).collect();
    }
    let at: HashMap<&str, usize> = b.members.iter().enumerate().map(|(i, m)| (m.1.as_str(), i)).collect();
    a.members.iter().enumerate().filter_map(|(i, m)| Some((i, *at.get(m.1.as_str())?))).collect()
}

struct Name {
    node: usize,
    rank: Rank,
    text: String,
    sheet: usize,
    /// A net label, port or power port drawn on its own, not a net of a bus or a hidden pin.
    drawn: bool,
    /// The net's name in the name of a bus.
    bus: bool,
    /// What its net is before the names that count everywhere join more to it.
    near: usize,
}

struct AtPin {
    node: usize,
    pin: PinRef,
    /// As KiCad has it in a net's name: `R1-OUT`, or `R1-OUT-Pad3` where `whole` or the name is
    /// not its own.
    called: String,
    whole: String,
    /// On a symbol that is only drawn, as a power flag.
    drawing: bool,
    on_board: bool,
}

/// A port or a sheet entry.
struct Way {
    sheet: usize,
    node: usize,
    name: String,
    /// The sheet an entry goes to.
    child: usize,
    bus: Option<Bus>,
}

#[derive(Default)]
struct Compiler<'a> {
    uf: Uf,
    keys: HashMap<Key, usize>,
    names: Vec<Name>,
    /// The nodes with a name that joins on every sheet, which is done last.
    everywhere: Vec<(usize, String)>,
    pins: Vec<AtPin>,
    ports: Vec<Way>,
    entries: Vec<Way>,
    items: Vec<(usize, Id, usize)>,
    port_nodes: Vec<(usize, Id, usize)>,
    entry_nodes: Vec<((usize, Id, usize), usize)>,
    /// Directives: the sheet, item, node, and the nodes of the bus each is on.
    sets: Vec<(usize, Id, usize, &'a [Param])>,
    on_blanket: HashSet<usize>,
    on_bus: BTreeMap<usize, Vec<usize>>,
    /// Points marked as not connected on purpose.
    unwired: Vec<usize>,
    sides: Vec<(usize, Point, usize, usize)>,
    loose: BTreeSet<(usize, Id)>,
    warnings: Vec<(Option<usize>, String)>,
    aliases: Aliases<'a>,
    /// Of each compiled sheet.
    places: Vec<Place>,
}

/// Where a compiled sheet is in KiCad's names.
#[derive(Default)]
struct Place {
    /// `/` for the top, `/Power/Buck/` below it.
    path: String,
    /// The text variables that differ in each use of a sheet, as `${NAME}`, and what they are here.
    vars: Vec<(String, String)>,
}

impl Place {
    /// A name with those variables filled in.
    fn fill<'b>(&self, text: &'b str) -> Cow<'b, str> {
        if !text.contains("${") { return text.into() }
        self.vars.iter().fold(text.to_string(), |t, (name, value)| t.replace(name, value)).into()
    }
}

/// What of a sheet is on wires and buses.
#[derive(Default)]
struct Drawn<'a> {
    wires: Vec<(usize, &'a [Point])>,
    buses: Vec<(usize, &'a [Point])>,
    points: Vec<(usize, Point, bool)>,
    junctions: Vec<Point>,
    labels: HashMap<usize, Id>,
    /// Pins that connect to nothing: where, and which.
    never: Vec<(Point, String)>,
    /// Every name of a bus: (node, rank, bus, name).
    bus_names: Vec<(usize, Rank, Bus, String)>,
}

/// The name KiCad calls a net by, for a net that is named after this pin.
fn library_name(p: &Pin) -> &str {
    p.own_name.as_deref().unwrap_or(&p.name)
}

impl<'a> Compiler<'a> {
    fn key(&mut self, key: Key) -> usize {
        *self.keys.entry(key).or_insert_with(|| self.uf.add())
    }

    /// Give `node` a name of sheet `si`, which joins what else has it.
    fn call(&mut self, node: usize, rank: Rank, si: usize, text: &str, drawn: bool) {
        if text.is_empty() {
            return;
        }
        let k = self.key(Key::Sheet(si, text.into()));
        self.uf.join(node, k);
        if rank.everywhere() {
            self.everywhere.push((node, text.into()));
        }
        self.names.push(Name { node, rank, text: text.into(), sheet: si, drawn, bus: false, near: 0 });
    }

    /// A label, port or power port at `at`: the name of a net or a bus.
    fn named(&mut self, d: &mut Drawn<'a>, rank: Rank, si: usize, text: &'a str, at: &[Point]) -> usize {
        let n = self.uf.add();
        d.points.extend(at.iter().map(|p| (n, *p, rank == Rank::Label)));
        let text = self.places[si].fill(text);
        match bus(&text, &self.aliases) {
            Some(b) => d.bus_names.push((n, rank, b, text.into_owned())),
            None => self.call(n, rank, si, &text, true),
        }
        n
    }

    fn component(&mut self, d: &mut Drawn<'a>, si: usize, c: &'a Component) {
        let here = || c.symbol.pins.iter().filter(|p| p.part == 0 || p.part == c.part);
        let mut same: HashMap<&str, usize> = HashMap::new();
        here().for_each(|p| *same.entry(library_name(p)).or_default() += 1);
        let unit = unit_letters(c);
        let (drawing, on_board) = (c.designator.starts_with('#'), c.attrs.kind.on_board());
        for pin in here() {
            let n = self.uf.add();
            let r = &c.designator;
            // A pin named by its own number has no name.
            let name = library_name(pin);
            let bare = name.is_empty() || name == pin.number;
            let said = name.replace(' ', "_");
            let whole = if bare { format!("{r}-Pad{}", pin.number) } else { format!("{r}{unit}-{said}-Pad{}", pin.number) };
            let called = if bare || same[name] > 1 { whole.clone() } else { format!("{r}{unit}-{said}") };
            self.pins.push(AtPin { node: n, pin: PinRef { designator: r.clone(), pin: pin.number.clone() }, called, whole, drawing, on_board });
            if let Some(net) = pin.power_net() {
                let net = self.places[si].fill(net).into_owned();
                self.call(n, Rank::Pin, si, &net, false);
            }
            // A pin of the kind that is never connected stays alone, whatever is drawn to it.
            if pin.no_connect {
                d.never.push((c.placement.apply(pin.hot()), format!("{r}.{}", pin.number)));
                continue;
            }
            // KiCad connects a hidden pin where it stands, too.
            d.points.push((n, c.placement.apply(pin.hot()), false));
        }
    }

    fn symbol(&mut self, project: &Project, d: &mut Drawn<'a>, si: usize, id: Id, ss: &'a SheetSymbol) {
        let child = child_sheet(project, ss).filter(|&c| c != si);
        if child.is_none() {
            self.warnings.push((Some(si), format!("sheet symbol {} on {}: no sheet to open (check its file name)", ss.name, project.sheets[si].name)));
        }
        for (k, e) in ss.entries.iter().enumerate() {
            let n = self.uf.add();
            self.entry_nodes.push(((si, id, k), n));
            d.points.push((n, entry_point(ss, e), false));
            // Its variables are those of the sheet below.
            let name = self.places[child.unwrap_or(si)].fill(&e.name).into_owned();
            let b = bus(&name, &self.aliases);
            match &b {
                Some(b) => d.bus_names.push((n, Rank::Entry, b.clone(), name.clone())),
                None => self.names.push(Name { node: n, rank: Rank::Entry, text: name.clone(), sheet: si, drawn: false, bus: false, near: 0 }),
            }
            if let Some(child) = child {
                self.entries.push(Way { sheet: si, node: n, name, child, bus: b });
            }
        }
    }

    fn sheet(&mut self, project: &'a Project, si: usize, sheet: &'a Sheet) {
        let mut d = Drawn::default();
        for item in &sheet.items {
            match &item.kind {
                Kind::Wire { points, .. } => {
                    let n = self.uf.add();
                    self.items.push((si, item.id, n));
                    d.wires.push((n, points));
                }
                Kind::Bus { points, .. } => d.buses.push((self.uf.add(), points)),
                Kind::Junction { at } => d.junctions.push(*at),
                Kind::Component(c) => self.component(&mut d, si, c),
                Kind::NetLabel(l) => {
                    let n = self.named(&mut d, Rank::Label, si, &l.text, &[l.at]);
                    self.items.push((si, item.id, n));
                    d.labels.insert(n, item.id);
                }
                Kind::PowerPort(p) => {
                    let n = self.uf.add();
                    d.points.push((n, p.at, false));
                    let net = self.places[si].fill(&p.net).into_owned();
                    self.call(n, Rank::Power, si, &net, true);
                    self.items.push((si, item.id, n));
                }
                Kind::Port(p) => {
                    let off = p.io == PortIo::OffSheet;
                    let n = self.named(&mut d, if off { Rank::Global } else { Rank::Port }, si, &p.name, &port_ends(p));
                    self.port_nodes.push((si, item.id, n));
                    if !off {
                        let name = self.places[si].fill(&p.name).into_owned();
                        self.ports.push(Way { sheet: si, node: n, child: 0, bus: bus(&name, &self.aliases), name });
                    }
                }
                Kind::SheetSymbol(ss) => self.symbol(project, &mut d, si, item.id, ss),
                Kind::ParameterSet(p) => {
                    let n = self.uf.add();
                    d.points.push((n, p.at, true));
                    self.sets.push((si, item.id, n, &p.params));
                    if directives::sets_a_blanket(sheet, p.at) {
                        self.on_blanket.insert(n);
                    }
                }
                Kind::NoErc { at, .. } => {
                    let n = self.uf.add();
                    d.points.push((n, *at, true));
                    self.unwired.push(n);
                }
                _ => {}
            }
        }
        self.contacts(si, sheet, &d);
    }

    fn contacts(&mut self, si: usize, sheet: &Sheet, d: &Drawn) {
        let Joints { names_net, corner_on_side, contacts, .. } = joints::on_sheet(sheet, &d.wires, &d.points, &d.junctions, |a, b, _| self.uf.join(a, b));
        self.sides.extend(corner_on_side.into_iter().map(|(at, n, m)| (si, at, n, m)));
        for (at, pin) in &d.never {
            if contacts.wires.hit(*at) {
                self.warnings.push((Some(si), format!("pin {pin} is of the unconnected kind, so the wire to it joins nothing; take the wire away, or give the symbol's pin another type")));
            }
        }
        let buses = Lines::new(d.buses.iter().copied());
        for (n, e) in joints::ends(&d.buses) {
            buses.joined(e, Some(n)).into_iter().for_each(|m| self.uf.join(n, m));
        }
        for &j in &d.junctions {
            let hit: Vec<usize> = buses.through(j).collect();
            hit.windows(2).for_each(|w| self.uf.join(w[0], w[1]));
        }
        let named: HashSet<usize> = d.bus_names.iter().map(|b| b.0).collect();
        let sets: HashSet<usize> = self.sets.iter().filter(|s| s.0 == si).map(|s| s.2).collect();
        for &(n, p, _) in &d.points {
            if let Some(id) = d.labels.get(&n) && !names_net[&p] && !buses.near(p, None) {
                self.loose.insert((si, *id));
            }
            if named.contains(&n) || sets.contains(&n) && !self.on_blanket.contains(&n) {
                for b in buses.joined(p, None) {
                    self.uf.join(n, b);
                }
            }
        }
        self.buses(si, d, &sets);
    }

    /// The nets of every bus of a sheet.
    fn buses(&mut self, si: usize, d: &Drawn, sets: &HashSet<usize>) {
        let mut on: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (i, b) in d.bus_names.iter().enumerate() {
            on.entry(self.uf.find(b.0)).or_default().push(i);
        }
        for mut here in on.into_values() {
            here.sort_by_key(|&i| (Reverse(d.bus_names[i].1), d.bus_names[i].3.as_str()));
            let first = &d.bus_names[here[0]];
            for &i in &here {
                let (node, rank, bus, _) = &d.bus_names[i];
                // The nets of a sheet entry have the names of the bus, where that has one.
                let names = i == here[0] || *rank > Rank::Entry;
                for (k, (full, _)) in bus.members.iter().enumerate() {
                    let m = self.key(Key::Member(*node, k));
                    if names {
                        self.call(m, *rank, si, full, false);
                        if let Some(n) = self.names.last_mut() {
                            n.bus = true;
                        }
                    }
                }
                for (a, b) in matched(&first.2, bus) {
                    let (a, b) = (self.key(Key::Member(first.0, a)), self.key(Key::Member(*node, b)));
                    self.uf.join(a, b);
                }
            }
            let root = self.uf.find(first.0);
            for &s in sets {
                if self.uf.find(s) == root {
                    let nets = (0..first.2.members.len()).map(|k| self.key(Key::Member(first.0, k))).collect();
                    self.on_bus.insert(s, nets);
                }
            }
        }
    }

    /// Sheet entries onto the ports of the sheets below.
    fn go_down(&mut self, project: &Project) {
        let (ports, entries) = (std::mem::take(&mut self.ports), std::mem::take(&mut self.entries));
        let mut at: HashMap<(usize, &str), Vec<&Way>> = HashMap::new();
        ports.iter().for_each(|p| at.entry((p.sheet, p.name.as_str())).or_default().push(p));
        for e in &entries {
            let Some(below) = at.get(&(e.child, e.name.as_str())) else {
                self.warnings.push((Some(e.sheet), format!("sheet entry {} on {} has no port {} on sheet {}", e.name, project.sheets[e.sheet].name, e.name, project.sheets[e.child].name)));
                continue;
            };
            for p in below {
                self.uf.join(e.node, p.node);
                for k in 0..e.bus.as_ref().map_or(0, |b| b.members.len()) {
                    let (a, b) = (self.key(Key::Member(e.node, k)), self.key(Key::Member(p.node, k)));
                    self.uf.join(a, b);
                }
            }
        }
    }

    fn join_everywhere(&mut self) {
        for n in &mut self.names {
            n.near = self.uf.find(n.node);
        }
        for (node, text) in std::mem::take(&mut self.everywhere) {
            let g = self.key(Key::Global(text));
            self.uf.join(node, g);
        }
    }
}

fn places(design: &channels::Design) -> Vec<Place> {
    let sheets = &design.project.sheets;
    let symbols: HashMap<u64, (&str, usize)> = sheets.iter().enumerate().flat_map(|(si, s)| s.items.iter().map(move |i| (si, i))).filter_map(|(si, i)| if let Kind::SheetSymbol(s) = &i.kind { Some((i.id.0, (channels::symbol_name(&s.name), si))) } else { None }).collect();
    let step = |s: &str| {
        let (id, number) = s.split_once(':').unwrap_or((s, ""));
        let (name, on) = id.parse().ok().and_then(|id: u64| symbols.get(&id).copied())?;
        Some((format!("{name}{number}"), on))
    };
    let mut texts: HashMap<&str, Vec<(&str, &str)>> = HashMap::new();
    for p in &design.project.params {
        if let Some((path, name)) = p.name.strip_prefix(TEXT_PARAM).and_then(|n| n.split_once('.')) {
            texts.entry(path).or_default().push((name, &p.value));
        }
    }
    design.instances.iter().enumerate().map(|(si, i)| {
        let steps: Vec<(String, usize)> = i.path.split('/').filter_map(step).collect();
        let top = coppercraft_model::param(&sheets[steps.first().map_or(si, |s| s.1)].params, TOP_PARAM);
        let path = top.into_iter().chain(steps.iter().map(|s| s.0.as_str())).map(|s| format!("{s}/")).collect::<String>();
        let path = format!("/{path}");
        let name = steps.last().map(|s| s.0.as_str()).or(top).unwrap_or("Root");
        let mut vars = vec![("${SHEETNAME}".to_string(), name.to_string()), ("${SHEETPATH}".to_string(), path.clone())];
        vars.extend(texts.get(i.path.as_str()).into_iter().flatten().map(|(name, value)| (format!("${{{name}}}"), (*value).to_string())));
        Place { path, vars }
    }).collect()
}

/// The pins and names on one net.
#[derive(Default)]
struct Group<'a> {
    pins: Vec<&'a AtPin>,
    names: Vec<&'a Name>,
    unwired: bool,
}

/// The name KiCad gives a net with no name of its own.
fn from_pins(g: &Group) -> String {
    let real: Vec<&&AtPin> = g.pins.iter().filter(|p| !p.drawing).collect();
    let pins: Vec<&&AtPin> = if real.is_empty() { g.pins.iter().collect() } else { real };
    if g.unwired || pins.len() < 2 {
        return format!("unconnected-({})", pins.iter().map(|p| p.whole.as_str()).min().unwrap_or(""));
    }
    let on_board = pins.iter().any(|p| p.on_board);
    let best = pins.iter().filter(|p| p.on_board == on_board).map(|p| (p.called == p.whole, p.called.as_str())).min();
    format!("Net-({})", best.map_or("", |b| b.1))
}

/// The name of those on a net that KiCad calls it by. `place` is how deep a name's sheet is, and the
/// name with its path.
fn strongest<'a>(names: &[&'a Name], place: impl Fn(&Name) -> (usize, String)) -> Option<&'a Name> {
    let mut near: BTreeMap<usize, Vec<&Name>> = BTreeMap::new();
    names.iter().for_each(|n| near.entry(n.near).or_default().push(n));
    near.values().filter_map(|names| strongest_near(names, &place)).min_by_key(|(rank, n)| (Reverse(*rank), place(n).1)).map(|(_, n)| n)
}

/// The same for the names that are on one net by wires, buses, sheet entries and names on one sheet.
fn strongest_near<'a>(names: &[&'a Name], place: impl Fn(&Name) -> (usize, String)) -> Option<(Rank, &'a Name)> {
    let ports: HashSet<usize> = names.iter().filter(|n| n.rank == Rank::Power).map(|n| n.sheet).collect();
    let names: Vec<&Name> = names.iter().copied().filter(|n| n.rank != Rank::Pin || !ports.contains(&n.sheet)).collect();
    let best = |of: &mut dyn Iterator<Item = (Rank, &'a Name)>| of.min_by_key(|(rank, n)| (Reverse(rank.level()), place(n))).map(|(rank, n)| (rank.level(), n));
    let Some((rank, bus)) = best(&mut names.iter().filter(|n| n.bus).map(|n| (n.rank, *n))) else { return best(&mut names.iter().map(|n| (n.rank, *n))) };
    let reached: HashSet<usize> = names.iter().filter(|n| n.bus).map(|n| n.sheet).collect();
    let others = names.iter().filter(|n| !n.bus && (n.rank.everywhere() || !reached.contains(&n.sheet)));
    best(&mut others.map(|n| (n.rank, *n)).chain([(rank.max(Rank::Label), bus)]))
}

/// The names drawn on one net that differ on the sheet of its own name.
fn other_names(best: &Name, names: &[&Name]) -> Vec<String> {
    let same = |n: &&&Name| n.drawn && n.sheet == best.sheet && n.rank > Rank::Entry && n.text != best.text;
    names.iter().filter(same).map(|n| n.text.clone()).collect::<BTreeSet<_>>().into_iter().collect()
}

/// A free name for a net whose name another already took, give or take capitals; None while the
/// name is still free itself.
fn renamed(base: &str, taken: &mut HashMap<String, usize>) -> Option<String> {
    let times = taken.entry(base.to_lowercase()).or_default();
    *times += 1;
    if *times < 2 {
        return None;
    }
    let mut n = *times;
    loop {
        let candidate = format!("{base}_{n}");
        let slot = taken.entry(candidate.to_lowercase()).or_default();
        if *slot == 0 {
            *slot = 1;
            return Some(candidate);
        }
        n += 1;
    }
}

pub(crate) fn netlist_of(design: &channels::Design) -> Netlist {
    let project = &*design.project;
    let mut c = Compiler { aliases: aliases(project), places: places(design), warnings: design.issues.iter().map(|i| (None, i.message.clone())).collect(), ..Default::default() };
    for (si, sheet) in project.sheets.iter().enumerate() {
        c.sheet(project, si, sheet);
    }
    c.go_down(project);
    c.join_everywhere();
    let Compiler { mut uf, names, pins, items, port_nodes, entry_nodes, sets, on_blanket, on_bus, unwired, sides, loose, mut warnings, places, .. } = c;

    let mut groups: BTreeMap<usize, Group> = BTreeMap::new();
    for p in &pins {
        groups.entry(uf.find(p.node)).or_default().pins.push(p);
    }
    for n in &names {
        if let Some(g) = groups.get_mut(&uf.find(n.node)) {
            g.names.push(n);
        }
    }
    for n in unwired {
        if let Some(g) = groups.get_mut(&uf.find(n)) {
            g.unwired = true;
        }
    }
    let full = |n: &Name| if n.rank.everywhere() { n.text.clone() } else { format!("{}{}", places[n.sheet].path, n.text) };
    let deep = |n: &Name| places[n.sheet].path.matches('/').count();
    let mut about = HashMap::new();
    let mut taken: HashMap<String, usize> = HashMap::new();
    let mut root_name: HashMap<usize, String> = HashMap::new();
    let mut nets = vec![];
    for (root, g) in &groups {
        let best = strongest(&g.names, |n| (deep(n), full(n)));
        let base = best.map_or_else(|| from_pins(g), &full);
        // Net names here are one whatever their capitals.
        let mut name = base.clone();
        if let Some(other) = renamed(&base, &mut taken) {
            warnings.push((best.map(|n| n.sheet), format!("two separate nets are named {base}, give or take capitals, so one is called {other}; rename one of them")));
            about.insert(warnings[warnings.len() - 1].1.clone(), (NetIssue::Duplicate, other.clone()));
            name = other;
        }
        if let Some(best) = best && let others = other_names(best, &g.names) && !others.is_empty() {
            warnings.push((Some(best.sheet), format!("net {name} also named {}", others.join(", "))));
            about.insert(warnings[warnings.len() - 1].1.clone(), (NetIssue::Names, name.clone()));
        }
        root_name.insert(*root, name.clone());
        nets.push(Net { name, pins: g.pins.iter().map(|p| p.pin.clone()).collect::<BTreeSet<_>>().into_iter().collect() });
    }
    nets.sort_by(|a, b| a.name.cmp(&b.name));
    let mut split = vec![];
    joints::split_pins(&nets, &mut split, &mut about);
    warnings.extend(split.into_iter().map(|w| (None, w)));

    let mut params: BTreeMap<String, Vec<Param>> = BTreeMap::new();
    let (mut directives, mut bus_directives) = (BTreeMap::new(), BTreeMap::new());
    for (si, id, node, ps) in &sets {
        if let Some(name) = root_name.get(&uf.find(*node)) {
            params.entry(name.clone()).or_default().extend(ps.iter().cloned());
            directives.insert((*si, *id), name.clone());
        } else if let Some(nets) = on_bus.get(node) {
            let nets: BTreeSet<String> = nets.iter().filter_map(|n| root_name.get(&uf.find(*n)).cloned()).collect();
            nets.iter().for_each(|n| params.entry(n.clone()).or_default().extend(ps.iter().cloned()));
            bus_directives.insert((*si, *id), nets.into_iter().collect());
        } else if !on_blanket.contains(node) {
            warnings.push((Some(*si), format!("a parameter set ({}) touches no net; put its tip on a wire", ps.iter().map(|p| format!("{}={}", p.name, p.value)).collect::<Vec<_>>().join(", "))));
        }
    }
    let mut said = HashSet::new();
    warnings.retain(|(si, w)| si.is_none_or(|si| said.insert((design.instances.get(si).map(|i| i.sheet), w.clone()))));
    let warnings: Vec<String> = warnings.into_iter().map(|(_, w)| w).collect();

    let wire: HashMap<usize, Id> = items.iter().map(|i| (i.2, i.1)).collect();
    let mut unsure: Vec<Unsure> = sides.into_iter().filter(|s| uf.find(s.2) != uf.find(s.3)).map(|(sheet, at, a, b)| Unsure { sheet, at, corner: wire[&a], side: wire[&b] }).collect();
    unsure.dedup();
    Netlist {
        nets, warnings, about, loose_labels: loose, params, directives, bus_directives, unsure,
        entries: entry_nodes.into_iter().map(|(key, n)| (key, (uf.find(n), root_name.get(&uf.find(n)).cloned()))).collect(),
        port_groups: port_nodes.iter().map(|&(si, id, n)| ((si, id), uf.find(n))).collect(),
        items: items.into_iter().chain(port_nodes).filter_map(|(si, id, n)| Some(((si, id), root_name.get(&uf.find(n))?.clone()))).collect(),
        drawn: design.instances.iter().map(|i| i.sheet).collect(),
        first_channel: joints::first_channels(design),
        drawn_names: design.drawn_names(),
        ..Default::default()
    }
}
