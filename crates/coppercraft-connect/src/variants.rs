//! Which parts a stored variant is about. Entries name a schematic part by key, so nothing here
//! goes by designator except reading a variant written by name.

use crate::channels::{self, Design};
use coppercraft_model::sch::Kind;
use coppercraft_model::variant::covers;
use coppercraft_model::{Id, PartRef, Param, Project, StoredVariant, Variant, designator_key, pcb};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The keys of the sheets' parts.
pub struct Index {
    /// Every unit's key of each designator, the part's own (the lowest unit's) first.
    units: BTreeMap<String, Vec<String>>,
    of: HashMap<String, String>,
    /// Designators that two parts have, not as units of one part: they say neither.
    shared: BTreeSet<String>,
    /// The Altium unique id of each designator that has one.
    altium: HashMap<String, String>,
    /// What each part of a repeated sheet is called in its channels (R1.1, R1.2), first channel
    /// first, by the name it is drawn with (R1).
    channels: HashMap<String, Vec<String>>,
}

/// A part a variant can be about: its name, its key (empty when it has none) and, for a part on
/// a board, its id there.
#[derive(Clone, Copy)]
pub struct Target<'a> {
    pub name: &'a str,
    pub key: &'a str,
    pub id: Option<Id>,
}

/// The entries of a variant by the schematic item or the board part they name, so that finding a
/// part's does not read all of them.
struct Entries<'a> {
    all: Vec<&'a PartRef>,
    items: HashMap<&'a str, Vec<usize>>,
    board: HashMap<Id, Vec<usize>>,
}

/// The item a key or an entry ends with, which are the same when the entry covers the key.
fn item(key: &str) -> &str {
    key.rsplit('/').next().unwrap_or(key)
}

impl<'a> Entries<'a> {
    fn new(all: impl Iterator<Item = &'a PartRef>) -> Self {
        let mut e = Entries { all: all.collect(), items: HashMap::new(), board: HashMap::new() };
        for (i, r) in e.all.iter().enumerate() {
            match r {
                PartRef::Part { part, .. } => e.items.entry(item(part)).or_default().push(i),
                PartRef::BoardPart { board_part, .. } => e.board.entry(*board_part).or_default().push(i),
                PartRef::Legacy(_) | PartRef::Name { .. } => {}
            }
        }
        e
    }

    /// Those about `t`, in their order.
    fn about(&self, index: &Index, t: Target) -> Vec<usize> {
        let units = index.name_of(t.key).and_then(|d| index.units.get(d)).into_iter().flatten().map(String::as_str);
        let named = units.chain([t.key]).filter_map(|k| self.items.get(item(k)));
        let mut found: Vec<usize> = named.chain(t.id.and_then(|id| self.board.get(&id))).flatten().copied().filter(|i| index.is(self.all[*i], t)).collect();
        found.sort_unstable();
        found.dedup();
        found
    }
}

/// Whether a variant's parameter `name` says something of the alternate part it was set for:
/// what it is, how it is ordered, and that its other footprint was checked.
pub fn of_alternate(name: &str) -> bool {
    use coppercraft_model::order::{custom_order_number, order_field};
    ["LibReference", "Value", "Comment", "Description", "Verified", "_FootprintConfirmed"].iter().any(|n| n.eq_ignore_ascii_case(name)) || order_field(name).is_some() || custom_order_number(name)
}

impl Index {
    /// `d` is [`channels::parts`] of the project.
    pub fn new(d: &Design) -> Index {
        let mut found: BTreeMap<&str, Vec<(u32, u64, &str)>> = BTreeMap::new();
        for (sheet, i) in d.project.sheets.iter().zip(&d.instances) {
            for item in &sheet.items {
                if let Kind::Component(c) = &item.kind {
                    found.entry(&c.designator).or_default().push((c.part, item.id.0, i.path.as_str()));
                }
            }
        }
        let shared = found.iter().filter(|(_, u)| u.iter().map(|x| x.0).collect::<BTreeSet<_>>().len() < u.len()).map(|(d, _)| d.to_string()).collect();
        let units: BTreeMap<String, Vec<String>> = found.into_iter().map(|(d, mut u)| {
            u.sort_unstable();
            (d.to_string(), u.into_iter().map(|(_, id, path)| if path.is_empty() { id.to_string() } else { format!("{path}/{id}") }).collect())
        }).collect();
        let of = units.iter().flat_map(|(d, keys)| keys.iter().map(move |k| (k.clone(), d.clone()))).collect();
        let altium = d.project.sch_components().filter(|(_, c)| !c.unique_id.is_empty() && !c.unique_id.starts_with(channels::LINK)).map(|(_, c)| (c.designator.clone(), c.unique_id.clone())).collect();
        let mut channels: HashMap<String, Vec<String>> = HashMap::new();
        for (_, c) in d.project.sch_components().filter(|_| !d.drawn.is_empty()) {
            if let Some(drawn) = d.drawn.get(&c.designator).filter(|n| !units.contains_key(*n)) {
                let names = channels.entry(drawn.clone()).or_default();
                if !names.contains(&c.designator) { names.push(c.designator.clone()) }
            }
        }
        Index { units, of, shared, altium, channels }
    }

    /// Whether the schematic part with the designator of board part `c` is another part that took
    /// its name: Altium gave both a unique id, and they differ. (`@Lite` after the id marks the
    /// part a variant fits in its place.)
    pub fn is_another(&self, c: &pcb::Component) -> bool {
        c.part.is_empty() && c.unique_id.starts_with('\\') && !self.is_shared(&c.designator) && self.units.get(&c.designator).is_some_and(|u| u.len() == 1) && self.altium.get(&c.designator).is_some_and(|u| c.unique_id.rsplit('\\').next().and_then(|id| id.split('@').next()) != Some(u))
    }

    /// Whether two different parts have this designator, so it does not say which is meant.
    pub fn is_shared(&self, designator: &str) -> bool {
        self.shared.contains(designator)
    }

    /// Whether any designator is on two different parts.
    pub fn any_shared(&self) -> bool {
        !self.shared.is_empty()
    }

    /// Every part of the sheets by designator, with its key.
    pub fn parts(&self) -> impl Iterator<Item = (&str, &str)> {
        self.units.iter().map(|(d, keys)| (d.as_str(), keys[0].as_str()))
    }

    /// Every part of the sheets by designator, with the keys of all its units.
    pub fn units(&self) -> impl Iterator<Item = (&str, &[String])> {
        self.units.iter().map(|(d, keys)| (d.as_str(), keys.as_slice()))
    }

    pub fn key(&self, designator: &str) -> Option<&str> {
        self.units.get(designator).map(|k| k[0].as_str())
    }

    /// The names a part drawn as `designator` has in the channels of its sheet, first channel
    /// first; none when a part has that very name.
    pub fn channels(&self, designator: &str) -> &[String] {
        self.channels.get(designator).map_or(&[], Vec::as_slice)
    }

    /// The key of the part that the unit with key `key` is of. Two parts of one name are each
    /// their own.
    pub fn part_of<'a>(&'a self, key: &'a str) -> &'a str {
        self.name_of(key).filter(|d| !self.is_shared(d)).map_or(key, |d| self.units[d][0].as_str())
    }

    /// The keys of all units of the part that the unit with key `key` is of, first unit first.
    /// None for a key that is on no sheet, and for one of two parts of one name.
    pub fn units_of(&self, key: &str) -> &[String] {
        self.name_of(key).filter(|d| !self.is_shared(d)).map_or(&[], |d| &self.units[d])
    }

    /// The designator on the sheets of the part with key `key`.
    pub fn name_of(&self, key: &str) -> Option<&str> {
        self.of.get(key).map(String::as_str)
    }

    /// The key an entry for the part with key `key` is stored under: a part drawn once on a
    /// sheet used once is that part in whatever channels its sheet comes to have (a bare item
    /// id); one of several channels is that channel's.
    pub fn entry_key(&self, key: &str) -> String {
        let item = item(key);
        let uses = self.of.keys().filter(|k| self::item(k) == item).count();
        if uses == 1 { item.to_string() } else { key.to_string() }
    }

    /// Whether `entry` is about the part with key `key`: the key itself or another of its units.
    pub fn about(&self, entry: &str, key: &str) -> bool {
        !key.is_empty() && (covers(entry, key) || self.name_of(key).filter(|d| !self.is_shared(d)).is_some_and(|d| self.units[d].iter().any(|k| covers(entry, k))))
    }

    pub fn is(&self, r: &PartRef, t: Target) -> bool {
        match r {
            PartRef::Part { part, .. } => self.about(part, t.key),
            PartRef::BoardPart { board_part, .. } => t.id == Some(*board_part),
            PartRef::Legacy(_) | PartRef::Name { .. } => false,
        }
    }

    /// The targets whose designator is in `list`, in designator order.
    fn flagged(&self, targets: &[Target], list: &[PartRef]) -> Vec<String> {
        let entries = Entries::new(list.iter());
        let mut out: Vec<String> = targets.iter().filter(|t| !entries.about(self, **t).is_empty()).map(|t| t.name.to_string()).collect();
        out.sort_by_cached_key(|d| designator_key(d));
        out.dedup();
        out
    }

    /// The parts of `board`, or of the sheets (and those only on a board) with none.
    fn targets<'a>(&'a self, project: &'a Project, board: Option<&'a pcb::Board>) -> Vec<Target<'a>> {
        fn on(c: &pcb::Component) -> Target<'_> {
            Target { name: &c.designator, key: &c.part, id: Some(c.id) }
        }
        match board {
            Some(b) => b.components.iter().map(|c| on(c)).collect(),
            None => {
                let only = project.boards.iter().flat_map(|b| &b.components).filter(|c| c.part.is_empty() && !self.units.contains_key(&c.designator)).map(|c| on(c));
                self.parts().map(|(name, key)| Target { name, key, id: None }).chain(only).collect()
            }
        }
    }

    /// `def` by designator, for `board`, or for the sheets with none.
    pub fn view(&self, project: &Project, def: &StoredVariant, board: Option<&pcb::Board>) -> Variant {
        let mut not_fitted: Vec<String> = vec![];
        // An entry for one channel says more than one for all of them.
        let mut ordered: Vec<&(PartRef, Param)> = def.overrides.iter().collect();
        let depth = |r: &PartRef| match r {
            PartRef::Part { part, .. } => part.matches('/').count(),
            _ => 0,
        };
        ordered.sort_by_key(|(r, _)| depth(r));
        let (off, set) = (Entries::new(def.not_fitted.iter()), Entries::new(ordered.iter().map(|(r, _)| r)));
        let mut by_name: BTreeMap<&str, Vec<&Param>> = BTreeMap::new();
        let targets = self.targets(project, board);
        for t in targets.iter().copied() {
            if !off.about(self, t).is_empty() {
                not_fitted.push(t.name.to_string());
            }
            let about = set.about(self, t);
            // An alternate for this channel is another part than the one for all of them, whose
            // value and order numbers are not its own.
            let alternate = about.iter().map(|i| ordered[*i]).filter(|(_, q)| q.name.eq_ignore_ascii_case("LibReference") && !q.value.is_empty()).map(|(r, _)| depth(r)).max().unwrap_or(0);
            for i in about.into_iter().filter(|i| depth(&ordered[*i].0) >= alternate || !of_alternate(&ordered[*i].1.name)) {
                let (q, of) = (&ordered[i].1, by_name.entry(t.name).or_default());
                of.retain(|o| !o.name.eq_ignore_ascii_case(&q.name));
                of.push(q);
            }
        }
        let mut overrides: Vec<(String, Param)> = by_name.into_iter().flat_map(|(d, of)| of.into_iter().map(|q| (d.to_string(), q.clone()))).collect();
        not_fitted.sort_by_cached_key(|d| designator_key(d));
        not_fitted.dedup();
        overrides.sort_by_cached_key(|(d, _)| designator_key(d));
        Variant { name: def.name.clone(), not_fitted, not_in_bom: self.flagged(&targets, &def.not_in_bom), not_in_pos_files: self.flagged(&targets, &def.not_in_pos_files), not_on_board: self.flagged(&targets, &def.not_on_board), overrides, active: def.active }
    }

    /// The entries of `def` that are about no part of the sheets, nor (for a part only on a
    /// board) of any board.
    pub fn dormant<'a>(&self, project: &Project, def: &'a StoredVariant) -> Vec<&'a PartRef> {
        let mut out: Vec<&PartRef> = def.not_fitted.iter().chain(&def.not_in_bom).chain(&def.not_in_pos_files).chain(&def.not_on_board).chain(def.overrides.iter().map(|(r, _)| r)).filter(|r| match r {
            PartRef::Part { part, .. } => !self.units.values().flatten().any(|k| covers(part, k)),
            PartRef::BoardPart { board_part, .. } => !project.boards.iter().any(|b| b.components.iter().any(|c| c.id == *board_part)),
            PartRef::Legacy(_) | PartRef::Name { .. } => true,
        }).collect();
        out.sort();
        out.dedup();
        out
    }

    /// The boards' parts that `r` still applies to, as (board, designator).
    pub fn on_boards(&self, project: &Project, r: &PartRef) -> Vec<(String, String)> {
        project.boards.iter().flat_map(|b| b.components.iter().filter(|c| self.is(r, Target { name: &c.designator, key: &c.part, id: Some(c.id) })).map(|c| (b.name.clone(), c.designator.clone()))).collect()
    }
}

/// The variant called `name`, or the active one with none, by the designators of `board`, or of
/// the sheets with no board.
pub fn view(project: &Project, name: Option<&str>, board: Option<&pcb::Board>) -> Option<Variant> {
    let def = match name {
        Some(n) => project.variants.iter().find(|v| v.name == n),
        None => project.active_variant(),
    }?;
    Some(Index::new(&channels::parts(project)).view(project, def, board))
}

/// The parts of `board` that have no key, so that no entry for a schematic part applies to them,
/// when the schematic has a part of their name that can be theirs and none of `variants` names them as a part only
/// on a board.
pub fn unkeyed<'a>(index: &Index, variants: &[StoredVariant], board: &'a pcb::Board) -> Vec<&'a str> {
    let named = |id: Id| variants.iter().flat_map(|v| v.not_fitted.iter().chain(&v.not_in_bom).chain(&v.not_in_pos_files).chain(&v.not_on_board).chain(v.overrides.iter().map(|(r, _)| r))).any(|r| matches!(r, PartRef::BoardPart { board_part, .. } if *board_part == id));
    board.components.iter().filter(|c| c.part.is_empty() && (index.key(&c.designator).is_some() || !index.channels(&c.designator).is_empty()) && !index.is_another(c) && !named(c.id)).map(|c| c.designator.as_str()).collect()
}

/// Replace each name written on its own by the part it means. With an Altium unique id in `uids`
/// it is the board part with that id, else the schematic part with it, and never another part that
/// has taken the name. Else it is the schematic part of that name, the drawn part in every
/// channel, or what a board calls that. What none is stays a name. Returns (variant, name) for those.
pub fn resolve(project: &mut Project, uids: &BTreeMap<String, String>) -> Vec<(String, String)> {
    let legacy = |r: &PartRef| matches!(r, PartRef::Legacy(_));
    if !project.variants.iter().any(|v| v.not_fitted.iter().chain(&v.not_in_bom).chain(&v.not_in_pos_files).chain(&v.not_on_board).chain(v.overrides.iter().map(|(r, _)| r)).any(legacy)) {
        return vec![];
    }
    let on_sheets: BTreeSet<String>;
    let found: BTreeMap<String, Vec<PartRef>> = {
        let d = channels::parts(project);
        let index = Index::new(&d);
        on_sheets = index.parts().map(|(name, _)| name.to_string()).collect();
        let channels = d.channels_of();
        let by_uid = channels::parts_by_uid(&d, &index);
        let of = |name: &str| -> Vec<PartRef> {
            let part = |key: &str| PartRef::Part { part: index.entry_key(key), was: name.to_string() };
            // A drawn name on a repeated sheet is that part in every channel.
            let drawn = |names: &[&str]| names.first().and_then(|n| index.key(n)).map(|k| part(k.rsplit('/').next().unwrap_or(k)));
            let on_board = |is: &dyn Fn(&pcb::Component) -> bool| -> Vec<PartRef> {
                let mut on: Vec<PartRef> = project.boards.iter().flat_map(|b| &b.components).filter(|c| is(c)).map(|c| if c.part.is_empty() { PartRef::BoardPart { board_part: c.id, was: name.to_string() } } else { part(&c.part) }).collect();
                on.sort();
                on.dedup();
                on
            };
            let uid = uids.get(name).filter(|u| !u.is_empty());
            // The whole path of ids says which channel's part it is.
            if let Some(on) = uid.map(|u| on_board(&|c| c.unique_id == *u)).filter(|on| !on.is_empty()) {
                return on;
            }
            if let Some(keys) = uid.and_then(|u| by_uid.get(u.rsplit('\\').next().unwrap_or(u)).or_else(|| by_uid.get(u.as_str()))) {
                // In several channels the id does not say which: the name has to.
                if keys.len() == 1 {
                    return keys.iter().map(|k| part(k)).collect();
                }
            }
            if index.is_shared(name) || uid.is_some_and(|u| index.altium.get(name).is_some_and(|s| u.rsplit('\\').next() != Some(s))) {
                return vec![];
            }
            if let Some(key) = index.key(name) {
                return vec![part(key)];
            }
            if let Some(r) = channels.get(name).and_then(|n| drawn(&n.iter().map(String::as_str).collect::<Vec<_>>())) {
                return vec![r];
            }
            on_board(&|c| c.designator == name)
        };
        project.variants.iter().flat_map(|v| v.not_fitted.iter().chain(&v.not_in_bom).chain(&v.not_in_pos_files).chain(&v.not_on_board).chain(v.overrides.iter().map(|(r, _)| r))).filter(|r| legacy(r)).map(|r| (r.was().to_string(), of(r.was()))).collect()
    };
    let mut unmatched = vec![];
    for v in &mut project.variants {
        let mut new = |r: &PartRef, variant: &str| -> Vec<PartRef> {
            let PartRef::Legacy(n) = r else { return vec![r.clone()] };
            match found.get(n).filter(|f| !f.is_empty()) {
                Some(f) => f.clone(),
                None => {
                    let line = (variant.to_string(), n.clone());
                    if !unmatched.contains(&line) {
                        unmatched.push(line);
                    }
                    vec![PartRef::Name { name: n.clone() }]
                }
            }
        };
        v.not_fitted = v.not_fitted.iter().flat_map(|r| new(r, &v.name)).collect();
        v.not_in_bom = v.not_in_bom.iter().flat_map(|r| new(r, &v.name)).collect();
        v.not_in_pos_files = v.not_in_pos_files.iter().flat_map(|r| new(r, &v.name)).collect();
        v.not_on_board = v.not_on_board.iter().flat_map(|r| new(r, &v.name)).collect();
        // A part renamed and not yet updated on the board can be written under both names: what was
        // set on the name the sheets have now is the newer.
        let mut overrides: Vec<&(PartRef, Param)> = v.overrides.iter().collect();
        overrides.sort_by_key(|(r, _)| on_sheets.contains(r.was()));
        let mut kept: Vec<(PartRef, Param)> = vec![];
        for (r, q) in overrides {
            for r in new(r, &v.name) {
                kept.retain(|(x, o)| !(x.same_part(&r) && o.name.eq_ignore_ascii_case(&q.name)));
                kept.push((r, q.clone()));
            }
        }
        v.overrides = kept;
    }
    unmatched
}

/// Ready a project that was just read: key the board parts that have no key, then resolve
/// variant entries written by name.
pub fn load(project: &mut Project) -> Vec<(String, String)> {
    if project.boards.iter().any(|b| b.components.iter().any(|c| c.part.is_empty())) {
        let mut boards = std::mem::take(&mut project.boards);
        {
            let d = channels::parts(project);
            for b in &mut boards {
                if b.components.iter().any(|c| c.part.is_empty()) {
                    let mut new = (**b).clone();
                    channels::key_board(&d, &mut new);
                    if new != **b {
                        *b = new.into();
                    }
                }
            }
        }
        project.boards = boards;
    }
    resolve(project, &BTreeMap::new())
}
