//! The classes a part, pad or pour is in, and keeping their members right across an edit.

use crate::{Id, Shared};
use crate::pcb::{Board, Component, Kind};
use std::collections::{HashMap, HashSet};

impl Board {
    /// The component classes that hold the part `designator`. Names compare without case, as
    /// rule scopes do.
    pub fn component_classes_of(&self, designator: &str) -> Vec<String> {
        self.component_classes.iter().filter(|c| c.components.iter().any(|m| m.eq_ignore_ascii_case(designator))).map(|c| c.name.clone()).collect()
    }

    /// The pad classes that hold pad `pad` of the part `designator`, written `U1-3`.
    pub fn pad_classes_of(&self, designator: &str, pad: &str) -> Vec<String> {
        let is = |m: &String| m.len() == designator.len() + 1 + pad.len() && pad_part(m, designator).is_some_and(|p| p.eq_ignore_ascii_case(pad));
        self.pad_classes.iter().filter(|c| c.pads.iter().any(is)).map(|c| c.name.clone()).collect()
    }

    /// The polygon classes that hold the pours named `name`.
    pub fn polygon_classes_of(&self, name: &str) -> Vec<String> {
        self.polygon_classes.iter().filter(|c| c.polygons.iter().any(|m| m.eq_ignore_ascii_case(name))).map(|c| c.name.clone()).collect()
    }

    /// Rename the members of the pad classes from `renamed` (old, new) pairs, all at once so two
    /// names may swap. A member with no pair stays. A member whose old name has several new names
    /// (pads that share a name, only one renamed) takes each of them, once, where it stood.
    pub fn rename_pad_classes(&mut self, renamed: &[(String, String)]) {
        for class in &mut self.pad_classes {
            if !class.pads.iter().any(|m| renamed.iter().any(|(old, _)| old.eq_ignore_ascii_case(m))) {
                continue;
            }
            let mut kept: Vec<String> = vec![];
            let mut seen: HashSet<String> = HashSet::new();
            for m in class.pads.drain(..) {
                let mut mapped: Vec<String> = renamed.iter().filter(|(old, _)| old.eq_ignore_ascii_case(&m)).map(|(_, new)| new.clone()).collect();
                if mapped.is_empty() {
                    if seen.insert(m.to_ascii_lowercase()) {
                        kept.push(m);
                    }
                    continue;
                }
                // A name another pad still has stays where it was; the renamed ones go after it.
                if let Some(k) = mapped.iter().position(|n| n == &m) {
                    mapped.remove(k);
                    mapped.insert(0, m);
                }
                for n in mapped {
                    if seen.insert(n.to_ascii_lowercase()) {
                        kept.push(n);
                    }
                }
            }
            class.pads = kept;
        }
    }

    /// Keep the component and pad classes on their parts across an edit: `before` is this board
    /// as it was. A part given a new designator keeps its classes (all renames at once, so two
    /// parts may swap), and a part that is gone leaves them unless another part now has its
    /// designator. When two parts shared a designator (a copy pasted with its designators kept)
    /// and one is renamed, the member stays with the one that still has it. A renamed pad stays in
    /// its pad classes too, matched by its item id and geometry within its part so a deleted pad
    /// whose id is reused for another place does not inherit it; when only one of several pads with
    /// a name is renamed, the old member stays and the new one is added. A deleted pad leaves them.
    /// Only classes that held such a part change, and their members keep their order.
    pub fn follow_components(&mut self, before: &Board) {
        if self.component_classes.is_empty() && self.pad_classes.is_empty() {
            return;
        }
        let names = |b: &Board| b.components.iter().map(|c| (c.id, c.designator.clone())).collect();
        let renamed = renames(names(before), names(self));
        for class in &mut self.component_classes {
            follow(&mut class.components, |m| renamed.get(&m.to_lowercase()).cloned());
        }
        if self.pad_classes.is_empty() {
            return;
        }
        let mut pairs: Vec<(String, String)> = vec![];
        let mut gone: HashSet<String> = HashSet::new();
        {
            let parts: HashMap<Id, &Shared<Component>> = self.components.iter().map(|c| (c.id, c)).collect();
            let pads = |c: &Component| -> Vec<(Id, String, crate::pcb::Pad)> {
                c.footprint.items.iter().filter_map(|i| match &i.kind { Kind::Pad(p) => Some((i.id, p.name.clone(), p.clone())), _ => None }).collect()
            };
            for old in &before.components {
                let Some(new) = parts.get(&old.id).filter(|new| !Shared::same(old, new)) else { continue };
                let (old_pads, new_pads) = (pads(old), pads(new));
                for (id, name, old_pad) in &old_pads {
                    let old_name = format!("{}-{name}", old.designator);
                    // A renamed pad keeps its member only when it is still the same pad, by item id and geometry.
                    if let Some((_, new_name, _)) = new_pads.iter().find(|(nid, _, new_pad)| nid == id && old_pad.same_geometry(new_pad)) {
                        if old.designator != new.designator || new_name != name {
                            pairs.push((old_name.clone(), format!("{}-{new_name}", new.designator)));
                        }
                    } else if !new_pads.iter().any(|(_, new_name, _)| new_name == name) {
                        gone.insert(old_name.to_lowercase());
                    } else if old.designator != new.designator {
                        pairs.push((old_name.clone(), format!("{}-{name}", new.designator)));
                    }
                    if old.designator == new.designator && new_pads.iter().any(|(_, new_name, _)| new_name == name) {
                        pairs.push((old_name.clone(), old_name));
                    }
                }
            }
        }
        if !gone.is_empty() {
            let present: HashSet<String> = self.components.iter().flat_map(|c| {
                c.footprint.items.iter().filter_map(move |i| match &i.kind {
                    Kind::Pad(p) => Some(format!("{}-{}", c.designator, p.name).to_lowercase()),
                    _ => None,
                })
            }).collect();
            gone.retain(|m| !present.contains(m));
        }
        for class in &self.pad_classes {
            for m in &class.pads {
                if pairs.iter().any(|(old, _)| old.eq_ignore_ascii_case(m)) || gone.contains(&m.to_lowercase()) {
                    continue;
                }
                if let Some((to, pad)) = renamed.iter().find_map(|(d, to)| Some((to, pad_part(m, d)?))) {
                    match to {
                        Some(d) => pairs.push((m.clone(), format!("{d}-{pad}"))),
                        None => {
                            gone.insert(m.to_lowercase());
                        }
                    }
                }
            }
        }
        self.rename_pad_classes(&pairs);
        if !gone.is_empty() {
            for class in &mut self.pad_classes {
                class.pads.retain(|m| !gone.contains(&m.to_lowercase()));
            }
        }
    }

    /// Keep the polygon classes on their pours across an edit, as [`Board::follow_components`]
    /// does for parts. A shelved pour stays in its classes.
    pub fn follow_polygons(&mut self, before: &Board) {
        if self.polygon_classes.is_empty() {
            return;
        }
        let renamed = renames(before.polygon_names(), self.polygon_names());
        for class in &mut self.polygon_classes {
            follow(&mut class.polygons, |m| renamed.get(&m.to_lowercase()).cloned());
        }
    }

    /// Every pour's id and name, the shelved ones too.
    pub fn polygon_names(&self) -> Vec<(Id, String)> {
        self.items.iter().chain(&self.shelved).filter_map(|i| if let Kind::Pour(p) = &i.kind { Some((i.id, p.name.clone())) } else { None }).collect()
    }
}

/// The pad of a pad class's member (`U1-3`) when it is one of the part `designator`.
pub(crate) fn pad_part<'a>(member: &'a str, designator: &str) -> Option<&'a str> {
    let (part, pad) = member.split_at_checked(designator.len())?;
    pad.strip_prefix('-').filter(|_| part.eq_ignore_ascii_case(designator))
}

/// What became of each name in `before`, in lower case: its new name, or None when the object is
/// gone. A name something still has, or has now, is left out.
fn renames(before: Vec<(Id, String)>, now: Vec<(Id, String)>) -> HashMap<String, Option<String>> {
    let now: HashMap<Id, String> = now.into_iter().collect();
    let used: HashSet<String> = now.values().map(|n| n.to_lowercase()).collect();
    let stayed: HashSet<String> = before.iter().filter(|(id, n)| now.get(id) == Some(n)).map(|(_, n)| n.to_lowercase()).collect();
    let mut out = HashMap::new();
    for (id, name) in before {
        let key = name.to_lowercase();
        let to = now.get(&id).cloned();
        if !stayed.contains(&key) && (to.is_some() || !used.contains(&key)) && (to.is_some() || !out.contains_key(&key)) {
            out.insert(key, to);
        }
    }
    out
}

/// Give the members of a class their new names from `to`, in place and each once. None from it
/// leaves a member as it is, `Some(None)` takes it out. A class with no such member is not touched.
fn follow(members: &mut Vec<String>, to: impl Fn(&str) -> Option<Option<String>>) {
    if !members.iter().any(|m| to(m).is_some()) {
        return;
    }
    let mut kept: Vec<String> = vec![];
    let mut seen: HashSet<String> = HashSet::new();
    for m in members.drain(..) {
        if let Some(m) = to(&m).unwrap_or(Some(m)) && seen.insert(m.clone()) {
            kept.push(m);
        }
    }
    *members = kept;
}
