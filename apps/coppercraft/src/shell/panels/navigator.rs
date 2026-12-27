//! The Navigator: the documents, then the parts with their pins and the nets of the one that is
//! open, all from `project.navigator` for a schematic; Interactive Navigation lists the net of the
//! clicked object.

use super::{DocKind, Shell, Ui, pcb_panel, query, view};
use crate::shell::dialog::Kept;
use crate::shell::panel_parts::{CONTROL, dim, field, fold, height_left, list, section};
use crate::shell::panel_rows::{Fold, Glyph, NOTE, ROW, Row};
use crate::shell::prop_rows;
use coppercraft_engine::Sel;
use coppercraft_model::{pcb, sch};
use egui::{Response, RichText, vec2};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashSet;
use std::rc::Rc;

pub(super) const VIEWS: [(&str, &str); 3] = [("hierarchy", "Full Design Hierarchy"), ("flattened", "Flattened Hierarchy"), ("sheets", "Individual Sheets")];
const FLAT: usize = 1;

/// What `project.navigator` returns: see its help.
#[derive(Default, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Nav {
    pub documents: Vec<Doc>,
    pub components: Vec<Part>,
    pub nets: Vec<Net>,
}

#[derive(Default, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Doc {
    pub sheet: usize,
    pub name: String,
    pub depth: usize,
    pub path: String,
    pub symbol: Option<u64>,
}

#[derive(Default, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Part {
    pub sheet: usize,
    pub id: u64,
    pub designator: String,
    pub comment: String,
    pub pins: Vec<Pin>,
}

#[derive(Default, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Pin {
    pub number: String,
    pub name: String,
    pub net: Option<String>,
}

/// A net, with its pins as "U1.3".
#[derive(Default, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Net {
    pub name: String,
    pub pins: Vec<String>,
    pub ports: Vec<Port>,
    pub items: Vec<Item>,
}

#[derive(Default, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Port {
    pub sheet: usize,
    pub id: u64,
    pub name: String,
}

#[derive(Default, Debug, PartialEq, Clone, Copy, Deserialize)]
#[serde(default)]
pub struct Item {
    pub sheet: usize,
    pub id: u64,
}

/// A board's parts and nets, as the Navigator lists a schematic's.
fn board_nav(b: &pcb::Board) -> Nav {
    let mut nets: Vec<Net> = b.nets.iter().map(|n| Net { name: n.name.clone(), ..Net::default() }).collect();
    let mut components: Vec<Part> = vec![];
    for c in &b.components {
        let mut pins: Vec<Pin> = vec![];
        for i in &c.footprint.items {
            let pcb::Kind::Pad(p) = &i.kind else { continue };
            let net = p.net.or(i.net);
            if let Some(n) = net.and_then(|n| nets.get_mut(n.0 as usize)) {
                n.pins.push(format!("{}.{}", c.designator, p.name));
            }
            pins.push(Pin { number: p.name.clone(), name: String::new(), net: net.and_then(|n| b.net_name(n)).map(str::to_string) });
        }
        let comment = Some(super::tables::comment(c)).filter(|t| !t.is_empty()).unwrap_or(&c.footprint.name).to_string();
        components.push(Part { sheet: 0, id: c.id.0, designator: c.designator.clone(), comment, pins });
    }
    components.sort_by_cached_key(|c| coppercraft_model::designator_key(&c.designator));
    nets.sort_by_cached_key(|n| coppercraft_model::designator_key(&n.name));
    Nav { documents: vec![], components, nets }
}

/// A row, by its places in [`Nav`].
#[derive(Clone, Copy, Debug, PartialEq)]
enum Line {
    Doc(usize),
    Part(usize),
    Pin(usize, usize),
    Net(usize),
    /// A net's pin, then its ports.
    On(usize, usize),
    Port(usize, usize),
}

/// The rows of each section, and how many parts and nets there are.
#[derive(Default)]
struct Lines {
    docs: Vec<Line>,
    parts: Vec<Line>,
    nets: Vec<Line>,
    count: (usize, usize),
}

/// What was opened or folded away with its arrow.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Turned {
    Doc(String),
    Part(usize, u64),
    Net(String),
}

type Key = (u64, DocKind, usize, usize, String, u64);

/// What the panel remembers.
pub struct Panel {
    select: bool,
    zoom: bool,
    search: String,
    /// The documents folded away and the parts and nets opened, with how often that changed.
    turned: HashSet<Turned>,
    turns: u64,
    lines: Kept<Key, Rc<Lines>>,
    board: Kept<(u64, usize), Rc<Nav>>,
}

impl Default for Panel {
    fn default() -> Self {
        Self { select: true, zoom: true, search: String::new(), turned: HashSet::new(), turns: 0, lines: Kept::default(), board: Kept::default() }
    }
}

impl Panel {
    /// Another project is open.
    pub fn forget(&mut self) {
        *self = Self { select: self.select, zoom: self.zoom, ..Self::default() };
    }

    fn turn(&mut self, what: Turned) {
        if !self.turned.remove(&what) {
            self.turned.insert(what);
        }
        self.turns += 1;
    }
}

/// The rows for `search` (lower case): everything on `sheet` when it is empty, and with `all` on every sheet.
fn lines(nav: &Nav, sheet: usize, all: bool, search: &str, turned: &HashSet<Turned>) -> Lines {
    let mut out = Lines::default();
    let holds = |s: &str| super::project_find::holds(s, search);
    let full = |s: &str| search.contains('.') && holds(s);
    // The depth of the folded document the rows below are in.
    let mut folded: Option<usize> = None;
    for (i, d) in nav.documents.iter().enumerate() {
        if folded.is_some_and(|at| d.depth > at) {
            continue;
        }
        folded = turned.contains(&Turned::Doc(d.path.clone())).then_some(d.depth);
        out.docs.push(Line::Doc(i));
    }
    let every = all || !search.is_empty();
    let here: HashSet<&str> = nav.components.iter().filter(|c| c.sheet == sheet).map(|c| c.designator.as_str()).collect();
    for (i, c) in nav.components.iter().enumerate().filter(|(_, c)| every || c.sheet == sheet) {
        let open = turned.contains(&Turned::Part(c.sheet, c.id));
        let itself = search.is_empty() || holds(&c.designator) || holds(&c.comment);
        // Found by its pins only, it shows those.
        let pins: Vec<usize> = c.pins.iter().enumerate().filter(|(_, p)| if itself { open } else { holds(&p.name) || full(&format!("{}.{}", c.designator, p.number)) }).map(|p| p.0).collect();
        if itself || !pins.is_empty() {
            out.count.0 += 1;
            out.parts.push(Line::Part(i));
            out.parts.extend(pins.into_iter().map(|p| Line::Pin(i, p)));
        }
    }
    let part = |pin: &str| pin.rsplit_once('.').is_some_and(|p| here.contains(p.0));
    for (i, n) in nav.nets.iter().enumerate() {
        let shown = if search.is_empty() { all || n.items.iter().any(|x| x.sheet == sheet) || n.pins.iter().any(|p| part(p)) } else { holds(&n.name) || n.pins.iter().any(|p| full(p)) };
        if shown {
            out.count.1 += 1;
            out.nets.push(Line::Net(i));
            if turned.contains(&Turned::Net(n.name.clone())) {
                out.nets.extend((0..n.pins.len()).map(|p| Line::On(i, p)));
                out.nets.extend((0..n.ports.len()).map(|p| Line::Port(i, p)));
            }
        }
    }
    out
}

/// What a row stands for.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    Items(usize, Vec<u64>),
    Part(usize, u64),
    Net(usize, pcb::NetId),
}

/// What to do with it: select, zoom to it, and fade everything else.
#[derive(Clone, Copy)]
struct How {
    select: bool,
    zoom: bool,
    mask: bool,
}

type Act = Box<dyn FnOnce(&mut Shell)>;

/// The panel being drawn: what it lists, on which sheet or board, and what was asked for.
struct View<'a> {
    nav: &'a Nav,
    board: Option<(usize, &'a pcb::Board)>,
    sheet: usize,
    shell: &'a Shell,
    how: How,
    acts: Vec<Act>,
}

impl View<'_> {
    fn target(&self, line: Line) -> Option<Target> {
        let part = |i: usize| {
            let c = &self.nav.components[i];
            match self.board {
                Some((bi, _)) => Target::Part(bi, c.id),
                None => Target::Items(c.sheet, vec![c.id]),
            }
        };
        match line {
            Line::Doc(_) => None,
            Line::Part(i) | Line::Pin(i, _) => Some(part(i)),
            Line::On(n, p) => {
                let (designator, _) = self.nav.nets[n].pins[p].rsplit_once('.')?;
                self.nav.components.iter().position(|c| c.designator == designator).map(part)
            }
            Line::Port(n, p) => {
                let p = &self.nav.nets[n].ports[p];
                Some(Target::Items(p.sheet, vec![p.id]))
            }
            Line::Net(n) => {
                let n = &self.nav.nets[n];
                if let Some((bi, b)) = self.board {
                    return Some(Target::Net(bi, b.net(&n.name)?));
                }
                // On this sheet, else on the first that has it.
                let on = if n.items.iter().any(|i| i.sheet == self.sheet) { self.sheet } else { n.items.first()?.sheet };
                Some(Target::Items(on, n.items.iter().filter(|i| i.sheet == on).map(|i| i.id).collect()))
            }
        }
    }

    fn go(&mut self, line: Line, how: How) {
        if let Some(target) = self.target(line) {
            self.acts.push(Box::new(move |s| s.nav_do(target, how)));
        }
    }

    /// The menu every part and net has. `report` is what Report copies.
    fn menu(&mut self, ui: &mut Ui, line: Line, what: &str, report: impl FnOnce() -> String) {
        let there = self.target(line).is_some();
        let on = |select, zoom, mask| How { select, zoom, mask };
        for (name, tip, how) in [
            ("Jump", String::new(), on(true, true, false)),
            ("Zoom", String::new(), on(false, true, false)),
            ("Select", String::new(), on(true, false, false)),
            ("Mask", format!("Show this {what} and fade the rest (Shift+C clears)"), on(false, true, true)),
        ] {
            let r = ui.add_enabled(there, egui::Button::new(name));
            let r = if tip.is_empty() { r } else { r.on_hover_text(tip) };
            if r.clicked() {
                self.go(line, how);
                ui.close();
            }
        }
        if ui.button("Report").on_hover_text(format!("Copy the {what} and its pins to the clipboard")).clicked() {
            ui.ctx().copy_text(report());
            ui.close();
        }
    }

    fn turn(&mut self, what: Turned) {
        self.acts.push(Box::new(move |s| s.pn.nav.turn(what)));
    }

    fn doc(&mut self, ui: &mut Ui, i: usize) {
        let (nav, d) = (self.nav, &self.nav.documents[i]);
        let sheet = d.sheet;
        let kept = &self.shell.pn;
        let inside = nav.documents.get(i + 1).is_some_and(|n| n.depth > d.depth);
        let fold = match inside {
            false => Fold::Leaf,
            true if kept.nav.turned.contains(&Turned::Doc(d.path.clone())) => Fold::Shut,
            true => Fold::Open,
        };
        let label = if kept.nav_view == FLAT { &d.path } else { &d.name };
        let note = if d.depth == 0 && inside { "Top sheet" } else { "" };
        let r = Row { depth: d.depth, fold, selected: sheet == self.sheet, note, ..Row::new(None, label) }.show(ui, ui.scope_id().with(("nav_doc", i)), || d.path.clone());
        let open: fn(usize) -> Act = |sheet| Box::new(move |s| s.pn_open_doc(DocKind::Schematic, sheet));
        if r.clicked() {
            if inside && Row::on_fold(&r, d.depth) { self.turn(Turned::Doc(d.path.clone())) } else { self.acts.push(open(sheet)) }
        }
        r.context_menu(|ui| {
            if ui.button("Jump").clicked() {
                self.acts.push(open(sheet));
                ui.close();
            }
            if let Some(symbol) = d.symbol
                && ui.button("Select sheet symbol").on_hover_text("Open the parent sheet and select this sheet's symbol").clicked()
            {
                let parent = nav.documents[..i].iter().rfind(|x| x.depth + 1 == d.depth).map_or(0, |x| x.sheet);
                self.acts.push(Box::new(move |s| s.nav_go(parent, vec![symbol], true, true)));
                ui.close();
            }
        });
    }

    fn part(&mut self, ui: &mut Ui, line: Line, i: usize, open: bool) {
        let c = &self.nav.components[i];
        let sel = match self.board {
            Some((board, _)) => Sel::Board { board, id: c.id },
            None => Sel::Sheet { sheet: c.sheet, id: c.id },
        };
        let fold = if c.pins.is_empty() { Fold::Leaf } else if open { Fold::Open } else { Fold::Shut };
        let selected = self.shell.session.selection.contains(&sel);
        let r = Row { fold, selected, value: &c.comment, ..Row::new(None, &c.designator) }.show(ui, ui.scope_id().with(("nav_part", c.sheet, c.id)), || self.tip(c.sheet, &format!("{} {}", c.designator, c.comment)));
        self.clicked(&r, line, fold, || Turned::Part(c.sheet, c.id));
        r.context_menu(|ui| {
            self.menu(ui, line, "part", || {
                let pins = c.pins.iter().map(|p| format!("  {} {} {}\n", p.number, p.name, p.net.as_deref().unwrap_or("(no net)")));
                format!("{} {}\n", c.designator, c.comment) + &pins.collect::<String>()
            });
        });
    }

    /// What resting on a row says: its name, and its sheet when it is not the one that is open.
    fn tip(&self, sheet: usize, name: &str) -> String {
        match self.shell.session.project.sheets.get(sheet) {
            Some(s) if self.board.is_none() && sheet != self.sheet => format!("{name}\nOn {}", s.name),
            _ => name.to_string(),
        }
    }

    fn clicked(&mut self, r: &Response, line: Line, fold: Fold, what: impl FnOnce() -> Turned) {
        if r.clicked() {
            if fold != Fold::Leaf && Row::on_fold(r, 0) { self.turn(what()) } else { self.go(line, self.how) }
        }
    }

    fn net(&mut self, ui: &mut Ui, line: Line, i: usize, open: bool) {
        let n = &self.nav.nets[i];
        let fold = if n.pins.is_empty() && n.ports.is_empty() { Fold::Leaf } else if open { Fold::Open } else { Fold::Shut };
        let note = if n.pins.len() == 1 { "1 pin".into() } else { format!("{} pins", n.pins.len()) };
        let selected = self.board.is_some_and(|(bi, b)| self.shell.net_hl.is_some_and(|h| h.0 == bi && b.net_name(h.1) == Some(&n.name)));
        let r = Row { fold, selected, note: &note, ..Row::new(None, &n.name) }.show(ui, ui.scope_id().with(("nav_net", i)), || n.name.clone());
        self.clicked(&r, line, fold, || Turned::Net(n.name.clone()));
        r.context_menu(|ui| {
            self.menu(ui, line, "net", || format!("{}\n{}\n", n.name, n.pins.join("\n")));
            if self.board.is_none() {
                ui.menu_button("Port Cross References", |ui| {
                    if n.ports.is_empty() {
                        ui.weak("No ports on this net");
                    }
                    for p in &n.ports {
                        let sheet = self.shell.session.project.sheets.get(p.sheet).map(|s| s.name.as_str()).unwrap_or_default();
                        if ui.button(format!("{} on {sheet}", p.name)).clicked() {
                            let (sheet, id) = (p.sheet, p.id);
                            self.acts.push(Box::new(move |s| s.nav_go(sheet, vec![id], true, true)));
                            ui.close();
                        }
                    }
                });
            }
        });
    }

    fn line(&mut self, ui: &mut Ui, line: Line, open: bool) {
        let (label, value, note, tip) = match line {
            Line::Doc(i) => return self.doc(ui, i),
            Line::Part(i) => return self.part(ui, line, i, open),
            Line::Net(i) => return self.net(ui, line, i, open),
            Line::Pin(i, p) => {
                let p = &self.nav.components[i].pins[p];
                (p.number.as_str(), p.net.as_deref().unwrap_or("(no net)"), if p.name == p.number { "" } else { p.name.as_str() }, "Go to the part this pin is on")
            }
            Line::On(i, p) => (self.nav.nets[i].pins[p].as_str(), "", "", "Go to the part this pin is on"),
            Line::Port(i, p) => (self.nav.nets[i].ports[p].name.as_str(), "", "Port", "Go to this port"),
        };
        if (Row { depth: 1, value, note, ..Row::new(None, label) }).show(ui, ui.scope_id().with(("nav_in", format!("{line:?}"))), || tip.into()).clicked() {
            self.go(line, self.how);
        }
    }

    /// A section's rows, of which only those in view are drawn.
    fn rows(&mut self, ui: &mut Ui, high: f32, lines: &[Line]) {
        scrolled(ui, high, |ui| list(ui, lines.len(), |ui, i| {
            let open = matches!(lines.get(i + 1), Some(Line::Pin(..) | Line::On(..) | Line::Port(..)));
            self.line(ui, lines[i], open);
        }));
    }
}

/// What is above a section's rows: the space before its heading, the heading and the gaps between.
const HEAD: f32 = 6.0 + CONTROL + 3.0 * 4.0;

/// How high each section is when `high` is shared by sections of `rows` rows: a short one is as
/// high as its rows, and the long ones share the rest, so that each is always in view.
fn share(rows: [usize; 3], high: f32) -> [f32; 3] {
    let want = rows.map(|n| n.max(1) as f32 * ROW);
    let (mut left, mut out) = (high, want);
    let mut order = [0, 1, 2];
    order.sort_by_key(|&i| rows[i]);
    for (n, i) in order.into_iter().enumerate() {
        out[i] = want[i].min(left / (3 - n) as f32);
        left -= out[i];
    }
    out
}

/// `add` in a section `high` high that scrolls by itself.
fn scrolled(ui: &mut Ui, high: f32, add: impl FnOnce(&mut Ui)) {
    let id = ui.next_auto_id();
    egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, true]).min_scrolled_height(0.0).max_height(high).show(ui, add);
}

impl Shell {
    /// Open `sheet`, then select and/or zoom to its items `ids`.
    pub(in crate::shell) fn nav_go(&mut self, sheet: usize, ids: Vec<u64>, select: bool, zoom: bool) {
        self.pn_open_doc(DocKind::Schematic, sheet);
        let rect = self.session.project.sheets.get(sheet).and_then(|s| s.items.iter().filter(|i| ids.contains(&i.id.0)).map(|i| view::sheet_item_box(i)).reduce(|a, b| a.union(b)));
        if select {
            self.pn_select(ids.iter().map(|&id| Sel::Sheet { sheet, id }).collect());
        }
        if zoom && let Some(r) = rect {
            self.pn_zoom_to(r);
        }
    }

    /// Go to what a row stands for.
    fn nav_do(&mut self, target: Target, how: How) {
        let (bi, sel, ids, net) = match target {
            Target::Items(sheet, ids) => {
                self.nav_go(sheet, ids.clone(), how.select, how.zoom);
                if how.mask {
                    self.pn.mask_sheet(sheet, ids);
                }
                return;
            }
            Target::Part(bi, id) => (bi, vec![Sel::Board { board: bi, id }], HashSet::from([(id, 0)]), None),
            Target::Net(bi, net) => {
                let Some(b) = self.session.project.boards.get(bi) else { return };
                (bi, pcb_panel::net_items(b, bi, net), pcb_panel::net_owners(b, net), Some(net))
            }
        };
        let around = self.session.project.boards.get(bi).and_then(|b| view::owners_box(b, &ids));
        if how.select {
            self.pn_select(sel);
        }
        if how.zoom && let Some(r) = around {
            self.pn_zoom_to(r);
        }
        if how.mask {
            self.pn.picks.0[query::BOARD].stand_out();
            self.net_hl = net.map(|n| (bi, n));
            self.pn.lit = net.is_none().then_some((bi, ids));
        }
    }

    /// What Interactive Navigation lights up on `sheet`: the items of the net it is listing, for as
    /// long as the object it was asked about stays selected and the design is unchanged.
    pub(in crate::shell) fn nav_lit(&self, sheet: usize) -> Vec<u64> {
        let Some(((edits, at, id), Ok(net))) = self.pn.net_cache.as_ref() else { return vec![] };
        if !self.pn.nav_interactive || *edits != self.session.edits || !self.session.selection.contains(&Sel::Sheet { sheet: *at, id: *id }) {
            return vec![];
        }
        net.items.iter().filter(|i| i.sheet == sheet).map(|i| i.id).collect()
    }

    /// The Navigator's rows for a documents view. Compiling the project walks every part and pin,
    /// so it is done once per edit, not per frame.
    pub(in crate::shell) fn pn_nav(&mut self, view: usize) -> Result<Rc<Nav>, String> {
        let key = (self.session.edits, view.min(2));
        if let Some((_, r)) = self.pn.nav_cache.as_ref().filter(|(k, _)| *k == key) {
            return r.clone();
        }
        let r = self.session.run("project.navigator", json!({"view": VIEWS[key.1].0})).map_err(|e| e.to_string());
        let r = r.and_then(|v| serde_json::from_value(v).map(Rc::new).map_err(|e| e.to_string()));
        self.pn.nav_cache = Some((key, r.clone()));
        r
    }

    /// The net under a picked object, looked up once per edit.
    fn pn_net(&mut self, sheet: usize, id: u64) -> Result<Rc<Net>, String> {
        let key = (self.session.edits, sheet, id);
        if let Some((_, r)) = self.pn.net_cache.as_ref().filter(|(k, _)| *k == key) {
            return r.clone();
        }
        let r = self.session.run("sch.navigator.net", json!({"sheet": sheet, "id": id})).map_err(|e| e.to_string());
        let r = r.and_then(|v| serde_json::from_value(v).map(Rc::new).map_err(|e| e.to_string()));
        self.pn.net_cache = Some((key, r.clone()));
        r
    }

    pub(super) fn pn_navigator(&mut self, ui: &mut Ui) {
        let (kind, at) = match (self.pn_board(), self.pn_sheet()) {
            (Some(bi), _) => (DocKind::Pcb, bi),
            (_, Some(si)) => (DocKind::Schematic, si),
            _ => {
                section(ui, "Documents", Some(self.docs.len()), None);
                return self.nav_open_docs(ui);
            }
        };
        let size = vec2(ui.available_width(), CONTROL);
        prop_rows::entry(ui, size, &mut self.pn.nav.search, "Search parts, pins and nets", false);
        let nav = if kind == DocKind::Pcb {
            let Some(b) = self.session.project.boards.get(at) else { return };
            Ok(self.pn.nav.board.get((self.session.edits, at), || Rc::new(board_nav(b))).clone())
        } else {
            self.pn_nav(self.pn.nav_view)
        };
        let nav = match nav {
            Ok(nav) => nav,
            Err(e) => return dim(ui, &e),
        };
        if kind == DocKind::Schematic && self.pn.nav_interactive {
            self.nav_clicked_net(ui);
        }
        let search = self.pn.nav.search.trim().to_lowercase();
        let (view, turns) = (self.pn.nav_view, self.pn.nav.turns);
        let p = &mut self.pn.nav;
        let turned = &p.turned;
        // A board's own parts are all on it.
        let (sheet, all) = if kind == DocKind::Pcb { (0, true) } else { (at, view == FLAT) };
        let rows = p.lines.get((self.session.edits, kind, at, view, search.clone(), turns), || Rc::new(lines(&nav, sheet, all, &search, turned))).clone();
        let documents = if kind == DocKind::Pcb { self.docs.len() } else { nav.documents.len() };
        let shown = if kind == DocKind::Pcb { documents } else { rows.docs.len() };
        let room = height_left(ui, 320.0) - CONTROL - 10.0 - 3.0 * HEAD;
        let high = share([shown, rows.parts.len(), rows.nets.len()], room);
        section(ui, "Documents", Some(documents), None);
        if kind == DocKind::Pcb {
            scrolled(ui, high[0], |ui| self.nav_open_docs(ui));
        }
        let p = &self.pn.nav;
        let mut v = View { nav: &nav, board: (kind == DocKind::Pcb).then(|| self.session.project.boards.get(at)).flatten().map(|b| (at, &**b)), sheet, shell: self, how: How { select: p.select, zoom: p.zoom, mask: false }, acts: vec![] };
        if kind == DocKind::Schematic {
            v.rows(ui, high[0], &rows.docs);
        }
        for (name, count, high, lines, none) in [("Components", rows.count.0, high[1], &rows.parts, "parts or pins"), ("Nets and buses", rows.count.1, high[2], &rows.nets, "nets")] {
            ui.add_space(6.0);
            section(ui, name, Some(count), None);
            if count == 0 {
                dim(ui, &if search.is_empty() { format!("No {none} here") } else { format!("No {none} match") });
            } else {
                v.rows(ui, high, lines);
            }
        }
        for a in std::mem::take(&mut v.acts) {
            a(self);
        }
        self.nav_options(ui, kind);
    }

    /// Every open document, for when the active one is a board or something else.
    fn nav_open_docs(&mut self, ui: &mut Ui) {
        let mut open = None;
        list(ui, self.docs.len(), |ui, i| {
            let d = &self.docs[i];
            let glyph = if d.kind == DocKind::Pcb { Glyph::Board } else { Glyph::Sheet };
            if (Row { selected: i == self.active, ..Row::new(glyph, &d.name) }).show(ui, ui.scope_id().with(("nav_doc", i)), || d.name.clone()).clicked() {
                open = Some(i);
            }
        });
        self.active = open.unwrap_or(self.active);
    }

    /// The panel's last section: what a click does and what is listed.
    fn nav_options(&mut self, ui: &mut Ui, kind: DocKind) {
        let does = match (self.pn.nav.zoom, self.pn.nav.select) {
            (true, true) => "Zoom, select",
            (true, false) => "Zoom",
            (false, true) => "Select",
            (false, false) => "Nothing",
        };
        let dim = solidcraft_theme::Tokens::get().form_dim;
        let end = |ui: &mut Ui| {
            ui.add_space(6.0);
            ui.label(RichText::new(does).size(NOTE).color(dim));
        };
        ui.add_space(4.0);
        fold(ui, "navigator click", "When I click an item", None, false, end, |ui| {
            let p = &mut self.pn;
            let sheet = kind == DocKind::Schematic;
            for (on, name, tip, shown) in [
                (&mut p.nav.zoom, "Zoom", "Zoom to it", true),
                (&mut p.nav.select, "Select", "Select it", true),
                (&mut p.nav_interactive, "Interactive Navigation", "Click a wire, label, port or power port on the sheet to list its net and the pins on it", sheet),
            ] {
                if shown {
                    *on = prop_rows::toggle_in(ui, CONTROL, name, tip, *on).unwrap_or(*on);
                }
            }
            if sheet {
                field(ui, "Documents", "How the sheets are listed. Flattened Hierarchy lists the parts and nets of all of them.", |ui, width| {
                    prop_rows::dropdown_in(ui, vec2(width, CONTROL), VIEWS[p.nav_view.min(2)].1, |ui| {
                        for (i, (_, name)) in VIEWS.iter().enumerate() {
                            if ui.selectable_label(p.nav_view == i, *name).clicked() {
                                p.nav_view = i;
                            }
                        }
                    });
                });
            }
        });
    }

    /// Interactive Navigation: the net of the first selected wire, label, port or power port.
    fn nav_clicked_net(&mut self, ui: &mut Ui) {
        const MOST: usize = 60;
        let picked = self.session.selection.iter().find_map(|s| match s {
            Sel::Sheet { sheet, id } => self.session.project.sheets.get(*sheet).and_then(|sh| sh.items.iter().find(|i| i.id.0 == *id)).filter(|i| matches!(i.kind, sch::Kind::Wire { .. } | sch::Kind::NetLabel(_) | sch::Kind::Port(_) | sch::Kind::PowerPort(_))).map(|_| (*sheet, *id)),
            _ => None,
        });
        let Some((sheet, id)) = picked else { return dim(ui, "Click a wire, net label, port or power port on the sheet to list its net.") };
        match self.pn_net(sheet, id) {
            Err(e) => dim(ui, &e),
            Ok(n) => {
                if section(ui, &format!("Net {}", n.name), Some(n.pins.len()), Some(("Select", "Select this net on the sheet"))) {
                    let here = n.items.iter().filter(|i| i.sheet == sheet).map(|i| i.id).collect();
                    self.nav_go(sheet, here, true, false);
                }
                let more = n.pins.len().saturating_sub(MOST);
                let pins = n.pins.iter().take(MOST).map(String::as_str).collect::<Vec<_>>().join("  ");
                dim(ui, &if more > 0 { format!("{pins}  and {more} more") } else { pins });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell() -> Shell {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.session.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s
    }

    #[test]
    fn the_navigator_is_compiled_once_per_edit() {
        let mut s = shell();
        let first = s.pn_nav(0).unwrap();
        s.session.project.sheets[0].name = "changed behind the cache".into();
        assert_eq!(s.pn_nav(0).unwrap(), first, "no edit, so the cached rows are served");
        assert_eq!(s.pn.nav_cache.as_ref().unwrap().0, (s.session.edits, 0));
        s.session.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "1000mil"], "designator": "R2"})).unwrap();
        s.pn_nav(0).unwrap();
        assert_eq!(s.pn.nav_cache.as_ref().unwrap().0, (s.session.edits, 0), "an edit rebuilds the rows");
        s.pn_nav(1).unwrap();
        assert_eq!(s.pn.nav_cache.as_ref().unwrap().0, (s.session.edits, 1));
    }

    /// A wire named SIG leaving R1's pin 1 to the left: the pin's place and the wire's id.
    fn labelled_wire(s: &mut Shell) -> (i64, i64, u64) {
        let pins = s.session.run("inspect.pins", json!({"designator": "R1"})).unwrap();
        let p = pins["pins"].as_array().unwrap().iter().find(|p| p["pin"] == "1").unwrap()["at"].clone();
        let (x, y) = (p["x"].as_i64().unwrap(), p["y"].as_i64().unwrap());
        s.session.run("sch.place.wire", json!({"sheet": 0, "points": [[x, y], [x - 25400 * 500, y]]})).unwrap();
        s.session.run("sch.place.net_label", json!({"sheet": 0, "at": [x - 25400 * 200, y], "text": "SIG"})).unwrap();
        (x, y, s.session.project.sheets[0].items.iter().find(|i| matches!(i.kind, sch::Kind::Wire { .. })).unwrap().id.0)
    }

    #[test]
    fn mask_and_interactive_navigation_light_the_objects() {
        let mut s = shell();
        let wire = labelled_wire(&mut s).2;
        s.nav_do(Target::Items(0, vec![wire]), How { select: false, zoom: true, mask: true });
        assert_eq!(s.pn.sch_mask, Some((0, vec![wire])));
        s.dispatch("edit.clear_filter");
        assert_eq!(s.pn.sch_mask, None);
        s.pn.nav_interactive = true;
        s.pn_select(vec![Sel::Sheet { sheet: 0, id: wire }]);
        s.pn_net(0, wire).unwrap();
        let lit = s.nav_lit(0);
        assert!(lit.len() >= 2 && lit.contains(&wire), "the wire and its label: {lit:?}");
        s.pn_select(vec![]);
        assert!(s.nav_lit(0).is_empty(), "nothing picked, nothing lit");
    }

    #[test]
    fn the_picked_net_is_looked_up_once_per_edit() {
        let mut s = shell();
        let (x, y, id) = labelled_wire(&mut s);
        let first = s.pn_net(0, id);
        assert!(first.is_ok(), "{first:?}");
        assert_eq!(s.pn.net_cache.as_ref().unwrap().0, (s.session.edits, 0, id));
        s.session.run("sch.place.wire", json!({"sheet": 0, "points": [[x - 25400 * 500, y], [x - 25400 * 900, y]]})).unwrap();
        s.pn_net(0, id).ok();
        assert_eq!(s.pn.net_cache.as_ref().unwrap().0, (s.session.edits, 0, id), "an edit looks the net up again");
    }

    /// The texts of a frame of the panel, 300 wide and `high`, with their places.
    fn frame(s: &mut Shell, ctx: &egui::Context, high: f32, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
        let screen_rect = Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), vec2(300.0, high)));
        let mut out = ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| s.pn_navigator(ui));
        out.textures_delta.clear();
        crate::shell::popout::fake::text(&out.shapes)
    }

    fn click(s: &mut Shell, ctx: &egui::Context, pos: egui::Pos2) {
        frame(s, ctx, 900.0, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(s, ctx, 900.0, vec![egui::Event::PointerButton { pos, pressed, button: egui::PointerButton::Primary, modifiers: Default::default() }]);
        }
    }

    #[test]
    fn the_panel_lists_the_open_sheet_and_searches_them_all() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.session.run("sch.sheet.add", json!({"name": "Second"})).unwrap();
        for (sheet, designator) in [(0, "R1"), (0, "R2"), (1, "R7")] {
            s.session.run("sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": ["1000mil", (format!("{}mil", 1000 * (1 + sheet) + if designator == "R2" { 2000 } else { 0 }))], "designator": designator})).unwrap();
        }
        s.rebuild_docs();
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Schematic && d.index == 0).unwrap();
        let ctx = egui::Context::default();
        frame(&mut s, &ctx, 900.0, vec![]);
        let at = |shown: &[(String, egui::Rect)], t: &str| shown.iter().find(|x| x.0 == t).map(|x| x.1);
        let shown = frame(&mut s, &ctx, 900.0, vec![]);
        assert!(at(&shown, "R1").is_some() && at(&shown, "R7").is_none(), "{shown:?}");
        // Its arrow opens a part, and a click on the part selects it.
        let r1 = at(&shown, "R1").unwrap();
        click(&mut s, &ctx, egui::pos2(6.0, r1.center().y));
        assert!(s.session.selection.is_empty());
        assert!(at(&frame(&mut s, &ctx, 900.0, vec![]), "(no net)").is_some(), "its pins");
        click(&mut s, &ctx, r1.center());
        assert_eq!(s.session.selection.len(), 1);
        s.pn.nav.search = "r7".into();
        let shown = frame(&mut s, &ctx, 900.0, vec![]);
        assert!(at(&shown, "R7").is_some() && at(&shown, "R1").is_none());
        s.pn.nav.search.clear();
        s.pn.nav_view = FLAT;
        let shown = frame(&mut s, &ctx, 900.0, vec![]);
        assert!(at(&shown, "R7").is_some() && at(&shown, "R1").is_some());
    }

    #[test]
    fn a_big_board_draws_and_makes_only_what_is_in_view() {
        let mut s = shell();
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).unwrap();
        s.session.project.boards[0].nets = (0..5000).map(|i| pcb::Net { name: format!("NET_{i}") }).collect();
        let ctx = egui::Context::default();
        frame(&mut s, &ctx, 600.0, vec![]);
        let kept = Rc::as_ptr(s.pn.nav.lines.now().unwrap());
        let shown = frame(&mut s, &ctx, 600.0, vec![]).iter().filter(|t| t.0.starts_with("NET_")).count();
        assert!((5..40).contains(&shown), "{shown}");
        assert_eq!(Rc::as_ptr(s.pn.nav.lines.now().unwrap()), kept, "the same rows as the frame before");
    }

    #[test]
    fn a_long_section_leaves_the_others_in_view() {
        assert_eq!(share([2, 3, 4], 400.0), [40.0, 60.0, 80.0]);
        assert_eq!(share([2, 1500, 1300], 400.0), [40.0, 180.0, 180.0]);
        assert_eq!(share([37, 1500, 3], 360.0), [150.0, 150.0, 60.0]);
        let mut s = shell();
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).unwrap();
        let part = |i: u64| pcb::Component { part: String::new(), id: coppercraft_model::Id(9000 + i), origin: None, designator: format!("Z{i}"), placement: Default::default(), footprint: Default::default(), params: vec![], unique_id: String::new(), locked: false };
        s.session.project.boards[0].components = (0..500).map(|i| part(i).into()).collect();
        s.session.project.boards[0].nets = vec![pcb::Net { name: "VIN".into() }];
        let ctx = egui::Context::default();
        frame(&mut s, &ctx, 600.0, vec![]);
        let shown = frame(&mut s, &ctx, 600.0, vec![]);
        let bottom = |t: &str| shown.iter().find(|x| x.0 == t).unwrap_or_else(|| panic!("no {t} in {shown:?}")).1.bottom();
        assert!(bottom("Nets and buses") < bottom("VIN") && bottom("VIN") < bottom("When I click an item"), "{shown:?}");
        assert!(bottom("When I click an item") < 600.0 - crate::shell::panel_parts::soon_room(), "{shown:?}");
    }

    #[test]
    fn a_pin_is_found_by_its_name_and_a_folded_sheet_hides_its_own() {
        let pin = |number: &str, name: &str| Pin { number: number.into(), name: name.into(), net: Some("GND".into()) };
        let doc = |name: &str, depth| Doc { name: name.into(), path: name.into(), depth, ..Doc::default() };
        let nav = Nav {
            documents: vec![doc("Top", 0), doc("Power", 1), doc("Deep", 2), doc("Other", 0)],
            components: vec![Part { designator: "U1".into(), id: 4, pins: vec![pin("1", "VBUS"), pin("2", "GND")], ..Part::default() }],
            nets: vec![Net { name: "GND".into(), pins: vec!["U1.2".into()], ..Net::default() }],
        };
        let none = HashSet::new();
        assert_eq!(lines(&nav, 0, false, "vbus", &none).parts, [Line::Part(0), Line::Pin(0, 0)]);
        let found = lines(&nav, 0, false, "u1.2", &none);
        assert_eq!((found.parts, found.nets), (vec![Line::Part(0), Line::Pin(0, 1)], vec![Line::Net(0)]));
        assert_eq!(lines(&nav, 0, false, "gnd", &none).parts, [Line::Part(0), Line::Pin(0, 1)], "by the pin's own name");
        let shut = HashSet::from([Turned::Doc("Power".into()), Turned::Net("GND".into())]);
        let rows = lines(&nav, 0, false, "", &shut);
        assert_eq!((rows.docs, rows.nets), (vec![Line::Doc(0), Line::Doc(1), Line::Doc(3)], vec![Line::Net(0), Line::On(0, 0)]));
    }
}
