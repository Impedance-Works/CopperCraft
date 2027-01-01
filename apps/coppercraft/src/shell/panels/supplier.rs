//! Find Parts: look a part up in the JLC/LCSC catalogue, then make a part of the
//! result, or put its MPN and LCSC number on the selected component. The download runs as a
//! background job so a slow network never freezes the app; the footprint and part wizards use
//! the same one.

use super::components::Seen;
use crate::shell::eco::view::bold;
use crate::shell::jobs::Job;
use crate::shell::part_rows::{self, Drawing, PartRow};
use crate::shell::{Shell, panel_parts, panel_rows, prop_rows as rows};
use coppercraft_engine::Sel;
use egui::{Id, Ui, vec2};
use serde::Deserialize;
use serde_json::{Value, json};
use solidcraft_theme::Tokens;

const LIMIT: usize = 25;

/// A catalogue download on its way.
pub(in crate::shell) type SupplierJob = Job<Result<(), String>>;

/// One result of `part.search.supplier`.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Offer {
    mpn: String,
    manufacturer: String,
    description: String,
    package: String,
    category: String,
    lcsc: String,
    stock: u64,
    library: String,
    datasheet: String,
    prices: Vec<Price>,
    in_library: Option<String>,
    can_create: bool,
    needs_pins: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Price {
    from: u64,
    usd: f64,
}

/// A finished search, read once when it arrives.
struct Found {
    offers: Vec<Offer>,
    source: String,
    makers: Vec<String>,
    /// The offers the chips let through, by their place in `offers`.
    shown: Vec<usize>,
    /// The library `in_library` was worked out for.
    library: Seen,
}

/// What the panel keeps between frames.
pub(in crate::shell) struct Panel {
    asked: String,
    found: Option<Result<Found, String>>,
    pick: Option<usize>,
    about: About,
    in_stock: bool,
    has_footprint: bool,
    maker: String,
    /// The selected component's designator, looked up again when it or the design changes.
    target: crate::shell::dialog::Kept<Option<TargetKey>, String>,
}

/// What the picked offer's details keep.
#[derive(Default)]
struct About {
    pins: String,
    /// What the last button did.
    out: Option<Result<String, String>>,
    prices: bool,
}

type TargetKey = ((usize, u64), (u64, u64));

impl Default for Panel {
    fn default() -> Self {
        Panel { asked: String::new(), found: None, pick: None, about: About::default(), in_stock: true, has_footprint: false, maker: String::new(), target: Default::default() }
    }
}

enum Do {
    Pick(usize),
    Place(String),
    Add(usize),
    Use(usize),
    NewPart,
    Open(String),
    Widen,
}

impl Offer {
    fn has_footprint(&self) -> bool {
        self.in_library.is_some() || self.can_create
    }

    fn price(&self) -> Option<String> {
        self.prices.first().map(|p| usd(p.usd))
    }
}

fn usd(v: f64) -> String {
    if v >= 0.1 { format!("${v:.2}") } else { format!("${v:.4}") }
}

/// 12400 as 12,400.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Where the answer is from, in the words over the list.
fn origin(v: &Value) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    match v["source"].as_str() {
        Some("fixture") => "LCSC, sample prices".into(),
        Some("stale cache") => match now.saturating_sub(v["fetched"].as_u64().unwrap_or(now)) / 86_400 {
            0 | 1 => "LCSC, saved yesterday".into(),
            n => format!("LCSC, saved {n} days ago"),
        },
        _ => "LCSC".into(),
    }
}

impl Panel {
    /// Which offers the chips let through. The pick stays when it is one of them.
    fn sift(&mut self) {
        let Some(Ok(f)) = &mut self.found else { return };
        let lets = |o: &Offer| (!self.in_stock || o.stock > 0) && (!self.has_footprint || o.has_footprint()) && (self.maker.is_empty() || o.manufacturer == self.maker);
        f.shown = (0..f.offers.len()).filter(|&i| lets(&f.offers[i])).collect();
        if !self.pick.is_some_and(|p| f.shown.contains(&p)) {
            self.pick = f.shown.first().copied();
            self.about.pins.clear();
            self.about.out = None;
        }
    }
}

impl Shell {
    /// The placed component picked in the schematic, as (sheet, id).
    fn selected_component(&self) -> Option<(usize, u64)> {
        self.session.selection.iter().find_map(|s| match s {
            Sel::Sheet { sheet, id } => Some((*sheet, *id)),
            _ => None,
        })
    }

    /// Download a catalogue search into the supplier cache as a background job, so a slow
    /// network never freezes the window; [`Shell::supplier_found`] reads the answer.
    pub(in crate::shell) fn supplier_fetch(&self, ctx: &egui::Context, title: &str, query: &str, limit: usize) -> SupplierJob {
        let (dir, fixture, q) = (self.session.supplier_cache.clone(), self.session.supplier_fixture.clone(), query.to_string());
        Job::start(title, ctx, move |_| coppercraft_engine::commands::supplier::warm(dir, fixture, &q, limit))
    }

    /// The results of a finished [`Shell::supplier_fetch`], read from the cache by the command.
    pub(in crate::shell) fn supplier_found(&mut self, fetched: Result<Result<(), String>, String>, query: &str, limit: usize) -> Result<Value, String> {
        fetched.and_then(|r| r)?;
        self.session.run("part.search.supplier", json!({"query": query, "limit": limit, "cache_only": true})).map_err(|e| e.to_string())
    }

    /// Start a search in the background; [`Shell::supplier_poll`] picks up the answer.
    pub(super) fn supplier_start(&mut self, ctx: &egui::Context, query: &str) {
        let q = query.trim().to_string();
        if q.is_empty() || (self.pn.sup_job.is_some() && self.pn.sup.asked == q) {
            return;
        }
        self.pn.sup_job = Some(self.supplier_fetch(ctx, &format!("Searching for {q}"), &q, LIMIT));
        self.pn.sup.asked = q;
        self.pn.sup.about.out = None;
    }

    /// Collect a finished background search.
    fn supplier_poll(&mut self) {
        let Some(done) = self.pn.sup_job.as_mut().and_then(Job::poll_done) else { return };
        self.pn.sup_job = None;
        let q = self.pn.sup.asked.clone();
        let found = self.supplier_found(done, &q, LIMIT);
        self.supplier_show(&q, found);
    }

    /// Show the answer to a search for `query`.
    pub(super) fn supplier_show(&mut self, query: &str, found: Result<Value, String>) {
        let library = self.comps_seen();
        let sup = &mut self.pn.sup;
        (sup.asked, sup.pick, sup.about.out) = (query.to_string(), None, None);
        sup.maker.clear();
        sup.about.pins.clear();
        sup.found = Some(found.and_then(|mut v| {
            let source = origin(&v);
            let offers: Vec<Offer> = serde_json::from_value(v["results"].take()).map_err(|e| format!("The answer could not be read ({e}). Search again."))?;
            let mut makers: Vec<String> = offers.iter().map(|o| o.manufacturer.clone()).filter(|m| !m.is_empty()).collect();
            makers.sort_unstable();
            makers.dedup();
            Ok(Found { offers, source, makers, shown: vec![], library })
        }));
        sup.sift();
    }

    /// Look the offers up in the library again, only when it changed.
    fn supplier_library(&mut self) {
        let now = self.comps_seen();
        let Some(Ok(f)) = &mut self.pn.sup.found else { return };
        if f.library == now {
            return;
        }
        f.library = now;
        for o in &mut f.offers {
            o.in_library = self.session.library.parts.iter().find(|p| !o.mpn.is_empty() && p.mpn.eq_ignore_ascii_case(&o.mpn)).map(|p| p.id.clone());
        }
        self.pn.sup.sift();
    }

    /// The Find Parts panel.
    pub(in crate::shell) fn pn_supplier(&mut self, ui: &mut Ui) {
        self.supplier_poll();
        self.supplier_library();
        let mut act = None;
        rows::body(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.add_space(4.0);
            self.supplier_entry(ui);
            if self.pn.sup_job.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak(format!("Searching for {}...", self.pn.sup.asked));
                });
                return;
            }
            let target = self.supplier_target();
            match &self.pn.sup.found {
                None => panel_parts::empty(ui, "Find a part to buy", "Type a manufacturer's part number or a few words, such as 0603 10k. Only that text is sent to LCSC.", |_| ()),
                Some(Err(e)) => panel_parts::empty(ui, "The search did not work", e, |_| ()),
                Some(Ok(f)) if f.offers.is_empty() => panel_parts::empty(ui, "Nothing found", "Try the part number alone, or fewer words.", |_| ()),
                Some(Ok(_)) => {
                    if supplier_chips(ui, &mut self.pn.sup) {
                        self.pn.sup.sift();
                    }
                    ui.spacing_mut().item_spacing.y = 0.0;
                    supplier_list(ui, &mut self.pn.sup, target.as_deref(), &mut act);
                }
            }
        });
        if let Some(act) = act {
            self.supplier_do(ui.ctx(), act, &target_name(&self.pn.sup));
        }
    }

    fn supplier_entry(&mut self, ui: &mut Ui) {
        let query = &mut self.pn.sup_query;
        let mut enter = false;
        let pressed = part_rows::beside(ui, |ui| rows::primary(ui, "Search", "Search the JLC/LCSC catalogue. Only the text beside this is sent."), |ui, wide| {
            let r = rows::entry(ui, vec2(wide, 34.0), query, "Part number or words", false);
            enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        });
        if pressed || enter {
            let q = query.clone();
            self.supplier_start(ui.ctx(), &q);
        }
    }

    /// The designator of the selected component.
    fn supplier_target(&mut self) -> Option<String> {
        let (s, at) = (&self.session, self.selected_component());
        let name = self.pn.sup.target.get(at.map(|at| (at, s.document_change_revision())), || {
            let find = |(sheet, id): (usize, u64)| s.project.sheets.get(sheet)?.items.iter().find(|i| i.id.0 == id);
            match at.and_then(find).map(|i| &i.kind) {
                Some(coppercraft_model::sch::Kind::Component(c)) => coppercraft_model::sch::part_designator(c),
                _ => String::new(),
            }
        });
        (!name.is_empty()).then(|| name.clone())
    }

    fn supplier_do(&mut self, ctx: &egui::Context, act: Do, target: &str) {
        let at = self.selected_component();
        let sup = &mut self.pn.sup;
        let (pick, pins) = (|i: usize| if let Some(Ok(f)) = &sup.found { f.offers.get(i) } else { None }, &sup.about.pins);
        match act {
            Do::Pick(i) => {
                if sup.pick != Some(i) {
                    (sup.pick, sup.about.out) = (Some(i), None);
                    sup.about.pins.clear();
                }
            }
            Do::Place(id) => {
                ctx.memory_mut(|m| m.stop_text_input());
                self.pn_place(id);
            }
            Do::Add(i) => {
                let Some(o) = pick(i) else { return };
                let mut p = json!({"mpn": o.mpn, "manufacturer": o.manufacturer, "package": o.package, "category": o.category, "description": o.description, "lcsc": o.lcsc, "datasheet": o.datasheet});
                if o.needs_pins {
                    if pins.trim().is_empty() {
                        sup.about.out = Some(Err("Paste the pin table from the datasheet first: number, name, type, with one pin on each line.".into()));
                        return;
                    }
                    p["pins_csv"] = json!(pins);
                }
                let said = format!("{} is in the project's library, not verified.", o.mpn);
                let done = self.session.run("part.supplier.create", p).map(|_| said).map_err(|e| e.to_string());
                if done.is_ok() {
                    self.pn_library_changed();
                }
                self.pn.sup.about.out = Some(done);
            }
            Do::Use(i) => {
                let (Some(o), Some((sheet, id))) = (pick(i), at) else { return };
                let p = json!({"sheet": sheet, "id": id, "mpn": o.mpn, "lcsc": o.lcsc, "manufacturer": o.manufacturer, "datasheet": o.datasheet});
                let said = format!("{target} is now {}, {}. Its symbol and footprint are as they were: check that they fit.", o.mpn, o.lcsc);
                self.pn.sup.about.out = Some(self.session.run("part.supplier.attach", p).map(|_| said).map_err(|e| e.to_string()));
            }
            Do::NewPart => self.dispatch("design.make_part"),
            Do::Open(url) => ctx.open_url(egui::OpenUrl::new_tab(url)),
            Do::Widen => {
                (sup.in_stock, sup.has_footprint) = (false, false);
                sup.maker.clear();
                sup.sift();
            }
        }
    }
}

fn target_name(sup: &Panel) -> String {
    sup.target.now().cloned().unwrap_or_default()
}

/// The chips over the results. True when one changed.
fn supplier_chips(ui: &mut Ui, sup: &mut Panel) -> bool {
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for (name, tip, on) in [("In stock", "Hide what LCSC has none of", &mut sup.in_stock), ("Has a footprint", "Only parts in your library, or whose footprint can be drawn from the package", &mut sup.has_footprint)] {
            if rows::chip(ui, name, tip, *on) {
                *on ^= true;
                changed = true;
            }
        }
        let Some(Ok(f)) = &sup.found else { return };
        let now = if sup.maker.is_empty() { "Any manufacturer" } else { &sup.maker };
        let r = rows::chip_in(ui, now, "Only one manufacturer's parts", !sup.maker.is_empty());
        egui::Popup::menu(&r).show(|ui| {
            changed |= ui.selectable_value(&mut sup.maker, String::new(), "Any manufacturer").clicked();
            for m in &f.makers {
                changed |= ui.selectable_value(&mut sup.maker, m.clone(), m).clicked();
            }
        });
    });
    changed
}

fn supplier_list(ui: &mut Ui, sup: &mut Panel, target: Option<&str>, act: &mut Option<Do>) {
    let Some(Ok(f)) = &sup.found else { return };
    let (all, n) = (f.offers.len(), f.shown.len());
    let count = match (n, all) {
        (n, all) if n < all => format!("{n} of {all} parts"),
        (1, _) => "1 part".into(),
        _ => format!("{n} parts"),
    };
    part_rows::head(ui, &count, &f.source);
    let Some(pick) = sup.pick.filter(|_| n > 0) else {
        return panel_parts::empty(ui, "All of them are hidden", "None fits the choices above.", |ui| if rows::link(ui, "Show them all") {
            *act = Some(Do::Widen);
        });
    };
    let mut picked = None;
    part_rows::list_over(ui, "supplier", &mut (), |_, ui| {
        let warn = panel_rows::warn_ink(&Tokens::get());
        panel_parts::list_by(ui, n, |i| i as f32 * part_rows::HIGH, |ui, i| {
            let (at, o) = (f.shown[i], &f.offers[f.shown[i]]);
            let on = at == pick;
            let price = o.price().unwrap_or_default();
            let right = if o.stock == 0 { ("Out of stock", warn) } else { (price.as_str(), if on { Tokens::get().text } else { Tokens::get().text_dim }) };
            let under = [o.manufacturer.as_str(), &o.package].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(", ");
            let r = PartRow { drawing: Drawing::of(&o.category), name: &o.mpn, under: &under, right, selected: on }.show(ui, Id::unique(("supplier row", at)));
            if r.on_hover_text(&o.description).clicked() {
                picked = Some(Do::Pick(at));
            }
        });
    }, |_, ui| offer_details(ui, &f.offers[pick], pick, &mut sup.about, target, act));
    *act = act.take().or(picked);
}

fn offer_details(ui: &mut Ui, o: &Offer, at: usize, about: &mut About, target: Option<&str>, act: &mut Option<Do>) {
    let t = Tokens::get();
    let makes = o.in_library.is_none() && o.can_create;
    rows::section(ui, |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add(egui::Label::new(egui::RichText::new(&o.mpn).font(bold(ui, panel_rows::TEXT)).color(t.text)).wrap());
            rows::note(ui, &o.description);
        });
        rows::say(ui, "Package", "", &o.package, t.text);
        let none = panel_rows::warn_ink(&t);
        rows::say(ui, "In stock", "At LCSC, when it was asked", &if o.stock == 0 { "None".into() } else { grouped(o.stock) }, if o.stock == 0 { none } else { t.text });
        let (text, ink) = match (o.in_library.is_some(), makes) {
            (true, _) => ("Already in your library", t.form_success),
            (_, true) => ("Drawn from the package", t.text),
            _ => ("None for this package", none),
        };
        rows::say(ui, "Footprint", o.in_library.as_deref().unwrap_or("Add to project draws a standard footprint for the package"), text, ink);
        rows::say(ui, "LCSC", "JLCPCB charges a setup fee for an extended part", &format!("{}, {}", o.lcsc, o.library), t.text);
        if makes && o.needs_pins {
            rows::note(ui, "LCSC does not list its pins. Paste the pin table from the datasheet:");
            ui.add(egui::TextEdit::multiline(&mut about.pins).hint_text("1, GND, power_in\n2, VOUT, power_out").desired_rows(3).desired_width(f32::INFINITY));
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            match &o.in_library {
                Some(id) => if rows::primary(ui, "Place", "Then click on the sheet to drop it") {
                    *act = Some(Do::Place(id.clone()));
                },
                None if makes => if rows::primary(ui, "Add to project", "Make a part in the project's library, with a symbol and a footprint") {
                    *act = Some(Do::Add(at));
                },
                None => if rows::primary(ui, "New Part...", "Make it from the datasheet's pin table and package sizes") {
                    *act = Some(Do::NewPart);
                },
            }
            if !o.datasheet.is_empty() && rows::button(ui, "Datasheet", 14.0).on_hover_text(&o.datasheet).clicked() {
                *act = Some(Do::Open(o.datasheet.clone()));
            }
        });
        ui.add_enabled_ui(target.is_some(), |ui| {
            let r = rows::button(ui, &target.map_or("Use for selected part".into(), |d| format!("Use for {d}")), 14.0);
            if r.on_hover_text("Put this MPN, manufacturer and LCSC number on the selected component").on_disabled_hover_text("Select a component on the sheet first").clicked() {
                *act = Some(Do::Use(at));
            }
        });
        match &about.out {
            Some(Ok(done)) => drop(ui.add(egui::Label::new(egui::RichText::new(done).size(panel_rows::TEXT).color(t.form_success)).wrap())),
            Some(Err(e)) => drop(ui.add(egui::Label::new(egui::RichText::new(e).size(panel_rows::TEXT).color(t.error)).wrap())),
            None if makes => rows::note(ui, "It arrives as Not verified. Check it against the datasheet before you order boards."),
            None => {}
        }
    });
    if rows::fold(ui, "Price breaks", &o.prices.len().to_string(), about.prices).clicked() {
        about.prices ^= true;
    }
    if about.prices {
        rows::fold_body(ui, |ui| {
            if o.prices.is_empty() {
                rows::note(ui, "LCSC gives no price.");
            }
            for p in &o.prices {
                rows::say(ui, &format!("From {}", grouped(p.from)), "", &format!("${:.4} each", p.usd), t.text);
            }
        });
    }
}

#[cfg(test)]
mod tests;
