//! One sheet file, written with what was done to the sheets that are in it.

use super::nodes::{Page, plain, port};
use super::object::{self, Piece};
use super::part::{self, Around, Named};
use super::{Sheets, blank, relative, same_look, stream, symbol};
use crate::project::schematic::page;
use crate::sch::{junctions_needed, touches};
use crate::save::board::{Key, key};
use crate::save::merge::identified;
use crate::sexpr::{Doc, Edits, Node, Ref, node};
use crate::symbols::pins_apart;
use coppercraft_model::contact::port_ends;
use coppercraft_model::sch::{Item, Kind, Port, Sheet, component_labels_in};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Whether two texts of a sheet are the same but for the order and the ids of their lines: a wire that goes
/// round a corner is one here and more of them there, which are written anew each time.
pub(super) fn same_lines(a: &str, b: &str) -> bool {
    let parts = |text: &str| {
        let line = |p: &&str| ["wire", "bus", "polyline"].iter().any(|h| p.strip_prefix(h).is_some_and(|r| r.starts_with(char::is_whitespace)));
        let (lines, others): (Vec<&str>, Vec<&str>) = text.split("\n\t(").partition(line);
        // The last of them may have the end of the file with it.
        let bare = |p: &str| p.trim_end().lines().filter(|l| !l.trim_start().starts_with("(uuid ")).collect::<Vec<_>>().join("\n");
        let mut lines: Vec<String> = lines.into_iter().map(bare).collect();
        lines.sort();
        (lines, others.into_iter().map(|p| p.trim_end().to_string()).collect::<Vec<_>>())
    };
    parts(a) == parts(b)
}

/// A sheet file while it is written.
struct Writer<'s, 'a> {
    s: &'s mut Sheets<'a>,
    file: &'s Path,
    pg: Page,
    /// The symbols of its `lib_symbols` by name, and those that are new.
    there: HashMap<String, Node>,
    symbols: Vec<Node>,
    /// The nodes to put on the sheet.
    add: Vec<Node>,
    /// The uses of the sheet that it did not have, and the page numbers for the sheets below it.
    fresh: Vec<String>,
}

/// What a KiCad object is here: its pieces, on the first of the sheets of its file where something was done to it.
fn pieces<'a>(s: &Sheets<'a>, on: &[usize]) -> HashMap<String, (Vec<Piece<'a>>, usize)> {
    let mut out: HashMap<String, (Vec<Piece>, usize)> = HashMap::new();
    for &k in on {
        let Some(twin) = s.twins[k] else { continue };
        let back: HashMap<_, &Item> = s.now.sheets[k].items.iter().filter_map(|i| Some((s.pairs.get(&i.id)?.id, &**i))).collect();
        let mut mine: HashMap<String, Vec<Piece>> = HashMap::new();
        for w in &s.was.project.sheets[twin].items {
            if let Some(id) = stream(w) { mine.entry(id.into()).or_default().push((w, back.get(&w.id).copied())) }
        }
        for (id, p) in mine {
            match out.get(&id) {
                Some(there) if !object::untouched(&there.0) || object::untouched(&p) => {}
                _ => drop(out.insert(id, (p, k))),
            }
        }
    }
    out
}

/// The objects that have each id, in the order of the file.
type Held<'a> = HashMap<String, Vec<Ref<'a>>>;

/// The objects of a sheet file and the cells of its tables, with their ids, and all that have each id.
pub(super) fn named_nodes(root: Ref<'_>) -> (Vec<(Ref<'_>, String)>, Held<'_>) {
    let id = |n: Ref<'_>| n.value("uuid").or_else(|| n.find("polyline").filter(|_| n.head() == "rule_area")?.value("uuid")).map(|id| id.into_owned());
    let mut nodes = vec![];
    for n in root.lists() {
        if n.head() == "table" { nodes.extend(n.find("cells").into_iter().flat_map(|c| c.find_all("table_cell"))) } else { nodes.push(n) }
    }
    let nodes: Vec<(Ref, String)> = nodes.into_iter().filter_map(|n| Some((n, id(n)?))).collect();
    let mut held = Held::new();
    nodes.iter().for_each(|(n, id)| held.entry(id.clone()).or_default().push(*n));
    (nodes, held)
}

/// Whether an object with this head can be read as a thing of this kind.
fn fits(head: &str, k: &Kind) -> bool {
    match k {
        Kind::Component(_) | Kind::PowerPort(_) => head == "symbol",
        Kind::NetLabel(_) => matches!(head, "symbol" | "label"),
        Kind::SheetSymbol(_) => head == "sheet",
        Kind::Port(_) => matches!(head, "global_label" | "hierarchical_label"),
        Kind::ParameterSet(_) => matches!(head, "directive_label" | "netclass_flag"),
        Kind::Wire { .. } => head == "wire",
        Kind::Bus { .. } => head == "bus",
        Kind::Junction { .. } => head == "junction",
        Kind::NoErc { .. } => head == "no_connect",
        Kind::Text(_) => head == "text",
        _ => !matches!(head, "symbol" | "label" | "sheet" | "global_label" | "hierarchical_label" | "wire" | "bus" | "junction" | "no_connect"),
    }
}

/// The text of `file`, which has the sheets `on`, as it is now. `old` is what is in it.
pub(super) fn file(s: &mut Sheets, file: &Path, on: &[usize], old: Option<&str>) -> Result<String, String> {
    let base;
    let old = match old {
        Some(t) => t,
        None => {
            base = blank(&s.now.sheets[on[0]]);
            &base
        }
    };
    let doc = Doc::parse(old)?;
    let root = doc.root();
    let pg = Page { flip: page(&root.find("paper").map_or(node("kicad_sch"), |p| node("kicad_sch").child(p.to_node()))).1 };
    let known: HashSet<String> = s.paths(false, file).iter().map(|u| u.path.clone()).collect();
    let fresh = s.paths(true, file).iter().map(|u| u.path.clone()).filter(|p| !known.contains(p)).collect();
    let there = root.find("lib_symbols").into_iter().flat_map(|l| l.find_all("symbol")).map(|n| (n.word(0).into_owned(), n.to_node())).collect();
    let mut e = Edits::new(&doc);
    let all = pieces(s, on);
    let mut w = Writer { s, file, pg, there, symbols: vec![], add: vec![], fresh };
    let (nodes, held) = named_nodes(root);
    for (n, id) in &nodes {
        let Some((p, k)) = all.get(id) else { continue };
        // Two objects can have one id: then the first of them is the first piece.
        let p = match &held[id][..] {
            [_] => &p[..],
            same if same.len() == p.len() && same.iter().zip(p).all(|(n, p)| fits(n.head(), &p.0.kind)) => {
                let at = same.iter().position(|x| x.range() == n.range()).unwrap_or(0);
                &p[at..=at]
            }
            _ => continue,
        };
        if n.head() == "table_cell" {
            if !object::untouched(p) { object::cell(&mut e, *n, p[0].1) }
        } else {
            w.object(&mut e, *n, p, *k);
        }
    }
    w.fields(&mut e, root, on);
    w.new_items(on);
    w.junctions(on);
    let twin = |k: usize| w.s.twins[k].map(|i| &w.s.was.project.sheets[i].params);
    if let Some(&k) = on.iter().find(|&&k| twin(k).is_none_or(|t| *t != w.s.now.sheets[k].params)) {
        object::title(&mut e, root, twin(k).map_or(&[][..], |t| t), &w.s.now.sheets[k].params);
    }
    match root.find("lib_symbols") {
        Some(l) => w.symbols.iter().for_each(|n| e.append(l, n)),
        None if w.symbols.is_empty() => {}
        None => if let Some(before) = ["title_block", "paper", "uuid"].iter().find_map(|h| root.find(h)) {
            e.insert_after(before, &node("lib_symbols").children(w.symbols.iter().cloned()));
        },
    }
    // What is new goes after the last object of the sheet.
    const END: [&str; 4] = ["sheet_instances", "symbol_instances", "embedded_fonts", "embedded_files"];
    if let Some(last) = root.lists().filter(|n| !END.contains(&n.head())).last() {
        w.add.iter().for_each(|n| e.insert_after(last, n));
    }
    e.apply()
}

impl<'a> Writer<'_, 'a> {
    fn sheet(&self, k: usize) -> &'a Sheet {
        let now = self.s.now;
        &now.sheets[k]
    }

    /// Whether something of the sheet `k` is at a point, other than `me`.
    fn meets(&self, k: usize, me: &Item) -> impl Fn(coppercraft_model::geom::Point) -> bool + use<'a> {
        let sheet = self.sheet(k);
        let at = sheet.items.iter().position(|i| i.id == me.id).unwrap_or(usize::MAX);
        move |p| touches(sheet, at, p)
    }

    /// Write what was done to one KiCad object.
    fn object<'d>(&mut self, e: &mut Edits<'d>, n: Ref<'d>, p: &[Piece], k: usize) {
        let (was, now) = p[0];
        let same = object::untouched(p);
        if n.head() == "symbol" {
            return self.symbol(e, n, was, now, k);
        }
        if n.head() == "sheet" {
            return self.sheet_symbol(e, n, was, now);
        }
        if same {
            return;
        }
        if p.iter().all(|p| p.1.is_none()) {
            return e.remove(n);
        }
        let (pg, log) = (self.pg, &mut self.s.log);
        match n.head() {
            "text" => drop(object::text(e, n, p, pg, &mut |n| log.anonymous(n))),
            "image" => if let Some(now) = now { object::image(e, n, was, now, pg) },
            "directive_label" | "netclass_flag" => if let Some(now) = now { object::directive(e, n, was, now, pg) },
            "rule_area" => if let Some(Kind::Blanket(b)) = now.map(|i| &i.kind) { object::area(e, n, &b.points, pg) },
            _ => match (&was.kind, now) {
                // Its class is left, on a label that was taken out.
                (_, None) => e.remove(n),
                (Kind::Port(a), Some(i)) if let Kind::Port(b) = &i.kind => {
                    if !same_look(was, i) { self.port(e, n, a, (i, b), k) }
                    object::label_class(e, n, &p[1..], pg);
                }
                (_, Some(i)) => {
                    if !same_look(was, i) { object::one(e, n, was, i, pg, &mut |n| log.anonymous(n)); }
                    object::label_class(e, n, &p[1..], pg);
                }
            },
        }
    }

    fn port<'d>(&mut self, e: &mut Edits<'d>, n: Ref<'d>, was: &Port, (item, now): (&Item, &Port), k: usize) {
        let old = object::is_back(n);
        let meets = self.meets(k, item);
        let back = object::far_end(now, Some(old), &meets);
        object::edit_port(e, n, was, now, [old, back], self.pg);
        self.other_end(now, back, &meets);
    }

    /// KiCad's label connects at one end and a port at both: where both ends of `p` meet something, a second
    /// label of its name joins the other one.
    fn other_end(&mut self, p: &Port, back: bool, meets: &dyn Fn(coppercraft_model::geom::Point) -> bool) {
        if port_ends(p).into_iter().all(meets) {
            let n = port(p, !back, self.pg);
            self.helper(n);
        }
    }

    /// Put in a node that is no thing of the design.
    fn helper(&mut self, n: Node) {
        let n = self.s.log.anonymous(n);
        self.s.helpers.extend(n.find("uuid").and_then(|u| u.arg(0)).map(String::from));
        self.add.push(n);
    }

    fn symbol<'d>(&mut self, e: &mut Edits<'d>, n: Ref<'d>, was: &Item, now: Option<&Item>, k: usize) {
        let Some(now) = now else { return e.remove(n) };
        let id = n.value("uuid").unwrap_or_default().into_owned();
        match (&was.kind, &now.kind) {
            (Kind::Component(a), Kind::Component(b)) => {
                let key = key(&was.origin).unwrap_or_default();
                let named = [false, true].map(|now| self.s.named(now, self.file, &key));
                let off = [self.s.left_out(false, &named[0]), self.s.left_out(true, &named[1])];
                // KiCad has one setting for all the uses of a sheet.
                let off = match off { [a, Some(b)] => [a.unwrap_or(!b), b], [_, None] => [false; 2] };
                if a != b || off[0] != off[1] {
                    let footprint = if a.footprints == b.footprints { String::new() } else { self.s.library.footprint(b) };
                    let imported = self.sheet(k).is_imported();
                    let library = (a.symbol != b.symbol || a.lib_ref != b.lib_ref || a.part_count != b.part_count).then(|| self.s.library.symbol(&pins_apart(b, imported), &mut self.there, &mut self.symbols));
                    let x = Around { page: self.pg, footprint, off, library, project: self.s.name };
                    let log = &mut self.s.log;
                    part::edit(e, n, a, b, &x, &mut |n| log.anonymous(n));
                }
                let (variants, off) = ([&self.s.was_variants, &self.s.variants], &self.s.off);
                let names: Vec<String> = variants[1].iter().map(|(n, _)| n.clone()).collect();
                let vars = |d: &str| crate::vars::symbol(variants[1], d, off[1].contains(d));
                // What the design as read says of the use at `path`.
                let was_vars = |path: &str| named[0].iter().find(|x| x.0 == path).map_or_else(Vec::new, |x| crate::vars::symbol(variants[0], &x.1, off[0].contains(&x.1)));
                let has_vars = named[1].iter().any(|x| !vars(&x.1).is_empty())
                    || n.find("instances").is_some_and(|i| i.find_all("project").any(|p| p.word(0) == self.s.name && p.find_all("path").any(|path| path.find("variant").is_some())));
                if has_vars {
                    part::with_variants(e, n, self.s.name, &named[1], &names, [&was_vars, &vars]);
                } else {
                    part::name(e, n, self.s.name, &named[0], &named[1]);
                }
            }
            (Kind::PowerPort(a), Kind::PowerPort(b)) => {
                if a != b { part::edit_power(e, n, a, b, self.pg) }
                let more = self.power_names(&self.fresh.clone());
                part::name(e, n, self.s.name, &[], &more);
            }
            (Kind::NetLabel(_), Kind::NetLabel(_)) => {
                object::local_power(e, n, was, now, self.pg);
                let more = self.power_names(&self.fresh.clone());
                part::name(e, n, self.s.name, &[], &more);
            }
            _ => {
                e.remove(n);
                self.new_item(k, now, &(id, 0));
            }
        }
    }

    /// Names for a power symbol in the uses `paths`.
    fn power_names(&mut self, paths: &[String]) -> Vec<Named> {
        paths.iter().map(|p| {
            self.s.power += 1;
            (p.clone(), format!("#PWR{:02}", self.s.power), 1)
        }).collect()
    }

    fn pages(&mut self, paths: &[String]) -> Vec<(String, u32)> {
        paths.iter().map(|p| {
            self.s.page += 1;
            (p.clone(), self.s.page)
        }).collect()
    }

    fn sheet_symbol<'d>(&mut self, e: &mut Edits<'d>, n: Ref<'d>, was: &Item, now: Option<&Item>) {
        let Some(now) = now else { return e.remove(n) };
        let (Kind::SheetSymbol(a), Kind::SheetSymbol(b)) = (&was.kind, &now.kind) else { return };
        let (old, new) = (self.s.opens(false, a), self.s.opens(true, b));
        let file = new.filter(|new| old.as_ref() != Some(new)).map(|f| relative(self.file, &f));
        if !same_look(was, now) || file.is_some() {
            let log = &mut self.s.log;
            symbol::edit(e, n, (a, &was.style), (b, &now.style), file.as_deref(), self.pg, &mut |n| log.anonymous(n));
        }
        let pages = self.pages(&self.fresh.clone());
        symbol::pages(e, n, self.s.name, &pages);
    }

    /// The drawn fields of labels and sheets, which are texts here and have no ids there.
    fn fields<'d>(&mut self, e: &mut Edits<'d>, root: Ref<'d>, on: &[usize]) {
        let mut done = HashSet::new();
        for &k in on {
            let Some(twin) = self.s.twins[k] else { continue };
            let back: HashMap<_, &Item> = self.s.now.sheets[k].items.iter().filter_map(|i| Some((self.s.pairs.get(&i.id)?.id, &**i))).collect();
            let mut used = HashSet::new();
            for w in self.s.was.project.sheets[twin].items.iter().filter(|w| stream(w).is_none()) {
                let Kind::Text(t) = &w.kind else { continue };
                let Some(p) = object::drawn_field(root, t, self.pg, &mut used) else { continue };
                let now = back.get(&w.id).copied();
                if !now.is_some_and(|n| same_look(w, n)) && done.insert(p.range().start) {
                    object::edit_field(e, p, w, now, self.pg);
                }
            }
        }
    }

    fn new_items(&mut self, on: &[usize]) {
        let mut done = HashSet::new();
        for &k in on {
            for i in self.sheet(k).items.iter().filter(|i| !self.s.pairs.contains_key(&i.id)).collect::<Vec<_>>() {
                let Some(id) = self.s.keys.get(&i.id).cloned().filter(|id| done.insert(id.clone())) else { continue };
                self.new_item(k, i, &id);
            }
        }
    }

    /// Put the thing `i` of the sheet `k` in the file as the object `key`.
    fn new_item(&mut self, k: usize, i: &Item, key: &Key) {
        let (pg, id) = (self.pg, &key.0);
        match &i.kind {
            Kind::Component(c) => {
                let named = self.s.named(true, self.file, key);
                let off = self.s.left_out(true, &named).unwrap_or(false);
                let apart = pins_apart(c, self.sheet(k).is_imported());
                let library = Some(self.s.library.symbol(&apart, &mut self.there, &mut self.symbols));
                let x = Around { page: pg, footprint: self.s.library.footprint(c), off: [false, off], library, project: self.s.name };
                let labels = component_labels_in(self.sheet(k), c);
                let (variants, off_now) = (&self.s.variants, &self.s.off[1]);
                let vars = |d: &str| crate::vars::symbol(variants, d, off_now.contains(d));
                let log = &mut self.s.log;
                self.add.push(part::new(c, &x, id, &named, &vars, labels, &mut |n| log.anonymous(n)));
            }
            Kind::PowerPort(p) => {
                let paths: Vec<String> = self.s.paths(true, self.file).iter().map(|u| u.path.clone()).collect();
                let named = self.power_names(&paths);
                let library = Some(self.s.library.power(p, &mut self.there, &mut self.symbols));
                let x = Around { page: pg, footprint: String::new(), off: [false; 2], library, project: self.s.name };
                let log = &mut self.s.log;
                self.add.push(part::new_power(p, &x, id, &named, &mut |n| log.anonymous(n)));
            }
            Kind::SheetSymbol(s) => {
                // One that opens nothing here would be missing its file there.
                let Some(file) = self.s.opens(true, s) else { return };
                let paths: Vec<String> = self.s.paths(true, self.file).iter().map(|u| u.path.clone()).collect();
                let pages = self.pages(&paths);
                let log = &mut self.s.log;
                self.add.push(symbol::new((s, &i.style), &relative(self.file, &file), id, self.s.name, &pages, pg, &mut |n| log.anonymous(n)));
            }
            Kind::Port(p) => {
                let meets = self.meets(k, i);
                let back = object::far_end(p, None, &meets);
                self.add.push(identified(port(p, back, pg), id));
                self.other_end(p, back, &meets);
            }
            _ => {
                for (at, n) in plain(i, pg).into_iter().enumerate() {
                    let n = if at == 0 { identified(n, id) } else { self.s.log.anonymous(n) };
                    self.add.push(n);
                }
            }
        }
    }

    /// Put a junction where things join here since the edits and would not in KiCad.
    fn junctions(&mut self, on: &[usize]) {
        let mut done = HashSet::new();
        for &k in on {
            let before: HashSet<_> = self.s.twins[k].map(|i| junctions_needed(&self.s.was.project.sheets[i])).unwrap_or_default().into_iter().collect();
            for at in junctions_needed(self.sheet(k)).into_iter().filter(|p| !before.contains(p)) {
                if done.insert(at) {
                    let j = Item { id: Default::default(), origin: None, style: Default::default(), kind: Kind::Junction { at } };
                    plain(&j, self.pg).into_iter().for_each(|n| self.helper(n));
                }
            }
        }
    }
}
