//! What a design has that the Altium files it came from do not: whole sheets and boards, and
//! objects unlike any that is already on their sheet. They are written as in a new project.

use super::sheet_records::{BODY, LINE, shape_colours};
use super::{Links, Project, Report, board_doc, file_for, harness, links, sheet_doc};
use crate::Error;
use crate::writeback::{board_of, sheet_of};
use coppercraft_altium::ole::Compound;
use coppercraft_altium::sch::{Record, SchDoc};
use coppercraft_connect::harness::{Harnesses, analyse};
use coppercraft_connect::top;
use coppercraft_model::Id;
use coppercraft_model::pcb::{Board, Kind as ItemKind, Layer, NetId, Pour, PourConnect, PourSettings, RuleKind};
use coppercraft_model::rules::{of_kind, values::Joins};
use coppercraft_model::sch::{Component, Item, Kind, Sheet};
use coppercraft_pour::{Settings, polygon_connection};
use std::collections::{BTreeMap, BTreeSet};

/// The harness types the ports and sheet entries of sheet `si` carry.
fn carried(flow: &Harnesses, si: usize) -> BTreeMap<(usize, usize), String> {
    flow.carried.iter().filter(|(k, _)| k.0 == si).map(|(k, t)| ((k.1, k.2), t.clone())).collect()
}

/// Sheet `si` of `project` as `file`, with its `.Harness` file when it has harness connectors.
pub(super) fn sheet(project: &Project, si: usize, file: &str, renamed: &BTreeMap<String, String>, flow: &Harnesses, links: &mut Links, report: &mut Report) -> Result<Vec<(String, Vec<u8>)>, Error> {
    let sheet = &project.sheets[si];
    let refused = |msg: String| Err(Error::Read { path: file.into(), msg });
    links.carried = carried(flow, si);
    // Data the Altium sheet format here cannot hold is refused, not dropped.
    if sheet.frame.border_color.is_some() {
        return refused(format!("sheet {} has a border colour, which Altium export cannot write yet (clear it with sch.sheet.set border_color \"\" or export to a KiCad project)", sheet.name));
    }
    if let Some(c) = sheet.items.iter().find_map(|i| match &i.kind { Kind::Component(c) if c.attrs.locked || crate::part_type::field(c.attrs.kind).is_err() => Some(c), _ => None }) {
        return refused(format!("part {} is locked or has the Type Jumper, which Altium export cannot write yet (unlock it, or set another Type, with sch.set_property)", c.designator));
    }
    let bytes = sheet_doc(sheet, &project.images, file, renamed, links, report).map_err(|e| Error::Read { path: file.into(), msg: e.to_string() })?;
    report.warnings.extend(crate::writeback::sch::sheet_warnings(file, sheet));
    check(sheet, &bytes, file, &project.images, report)?;
    report.warnings.extend(crate::writeback::sch::bar_warning(file, sheet.items.iter().map(|i| &**i)));
    let mut out = vec![(file.to_string(), bytes)];
    if let Some(text) = harness::definitions(project, sheet) {
        out.push((format!("{}.Harness", file.rsplit_once('.').map_or(file, |f| f.0)), text.into_bytes()));
    }
    Ok(out)
}

/// Read a new sheet again: all that [`fits`] in it is there, and the pictures the project has.
fn check(sheet: &Sheet, bytes: &[u8], file: &str, images: &BTreeMap<String, Vec<u8>>, report: &mut Report) -> Result<(), Error> {
    let doc = Compound::from_bytes(bytes).and_then(SchDoc::from_compound).map_err(|e| Error::Read { path: file.into(), msg: e.to_string() })?;
    let now = crate::sheet(&mut Project::new(""), &doc, file, &mut vec![]);
    let left = sheet.items.iter().filter(|i| !fits(i) || matches!(&i.kind, Kind::Image(m) if !images.contains_key(&m.hash))).map(|i| i.id).collect();
    crate::writeback::net::sheet(sheet, &now, |_| None, &left, report);
    Ok(())
}

/// The name of `p`, or its net and layer where it has none, and those of its own settings that the rules of `board` do not give too; None without any. A
/// pour on an internal plane is not written as a polygon.
fn own_settings(board: &Board, p: &Pour, net: Option<NetId>) -> Option<String> {
    let (s, rules) = (&p.settings, Settings::from_board(board));
    if s.is_empty() || matches!(p.layer, Layer::Plane(_)) {
        return None;
    }
    let mm = |what: &str, v: i64| format!("{what} {} mm", v as f64 / 1e6);
    // Its own clearance only widens what the rules ask, and stands alone without one.
    let gap = of_kind(&board.rules, &RuleKind::Clearance).iter().filter_map(|r| r.length("GAP")).map(|g| g.0).min();
    let joins = of_kind(&board.rules, &RuleKind::PolygonConnect);
    let none = (!joins.iter().any(|r| r.queries().0.is_all())).then_some(None);
    let differs = |own: Option<PourConnect>, to: &[Joins]| own.is_some_and(|own| {
        joins.iter().copied().map(Some).chain(none).any(|r| to.iter().any(|&to| polygon_connection(&rules, &PourSettings::default(), r, to).to_model() != own))
    });
    let own: Vec<String> = [
        s.clearance.filter(|c| gap.map_or(*c != rules.clearance, |g| *c > g)).map(|c| mm("clearance", c)),
        s.edge_clearance.filter(|c| *c != rules.edge_clearance).map(|c| mm("clearance to the board edge", c)),
        differs(s.pads, &[Joins::Pad, Joins::SmdPad]).then(|| "pad connection".into()),
        differs(s.vias, &[Joins::Via]).then(|| "via connection".into()),
    ].into_iter().flatten().collect();
    let name = || if p.name.is_empty() {
        let layer = board.stack.layers.iter().find(|l| l.layer == Some(p.layer)).map_or_else(|| format!("{:?}", p.layer), |l| l.name.clone());
        format!("{} on {layer}", net.or(p.net).and_then(|n| board.net_name(n)).unwrap_or("no net"))
    } else {
        p.name.clone()
    };
    (!own.is_empty()).then(|| format!("{} ({})", name(), own.join(", ")))
}

/// `board` of `project` as `file`, made from the board here alone, so with what the import could not hold wrong
/// in it too.
pub(super) fn board(project: &Project, board: &Board, file: &str, links: &Links, report: &mut Report) -> Result<Vec<u8>, Error> {
    if !board.arrays.is_empty() {
        report.warnings.push(format!("{file}: board {} is a panel, and only its own items are written, not the copies of the boards it embeds: add an Embedded Board Array of that board's .PcbDoc in Altium", board.name));
    }
    if !board.not_held.is_empty() {
        let own = format!("{file}: ");
        let what: Vec<&str> = board.not_held.iter().map(|w| w.strip_prefix(&own).unwrap_or(w)).collect();
        report.warnings.push(format!("{file} is a new file with the same wrong copper or holes as the board here, so do not make outputs from it in Altium as it is. Export again starting from an unchanged copy of the original project (`source`), or import the changed Altium files again first; or correct each one in Altium and run its design rule check first. Wrong in it: {}", what.join(". ")));
    }
    let pours = board.items.iter().chain(&board.shelved).filter_map(|i| if let ItemKind::Pour(p) = &i.kind { own_settings(board, p, i.net) } else { None });
    if let Some((count, names)) = crate::pcb::some_of(&pours.collect::<Vec<_>>()) {
        report.warnings.push(format!("{file}: {} with settings of their own that the new file does not have: {names}. Set these values in Altium before you repour there", count.replace("pad", "polygon")));
    }
    let (linked, refs) = links::follow(project, links, board, file, report);
    board_doc(&linked, &project.models, file, &refs, report).map_err(|msg| Error::Read { path: file.into(), msg })
}

/// The sheets and boards of a project that its Altium files lack, and what the other files need
/// to know of them.
pub(in crate::writeback) struct Added<'a> {
    project: &'a Project,
    /// The file each new sheet and board goes to, by its place in the project.
    sheets: BTreeMap<usize, String>,
    boards: BTreeMap<usize, String>,
    /// Sheet file to the name it is written under, in lower case.
    renamed: BTreeMap<String, String>,
    /// Worked out for the first sheet that needs it.
    flow: Option<Harnesses>,
    links: Links,
    /// Whether the design follows its sheet symbols and its Altium files do not, or the other way
    /// round: every id path is then another one.
    turned: bool,
    /// Unique ids of parts in the project file. It can have one of a part that is gone, which a
    /// new part must not get: what a variant said of that one would be said of it.
    pub said: BTreeSet<String>,
    /// The unique ids of the sheet files and of what has been written to them.
    used: BTreeSet<String>,
}

impl<'a> Added<'a> {
    /// `has` are the files the original project has.
    pub fn new(project: &'a Project, has: &[String]) -> Added<'a> {
        let mut taken: BTreeSet<String> = has.iter().map(|f| f.to_ascii_lowercase()).collect();
        let there = taken.clone();
        // One made here under the name of a document that is there goes to a file of its own.
        let is_new = |k: usize, file: &str, held: Option<usize>| held != Some(k) || !there.contains(&file.to_ascii_lowercase());
        let sheets: BTreeMap<usize, String> = project.sheets.iter().enumerate().filter(|(k, s)| is_new(*k, &s.file, sheet_of(project, &s.file))).map(|(k, s)| (k, file_for(&s.file, &s.name, ".SchDoc", "Sheet", &mut taken))).collect();
        let boards = project.boards.iter().enumerate().filter(|(k, b)| is_new(*k, &b.file, board_of(project, &b.file))).map(|(k, b)| (k, file_for(&b.file, &b.name, ".PcbDoc", "Board", &mut taken))).collect();
        // A sheet symbol with a shared name opens the one that is there.
        let renamed = sheets.iter().map(|(&k, f)| (project.sheets[k].file.to_ascii_lowercase(), f.clone())).filter(|(was, _)| !there.contains(was)).collect();
        let mut links = Links::default();
        links.ids.extend(project.sheets.iter().flat_map(|s| links::native_ids(s)));
        Added { project, sheets, boards, renamed, flow: None, links, turned: false, said: BTreeSet::new(), used: BTreeSet::new() }
    }

    /// The unique ids no new object may be given: those of the parts of the project, and of
    /// every object of a sheet file.
    pub fn ids(&self) -> &BTreeSet<String> {
        &self.links.ids
    }

    /// An object of a file has `id`, so a new part that wants it gets another one.
    pub fn has(&self, id: &str) -> bool {
        self.used.contains(id)
    }

    /// Objects of a sheet file have `ids`.
    pub fn uses(&mut self, ids: BTreeSet<String>) {
        self.links.ids.extend(ids.iter().cloned());
        self.used.extend(ids);
    }

    /// Write no new files: only one document is exported.
    pub fn none(&mut self) {
        self.sheets.clear();
        self.boards.clear();
    }

    /// What to say of the documents that are written under another name than they have here, as
    /// one of the original project has it.
    pub fn other_names(&self) -> Vec<String> {
        let sheets = self.sheets.iter().map(|(&k, to)| ("sheet", &self.project.sheets[k].name, &self.project.sheets[k].file, to));
        let boards = self.boards.iter().map(|(&k, to)| ("board", &self.project.boards[k].name, &self.project.boards[k].file, to));
        sheets.chain(boards).filter(|(kind, _, file, to)| {
            let held = if *kind == "sheet" { self.project.sheets.iter().filter(|s| s.file.eq_ignore_ascii_case(file)).count() } else { self.project.boards.iter().filter(|b| b.file.eq_ignore_ascii_case(file)).count() };
            held > 1 && !file.eq_ignore_ascii_case(to)
        }).map(|(kind, name, file, to)| {
            format!("{to}: this is the {kind} {name} made in CopperCraft, written under another name because another {kind} here is {file} too. A sheet symbol for {file} opens that other one")
        }).collect()
    }

    fn prepare(&mut self) {
        if self.flow.is_none() {
            self.links.draw_units(self.project);
            self.flow = Some(harnesses(self.project));
        }
    }

    /// A part or sheet symbol that is in the file already, by its record.
    pub fn is_in_file(&mut self, id: Id, record: &Record) {
        self.links.items.insert(id, (record.get_str("UNIQUEID").unwrap_or_default(), record.get_str("LIBREFERENCE").unwrap_or_default()));
    }

    /// Compare with `original`, the design as its Altium files `file` have it. Warnings for what
    /// Altium compiles otherwise, now and not then.
    pub fn since(&mut self, original: &Project, file: &str) -> Vec<String> {
        self.turned = top::follows_symbols(original) != top::follows_symbols(self.project);
        let known = super::compile::warnings(original, file);
        super::compile::warnings(self.project, file).into_iter().filter(|w| !known.contains(w)).collect()
    }

    /// Whether `now` is the same part as `was` with other sheet symbols above it.
    fn moved(&self, was: &str, now: &str) -> bool {
        self.turned && was.starts_with('\\') && was != now && was.rsplit('\\').next() == now.rsplit('\\').next()
    }

    /// `board`, a file the project had, with its new parts linked to the sheets, and the others too
    /// when their paths are other ones now. `None` when nothing is to be linked.
    pub fn linked(&self, board: &Board) -> Option<Board> {
        if !self.turned && board.components.iter().all(|c| c.origin.is_some()) {
            return None;
        }
        let (paths, _) = links::follow(self.project, &self.links, board, "", &mut Report::default());
        let mut out = board.clone();
        for (c, now) in out.components.iter_mut().zip(&paths.components).filter(|(c, now)| if c.origin.is_none() { !now.unique_id.is_empty() } else { self.moved(&c.unique_id, &now.unique_id) }) {
            c.unique_id.clone_from(&now.unique_id);
        }
        Some(out)
    }

    /// The new sheets, to be written after the other sheets and before any board, whose parts link
    /// to them.
    pub fn sheets(&mut self, report: &mut Report) -> Result<Vec<(String, Vec<u8>)>, Error> {
        let mut out = vec![];
        if !self.sheets.is_empty() {
            self.prepare();
            self.links.ids.extend(self.said.iter().cloned());
        }
        for (&si, file) in &self.sheets {
            let Some(flow) = &self.flow else { break };
            out.extend(sheet(self.project, si, file, &self.renamed, flow, &mut self.links, report)?);
        }
        report.warnings.extend(self.links.unit_warning("The design"));
        Ok(out)
    }

    /// The id path of a schematic part by its key, once its sheet is written, and the path it had,
    /// which it keeps unless the design turned. `old` is for the paths in the original files.
    pub fn paths(&self, old: bool) -> impl Fn(&str, &str) -> Option<String> {
        let paths = links::Paths::new(self.project, &self.links);
        move |key, was| {
            let now = paths.of(key, was).map(|p| p.0);
            if was.starts_with('\\') { now.filter(|n| !old && self.moved(was, n)).or_else(|| Some(was.to_string())) } else { now }
        }
    }

    /// The new boards.
    pub fn boards(&self, report: &mut Report) -> Result<Vec<(String, Vec<u8>)>, Error> {
        self.boards.iter().map(|(&k, file)| Ok((file.clone(), board(self.project, &self.project.boards[k], file, &self.links, report)?))).collect()
    }

    /// Append `items` of `sheet` to `doc`, the file it came from, where no new object may have
    /// one of the unique ids `ids`. A part keeps its own when it is one of `own`.
    pub fn append(&mut self, sheet: &Sheet, items: &[usize], own: &BTreeSet<usize>, doc: &mut SchDoc, ids: &BTreeSet<String>, report: &mut Report) -> Result<usize, String> {
        let si = self.project.sheets.iter().position(|s| s.id == sheet.id).unwrap_or(usize::MAX);
        self.prepare();
        let of = self.flow.as_ref().map(|f| carried(f, si)).unwrap_or_default();
        self.links.carried = of.iter().filter_map(|((n, k), t)| Some(((items.iter().position(|i| i == n)?, *k), t.clone()))).collect();
        self.links.ids.extend(ids.iter().cloned());
        let one = |&i: &usize| {
            let mut it = sheet.items[i].clone();
            if let Kind::Component(c) = &it.kind && !c.unique_id.is_empty() && !own.contains(&i) && let Kind::Component(c) = &mut it.kind {
                c.unique_id.clear();
            }
            it
        };
        let alone = Sheet { items: items.iter().map(one).collect(), params: vec![], ..sheet.clone() };
        let bytes = sheet_doc(&alone, &self.project.images, &sheet.file, &self.renamed, &mut self.links, report).map_err(|e| e.to_string())?;
        let new = Compound::from_bytes(&bytes).and_then(SchDoc::from_compound).map_err(|e| e.to_string())?;
        let base = doc.objects().len() - 1;
        for r in &new.objects()[1..] {
            let mut r = r.clone();
            if let Some(o) = r.owner_index() {
                r.set("OWNERINDEX", (o + base).to_string());
            }
            for key in font_keys(&r) {
                r.set(&key, font(&new, r.count(&key), doc)?.to_string());
            }
            doc.header.records.push(r);
        }
        Ok(new.objects().len() - 1)
    }
}

/// The fields of `r` that name a font: of its text, or of a pin's number and name.
pub(super) fn font_keys(r: &Record) -> Vec<String> {
    r.fields().iter().map(|f| f.0.clone()).filter(|k| k.to_ascii_uppercase().ends_with("FONTID")).collect()
}

/// The number in `to` of font `n` of `from`, added to the sheet's table when it has none like it.
fn font(from: &SchDoc, n: i64, to: &mut SchDoc) -> Result<i64, String> {
    const FLAGS: [&str; 4] = ["BOLD", "ITALIC", "UNDERLINE", "STRIKEOUT"];
    let look = |d: &SchDoc, n: i64| {
        let s = &d.objects()[0];
        (s.get_i64(&format!("SIZE{n}")), s.get_str(&format!("FONTNAME{n}")).unwrap_or_default(), FLAGS.map(|k| s.get_bool(&format!("{k}{n}")).unwrap_or(false)), s.get_i64(&format!("ROTATION{n}")).unwrap_or(0))
    };
    let count = to.objects().first().filter(|s| s.get("FONTIDCOUNT").is_some()).map(|s| s.count("FONTIDCOUNT")).ok_or("the sheet has no font table")?;
    let want = look(from, n);
    if let Some(j) = (1..=count).find(|&j| look(to, j) == want) {
        return Ok(j);
    }
    let flags = FLAGS.into_iter().zip(want.2).filter(|(_, on)| *on).map(|(k, _)| (k, "T".to_string()));
    let turned = (want.3 != 0).then(|| ("ROTATION", want.3.to_string()));
    Ok(super::super::fonts::add(to, count, [("SIZE", want.0.unwrap_or(10).to_string()), ("FONTNAME", want.1)].into_iter().chain(flags).chain(turned)))
}

/// Which harness types the wiring of `project` gives its ports and sheet entries.
pub(super) fn harnesses(project: &Project) -> Harnesses {
    analyse(project, coppercraft_connect::hierarchical(project))
}

/// Whether an object can be written to a sheet that has none like it: harnesses go in a stream of
/// their own, and a waiver of one check has no place in the file. Nor has the lock of a part, which is
/// left out.
pub(in crate::writeback) fn fits(it: &Item) -> bool {
    if let Kind::Component(c) = &it.kind {
        return crate::part_type::field(c.attrs.kind).is_ok();
    }
    !matches!(it.kind, Kind::HarnessConnector(_) | Kind::SignalHarness { .. } | Kind::NoErc { violation: Some(_), .. })
}

/// The colours of the symbol of a part written this way: every shape gets the usual ones.
pub(in crate::writeback) fn own_colours(c: &Component) -> Vec<&'static str> {
    let usual = c.symbol.styles.iter().enumerate().all(|(i, s)| {
        let (line, fill) = c.symbol.shapes.get(i).map_or((LINE, BODY), |shape| shape_colours(shape, true));
        s.color.is_none_or(|c| c == crate::sch::rgb(line)) && s.fill.is_none_or(|c| c == crate::sch::rgb(fill)) && s.dash.is_solid()
    });
    if usual { vec![] } else { vec!["the colours and line styles of its symbol"] }
}
