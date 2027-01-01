//! Design > Make Part: a dialog that builds a part that is not in the library. The form is turned
//! into `library.create_part` params, so the symbol and footprint previews and the checks always
//! show what Create Part would do.

use super::Shell;
use crate::view::{self, Xf};
use coppercraft_model::geom::{Placement, Point};
use coppercraft_model::{pcb, sch};
use coppercraft_parts::generate::GENERATORS;
use coppercraft_parts::make;
use egui::{Color32, Pos2, Rect, Sense, Ui, pos2, vec2};
use serde_json::{Value, json};

mod pins;
mod window;
use pins::{PinRow, Pins};

/// The footprint choices: first the IPC-7351B kinds that take the datasheet's package numbers
/// (`ipc::KINDS`), then the quick generators (`GENERATORS`). Name, help, and whether it is IPC.
fn choice(i: usize) -> (&'static str, &'static str, bool) {
    let n = coppercraft_parts::ipc::KINDS.len();
    if i < n { (coppercraft_parts::ipc::KINDS[i].0, coppercraft_parts::ipc::KINDS[i].1, true) } else { (GENERATORS[i - n].0, GENERATORS[i - n].1, false) }
}

fn choices() -> usize {
    coppercraft_parts::ipc::KINDS.len() + GENERATORS.len()
}

/// The choice an IPC kind name is at.
fn ipc_choice(kind: &str) -> Option<usize> {
    coppercraft_parts::ipc::KINDS.iter().position(|k| k.0 == kind)
}

/// A form value as the generators read it: a range, a number, or text such as a chip size code.
fn dim_value(t: &str) -> Value {
    if t.contains(',') {
        let nums: Vec<f64> = t.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        if nums.len() == t.split(',').count() {
            return json!(nums);
        }
    }
    // A chip size code such as 0603 stays text.
    if t.len() > 1 && t.starts_with('0') && !t.contains('.') {
        return json!(t);
    }
    if let Ok(n) = t.parse::<i64>() {
        return json!(n);
    }
    t.parse::<f64>().map(|n| json!(n)).unwrap_or_else(|_| json!(t))
}

/// A generator's example value as form text: [0.3, 0.5] reads "0.3, 0.5".
fn dim_text(v: &Value) -> String {
    match v {
        Value::Array(a) => a.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", "),
        Value::String(x) => x.clone(),
        Value::Null => String::new(),
        x => x.to_string(),
    }
}

pub(super) const EP_FIELDS: [(&str, &str); 2] = [
    ("ep_w", "Exposed pad W (D2)"),
    ("ep_h", "Exposed pad H (E2)"),
];

pub(super) fn ep_axis_text(ep: Option<&Value>, axis: usize) -> String {
    ep.and_then(|v| v.get(axis)).map(dim_text).unwrap_or_default()
}

/// The generators take nominal [width, height] in mm. Each form field accepts one
/// dimension or its tolerance range. Invalid or incomplete input reaches generator validation.
pub(super) fn exposed_pad(width: &str, height: &str) -> Option<Value> {
    if width.trim().is_empty() && height.trim().is_empty() {
        return None;
    }
    let nominal = |text: &str| -> Value {
        let numbers = text.split(',').map(|s| s.trim().parse::<f64>().ok()).collect::<Vec<_>>();
        let valid = |v: f64| v.is_finite() && v > 0.0;
        match numbers.as_slice() {
            [Some(v)] if valid(*v) => json!(v),
            [Some(lo), Some(hi)] if valid(*lo) && valid(*hi) && lo <= hi => json!(lo.midpoint(*hi)),
            _ => Value::Null,
        }
    };
    Some(Value::Array(vec![nominal(width), nominal(height)]))
}

/// The fields a choice shows: key, label, default. IPC kinds show their dims and a density level.
fn fields_of(i: usize) -> Vec<(&'static str, String, String)> {
    let (name, _, ipc) = choice(i);
    if !ipc {
        return gen_fields(name).iter().map(|(k, l, d)| (*k, (*l).to_string(), (*d).to_string())).collect();
    }
    let mut ex: Value = coppercraft_parts::ipc::KINDS.iter().find(|k| k.0 == name).and_then(|k| serde_json::from_str(k.2).ok()).unwrap_or_default();
    if let Some(o) = ex.as_object_mut() {
        o.remove("name");
    }
    let mut v = Vec::new();
    for &key in coppercraft_parts::ipc::fields(name) {
        if key == "ep" {
            v.extend(EP_FIELDS.iter().enumerate().map(|(axis, &(key, label))| {
                (key, label.into(), ep_axis_text(ex.get("ep"), axis))
            }));
        } else {
            v.push((key, key.replace('_', " "), ex.get(key).map(dim_text).unwrap_or_default()));
        }
    }
    v.push(("density", "density".into(), "B".into()));
    v
}

/// Quick generator fields: key, label, default.
fn gen_fields(g: &str) -> &'static [(&'static str, &'static str, &'static str)] {
    match g {
        "soic" | "tssop" | "sot23" => &[("pins", "Pins", "8")],
        "jst_ph" => &[("pins", "Pins", "2")],
        "chip" => &[("size", "Size", "0603")],
        "pin_header" => &[("rows", "Rows", "1"), ("cols", "Pins per row", "4")],
        "qfn" => &[("pins", "Pins", "16"), ("pitch", "Pitch mm", "0.5"), ("body", "Body mm", "3"), ("ep_w", "Exposed pad W (D2)", ""), ("ep_h", "Exposed pad H (E2)", "")],
        "dfn" => &[("pins", "Pins", "8"), ("pitch", "Pitch mm", "0.5"), ("body_w", "Body W mm", "3"), ("body_h", "Body H mm", "3"), ("ep_w", "Exposed pad W (D2)", ""), ("ep_h", "Exposed pad H (E2)", "")],
        "qfp" => &[("pins", "Pins", "44"), ("pitch", "Pitch mm", "0.8"), ("body", "Body mm", "10"), ("lead_span", "Lead span mm", "")],
        _ => &[],
    }
}

/// Look Up asks the catalogue for this many hits.
const LOOK_LIMIT: usize = 10;

pub struct Wizard {
    pub open: bool,
    mpn: String,
    manufacturer: String,
    description: String,
    value: String,
    prefix: String,
    datasheet: String,
    params: String,
    pins: Pins,
    generator: usize,
    vals: std::collections::HashMap<String, String>,
    /// The pin count field follows the pin table until it is edited by hand.
    pins_auto: bool,
    status: Option<String>,
    step: window::Step,
    built: Option<window::Built>,
    /// A running MPN lookup (Look Up), and what the last one found.
    look: Option<super::panels::SupplierJob>,
    look_asked: String,
    look_note: Option<String>,
    /// Where Create puts the part: "" for the project's own library, or a pinned library's name
    /// (`file` picks its .cclib when it pins a folder); `share` commits and pushes it after.
    library: String,
    file: String,
    share: bool,
    /// More parts to make after this one (dev hook).
    pub queue: Vec<Value>,
}

impl Default for Wizard {
    fn default() -> Self {
        let mut w = Wizard {
            open: false,
            mpn: String::new(),
            manufacturer: String::new(),
            description: String::new(),
            value: String::new(),
            prefix: "U".into(),
            datasheet: String::new(),
            params: String::new(),
            pins: Pins::default(),
            generator: ipc_choice("soic").unwrap_or(0),
            vals: Default::default(),
            pins_auto: true,
            status: None,
            step: Default::default(),
            built: None,
            look: None,
            look_asked: String::new(),
            look_note: None,
            library: String::new(),
            file: String::new(),
            share: true,
            queue: vec![],
        };
        w.reset_vals();
        w
    }
}

impl Wizard {
    fn generator_name(&self) -> &'static str {
        choice(self.generator).0
    }
    fn is_ipc(&self) -> bool {
        choice(self.generator).2
    }
    fn reset_vals(&mut self) {
        self.vals.clear();
        for (k, _, d) in fields_of(self.generator) {
            self.vals.insert(k.into(), d);
        }
        self.pins_auto = true;
    }

    /// Fill the form from a supplier search hit (part.search.supplier): maker, description,
    /// datasheet and LCSC number, and the footprint kind, pin count and body its package names.
    /// Fields already typed are kept, except the footprint, which follows the package.
    pub fn fill_from_hit(&mut self, hit: &Value) {
        let s = |k: &str| hit.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
        for (field, key) in [(&mut self.manufacturer, "manufacturer"), (&mut self.description, "description"), (&mut self.datasheet, "datasheet")] {
            if field.trim().is_empty() {
                *field = s(key);
            }
        }
        if !s("mpn").is_empty() {
            self.mpn = s("mpn");
        }
        if !s("lcsc").is_empty() && !self.params.lines().any(|l| l.trim_start().to_ascii_uppercase().starts_with("LCSC")) {
            if !self.params.is_empty() && !self.params.ends_with('\n') {
                self.params.push('\n');
            }
            self.params += &format!("LCSC = {}\n", s("lcsc"));
        }
        let package = s("package");
        let mut note = format!("Found {} by {}, package {}", s("mpn"), s("manufacturer"), if package.is_empty() { "not given" } else { &package });
        if let Some(g) = coppercraft_parts::pkgname::guess(&package)
            && let Some(i) = ipc_choice(g.kind)
        {
            self.generator = i;
            self.reset_vals();
            if let Some(n) = g.pins {
                self.vals.insert("pins".into(), n.to_string());
                self.pins_auto = false;
            }
            if let Some(sz) = g.size {
                self.vals.insert("size".into(), sz);
            }
            if let Some((w, l)) = g.body {
                let keys: &[(&str, f64)] = if coppercraft_parts::ipc::fields(g.kind).contains(&"body") { &[("body", w)] } else { &[("body_w", w), ("body_l", l)] };
                for (k, v) in keys {
                    if self.vals.contains_key(*k) {
                        self.vals.insert((*k).into(), v.to_string());
                    }
                }
            }
            note += &format!(". Footprint set to IPC {}: enter the datasheet's [min, max] numbers in the Footprint step", g.kind);
        }
        self.look_note = Some(note);
    }

    /// Fill the form from `library.create_part` params.
    pub fn from_params(v: &Value) -> Wizard {
        let mut w = Wizard { open: true, ..Default::default() };
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        (w.mpn, w.manufacturer, w.description, w.value, w.datasheet) = (s("mpn"), s("manufacturer"), s("description"), s("value"), s("datasheet"));
        (w.library, w.file) = (s("library"), s("file"));
        if let Some(params) = v.get("params").and_then(Value::as_array) {
            for p in params {
                if let (Some(n), Some(val)) = (p.get("name").and_then(Value::as_str), p.get("value").and_then(Value::as_str)) {
                    w.params += &format!("{} = {}\n", n.trim(), val.trim());
                }
            }
        }
        if !s("prefix").is_empty() {
            w.prefix = s("prefix");
        }
        if let Some(pins) = v.get("pins").and_then(Value::as_array) {
            for p in pins {
                let f = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or("");
                let side = p.get("side").and_then(|s| serde_json::from_value(s.clone()).ok());
                w.pins.rows.push(PinRow { number: f("number").into(), name: f("name").into(), kind: make::Kind2::parse(f("type")), side });
            }
        } else if let Some(t) = v.get("pins_csv").and_then(Value::as_str) {
            w.pins.paste(t);
        }
        if let Some(fp) = v.get("footprint").filter(|f| f.is_object()) {
            if let Some(i) = fp.get("ipc").and_then(Value::as_str).and_then(ipc_choice) {
                w.generator = i;
                w.reset_vals();
                for (k, val) in fp.get("dims").and_then(Value::as_object).into_iter().flatten() {
                    if k == "ep" {
                        for (axis, &(key, _)) in EP_FIELDS.iter().enumerate() {
                            w.vals.insert(key.into(), ep_axis_text(Some(val), axis));
                        }
                    } else {
                        w.vals.insert(k.clone(), dim_text(val));
                    }
                }
                if let Some(d) = fp.get("density").and_then(Value::as_str) {
                    w.vals.insert("density".into(), d.into());
                }
                w.pins_auto = fp.get("dims").and_then(|d| d.get("pins")).is_none();
            } else if let Some(i) = fp.get("generator").and_then(Value::as_str).and_then(|g| GENERATORS.iter().position(|x| x.0 == g).map(|p| p + coppercraft_parts::ipc::KINDS.len())) {
                w.generator = i;
                w.reset_vals();
                for (k, val) in fp.as_object().into_iter().flatten() {
                    match (k.as_str(), val) {
                        ("generator", _) => {}
                        ("ep", Value::Array(a)) if a.len() == 2 => {
                            w.vals.insert("ep_w".into(), a[0].to_string());
                            w.vals.insert("ep_h".into(), a[1].to_string());
                        }
                        (_, Value::String(x)) => {
                            w.vals.insert(k.clone(), x.clone());
                        }
                        (_, x) => {
                            w.vals.insert(k.clone(), x.to_string());
                        }
                    }
                }
                w.pins_auto = !fp.get("pins").is_some();
            }
        }
        w
    }

    /// The `library.create_part` params this form describes.
    pub fn params(&self) -> Value {
        let mut fp = serde_json::Map::new();
        if self.is_ipc() {
            let mut dims = serde_json::Map::new();
            for (k, _, _) in fields_of(self.generator) {
                let t = self.vals.get(k).map(|s| s.trim()).unwrap_or("");
                if !t.is_empty() && !matches!(k, "density" | "ep_w" | "ep_h") {
                    dims.insert(k.into(), dim_value(t));
                }
            }
            if let Some(ep) = self.ep() {
                dims.insert("ep".into(), ep);
            }
            fp.insert("ipc".into(), json!(self.generator_name()));
            fp.insert("dims".into(), Value::Object(dims));
            fp.insert("density".into(), json!(self.vals.get("density").map(|s| s.trim()).unwrap_or("B")));
        } else {
            self.quick_fields(&mut fp);
        }
        let params: Vec<Value> = self.params.lines().filter_map(|l| l.split_once('=')).map(|(n, v)| json!({"name": n.trim(), "value": v.trim()})).collect();
        json!({"mpn": self.mpn.trim(), "manufacturer": self.manufacturer.trim(), "description": self.description.trim(), "value": self.value.trim(), "prefix": self.prefix.trim(),
            "datasheet": self.datasheet.trim(), "params": params, "pins": self.pins.specs(), "footprint": fp, "library": self.library, "file": (!self.file.trim().is_empty()).then(|| self.file.trim())})
    }

    fn quick_fields(&self, fp: &mut serde_json::Map<String, Value>) {
        fp.insert("generator".into(), json!(self.generator_name()));
        for (k, _, _) in gen_fields(self.generator_name()) {
            let t = self.vals.get(*k).map(|s| s.trim()).unwrap_or("");
            if t.is_empty() || k.starts_with("ep_") {
                continue;
            }
            fp.insert((*k).into(), t.parse::<f64>().map(|n| json!(n)).unwrap_or_else(|_| json!(t)));
        }
        if let Some(ep) = self.ep() {
            fp.insert("ep".into(), ep);
        }
    }

    fn ep(&self) -> Option<Value> {
        let text = |k| self.vals.get(k).map(String::as_str).unwrap_or_default();
        exposed_pad(text("ep_w"), text("ep_h"))
    }
}

/// Fit `(min, max)` in mils to `rect` and return the transform.
pub(super) fn fit(rect: Rect, lo: Pos2, hi: Pos2) -> Xf {
    let (w, h) = ((hi.x - lo.x).max(50.0), (hi.y - lo.y).max(50.0));
    let zoom = ((rect.width() - 24.0) / w).min((rect.height() - 24.0) / h).clamp(0.01, 2.0);
    Xf { screen: rect.center(), centre: pos2((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0), zoom }
}

pub(super) fn mils(p: Point) -> Pos2 {
    pos2(p.x as f32 / 25_400.0, p.y as f32 / 25_400.0)
}

fn bounds(pts: impl Iterator<Item = Pos2>) -> (Pos2, Pos2) {
    let (mut lo, mut hi) = (pos2(f32::MAX, f32::MAX), pos2(f32::MIN, f32::MIN));
    for p in pts {
        lo = pos2(lo.x.min(p.x), lo.y.min(p.y));
        hi = pos2(hi.x.max(p.x), hi.y.max(p.y));
    }
    if lo.x > hi.x { (pos2(-100.0, -100.0), pos2(100.0, 100.0)) } else { (lo, hi) }
}

/// `sym` and its `designator`, on paper.
fn draw_symbol(ui: &mut Ui, sym: &sch::Symbol, designator: &str, size: egui::Vec2) {
    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter_at(r);
    p.rect_filled(r, 7.0, Color32::from_rgb(0xff, 0xfd, 0xf8));
    let (lo, hi) = bounds(sym.pins.iter().flat_map(|q| [mils(q.at), mils(q.hot())]).chain(sym.shapes.iter().filter_map(|s| if let sch::Shape::Rect { a, b, .. } = s { Some([mils(*a), mils(*b)]) } else { None }).flatten()));
    let xf = fit(r, lo, hi);
    view::symbol_ghost(&p, &xf, sym, &Placement::default(), false);
    if let Some(sch::Shape::Rect { a, b, .. }) = sym.shapes.iter().find(|s| matches!(s, sch::Shape::Rect { .. })) {
        let body = Rect::from_two_pos(xf.p(*a), xf.p(*b));
        p.text(body.left_top() - vec2(0.0, 4.0), egui::Align2::LEFT_BOTTOM, designator, egui::FontId::proportional(12.0), Color32::from_rgb(0, 0, 0x80));
    }
    // The names are the symbol's own; the numbers go beside the wires.
    let font = egui::FontId::proportional((xf.zoom * 50.0).clamp(8.0, 12.0));
    for q in &sym.pins {
        let mid = xf.p(q.at).lerp(xf.p(q.hot()), 0.5);
        let (at, anchor) = if matches!(q.angle as i32, 0 | 180) { (mid - vec2(0.0, 2.0), egui::Align2::CENTER_BOTTOM) } else { (mid + vec2(5.0, 0.0), egui::Align2::LEFT_CENTER) };
        p.text(at, anchor, &q.number, font.clone(), Color32::from_rgb(0x11, 0x11, 0x11));
    }
}

fn draw_footprint(ui: &mut Ui, fp: &pcb::Footprint, size: egui::Vec2) {
    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter_at(r);
    p.rect_filled(r, 7.0, view::palette().picture_ground(Color32::from_rgb(0x16, 0x18, 0x1d)));
    let pts = fp.items.iter().flat_map(|i| match &i.kind {
        pcb::Kind::Pad(a) => vec![mils(Point { x: a.at.x - a.size.x / 2, y: a.at.y - a.size.y / 2 }), mils(Point { x: a.at.x + a.size.x / 2, y: a.at.y + a.size.y / 2 })],
        pcb::Kind::Track { a, b, .. } => vec![mils(*a), mils(*b)],
        _ => vec![],
    });
    let (lo, hi) = bounds(pts);
    let xf = fit(r, lo, hi);
    view::footprint_ghost(&p, &xf, fp, &Placement::default(), "");
    let font = egui::FontId::proportional(10.0);
    let many = fp.items.len() > 40;
    let palette = view::palette();
    let ink = |l| palette.or_classic(palette.words_on(view::layer_color(l, 2)), Color32::WHITE);
    for i in &fp.items {
        if let pcb::Kind::Pad(a) = &i.kind {
            let big = xf.len(a.size.x.min(a.size.y)) > 11.0;
            if big || !many {
                p.text(xf.p(a.at), egui::Align2::CENTER_CENTER, &a.name, font.clone(), ink(a.layer));
            }
        }
    }
}

impl Shell {
    /// Dev hook: open the wizard filled from the file named by COPPERCRAFT_WIZARD.
    pub(super) fn dev_wizard(&mut self) {
        let Some(v) = std::env::var("COPPERCRAFT_WIZARD").ok().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { return };
        let mut list = match v {
            Value::Array(a) => a,
            one => vec![one],
        };
        if list.is_empty() {
            return;
        }
        let first = list.remove(0);
        self.wiz = Wizard::from_params(&first);
        self.wiz.queue = list;
    }

    /// Look Up: search the supplier catalogue for the MPN in the background.
    pub(super) fn wizard_look_start(&mut self, ctx: &egui::Context) {
        let q = self.wiz.mpn.trim().to_string();
        if q.is_empty() || self.wiz.look.is_some() {
            return;
        }
        self.wiz.look = Some(self.supplier_fetch(ctx, &format!("Looking up {q}"), &q, LOOK_LIMIT));
        self.wiz.look_asked = q;
        self.wiz.look_note = None;
    }

    /// Pick up a finished Look Up: the hit whose MPN matches exactly fills the form.
    fn wizard_look_poll(&mut self) {
        let Some(done) = self.wiz.look.as_mut().and_then(super::jobs::Job::poll_done) else { return };
        self.wiz.look = None;
        let q = self.wiz.look_asked.clone();
        let found = self.supplier_found(done, &q, LOOK_LIMIT);
        match found {
            Ok(r) => {
                let hits = r["results"].as_array().cloned().unwrap_or_default();
                match hits.iter().find(|h| h["mpn"].as_str().is_some_and(|m| m.eq_ignore_ascii_case(&q))) {
                    Some(h) => self.wiz.fill_from_hit(h),
                    None if hits.is_empty() => self.wiz.look_note = Some(format!("No catalogue part matches {q}")),
                    None => self.wiz.look_note = Some(format!("No exact match for {q}; close ones: {}", hits.iter().take(4).filter_map(|h| h["mpn"].as_str()).collect::<Vec<_>>().join(", "))),
                }
            }
            Err(e) => self.wiz.look_note = Some(format!("Look Up failed: {e}")),
        }
    }

    pub(super) fn open_part_wizard(&mut self) {
        self.wiz = Wizard { open: true, ..Default::default() };
    }

    /// Make the part the form describes, in a project saved first if it never was.
    pub(super) fn wizard_create(&mut self) {
        if self.session.path.is_some() {
            self.wizard_make();
            return;
        }
        self.save_design(false, |shell, saved| {
            if saved {
                shell.wizard_make();
            } else {
                shell.wiz.status = Some("Save the project first: parts are kept in a library beside it.".into());
            }
        });
    }

    /// True when it was made.
    fn wizard_make(&mut self) -> bool {
        let params = self.wiz.params();
        match self.session.run("library.create_part", params) {
            Ok(v) => {
                let id = v["id"].as_str().unwrap_or("").to_string();
                self.messages.push(format!("Make Part: made {id} ({} pins, {})", v["pins"], v["footprint"].as_str().unwrap_or("")));
                if let Some(lib) = v["library"].as_str().filter(|_| self.wiz.share) {
                    let new = coppercraft_engine::commands::contribute::address(&self.session, lib).is_ok_and(|(_, known)| !known);
                    match self.session.run("library.commit", json!({"name": lib})) {
                        Ok(c) => self.messages.push(format!("Make Part: committed {id} to {lib} ({}) and moved the pin; save the project to keep it", c["rev"].as_str().unwrap_or("").get(..10).unwrap_or(""))),
                        // The refusal is written for an agent.
                        Err(_) if new => self.messages.push(format!("Make Part: {id} is in {lib}'s checkout but not shared: the library's address has not been used on this computer. Commit in Design > Add/Remove Library asks about it")),
                        Err(e) => self.messages.push(format!("Make Part: {id} is in {lib}'s checkout but not shared: {e}")),
                    }
                }
                self.show_panel("view.panel.components");
                self.opts.search = id;
                self.wiz.open = false;
                if !self.wiz.queue.is_empty() {
                    let next = self.wiz.queue.remove(0);
                    let rest = std::mem::take(&mut self.wiz.queue);
                    self.wiz = Wizard::from_params(&next);
                    self.wiz.queue = rest;
                }
                true
            }
            Err(e) => {
                self.wiz.status = Some(e.to_string());
                false
            }
        }
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod wizard_tests;
