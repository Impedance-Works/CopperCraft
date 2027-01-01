//! The PCB panel: net classes, nets and what is on the picked net, or component classes, parts
//! and what the picked part is made of. Picking a row does what is ticked above the lists.

use super::tables::{kind_layer, kind_name, kind_size};
use super::{PcbMode, Shell, Ui, len_number, query, view};
use crate::shell::dialog::Kept;
use crate::shell::panel_parts::{CONTROL, Col, Table, button, chip, dim, empty, field, height_left, section};
use crate::shell::panel_rows::{Glyph, ROW, tool};
use crate::shell::prop_rows;
use crate::view::Owner;
use coppercraft_engine::Sel;
use coppercraft_model::geom::Coord;
use coppercraft_model::{designator_key, pcb};
use egui::{Rect, pos2, vec2};
use std::collections::HashSet;
use std::rc::Rc;

/// The most rows the classes and the primitives take, and the least the list between them gets.
const CLASSES: usize = 5;
const PRIMITIVES: usize = 6;
const LEAST: f32 = 6.0 * ROW;

/// A board net: its id, name, pad count and routed length (nm).
struct NetRow {
    id: pcb::NetId,
    name: String,
    pads: usize,
    length: f64,
}

/// A part of a net or of a component: the row it has, and what a click on it picks.
struct Primitive {
    sel: Sel,
    name: String,
    layer: String,
    size: Coord,
}

/// The net or the part whose primitives are listed.
#[derive(Clone, Copy, PartialEq)]
enum Of {
    Net(pcb::NetId),
    Part(u64),
}

/// The rows of the middle list: everything that could be there, and the class and search it is for.
type ShownKey = (u64, usize, PcbMode, Option<String>, String);

/// What the panel remembers. The lists are worked out again only when the design changes.
#[derive(Default)]
pub struct PcbPanel {
    /// The class that is picked; None is all of them.
    class: Option<String>,
    finding: bool,
    search: String,
    part: Option<u64>,
    nets: Kept<(u64, usize), Rc<Vec<NetRow>>>,
    shown: Kept<ShownKey, Rc<Vec<usize>>>,
    primitives: Kept<(u64, usize, Of), Rc<Vec<Primitive>>>,
}

impl PcbPanel {
    /// Drop the rows worked out from the design; what is picked stays.
    pub(super) fn forget(&mut self) {
        (self.nets, self.shown, self.primitives) = Default::default();
    }
}

/// The pads of parts and the board's own pads, each with its net and the part it is on.
fn pads(b: &pcb::Board) -> impl Iterator<Item = (Option<&pcb::Component>, &pcb::Item, &pcb::Pad, Option<pcb::NetId>)> {
    let parts = b.components.iter().flat_map(|c| c.footprint.items.iter().map(|i| (Some(&**c), i)));
    parts.chain(b.items.iter().map(|i| (None, &**i))).filter_map(|(c, i)| match &i.kind {
        pcb::Kind::Pad(p) => Some((c, i, p, p.net.or(i.net))),
        _ => None,
    })
}

fn net_rows(b: &pcb::Board) -> Vec<NetRow> {
    let mut rows: Vec<NetRow> = b.nets.iter().enumerate().map(|(i, n)| NetRow { id: pcb::NetId(i as u32), name: n.name.clone(), pads: 0, length: 0.0 }).collect();
    for (_, _, _, net) in pads(b) {
        if let Some(r) = net.and_then(|n| rows.get_mut(n.0 as usize)) {
            r.pads += 1;
        }
    }
    for i in &b.items {
        let Some(r) = i.net.and_then(|n| rows.get_mut(n.0 as usize)) else { continue };
        match &i.kind {
            pcb::Kind::Track { a, b, .. } => r.length += a.distance(*b),
            pcb::Kind::Arc { arc, .. } => r.length += arc.radius as f64 * arc.sweep.to_radians().abs(),
            _ => {}
        }
    }
    rows.sort_by_cached_key(|r| designator_key(&r.name));
    rows
}

fn filter_nets(b: &pcb::Board, nets: &[NetRow], class: &Option<String>, search: &str) -> Vec<usize> {
    let of: Option<HashSet<&str>> = b.classes.iter().find(|c| Some(&c.name) == class.as_ref()).map(|c| c.nets.iter().map(String::as_str).collect());
    (0..nets.len()).filter(|&i| of.as_ref().is_none_or(|c| c.contains(nets[i].name.as_str())) && super::project_find::holds(&nets[i].name, search)).collect()
}

fn filter_parts(b: &pcb::Board, class: &Option<String>, search: &str) -> Vec<usize> {
    let of: Option<HashSet<&str>> = b.component_classes.iter().find(|c| Some(&c.name) == class.as_ref()).map(|c| c.components.iter().map(String::as_str).collect());
    let holds = |s: &str| super::project_find::holds(s, search);
    let mut shown: Vec<usize> = (0..b.components.len()).filter(|&i| {
        let c = &b.components[i];
        of.as_ref().is_none_or(|o| o.contains(c.designator.as_str())) && (holds(&c.designator) || holds(&c.footprint.name))
    }).collect();
    shown.sort_by_cached_key(|&i| designator_key(&b.components[i].designator));
    shown
}

/// The routing of a net.
pub(super) fn net_items(b: &pcb::Board, board: usize, net: pcb::NetId) -> Vec<Sel> {
    b.items.iter().filter(|i| i.net == Some(net)).map(|i| Sel::Board { board, id: i.id.0 }).collect()
}

/// The routing of a net and the pads of parts on it.
pub(super) fn net_owners(b: &pcb::Board, net: pcb::NetId) -> HashSet<Owner> {
    let routing = b.items.iter().filter(|i| i.net == Some(net)).map(|i| (i.id.0, 0));
    routing.chain(pads(b).filter(|p| p.3 == Some(net)).filter_map(|(c, i, ..)| Some((c?.id.0, i.id.0)))).collect()
}

fn primitives(b: &pcb::Board, board: usize, of: Of) -> Vec<Primitive> {
    let copper = b.stack.copper_count();
    let row = |sel, name: String, k: &pcb::Kind| {
        let layer = kind_layer(k).map_or_else(|| "Multi-Layer".into(), |l| view::layer_name(l, copper));
        Primitive { sel, name, layer, size: kind_size(k) }
    };
    let on_part = |c: &pcb::Component, i: &pcb::Item, name| row(Sel::Part { board, id: c.id.0, item: i.id.0 }, name, &view::placed_kind(c, &i.kind, b.flip(), false));
    match of {
        Of::Net(net) => {
            let mut out: Vec<Primitive> = pads(b).filter(|p| p.3 == Some(net)).filter_map(|(c, i, p, _)| Some((c?, i, p))).map(|(c, i, p)| on_part(c, i, format!("Pad {}.{}", c.designator, p.name))).collect();
            out.sort_by_cached_key(|p| designator_key(&p.name));
            out.extend(b.items.iter().filter(|i| i.net == Some(net)).map(|i| row(Sel::Board { board, id: i.id.0 }, kind_name(&i.kind).into(), &i.kind)));
            out
        }
        Of::Part(id) => b.components.iter().filter(|c| c.id.0 == id).flat_map(|c| c.footprint.items.iter().map(move |i| (c, i))).map(|(c, i)| on_part(c, i, match &i.kind {
            pcb::Kind::Pad(p) => format!("Pad {}", p.name),
            k => kind_name(k).into(),
        })).collect(),
    }
}

/// How high a table of up to `most` of `rows` rows is.
fn high(rows: usize, most: usize) -> f32 {
    (rows.clamp(1, most) + 1) as f32 * ROW
}

/// What picking a row does, as chips.
pub(super) fn pick_chips(ui: &mut Ui, picks: &mut query::Picks) {
    ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
    for (on, name, tip) in [
        (&mut picks.select, "Select", "Picking a row selects it on the board"),
        (&mut picks.zoom, "Zoom", "Picking a row zooms to it"),
        (&mut picks.clear, "Clear existing", "Let go of what was picked before; off adds to it"),
    ] {
        if chip(ui, name, None, tip, *on) {
            *on = !*on;
        }
    }
}

impl Shell {
    pub(super) fn pn_pcb(&mut self, ui: &mut Ui) {
        let Some(bi) = self.board_index() else {
            return empty(ui, "", "Open a PCB document to list its nets and parts.", |_| {});
        };
        self.pcb_choices(ui);
        let Some(b) = self.session.project.boards.get(bi) else { return };
        let mode = self.pn.pcb_mode;
        let nets = mode == PcbMode::Nets;
        let classes: Vec<(&str, usize)> = if nets { b.classes.iter().map(|c| (c.name.as_str(), c.nets.len())).collect() } else { b.component_classes.iter().map(|c| (c.name.as_str(), c.components.len())).collect() };
        let (kind, everything, all) = if nets { ("Net Classes", "All Nets", b.nets.len()) } else { ("Component Classes", "All Components", b.components.len()) };
        let p = &mut self.pn.pcb;
        p.class.take_if(|c| !classes.iter().any(|x| x.0 == c));
        let now = p.class.as_ref().and_then(|c| classes.iter().position(|x| x.0 == c)).map_or(0, |i| i + 1);
        section(ui, kind, Some(classes.len() + 1), None);
        let col = |title, width, right| Col { title, width, right };
        let cols = [col("Name", 0.0, false), col(if nets { "Nets" } else { "Parts" }, 48.0, true)];
        let cell = |row: usize, c: usize| {
            let (name, n) = if row == 0 { (everything, all) } else { classes[row - 1] };
            if c == 0 { name.into() } else { n.to_string() }
        };
        let done = Table { id: "pcb_classes", cols: &cols, rows: classes.len() + 1, tip: "List only what is in this class", selected: |i| i == now, cell }.show_in(ui, high(classes.len() + 1, CLASSES), None);
        if let Some((i, _)) = done.picked {
            p.class = i.checked_sub(1).map(|i| classes[i].0.to_string());
        }
        ui.add_space(6.0);

        let edits = self.session.edits;
        let of = match mode {
            PcbMode::Nets => self.net_hl.filter(|h| h.0 == bi).map(|h| Of::Net(h.1)),
            PcbMode::Components => p.part.map(Of::Part),
        };
        // The part may have been deleted.
        let of = of.and_then(|of| Some((of, match of {
            Of::Net(n) => b.net_name(n)?,
            Of::Part(id) => b.components.iter().find(|c| c.id.0 == id)?.designator.as_str(),
        })));
        let inside = of.map(|(of, name)| (name.to_string(), p.primitives.get((edits, bi, of), || Rc::new(primitives(b, bi, of))).clone()));
        let below = inside.as_ref().map_or(0.0, |(_, rows)| high(rows.len(), PRIMITIVES) + CONTROL + 18.0);
        if nets { self.pcb_nets(ui, bi, below) } else { self.pcb_parts(ui, bi, below) }

        let Some((name, rows)) = inside else { return };
        ui.add_space(6.0);
        section(ui, &format!("Primitives in {name}"), Some(rows.len()), None);
        let (size, mm) = (self.titled("Size"), self.units_mm);
        let cols = [col("Kind", 92.0, false), col("Layer", 0.0, false), col(&size, 76.0, true)];
        let cell = |i: usize, c: usize| match c {
            0 => rows[i].name.clone(),
            1 => rows[i].layer.clone(),
            _ if rows[i].size == 0 => String::new(),
            _ => len_number(rows[i].size, mm),
        };
        let done = Table { id: "pcb_primitives", cols: &cols, rows: rows.len(), tip: "Select and zoom to it", selected: |i: usize| self.session.selection.contains(&rows[i].sel), cell }.show_in(ui, high(rows.len(), PRIMITIVES), None);
        if let Some(sel) = done.picked.map(|(i, _)| rows[i].sel) {
            self.pcb_go(bi, vec![sel], &query::owner(&sel).into_iter().collect());
        }
    }

    /// A column of lengths' title, with the unit.
    pub(super) fn titled(&self, name: &str) -> String {
        format!("{name}, {}", if self.units_mm { "mm" } else { "mil" })
    }

    /// What is listed, and what picking a row does.
    fn pcb_choices(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let names = [(PcbMode::Nets, "Nets"), (PcbMode::Components, "Components")];
            let now = names.iter().find(|n| n.0 == self.pn.pcb_mode).map_or("", |n| n.1);
            let width = (ui.available_width() - 60.0).max(80.0);
            prop_rows::dropdown_in(ui, vec2(width, CONTROL), now, |ui| {
                for (mode, name) in names {
                    if ui.selectable_label(self.pn.pcb_mode == mode, name).clicked() && self.pn.pcb_mode != mode {
                        self.pn.pcb_mode = mode;
                        (self.pn.pcb.class, self.pn.pcb.search) = (None, String::new());
                    }
                }
            });
            if button(ui, "Clear", "Clear the selection and what is lit up (Shift+C)").clicked() {
                self.pn.pcb.part = None;
                self.dispatch("edit.clear_filter");
            }
        });
        let picks = &mut self.pn.picks.0[query::BOARD];
        ui.horizontal_wrapped(|ui| pick_chips(ui, picks));
        field(ui, "Others", "How everything that was not picked is drawn", |ui, width| picks.others.choose(ui, width));
        ui.add_space(4.0);
    }

    /// The heading of the middle list, with the button that puts the cursor in its search box, and the box.
    fn pcb_find(&mut self, ui: &mut Ui, name: &str, count: usize) {
        let top = ui.cursor().top();
        section(ui, name, Some(count), None);
        let at = Rect::from_min_size(pos2(ui.max_rect().right() - 27.0, top + 1.0), vec2(23.0, 22.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(at));
        let p = &mut self.pn.pcb;
        if tool(&mut child, Glyph::Search, "Search", "Search this list", true).clicked() {
            p.finding = true;
        }
        let r = prop_rows::entry(ui, vec2(ui.available_width(), CONTROL), &mut p.search, "Search this list", false);
        if std::mem::take(&mut p.finding) {
            r.request_focus();
        }
    }

    fn pcb_nets(&mut self, ui: &mut Ui, bi: usize, below: f32) {
        let Some(b) = self.session.project.boards.get(bi) else { return };
        let edits = self.session.edits;
        let p = &mut self.pn.pcb;
        let nets = p.nets.get((edits, bi), || Rc::new(net_rows(b))).clone();
        let (class, search) = (p.class.clone(), p.search.trim().to_lowercase());
        let shown = p.shown.get((edits, bi, PcbMode::Nets, class.clone(), search.clone()), || Rc::new(filter_nets(b, &nets, &class, &search))).clone();
        self.pcb_find(ui, "Nets", shown.len());
        let want = self.pn.pcb.search.trim().to_lowercase();
        let shown = if want == search {
            shown
        } else {
            let Some(b) = self.session.project.boards.get(bi) else { return };
            let p = &mut self.pn.pcb;
            let class = p.class.clone();
            p.shown.get((edits, bi, PcbMode::Nets, class.clone(), want.clone()), || Rc::new(filter_nets(b, &nets, &class, &want))).clone()
        };
        let (routed, mm) = (self.titled("Routed"), self.units_mm);
        let cols = [Col { title: "Name", width: 0.0, right: false }, Col { title: "Pads", width: 40.0, right: true }, Col { title: &routed, width: 76.0, right: true }];
        let cell = |i: usize, c: usize| {
            let n = &nets[shown[i]];
            match c {
                0 => n.name.clone(),
                1 => n.pads.to_string(),
                _ => len_number(n.length as Coord, mm),
            }
        };
        let hl = self.net_hl;
        let done = Table { id: "pcb_nets", cols: &cols, rows: shown.len(), tip: "Highlight this net", selected: |i: usize| hl == Some((bi, nets[shown[i]].id)), cell }.show_in(ui, (height_left(ui, 0.0) - below).max(LEAST), None);
        if shown.is_empty() {
            dim(ui, if nets.is_empty() { "No nets yet: update the PCB from the schematic." } else { "No nets match" });
        }
        if let Some((i, _)) = done.picked {
            self.pcb_pick_net(bi, nets[shown[i]].id);
        }
    }

    fn pcb_parts(&mut self, ui: &mut Ui, bi: usize, below: f32) {
        let Some(b) = self.session.project.boards.get(bi) else { return };
        let edits = self.session.edits;
        let p = &mut self.pn.pcb;
        let (class, search) = (p.class.clone(), p.search.trim().to_lowercase());
        let shown = p.shown.get((edits, bi, PcbMode::Components, class.clone(), search.clone()), || Rc::new(filter_parts(b, &class, &search))).clone();
        self.pcb_find(ui, "Components", shown.len());
        let Some(b) = self.session.project.boards.get(bi) else { return };
        let want = self.pn.pcb.search.trim().to_lowercase();
        let shown = if want == search {
            shown
        } else {
            let p = &mut self.pn.pcb;
            let class = p.class.clone();
            p.shown.get((edits, bi, PcbMode::Components, class.clone(), want.clone()), || Rc::new(filter_parts(b, &class, &want))).clone()
        };
        let cols = [("Designator", 72.0), ("Footprint", 0.0), ("Layer", 84.0)].map(|(title, width)| Col { title, width, right: false });
        let cell = |i: usize, c: usize| {
            let part = &b.components[shown[i]];
            match c {
                0 => part.designator.clone(),
                1 => part.footprint.name.clone(),
                _ => if part.bottom() { "Bottom Layer" } else { "Top Layer" }.into(),
            }
        };
        let picked = self.pn.pcb.part;
        let done = Table { id: "pcb_parts", cols: &cols, rows: shown.len(), tip: "Go to this part", selected: |i: usize| picked == Some(b.components[shown[i]].id.0), cell }.show_in(ui, (height_left(ui, 0.0) - below).max(LEAST), None);
        if shown.is_empty() {
            dim(ui, if b.components.is_empty() { "No parts yet: update the PCB from the schematic." } else { "No parts match" });
        }
        if let Some(id) = done.picked.map(|(i, _)| b.components[shown[i]].id.0) {
            self.pn.pcb.part = Some(id);
            if self.pn.picks.0[query::BOARD].clear {
                self.set_net_hl(None);
            }
            let ids = HashSet::from([(id, 0)]);
            self.pn_light(bi, ids.clone());
            self.pcb_go(bi, vec![Sel::Board { board: bi, id }], &ids);
        }
    }

    /// Highlight a net and go to it. Without Clear existing, what was picked before stays lit.
    pub(super) fn pcb_pick_net(&mut self, bi: usize, net: pcb::NetId) {
        let Some(b) = self.session.project.boards.get(bi) else { return };
        let (items, ids) = (net_items(b, bi, net), net_owners(b, net));
        if self.pn.picks.0[query::BOARD].clear {
            self.pn.lit = None;
        } else if let Some((_, old)) = self.net_hl.filter(|h| h.0 == bi && h.1 != net) {
            let old = net_owners(b, old);
            self.pn_light(bi, old);
        }
        self.net_hl = Some((bi, net));
        self.pcb_go(bi, items, &ids);
    }

    /// Select `items` and zoom to `ids`, as ticked.
    pub(super) fn pcb_go(&mut self, bi: usize, items: Vec<Sel>, ids: &HashSet<Owner>) {
        let picks = self.pn.picks.0[query::BOARD];
        if picks.select {
            self.pn_pick(items, picks.clear);
        }
        if picks.zoom && let Some(r) = self.session.project.boards.get(bi).and_then(|b| view::owners_box(b, ids)) {
            self.pn_zoom_to(r);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::DocKind;
    use crate::shell::popout::fake;

    fn shell() -> Shell {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.session = crate::shell::new_project::session_from(&crate::shell::new_project::script(include_str!("../../../../../examples/led-board/design.json"))).unwrap();
        s.rebuild_docs();
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).unwrap();
        s
    }

    fn texts(s: &mut Shell, ctx: &egui::Context) -> Vec<String> {
        let screen_rect = Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 900.0)));
        let mut out = ctx.run_ui(egui::RawInput { screen_rect, ..Default::default() }, |ui| s.pn_pcb(ui));
        out.textures_delta.clear();
        fake::text(&out.shapes).into_iter().map(|t| t.0).collect()
    }

    #[test]
    fn picking_nets_lights_them_and_adds_without_clear_existing() {
        let mut s = shell();
        let b = s.session.project.boards[0].clone();
        let (vin, gnd) = (b.net("VIN").unwrap(), b.net("GND").unwrap());
        s.pcb_pick_net(0, vin);
        assert!(s.net_hl == Some((0, vin)) && s.pn.lit.is_none());
        let first = s.session.selection.clone();
        assert_eq!(first, net_items(&b, 0, vin));
        s.pn.picks.0[query::BOARD].clear = false;
        s.pcb_pick_net(0, gnd);
        assert_eq!(s.net_hl, Some((0, gnd)));
        assert_eq!(s.pn.lit.as_ref().unwrap().1, net_owners(&b, vin), "the first net stays lit");
        assert_eq!(s.session.selection.len(), first.len() + net_items(&b, 0, gnd).len());
        s.pn.picks.0[query::BOARD].clear = true;
        s.pn.picks.0[query::BOARD].select = false;
        let before = s.session.selection.clone();
        s.pcb_pick_net(0, vin);
        assert!(s.pn.lit.is_none() && s.session.selection == before, "Select is off");
    }

    #[test]
    fn a_class_and_a_search_narrow_the_nets_and_a_picked_net_lists_its_primitives() {
        let mut s = shell();
        s.session.run("pcb.class.set", serde_json::json!({"board": 0, "name": "Power", "nets": ["VIN", "GND"]})).unwrap();
        let ctx = egui::Context::default();
        texts(&mut s, &ctx);
        let all = texts(&mut s, &ctx);
        let has = |t: &[String], x: &str| t.iter().any(|t| t == x);
        assert!(has(&all, "All Nets") && has(&all, "Power") && has(&all, "VIN"), "{all:?}");
        assert!(!all.iter().any(|t| t.starts_with("Primitives in")));
        s.pn.pcb.class = Some("Power".into());
        texts(&mut s, &ctx);
        assert_eq!(s.pn.pcb.shown.now().unwrap().len(), 2);
        s.pn.pcb.search = "vin".into();
        texts(&mut s, &ctx);
        assert_eq!(s.pn.pcb.shown.now().unwrap().len(), 1);
        let vin = s.session.project.boards[0].net("VIN").unwrap();
        s.pcb_pick_net(0, vin);
        texts(&mut s, &ctx);
        let shown = texts(&mut s, &ctx);
        assert!(has(&shown, "Primitives in VIN") && shown.iter().any(|t| t.starts_with("Pad ")), "{shown:?}");
        // Idle frames keep every list.
        let kept = |s: &Shell| (Rc::as_ptr(s.pn.pcb.nets.now().unwrap()), Rc::as_ptr(s.pn.pcb.primitives.now().unwrap()));
        let before = kept(&s);
        texts(&mut s, &ctx);
        assert_eq!(kept(&s), before);
    }

    #[test]
    fn the_search_box_is_above_the_nets_and_filters_them_ignoring_case() {
        let mut s = shell();
        let ctx = egui::Context::default();
        let shown = texts(&mut s, &ctx);
        assert!(shown.iter().any(|t| t == "Search this list"), "the search box is shown: {shown:?}");
        assert!(shown.iter().any(|t| t == "VIN") && shown.iter().any(|t| t == "GND"), "{shown:?}");
        s.pn.pcb.search = "vIn".into();
        let shown = texts(&mut s, &ctx);
        assert_eq!(s.pn.pcb.shown.now().unwrap().len(), 1);
        assert!(shown.iter().any(|t| t == "VIN") && !shown.iter().any(|t| t == "GND"), "{shown:?}");
        s.pn.pcb.search = "nothing here".into();
        let shown = texts(&mut s, &ctx);
        assert!(shown.iter().any(|t| t == "No nets match"), "{shown:?}");
        assert!(!shown.iter().any(|t| t == "VIN" || t == "GND"), "{shown:?}");
        assert_eq!(shown.iter().filter(|t| t.as_str() == "No nets match").count(), 1);
    }

    #[test]
    fn a_chosen_net_stays_chosen_while_the_search_changes() {
        let mut s = shell();
        let vin = s.session.project.boards[0].net("VIN").unwrap();
        s.pcb_pick_net(0, vin);
        let ctx = egui::Context::default();
        s.pn.pcb.search = "gnd".into();
        let shown = texts(&mut s, &ctx);
        assert_eq!(s.net_hl, Some((0, vin)));
        assert!(shown.iter().any(|t| t == "GND") && !shown.iter().any(|t| t == "VIN"), "{shown:?}");
        assert!(shown.iter().any(|t| t == "Primitives in VIN"), "{shown:?}");
        s.pn.pcb.search = "vin".into();
        let shown = texts(&mut s, &ctx);
        assert_eq!(s.net_hl, Some((0, vin)));
        assert!(shown.iter().any(|t| t == "VIN") && shown.iter().any(|t| t == "Primitives in VIN"), "{shown:?}");
    }

    #[test]
    fn a_big_net_list_draws_only_the_rows_in_view_and_keeps_the_filter() {
        let mut s = shell();
        s.session.project.boards[0].nets = (0..5000).map(|i| pcb::Net { name: format!("NET_{i}") }).collect();
        let ctx = egui::Context::default();
        texts(&mut s, &ctx);
        let kept = Rc::as_ptr(s.pn.pcb.shown.now().unwrap());
        let rows = texts(&mut s, &ctx).iter().filter(|t| t.starts_with("NET_")).count();
        assert!((5..50).contains(&rows), "{rows} rows");
        assert_eq!(Rc::as_ptr(s.pn.pcb.shown.now().unwrap()), kept, "the same rows as the frame before");
        s.pn.pcb.search = "NET_499".into();
        let shown = texts(&mut s, &ctx);
        assert_eq!(s.pn.pcb.shown.now().unwrap().len(), 11);
        assert!(!shown.iter().any(|t| t == "NET_1"), "{shown:?}");
    }
}
