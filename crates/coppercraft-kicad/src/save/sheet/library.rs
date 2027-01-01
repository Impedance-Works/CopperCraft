//! The symbols and footprints of parts: those that the KiCad files have, and new ones.

use super::part::Library as Drawing;
use super::stream;
use crate::layers::LayerMap;
use crate::models::Written;
use crate::project::Imported;
use crate::sexpr::{Doc, Node};
use crate::symbols::SymLib;
use crate::util::sanitize;
use coppercraft_model::Project;
use coppercraft_model::sch::{Component, Kind, PowerPort, Symbol};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// A symbol of the sheets as a part here, with the names it has there.
struct Known<'a> {
    part: &'a Component,
    id: String,
    /// Its name in `lib_symbols` where that is not `id`.
    name: Option<String>,
    drawing: Node,
}

pub(super) struct Library<'a> {
    now: &'a Project,
    root: PathBuf,
    nick: &'a str,
    known: Vec<Known<'a>>,
    symbols: SymLib,
    /// The footprints that have a library, by their names without it.
    footprints: HashMap<String, String>,
    made: Vec<(PathBuf, String)>,
    pub warnings: Vec<String>,
}

fn last(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, n)| n)
}

/// Whether parts with these symbols can have one drawing. That of another unit is not known here.
pub(super) fn one_symbol(a: &Component, b: &Component) -> bool {
    let pins = |s: &Symbol| serde_json::to_string(&s.pins).unwrap_or_default();
    a.lib_ref == b.lib_ref && a.part_count == b.part_count && (a.symbol == b.symbol || a.part != b.part && pins(&a.symbol) == pins(&b.symbol))
}

impl<'a> Library<'a> {
    pub fn new(was: &'a Imported, now: &'a Project, root: &Path, nick: &'a str, board: Option<&str>) -> Library<'a> {
        let mut out = Library { now, root: root.into(), nick, known: vec![], symbols: SymLib::default(), footprints: HashMap::new(), made: vec![], warnings: vec![] };
        let mut heads: Vec<String> = vec![];
        for (sheet, file) in was.project.sheets.iter().zip(&was.sheets) {
            let Ok(doc) = Doc::parse(&*file.text) else { continue };
            let root = doc.root();
            let mut parts: HashMap<&str, Vec<&Component>> = HashMap::new();
            sheet.items.iter().filter_map(|i| if let Kind::Component(c) = &i.kind { Some((stream(i)?, c)) } else { None }).for_each(|(id, c)| parts.entry(id).or_default().push(c));
            let (_, held) = super::write::named_nodes(root);
            let drawings: HashMap<String, Node> = root.find("lib_symbols").into_iter().flat_map(|l| l.find_all("symbol")).map(|s| (s.word(0).into_owned(), s.to_node())).collect();
            drawings.keys().for_each(|n| out.symbols.reserve(last(n)));
            for n in root.find_all("symbol") {
                heads.extend(super::part::field(n, "Footprint").map(|p| p.word(1).into_owned()));
                let part = |id: &str| {
                    let (parts, nodes) = (parts.get(id)?, held.get(id)?);
                    // Two symbols can have one id: then the first of them is the first part.
                    parts.get(nodes.iter().position(|x| x.range() == n.range())?).filter(|_| parts.len() == nodes.len()).copied()
                };
                let Some(part) = n.value("uuid").and_then(|id| part(&id)) else { continue };
                let (id, name) = (n.value("lib_id").unwrap_or_default().into_owned(), n.value("lib_name").map(|v| v.into_owned()));
                if out.known.iter().any(|k| k.id == id && k.name == name && one_symbol(k.part, part)) {
                    continue;
                }
                if let Some(drawing) = drawings.get(name.as_ref().unwrap_or(&id)) {
                    out.known.push(Known { part, id, name, drawing: drawing.clone() });
                }
            }
        }
        if let Some(doc) = board.and_then(|b| Doc::parse(b).ok()) {
            heads.extend(doc.root().find_all("footprint").map(|f| f.word(0).into_owned()));
        }
        for h in heads.into_iter().filter(|h| h.contains(':')) {
            out.footprints.entry(last(&h).to_string()).or_insert(h);
        }
        out
    }

    /// The drawing for the part `c`, and the names to give it. `there` is what the sheet's `lib_symbols` has
    /// by name, which the drawing is added to when it is not in it.
    pub fn symbol(&mut self, c: &Component, there: &mut HashMap<String, Node>, new: &mut Vec<Node>, imported: bool) -> Drawing {
        // One that is on the sheet before one of another.
        let mut known: Vec<&Known> = if imported { self.known.iter().filter(|k| one_symbol(k.part, c)).collect() } else { vec![] };
        known.sort_by_key(|k| there.get(k.name.as_ref().unwrap_or(&k.id)) != Some(&k.drawing));
        for k in known {
            let called = k.name.as_ref().unwrap_or(&k.id);
            let held = there.get(called);
            if held.is_none() {
                there.insert(called.clone(), k.drawing.clone());
                new.push(k.drawing.clone());
            } else if held != Some(&k.drawing) {
                continue;
            }
            return Drawing { id: k.id.clone(), name: k.name.clone() };
        }
        let name = self.symbols.component(c, imported);
        self.own(&name, there, new)
    }

    pub fn power(&mut self, p: &PowerPort, there: &mut HashMap<String, Node>, new: &mut Vec<Node>) -> Drawing {
        let name = self.symbols.power(&p.net, p.style, false);
        self.own(&name, there, new)
    }

    fn own(&self, name: &str, there: &mut HashMap<String, Node>, new: &mut Vec<Node>) -> Drawing {
        let id = format!("{}:{name}", self.nick);
        if let Some(e) = self.symbols.entries.iter().find(|e| e.name == name)
            && !there.contains_key(&id)
        {
            let n = e.prefixed(self.nick);
            // An earlier save may have put it there with another number after its name.
            let bare = |n: &Node, name: &str| n.to_text().replace(&format!("\"{}:{name}\"", self.nick), "\"\"").replace(&format!("\"{name}_"), "\"_");
            let mine = bare(&n, name);
            let one = |k: &&String| k.strip_prefix(self.nick).and_then(|k| k.strip_prefix(':')).is_some_and(|name| bare(&there[*k], name) == mine);
            if let Some(id) = there.keys().filter(one).min() {
                return Drawing { id: id.clone(), name: None };
            }
            there.insert(id.clone(), n.clone());
            new.push(n);
        }
        Drawing { id, name: None }
    }

    /// The footprint of `c` with its library: the one the files have it from, or else the project's own,
    /// into which the one on the board is put.
    pub fn footprint(&mut self, c: &Component) -> String {
        let Some(name) = c.footprints.first().filter(|n| !n.is_empty()) else { return String::new() };
        if let Some(known) = self.footprints.get(name) {
            return known.clone();
        }
        let Some((board, part)) = self.now.boards.iter().find_map(|b| Some((b, b.components.iter().find(|p| p.footprint.name == *name)?))) else {
            self.warnings.push(format!("the footprint {name} of {} is in no library of the KiCad project; choose its library in KiCad, or put the part on the board here and save again", c.designator));
            self.footprints.insert(name.clone(), name.clone());
            return name.clone();
        };
        let mut file = sanitize(name);
        let folder = self.root.join(format!("{}.pretty", self.nick));
        let mut taken = super::names_in(&folder);
        taken.extend(self.made.iter().filter_map(|m| Some(m.0.file_name()?.to_string_lossy().to_lowercase())));
        let base = file.clone();
        for k in 2.. {
            if !taken.contains(&format!("{file}.kicad_mod").to_lowercase()) {
                break;
            }
            file = format!("{base}_{k}");
        }
        let text = crate::pcb::footprint_file(&LayerMap::new(board), &part.footprint, &file, &Written::default(), &|_| Default::default()).to_text();
        self.made.push((folder.join(format!("{file}.kicad_mod")), text));
        let full = format!("{}:{file}", self.nick);
        self.footprints.insert(name.clone(), full.clone());
        full
    }

    /// The new files: the footprints, and the table that lists their library.
    pub fn files(&mut self) -> Vec<(PathBuf, String)> {
        let mut out = std::mem::take(&mut self.made);
        if out.is_empty() {
            return out;
        }
        let table = self.root.join("fp-lib-table");
        let old = std::fs::read_to_string(&table).ok();
        let uri = format!("{}.pretty", self.nick);
        let lists = old.as_deref().is_some_and(|t| t.contains(&format!("${{KIPRJMOD}}/{uri}")));
        if !lists {
            let (text, lost) = crate::pro::lib_table("fp_lib_table", self.nick, &uri, old.as_deref());
            self.warnings.extend(lost.map(|l| format!("fp-lib-table {l}")));
            out.push((table, text));
        }
        out
    }
}
