//! Parts. A part is everything about one component in one file: symbol, footprint, the
//! manufacturer part number and parameters. A library is one `.cclib` file kept in git (see
//! [`cclib`]); there is no separate symbol or footprint library to keep in step.
//!
//! The built-in parts here are the starter set every project can use without a library.

use coppercraft_model::geom::{Coord, Point, mil, mm, pt};
use coppercraft_model::pcb::{self, Footprint, Hole, Layer, Pad, PadShape};
use coppercraft_model::sch::{Pin, PinType, Shape, Symbol};
use coppercraft_model::{Id, Param};
use serde::{Deserialize, Serialize};

pub mod cclib;
pub mod connectors;
mod former;
pub use former::is_builtin;
pub mod generate;
pub mod generics;
pub mod marks;
pub mod ipc;
pub mod pintable;
pub mod multi;
pub mod make;
pub mod mpn;
pub mod lcsc;
pub mod supplier;
pub mod tidy;
pub mod label;
pub mod packages;
pub mod devices;
pub mod extra;
pub mod stdlib;
pub mod pkgname;
mod more;
mod sockets;
pub mod trust;
pub mod datasheet;

pub use cclib::FORMAT;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("not a library file: {0}")]
    Json(#[from] serde_json::Error),
    #[error("`{found}` is not a format this version reads (it reads `{FORMAT}`)")]
    Format { found: String },
}

/// A part's identity while open in the editor. Two copies are one part, and it is not saved.
#[derive(Debug, Clone, Copy)]
pub struct Key(u64);

impl Default for Key {
    fn default() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

impl PartialEq for Key {
    fn eq(&self, _: &Self) -> bool { true }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Part {
    /// This open copy's identity in the editor, kept through a rename and not saved.
    #[serde(skip)]
    pub key: Key,
    /// Stable id within its library, also the file name.
    pub id: String,
    #[serde(default)]
    pub mpn: String,
    #[serde(default)]
    pub manufacturer: String,
    pub description: String,
    /// Designator prefix: R, C, D, J, U...
    pub prefix: String,
    /// Parameters copied onto every placed instance (Value, Tolerance, ...).
    #[serde(default)]
    pub params: Vec<Param>,
    pub symbol: Symbol,
    pub footprint: Footprint,
    /// The manufacturer's datasheet URL, blank when not known.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub datasheet: String,
    /// The datasheet revision the symbol and footprint were checked against.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub datasheet_rev: String,
    /// Set when a person or agent checked symbol and footprint against the datasheet (`library.verify`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified: Option<Verification>,
    /// A reference the part was compared with that is not the manufacturer's datasheet, such as KiCad's stock library. This is not verification.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub checked_against: String,
    /// A 3D model for the footprint, `${KICAD10_3DMODEL_DIR}/Folder.3dshapes/Name.step`; blank when there is none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model3d: String,
    /// Where an imported part came from, such as `imported from KiCad Device:R`; blank for parts made here.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// The units of a multi-unit part (a dual op-amp is two), each drawn as its own symbol with
    /// its pins numbered 1..; empty for an ordinary part, whose one symbol is `symbol`. When
    /// set, `symbol` is the first unit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub units: Vec<Symbol>,
    /// The datasheet numbers a generated footprint was made from (`part.footprint.generate`):
    /// `{kind, dims, standard}`, kept so a reviewer can check the inputs against the drawing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footprint_source: Option<serde_json::Value>,
}

/// Who checked a part against its datasheet, when and what with.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Verification {
    pub by: String,
    pub date: String,
    /// The datasheet URL and revision, or the standard (IPC-7351B) the part was checked against.
    pub against: String,
    #[serde(default)]
    pub notes: String,
}

/// Whether a model's path is from its library's folder: not `${VAR}/...`, nor a full one of any system.
pub fn is_beside(model: &str) -> bool {
    !model.starts_with(['/', '\\']) && !model.starts_with("${") && model.as_bytes().get(1) != Some(&b':')
}

/// Make the `models` whose paths are from `dir` full ones, for use elsewhere.
pub fn whole_paths<'a>(dir: &std::path::Path, models: impl IntoIterator<Item = &'a mut String>) {
    for m in models.into_iter().filter(|m| !m.is_empty() && is_beside(m)) {
        *m = dir.join(&*m).to_string_lossy().into_owned();
    }
}

/// How far a part can be trusted (AGENTS.md rule 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    Verified,
    ReferenceChecked,
    Unverified,
}

impl Trust {
    /// The text kept in the `Verified` parameter of placed parts and the BOM column.
    pub fn label(self) -> &'static str {
        match self {
            Trust::Verified => "yes",
            Trust::ReferenceChecked => "reference-checked",
            Trust::Unverified => "no",
        }
    }
}

impl Part {
    /// This open copy's identity in the editor.
    pub fn key(&self) -> u64 { self.key.0 }

    /// Give this copy an identity of its own, as a new part or a copy of another has.
    pub fn rekey(&mut self) { self.key = Key::default(); }

    /// The files of its 3D models: its own, then each further one its footprint's bodies name.
    pub fn models(&self) -> impl Iterator<Item = &str> {
        std::iter::once(&self.model3d).chain(self.footprint.bodies.iter().map(|b| &b.file)).map(String::as_str).filter(|m| !m.is_empty())
    }

    /// [`Part::models`], to change.
    pub fn models_mut(&mut self) -> impl Iterator<Item = &mut String> {
        std::iter::once(&mut self.model3d).chain(self.footprint.bodies.iter_mut().map(|b| &mut b.file)).filter(|m| !m.is_empty())
    }

    /// How many units a placed instance is split into (1 for an ordinary part).
    pub fn unit_count(&self) -> u32 {
        self.units.len().max(1) as u32
    }
    /// The symbol to place for unit `n` (from 1): only that unit's pins and graphics, every pin
    /// tagged with the unit. An ordinary part gives its whole symbol.
    pub fn unit(&self, n: u32) -> Symbol {
        let mut s = self.units.get(n.max(1) as usize - 1).cloned().unwrap_or_else(|| self.symbol.clone());
        if !self.units.is_empty() {
            s.pins.iter_mut().for_each(|p| p.part = n.max(1));
        }
        s
    }
    /// A part that is only a symbol: it names no footprint, has no pads or 3D bodies, so it never goes on the board.
    pub fn symbol_only(&self) -> bool {
        self.footprint.name.is_empty() && self.footprint.items.is_empty() && self.footprint.bodies.is_empty()
    }
    pub fn trust(&self) -> Trust {
        if self.verified.is_some() {
            Trust::Verified
        } else if !self.checked_against.is_empty() {
            Trust::ReferenceChecked
        } else {
            Trust::Unverified
        }
    }
}

impl Part {
    pub fn param(&self, name: &str) -> Option<&str> {
        coppercraft_model::param(&self.params, name)
    }
    /// What the BOM Comment shows when the user sets no Value: the part's own Value, else its MPN,
    /// else its id. Resistors, capacitors and inductors get none (their value is the whole point,
    /// so a missing one must stay flagged).
    pub fn default_value(&self) -> String {
        if let Some(v) = self.param("Value").filter(|v| !v.trim().is_empty()) { return v.to_string() }
        // A ferrite is passive too, but its MPN stands in for a value.
        if kind_of_prefix(&self.prefix).passive && self.prefix != "FB" { return String::new() }
        if !self.mpn.trim().is_empty() { self.mpn.clone() } else { self.id.clone() }
    }
    /// Every pin of every unit (the one symbol's pins for an ordinary part).
    pub fn pins(&self) -> impl Iterator<Item = &coppercraft_model::sch::Pin> {
        let units: &[coppercraft_model::sch::Symbol] = if self.units.is_empty() { std::slice::from_ref(&self.symbol) } else { &self.units };
        units.iter().flat_map(|u| u.pins.iter())
    }
    /// Words a search matches: designator prefix, id, MPN, manufacturer, description, footprint
    /// name and parameter values (such as the Value). A word of one or two letters ("R", "C",
    /// "TI") must match the prefix or a whole word, so "R" finds resistors, not every part with an r.
    pub fn matches(&self, query: &str) -> bool {
        self.score(query).is_some()
    }
    /// How well the part answers `query`, higher is better, or None when a word finds nothing.
    /// Every word must hit: the whole id or MPN scores most, then a whole word, the start of a
    /// word, anywhere in the text, and last a misspelt word ("resitor", "capacitr": one letter
    /// wrong, two in words of seven or more). Words with digits are never matched loosely, so
    /// "100nf" does not find 10nF. Equal terms in the table below mean the same thing.
    pub fn score(&self, query: &str) -> Option<u32> {
        // What a newcomer types for the kind of part: "button" finds the tactile switch.
        let kind = kind_of_prefix(&self.prefix).words;
        let hay = format!("{} {} {} {} {} {} {kind}", self.id, self.mpn, self.manufacturer, self.description, self.footprint.name, self.params.iter().map(|p| p.value.as_str()).collect::<Vec<_>>().join(" ")).to_lowercase();
        let words: Vec<&str> = hay.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
        let (id, mpn) = (self.id.to_lowercase(), self.mpn.to_lowercase());
        let misspelt = |w: &str| {
            let k = if w.chars().count() >= 7 { 2 } else { 1 };
            w.chars().count() >= 4
                && w.chars().all(|c| c.is_alphabetic())
                && words.iter().any(|x| x.chars().count().abs_diff(w.chars().count()) <= k && strsim::damerau_levenshtein(w, x) <= k)
        };
        let word_score = |w: &str| -> Option<u32> {
            if w.len() <= 2 && w.chars().all(|c| c.is_ascii_alphabetic()) {
                if w.eq_ignore_ascii_case(&self.prefix) { Some(40) } else if words.contains(&w) { Some(30) } else { None }
            } else if id == w || mpn == w {
                Some(100)
            } else if id.starts_with(w) || mpn.starts_with(w) {
                Some(60)
            } else if words.contains(&w) {
                Some(40)
            } else if words.iter().any(|x| x.starts_with(w)) {
                Some(30)
            } else if hay.contains(w) {
                Some(20)
            } else if misspelt(w) {
                Some(5)
            } else {
                None
            }
        };
        let same = same_terms();
        let lower = query.to_lowercase();
        let raw: Vec<&str> = lower.split_whitespace().collect();
        let mut total = 0;
        let mut i = 0;
        let mut key = String::new();
        while i < raw.len() {
            let s = if let Some((next, group)) = synonym_hit(&raw, i, same, &mut key) {
                i = next;
                same.groups[group].iter().filter_map(|term| phrase_score(term, &words, &word_score)).filter(|&s| s > 5).max()?
            } else {
                let w = raw[i];
                i += 1;
                word_score(w)?
            };
            total += s;
        }
        Some(total)
    }
}

/// Groups of terms that mean the same kind of part, lower case. A search for any one of them
/// also finds parts whose text uses another, so "PMOS", "P-MOS", "P channel" and "PFET" all find
/// P-channel MOSFETs. Terms are matched as whole words (spaces and hyphens are alike).
const SAME_WORDS: &[&[&str]] = &[
    &["pmos", "p-mos", "p-mosfet", "p channel", "p-channel", "pfet", "p-fet", "p mosfet"],
    &["nmos", "n-mos", "n-mosfet", "n channel", "n-channel", "nfet", "n-fet", "n mosfet"],
    // Not "regulator": a switching one is no LDO.
    &["ldo", "low dropout", "low-dropout"],
    &["buck", "step-down"],
    &["esd", "tvs"],
    &["xtal", "crystal"],
    &["pot", "potentiometer"],
    &["cap", "capacitor"],
    &["led", "light emitting diode"],
];

/// The equal-term table above, split into words and indexed once for every search.
struct SameTerms {
    groups: Vec<Vec<Vec<String>>>,
    index: std::collections::HashMap<String, usize>,
    max_span: usize,
}

fn lower_words(term: &str) -> Vec<String> {
    term.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

fn same_terms() -> &'static SameTerms {
    static SAME: std::sync::OnceLock<SameTerms> = std::sync::OnceLock::new();
    SAME.get_or_init(|| {
        let mut index = std::collections::HashMap::new();
        let mut groups: Vec<Vec<Vec<String>>> = vec![];
        let mut max_span = 1;
        for group in SAME_WORDS {
            let mut terms: Vec<Vec<String>> = vec![];
            for &term in *group {
                let lower = term.to_lowercase();
                let words = lower_words(&lower);
                if words.is_empty() { continue; }
                let normalized = words.join(" ");
                let g = groups.len();
                index.entry(lower.clone()).or_insert(g);
                index.entry(normalized).or_insert(g);
                max_span = max_span.max(lower.split_whitespace().count()).max(words.len());
                // "low-dropout" and "low dropout" are the same words: both are looked up, one is kept.
                if terms.contains(&words) { continue; }
                terms.push(words);
            }
            if !terms.is_empty() { groups.push(terms); }
        }
        SameTerms { groups, index, max_span }
    })
}

fn synonym_hit(raw: &[&str], i: usize, same: &SameTerms, key: &mut String) -> Option<(usize, usize)> {
    for j in (i + 1..=(i + same.max_span).min(raw.len())).rev() {
        key.clear();
        for (n, word) in raw[i..j].iter().enumerate() {
            if n > 0 { key.push(' '); }
            key.push_str(word);
        }
        if let Some(&group) = same.index.get(key.as_str()) { return Some((j, group)); }
    }
    None
}

fn phrase_score(term: &[String], words: &[&str], word_score: &impl Fn(&str) -> Option<u32>) -> Option<u32> {
    if term.len() == 1 {
        word_score(&term[0])
    } else if words.windows(term.len()).any(|win| win.iter().zip(term).all(|(w, t)| *w == t.as_str())) {
        Some(40)
    } else {
        None
    }
}

/// What a designator prefix says a part is: the one map behind the library's kind filter, the
/// words a newcomer types to find it ("button" finds a switch) and which kinds take a value when
/// placed. Use [`kind_of_prefix`]; do not match on prefixes elsewhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrefixKind {
    /// The name `library.search` filters by (`category`).
    pub name: &'static str,
    /// Extra search words for the kind, lower case.
    pub words: &'static str,
    /// Resistors, capacitors, inductors and ferrites: the value is chosen when placing.
    pub passive: bool,
}

/// The kind a designator prefix (`R`, `C`, `SW`...) stands for; `Other` for anything unlisted.
pub fn kind_of_prefix(prefix: &str) -> PrefixKind {
    let k = |name, words, passive| PrefixKind { name, words, passive };
    match prefix {
        "R" => k("Resistor", "resistor", true),
        // Networks and variable resistors take no typed value when placed.
        "RN" | "RV" | "VR" => k("Resistor", "", false),
        "C" => k("Capacitor", "capacitor cap", true),
        "L" => k("Inductor", "inductor", true),
        "FB" => k("Ferrite", "", true),
        "D" | "LED" => k("Diode", "diode", false),
        "Q" => k("Transistor", "", false),
        "U" | "IC" => k("IC", "ic chip", false),
        "Y" | "X" => k("Crystal", "crystal oscillator", false),
        "J" | "P" | "CN" | "H" => k("Connector", "connector socket plug", false),
        "SW" | "S" => k("Switch", "switch button push", false),
        "F" => k("Fuse", "", false),
        "TP" => k("Test point", "", false),
        "FID" => k("Fiducial", "", false),
        _ => k("Other", "", false),
    }
}

impl Part {
    /// The kind of part a newcomer filters by, from the designator prefix.
    pub fn category(&self) -> &'static str {
        kind_of_prefix(&self.prefix).name
    }
    /// The Type placed instances get, from the `ComponentKind` parameter; Standard when it has none.
    pub fn part_type(&self) -> coppercraft_model::sch::PartType {
        self.param(coppercraft_model::pcb::COMPONENT_KIND).and_then(coppercraft_model::sch::PartType::named).unwrap_or_default()
    }
}

/// What a search is narrowed to (`library.search`, the Components panel filters). Every field
/// that is set must hold; empty means no limit.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Filter {
    /// A word of the footprint name, any case: `0603`, `SOIC`.
    pub package: String,
    /// One of `Part::category`, any case.
    pub category: String,
    pub trust: Option<Trust>,
    pub has_mpn: Option<bool>,
    /// Parameter name and the text its value must contain. A blank name is any parameter, a blank
    /// value any part that has the parameter, and both blank no limit.
    pub params: Vec<(String, String)>,
}

impl Filter {
    pub fn is_empty(&self) -> bool {
        self.package.is_empty() && self.category.is_empty() && self.trust.is_none() && self.has_mpn.is_none() && self.params.is_empty()
    }
    pub fn accepts(&self, p: &Part) -> bool {
        let has = |hay: &str, w: &str| hay.to_lowercase().contains(&w.to_lowercase());
        (self.package.is_empty() || has(&p.footprint.name, &self.package))
            && (self.category.is_empty() || p.category().eq_ignore_ascii_case(&self.category))
            && self.trust.is_none_or(|t| p.trust() == t)
            && self.has_mpn.is_none_or(|m| m == !p.mpn.trim().is_empty())
            && self.params.iter().all(|(k, v)| (k.is_empty() && v.is_empty()) || p.params.iter().any(|q| (k.is_empty() || q.name.eq_ignore_ascii_case(k)) && has(&q.value, v)))
    }
}

/// A set of parts to place from: the built-ins first, then pinned libraries and the project's
/// own library; a later part wins a clash of ids, and searches list the later ones first.
#[derive(Debug, Clone)]
pub struct Library {
    pub parts: Vec<Part>,
    /// How many of `parts` are the built-ins; everything after is loaded from `.cclib` files.
    pub base: usize,
}

impl Default for Library {
    fn default() -> Library {
        let parts = starter().to_vec();
        Library { base: parts.len(), parts }
    }
}

/// Starter part ids that are no longer listed, and the part each one is now.
const RETIRED: [(&str, &str); 1] = [("TYPE-C-31-M-12", "USB-C-16P")];

/// The parts that only their id finds, as no list or search shows them: the connectors with their
/// earlier symbol, and the symbols of parts whose pinout is not chosen yet ([`generics::later`]).
pub fn unlisted() -> impl Iterator<Item = &'static Part> {
    connectors::plain().iter().chain(generics::later())
}

/// The id a starter part is listed under today, when `id` is one it had before.
pub fn renamed(id: &str) -> Option<&'static str> {
    RETIRED.iter().find(|(old, _)| old.eq_ignore_ascii_case(id)).map(|r| r.1)
}

impl Library {
    /// The part with this id, the last added first. An id that a starter part once had finds the
    /// part that took its place, so older projects and scripts keep working. The [`unlisted`] parts
    /// are found too.
    pub fn get(&self, id: &str) -> Option<&Part> {
        let by_id = |id: &str| self.parts.iter().rev().find(|p| p.id.eq_ignore_ascii_case(id)).or_else(|| unlisted().find(|p| p.id.eq_ignore_ascii_case(id)));
        by_id(id).or_else(|| by_id(renamed(id)?))
    }
    /// Whether a component that says it is part `reference` is part `id` here, which it also is
    /// under an id that part had before.
    pub fn refers_to(&self, reference: &str, id: &str) -> bool {
        reference.eq_ignore_ascii_case(id) || renamed(reference) == Some(id) && self.get(reference).is_some_and(|p| p.id == id)
    }
    /// Parts matching `query`, best match first (Part::score); equal scores list the project's
    /// own library first, then pinned libraries, then the built-ins.
    pub fn search<'a>(&'a self, query: &str) -> impl Iterator<Item = &'a Part> + 'a {
        self.hits(query).into_iter().map(|i| &self.parts[i])
    }
    /// The indexes into `parts` that `search` returns, in the same order.
    pub fn hits(&self, query: &str) -> Vec<usize> {
        let base = self.base.min(self.parts.len());
        let mut hits: Vec<(u32, usize)> = (base..self.parts.len()).rev().chain(0..base).filter_map(|i| self.parts[i].score(query).map(|s| (s, i))).collect();
        hits.sort_by(|a, b| b.0.cmp(&a.0));
        hits.into_iter().map(|h| h.1).collect()
    }
    /// `hits` narrowed by `filter`.
    pub fn hits_filtered(&self, query: &str, filter: &Filter) -> Vec<usize> {
        let mut h = self.hits(query);
        if !filter.is_empty() {
            h.retain(|&i| filter.accepts(&self.parts[i]));
        }
        h
    }
    /// The MPNs (lower case) that two or more parts with different ids carry, for flagging a
    /// project part that repeats a starter part.
    pub fn duplicate_mpns(&self) -> std::collections::HashSet<String> {
        let mut seen: std::collections::HashMap<String, &str> = Default::default();
        let mut dup = std::collections::HashSet::new();
        for p in &self.parts {
            let m = p.mpn.trim().to_lowercase();
            if m.is_empty() { continue }
            match seen.get(&m) {
                Some(id) if !id.eq_ignore_ascii_case(&p.id) => drop(dup.insert(m)),
                Some(_) => {}
                None => drop(seen.insert(m, &p.id)),
            }
        }
        dup
    }
    /// The distinct parameter names of the parts, sorted, one of each whatever its case.
    pub fn param_names(&self) -> Vec<String> {
        let names = self.parts.iter().flat_map(|p| &p.params).filter(|q| !q.name.is_empty());
        let mut seen: std::collections::BTreeMap<String, &str> = Default::default();
        for q in names {
            seen.entry(q.name.to_lowercase()).or_insert(&q.name);
        }
        seen.into_values().map(str::to_string).collect()
    }
    pub fn add(&mut self, parts: impl IntoIterator<Item = Part>) {
        self.parts.extend(parts);
    }
}

pub fn pin_type_name(p: PinType) -> &'static str {
    pintable::type_word(p)
}

// ---- built-ins

const LINE: Coord = 254_000; // 10 mil symbol lines
const SILK: Coord = 150_000;

fn pin(number: &str, name: &str, at: Point, angle: f64, length: Coord) -> Pin {
    Pin { number: number.into(), name: name.into(), at, length, angle, electrical: PinType::Passive, hidden: false, hide_number: false, hide_name: false, part: 0, number_size: 0, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None }
}

fn mils(x: f64, y: f64) -> Point {
    pt(mil(x), mil(y))
}
fn mms(x: f64, y: f64) -> Point {
    pt(mm(x), mm(y))
}

fn item(n: u64, kind: pcb::Kind) -> pcb::Item {
    pcb::Item { id: Id(n), origin: None, net: None, kind }
}

fn silk(a: Point, b: Point) -> pcb::Kind {
    pcb::Kind::Track { layer: Layer::TopOverlay, a, b, width: SILK }
}

/// The designator text on silk. `.Designator` is replaced with the real one when placed, and
/// [`label::centre_designator`] puts it above the courtyard.
fn designator() -> pcb::Kind {
    pcb::Kind::Text(pcb::Text { layer: Layer::TopOverlay, at: Point::ZERO, text: ".Designator".into(), height: mm(1.0), width: None, stroke: SILK, angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false })
}

fn smd(name: &str, at: Point, size: Point) -> pcb::Kind {
    pcb::Kind::Pad(Pad { name: name.into(), at, angle: 0.0, layer: Layer::Copper(0), shape: PadShape::RoundRect(25), size, bottom: None, mid: None, expansion: Default::default(), hole: None, net: None })
}

fn tht(name: &str, at: Point, size: Coord, drill: Coord, square: bool) -> pcb::Kind {
    pcb::Kind::Pad(Pad {
        name: name.into(),
        at,
        angle: 0.0,
        layer: Layer::MultiLayer,
        shape: if square { PadShape::Rect } else { PadShape::Round },
        size: pt(size, size),
        bottom: None, mid: None, expansion: Default::default(),
        hole: Some(Hole { diameter: drill, slot: None, plated: true }),
        net: None,
    })
}

/// A two-pad chip footprint (0402/0603/0805...): pad centre spacing, pad size. The body is
/// outlined IPC style: a line above and below the pads, just outside the silk-to-mask clearance,
/// running the full width of the pads, so it reads as one outline and survives the clipping. A
/// polarised part (LED, diode) gets a cathode bar beside pad 1.
fn chip(name: &str, pitch: f64, pad: (f64, f64), _body: (f64, f64), polarised: bool) -> Footprint {
    let clear = (tidy::MASK_EXPANSION + tidy::SILK_TO_MASK + SILK / 2 + 500) as f64 / 1e6;
    let by = pad.1 / 2.0 + clear;
    let bx = pitch / 2.0 + pad.0 / 2.0;
    let mut items = vec![item(1, smd("1", mms(-pitch / 2.0, 0.0), mms(pad.0, pad.1))), item(2, smd("2", mms(pitch / 2.0, 0.0), mms(pad.0, pad.1)))];
    let x0 = if polarised { -(bx + clear) } else { -bx };
    items.push(item(3, silk(mms(x0, by), mms(bx, by))));
    items.push(item(4, silk(mms(x0, -by), mms(bx, -by))));
    if polarised {
        // A bar beside pad 1 (the cathode) joining the two lines, outside the pad's mask clearance.
        items.push(item(5, silk(mms(x0, by), mms(x0, -by))));
    }
    items.push(item(6, designator()));
    let mut f = Footprint { name: name.into(), description: String::new(), items, bodies: vec![] };
    tidy::courtyard_from_pads(&mut f);
    tidy::finish_footprint(&mut f);
    label::centre_designator(&mut f);
    f
}

fn two_pin_symbol(shapes: Vec<Shape>, names: [&str; 2], numbers: [&str; 2], half: f64) -> Symbol {
    let len = mil(200.0 - half);
    // Numbers on a resistor or capacitor are clutter; a name is kept when it says more (A, K).
    let end = |i: usize, x: f64, angle| Pin { hide_number: true, hide_name: names[i] == numbers[i], ..pin(numbers[i], names[i], mils(x, 0.0), angle, len) };
    Symbol { pins: vec![end(0, -half, 180.0), end(1, half, 0.0)], shapes, ..Default::default() }
}

/// The starter parts: chip resistors, capacitors and LEDs, transistors, regulators, ICs in
/// SOT-23/SOIC/TSSOP, headers, connectors, a switch, a crystal and a USB-C receptacle. All are
/// generated from parameters in [`mod@generate`].
pub fn builtin() -> Vec<Part> {
    generate::all().into_iter().map(trust::annotate).map(|mut p| {
        tidy::finish_footprint(&mut p.footprint);
        p
    }).collect()
}

/// What a new project can place with no setup: the hand-picked [`builtin`] parts plus the
/// generated standard library ([`stdlib::families`]: every chip resistor and capacitor value,
/// LEDs, headers, USB, crystals). Generated parts are all unverified and carry their
/// `footprint_source`; the ones that fail [`stdlib::check`] or repeat a built-in id or MPN are left out.
/// Built once per process and shared: reading it again costs nothing.
pub fn starter() -> &'static [Part] {
    static CACHE: std::sync::OnceLock<Vec<Part>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        let mut parts = builtin();
        let mut seen: std::collections::HashSet<String> = parts.iter().map(|p| p.id.to_ascii_lowercase()).collect();
        let numbers: std::collections::HashSet<String> = parts.iter().filter(|p| !p.mpn.is_empty()).map(|p| p.mpn.to_ascii_lowercase()).collect();
        for fam in stdlib::families() {
            for mut p in fam.parts {
                if numbers.contains(&p.mpn.to_ascii_lowercase()) || seen.contains(&p.id.to_ascii_lowercase()) || !stdlib::check(&p).is_empty() {
                    continue;
                }
                seen.insert(p.id.to_ascii_lowercase());
                p.verified = None;
                p.checked_against.clear();
                tidy::finish_footprint(&mut p.footprint);
                parts.push(p);
            }
        }
        parts
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_project_can_place_an_0603_resistor_from_the_starter_library() {
        let lib = Library::default();
        // Generated parts with a known orderable number are named by it (this one is Yageo's 10k 0603).
        let p = lib.get("RC0603FR-0710KL").expect("generated 0603 10k");
        assert_eq!((p.param("Value"), p.param("Package")), (Some("10k"), Some("0603")));
        assert!(p.trust() == Trust::Unverified && p.footprint_source.is_some());
        assert!(lib.parts.len() > 300 && lib.base == lib.parts.len());
        let mut ids: Vec<String> = lib.parts.iter().map(|p| p.id.to_ascii_lowercase()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), lib.parts.len(), "ids are unique");
        let built_in: std::collections::HashSet<String> = builtin().into_iter().map(|p| p.id).collect();
        assert!(lib.parts.iter().filter(|p| !built_in.contains(&p.id)).all(|p| p.trust() == Trust::Unverified));
    }

    #[test]
    fn search_finds_kind_words() {
        let lib = Library::default();
        assert!(lib.search("button").any(|p| p.id == "SW-TACT-6MM"));
        assert!(lib.search("usb connector").any(|p| p.id == "USB-C-RECEPTACLE-16P"));
    }

    #[test]
    fn search_covers_prefix_footprint_and_value() {
        let lib = Library::default();
        let ids = |q: &str| lib.parts.iter().filter(|p| p.matches(q)).map(|p| p.id.clone()).collect::<Vec<_>>();
        let r = ids("R");
        assert!(!r.is_empty() && r.iter().all(|id| lib.get(id).unwrap().prefix == "R"), "R finds resistors only: {r:?}");
        assert!(ids("0603").iter().any(|id| id == "RES-0603"), "footprint size finds the part");
        assert!(ids("10k").iter().any(|id| id.starts_with("RES-")), "a value finds the part");
        assert!(ids("res 0603").contains(&"RES-0603".to_string()));
        assert!(ids("nosuchpart").is_empty());
    }

    #[test]
    fn search_forgives_typos_and_ranks_the_best_match_first() {
        let lib = Library::default();
        let ids = |q: &str| lib.search(q).map(|p| p.id.clone()).collect::<Vec<_>>();
        assert!(ids("resitor 0603").contains(&"RES-0603".to_string()), "one letter swapped");
        assert!(ids("capacitr").iter().any(|id| lib.get(id).unwrap().prefix == "C"), "one letter missing");
        assert!(ids("conector").contains(&"USB-C-RECEPTACLE-16P".to_string()));
        assert_eq!(ids("RES-0603").first().map(String::as_str), Some("RES-0603"), "the exact id comes first");
        let some = lib.parts.iter().find(|p| p.mpn.len() > 4 && !p.mpn.contains(char::is_whitespace)).expect("a part with an MPN");
        assert_eq!(lib.search(&some.mpn).next().map(|p| p.id.as_str()), Some(some.id.as_str()), "the exact MPN comes first");
        assert!(ids("xqzvbn").is_empty(), "nonsense still finds nothing");
        let nf = lib.parts.iter().filter(|p| p.matches("100nf")).all(|p| p.params.iter().any(|v| v.value.to_lowercase().contains("100n")) || p.description.to_lowercase().contains("100n"));
        assert!(nf, "values are never matched loosely");
    }


    #[test]
    fn search_treats_equal_terms_alike() {
        let lib = Library::default();
        let ids = |q: &str| lib.search(q).map(|p| p.id.clone()).collect::<Vec<_>>();
        for group in SAME_WORDS {
            let first = ids(group[0]);
            for term in &group[1..] {
                assert_eq!(ids(*term), first, "{term} and {} find the same parts", group[0]);
            }
        }
        for term in ["PMOS", "P-MOS", "P MOS", "P channel", "P-channel", "PFET", "p-fet"] {
            let found = ids(term);
            assert!(found.iter().any(|id| id == "AO3401A"), "{term} finds the P-channel MOSFET: {found:?}");
            assert!(!found.iter().any(|id| matches!(id.as_str(), "AO3400A" | "BSS138" | "SOT23-NMOS")), "{term} finds no N-channel part: {found:?}");
        }
        for term in ["NMOS", "N-MOS", "N MOS", "N channel", "N-channel", "NFET", "n-fet"] {
            let found = ids(term);
            assert!(found.iter().any(|id| id == "AO3400A"), "{term} finds the N-channel MOSFET: {found:?}");
            assert!(found.iter().any(|id| id == "BSS138"), "{term} finds the N-channel MOSFET BSS138");
            let n = found.iter().position(|id| id == "AO3400A").expect("AO3400A is found");
            assert!(found.iter().position(|id| id == "AO3401A").is_none_or(|p| n < p), "{term} lists no P-channel part above an N-channel one: {found:?}");
        }
        for (term, id) in [("regulator", "LDO-SOT23-5"), ("ldo", "LDO-SOT23-5"), ("low dropout", "LDO-SOT23-5"), ("buck", "TPS62160DSG"), ("step-down", "TPS62160DSG"), ("tvs", "USBLC6-2SC6"), ("esd", "USBLC6-2SC6"), ("xtal", "ABM8-24.000MHZ-B2-T"), ("crystal", "ABM8-24.000MHZ-B2-T"), ("cap", "CAP-0603"), ("capacitor", "CAP-0603"), ("led", "LED-0603"), ("light emitting diode", "LED-0603")] {
            assert!(ids(term).iter().any(|found| found == id), "{term} finds {id}");
        }
        assert!(!ids("ldo").iter().any(|id| id == "TPS62160DSG"), "a step-down converter is no LDO");
    }

    #[test]
    fn search_exact_numbers_stay_first_with_equal_terms() {
        let lib = Library::default();
        let first = |q: &str| lib.search(q).next().map(|p| p.id.clone());
        for (q, id) in [("AO3401A", "AO3401A"), ("P-channel AO3401A", "AO3401A"), ("pmos AO3401A", "AO3401A"), ("LDO-SOT23-5", "LDO-SOT23-5"), ("regulator LDO-SOT23-5", "LDO-SOT23-5"), ("TPS62160DSG", "TPS62160DSG"), ("buck TPS62160DSG", "TPS62160DSG"), ("XTAL-3225-12M", "XTAL-3225-12M")] {
            assert_eq!(first(q).as_deref(), Some(id), "{q}");
        }
    }

    #[test]
    fn search_leaves_words_outside_the_table_as_before() {
        let lib = Library::default();
        let old_score = |p: &Part, query: &str| -> Option<u32> {
            let kind = kind_of_prefix(&p.prefix).words;
            let hay = format!("{} {} {} {} {} {} {kind}", p.id, p.mpn, p.manufacturer, p.description, p.footprint.name, p.params.iter().map(|q| q.value.as_str()).collect::<Vec<_>>().join(" ")).to_lowercase();
            let words: Vec<&str> = hay.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
            let (id, mpn) = (p.id.to_lowercase(), p.mpn.to_lowercase());
            let misspelt = |w: &str| {
                let k = if w.chars().count() >= 7 { 2 } else { 1 };
                w.chars().count() >= 4 && w.chars().all(|c| c.is_alphabetic()) && words.iter().any(|x| x.chars().count().abs_diff(w.chars().count()) <= k && strsim::damerau_levenshtein(w, x) <= k)
            };
            query.to_lowercase().split_whitespace().try_fold(0, |total, w| {
                let s = if w.len() <= 2 && w.chars().all(|c| c.is_ascii_alphabetic()) {
                    if w.eq_ignore_ascii_case(&p.prefix) { 40 } else if words.contains(&w) { 30 } else { return None }
                } else if id == w || mpn == w { 100 } else if id.starts_with(w) || mpn.starts_with(w) { 60 } else if words.contains(&w) { 40 } else if words.iter().any(|x| x.starts_with(w)) { 30 } else if hay.contains(w) { 20 } else if misspelt(w) { 5 } else { return None };
                Some(total + s)
            })
        };
        let old_hits = |q: &str| {
            let base = lib.base.min(lib.parts.len());
            let mut hits: Vec<(u32, usize)> = (base..lib.parts.len()).rev().chain(0..base).filter_map(|i| old_score(&lib.parts[i], q).map(|s| (s, i))).collect();
            hits.sort_by(|a, b| b.0.cmp(&a.0));
            hits.into_iter().map(|h| h.1).collect::<Vec<_>>()
        };
        for q in ["resistor", "0603", "sot23", "stm32", "npn", "100nf", "resitor 0603"] {
            assert_eq!(lib.hits(q), old_hits(q), "order for `{q}` is unchanged");
        }
    }

    #[test]
    fn two_pin_parts_draw_no_pin_numbers() {
        for id in ["RES-0603", "CAP-0402", "LED-0603", "IND-4x4"] {
            let Some(p) = builtin().into_iter().find(|p| p.id == id) else { panic!("no {id}") };
            assert!(p.symbol.pins.iter().all(|p| p.hide_number && (p.hide_name || p.name != p.number)), "{id}");
        }
    }

    /// One physical part is listed once, and the id the second USB-C receptacle had still finds it.
    #[test]
    fn no_starter_part_repeats_another_ones_mpn() {
        let mut lib = Library::default();
        assert_eq!(lib.duplicate_mpns(), Default::default());
        assert_eq!(lib.search("TYPE-C-31-M-12").filter(|p| p.mpn == "TYPE-C-31-M-12").count(), 1);
        assert_eq!(lib.get("type-c-31-m-12").unwrap().id, "USB-C-16P");
        // A project's own part with that id comes first.
        let own = Part { id: "TYPE-C-31-M-12".into(), ..lib.get("USB-C-16P").unwrap().clone() };
        assert!(lib.refers_to("type-c-31-m-12", "USB-C-16P") && !lib.refers_to("USB-C-16P", "TYPE-C-31-M-12"));
        lib.add([own]);
        assert_eq!(lib.get("TYPE-C-31-M-12").unwrap().id, "TYPE-C-31-M-12");
        assert!(!lib.refers_to("TYPE-C-31-M-12", "USB-C-16P"));
    }

    #[test]
    fn builtins_round_trip_and_line_up() {
        let lib = Library::default();
        for p in &lib.parts {
            assert_eq!(&cclib::parse(&cclib::to_text(std::slice::from_ref(p))).unwrap()[0], p, "{}", p.id);
            // Every pin's connection point is on the 100 mil grid, so wires snap to it.
            for pin in p.pins() {
                let h = pin.hot();
                assert!(h.x % mil(100.0) == 0 && h.y % mil(100.0) == 0, "{} pin {} at {h:?}", p.id, pin.number);
            }
            // Every symbol pin has at least one pad of the same name (shield and USB-C A/B
            // duplicates share a name), and every pad belongs to a pin.
            let pads: Vec<&Pad> = p.footprint.items.iter().filter_map(|i| if let pcb::Kind::Pad(pad) = &i.kind { Some(pad) } else { None }).collect();
            for pin in p.pins() {
                assert!(pads.iter().any(|pad| pad.name == pin.number), "{} pin {}", p.id, pin.number);
            }
            for pad in pads.iter().filter(|pad| !pad.name.is_empty()) {
                assert!(p.pins().any(|pin| pin.number == pad.name), "{} pad {}", p.id, pad.name);
            }
            let mut seen = std::collections::HashSet::new();
            assert!(p.pins().all(|pin| seen.insert(&pin.number)), "{} duplicate pin number", p.id);
            // Pads keep 0.1 mm apart.
            for (i, a) in pads.iter().enumerate() {
                for b in pads[i + 1..].iter().filter(|b| a.name.is_empty() || a.name != b.name) {
                    let sz = |p: &Pad| if (p.angle as i64).rem_euclid(180) == 90 { pt(p.size.y, p.size.x) } else { p.size };
                    let (sa, sb) = (sz(a), sz(b));
                    let dx = (a.at.x - b.at.x).abs() - (sa.x + sb.x) / 2;
                    let dy = (a.at.y - b.at.y).abs() - (sa.y + sb.y) / 2;
                    assert!(dx >= mm(0.1) || dy >= mm(0.1), "{}: pads {} and {} overlap", p.id, a.name, b.name);
                }
            }
        }
        // The hand-picked set has one 0603 LED; the starter library adds one per colour.
        let hand = builtin();
        assert_eq!(Library { base: hand.len(), parts: hand }.search("0603 led").count(), 1);
        for id in ["RES-0402", "CAP-0805", "LED-1206", "SOT23-NPN", "SOT23-NMOS", "LDO-SOT23-5", "SOIC-8", "TSSOP-20", "HDR-2x05-2.54", "JST-PH-4", "SW-TACT-6MM", "XTAL-3225", "USB-C-16P"] {
            assert!(lib.get(id).is_some(), "{id}");
        }
        let centres: Vec<i64> = lib.get("RES-0603").unwrap().footprint.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(p.at.x) } else { None }).collect();
        assert_eq!(centres, vec![mm(-0.825), mm(0.825)]);
        assert_eq!(lib.get("res-0603").unwrap().prefix, "R");
    }

    /// `(name, x, y, w, h)` of every pad in mm, Y up, as written in the KiCad reference footprints.
    fn pads(id: &str) -> Vec<(String, f64, f64, f64, f64)> {
        let lib = Library::default();
        let f = |c: Coord| c as f64 / 1e6;
        lib.get(id).unwrap().footprint.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some((p.name.clone(), f(p.at.x), f(p.at.y), f(p.size.x), f(p.size.y))) } else { None }).collect()
    }

    fn expect(id: &str, want: &[(&str, f64, f64, f64, f64)]) {
        let got = pads(id);
        assert_eq!(got.len(), want.len(), "{id} pad count");
        for (g, w) in got.iter().zip(want) {
            let ok = g.0 == w.0 && (g.1 - w.1).abs() < 0.05 && (g.2 - w.2).abs() < 0.05 && (g.3 - w.3).abs() < 0.05 && (g.4 - w.4).abs() < 0.05;
            assert!(ok, "{id}: got {g:?}, want {w:?}");
        }
    }

    #[test]
    fn land_patterns_match_reference_dimensions() {
        expect("RES-0402", &[("1", -0.51, 0.0, 0.54, 0.64), ("2", 0.51, 0.0, 0.54, 0.64)]);
        expect("RES-0603", &[("1", -0.825, 0.0, 0.8, 0.95), ("2", 0.825, 0.0, 0.8, 0.95)]);
        expect("RES-0805", &[("1", -0.9125, 0.0, 1.025, 1.4), ("2", 0.9125, 0.0, 1.025, 1.4)]);
        expect("RES-1206", &[("1", -1.4625, 0.0, 1.125, 1.75), ("2", 1.4625, 0.0, 1.125, 1.75)]);
        expect("LED-1206", &[("1", -1.4, 0.0, 1.25, 1.75), ("2", 1.4, 0.0, 1.25, 1.75)]);
        // The numbers each document prints: length along the lead, width, and rows from centre to centre.
        // SOT-23: onsemi 98ASB42226B issue AV, recommended mounting footprint: 0.95 x 0.56, rows 1.95 apart.
        let three = |x: f64, l: f64, w: f64| [("1", -x, 0.95, l, w), ("2", -x, -0.95, l, w), ("3", x, 0.0, l, w)];
        for id in ["SOT23-NPN", "SOT23-NMOS", "LDO-SOT23-3", "BSS138", "MMBT3904", "MMBT3906"] {
            expect(id, &three(0.975, 0.95, 0.56));
        }
        // SOT-23-5 and -6: TI DBV0005A (4214839/K) and DBV0006A (4214840/G): 1.1 x 0.6, rows 2.6 apart.
        let five = |x: f64, l: f64, w: f64| [("1", -x, 0.95, l, w), ("2", -x, 0.0, l, w), ("3", -x, -0.95, l, w), ("4", x, -0.95, l, w), ("5", x, 0.95, l, w)];
        let six = |x: f64, l: f64, w: f64| [("1", -x, 0.95, l, w), ("2", -x, 0.0, l, w), ("3", -x, -0.95, l, w), ("4", x, -0.95, l, w), ("5", x, 0.0, l, w), ("6", x, 0.95, l, w)];
        expect("SOT23-5", &five(1.3, 1.1, 0.6));
        expect("LDO-SOT23-5", &five(1.3, 1.1, 0.6));
        expect("SOT23-6", &six(1.3, 1.1, 0.6));
        // Parts whose own manufacturer prints other pads have those (datasheet.rs names the documents).
        expect("AO3400A", &three(1.2, 0.8, 0.8));
        expect("AO3401A", &three(1.2, 0.8, 0.8));
        expect("MCP1700T-3302E/TT", &three(1.15, 1.05, 0.65));
        expect("AP2112K-3.3TRG1", &five(1.2, 0.8, 0.55));
        expect("USBLC6-2SC6", &six(1.15, 1.2, 0.6));
        let soic = pads("SOIC-8");
        assert_eq!((soic[0].1, soic[0].2, soic[0].3, soic[0].4), (-2.7, 1.905, 1.55, 0.6));
        assert_eq!((soic[7].1, soic[7].2), (2.7, 1.905));
        let tssop = pads("TSSOP-20");
        assert_eq!((tssop[0].1, tssop[0].2, tssop[0].3, tssop[0].4), (-2.95, 2.925, 1.45, 0.45));
        expect("XTAL-3225", &[("1", -1.1, -0.85, 1.4, 1.2), ("2", 1.1, -0.85, 1.4, 1.2), ("3", 1.1, 0.85, 1.4, 1.2), ("4", -1.1, 0.85, 1.4, 1.2)]);
        // Same-numbered tact pads are the 6.5 mm apart pair.
        expect("SW-TACT-6MM", &[("1", -3.25, 2.25, 2.0, 2.0), ("1", 3.25, 2.25, 2.0, 2.0), ("2", -3.25, -2.25, 2.0, 2.0), ("2", 3.25, -2.25, 2.0, 2.0)]);
        for (id, n) in [("JST-PH-2", 2), ("JST-PH-3", 3), ("JST-PH-4", 4)] {
            let p = pads(id);
            assert_eq!(p.len(), n);
            for (i, pad) in p.iter().enumerate() {
                assert_eq!((pad.0.as_str(), pad.1, pad.2, pad.3, pad.4), ((i + 1).to_string().as_str(), 2.0 * i as f64, 0.0, 1.2, 1.75), "{id}");
            }
        }
    }

    #[test]
    fn usb_c_matches_hro_type_c_31_m_12() {
        let lib = Library::default();
        let part = lib.get("USB-C-16P").unwrap();
        assert_eq!(part.mpn, "TYPE-C-31-M-12");
        // The part says which drawing each number came from, and stays unverified.
        let note = part.footprint_source.as_ref().unwrap()["note"].as_str().unwrap();
        assert!(["Recommend P.C.B Layout", "2020.12.08", "5.79", "unverified"].iter().all(|w| note.contains(w)) && !note.contains("KiCad"), "{note}");
        let got = pads("USB-C-16P");
        let contacts: Vec<_> = got.iter().take(12).collect();
        // The Recommend PCB Layout: GND 6.40 and VBUS 4.80 apart, 0.5 mm signal pitch, 1.14 mm long pads.
        let want = [("A1B12", -3.2, 0.6), ("A4B9", -2.4, 0.6), ("B8", -1.75, 0.3), ("A5", -1.25, 0.3), ("B7", -0.75, 0.3), ("A6", -0.25, 0.3), ("A7", 0.25, 0.3), ("B6", 0.75, 0.3), ("A8", 1.25, 0.3), ("B5", 1.75, 0.3), ("B4A9", 2.4, 0.6), ("B1A12", 3.2, 0.6)];
        let signals = [("A1B12", "GND"), ("A4B9", "VBUS"), ("B8", "SBU2"), ("A5", "CC1"), ("B7", "D-"), ("A6", "D+"), ("A7", "D-"), ("B6", "D+"), ("A8", "SBU1"), ("B5", "CC2"), ("B4A9", "VBUS"), ("B1A12", "GND"), ("S1", "SHIELD")];
        assert_eq!(part.symbol.pins.len(), signals.len());
        for (number, name) in signals {
            assert!(part.symbol.pins.iter().any(|p| p.number == number && p.name == name), "{number} is {name}");
        }
        for (g, w) in contacts.iter().zip(want) {
            assert!(g.0 == w.0 && (g.1 - w.1).abs() < 1e-9 && (g.2 - 3.675).abs() < 1e-9 && (g.3 - w.2).abs() < 1e-9 && (g.4 - 1.14).abs() < 1e-9, "{g:?}");
        }
        // The board edge is 5.79 mm in front of the pegs, so the 0.49 mm of shell in front of it overhangs.
        assert!(part.footprint.items.iter().any(|i| matches!(&i.kind, pcb::Kind::Track { layer, a, b, .. } if *layer == pcb::Layer::BOARD_EDGE && a.y == b.y && a.y == mm(-3.185))));
        let holes: Vec<&Pad> = part.footprint.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(p) } else { None }).skip(12).collect();
        assert_eq!(holes.len(), 6);
        // Four plated shield slots (0.6 x 1.7 at the rear, 0.6 x 1.4 at the front, 8.65 apart), two 0.60 mm NPTH pegs.
        let slots: Vec<_> = holes.iter().filter(|p| p.name == "S1").map(|p| (p.at.x, p.at.y, p.size, p.hole.as_ref().unwrap().diameter, p.hole.as_ref().unwrap().slot.unwrap())).collect();
        let (rear, front) = (pt(mm(2.0), mm(0.9)), pt(mm(1.7), mm(0.9)));
        assert_eq!(
            slots,
            vec![
                (mm(-4.325), mm(3.105), rear, mm(0.6), mm(1.7)),
                (mm(-4.325), mm(-1.075), front, mm(0.6), mm(1.4)),
                (mm(4.325), mm(3.105), rear, mm(0.6), mm(1.7)),
                (mm(4.325), mm(-1.075), front, mm(0.6), mm(1.4))
            ]
        );
        assert!(holes.iter().filter(|p| p.name.is_empty()).all(|p| p.hole.as_ref().is_some_and(|h| !h.plated && h.diameter == mm(0.6) && p.at.y == mm(2.605) && p.at.x.abs() == mm(2.89))));
    }


    /// The named pad `n` (first match) as `(x, y, w, h)` in mm.
    fn pad(id: &str, n: &str) -> (f64, f64, f64, f64) {
        let p = pads(id).into_iter().find(|p| p.0 == n).unwrap_or_else(|| panic!("{id} has no pad {n}"));
        (p.1, p.2, p.3, p.4)
    }

    fn close(id: &str, n: &str, want: (f64, f64, f64, f64)) {
        let g = pad(id, n);
        let ok = (g.0 - want.0).abs() < 0.05 && (g.1 - want.1).abs() < 0.05 && (g.2 - want.2).abs() < 0.05 && (g.3 - want.3).abs() < 0.05;
        assert!(ok, "{id} pad {n}: got {g:?}, want {want:?}");
    }

    /// Reference values: the document `packages::source` names, where it names one; otherwise the pads of KiCad 10's stock footprints (Y flipped to Y up).
    #[test]
    fn new_generators_match_kicad_reference_dimensions() {
        let lib = Library::default();
        let fp = |f: &coppercraft_model::pcb::Footprint, n: &str| {
            let p = f.items.iter().find_map(|i| if let pcb::Kind::Pad(p) = &i.kind { (p.name == n).then_some(p) } else { None }).unwrap_or_else(|| panic!("{} has no pad {n}", f.name));
            let f = |c: Coord| c as f64 / 1e6;
            (f(p.at.x), f(p.at.y), f(p.size.x), f(p.size.y))
        };
        let near = |name: &str, g: (f64, f64, f64, f64), w: (f64, f64, f64, f64)| assert!((g.0 - w.0).abs() < 0.05 && (g.1 - w.1).abs() < 0.05 && (g.2 - w.2).abs() < 0.05 && (g.3 - w.3).abs() < 0.05, "{name}: got {g:?}, want {w:?}");
        // QFN-56 7x7 P0.4 EP3.2 (RP2040), QFN-32 5x5 P0.5, QFN-16 3x3 P0.5, QFN-48 7x7 P0.5.
        let q = generate::qfn(56, 0.4, 7.0, Some((3.2, 3.2)));
        near("qfn56 1", fp(&q, "1"), (-3.4375, 2.6, 0.875, 0.2));
        near("qfn56 14", fp(&q, "14"), (-3.4375, -2.6, 0.875, 0.2));
        near("qfn56 25", fp(&q, "25"), (1.4 - 0.0, -3.4375, 0.2, 0.875));
        near("qfn56 32", fp(&q, "32"), (3.4375, -1.4, 0.875, 0.2));
        near("qfn56 48", fp(&q, "48"), (0.6, 3.4375, 0.2, 0.875));
        near("qfn56 EP", fp(&q, "EP"), (0.0, 0.0, 3.2, 3.2));
        let paste = q.items.iter().find_map(|i| if let pcb::Kind::Pad(p) = &i.kind { (p.name == "EP").then_some(p.expansion.paste) } else { None }).unwrap();
        assert!(paste.is_some_and(|p| p < 0), "exposed pad paste is windowed");
        let q = generate::qfn(32, 0.5, 5.0, Some((3.45, 3.45)));
        near("qfn32 1", fp(&q, "1"), (-2.4375, 1.75, 0.875, 0.25));
        let q = generate::qfn(16, 0.5, 3.0, Some((1.7, 1.7)));
        near("qfn16 1", fp(&q, "1"), (-1.4625, 0.75, 0.825, 0.25));
        let q = generate::qfn(48, 0.5, 7.0, Some((5.6, 5.6)));
        near("qfn48 48", fp(&q, "48"), (-2.75, 3.4375, 0.25, 0.875));
        // DFN-8 3x3 P0.65 EP1.55x2.4.
        let d = generate::dfn(8, 0.65, 3.0, 3.0, Some((1.55, 2.4)));
        near("dfn8 1", fp(&d, "1"), (-1.55, 0.975, 0.65, 0.35));
        near("dfn8 5", fp(&d, "5"), (1.55, -0.975, 0.65, 0.35));
        near("dfn8 EP", fp(&d, "EP"), (0.0, 0.0, 1.55, 2.4));
        // TQFP-32 7x7 P0.8, LQFP-48 7x7 P0.5, TQFP-44 10x10 P0.8.
        let f = generate::qfp(32, 0.8, 7.0, None, None);
        near("tqfp32 1", fp(&f, "1"), (-4.25, 2.8, 1.6, 0.55));
        near("tqfp32 9", fp(&f, "9"), (-2.8, -4.25, 0.55, 1.6));
        near("tqfp32 25", fp(&f, "25"), (2.8, 4.25, 0.55, 1.6));
        let f = generate::qfp(48, 0.5, 7.0, None, None);
        near("lqfp48 1", fp(&f, "1"), (-4.1625, 2.75, 1.475, 0.3));
        near("lqfp48 37", fp(&f, "37"), (2.75, 4.1625, 0.3, 1.475));
        let f = generate::qfp(44, 0.8, 10.0, None, None);
        near("tqfp44 1", fp(&f, "1"), (-5.6625, 4.0, 1.475, 0.55));
        // Diodes.
        for (id, x, w, h) in [("D-SOD-123", 1.65, 0.9, 1.2), ("D-SOD-323", 1.115, 0.63, 0.83), ("D-SMA", 2.0, 2.0, 2.0), ("D-SMB", 2.21, 2.159, 2.743), ("D-SMC", 3.25, 2.25, 3.79)] {
            close(id, "1", (-x, 0.0, w, h));
            close(id, "2", (x, 0.0, w, h));
        }
        close("LED-PLCC2", "1", (-1.55, 0.0, 1.5, 2.2));
        close("LED-PLCC2", "2", (1.55, 0.0, 1.5, 2.2));
        // Power packages.
        close("SOT-223", "1", (-3.05, 2.3, 1.9, 0.95));
        close("SOT-223", "3", (-3.05, -2.3, 1.9, 0.95));
        assert_eq!(pads("SOT-223").iter().filter(|p| p.0 == "2").map(|p| (p.1, p.4)).next_back(), Some((3.05, 3.25)));
        close("SOT-89", "1", (-1.95, 1.5, 1.3, 0.9));
        close("SOT-89", "3", (-1.95, -1.5, 1.3, 0.9));
        close("TO-252", "1", (-5.065, 2.285, 2.15, 1.3));
        close("TO-252", "3", (-5.065, -2.285, 2.15, 1.3));
        assert_eq!(pads("TO-252").iter().filter(|p| p.0 == "2").map(|p| (p.1, p.4)).next_back(), Some((1.6, 5.5)));
        close("SOT-363", "1", (-0.92, 0.65, 0.66, 0.3));
        close("SOT-363", "6", (0.92, 0.65, 0.66, 0.3));
        close("MSOP-8", "1", (-2.2, 0.975, 1.45, 0.45));
        close("MSOP-8", "8", (2.2, 0.975, 1.45, 0.45));
        close("MSOP-10", "1", (-2.2, 1.0, 1.4, 0.3));
        close("SSOP-16", "1", (-3.5, 2.275, 1.85, 0.45));
        close("SSOP-20", "1", (-3.6, 2.925, 1.75, 0.45));
        close("SSOP-28", "1", (-3.6, 4.225, 1.75, 0.45));
        close("SSOP-28", "28", (3.6, 4.225, 1.75, 0.45));
        // Electrolytic caps and inductors.
        for (id, x, w, h) in [("CAP-ELEC-4x5.4", 1.8, 2.6, 1.6), ("CAP-ELEC-5x5.4", 2.2, 3.0, 1.6), ("CAP-ELEC-6.3x5.4", 2.7, 3.5, 1.6), ("CAP-ELEC-6.3x7.7", 2.7, 3.5, 1.6), ("CAP-ELEC-8x10", 3.25, 3.5, 2.5), ("CAP-ELEC-10x10", 4.0, 4.0, 2.5), ("IND-4x4", 1.525, 1.5, 3.6), ("IND-6x6", 2.15, 2.0, 6.0), ("IND-8x8", 2.8, 2.6, 8.2)] {
            close(id, "1", (-x, 0.0, w, h));
            close(id, "2", (x, 0.0, w, h));
        }
        // Through hole.
        close("RES-AXIAL-10.16", "2", (10.16, 0.0, 1.6, 1.6));
        close("RES-AXIAL-7.62", "2", (7.62, 0.0, 1.6, 1.6));
        for (id, pitch) in [("CAP-RADIAL-5", 2.0), ("CAP-RADIAL-6.3", 2.5), ("CAP-RADIAL-8", 5.0), ("CAP-RADIAL-10", 5.0)] {
            close(id, "1", (0.0, 0.0, 1.6, 1.6));
            close(id, "2", (pitch, 0.0, 1.6, 1.6));
        }
        close("HDR-1x03-RA-2.54", "1", (0.0, 0.0, 1.7, 1.7));
        close("HDR-1x03-RA-2.54", "3", (0.0, -5.08, 1.7, 1.7));
        close("TERM-2-5.08", "2", (5.08, 0.0, 2.6, 2.6));
        close("TERM-2-5.00", "2", (5.0, 0.0, 2.6, 2.6));
        close("TP-1.5", "1", (0.0, 0.0, 1.5, 1.5));
        close("TP-2", "1", (0.0, 0.0, 2.0, 2.0));
        for id in ["TP-1.5", "TP-2"] {
            let s = &lib.get(id).unwrap().symbol;
            assert!(matches!(s.shapes[..], [Shape::Ellipse { filled: true, .. }]), "{id} is a circle, not a chip body");
            assert!(matches!(s.pins[..], [ref p] if p.hide_name && p.hide_number), "{id} shows no pin text");
        }
        let fid = lib.get("FIDUCIAL-1MM").unwrap();
        assert!(matches!(fid.symbol.shapes.as_slice(), [Shape::Ellipse { .. }]));
        let fp = fid.footprint.items.iter().find_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(p) } else { None }).unwrap();
        assert_eq!((fp.size.x, fp.expansion.mask), (mm(1.0), Some(mm(0.5))));
        // WS2812B 5050.
        close("WS2812B", "1", (-2.45, 1.65, 1.5, 0.9));
        close("WS2812B", "3", (2.45, -1.65, 1.5, 0.9));
    }

    /// Every real part: a symbol pin for every distinct pad, and the pinouts we are sure of.
    #[test]
    fn device_symbols_match_their_footprints() {
        let lib = Library::default();
        let devices = ["AMS1117-3.3", "AP2112K-3.3TRG1", "MCP1700T-3302E/TT", "AO3400A", "AO3401A", "BSS138", "MMBT3904", "MMBT3906", "1N4148W", "SS34", "B5819W", "USBLC6-2SC6", "CH340C", "W25Q16JVSNIQ", "RP2040", "ATMEGA328P-AU", "STM32F103C8T6", "WS2812B", "XTAL-3225-12M"];
        let expected_pins = [3, 5, 3, 3, 3, 3, 3, 3, 2, 2, 2, 6, 16, 8, 57, 32, 48, 4, 4];
        for (id, want) in devices.iter().zip(expected_pins) {
            let p = lib.get(id).unwrap_or_else(|| panic!("{id} missing"));
            let mut names: Vec<&str> = p.footprint.items.iter().filter_map(|i| if let pcb::Kind::Pad(pad) = &i.kind { Some(pad.name.as_str()) } else { None }).collect();
            names.sort();
            names.dedup();
            assert_eq!(p.symbol.pins.len(), names.len(), "{id}: symbol pins vs distinct pads");
            assert_eq!(p.symbol.pins.len(), want, "{id} pin count");
            assert!(!p.mpn.is_empty() || p.id == "XTAL-3225-12M", "{id} has an MPN");
        }
        let pin = |id: &str, n: &str| lib.get(id).unwrap().symbol.pins.iter().find(|p| p.number == n).unwrap().name.clone();
        assert_eq!((pin("AMS1117-3.3", "1"), pin("AMS1117-3.3", "2"), pin("AMS1117-3.3", "3")), ("GND".into(), "VOUT".into(), "VIN".into()));
        assert_eq!((pin("RP2040", "EP"), pin("RP2040", "46"), pin("RP2040", "47"), pin("RP2040", "26"), pin("RP2040", "20")), ("GND".into(), "USB_DM".into(), "USB_DP".into(), "RUN".into(), "XIN".into()));
        assert_eq!((pin("ATMEGA328P-AU", "29"), pin("ATMEGA328P-AU", "18"), pin("ATMEGA328P-AU", "7")), ("PC6-RESET".into(), "AVCC".into(), "PB6-XTAL1".into()));
        assert_eq!((pin("STM32F103C8T6", "44"), pin("STM32F103C8T6", "7"), pin("STM32F103C8T6", "34")), ("BOOT0".into(), "NRST".into(), "PA13".into()));
        assert_eq!((pin("CH340C", "2"), pin("CH340C", "3"), pin("CH340C", "16")), ("TXD".into(), "RXD".into(), "VCC".into()));
        // WCH's CH340 datasheet V3D, section 4: the C has its clock inside, so no crystal pins.
        assert_eq!((pin("CH340C", "7"), pin("CH340C", "8")), ("NC".into(), "~OUT".into()));
        assert_eq!((pin("W25Q16JVSNIQ", "1"), pin("W25Q16JVSNIQ", "8")), ("~CS".into(), "VCC".into()));
        assert_eq!((pin("USBLC6-2SC6", "2"), pin("USBLC6-2SC6", "5")), ("GND".into(), "VBUS".into()));
        // LCSC numbers come only from a real lookup: none on the hand-picked parts, and the generated ones only from the looked-up table.
        assert!(builtin().iter().all(|p| p.param("LCSC").is_none()));
        assert!(lib.parts.iter().all(|p| p.param("LCSC").is_none_or(|c| lcsc::lcsc_for(&p.mpn) == Some(c))));
        // Typed pins: supplies are power, the clock input an input.
        let rp = lib.get("RP2040").unwrap();
        assert_eq!(rp.symbol.pins.iter().find(|p| p.number == "1").unwrap().electrical, coppercraft_model::sch::PinType::Power);
        assert_eq!(rp.symbol.pins.iter().find(|p| p.number == "20").unwrap().electrical, coppercraft_model::sch::PinType::Input);
    }

    #[test]
    fn pin_type_names_match_the_words_the_pin_table_reads() {
        let words = [
            (PinType::Input, "in"),
            (PinType::Output, "out"),
            (PinType::Io, "bidir"),
            (PinType::Power, "power"),
            (PinType::PowerOutput, "power_out"),
            (PinType::Passive, "passive"),
            (PinType::OpenCollector, "open_collector"),
            (PinType::OpenEmitter, "open_emitter"),
            (PinType::HiZ, "hiz"),
        ];
        for (kind, word) in words {
            assert_eq!(pin_type_name(kind), word);
            assert_eq!(pintable::pin_type(word).unwrap(), kind, "{word}");
        }
        let lib = Library::default();
        let pg = lib.get("TPS62160DSG").unwrap().symbol.pins.iter().find(|p| p.number == "8").unwrap();
        assert_eq!(pin_type_name(pg.electrical), "open_collector");
    }

    #[test]
    fn trust_fields_and_3d_models() {
        let kicad = std::path::Path::new("/Applications/KiCad/KiCad.app/Contents/SharedSupport/3dmodels");
        let lib = Library::default();
        let mut with_model = 0;
        for p in &lib.parts {
            if !p.model3d.is_empty() {
                with_model += 1;
                let rel = p.model3d.strip_prefix("${KICAD10_3DMODEL_DIR}/").unwrap_or_else(|| panic!("{} model3d {}", p.id, p.model3d));
                assert!(!kicad.exists() || kicad.join(rel).exists(), "{}: {} is not in the installed KiCad", p.id, p.model3d);
            }
            // Nothing built in is claimed Verified: that needs a person (AGENTS.md rule 6).
            assert!(p.verified.is_none(), "{}", p.id);
            assert_eq!(cclib::parse(&cclib::to_text(std::slice::from_ref(p))).unwrap()[0], *p);
        }
        assert!(with_model > 60, "{with_model} parts have a 3D model");
        assert_eq!(lib.get("RES-0603").unwrap().trust(), Trust::ReferenceChecked);
        assert_eq!(lib.get("RP2040").unwrap().trust(), Trust::ReferenceChecked);
        assert_eq!(lib.get("IND-4x4").unwrap().trust(), Trust::Unverified);
        assert!(lib.get("RP2040").unwrap().datasheet.starts_with("https://datasheets.raspberrypi.com"));
        // One clock for every date: a verification is stamped with the local day, as reports are.
        assert_eq!(trust::today(), coppercraft_model::date::today());
        // An older file without the new fields still reads.
        let mut v: serde_json::Value = serde_json::to_value(lib.get("RP2040").unwrap()).unwrap();
        for k in ["datasheet", "model3d", "checked_against"] {
            v.as_object_mut().unwrap().remove(k);
        }
        assert_eq!(serde_json::from_value::<Part>(v).unwrap().trust(), Trust::Unverified);
    }

    /// Every SOT-23 names the manufacturer's document its pads are from: its own, or the package's.
    #[test]
    fn sot23_built_ins_name_the_document_of_their_pads() {
        let lib = Library::default();
        for (id, doc) in [("SOT23-NPN", "98ASB42226B"), ("SOT23-NMOS", "98ASB42226B"), ("LDO-SOT23-3", "98ASB42226B"), ("BSS138", "98ASB42226B"), ("MMBT3904", "98ASB42226B"), ("MMBT3906", "98ASB42226B"), ("SOT23-5", "DBV0005A"), ("LDO-SOT23-5", "DBV0005A"), ("SOT23-6", "DBV0006A"), ("AO3400A", "PO-00001"), ("AO3401A", "PO-00001"), ("MCP1700T-3302E/TT", "C04-2104A"), ("AP2112K-3.3TRG1", "DS39724"), ("USBLC6-2SC6", "DS4260")] {
            let p = lib.get(id).unwrap();
            assert!(p.checked_against.contains(doc) && !p.checked_against.contains("KiCad"), "{id}: {}", p.checked_against);
            assert!(p.footprint_source.is_some(), "{id} does not say where its footprint is from");
            assert!(p.model3d.contains("SOT-23"), "{id}: {}", p.model3d);
        }
    }

    #[test]
    fn a_parameter_filter_matches_by_name_value_or_either_alone() {
        let r = Library::default().get("RES-0603").unwrap().clone();
        let part = |id: &str, params: &[(&str, &str)]| Part { id: id.into(), params: params.iter().map(|(n, v)| Param { name: (*n).into(), value: (*v).into(), ..r.params[0].clone() }).collect(), ..r.clone() };
        let lib = Library { base: 0, parts: vec![part("A", &[("Tolerance", "1%"), ("Voltage", "50V")]), part("B", &[("tolerance", "5%")]), part("C", &[])] };
        let ids = |params: &[(&str, &str)]| {
            let f = Filter { params: params.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect(), ..Default::default() };
            let mut v: Vec<&str> = lib.hits_filtered("", &f).into_iter().map(|i| lib.parts[i].id.as_str()).collect();
            v.sort_unstable();
            v
        };
        assert_eq!(ids(&[("TOLERANCE", "1%")]), ["A"]);
        assert_eq!(ids(&[("Tolerance", "")]), ["A", "B"], "a blank value: any part that has it");
        assert_eq!(ids(&[("", "50v")]), ["A"], "a blank name: any parameter");
        assert_eq!(ids(&[("", "")]), ["A", "B", "C"], "a filter not filled in yet hides nothing");
        assert_eq!(ids(&[("Tolerance", "%"), ("Voltage", "50")]), ["A"], "every filter must hold");
        assert_eq!(lib.param_names(), ["Tolerance", "Voltage"]);
    }

    /// A pin number is the contact's or pad's designator (`4`, `A6`, `A1B12`, `S1`), never a
    /// signal name: a name there draws outside the symbol and hides the pin's name.
    #[test]
    fn pin_numbers_are_designators_not_signal_names() {
        // Letters then digits, once or more; "EP" is the exposed pad.
        let designator = |n: &str| {
            let mut rest = n;
            while !rest.is_empty() {
                let letters = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_uppercase()).len();
                let after = rest[letters..].trim_start_matches(|c: char| c.is_ascii_digit());
                if letters > 2 || after.len() == rest.len() - letters {
                    return false;
                }
                rest = after;
            }
            !n.is_empty()
        };
        let mut bad = vec![];
        for p in &Library::default().parts {
            for pin in p.pins() {
                if !designator(&pin.number) && pin.number != "EP" {
                    bad.push(format!("{}: pin {} ({})", p.id, pin.number, pin.name));
                }
            }
            for i in &p.footprint.items {
                if let pcb::Kind::Pad(a) = &i.kind
                    && !a.name.is_empty() && !designator(&a.name) && a.name != "EP"
                {
                    bad.push(format!("{}: pad {}", p.id, a.name));
                }
            }
        }
        assert!(bad.is_empty(), "{} names used as numbers:\n{}", bad.len(), bad.join("\n"));
    }

    /// Pin numbers and pin names are drawn as text next to the pins; no two of either may overlap on a symbol.
    #[test]
    fn symbol_labels_do_not_overlap() {
        type Box_ = (f64, f64, f64, f64);
        type Labels = Vec<(String, Box_, u32)>;
        let hit = |a: &Box_, b: &Box_| a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3;
        let lib = Library::default();
        // The sizes the labels are drawn at.
        let number_h = coppercraft_model::sch_look::TEXT_H as f64 / 1e6;
        let name_h = number_h;
        for (p, sym) in lib.parts.iter().flat_map(|p| if p.units.is_empty() { vec![(p, &p.symbol)] } else { p.units.iter().map(|u| (p, u)).collect() }) {
            let (mut numbers, mut names): (Labels, Labels) = (vec![], vec![]);
            for pin in &sym.pins {
                let (body, hot) = (pin.at, pin.hot());
                let mm = |c: Coord| c as f64 / 1e6;
                // Pin numbers: flat text centred above the middle of the pin (as coppercraft-mcp draws it).
                let (mx, my) = (mm((body.x + hot.x) / 2), mm((body.y + hot.y) / 2));
                let w = pin.number.chars().count() as f64 * 0.6 * number_h;
                numbers.push((pin.number.clone(), (mx - w / 2.0, my + 0.254, mx + w / 2.0, my + 0.254 + number_h), pin.part));
                if let Some(l) = coppercraft_model::sch::pin_label(sym, pin, &Default::default()) {
                    let len = l.text.chars().count() as f64 * 0.6 * name_h;
                    let (x, y) = (mm(l.at.x), mm(l.at.y));
                    let up = l.anchor.0 == 0.0;
                    names.push((l.text.clone(), if l.angle == 0.0 {
                        let (x0, x1) = if up { (x, x + len) } else { (x - len, x) };
                        (x0, y - name_h / 2.0, x1, y + name_h / 2.0)
                    } else {
                        let (y0, y1) = if up { (y, y + len) } else { (y - len, y) };
                        (x - name_h / 2.0, y0, x + name_h / 2.0, y1)
                    }, pin.part));
                }
            }
            for (what, list) in [("number", &numbers), ("name", &names)] {
                for (i, a) in list.iter().enumerate() {
                    for b in list[i + 1..].iter().filter(|b| a.2 == 0 || b.2 == 0 || a.2 == b.2) {
                        assert!(!hit(&a.1, &b.1), "{}: pin {what}s {} and {} overlap", p.id, a.0, b.0);
                    }
                }
            }
        }
    }

    #[test]
    fn every_footprint_has_a_courtyard() {
        for p in &Library::default().parts {
            assert!(p.footprint.items.iter().any(|i| matches!(&i.kind, pcb::Kind::Track { layer, .. } if *layer == pcb::Layer::COURTYARD)), "{} has no courtyard", p.id);
        }
    }

    /// Each part alone on a board with an outline round it must pass DRC: pads, silk, courtyard and mask all clear.
    #[test]
    fn every_part_passes_drc_alone() {
        use coppercraft_model::geom::{BoardPlacement, mm};
        let mut failures = vec![];
        for p in &Library::default().parts {
            let mut b = pcb::Board::default();
            // Big enough for the longest header (40 x 2.54 mm running down from pin 1) placed in the middle.
            let (lo, hi) = (pt(mm(0.0), mm(0.0)), pt(mm(300.0), mm(300.0)));
            let c = [lo, pt(hi.x, lo.y), hi, pt(lo.x, hi.y)];
            b.outline = (0..4).map(|i| pcb::Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
            b.components.push(pcb::Component { part: Default::default(), id: coppercraft_model::Id(1), origin: None, designator: "U1".into(), placement: BoardPlacement { at: pt(mm(150.0), mm(150.0)), rotation: 0.0, mirror: false }, footprint: p.footprint.clone(), params: vec![], unique_id: String::new(), locked: false }.into());
            for v in coppercraft_drc::check(&b).into_iter().filter(|v| v.kind != coppercraft_drc::Kind::MaskSliver) {
                failures.push(format!("{}: {}", p.id, v.message));
            }
        }
        assert!(failures.is_empty(), "{} DRC violations:\n{}", failures.len(), failures.iter().take(30).cloned().collect::<Vec<_>>().join("\n"));
    }

    #[test]
    fn newer_format_is_refused() {
        let s = cclib::to_text(&Library::default().parts[..1]).replace(FORMAT, "cclib 9");
        assert!(cclib::parse(&s).unwrap_err().to_string().contains("cclib 9"));
    }
}
