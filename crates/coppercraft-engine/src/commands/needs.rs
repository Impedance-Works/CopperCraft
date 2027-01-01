//! The schematic parts that still need a footprint (#743). A part can be drawn without one and
//! Update PCB leaves it off the board, but fabrication files wait until each has a footprint or
//! is marked as not on the board: Altium's component Type Graphical or Mechanical.

use super::choosefp::chosen_id;
use crate::{Command, Error, Result, Session, params};
use coppercraft_altium_import::library::{canonical, close};
use coppercraft_model::pcb;
use coppercraft_model::sch::{self, PartType};
use coppercraft_parts::Part;
use serde::Deserialize;
use serde_json::{Value, json};
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub fn all() -> Vec<&'static Command> {
    vec![&NOT_ON_BOARD]
}

/// How a refusal to make fabrication files over missing footprints starts; the app shows its
/// window for those.
pub const WAIT: &str = "fabrication files wait until every part has a footprint";

/// A schematic part that has no footprint to put on the board.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Need {
    /// As it is drawn: once for all its units and channels.
    pub designator: String,
    pub value: String,
    pub part: String,
    pub pins: usize,
    /// How many library footprints have a pad for each pin and no other named pad.
    pub fits: usize,
    /// The footprint the sheet names, which no library has.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub missing: String,
    /// The part came from Altium or KiCad, and only the built-in library has a footprint of the name
    /// `missing`: it can have other pads than the design's.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub same_name: bool,
}

impl Need {
    /// What there is to say about the footprint the sheet names, if it is missing.
    pub fn gone(&self) -> Option<String> {
        let name = &self.missing;
        (!name.is_empty()).then(|| if self.same_name { format!("{name} is not in this project, and the built-in {name} may have other pads") } else { format!("{name} is in no library") })
    }
}

/// Is `p`'s footprint a built-in one, whatever library it is in?
pub(super) fn built_in(p: &Part) -> bool {
    coppercraft_parts::starter().iter().any(|q| q.footprint == p.footprint)
}

/// Of the parts with a footprint of one name, those a design from Altium or KiCad can mean by it: the
/// project library's (true), else those of the libraries added to it (false), never a built-in one.
pub(super) fn for_import<'a>(s: &Session, named: &[&'a Part]) -> (bool, Vec<&'a Part>) {
    let own = |p: &&Part| s.project_parts.contains(&p.id) || s.footprints.iter().any(|f| f.library == "Project" && std::ptr::eq(&f.part, *p));
    let (own, others): (Vec<&Part>, Vec<&Part>) = named.iter().copied().filter(|p| !built_in(p)).partition(own);
    if own.is_empty() { (false, others) } else { (true, own) }
}

/// Finds the footprint of placed parts, going through the library's names once.
pub(super) struct Lands<'a> {
    s: &'a Session,
    names: OnceCell<HashMap<String, Vec<&'a Part>>>,
    /// The design came from Altium or KiCad: a footprint's name does not make the built-in one its own.
    imported: bool,
    /// The parts its boards came with, by the name of their footprint, and what that is.
    came: OnceCell<HashMap<String, Vec<&'a pcb::Component>>>,
    placed: OnceCell<HashMap<String, Option<Part>>>,
}

impl<'a> Lands<'a> {
    pub fn new(s: &'a Session) -> Self {
        Self { s, names: OnceCell::new(), imported: s.came_from_altium() || s.came_from_kicad(), came: OnceCell::new(), placed: OnceCell::new() }
    }

    fn named(&self, name: &str) -> &[&'a Part] {
        let names = self.names.get_or_init(|| super::footprint::by_name(self.s, |_| true));
        names.get(&name.trim().to_lowercase()).map_or(&[], Vec::as_slice)
    }

    /// The part whose footprint Update PCB gives `c`: the one chosen for it, else its library
    /// part's, else (its part is in no library) the only one with the name the sheet has. None
    /// when there is none, or when the sheet names a footprint that no library has. In a design
    /// from Altium its own come first, those on its boards too, and a built-in one is never taken
    /// for its name.
    pub fn of(&self, c: &sch::Component) -> Option<&Part> {
        self.library(c).or_else(|| self.on_board(c))
    }

    /// As [`Self::of`], from the libraries only.
    pub fn library(&self, c: &sch::Component) -> Option<&'a Part> {
        if let Some(id) = chosen_id(c) {
            return self.s.footprint_source(id).filter(|p| !p.symbol_only());
        }
        let mut names = c.footprints.iter().map(|f| f.trim()).filter(|f| !f.is_empty()).peekable();
        match self.s.library.get(&c.lib_ref) {
            Some(own) if own.symbol_only() => None,
            Some(own) => (names.peek().is_none() || names.any(|n| n.eq_ignore_ascii_case(&own.footprint.name) || !self.named(n).is_empty())).then_some(own),
            None if self.imported => {
                let found = names.find_map(|n| match for_import(self.s, self.named(n)) {
                    (false, _) if !self.came_with(n).is_empty() => Some(vec![]),
                    (_, found) => Some(found).filter(|f| !f.is_empty()),
                })?;
                (super::footprint::by_pads(&found).len() == 1).then(|| found[found.len() - 1])
            }
            None => {
                let found = names.map(|n| self.named(n)).find(|f| !f.is_empty())?;
                (super::footprint::by_pads(found).len() == 1).then(|| found[found.len() - 1])
            }
        }
    }

    /// Is `c` on the board with the footprint it names, in an imported design whose library parts
    /// are not here? The board has all there is to know of it then.
    pub fn placed(&self, board: usize, c: &sch::Component) -> bool {
        let on = self.s.project.boards.get(board).and_then(|b| b.components.iter().find(|k| k.designator == c.designator));
        on.is_some_and(|k| k.origin.is_some() && self.by_name_only(c).is_some_and(|mut names| names.any(|n| n.eq_ignore_ascii_case(&k.footprint.name))))
    }

    /// The parts the design's boards came with, by the name of their footprint.
    fn came_with(&self, name: &str) -> &[&'a pcb::Component] {
        let all = self.came.get_or_init(|| {
            let mut all: HashMap<String, Vec<&'a pcb::Component>> = HashMap::new();
            for c in self.s.project.boards.iter().flat_map(|b| &b.components).filter(|c| c.origin.is_some()) {
                all.entry(c.footprint.name.to_lowercase()).or_default().push(c);
            }
            all
        });
        all.get(&name.to_lowercase()).map_or(&[], Vec::as_slice)
    }

    /// The footprint `c` names, as the design's boards have it: None when it has other pads on
    /// one part than on another.
    fn on_board(&self, c: &sch::Component) -> Option<&Part> {
        let name = self.by_name_only(c)?.find(|n| !self.came_with(n).is_empty())?;
        let mut unused = 0;
        let mut land = |c: &pcb::Component| {
            let mut f = canonical(c.footprint.clone(), &c.designator, c.params.iter().find(|p| p.name.eq_ignore_ascii_case("Comment")).map(|p| p.value.as_str()), &mut unused);
            // The 3D models are in the project already.
            for (to, from) in f.bodies.iter_mut().zip(&c.footprint.bodies) { to.model = from.model }
            f
        };
        let pads = |mut f: pcb::Footprint| {
            f.items.retain(|i| matches!(i.kind, pcb::Kind::Pad(_)));
            f.bodies.clear();
            f
        };
        self.placed.get_or_init(|| self.came.get().into_iter().flatten().map(|(name, all)| {
            let first = land(all[0]);
            let same = all.iter().all(|c| super::choosefp::same_pads(&c.footprint, &all[0].footprint) || close(&pads(land(c)), &pads(first.clone())));
            (name.clone(), same.then(|| Part { footprint: first, ..Default::default() }))
        }).collect()).get(&name.to_lowercase())?.as_ref()
    }

    /// The footprints `c` names, when their names are all there is to go by in a design from Altium.
    fn by_name_only<'c>(&self, c: &'c sch::Component) -> Option<impl Iterator<Item = &'c str>> {
        (self.imported && chosen_id(c).is_none() && self.s.library.get(&c.lib_ref).is_none()).then(|| c.footprints.iter().map(|f| f.trim()).filter(|f| !f.is_empty()))
    }

    /// The footprint `c` names that only the built-in library has, in a design from Altium.
    pub fn same_name<'c>(&self, c: &'c sch::Component) -> Option<&'c str> {
        self.by_name_only(c)?.find(|n| !self.named(n).is_empty() || !self.came_with(n).is_empty()).filter(|n| self.came_with(n).is_empty() && self.named(n).iter().all(|p| built_in(p)))
    }

    /// How many footprints have exactly the pads `pins`.
    fn fits(&self, pins: &BTreeSet<&str>) -> usize {
        self.named("");
        self.names.get().into_iter().flat_map(HashMap::values).map(|parts| {
            let fit: Vec<&Part> = parts.iter().copied().filter(|p| p.footprint.fits(pins)).collect();
            super::footprint::by_pads(&fit).len()
        }).sum()
    }
}

/// The schematic parts that need a footprint before fabrication files can be made, by designator.
/// A part on the board has one, whatever its library says now, if only a 3D body. None in a project with no
/// schematic; a variant's not fitted parts count, as their pads are on the board all the same.
pub fn needs(s: &Session) -> Vec<Need> {
    let lands = Lands::new(s);
    let mut units: BTreeMap<(String, u64, String), Vec<&sch::Component>> = BTreeMap::new();
    for (_, c) in s.project.sch_components().filter(|(_, c)| !c.designator.is_empty()) {
        units.entry(coppercraft_model::designator_key(&c.designator)).or_default().push(c);
    }
    let mut bare: Vec<&sch::Component> = units.into_values().filter(|u| u.iter().all(|c| c.attrs.kind.on_board()) && lands.library(u[0]).is_none()).map(|u| u[0]).collect();
    if bare.is_empty() {
        return vec![];
    }
    let placed: HashSet<&str> = s.project.boards.iter().flat_map(|b| &b.components).filter(|c| !(c.footprint.items.is_empty() && c.footprint.bodies.is_empty())).map(|c| c.designator.as_str()).collect();
    let design = coppercraft_connect::channels::expand(&s.project);
    let mut off: HashSet<String> = HashSet::new();
    let mut seen: HashSet<String> = HashSet::new();
    for w in super::channels::wanted(&design) {
        if !placed.contains(w.part.designator.as_str()) { off.insert(w.drawn.clone()); }
        seen.insert(w.drawn);
    }
    bare.retain(|c| (off.contains(&c.designator) || !seen.contains(&c.designator)) && lands.of(c).is_none());
    let mut fits: HashMap<BTreeSet<&str>, usize> = HashMap::new();
    bare.into_iter().map(|c| {
        let pins = super::sch_audit::selected_footprint_parts(s, std::slice::from_ref(&c.designator)).ok().and_then(|mut v| v.pop()).map(|(_, pins)| pins).unwrap_or_default();
        let same_name = lands.same_name(c);
        let missing = match chosen_id(c).or(same_name) {
            Some(id) => id,
            None => c.footprints.iter().map(|f| f.trim()).find(|f| !f.is_empty() && lands.named(f).is_empty()).unwrap_or(""),
        };
        Need {
            designator: c.designator.clone(),
            value: coppercraft_model::params::comment(c).filter(|v| !v.is_empty()).unwrap_or_else(|| c.lib_ref.clone()),
            part: c.lib_ref.clone(),
            pins: pins.len(),
            missing: missing.to_string(),
            same_name: same_name.is_some(),
            fits: *fits.entry(pins).or_insert_with_key(|pins| lands.fits(pins)),
        }
    }).collect()
}

/// What Update PCB says of the imported parts it is about to add to `board` that share only a
/// name with the built-in library: a footprint's (not added), or a part's (added, as the part may
/// have been linked to it on purpose).
pub(super) fn same_names(s: &Session, board: usize, lands: &Lands, wanted: &[sch::Component]) -> Vec<String> {
    let from_file: HashSet<&str> = s.project.sheets.iter().flat_map(|sheet| &sheet.items).filter(|i| i.origin.is_some()).filter_map(|i| if let sch::Kind::Component(c) = &i.kind { Some(c.designator.as_str()) } else { None }).collect();
    let on: HashSet<&str> = s.project.boards.get(board).into_iter().flat_map(|b| &b.components).map(|c| c.designator.as_str()).collect();
    let (mut left, mut added) = (vec![], vec![]);
    for c in wanted.iter().filter(|c| lands.imported && c.attrs.kind.on_board() && !on.contains(c.designator.as_str())) {
        if lands.same_name(c).is_some() {
            left.push(c.designator.clone());
        } else if chosen_id(c).is_none() && super::replace::mark(&c.params).is_none() && from_file.contains(super::channels::drawn(&s.project, &c.designator).as_str()) && s.library.get(&c.lib_ref).is_some_and(|p| !p.symbol_only() && coppercraft_parts::starter().contains(p)) {
            added.push(c.designator.clone());
        }
    }
    let few = super::footprint::few;
    let mut out = vec![];
    let (program, import) = if s.came_from_kicad() { ("KiCad", "library.import.kicad with the design's .pretty folder") } else { ("Altium", "library.import.altium with the design's .PcbLib or .PcbDoc") };
    if let Some(first) = left.first() {
        out.push(format!("{} not added: the footprints they name are not in this project, and the built-in ones with the same names may have other pads. Import them (project.save, then {import}), or, if the built-in one is right, choose it: sch.tools.footprint_manager.set {{\"designators\": [\"{first}\"], \"footprint\": its name}}", few(&left)));
    }
    if !added.is_empty() {
        out.push(format!("{} came from {program} and got the footprints of the built-in parts with the same names, which may have other pads: compare them with the design's own library", few(&added)));
    }
    out
}

/// The name of the footprint Update PCB gives the placed part `d`, if it has one.
pub fn footprint(s: &Session, d: &str) -> Option<String> {
    let c = s.project.sch_components().map(|(_, c)| c).find(|c| c.designator == d)?;
    Lands::new(s).of(c).map(|p| p.footprint.name.clone())
}

/// Refuse to make fabrication files while a part needs a footprint. Every command that writes
/// Fabrication or Assembly outputs calls this first.
pub(super) fn ready(s: &Session) -> Result<()> {
    if s.project.boards.is_empty() {
        return Ok(());
    }
    let list = needs(s);
    let Some(first) = list.first() else { return Ok(()) };
    let names: Vec<String> = list.iter().map(|n| match n.gone() {
        None => format!("{} ({})", n.designator, n.value),
        Some(gone) => format!("{} ({}: {gone})", n.designator, n.value),
    }).collect();
    Err(Error::Refused(format!("{WAIT}, and {} not: {}. {}", if list.len() == 1 { "one does" } else { "some do" }, super::footprint::few(&names), fix(s, &first.designator))))
}

/// The ways to settle part `d`.
pub(super) fn fix(s: &Session, d: &str) -> String {
    let d = &super::channels::drawn(&s.project, d);
    let choose = s.project.sch_components().map(|(_, c)| c).find(|c| c.designator == *d).map(|c| super::choosefp::choose_footprint(s, c)).unwrap_or_default();
    format!("{choose}; or, if {d} does not belong on the board, {}; then pcb.update_from_schematic", mark(d))
}

/// The command that marks `d` as not on the board.
pub(super) fn mark(d: &str) -> String {
    format!("sch.component.not_on_board {{\"designators\": [\"{d}\"]}}")
}

cmd!(NOT_ON_BOARD, "sch.component.not_on_board", "Not on Board", "Say that schematic parts do not belong on the board, such as a logo or a note drawn as a part, so they need no footprint and fabrication files do not wait for them. Sets the component Type of every unit to Graphical, which also leaves the part out of the BOM; `type`: \"Mechanical\" is for one that is bought, such as a heatsink: it is not on the board but is still a line in the BOM, from its schematic parameters. Update PCB does not add such parts, and does not take away one that is on the board already. `clear`: true puts the parts back on the board, as Type Standard or the `type` given. Returns `changed`, with the Type each part had (`was`).", edits: true,
    example: json!({"designators": ["R1"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { designators: Vec<String>, #[serde(default)] clear: bool, #[serde(rename = "type")] kind: Option<String> }
        let a: A = params("sch.component.not_on_board", v)?;
        if a.designators.is_empty() {
            return Err(Error::Refused("give `designators`, the parts that do not belong on the board, such as [\"R1\"]".into()));
        }
        let kind = match a.kind.as_deref() {
            None => if a.clear { PartType::Standard } else { PartType::Graphical },
            Some(t) => PartType::named(t).filter(|k| k.on_board() == a.clear).ok_or_else(|| {
                let good = PartType::ALL.iter().filter(|k| k.on_board() == a.clear).map(|k| k.label()).collect::<Vec<_>>().join(", ");
                Error::Refused(format!("`{t}` is not a Type for a part that goes {} the board; use one of {good}", if a.clear { "on" } else { "off" }))
            })?,
        };
        let mut changed: Vec<Value> = vec![];
        let mut warnings: Vec<String> = vec![];
        for d in a.designators.iter().collect::<BTreeSet<_>>() {
            let d = &super::channels::drawn(&s.project, d);
            let Some(was) = s.project.sch_components().find(|(_, c)| c.designator == *d).map(|(_, c)| c.attrs.kind) else {
                return Err(Error::Refused(format!("no component {d} in the schematic (sch.tools.footprint_manager lists them)")));
            };
            for item in s.project.sheets.iter_mut().flat_map(|sheet| &mut sheet.items) {
                if let sch::Kind::Component(c) = &mut item.kind && c.designator == *d { c.attrs.kind = kind }
            }
            if was != kind {
                changed.push(json!({"designator": d, "was": was.label(), "type": kind.label()}));
            }
            if !a.clear && s.project.boards.iter().any(|b| b.components.iter().any(|c| c.designator == *d)) {
                warnings.push(format!("{d} is on the board already and stays there: delete it on the PCB if it does not belong (edit.delete)"));
            }
        }
        Ok(json!({"changed": changed, "warnings": warnings}))
    });
