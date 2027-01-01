//! The Components panel: search the libraries, look at a part's symbol and footprint, and place it
//! by its button, a double-click or a drag onto the sheet.

use super::libfilter::{asks, folders, repeats_mpn};
use super::library::{PartDrag, default_value, fit, footprint_extent, passive, symbol_extent};
use super::project::trust_badge;
use crate::shell::dialog::Kept;
use crate::shell::eco::view::bold;
use crate::shell::panel_rows::{self, Glyph, NOTE, Row, TEXT, line_text};
use crate::shell::part_rows::{self, Drawing, PartRow};
use crate::shell::{Shell, panel_parts, prop_rows as rows, tools::Tool};
use crate::view;
use coppercraft_engine::Session;
use coppercraft_model::geom::{Placement, Rect as GRect};
use coppercraft_model::sch;
use coppercraft_parts::{Filter, Part, Trust};
use egui::{Align, Align2, Color32, FontId, Id, Rect, Response, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use solidcraft_theme::Tokens;
use std::collections::HashSet;
use std::rc::Rc;

/// The height of a folder's line in the list.
pub(super) const FOLDER: f32 = 28.0;

/// The library as the panel last read it: how many parts it has, the project's and the added
/// libraries' among them, the changes to it ([`Panel::changed`]) and the project that is open.
pub(super) type Seen = ([usize; 3], u64, u64);

#[derive(PartialEq)]
struct ListKey {
    search: String,
    filter: Filter,
    scope: String,
    tree: bool,
    folded: u64,
    library: Seen,
}

#[derive(Debug, PartialEq)]
pub(super) enum Line {
    Folder { name: String, count: usize, open: bool },
    /// A generic part, by its name in the table.
    Generic(String),
    /// A part, by its place in the library.
    Part(usize),
}

/// What the list shows, each line with where it starts.
#[derive(Default)]
pub(super) struct Listing {
    pub(super) total: usize,
    pub(super) generics: usize,
    pub(super) lines: Vec<(f32, Line)>,
    pub(super) high: f32,
    pub(super) first: Option<String>,
    pub(super) first_generic: Option<String>,
    /// The picked part was among them when the list was made.
    pub(super) picked: bool,
    /// The picked generic was among them when the list was made.
    pub(super) generic_picked: bool,
    /// How many matching single parts are in each folder, for the count line.
    pub(super) part_groups: Vec<(String, usize)>,
}

/// The picked part, with what drawing it needs.
pub(super) struct Picked {
    pub(super) part: Part,
    pub(super) symbol: GRect,
    pub(super) land: Option<(GRect, view::BoardGhost)>,
    pub(super) source: String,
    pub(super) repeats: bool,
}

/// A place the picked part is used: its sheet, its id there and what to call both.
struct Use {
    sheet: usize,
    id: u64,
    designator: String,
    on: String,
}

/// What the panel worked out, and which of its folds are open.
#[derive(Default)]
pub(in crate::shell) struct Panel {
    /// Goes up when a part may have changed without a change in how many there are.
    pub(super) changed: u64,
    /// Goes up when a folder of the list is folded.
    folded: u64,
    list: Kept<ListKey, Listing>,
    repeats: Kept<Seen, HashSet<String>>,
    picked: Kept<(String, Seen), Option<Rc<Picked>>>,
    used: Kept<(String, (u64, u64), u64), Vec<Use>>,
    filters: bool,
    pub(super) details: bool,
    places: bool,
    /// The value typed for the picked part, with its id.
    typed: (String, String),
}

/// What was clicked, done once the panel is drawn.
pub(super) enum Do {
    Place(String),
    Edit(String),
    Footprint(String),
    Similar(String),
    Command(&'static str),
    Suppliers,
    Go(usize, u64),
    Open(String),
}

pub(super) fn trust(part: &Part) -> (&'static str, Color32, &'static str) {
    trust_badge(Some(part.trust().label()))
}

/// What kind of part it is, in a word.
fn kind(part: &Part) -> &'static str {
    let led = part.prefix == "LED" || (part.category() == "Diode" && part.id.get(..3).is_some_and(|s| s.eq_ignore_ascii_case("led")));
    if led { "LED" } else { coppercraft_parts::generics::transistor_kind(part).unwrap_or_else(|| part.category()) }
}

/// A footprint's package without the details: 0402 of R_0402_1005Metric, SOIC-8 of SOIC-8_3.9x4.9mm.
fn package(footprint: &str) -> &str {
    let mut words = footprint.split('_');
    let first = words.next().unwrap_or("");
    let letters = !first.is_empty() && first.chars().all(|c| c.is_ascii_alphabetic());
    words.next().filter(|w| letters && w.starts_with(|c: char| c.is_ascii_digit())).unwrap_or(first)
}

/// The library a part is from.
pub(super) fn source<'a>(s: &'a Session, mine: &HashSet<&str>, id: &str) -> &'a str {
    if mine.contains(id) { "Project" } else { s.pinned.get(id).map_or("Built-in", |(l, _)| l.as_str()) }
}

pub(super) fn mine(s: &Session) -> HashSet<&str> {
    s.project_parts.iter().map(String::as_str).collect()
}

fn places(n: usize) -> String {
    match n {
        0 => "Nowhere".into(),
        1 => "1 place".into(),
        n => format!("{n} places"),
    }
}

/// The parts `key` asks for. `shut` are the folded folders.
fn listing(s: &Session, key: &ListKey, shut: &HashSet<String>, pick: Option<&str>, gpick: Option<&str>) -> Listing {
    if key.scope == super::generics::SCOPE {
        return super::generics::listing(s, &key.search, &key.filter, shut, pick, gpick);
    }
    let (mine, parts) = (mine(s), &s.library.parts);
    let mut found = s.library.hits_filtered(&key.search, &key.filter);
    if !key.scope.is_empty() {
        found.retain(|&i| source(s, &mine, &parts[i].id) == key.scope);
    }
    let mut out = Listing { total: found.len(), first: found.first().map(|&i| parts[i].id.clone()), picked: found.iter().any(|&i| Some(parts[i].id.as_str()) == pick), ..Default::default() };
    let mut add = |line: Line| {
        let high = if matches!(line, Line::Part(_)) { part_rows::HIGH } else { FOLDER };
        out.lines.push((out.high, line));
        out.high += high;
    };
    if !key.tree {
        found.into_iter().for_each(|i| add(Line::Part(i)));
        return out;
    }
    for (name, inside) in folders(found, |&i| format!("{} / {}", source(s, &mine, &parts[i].id), parts[i].category())) {
        let open = !shut.contains(&name);
        add(Line::Folder { name, count: inside.len(), open });
        inside.into_iter().filter(|_| open).for_each(|i| add(Line::Part(i)));
    }
    out
}

fn folder(ui: &mut Ui, name: &str, count: usize, open: bool) -> Response {
    let t = Tokens::get();
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), FOLDER), Sense::hover());
    let resp = ui.interact(r, Id::unique(("component folder", name)), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::DisclosureTriangle, true, open, name));
    if resp.hovered() || resp.has_focus() {
        ui.painter().rect_filled(r, 6.0, t.hover);
    }
    rows::chevron(ui, pos2(r.left() + 17.0, r.center().y), open, t.text_dim);
    let from = |x: f32| Rect::from_min_max(pos2(x, r.top()), pos2(r.right() - 10.0, r.bottom()));
    let end = r.left() + 32.0 + line_text(ui, from(r.left() + 32.0), Align::Min, name, bold(ui, TEXT), t.text);
    line_text(ui, from(end + 8.0), Align::Min, &count.to_string(), FontId::proportional(NOTE), t.text_dim);
    resp
}

/// A box with a picture in it and what it is under it. Double-click edits it.
pub(super) fn picture(ui: &mut Ui, wide: f32, fill: Color32, caption: &str, tip: &str, draw: impl FnOnce(&egui::Painter, Rect)) -> bool {
    let t = Tokens::get();
    let (r, resp) = ui.allocate_exact_size(vec2(wide, 107.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, caption));
    let at = Rect::from_min_size(r.min, vec2(wide, 86.0));
    let edge = if resp.hovered() || resp.has_focus() { t.accent } else { t.control_border };
    ui.painter().rect(at, 6.0, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
    draw(&ui.painter_at(at.shrink(1.0)), at.shrink(8.0));
    let galley = {
        let mut job = egui::text::LayoutJob::simple_singleline(caption.into(), FontId::proportional(NOTE), t.text_dim);
        job.wrap = egui::text::TextWrapping::truncate_at_width(wide);
        ui.painter().layout_job(job)
    };
    ui.painter().galley(pos2(r.center().x - galley.size().x / 2.0, r.bottom() - 17.0), galley, t.text_dim);
    resp.on_hover_text(tip).double_clicked()
}

/// A symbol in one colour, as it reads on the panel: its paper colours are for a sheet.
pub(super) fn symbol(p: &egui::Painter, r: Rect, of: &sch::Symbol, extent: GRect, ink: Color32) {
    let next = || p.ctx().graphics_mut(|g| g.entry(p.layer_id()).next_idx().0);
    let from = next();
    view::symbol_ghost(p, &fit(r, extent), of, &Placement::default(), false);
    let to = next();
    let paint = move |c: &mut Color32| {
        if c.a() > 0 {
            let light = u32::from(c.r()) + u32::from(c.g()) + u32::from(c.b()) > 540;
            *c = if light { Color32::TRANSPARENT } else { ink };
        }
    };
    p.ctx().graphics_mut(|g| {
        let list = g.entry(p.layer_id());
        (from..to).for_each(|i| list.mutate_shape(egui::layers::ShapeIdx(i), |s| egui::epaint::shape_transform::adjust_colors(&mut s.shape, paint)));
    });
}

impl Shell {
    pub(super) fn comps_seen(&self) -> Seen {
        let s = &self.session;
        ([s.library.parts.len(), s.project_parts.len(), s.pinned.len()], self.pn.comps.changed, s.project_replacement())
    }

    /// The Components panel.
    pub(in crate::shell) fn pn_components(&mut self, ui: &mut Ui) {
        let mut act = None;
        let mut enter = false;
        rows::body(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.add_space(4.0);
            self.comps_libraries(ui, &mut act);
            enter = self.comps_search(ui);
            if self.pn.comps.filters {
                self.pn_filters(ui);
            }
            ui.spacing_mut().item_spacing.y = 0.0;
            self.comps_list(ui, &mut act);
        });
        if enter && act.is_none() {
            let id = if self.pn.lib_scope == super::generics::SCOPE {
                self.pn.generic.picked.as_deref().and_then(coppercraft_parts::generics::by_name)
                    .and_then(|g| super::generics::chosen_id(&self.session, &self.pn.generic, g))
                    .or_else(|| self.pn.lib_pick.clone())
            } else {
                self.pn.lib_pick.clone()
            };
            if let Some(id) = id {
                act = Some(Do::Place(id));
            }
        }
        match act {
            Some(Do::Place(id)) => {
                ui.ctx().memory_mut(|m| m.stop_text_input());
                self.comps_place(id);
            }
            Some(Do::Edit(part)) => self.pe_open(serde_json::json!({ "part": part })),
            Some(Do::Footprint(id)) => self.lib_edit_footprint(&id),
            Some(Do::Similar(id)) => self.lib_find_similar(&id),
            Some(Do::Command(id)) => self.dispatch(id),
            Some(Do::Suppliers) => {
                self.pn.sup_query = self.opts.search.trim().to_string();
                self.show_panel("view.panel.manufacturer_part_search");
                let q = self.pn.sup_query.clone();
                self.supplier_start(ui.ctx(), &q);
            }
            Some(Do::Go(sheet, id)) => self.nav_go(sheet, vec![id], true, true),
            Some(Do::Open(url)) => ui.ctx().open_url(egui::OpenUrl::new_tab(url)),
            None => {}
        }
    }

    /// Start placing `id`, with the value typed for it here or filled from the search.
    fn comps_place(&mut self, id: String) {
        let search = self.opts.search.clone();
        super::generics::fill_search(&mut self.pn.generic, &search);
        let remembered = coppercraft_parts::generics::of_part(&id).and_then(|(g, _)| self.pn.generic.values.get(&g.name).cloned());
        let value = match remembered {
            Some(v) => Some(v),
            None if self.pn.comps.typed.0 == id => Some(self.pn.comps.typed.1.clone()),
            None => None,
        };
        if let Some(value) = value {
            if self.pn.place_value.0 != id {
                self.pn.place_des.clear();
            }
            self.pn.place_value = (id.clone(), value.clone());
            self.pn.comps.typed = (id.clone(), value);
        }
        self.pn_place(id);
    }

    /// Which library to list, and a button for a new part.
    fn comps_libraries(&mut self, ui: &mut Ui, act: &mut Option<Do>) {
        let (scope, pinned) = (&mut self.pn.lib_scope, &self.session.pinned);
        let mut manage = false;
        part_rows::beside(ui, |ui| {
            let plus = panel_rows::tool(ui, Glyph::Plus, "New part", "Make a part, or add a library", true);
            egui::Popup::menu(&plus).show(|ui| {
                for (name, id, tip) in [
                    ("Draw it", "app.new.library.schematic_library", "A new part: place pins and a body, then draw its footprint"),
                    ("From a pin table...", "design.make_part", "Paste the datasheet's pin table and pick a footprint"),
                    ("Import KiCad Library...", "app.import.kicad_library", "Symbols and footprints from KiCad files"),
                    ("Add Existing Library...", "app.library.add_existing", "A .cclib file on this computer"),
                ] {
                    if ui.button(name).on_hover_text(tip).clicked() {
                        *act = Some(Do::Command(id));
                    }
                }
            });
        }, |ui, wide| {
            let now = if scope.is_empty() { "All libraries".to_string() } else { scope.clone() };
            rows::dropdown(ui, wide, &now, |ui| {
                // Read only while the menu is open.
                let mut names: Vec<&str> = pinned.values().map(|(l, _)| l.as_str()).collect();
                names.sort_unstable();
                names.dedup();
                ui.selectable_value(scope, super::generics::SCOPE.to_string(), super::generics::SCOPE);
                ui.selectable_value(scope, String::new(), "All libraries");
                ["Built-in", "Project"].into_iter().chain(names).for_each(|n| drop(ui.selectable_value(scope, n.to_string(), n)));
                ui.separator();
                if ui.button("Add/Remove Library...").on_hover_text("Libraries on this computer and in git: add, update, commit and remove").clicked() {
                    manage = true;
                }
            });
        });
        if manage {
            *act = Some(Do::Command("sch.design.add_remove_library"));
        }
    }

    fn comps_search(&mut self, ui: &mut Ui) -> bool {
        let (n, open) = (asks(&self.pn.lib_filter), self.pn.comps.filters);
        let (search, focus) = (&mut self.opts.search, std::mem::take(&mut self.opts.search_focus));
        let mut enter = false;
        let toggled = part_rows::beside(ui, |ui| {
            let r = rows::button(ui, &if n == 0 { "Filter".to_string() } else { format!("Filter {n}") }, 14.0);
            if open || n > 0 {
                ui.painter().rect_stroke(r.rect, 6.0, Stroke::new(1.0, Tokens::get().accent), StrokeKind::Inside);
            }
            r.on_hover_text("Narrow the list by kind, package, status or a parameter").clicked()
        }, |ui, wide| {
            // Only P,P, Replace Part and a click on the tab put the keyboard here: the panel also
            // comes forward by itself, and shortcuts would then be typed into the search.
            let r = rows::entry(ui, vec2(wide, 34.0), search, "Search parts", false);
            if focus {
                r.request_focus();
            }
            enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        });
        self.pn.comps.filters ^= toggled;
        enter
    }

    /// Keep the picked generic's Value box and part in hand in step with a new search.
    fn generic_sync_value(&mut self) {
        let Some(g) = self.pn.generic.picked.as_deref().and_then(coppercraft_parts::generics::by_name) else { return };
        let Some(value) = self.pn.generic.values.get(&g.name).cloned() else { return };
        let Some(id) = super::generics::chosen_id(&self.session, &self.pn.generic, g) else { return };
        self.pn.comps.typed = (id.clone(), value.clone());
        if matches!(&self.tool, Tool::PlacePart { part, .. } if *part == id) {
            self.pn.place_value = (id, value);
        }
    }

    /// The list for the search and filters as they are. It is made again only when one of them or
    /// the library changes (there can be tens of thousands of parts).
    fn comps_relist(&mut self) {
        let library = self.comps_seen();
        let key = ListKey { search: self.opts.search.clone(), filter: self.pn.lib_filter.clone(), scope: self.pn.lib_scope.clone(), tree: self.pn.lib_tree, folded: self.pn.comps.folded, library };
        let generic_scope = key.scope == super::generics::SCOPE;
        let filled = generic_scope && super::generics::fill_search(&mut self.pn.generic, &key.search);
        let (session, shut, pick, gpick) = (&self.session, &self.pn.lib_closed, self.pn.lib_pick.as_deref(), self.pn.generic.picked.as_deref());
        let mut made = false;
        let list = self.pn.comps.list.get_with(key, |key| {
            made = true;
            listing(session, key, shut, pick, gpick)
        });
        if made {
            if generic_scope {
                if !list.generic_picked && !list.picked {
                    self.pn.generic.picked = list.first_generic.clone();
                    self.pn.lib_pick = if list.first_generic.is_some() { None } else { list.first.clone() };
                } else if list.generic_picked {
                    self.pn.lib_pick = None;
                }
            } else if !list.picked {
                self.pn.lib_pick = list.first.clone();
            }
        }
        if filled {
            self.generic_sync_value();
        }
    }

    fn comps_list(&mut self, ui: &mut Ui, act: &mut Option<Do>) {
        self.comps_relist();
        let library = self.comps_seen();
        self.pn.comps.repeats.get(library, || self.session.library.duplicate_mpns());
        let picked = self.comps_picked(library);
        let generic_scope = self.pn.lib_scope == super::generics::SCOPE;
        let generic_picked = self.pn.generic.picked.clone();
        // Drawn from here, so the rest of the shell can be read and changed beside it.
        let list = std::mem::take(&mut self.pn.comps.list);
        if let Some(found) = list.now() {
            let all = self.session.library.parts.len();
            let typed = !self.opts.search.trim().is_empty();
            let count = if generic_scope {
                super::generics::count(found, typed)
            } else if found.total == all {
                format!("{all} parts")
            } else {
                format!("{} of {all} parts", found.total)
            };
            let about = if generic_scope {
                // With parts of two sorts after the generics the count needs the whole line.
                match typed {
                    true if found.part_groups.iter().filter(|g| g.1 > 0).count() > 1 => "",
                    true => "Best match first",
                    false => "By kind",
                }
            } else if typed {
                ""
            } else if self.pn.lib_tree {
                "By library and kind"
            } else {
                "Project parts first"
            };
            let head = part_rows::head(ui, &count, about);
            if typed && !generic_scope && rows::fold_link_tip(ui, &head, "Search suppliers", "Look this text up in the LCSC catalogue. Only the text is sent.") {
                *act = Some(Do::Suppliers);
            }
            if found.lines.is_empty() {
                self.comps_none(ui);
            } else {
                let mut done = None;
                let open = part_rows::list_over(ui, "components", self, |s, ui| done = s.comps_rows(ui, found), |s, ui| {
                    let mut then = None;
                    if generic_scope && let Some(name) = &generic_picked {
                        s.comps_generic_details(ui, name, &mut then);
                    } else if let Some(p) = &picked {
                        s.comps_details(ui, p, &mut then);
                    }
                    then
                });
                match done {
                    Some(Clicked::Do(d)) => *act = Some(d),
                    Some(Clicked::Pick(id)) => {
                        self.pn.lib_pick = Some(id);
                        self.pn.generic.picked = None;
                    }
                    Some(Clicked::PickGeneric(name)) => {
                        self.pn.generic.picked = Some(name);
                        self.pn.lib_pick = None;
                    }
                    Some(Clicked::Fold(name)) => {
                        self.pn.comps.folded += 1;
                        if !self.pn.lib_closed.remove(&name) {
                            self.pn.lib_closed.insert(name);
                        }
                    }
                    None => {}
                }
                *act = open.or(act.take());
            }
        }
        self.pn.comps.list = list;
    }

    fn comps_none(&mut self, ui: &mut Ui) {
        panel_parts::empty(ui, "No part matches", "Try fewer words, or a value such as 10k.", |ui| {
            if (asks(&self.pn.lib_filter) > 0 || !self.pn.lib_scope.is_empty()) && rows::link(ui, "Search every library with no filter") {
                self.pn.lib_filter = Default::default();
                self.pn.lib_scope.clear();
            }
        });
    }

    fn comps_rows(&self, ui: &mut Ui, list: &Listing) -> Option<Clicked> {
        let placing = if let Tool::PlacePart { part, .. } = &self.tool { Some(part.clone()) } else { None };
        let repeats = self.pn.comps.repeats.now();
        let mut out = None;
        panel_parts::list_by(ui, list.lines.len(), |i| list.lines.get(i).map_or(list.high, |l| l.0), |ui, i| match &list.lines[i].1 {
            Line::Folder { name, count, open } => {
                if folder(ui, name, *count, *open).clicked() {
                    out = Some(Clicked::Fold(name.clone()));
                }
            }
            Line::Generic(name) => {
                let Some(g) = coppercraft_parts::generics::by_name(name) else { return };
                let held = placing.as_deref().and_then(coppercraft_parts::generics::of_part).is_some_and(|(of, _)| of.name == g.name);
                let on = self.pn.generic.picked.as_deref() == Some(name.as_str()) || held;
                let under = super::generics::row_under(&self.session, &self.pn.generic, g, &self.opts.search);
                let r = super::generics::row(ui, g, &under, on, Id::unique(("component generic", name.as_str())));
                let id = || super::generics::chosen_id(&self.session, &self.pn.generic, g);
                r.context_menu(|ui| {
                    for (name, what) in [("Place", Do::Place as fn(String) -> Do), ("Edit Part", Do::Edit), ("Edit Footprint", Do::Footprint), ("Find Similar", Do::Similar)] {
                        if ui.button(name).clicked() {
                            out = id().map(|id| Clicked::Do(what(id)));
                        }
                    }
                });
                if r.double_clicked() || r.drag_started() {
                    out = id().map(|id| Clicked::Do(Do::Place(id)));
                } else if r.clicked() || r.secondary_clicked() {
                    out = Some(Clicked::PickGeneric(name.clone()));
                }
                if r.drag_started() && let Some(chosen) = id() {
                    egui::DragAndDrop::set_payload(ui.ctx(), PartDrag(chosen));
                }
                if r.dragged() && let Some(at) = ui.ctx().pointer_latest_pos() {
                    let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("part_drag")));
                    p.text(at + vec2(12.0, 12.0), Align2::LEFT_TOP, format!("Place {}", g.name), FontId::proportional(12.0), Tokens::get().text);
                }
            }
            Line::Part(i) => {
                let Some(part) = self.session.library.parts.get(*i) else { return };
                let on = self.pn.lib_pick.as_deref() == Some(part.id.as_str()) || placing.as_deref() == Some(part.id.as_str());
                let r = self.comps_row(ui, part, on, repeats.is_some_and(|d| repeats_mpn(part, d)), Id::unique(("component row", *i)));
                let id = || part.id.clone();
                r.context_menu(|ui| {
                    for (name, what) in [("Place", Do::Place as fn(String) -> Do), ("Edit Part", Do::Edit), ("Edit Footprint", Do::Footprint), ("Find Similar", Do::Similar)] {
                        if ui.button(name).clicked() {
                            out = Some(Clicked::Do(what(id())));
                        }
                    }
                });
                if r.double_clicked() || r.drag_started() {
                    out = Some(Clicked::Do(Do::Place(id())));
                } else if r.clicked() || r.secondary_clicked() {
                    out = Some(Clicked::Pick(id()));
                }
                if r.drag_started() {
                    egui::DragAndDrop::set_payload(ui.ctx(), PartDrag(id()));
                }
                if r.dragged() && let Some(at) = ui.ctx().pointer_latest_pos() {
                    let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("part_drag")));
                    p.text(at + vec2(12.0, 12.0), Align2::LEFT_TOP, format!("Place {}", part.id), FontId::proportional(12.0), Tokens::get().text);
                }
            }
        });
        out
    }

    fn comps_row(&self, ui: &mut Ui, part: &Part, selected: bool, repeats: bool, id: Id) -> Response {
        let (badge, ink, why) = trust(part);
        let land = if part.footprint.name.is_empty() { "symbol only" } else { package(&part.footprint.name) };
        let kind = kind(part);
        let under = format!("{kind}, {land}{}", if repeats { ", MPN used twice" } else { "" });
        let row = PartRow { drawing: Drawing::of(kind), name: &part.id, under: &under, right: (badge, ink), selected };
        row.show(ui, id).on_hover_ui(|ui| {
            ui.label(&part.description);
            ui.weak(format!("{badge}: {why}"));
            ui.weak("Double-click it or drag it onto the sheet to place it.");
        })
    }

    fn comps_picked(&mut self, library: Seen) -> Option<Rc<Picked>> {
        let id = self.pn.lib_pick.clone()?;
        self.comps_picked_for(id, library)
    }

    pub(super) fn comps_picked_for(&mut self, id: String, library: Seen) -> Option<Rc<Picked>> {
        let (session, repeats) = (&self.session, self.pn.comps.repeats.now());
        self.pn.comps.picked.get_with((id, library), |(id, _)| {
            let part = session.library.get(id)?.clone();
            let land = (!part.footprint.items.is_empty()).then(|| (footprint_extent(&part.footprint), view::footprint_shapes(&part.footprint, &Placement::default(), "")));
            Some(Rc::new(Picked { symbol: symbol_extent(&part.symbol), land, source: source(session, &mine(session), id).to_string(), repeats: repeats.is_some_and(|d| repeats_mpn(&part, d)), part }))
        }).clone()
    }

    /// The picked part: its pictures, the value to place it with, and the rest folded away.
    fn comps_details(&mut self, ui: &mut Ui, p: &Picked, act: &mut Option<Do>) {
        let id = &p.part.id;
        rows::section(ui, |ui| {
            if part_rows::beside(ui, |ui| rows::primary(ui, "Place", "Then click on the sheet to drop it. Space turns it, Esc stops."), |ui, wide| {
                let (r, _) = ui.allocate_exact_size(vec2(wide, 32.0), Sense::hover());
                rows::write_font(ui, r, r.left(), id, bold(ui, TEXT), Tokens::get().text, wide);
            }) {
                *act = Some(Do::Place(id.clone()));
            }
            let wide = (ui.available_width() - 8.0) / 2.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let t = Tokens::get();
                if picture(ui, wide, t.control_fill, "Symbol", "Double-click to edit the symbol", |painter, r| symbol(painter, r, &p.part.symbol, p.symbol, crate::view::DRAWN_BLUE)) {
                    *act = Some(Do::Edit(id.clone()));
                }
                let name = if p.part.footprint.name.is_empty() { "No footprint" } else { &p.part.footprint.name };
                // Always dark: the layers have the colours they have on the board.
                if picture(ui, wide, Color32::from_rgb(0x10, 0x14, 0x1c), name, &format!("{name}\nDouble-click to edit the footprint"), |painter, r| {
                    if let Some((extent, land)) = &p.land {
                        land.draw(painter, &fit(r, *extent), Default::default());
                    }
                }) {
                    *act = Some(Do::Footprint(id.clone()));
                }
            });
            self.comps_value(ui, &p.part);
        });
        let (badge, ink, _) = trust(&p.part);
        if rows::fold_in(ui, "Details", (badge, ink), self.pn.comps.details).clicked() {
            self.pn.comps.details ^= true;
        }
        if self.pn.comps.details {
            rows::fold_body(ui, |ui| about(ui, p, act, None));
        }
        self.comps_used(ui, id, act);
    }

    /// The value the part goes down with: its own until another is typed here or in Properties.
    pub(super) fn comps_value(&mut self, ui: &mut Ui, part: &Part) {
        let own = default_value(part);
        let generic = coppercraft_parts::generics::of_part(&part.id).map(|(g, _)| g.name.clone());
        let remembered = generic.as_ref().and_then(|name| self.pn.generic.values.get(name).cloned());
        let placing = matches!(&self.tool, Tool::PlacePart { part: p, .. } if *p == part.id) && self.pn.place_value.0 == part.id;
        let typed = &mut self.pn.comps.typed;
        if placing && *typed != self.pn.place_value {
            *typed = self.pn.place_value.clone();
            // Typed in Properties while the part is in hand: the next one gets it too.
            if let Some(name) = &generic && (typed.1 != own || remembered.is_some()) {
                self.pn.generic.values.insert(name.clone(), typed.1.clone());
            }
        } else if typed.0 != part.id {
            *typed = (part.id.clone(), remembered.unwrap_or_else(|| own.clone()));
        }
        if own.is_empty() && !passive(&part.prefix) && generic.is_none() {
            return;
        }
        let hint = match part.prefix.as_str() {
            "C" => "Such as 100n",
            "L" => "Such as 10u",
            "R" => "Such as 4k7",
            "Q" => "Such as 2N7002",
            _ => "Optional",
        };
        let changed = rows::row(ui, "Value", "The value it is placed with", |ui| {
            let wide = ui.available_width();
            rows::entry(ui, vec2(wide, 34.0), &mut typed.1, hint, false).changed()
        });
        if changed && placing {
            self.pn.place_value.1 = typed.1.clone();
        }
        if changed && let Some(name) = generic {
            self.pn.generic.values.insert(name, typed.1.clone());
        }
    }

    fn comps_used(&mut self, ui: &mut Ui, id: &str, act: &mut Option<Do>) {
        self.comps_used_where(ui, id.to_string(), act, |lib, lib_ref| lib.refers_to(lib_ref, id));
    }

    pub(super) fn comps_used_where(&mut self, ui: &mut Ui, key: String, act: &mut Option<Do>, hit: impl Fn(&coppercraft_parts::Library, &str) -> bool) {
        let s = &self.session;
        let used = self.pn.comps.used.get_with((key, s.document_change_revision(), s.project_generation()), |_| {
            let hit = &hit;
            let on = |sheet: usize| s.project.sheets[sheet].items.iter().filter_map(move |i| match &i.kind {
                sch::Kind::Component(c) if hit(&s.library, &c.lib_ref) => Some(Use { sheet, id: i.id.0, designator: sch::part_designator(c), on: s.project.sheets[sheet].name.clone() }),
                _ => None,
            });
            (0..s.project.sheets.len()).flat_map(on).collect()
        });
        if rows::fold(ui, "Where used", &places(used.len()), self.pn.comps.places).clicked() {
            self.pn.comps.places ^= true;
        }
        if !self.pn.comps.places {
            return;
        }
        rows::fold_body(ui, |ui| {
            if used.is_empty() {
                rows::note(ui, "It is not on a sheet of this project.");
            }
            panel_parts::list(ui, used.len(), |ui, i| {
                let u = &used[i];
                if (Row { value: &u.on, ..Row::new(None, &u.designator) }).show(ui, Id::unique(("where used", i)), || format!("Go to {} on {}", u.designator, u.on)).clicked() {
                    *act = Some(Do::Go(u.sheet, u.id));
                }
            });
        });
    }

    /// A generic changed package or pinout: a part in hand follows it, keeping its rotation.
    pub(super) fn comps_part_swapped(&mut self, generic: &str, old: &str, new: &str) {
        if self.pn.lib_pick.as_deref() == Some(old) {
            self.pn.lib_pick = Some(new.to_string());
        }
        if self.pn.comps.typed.0 == old {
            self.pn.comps.typed.0 = new.to_string();
        }
        if self.pn.place_value.0 == old {
            self.pn.place_value.0 = new.to_string();
        }
        if let Tool::PlacePart { part, .. } = &mut self.tool
            && (part.as_str() == old || coppercraft_parts::generics::of_part(part.as_str()).is_some_and(|(g, _)| g.name == generic))
        {
            *part = new.to_string();
        }
    }

    /// Narrow the list to parts of `id`'s kind in its package. The filters show why, and Clear undoes it.
    fn lib_find_similar(&mut self, id: &str) {
        let Some(part) = self.session.library.get(id) else { return };
        self.pn.lib_filter = Filter { category: part.category().to_string(), package: part.footprint.name.clone(), ..Default::default() };
        self.pn.lib_scope.clear();
        self.opts.search.clear();
        self.pn.lib_pick = Some(id.to_string());
        self.pn.generic.picked = None;
        self.pn.comps.filters = true;
    }
}

/// What was done to a row of the list.
enum Clicked {
    Do(Do),
    Pick(String),
    PickGeneric(String),
    Fold(String),
}

/// The rows of the Details fold.
pub(super) fn about(ui: &mut Ui, p: &Picked, act: &mut Option<Do>, pinout_from: Option<&str>) {
    let (t, part) = (Tokens::get(), &p.part);
    let (badge, ink, why) = trust(part);
    rows::say(ui, "Status", why, badge, ink).on_hover_text(why);
    if part.trust() != Trust::Verified {
        rows::note(ui, &format!("{why}."));
    }
    let designator = format!("{}?", part.prefix);
    for (name, text) in [("Designator", designator.as_str()), ("MPN", &part.mpn), ("Manufacturer", &part.manufacturer), ("Footprint", &part.footprint.name), ("Description", &part.description), ("Library", &p.source)] {
        if !text.is_empty() {
            rows::say(ui, name, "", text, t.text).on_hover_text(text);
        }
    }
    if let Some(from) = pinout_from.filter(|s| !s.is_empty()) {
        rows::say(ui, "Pinout from", "", from, t.text).on_hover_text(from);
    }
    if p.repeats {
        rows::note(ui, "Another part has this MPN too.");
    }
    if part.datasheet.is_empty() {
        rows::say(ui, "Datasheet", "", "None", t.text_dim);
    } else {
        let name = if part.datasheet_rev.is_empty() { "Open".to_string() } else { format!("Open (rev {})", part.datasheet_rev) };
        if rows::row(ui, "Datasheet", &part.datasheet, |ui| rows::link(ui, &name)) {
            *act = Some(Do::Open(part.datasheet.clone()));
        }
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        if rows::button(ui, "Edit Part", 13.0).on_hover_text("Open its symbol and footprint in the part editor (a built-in part opens as a copy)").clicked() {
            *act = Some(Do::Edit(part.id.clone()));
        }
        if rows::button(ui, "Edit Footprint", 13.0).clicked() {
            *act = Some(Do::Footprint(part.id.clone()));
        }
    });
}

#[cfg(test)]
mod tests;
