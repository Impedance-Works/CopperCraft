//! Multi-channel design: a sheet that several sheet symbols open, or one that a symbol named
//! `Repeat(Name, First, Last)` repeats, is compiled once per use.
//!
//! The drawing keeps one copy of the sheet and its parts (R1). [`expand`] makes the compiler's
//! view: one sheet per channel, whose parts are called component.channel (R1.1, R1.2; nested
//! R1.2.1 is channel 1 inside channel 2), or as an Altium project's own format says
//! ([`crate::channel_names`]). A sheet used once keeps its plain names. The first
//! channel of a sheet stays at the drawn sheet's index and further channels follow after the
//! drawn sheets, so (sheet, item id) of a drawn object always means its first channel.

use crate::channel_names::{Channel, usable_format};
use crate::{child_sheet, compiled, top};
use coppercraft_model::sch::{Component, Kind, SheetSymbol};
use coppercraft_model::{pcb, Id, Project};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The most sheets a design may compile to; a mistyped range must not eat the memory.
pub const MAX_SHEETS: usize = 4096;

/// One compiled sheet: a use of a drawn sheet.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Instance {
    /// The drawn sheet, as an index into the project's sheets.
    pub sheet: usize,
    /// What its designators end in, and its nets in a design made here: `.2`, `.1.2` when nested,
    /// empty for a sheet used once.
    pub suffix: String,
    /// What its nets end in on a board from Altium: [`ROOM`] and the room for each repeated
    /// level (written `_<room>`), or empty for a sheet used once.
    pub net_suffix: String,
    /// The channel, where the project's own format names its parts.
    pub channel: Option<Channel>,
    /// The sheet symbols that lead here from the top, by item id (`12/40:3` is channel 3 of the
    /// Repeat symbol 40, inside symbol 12). It stays the same when symbols move or are added.
    pub path: String,
    /// The parts with a name of their own in this channel, by their drawn designator
    /// ([`coppercraft_model::sch::PartAttrs::channels`]).
    pub names: BTreeMap<String, String>,
}

impl Instance {
    /// The key of the part drawn as item `id` on this sheet: what [`pcb::Component::part`] holds.
    pub fn key(&self, id: Id) -> String {
        if self.path.is_empty() { id.0.to_string() } else { format!("{}/{}", self.path, id.0) }
    }
}

/// Something wrong with the repeats, on the sheet symbol to fix. The symbol is left out of the
/// compiled design.
#[derive(Debug, Clone, PartialEq)]
pub struct Issue {
    pub sheet: usize,
    pub id: Id,
    pub message: String,
    pub fix: String,
    /// Two symbols that make the same channel.
    pub clash: bool,
}

/// Which channel of its `Repeat(...)` symbol a compiled sheet symbol is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Repeat {
    pub index: i64,
    pub first: i64,
    pub last: i64,
}

/// The project as the compiler sees it: compile masks left out, repeated sheets written out.
pub struct Design<'a> {
    pub project: Cow<'a, Project>,
    /// One per sheet of `project`.
    pub instances: Vec<Instance>,
    pub issues: Vec<Issue>,
    /// The channel of each compiled symbol of a Repeat, by (sheet, index in its items).
    pub repeats: HashMap<(usize, usize), Repeat>,
    /// The drawn designator (R1) of every part that has a channel name (R1.2).
    pub drawn: BTreeMap<String, String>,
}

impl Design<'_> {
    /// Every channel of a drawn sheet, first channel first, as indexes into `project.sheets`.
    pub fn uses(&self, drawn: usize) -> impl Iterator<Item = usize> + '_ {
        self.instances.iter().enumerate().filter(move |(_, i)| i.sheet == drawn).map(|(k, _)| k)
    }
    /// What a drawn designator is called in each channel of its sheet.
    pub fn designators(&self, drawn: usize, designator: &str) -> Vec<String> {
        self.uses(drawn).map(|k| self.instances[k].name(designator)).collect()
    }
    /// Whether any sheet is there more than once, or could be (its parts have channel names).
    pub fn repeated(&self) -> bool {
        self.instances.iter().any(|i| !i.suffix.is_empty())
    }
    /// The drawn designator (R1) of every part that has a channel name (R1.2).
    pub fn drawn_names(&self) -> BTreeMap<String, String> {
        self.drawn.clone()
    }
    /// The channel names (R1.1, R1.2) of every drawn part that has them, by drawn designator. A
    /// name that a part outside the channels has as well is left out.
    pub fn channels_of(&self) -> BTreeMap<String, Vec<String>> {
        let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (n, d) in self.drawn_names() {
            out.entry(d).or_default().push(n);
        }
        out.retain(|d, _| !self.project.sch_components().any(|(_, c)| c.designator == *d));
        out
    }
    /// What ties a board part to the part `id` on compiled sheet `sheet`: the sheet symbols above
    /// it and the part, by item id. Moving, renaming or adding symbols does not change it.
    pub fn link(&self, sheet: usize, id: Id) -> String {
        link(&self.instances[sheet].path, id)
    }
}

/// The key of every part of a compiled design, by designator: what [`pcb::Component::part`]
/// holds. The units of a part are one part: it is known by the lowest. A designator that two
/// parts have is left out: it does not say which one.
pub fn part_keys(d: &Design) -> BTreeMap<String, String> {
    let index = crate::variants::Index::new(d);
    index.parts().filter(|(d, _)| !index.is_shared(d)).map(|(d, k)| (d.to_string(), k.to_string())).collect()
}

/// The keys of the parts with each unique id.
pub(crate) fn parts_by_uid<'a>(d: &'a Design, index: &crate::variants::Index) -> HashMap<&'a str, BTreeSet<String>> {
    let mut out: HashMap<&str, BTreeSet<String>> = HashMap::new();
    for (sheet, i) in d.project.sheets.iter().zip(&d.instances) {
        for item in &sheet.items {
            if let Kind::Component(c) = &item.kind && !c.unique_id.is_empty() {
                out.entry(&c.unique_id).or_default().insert(index.part_of(&i.key(item.id)).to_string());
            }
        }
    }
    out
}

/// Give each part of `board` that has no key the one of its schematic part: the one its unique id
/// names (a channel link, or Altium's id as the last step of its path) when only one part has it,
/// else the one with its designator, unless Altium's ids say that is another part. A part called as
/// it is drawn (R1), on a sheet used several times since, is its first channel that the board does
/// not have, as Update PCB makes it. `d` is [`parts`] of the project.
pub fn key_board(d: &Design, board: &mut pcb::Board) {
    let index = crate::variants::Index::new(d);
    let by_uid = parts_by_uid(d, &index);
    let linked = |c: &pcb::Component| by_uid.get(c.unique_id.as_str()).or_else(|| by_uid.get(c.unique_id.rsplit('\\').next()?));
    let first_free = |c: &pcb::Component, board: &pcb::Board| {
        // A link or an Altium path that led nowhere says it is a channel that is not here.
        let names = index.channels(&c.designator).iter().filter(|_| linked_item(&c.unique_id).is_none() && !c.unique_id.starts_with('\\'));
        names.filter_map(|n| Some((n, index.key(n)?))).find(|(n, key)| !board.components.iter().any(|o| o.designator == **n || o.part == *key)).map(|(_, key)| key.to_string())
    };
    for k in 0..board.components.len() {
        let c = &board.components[k];
        if !c.part.is_empty() {
            continue;
        }
        let key = match linked(c) {
            Some(keys) if keys.len() == 1 => keys.first().cloned(),
            _ => index.key(&c.designator).filter(|_| !index.is_shared(&c.designator) && !index.is_another(c)).map(str::to_string).or_else(|| first_free(c, board)),
        };
        if let Some(key) = key {
            board.components[k].part = key;
        }
    }
}

/// [`key_board`] for a board just read from Altium, whose parts name the sheet symbols above them
/// too: `\\SYMBOL\\SYMBOL\\PART`, so each channel of a repeated sheet is told apart whatever its parts
/// are called. `drawn` is the project as drawn and `symbols` the unique id of each sheet symbol.
pub fn key_board_by_path(drawn: &Project, symbols: &HashMap<Id, String>, d: &Design, board: &mut pcb::Board) {
    let by_path = parts_by_path(drawn, symbols, d);
    for c in board.components.iter_mut().filter(|c| c.part.is_empty()) {
        if let Some(key) = by_path.get(&c.unique_id) {
            c.part.clone_from(key);
        }
    }
    key_board(d, board);
}

/// A step of a key (`40:3`) as a step of Altium's path: `\\3SYMBOL`.
pub fn id_step<'a>(step: &str, uid: impl Fn(Id) -> Option<&'a str>) -> Option<String> {
    let (id, number) = step.split_once(':').unwrap_or((step, ""));
    uid(Id(id.parse().ok()?)).filter(|u| !u.is_empty()).map(|u| format!("\\{number}{u}"))
}

/// The key of every part by its Altium path of unique ids: `\\SYMBOL\\SYMBOL\\PART`, with the
/// channel's number before the id of a Repeat symbol (`\\2SYMBOL\\PART`).
pub fn parts_by_path(drawn: &Project, symbols: &HashMap<Id, String>, d: &Design) -> HashMap<String, String> {
    let index = crate::variants::Index::new(d);
    let mut by_path: HashMap<String, String> = HashMap::new();
    for i in &d.instances {
        let step = |s: &str| id_step(s, |id| symbols.get(&id).map(String::as_str));
        let Some(above) = i.path.split('/').filter(|s| !s.is_empty()).map(step).collect::<Option<String>>() else { continue };
        for item in &drawn.sheets[i.sheet].items {
            let key = i.key(item.id);
            if let Kind::Component(c) = &item.kind && !c.unique_id.is_empty() && index.name_of(&key).is_some() {
                // Two sheets nothing opens can hold the same symbols: the first one is the design.
                by_path.entry(format!("{above}\\{}", c.unique_id)).or_insert_with(|| index.part_of(&key).to_string());
            }
        }
    }
    by_path
}

/// How the unique id of a channel's board part starts, so it is not taken for an Altium one.
pub const LINK: &str = "channel:";

fn link(path: &str, id: Id) -> String {
    format!("{LINK}{path}/{}", id.0)
}

/// The drawn part's item id in a board part's channel link; `None` for any other unique id.
pub fn linked_item(unique_id: &str) -> Option<Id> {
    unique_id.strip_prefix(LINK)?.rsplit('/').next()?.parse().ok().map(Id)
}

/// The project with every channel's parts, for bills of materials and netlists. When no sheet is
/// repeated it is the project itself, masked parts included, less the sheets [`top`] leaves out.
pub fn parts(project: &Project) -> Design<'_> {
    let d = expand(project);
    if !d.repeated() {
        return Design { project: top::only(Cow::Borrowed(project)), ..d };
    }
    d
}

/// How a part that is drawn once is marked for the channels a build leaves out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LeftOff {
    /// Every channel is fitted: no mark.
    None,
    /// No channel is fitted: cross the part out.
    All,
    /// These channels are not fitted ("R1.1, R1.3"): name them beside the part.
    Some(String),
}

/// The mark for a drawn part called `names` on the board, where `off` says which are not fitted.
/// The sheet editor and the schematic PDF both use it.
pub fn left_off(names: &[String], off: impl Fn(&str) -> bool) -> LeftOff {
    let gone: Vec<&str> = names.iter().map(String::as_str).filter(|n| off(n)).collect();
    match gone.len() {
        0 => LeftOff::None,
        n if n == names.len() => LeftOff::All,
        _ => LeftOff::Some(gone.join(", ")),
    }
}

/// What a drawn part is called on the board: R1, or R1.1 and R1.2 when its sheet is used twice.
pub fn names(project: &Project, designator: &str) -> Vec<String> {
    let d = parts(project);
    let mut out: Vec<String> = vec![];
    let drawn = top::only(Cow::Borrowed(project));
    for (k, sheet) in drawn.sheets.iter().enumerate() {
        if sheet.items.iter().any(|i| matches!(&i.kind, Kind::Component(c) if c.designator == designator)) {
            d.designators(k, designator).into_iter().for_each(|n| if !out.contains(&n) { out.push(n) });
        }
    }
    out
}

fn call<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let t = text.trim();
    let head = t.get(..name.len())?;
    head.eq_ignore_ascii_case(name).then_some(())?;
    t[name.len()..].trim_start().strip_prefix('(')?.strip_suffix(')')
}

/// `Repeat(SIG)` on a sheet entry: each channel's port SIG gets its own net. Gives `SIG`.
pub fn repeat_port(entry: &str) -> Option<&str> {
    call(entry, "Repeat").map(str::trim).filter(|p| !p.is_empty())
}

/// The port a sheet entry stands for: `SIG` for both `SIG` and `Repeat(SIG)`.
pub fn port_name(entry: &str) -> &str {
    repeat_port(entry).unwrap_or(entry)
}

/// The name in a sheet symbol's name: `Channel` for both `Channel` and `Repeat(Channel, 1, 4)`.
pub fn symbol_name(name: &str) -> &str {
    call(name, "Repeat").and_then(|a| a.split(',').next()).map(str::trim).filter(|n| !n.is_empty()).unwrap_or(name)
}

/// `Repeat(Name, First, Last)` as a sheet symbol's name: `None` for an ordinary name, an error in
/// words for a range that makes no sense.
pub fn repeat_range(name: &str) -> Option<Result<(i64, i64), String>> {
    let t = name.trim();
    if !t.get(..6).is_some_and(|h| h.eq_ignore_ascii_case("repeat")) || !t[6..].trim_start().starts_with('(') {
        return None;
    }
    let args: Vec<&str> = call(t, "Repeat").map(|a| a.split(',').map(str::trim).collect()).unwrap_or_default();
    Some(match args[..] {
        [_, a, b] => match (a.parse::<i64>(), b.parse::<i64>()) {
            (Ok(a), Ok(b)) if a < 0 || b < 0 => Err("channel numbers cannot be negative".into()),
            (Ok(a), Ok(b)) if a > b => Err(format!("the first channel {a} is after the last {b}")),
            (Ok(a), Ok(b)) if (b - a) as u64 >= MAX_SHEETS as u64 => Err(format!("that is more than {MAX_SHEETS} channels")),
            (Ok(a), Ok(b)) => Ok((a, b)),
            _ => Err("the first and last channel must be whole numbers".into()),
        },
        _ => Err("it needs a name, a first channel and a last channel".into()),
    })
}

/// One use of a child sheet by a symbol: the symbol's item index and the channel number.
struct Use {
    item: usize,
    child: usize,
    number: i64,
    repeat: Option<Repeat>,
    /// What Altium calls the room of this channel, when its sheet is used more than once.
    room: Option<String>,
}

struct Node {
    sheet: usize,
    suffix: String,
    net_suffix: String,
    channel: Option<Channel>,
    path: String,
    rank: Vec<i64>,
    children: Vec<(usize, Option<Repeat>, usize)>, // (symbol's item, channel, node)
}

struct Walk<'a> {
    project: &'a Project,
    format: Option<&'a str>,
    altium: bool,
    uses: Vec<Vec<Use>>,
    count: Vec<usize>,
    nodes: Vec<Node>,
    stack: Vec<usize>,
    looped: BTreeSet<(usize, usize)>,
}

impl Walk<'_> {
    /// Compile `sheet` and what is below it; `None` when the design is too big.
    fn go(&mut self, sheet: usize, suffix: &str, net_suffix: &str, channel: Option<&Channel>, path: &str, rank: &[i64]) -> Option<usize> {
        if self.nodes.len() >= MAX_SHEETS {
            return None;
        }
        let me = self.nodes.len();
        self.nodes.push(Node { sheet, suffix: suffix.to_string(), net_suffix: net_suffix.to_string(), channel: channel.cloned(), path: path.to_string(), rank: rank.to_vec(), children: vec![] });
        self.stack.push(sheet);
        for u in 0..self.uses[sheet].len() {
            let (item, child, number, repeat, room) = {
                let u = &self.uses[sheet][u];
                (u.item, u.child, u.number, u.repeat, u.room.clone())
            };
            if self.stack.contains(&child) {
                self.looped.insert((sheet, item));
                continue;
            }
            let symbol = &self.project.sheets[sheet].items[item];
            let (suffix, channel) = if self.count[child] < 2 {
                (suffix.to_string(), channel.cloned())
            } else {
                // Altium's documents do not say how it names a channel inside a channel.
                let one = self.format.filter(|_| suffix.is_empty()).zip(if let Kind::SheetSymbol(s) = &symbol.kind { Some(s) } else { None });
                (format!("{suffix}.{number}"), one.map(|(format, s)| Channel { number, symbol: symbol_name(&s.name).into(), format: format.into() }))
            };
            let next_net = if self.altium {
                if self.count[child] < 2 {
                    net_suffix.to_string()
                } else if let Some(room) = room.as_deref().filter(|r| !r.is_empty()) {
                    format!("{net_suffix}{ROOM}{room}")
                } else {
                    format!("{net_suffix}{ROOM}{number}")
                }
            } else {
                suffix.clone()
            };
            let id = symbol.id.0;
            let step = repeat.map_or_else(|| id.to_string(), |r| format!("{id}:{}", r.index));
            let path = if path.is_empty() { step } else { format!("{path}/{step}") };
            let next_rank: Vec<i64> = rank.iter().copied().chain([number]).collect();
            let n = self.go(child, &suffix, &next_net, channel.as_ref(), &path, &next_rank)?;
            self.nodes[me].children.push((item, repeat, n));
        }
        self.stack.pop();
        Some(me)
    }
}

/// One of each sheet, with the symbols (sheet, item, child) that lead to it for its path.
fn plain<'a>(project: Cow<'a, Project>, issues: Vec<Issue>, symbols: &[(usize, usize, usize)]) -> Design<'a> {
    let path = |sheet: usize| {
        let (mut at, mut steps) = (sheet, vec![]);
        while let Some(&(si, ii, _)) = symbols.iter().find(|s| s.2 == at) && steps.len() < project.sheets.len() {
            steps.push(project.sheets[si].items[ii].id.0.to_string());
            at = si;
        }
        steps.reverse();
        steps.join("/")
    };
    let instances = (0..project.sheets.len()).map(|sheet| Instance { sheet, path: path(sheet), ..Default::default() }).collect();
    Design { project, instances, issues, repeats: HashMap::new(), drawn: BTreeMap::new() }
}

/// The compiler's view of the project. Borrows it unchanged when no sheet is used more than once.
pub fn expand(project: &Project) -> Design<'_> {
    let project = compiled(project);
    // Every symbol that opens a sheet: (sheet, item index, child).
    let symbols: Vec<(usize, usize, usize)> = project.sheets.iter().enumerate().flat_map(|(si, sh)| sh.items.iter().enumerate().filter_map(move |(ii, i)| if let Kind::SheetSymbol(ss) = &i.kind { Some((si, ii, ss)) } else { None })).filter_map(|(si, ii, ss)| Some((si, ii, child_sheet(&project, ss)?))).collect();
    let mut count = vec![0usize; project.sheets.len()];
    for s in &symbols {
        count[s.2] += 1;
    }
    let symbol = |si: usize, ii: usize| -> &SheetSymbol {
        match &project.sheets[si].items[ii].kind {
            Kind::SheetSymbol(ss) => ss,
            _ => unreachable!("only sheet symbols are listed"),
        }
    };
    if count.iter().all(|&c| c < 2) && !symbols.iter().any(|s| repeat_range(&symbol(s.0, s.1).name).is_some()) && !loops(&symbols, project.sheets.len()) {
        return plain(project, vec![], &symbols);
    }

    let mut issues = vec![];
    let mut issue = |si: usize, ii: usize, clash: bool, message: String, fix: &str| issues.push(Issue { sheet: si, id: project.sheets[si].items[ii].id, clash, message, fix: fix.into() });
    let title = |si: usize, ii: usize| format!("sheet symbol {} on {}", symbol(si, ii).name, project.sheets[si].name);
    let mut dropped: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut uses: Vec<Vec<Use>> = project.sheets.iter().map(|_| vec![]).collect();
    count.fill(0);
    let mut by_child: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
    for &(si, ii, c) in &symbols {
        by_child.entry(c).or_default().push((si, ii));
    }
    // Altium goes down into each symbol before the next one, as the letters on real boards show.
    let format = usable_format(&project);
    let way = |mut sheet: usize| {
        let mut ids = vec![];
        while let Some(&(si, ii, _)) = symbols.iter().find(|s| s.2 == sheet).filter(|_| format.is_some() && ids.len() < project.sheets.len()) {
            ids.push(project.sheets[si].items[ii].id);
            sheet = si;
        }
        ids.reverse();
        ids
    };
    for (child, mut at) in by_child {
        // By item id, so moving or reordering symbols keeps their numbers and new ones go last.
        at.sort_by_cached_key(|&(si, ii)| {
            let mut ids = way(si);
            ids.push(project.sheets[si].items[ii].id);
            (ids, si)
        });
        let mut taken: BTreeMap<i64, (usize, usize)> = BTreeMap::new();
        let mut ordinary = vec![];
        for (si, ii) in at {
            match repeat_range(&symbol(si, ii).name) {
                None => ordinary.push((si, ii)),
                Some(Err(why)) => {
                    dropped.insert((si, ii));
                    issue(si, ii, false, format!("{}: {why}", title(si, ii)), "name it like Repeat(Channel, 1, 4): a name, the first channel and the last channel");
                }
                Some(Ok((first, last))) => {
                    if let Some((n, &(osi, oii))) = taken.range(first..=last).next() {
                        dropped.insert((si, ii));
                        issue(si, ii, true, format!("{} and {} both make channel {n} of {}", title(osi, oii), title(si, ii), project.sheets[child].name), "give each Repeat its own channel numbers, such as Repeat(A, 1, 4) and Repeat(B, 5, 8)");
                        continue;
                    }
                    for index in first..=last {
                        taken.insert(index, (si, ii));
                        uses[si].push(Use { item: ii, child, number: index, repeat: Some(Repeat { index, first, last }), room: None });
                    }
                }
            }
        }
        let mut next = 1;
        for (si, ii) in ordinary {
            while taken.contains_key(&next) {
                next += 1;
            }
            taken.insert(next, (si, ii));
            uses[si].push(Use { item: ii, child, number: next, repeat: None, room: None });
        }
        count[child] = taken.len();
    }

    // Altium names nets of a repeated channel after the channel's room: the sheet symbol's name,
    // with the channel number when several symbols of a sheet have the same name.
    if project.sheets_from_altium() {
        let mut count: BTreeMap<(usize, String), usize> = BTreeMap::new();
        for (si, list) in uses.iter().enumerate() {
            for u in list {
                if let Kind::SheetSymbol(ss) = &project.sheets[si].items[u.item].kind {
                    let name = symbol_name(&ss.name);
                    if !name.is_empty() {
                        *count.entry((u.child, name.to_ascii_lowercase())).or_default() += 1;
                    }
                }
            }
        }
        for (si, list) in uses.iter_mut().enumerate() {
            for u in list.iter_mut() {
                let name = match &project.sheets[si].items[u.item].kind {
                    Kind::SheetSymbol(ss) => symbol_name(&ss.name).to_string(),
                    _ => String::new(),
                };
                if !name.is_empty() {
                    let many = count.get(&(u.child, name.to_ascii_lowercase())).copied().unwrap_or(0) > 1;
                    u.room = Some(if many { format!("{name}{}", u.number) } else { name });
                }
            }
        }
    }

    // Walk down from the sheets nothing opens; sheets only reachable round a loop come last.
    let mut opened = vec![false; project.sheets.len()];
    for (si, list) in uses.iter().enumerate() {
        for u in list.iter().filter(|u| u.child != si) {
            opened[u.child] = true;
        }
    }
    let mut w = Walk { project: &project, format, altium: project.sheets_from_altium(), uses, count, nodes: vec![], stack: vec![], looped: BTreeSet::new() };
    let mut seen = vec![false; project.sheets.len()];
    for top in (0..seen.len()).filter(|&s| !opened[s]).chain(0..seen.len()) {
        if seen[top] {
            continue;
        }
        let from = w.nodes.len();
        if w.go(top, "", "", None, "", &[]).is_none() {
            let (si, ii) = (0..seen.len()).flat_map(|si| w.uses[si].iter().map(move |u| (si, u.item))).next().unwrap_or_default();
            issue(si, ii, false, format!("the repeated sheets come to more than {MAX_SHEETS} sheets, so they are not repeated"), "use fewer channels, or shorter Repeat ranges");
            return plain(project, issues, &symbols);
        }
        w.nodes[from..].iter().for_each(|n| seen[n.sheet] = true);
        seen[top] = true;
    }
    for &(si, ii) in &w.looped {
        issue(si, ii, false, format!("{} opens a sheet that contains it, so the design would never end", title(si, ii)), "point the symbol at another sheet, or delete it");
    }

    // The lowest channel of a drawn sheet takes its place; the others go after the drawn sheets.
    let nodes = w.nodes;
    let mut order: Vec<usize> = (0..nodes.len()).collect();
    order.sort_by(|&a, &b| (nodes[a].sheet, &nodes[a].rank).cmp(&(nodes[b].sheet, &nodes[b].rank)));
    let mut place = vec![0; nodes.len()];
    let mut next = project.sheets.len();
    for (k, &n) in order.iter().enumerate() {
        place[n] = if k == 0 || nodes[order[k - 1]].sheet != nodes[n].sheet { nodes[n].sheet } else { next += 1; next - 1 };
    }
    let mut out = (*project).clone();
    out.sheets.resize_with(nodes.len(), Default::default);
    let mut instances = vec![Instance::default(); nodes.len()];
    let mut repeats = HashMap::new();
    let mut drawn = BTreeMap::new();
    // Each compiled sheet gets a file name of its own, which the symbols above it open.
    let file = |n: usize| format!("{}#{}", project.sheets[nodes[n].sheet].file, place[n]);
    for (n, node) in nodes.iter().enumerate() {
        let mut instance = Instance { sheet: node.sheet, suffix: node.suffix.clone(), net_suffix: node.net_suffix.clone(), channel: node.channel.clone(), path: node.path.clone(), names: BTreeMap::new() };
        for item in &project.sheets[node.sheet].items {
            if let Kind::Component(c) = &item.kind && let Some((name, _)) = own_name(c, &instance.key(item.id), place[n] == node.sheet) {
                instance.names.insert(c.designator.clone(), name.to_string());
            }
        }
        let mut sheet = project.sheets[node.sheet].clone();
        if !node.path.is_empty() {
            sheet.file = file(n);
        }
        let mut items = Vec::with_capacity(sheet.items.len());
        for (ii, item) in project.sheets[node.sheet].items.iter().enumerate() {
            match &item.kind {
                Kind::SheetSymbol(ss) if child_sheet(&project, ss).is_some() => {
                    for &(_, repeat, child) in node.children.iter().filter(|c| c.0 == ii) {
                        let mut copy = item.clone();
                        if let Kind::SheetSymbol(ss) = &mut copy.kind {
                            ss.file = file(child);
                        }
                        if let Some(r) = repeat {
                            repeats.insert((place[n], items.len()), r);
                        }
                        items.push(copy);
                    }
                }
                Kind::Component(_) | Kind::ParameterSet(_) if !node.suffix.is_empty() => {
                    let mut copy = item.clone();
                    match &mut copy.kind {
                        Kind::Component(c) => {
                            let own = own_name(c, &instance.key(item.id), place[n] == node.sheet).map(|(name, part)| (name.to_string(), part));
                            let (name, part) = own.unwrap_or_else(|| (instance.name(&c.designator), c.part));
                            c.part = part;
                            if name != c.designator {
                                drawn.insert(name.clone(), std::mem::replace(&mut c.designator, name));
                            }
                            c.unique_id = link(&node.path, item.id);
                        }
                        // Each channel has its own pair.
                        Kind::ParameterSet(p) => p.params.iter_mut().filter(|q| q.name.eq_ignore_ascii_case("DifferentialPair") && !q.value.is_empty()).for_each(|q| q.value.push_str(&node.suffix)),
                        _ => {}
                    }
                    items.push(copy);
                }
                _ => items.push(item.clone()),
            }
        }
        sheet.items = items;
        out.sheets[place[n]] = sheet;
        instances[place[n]] = instance;
    }
    Design { project: Cow::Owned(out), instances, issues, repeats, drawn }
}

/// The designator and unit of its own that `c` has in the channel where its key is `key`. The first
/// channel of a part whose channels have names is called as it is drawn.
fn own_name<'a>(c: &'a Component, key: &str, first: bool) -> Option<(&'a str, u32)> {
    let drawn = || (first && !c.attrs.channels.is_empty()).then_some((c.designator.as_str(), c.part));
    c.attrs.channels.get(key).map(|o| (o.designator.as_str(), o.part)).or_else(drawn)
}

/// Whether the symbols lead from a sheet back to itself.
fn loops(symbols: &[(usize, usize, usize)], sheets: usize) -> bool {
    // Take away sheets nothing opens until none is left; what stays goes round.
    let mut open = vec![0usize; sheets];
    symbols.iter().for_each(|s| open[s.2] += 1);
    let mut free: Vec<usize> = (0..sheets).filter(|&s| open[s] == 0).collect();
    let mut gone = 0;
    while let Some(s) = free.pop() {
        gone += 1;
        for c in symbols.iter().filter(|x| x.0 == s).map(|x| x.2) {
            open[c] -= 1;
            if open[c] == 0 {
                free.push(c);
            }
        }
    }
    gone < sheets
}

/// Stands before each room in a net suffix; a room's own name may hold `_`.
pub const ROOM: char = '\u{1f}';

/// The part of two channel suffixes both share, whole levels at a time: `.1.2` and `.1.3` give `.1`.
pub(crate) fn common(a: &str, b: &str) -> String {
    let level = if a.starts_with(ROOM) { ROOM } else { '.' };
    a.split(level).zip(b.split(level)).take_while(|(x, y)| x == y).map(|x| x.0).collect::<Vec<_>>().join(&level.to_string())
}

/// A net's name in a channel. The channel goes before `_P`/`_N` and `+`/`-`, so both sides of a
/// differential pair still pair up by name.
pub(crate) fn net_name(name: &str, suffix: &str) -> String {
    before_side(name, suffix, &SIDES)
}

/// How the name of one side of a differential pair can end.
const SIDES: [&str; 8] = ["_DP", "_DN", "_POS", "_NEG", "_P", "_N", "+", "-"];

/// `name` without its side of a pair, and that side.
pub(crate) fn split_side(name: &str) -> (&str, &str) {
    name.split_at(side_at(name, &SIDES))
}

/// Where the first of `sides` that `name` ends in starts, or its end.
fn side_at(name: &str, sides: &[&str]) -> usize {
    let side = sides.iter().find(|s| name.len() > s.len() && name.is_char_boundary(name.len() - s.len()) && name[name.len() - s.len()..].eq_ignore_ascii_case(s));
    name.len() - side.map_or(0, |s| s.len())
}

/// `name` with `suffix` after it, or before the first of `sides` that it ends in.
pub(crate) fn before_side(name: &str, suffix: &str, sides: &[&str]) -> String {
    let at = if suffix.is_empty() { name.len() } else { side_at(name, sides) };
    format!("{}{suffix}{}", &name[..at], &name[at..])
}
