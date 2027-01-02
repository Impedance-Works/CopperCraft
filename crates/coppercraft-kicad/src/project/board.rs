//! A KiCad board as one of ours.

use super::footprint::{Cuts, cutout};
use super::graphic::{Frame, edges};
use super::layers::{self, names};
use super::nets::Nets;
use super::notes::Notes;
use super::own::Own;
use super::pad::{Margins, margins};
use super::text::resolved;
use super::unused::{Ends, Unused};
use super::zone::Pours;
use super::{Imported, Origins, outline, routing, stack};
use crate::import::child_text;
use crate::sexpr::Node;
use coppercraft_model::flip::Flip;
use coppercraft_model::geom::{Coord, mm};
use coppercraft_model::pcb::{Board, Edge, Item, KeepOutKinds, Kind, Sides, Union};
use coppercraft_model::variant::{PartRef, StoredVariant};
use coppercraft_model::{Id, Origin, Param, Project};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The files a board is read from.
pub(super) struct Source<'a> {
    /// The board file's name.
    pub file: &'a str,
    pub name: &'a str,
    pub settings: &'a Value,
    /// The text of the custom rules file.
    pub rules: Option<&'a str>,
}

/// A board while it is read.
pub(super) struct Cx<'a> {
    pub file: &'a str,
    pub project: &'a mut Project,
    /// The copper layers, top to bottom, by KiCad's names and by ours, which the user may have given.
    pub copper: Vec<String>,
    pub shown: Vec<String>,
    pub flip: Flip,
    pub nets: Nets,
    pub notes: Notes,
    pub own: Own,
    /// Text variables by name in capitals: the project's, and those of the part being read.
    pub vars: HashMap<String, String>,
    pub part_vars: HashMap<String, String>,
    /// The mechanical layers drawn on, with KiCad's names for them.
    pub used: BTreeSet<(u8, String)>,
    pub margins: Margins,
    pub tented: Sides,
    pub closure: routing::Closure,
    pub edge_clearance: Coord,
    /// Locked objects other than parts.
    pub locked: Vec<Id>,
    pub items: Vec<Item>,
    pub pours: Pours,
    pub keepouts: Vec<KeepOutKinds>,
    pub keepout_rules: crate::dru::KeepoutRules,
    pub unused: Vec<Unused>,
    origins: Origins,
}

impl Cx<'_> {
    /// Where the next piece of the KiCad object `uuid` came from.
    pub fn origin(&mut self, uuid: &str) -> Origin {
        self.origins.next(uuid)
    }
}

/// The names of the copper layers here: KiCad's own inside, unless the user gave them others.
fn shown(root: &Node, copper: &[String]) -> Vec<String> {
    let table = root.find("layers");
    let given = |name: &str| match table {
        Some(Node::List(v)) => v.iter().find(|l| l.arg(0) == Some(name)).and_then(|l| l.arg(2)).filter(|n| !n.is_empty()).map(String::from),
        _ => None,
    };
    let usual = |name: &str| match name {
        "F.Cu" => "Top Layer".to_string(),
        "B.Cu" => "Bottom Layer".to_string(),
        n => n.to_string(),
    };
    copper.iter().map(|n| given(n).unwrap_or_else(|| usual(n))).collect()
}

/// The text variables of the title block and the project.
pub(super) fn variables(root: &Node, name: &str, file: &str, settings: &Value) -> HashMap<String, String> {
    let mut out: HashMap<String, String> = HashMap::new();
    let title = root.find("title_block");
    let mut set = |name: &str, value: &str| { out.insert(name.to_string(), value.to_string()); };
    for (var, of) in [("TITLE", "title"), ("ISSUE_DATE", "date"), ("REVISION", "rev"), ("COMPANY", "company")] {
        set(var, title.and_then(|t| child_text(t, of)).unwrap_or(""));
    }
    (1..=9).for_each(|i| set(&format!("COMMENT{i}"), ""));
    for c in title.into_iter().flat_map(|t| t.find_all("comment")) {
        set(&format!("COMMENT{}", c.arg(0).unwrap_or("")), c.arg(1).unwrap_or(""));
    }
    set("PROJECTNAME", name);
    set("FILENAME", file);
    for (k, v) in settings["text_variables"].as_object().into_iter().flatten() {
        set(k, v.as_str().unwrap_or(""));
    }
    out
}

/// What a board holds that no place here has, by the head of its node.
const LEFT_OUT: [(&str, &str); 2] = [
    ("target", "an alignment target is left out"),
    ("gr_bbox", "a drawn frame is left out"),
];

/// What a KiCad footprint's variant changes besides its fields.
#[derive(Clone, Copy, Default)]
struct BoardVar {
    dnp: Option<bool>,
    not_in_bom: Option<bool>,
    not_in_pos_files: Option<bool>,
}

/// Everything on the board but its shape and rules. Returns its parts with what they cut, the
/// board's own edges, and the parts not fitted.
struct Read {
    parts: Vec<coppercraft_model::pcb::Component>,
    part_edges: Vec<(usize, Cuts)>,
    edges: Vec<Edge>,
    not_fitted: Vec<String>,
    /// By designator: each variant name of its footprint and what it changes.
    variants: BTreeMap<String, BTreeMap<String, BoardVar>>,
    /// The fields that variants change: the variant, the designator and the field.
    fields: Vec<(String, String, Param)>,
    ends: Ends,
}

impl Cx<'_> {
    fn read(&mut self, root: &Node) -> Read {
        let mut out = Read { parts: vec![], part_edges: vec![], edges: vec![], not_fitted: vec![], variants: BTreeMap::new(), fields: vec![], ends: Ends::new() };
        let frame = Frame { place: Default::default(), flip: self.flip, part: false };
        let Node::List(children) = root else { return out };
        let mut uuids: HashSet<&str> = HashSet::new();
        for (i, n) in children.iter().enumerate() {
            // Who cancels gets no project, so what is left out here is not seen: `import_project` ends.
            if i % 500 == 0 && !coppercraft_model::progress::report("Placing the board's objects", i, children.len()) {
                break;
            }
            let Some(head) = n.head() else { continue };
            let uuid = child_text(n, "uuid").unwrap_or("");
            if !uuid.is_empty() && !uuids.insert(uuid) {
                self.notes.note("objects have the same KiCad id, so they are told apart by their order", uuid);
            }
            match head {
                "segment" | "arc" => {
                    let made = self.track(n, &frame, &mut out.ends);
                    self.items.extend(made);
                }
                "via" => {
                    let made = self.via(n);
                    self.items.extend(made);
                }
                "zone" => drop(self.zone(n, None, "no net")),
                "footprint" | "module" => {
                    let p = self.footprint(n);
                    let designator = p.component.designator.clone();
                    if p.not_fitted {
                        out.not_fitted.push(designator.clone());
                    }
                    let variants: Vec<&Node> = n.find_all("variant").collect();
                    for v in &variants {
                        let Some(name) = child_text(v, "name").filter(|n| !n.is_empty()) else { continue };
                        let given = out.variants.entry(designator.clone()).or_default().entry(name.into()).or_default();
                        if let Some(dnp) = child_text(v, "dnp") {
                            given.dnp = Some(dnp == "yes");
                        }
                        let no_bom = child_text(v, "in_bom").map(|d| d == "no").or_else(|| child_text(v, "exclude_from_bom").map(|d| d == "yes"));
                        if no_bom.is_some() {
                            given.not_in_bom = no_bom;
                        }
                        let no_pos = child_text(v, "in_pos_files").map(|d| d == "no").or_else(|| child_text(v, "exclude_from_pos_files").map(|d| d == "yes"));
                        if no_pos.is_some() {
                            given.not_in_pos_files = no_pos;
                        }
                        // The footprint's own flag, which the variant takes the place of.
                        let attr = n.find("attr");
                        let has = |word: &str| attr.is_some_and(|a| (0..).map_while(|i| a.arg(i)).any(|w| w == word));
                        if has("exclude_from_bom") && no_bom == Some(false) || has("exclude_from_pos_files") && no_pos == Some(false) {
                            self.notes.note(super::schematic::PUT_BACK, &designator);
                        }
                        for f in v.find_all("field") {
                            let (field, value) = (child_text(f, "name").unwrap_or(""), child_text(f, "value").unwrap_or(""));
                            if ["Footprint", "Reference"].iter().any(|n| field.eq_ignore_ascii_case(n)) {
                                self.notes.note(&format!("a variant changes the {field}, which it cannot here"), &designator);
                            } else if !field.is_empty() && !designator.is_empty() {
                                let own = |v: &str| p.component.params.iter().find(|q| q.name.eq_ignore_ascii_case(v)).map(|q| q.value.clone());
                                let get = |v: &str| if v == "REFERENCE" { Some(designator.clone()) } else { own(v).or_else(|| self.vars.get(v).cloned()) };
                                let value = resolved(value, get, &mut self.notes, &designator);
                                out.fields.push((name.into(), designator.clone(), Param { name: field.into(), value }));
                            }
                        }
                    }
                    if !p.edges.is_empty() {
                        out.part_edges.push((out.parts.len(), p.edges));
                    }
                    out.parts.push(p.component);
                }
                "gr_text" => {
                    let made = self.text(n, n.arg(0).unwrap_or(""), None, &frame, uuid, n.arg(0).unwrap_or(""));
                    self.items.extend(made);
                }
                "barcode" => {
                    let made = self.barcode(n, &frame, uuid, "");
                    self.items.extend(made);
                }
                "gr_text_box" => {
                    let made = self.text_box(n, &frame, uuid, n.arg(0).unwrap_or(""));
                    self.items.extend(made);
                }
                "table" => {
                    let made = self.table(n, &frame, uuid, "");
                    self.items.extend(made);
                }
                "dimension" => {
                    let made = self.dimension(n, &frame, "");
                    self.items.extend(made);
                }
                // Read once the board has all its tracks.
                "generated" => {}
                _ => match LEFT_OUT.iter().find(|(h, _)| *h == head) {
                    Some((_, text)) => self.notes.fab(text, ""),
                    None if !head.starts_with("gr_") => {}
                    None if names(n).contains(&"Edge.Cuts") => out.edges.extend(edges(n, &|p| frame.local(p))),
                    None => {
                        let made = self.shape(n, &frame, uuid, "");
                        if child_text(n, "locked") == Some("yes") {
                            self.locked.extend(made.iter().map(|i| i.id));
                        }
                        self.items.extend(made);
                    }
                },
            }
        }
        out
    }

    /// KiCad's groups as unions, a group in a group as part of the outer one.
    fn unions(&mut self, root: &Node, made: &HashMap<String, Vec<Id>>) -> Vec<Union> {
        let members = |g: &Node| match g.find("members") {
            Some(Node::List(v)) => v.iter().skip(1).filter_map(Node::text).map(String::from).collect::<Vec<_>>(),
            _ => vec![],
        };
        let groups: BTreeMap<String, Vec<String>> = root.find_all("group").map(|g| (child_text(g, "uuid").or_else(|| child_text(g, "id")).unwrap_or("").to_string(), members(g))).collect();
        let inner: BTreeSet<&String> = groups.values().flatten().filter(|m| groups.contains_key(*m)).collect();
        let mut out = vec![];
        for (id, first) in groups.iter().filter(|(id, _)| !inner.contains(id)) {
            let (mut open, mut done, mut ids) = (first.clone(), BTreeSet::from([id.clone()]), vec![]);
            while let Some(m) = open.pop().filter(|_| done.len() <= 100_000) {
                if !done.insert(m.clone()) {
                    continue;
                }
                match groups.get(&m) {
                    Some(more) => open.extend(more.iter().cloned()),
                    None => ids.extend(made.get(&m).into_iter().flatten().copied()),
                }
            }
            if ids.len() > 1 {
                out.push(Union { id: self.project.new_id(), members: ids });
            }
        }
        out
    }
}

/// The ids of the objects each KiCad uuid became.
fn made(b: &Board) -> HashMap<String, Vec<Id>> {
    let mut out: HashMap<String, Vec<Id>> = HashMap::new();
    let all = b.items.iter().map(|i| (i.id, &i.origin)).chain(b.components.iter().map(|c| (c.id, &c.origin)));
    for (id, origin) in all {
        if let Some(o) = origin.as_ref().filter(|o| !o.stream.is_empty()) {
            out.entry(o.stream.clone()).or_default().push(id);
        }
    }
    out
}

/// The parts whose designator is not theirs alone.
fn shared_names(parts: &[coppercraft_model::pcb::Component]) -> Vec<String> {
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    parts.iter().filter(|c| !c.designator.is_empty()).for_each(|c| *count.entry(&c.designator).or_default() += 1);
    count.into_iter().filter(|(_, n)| *n > 1).map(|(d, n)| format!("{d} {n} times")).collect()
}

pub(super) fn import(root: &Node, src: &Source, out: &mut Imported) -> Result<(), String> {
    let (models, other_files) = super::embedded::models(root);
    out.embedded_models = models;
    let copper = layers::copper(root);
    if copper.len() < 2 {
        return Err(format!("{} has no copper layers: the file is damaged; open and save it in KiCad", src.file));
    }
    let shown = shown(root, &copper);
    let stack = stack::stack(root, &copper, &shown, &mut out.warnings);
    let id = out.project.new_id();
    let setup = |name: &str| stack::setup(root, name).unwrap_or(0.0);
    let default_edge = src.settings["board"]["design_settings"]["rules"]["min_copper_edge_clearance"].as_f64().unwrap_or(0.5);
    let mut cx = Cx {
        file: src.file, project: &mut out.project,
        flip: Flip::new(copper.len(), &layers::PAIRS), copper, shown,
        nets: Nets::new(root), notes: Notes::default(), own: Own::default(), vars: variables(root, src.name, src.file, src.settings), part_vars: HashMap::new(), used: BTreeSet::new(),
        margins: Margins { ratio: setup("pad_to_paste_clearance_ratio"), ..margins(root, Margins { mask: mm(setup("pad_to_mask_clearance")), paste: mm(setup("pad_to_paste_clearance")), ratio: 0.0 }) },
        tented: routing::tented(root), closure: routing::closure(root), edge_clearance: mm(default_edge), locked: vec![],
        items: vec![], pours: Pours::default(), keepouts: vec![], keepout_rules: crate::dru::keepout_rules(src.rules), unused: vec![], origins: Origins::new(src.file),
    };
    let mut read = cx.read(root);
    // KiCad's pictures are for reference and are in none of its fabrication files, so none is read.
    let pictures = root.find_all("image").count() + root.find_all("footprint").map(|f| f.find_all("image").count()).sum::<usize>();
    if pictures > 0 {
        out.info.push(format!("Reference pictures on the board are not drawn ({pictures}): KiCad puts none in its fabrication files"));
    }
    if other_files > 0 {
        cx.notes.note("files embedded in the board are left out", "");
    }
    if let Some(w) = stack::setup(root, "solder_mask_min_width").filter(|w| *w > 0.0) {
        cx.notes.fab(&format!("KiCad leaves out solder mask narrower than {w} mm between openings, and files made here keep it; tell your fab, or make the openings smaller"), "");
    }
    let part_edges = std::mem::take(&mut read.part_edges);
    let shape = outline::shape(
        std::mem::take(&mut read.edges),
        part_edges.iter().map(|(part, shapes)| (*part, shapes.iter().flat_map(|(_, edges)| edges.iter().cloned()).collect())).collect(),
    );
    for (part, edges) in shape.inner {
        let id = cx.project.new_id();
        let shapes = part_edges.iter().find_map(|(p, shapes)| (*p == part).then_some(&shapes[..])).unwrap_or(&[]);
        let item = cutout(&read.parts[part], &edges, id, shapes);
        read.parts[part].footprint.items.push(item);
    }
    if shape.outline.is_empty() {
        cx.notes.fab("the board has no closed outline on Edge.Cuts; draw one (Design > Board Shape)", "");
    }
    if shape.open > 0 {
        cx.notes.fab(&format!("{} lines on Edge.Cuts close no shape and are left out", shape.open), "");
    }
    if shape.apart > 0 {
        cx.notes.note(&format!("{} more outlines are beside the biggest one or in an opening of it, as on a panel", shape.apart), "");
    }
    let (rules, classes, pad_classes) = cx.rules(root, src.settings, src.rules)?;
    let mut unused_rules: Vec<String> = cx.keepout_rules.rules.values().filter(|r| !cx.keepout_rules.used.contains(&r.index)).map(|r| format!("a custom keepout rule for area {} is not checked here: no CopperCraft keepout of the board has that area and shape", r.area)).collect();
    unused_rules.sort();
    for why in unused_rules {
        cx.notes.note(&why, "");
    }
    for (name, other) in std::mem::take(&mut cx.nets.renamed) {
        cx.notes.note("a net's name differs from another's only in capitals, which are one net here, so it is renamed", &format!("{name} to {other}"));
    }
    for d in shared_names(&read.parts) {
        cx.notes.note("parts have the same designator; give each its own (Tools > Annotation)", &d);
    }
    out.net_names = cx.nets.names();
    let mut items = std::mem::take(&mut cx.items);
    items.extend(std::mem::take(&mut cx.pours).in_order());
    let stripped = cx.stripped(&read.ends, &items);
    let mut board = Board {
        id, name: src.name.into(), file: format!("{}.ccpcb", src.name), stack, layer_pairs: layers::PAIRS.to_vec(),
        outline: shape.outline, cutouts: shape.cutouts, nets: std::mem::take(&mut cx.nets.list), classes, pad_classes, rules,
        components: read.parts.into_iter().map(Into::into).collect(), items: items.into_iter().map(Into::into).collect(),
        fab: stack::fab(root), stripped, keepout_kinds: std::mem::take(&mut cx.keepouts), silk_over_mask: !routing::cuts_silk(root),
        locked: std::mem::take(&mut cx.locked).into_iter().map(|id| coppercraft_model::pcb::Locked { id }).collect(), ..Default::default()
    };
    board.unions = cx.unions(root, &made(&board));
    board.tunings = cx.tunings(root, &board);
    // KiCad removes islands only where some of the zone's copper on that layer joins its net.
    for id in coppercraft_pour::unjoined(&board) {
        let Some(at) = board.items.iter().position(|i| i.id == id) else { continue };
        let Kind::Pour(p) = &mut board.items[at].kind else { continue };
        p.remove_islands = false;
        let who = if p.name.is_empty() { p.net.and_then(|n| board.nets.get(n.0 as usize)).map_or(String::new(), |n| n.name.clone()) } else { p.name.clone() };
        cx.notes.note("a zone that joins nothing on its net keeps all its copper, as in KiCad, so Remove dead copper is off for it", &who);
    }
    let sentences = cx.notes.sentences(src.file);
    let used = std::mem::take(&mut cx.used);
    board.not_held = sentences.iter().filter(|(_, fab)| *fab).map(|(s, _)| s.clone()).collect();
    out.warnings.extend(sentences.into_iter().map(|(s, _)| s));
    if !used.is_empty() {
        let list: Vec<String> = used.iter().map(|(m, name)| format!("{name} is Mechanical {m}")).collect();
        out.info.push(format!("KiCad's drawing layers: {}", list.join(", ")));
    }
    coppercraft_pour::adopt(&mut board);
    out.project.boards.push(board.into());
    let off: BTreeSet<String> = read.not_fitted.into_iter().filter(|d| !d.is_empty()).collect();
    let mut names: BTreeSet<String> = BTreeSet::new();
    for map in read.variants.values() {
        names.extend(map.keys().cloned());
    }
    let all: BTreeSet<String> = off.iter().cloned().chain(read.variants.keys().cloned()).filter(|d| !d.is_empty()).collect();
    let mut named = vec![];
    for name in names {
        let given = |d: &str| read.variants.get(d).and_then(|m| m.get(&name));
        let gone: BTreeSet<String> = all.iter().filter(|d| given(d).and_then(|v| v.dnp).unwrap_or_else(|| off.contains(*d))).cloned().collect();
        let flagged = |f: fn(&BoardVar) -> Option<bool>| -> Vec<PartRef> { all.iter().filter(|d| given(d).and_then(f) == Some(true)).cloned().map(PartRef::Legacy).collect() };
        let overrides = read.fields.iter().filter(|f| f.0 == name).map(|(_, d, p)| (PartRef::Legacy(d.clone()), p.clone())).collect();
        let (not_in_bom, not_in_pos_files) = (flagged(|v| v.not_in_bom), flagged(|v| v.not_in_pos_files));
        named.push(StoredVariant { name, not_fitted: gone.into_iter().map(PartRef::Legacy).collect(), not_in_bom, not_in_pos_files, overrides, active: false, ..Default::default() });
    }
    if !off.is_empty() {
        out.info.push(format!("{} parts marked Do not populate are not fitted in the variant {VARIANT}", off.len()));
        out.project.variants.push(StoredVariant { name: VARIANT.into(), not_fitted: off.into_iter().map(PartRef::Legacy).collect(), overrides: vec![], active: true, ..Default::default() });
    }
    out.project.variants.extend(named);
    Ok(())
}

/// The variant that leaves out what KiCad marks Do not populate.
pub(crate) const VARIANT: &str = "KiCad";
