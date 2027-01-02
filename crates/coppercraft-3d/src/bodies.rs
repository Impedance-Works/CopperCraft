//! Component bodies: the part's own 3D model when one can be read, else a body generated from
//! the footprint (its body outlines, its courtyard or its pads) at a height the package suggests.

use std::sync::Arc;

use cad_mesh::Mesh;
use cad_values::Vec3;
use coppercraft_geom::{Point, Rect, pt};
use coppercraft_model::pcb::{self, Component, Kind};
use solidcraft_viewport::Rgb;

use crate::geo::{self, Builder, mm};

/// Where a component's 3D model comes from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ModelRef {
    /// A model embedded in the project (an Altium import's STEP), by its id in `Project::models`.
    Embedded(coppercraft_model::Id),
    /// A STEP file, `${KICAD10_3DMODEL_DIR}`-style variables allowed.
    Path(String),
}

/// Whether a requested model can contribute geometry to this build.
pub enum ModelStatus {
    Ready(Arc<Mesh>),
    Pending,
    Unavailable,
}

/// Finds and tessellates 3D models.
pub trait Models {
    fn mesh(&self, model: &ModelRef) -> Option<Arc<Mesh>>;
    /// A rough mesh of `model`, for finding which bodies may clash before meshing them
    /// precisely: its bounds may be off by the reader's error. Defaults to the precise mesh.
    fn rough(&self, model: &ModelRef) -> Option<Arc<Mesh>> {
        self.mesh(model)
    }
    fn status(&self, model: &ModelRef) -> ModelStatus {
        self.mesh(model).map_or(ModelStatus::Unavailable, ModelStatus::Ready)
    }
    /// Called before a build with every model it will ask for, so slow ones can be read
    /// together (STEP files in parallel) instead of one at a time.
    fn prefetch(&self, _models: &[ModelRef]) {}
    /// [`Models::prefetch`] for [`Models::rough`].
    fn prefetch_rough(&self, _models: &[ModelRef]) {}
}

/// No models at all: every body is generated.
pub struct NoModels;

impl Models for NoModels {
    fn mesh(&self, _: &ModelRef) -> Option<Arc<Mesh>> {
        None
    }
}

/// How a component's body was made.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// From its 3D model.
    Model(ModelRef),
    /// The model is loading in the background.
    Loading,
    /// Extruded from the footprint's body outlines, courtyard or pads.
    Generated { from: &'static str },
}

/// One component in 3D: what it is made of, how tall it stands and its mesh pieces in colour.
pub struct Body3d {
    pub designator: String,
    pub source: Source,
    /// Height above the board surface, mm.
    pub height: f64,
    pub bottom: bool,
    pub pieces: Vec<(Rgb, Mesh)>,
}

/// [`Source::Generated`] from the outlines of the bodies the part holds.
const OUTLINES: &str = "body outline";

pub(crate) const PLASTIC: Rgb = Rgb(38, 38, 42);
const CERAMIC: Rgb = Rgb(196, 168, 122);
const RESISTOR: Rgb = Rgb(30, 30, 32);
const METAL: Rgb = Rgb(200, 202, 206);
const TIN: Rgb = Rgb(214, 214, 218);
const GOLD: Rgb = Rgb(222, 184, 92);
const LED: Rgb = Rgb(236, 240, 228);
const BUTTON: Rgb = Rgb(70, 70, 76);

/// The models a component shows, each with the body that places it: every one its footprint's
/// bodies hold, else a KiCad stock model for a KiCad-named chip footprint.
pub fn models_of(c: &Component) -> Vec<(ModelRef, Option<&pcb::Body>)> {
    let held = |b: &pcb::Body| b.model.map(ModelRef::Embedded).or_else(|| (!b.file.is_empty()).then(|| ModelRef::Path(b.file.clone())));
    let own: Vec<_> = c.footprint.bodies.iter().filter_map(|b| held(b).map(|r| (r, Some(b)))).collect();
    if !own.is_empty() {
        return own;
    }
    let p = coppercraft_model::param(&c.params, "3D Model").or_else(|| coppercraft_model::param(&c.params, "Model3D")).map(str::to_string);
    p.or_else(|| coppercraft_kicad::models::model_path(&c.footprint.name)).map(|p| (ModelRef::Path(p), None)).into_iter().collect()
}

/// A package's body height in mm from the component's `Height` parameter, else its footprint
/// name, else 1 mm for surface mount and 5 mm through hole.
pub fn default_height(c: &Component) -> f64 {
    if let Some(h) = coppercraft_model::param(&c.params, "Height").and_then(length_mm) {
        return h;
    }
    let n = c.footprint.name.to_ascii_uppercase();
    let has = |s: &str| n.contains(s);
    let th = c.footprint.items.iter().any(|i| matches!(&i.kind, Kind::Pad(p) if p.hole.is_some()));
    for (code, h) in [("0201", 0.3), ("0402", 0.35), ("0603", 0.5), ("0805", 0.6), ("1206", 0.65), ("1210", 0.65), ("2010", 0.65), ("2512", 0.65)] {
        if has(code) && !th {
            return h;
        }
    }
    let xtal = has("XTAL") || has("CRYSTAL");
    if xtal && (has("HC49") || has("HC-49")) {
        if th { 3.5 } else { 4.0 }
    } else if xtal {
        if has("5032") { 1.2 } else if has("2520") { 0.65 } else if has("2016") { 0.55 } else { 0.8 }
    } else if has("TO-263") || has("D2PAK") {
        4.4
    } else if has("TO-252") || has("DPAK") {
        2.3
    } else if has("SOT-223") || has("SOT223") {
        1.7
    } else if has("SOT-23") || has("SOT23") || has("SC-70") || has("SOT-363") {
        1.1
    } else if has("TSSOP") || has("MSOP") || has("SSOP") {
        1.1
    } else if has("SOIC") || has("SO-") {
        1.75
    } else if has("QFN") || has("DFN") {
        0.9
    } else if has("QFP") {
        1.6
    } else if has("USB_C") || has("USB-C") || has("TYPE-C") {
        3.2
    } else if has("USB_A") || has("USB-A") || has("TYPE-A") {
        5.7
    } else if has("USB") {
        3.5
    } else if has("SW_PUSH") || has("TACT") {
        4.3
    } else if has("HEADER") || has("PINHEADER") || has("PIN_HEADER") || has("HDR") {
        8.5
    } else if th {
        5.0
    } else {
        1.0
    }
}

/// `"1.2mm"`, `"1.2"` (mm) or `"50mil"` in millimetres.
pub(crate) fn length_mm(s: &str) -> Option<f64> {
    let s = s.trim().to_ascii_lowercase();
    if let Some(v) = s.strip_suffix("mil") {
        return v.trim().parse::<f64>().ok().map(|v| v * 0.0254);
    }
    s.trim_end_matches("mm").trim().parse().ok().filter(|v: &f64| *v > 0.0 && *v < 100.0)
}

/// A footprint-frame point and height to board space: the component's turn and side, `base` the
/// board face it stands on and `bottom` whether it hangs below.
pub struct Frame {
    pl: coppercraft_geom::Placement,
    base: f64,
    bottom: bool,
    /// From face to face, mm: how far a through-hole lead goes to reach the other side.
    through: f64,
}

impl Frame {
    pub fn new(c: &Component, top: f64, bottom_face: f64) -> Frame {
        let bottom = c.placement.mirror;
        Frame { pl: c.placement.xf(), base: if bottom { bottom_face } else { top }, bottom, through: top - bottom_face }
    }
    /// A footprint-frame point (mm) at height `h` above the board face.
    pub fn p(&self, v: Vec3) -> Vec3 {
        let q = self.pl.apply(pt((v.x * 1e6).round() as i64, (v.y * 1e6).round() as i64));
        let x = (q.x as f64) / 1e6;
        let y = (q.y as f64) / 1e6;
        Vec3::new(x, y, if self.bottom { self.base - v.z } else { self.base + v.z })
    }
    /// A footprint-frame direction to board space (exact, no rounding).
    pub fn n(&self, v: Vec3) -> Vec3 {
        let (vx, vy) = if self.pl.mirror { (-v.x, v.y) } else { (v.x, v.y) };
        let (s, c) = self.pl.rotation.to_radians().sin_cos();
        Vec3::new(vx * c - vy * s, vx * s + vy * c, if self.bottom { -v.z } else { v.z })
    }
    /// Whether mapping flips handedness (bottom side): triangles turn over.
    pub fn flips(&self) -> bool {
        self.bottom
    }
}

/// Footprint-local pads (the footprint's own frame, nm).
fn pads(c: &Component) -> Vec<&pcb::Pad> {
    c.footprint.items.iter().filter_map(|i| match &i.kind {
        Kind::Pad(p) => Some(p),
        _ => None,
    }).collect()
}

pub(crate) fn pad_box(p: &pcb::Pad) -> Rect {
    coppercraft_render::pad_outline(p.at, p.angle, p.shape, p.size).into_iter().collect()
}

/// The courtyard's extent in the footprint frame (Mechanical 15), if drawn.
pub fn courtyard(fp: &pcb::Footprint) -> Rect {
    let mut r = Rect::EMPTY;
    for i in &fp.items {
        match &i.kind {
            Kind::Track { layer, a, b, .. } if layer.is_courtyard() => {
                r.add(*a);
                r.add(*b);
            }
            Kind::Arc { layer, arc, .. } if layer.is_courtyard() => arc.flatten(10_000).into_iter().for_each(|p| r.add(p)),
            Kind::Region { layer, polygon, .. } if layer.is_courtyard() => polygon.outline.iter().for_each(|p| r.add(*p)),
            _ => {}
        }
    }
    r
}

fn rect_mm(r: Rect, shrink: f64) -> (f64, f64, f64, f64) {
    let (x0, y0, x1, y1) = (mm(r.min.x) + shrink, mm(r.min.y) + shrink, mm(r.max.x) - shrink, mm(r.max.y) - shrink);
    if x1 - x0 < 0.1 || y1 - y0 < 0.1 {
        let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        return (cx - 0.25, cy - 0.25, cx + 0.25, cy + 0.25);
    }
    (x0, y0, x1, y1)
}

/// Pieces in the footprint frame, then mapped to the board.
struct Local {
    pieces: Vec<(Rgb, Builder)>,
}

impl Local {
    /// The pieces in board space.
    fn on_board(self, frame: &Frame) -> Vec<(Rgb, Mesh)> {
        self.pieces.into_iter().map(|(col, b)| {
            let mut out = Builder::default();
            out.append(&b.mesh, |p| frame.p(p), |n| frame.n(n), frame.flips());
            (col, out.mesh)
        }).collect()
    }
    fn piece(&mut self, col: Rgb) -> &mut Builder {
        if let Some(i) = self.pieces.iter().position(|(c, _)| *c == col) {
            return &mut self.pieces[i].1;
        }
        self.pieces.push((col, Builder::default()));
        &mut self.pieces.last_mut().expect("just pushed").1
    }
    fn cuboid(&mut self, col: Rgb, x0: f64, y0: f64, z0: f64, x1: f64, y1: f64, z1: f64) {
        self.piece(col).cuboid(Vec3::new(x0.min(x1), y0.min(y1), z0), Vec3::new(x0.max(x1), y0.max(y1), z1));
    }
    /// An upright cylinder at `c` (mm).
    fn cylinder(&mut self, col: Rgb, c: (f64, f64), r: f64, z0: f64, z1: f64) {
        let ring = geo::circle((c.0 * 1e6, c.1 * 1e6), r * 1e6);
        self.piece(col).prism(&vec![vec![ring]], z0, z1);
    }
    /// A convex profile in (across, z), counter-clockwise, swept along X (`along_x`) or Y from
    /// `a0` to `a1`, closed at both ends.
    fn sweep(&mut self, col: Rgb, profile: &[(f64, f64)], a0: f64, a1: f64, along_x: bool) {
        let (a0, a1) = (a0.min(a1), a0.max(a1));
        let p = |u: f64, a: f64, z: f64| if along_x { Vec3::new(a, u, z) } else { Vec3::new(u, a, z) };
        let b = self.piece(col);
        let n = profile.len();
        for k in 0..n {
            let ((u, z), (u2, z2)) = (profile[k], profile[(k + 1) % n]);
            let len = (u2 - u).hypot(z2 - z);
            if len < 1e-9 {
                continue;
            }
            let (nu, nz) = ((z2 - z) / len, -(u2 - u) / len);
            b.quad(p(u, a0, z), p(u2, a0, z2), p(u2, a1, z2), p(u, a1, z), p(nu, 0.0, nz));
        }
        for (a, s) in [(a0, -1.0), (a1, 1.0)] {
            for k in 1..n.saturating_sub(1) {
                let (q0, q1, q2) = (profile[0], profile[k], profile[k + 1]);
                b.tri(p(q0.0, a, q0.1), p(q1.0, a, q1.1), p(q2.0, a, q2.1), p(0.0, s, 0.0));
            }
        }
    }
}

/// The outlines of `bodies`, each from its standoff up to its height (`h` where it has none).
fn extrude<'b>(l: &mut Local, bodies: impl IntoIterator<Item = &'b pcb::Body>, h: f64) {
    for b in bodies.into_iter().filter(|b| b.outline.len() > 2) {
        let mut cs = vec![];
        geo::polygon(&b.outline, &[], &mut cs);
        let colour = coppercraft_model::param(&b.params, "BODYCOLOR3D").and_then(altium_colour).unwrap_or(PLASTIC);
        let top = if b.height > 0 { mm(b.height) } else { h };
        l.piece(colour).prism(&geo::union(&cs), mm(b.standoff), top.max(mm(b.standoff) + 0.05));
    }
}

/// The generated body of a component in its footprint frame, mm, z up from the board face.
/// `through` is the board's thickness, face to face: through-hole leads come out 1.2 mm past
/// the far face.
fn generate(c: &Component, h: f64, through: f64) -> (Local, &'static str) {
    let mut l = Local { pieces: vec![] };
    let ps = pads(c);
    let name = c.footprint.name.to_ascii_uppercase();
    // Footprint body outlines (Altium 3D bodies without a model).
    if c.footprint.bodies.iter().any(|b| b.outline.len() > 2) {
        extrude(&mut l, &c.footprint.bodies, h);
        return (l, OUTLINES);
    }
    let smd: Vec<&&pcb::Pad> = ps.iter().filter(|p| p.hole.is_none()).collect();
    let has = |s: &str| name.contains(s);
    if (has("XTAL") || has("CRYSTAL")) && !ps.is_empty() {
        crystal(&mut l, c, &ps, h, has("HC49") || has("HC-49"), through);
        return (l, "crystal");
    }
    let power = has("SOT-223") || has("SOT223") || has("TO-252") || has("DPAK") || has("TO-263") || has("D2PAK");
    if power && smd.len() >= 3 && smd.len() == ps.len() {
        power_tab(&mut l, &smd, h);
        return (l, "pads");
    }
    // A two-terminal chip: a body between the pads with metal end caps.
    if ps.len() == 2 && smd.len() == 2 && ps[0].name != ps[1].name {
        let (a, b) = (ps[0].at, ps[1].at);
        let (dx, dy) = (mm(b.x - a.x), mm(b.y - a.y));
        let span = dx.hypot(dy);
        if span > 0.05 {
            let along_x = dx.abs() >= dy.abs();
            let pw = if along_x { mm(ps[0].size.y.min(ps[0].size.x.max(ps[0].size.y))) } else { mm(ps[0].size.x) };
            let pw = if along_x { pw.min(mm(pad_box(ps[0]).height())) } else { pw.min(mm(pad_box(ps[0]).width())) };
            let (len, wid) = (span * 1.03, pw * 0.85);
            let (cx, cy) = (mm(a.x + b.x) / 2.0, mm(a.y + b.y) / 2.0);
            let cap = (len * 0.2).min(0.5);
            let (hl, hw) = (len / 2.0, wid / 2.0);
            let led = name.starts_with("LED");
            let body = if led { LED } else if name.starts_with("R_") { RESISTOR } else { CERAMIC };
            let mut boxes = |col: Rgb, u0: f64, u1: f64, z1: f64| {
                if along_x {
                    l.cuboid(col, cx + u0, cy - hw, 0.0, cx + u1, cy + hw, z1);
                } else {
                    l.cuboid(col, cx - hw, cy + u0, 0.0, cx + hw, cy + u1, z1);
                }
            };
            boxes(TIN, -hl, -hl + cap, h);
            boxes(body, -hl + cap, hl - cap, if led { h * 0.6 } else { h * 0.98 });
            boxes(TIN, hl - cap, hl, h);
            if led {
                // A clear dome over a body: a lens block above the middle.
                boxes(Rgb(250, 250, 236), -hl + cap, hl - cap, h);
            }
            return (l, "pads");
        }
    }
    let court = courtyard(&c.footprint);
    let pad_ext: Rect = ps.iter().flat_map(|p| [pad_box(p).min, pad_box(p).max]).collect();
    let th: Vec<&&pcb::Pad> = ps.iter().filter(|p| p.hole.is_some()).collect();
    let header = ["HEADER", "PINHEADER", "PIN_HEADER", "HDR"].iter().any(|s| name.contains(s));
    if header && !th.is_empty() {
        // A pin header: a plastic strip 2.5 mm tall with square gold posts up to the height.
        let ext = if court.is_empty() { pad_ext } else { court };
        let (x0, y0, x1, y1) = rect_mm(ext, 0.2);
        l.cuboid(PLASTIC, x0, y0, 0.0, x1, y1, 2.5_f64.min(h));
        for p in &th {
            let (x, y) = (mm(p.at.x), mm(p.at.y));
            l.cuboid(GOLD, x - 0.32, y - 0.32, -through - 1.4, x + 0.32, y + 0.32, h);
        }
        return (l, "header");
    }
    let (ext, from, shrink) = if !court.is_empty() { (court, "courtyard", 0.25) } else { (pad_ext, "pads", 0.0) };
    if ext.is_empty() {
        let (x, y) = (0.0, 0.0);
        l.cuboid(PLASTIC, x - 0.5, y - 0.5, 0.0, x + 0.5, y + 0.5, h);
        return (l, "origin");
    }
    let (mut x0, mut y0, mut x1, mut y1) = rect_mm(ext, shrink);
    let no_leads = has("QFN") || has("DFN") || has("SON") || has("LGA") || has("BGA");
    // Packages with gull-wing leads or pads under the edge: the moulded body sits inside the
    // rows of pads, and each lead is drawn from the body's side down to its pad.
    let leaded = smd.len() >= 3 && th.is_empty() && !has("USB") && !has("SW");
    if leaded {
        let pe = pad_ext;
        let (w, hgt) = (mm(pe.width()), mm(pe.height()));
        let inner: Rect = smd.iter().map(|p| p.at).collect();
        let (iw, ih) = (mm(inner.width()), mm(inner.height()));
        let (cx, cy) = (mm(pe.min.x + pe.max.x) / 2.0, mm(pe.min.y + pe.max.y) / 2.0);
        // A gull-wing pad is long the way its lead runs: most pads wider than tall means rows
        // left and right.
        let wide = smd.iter().filter(|p| pad_box(p).width() > pad_box(p).height()).count();
        let four_sides = has("QFP") || has("QFN") || has("LGA") || has("BGA");
        if four_sides {
            (x0, y0, x1, y1) = rect_mm(if court.is_empty() { pe } else { court }, if court.is_empty() { 0.0 } else { 0.35 });
            if !no_leads {
                // A QFP's body stops short of its pad rings.
                let inset = smd.iter().map(|p| mm(pad_box(p).width().max(pad_box(p).height()))).fold(0.0, f64::max) + 0.4;
                (x0, y0, x1, y1) = (mm(pe.min.x) + inset, mm(pe.min.y) + inset, mm(pe.max.x) - inset, mm(pe.max.y) - inset);
            }
        } else if no_leads {
            (x0, y0, x1, y1) = rect_mm(if court.is_empty() { pe } else { court }, if court.is_empty() { 0.0 } else { 0.35 });
        } else if wide * 2 >= smd.len() && iw > 0.0 {
            let half = (iw / 2.0 - 0.35).max(0.4);
            (x0, x1, y0, y1) = (cx - half, cx + half, cy - hgt / 2.0 + 0.05, cy + hgt / 2.0 - 0.05);
        } else if ih > 0.0 {
            let half = (ih / 2.0 - 0.35).max(0.4);
            (x0, x1, y0, y1) = (cx - w / 2.0 + 0.05, cx + w / 2.0 - 0.05, cy - half, cy + half);
        }
        if no_leads && let Some((w, d)) = named_size(&name) {
            // The package size in the name (KiCad's `QFN-36-1EP_6x6mm_P0.5mm`) beats the
            // courtyard, which sits beyond the pad toes.
            let (cx, cy) = (mm(pe.min.x + pe.max.x) / 2.0, mm(pe.min.y + pe.max.y) / 2.0);
            (x0, y0, x1, y1) = (cx - w / 2.0, cy - d / 2.0, cx + w / 2.0, cy + d / 2.0);
        }
        if no_leads {
            // QFN and friends: a flat body with its pads showing as metal at the edges; an
            // exposed pad underneath stays hidden.
            l.cuboid(PLASTIC, x0, y0, 0.02, x1, y1, h);
            for p in &smd {
                let (px0, py0, px1, py1) = rect_mm(pad_box(p), 0.0);
                let (pcx, pcy) = ((px0 + px1) / 2.0, (py0 + py1) / 2.0);
                if pcx > x0 + 0.3 && pcx < x1 - 0.3 && pcy > y0 + 0.3 && pcy < y1 - 0.3 {
                    continue;
                }
                l.cuboid(TIN, px0.max(x0 - 0.05), py0.max(y0 - 0.05), 0.0, px1.min(x1 + 0.05), py1.min(y1 + 0.05), 0.2);
            }
        } else {
            l.cuboid(PLASTIC, x0, y0, 0.1, x1, y1, h);
            let (t, knee) = (0.15, (h * 0.4).clamp(0.3, 0.8));
            for p in &smd {
                let (px0, py0, px1, py1) = rect_mm(pad_box(p), 0.0);
                let (pcx, pcy) = ((px0 + px1) / 2.0, (py0 + py1) / 2.0);
                // Which side of the body the pad is on: the lead runs out that way.
                let side = if pcx < x0 { Some((true, -1.0)) } else if pcx > x1 { Some((true, 1.0)) } else if pcy < y0 { Some((false, -1.0)) } else if pcy > y1 { Some((false, 1.0)) } else { None };
                let Some((along_x, sgn)) = side else {
                    l.cuboid(TIN, px0, py0, 0.0, px1, py1, t);
                    continue;
                };
                let edge = match (along_x, sgn < 0.0) {
                    (true, true) => x0,
                    (true, false) => x1,
                    (false, true) => y0,
                    (false, false) => y1,
                };
                gull(&mut l, along_x, sgn, edge, (px0, py0, px1, py1), knee, 0.6);
            }
        }
        pin_one(&mut l, &ps, (x0, y0, x1, y1), h);
        return (l, from);
    }
    let usb_c = has("USB_C") || has("USB-C") || has("TYPE-C") || has("TYPE_C");
    let sw = has("SW_PUSH") || has("TACT") || has("SW-TACT");
    if usb_c {
        // A USB-C receptacle: a rounded metal shell lying on the board, its mouth facing away
        // from the row of signal pads.
        let pc = smd.iter().fold((0.0, 0.0), |a, p| (a.0 + mm(p.at.x), a.1 + mm(p.at.y)));
        let n = smd.len().max(1) as f64;
        let (dx, dy) = ((x0 + x1) / 2.0 - pc.0 / n, (y0 + y1) / 2.0 - pc.1 / n);
        let along_x = dx.abs() > dy.abs();
        let (u0, u1, a0, a1, sgn) = if along_x { (y0, y1, x0, x1, dx.signum()) } else { (x0, x1, y0, y1, dy.signum()) };
        l.sweep(METAL, &stadium(u0, u1, 0.0, h), a0, a1, along_x);
        let mouth = if sgn < 0.0 { a0 } else { a1 };
        l.sweep(Rgb(16, 16, 18), &stadium(u0 + 0.35, u1 - 0.35, 0.35, h - 0.35), mouth - sgn * 0.6, mouth + sgn * 0.01, along_x);
        // The tongue inside the mouth.
        let (tc, tw) = ((u0 + u1) / 2.0, (u1 - u0) * 0.33);
        l.sweep(Rgb(40, 40, 44), &[(tc - tw, h / 2.0 - 0.15), (tc + tw, h / 2.0 - 0.15), (tc + tw, h / 2.0 + 0.15), (tc - tw, h / 2.0 + 0.15)], mouth - sgn * 0.6, mouth + sgn * 0.02, along_x);
        for p in &smd {
            let (px0, py0, px1, py1) = rect_mm(pad_box(p), 0.1);
            l.cuboid(TIN, px0, py0, 0.0, px1, py1, 0.12);
        }
    } else if has("USB") {
        // USB-A and other sockets: a rectangular metal shell whose mouth faces away from the
        // signal contacts, with the contact tongue in the upper half of the opening.
        let sig: Vec<&&pcb::Pad> = ps.iter().filter(|p| p.name.parse::<u32>().is_ok()).collect();
        let n = sig.len().max(1) as f64;
        let pc = sig.iter().fold((0.0, 0.0), |a, p| (a.0 + mm(p.at.x), a.1 + mm(p.at.y)));
        let (dx, dy) = ((x0 + x1) / 2.0 - pc.0 / n, (y0 + y1) / 2.0 - pc.1 / n);
        let along_x = dx.abs() > dy.abs();
        let (u0, u1, a0, a1, sgn) = if along_x { (y0, y1, x0, x1, dx.signum()) } else { (x0, x1, y0, y1, dy.signum()) };
        let mouth = if sgn < 0.0 { a0 } else { a1 };
        let (zb, wall) = ((h - 5.7).max(0.0), 0.5_f64.min((u1 - u0) / 6.0));
        let rect = |u0: f64, u1: f64, z0: f64, z1: f64| vec![(u0, z0), (u1, z0), (u1, z1), (u0, z1)];
        l.sweep(METAL, &rect(u0, u1, zb, h), a0, a1, along_x);
        l.sweep(Rgb(16, 16, 18), &rect(u0 + wall, u1 - wall, zb + wall, h - wall), mouth - sgn * 0.8, mouth + sgn * 0.01, along_x);
        let (tc, tw, tz) = ((u0 + u1) / 2.0, (u1 - u0 - 2.0 * wall) * 0.46, zb + (h - zb) * 0.62);
        l.sweep(Rgb(236, 236, 230), &rect(tc - tw, tc + tw, tz - 0.4, tz + 0.4), mouth - sgn * 0.8, mouth + sgn * 0.02, along_x);
        if zb > 0.0 {
            // Below a raised shell: the plastic block the contacts come down through.
            l.cuboid(PLASTIC, x0 + wall, y0 + wall, 0.0, x1 - wall, y1 - wall, zb);
        }
    } else if sw {
        // A tact switch: a square base, its metal top plate and a round plunger.
        let tc = if th.is_empty() { ((x0 + x1) / 2.0, (y0 + y1) / 2.0) } else {
            let s = th.iter().fold((0.0, 0.0), |a, p| (a.0 + mm(p.at.x), a.1 + mm(p.at.y)));
            (s.0 / th.len() as f64, s.1 / th.len() as f64)
        };
        let side = if has("6MM") || has("6X6") { 6.0 } else { (x1 - x0).min(y1 - y0) };
        let (bx0, by0, bx1, by1) = (tc.0 - side / 2.0, tc.1 - side / 2.0, tc.0 + side / 2.0, tc.1 + side / 2.0);
        let base = h * 0.6;
        l.cuboid(PLASTIC, bx0, by0, 0.0, bx1, by1, base);
        l.cuboid(METAL, bx0 + 0.1, by0 + 0.1, base, bx1 - 0.1, by1 - 0.1, base + 0.15);
        l.cylinder(BUTTON, tc, side * 0.29, base + 0.15, h);
    } else {
        l.cuboid(PLASTIC, x0, y0, 0.0, x1, y1, h);
    }
    for p in &th {
        lead(&mut l, p, through);
    }
    (l, from)
}

/// A through-hole pad's lead: round in a round hole and a flat oval in a slot, 70 % across the
/// hole, from 1.2 mm past the far face to 0.2 mm above the near one. A non-plated hole holds no
/// lead, so its hole is seen through.
fn lead(l: &mut Local, p: &pcb::Pad, through: f64) {
    let Some(h) = &p.hole else { return };
    if !h.plated {
        return;
    }
    let (z0, z1, k) = (-through - 1.2, 0.2, 0.7);
    let r = h.diameter as f64 / 2.0 * k;
    let (a, b) = coppercraft_shapes::hole_ends(p.at, p.angle, h);
    if a == b {
        let ring = geo::hole_circle((p.at.x as f64, p.at.y as f64), r);
        l.piece(TIN).prism(&vec![vec![ring]], z0, z1);
        return;
    }
    let scale = |q: Point| pt((p.at.x as f64 + (q.x - p.at.x) as f64 * k).round() as i64, (p.at.y as f64 + (q.y - p.at.y) as f64 * k).round() as i64);
    let mut ring = vec![];
    geo::hole_capsule(scale(a), scale(b), r, &mut ring);
    l.piece(TIN).prism(&geo::union(&ring), z0, z1);
}

/// A gull-wing lead from the body's side at `edge` out to its pad (mm, footprint frame): the
/// shoulder at `knee`, the drop and the foot on the pad. `along_x` and `sgn` give the way the
/// lead runs out of the body; it is `frac` of the pad's width.
fn gull(l: &mut Local, along_x: bool, sgn: f64, edge: f64, (px0, py0, px1, py1): (f64, f64, f64, f64), knee: f64, frac: f64) {
    let t = 0.15;
    let (outer, v0, v1, len) = if along_x {
        (if sgn < 0.0 { px0 } else { px1 }, py0, py1, px1 - px0)
    } else {
        (if sgn < 0.0 { py0 } else { py1 }, px0, px1, py1 - py0)
    };
    let (vc, wv) = ((v0 + v1) / 2.0, (v1 - v0) * frac);
    let (v0, v1) = (vc - wv / 2.0, vc + wv / 2.0);
    let mut foot_in = outer - sgn * (len * 0.6).max(0.2);
    if sgn * (foot_in - edge) < 2.0 * t {
        foot_in = edge + sgn * 2.0 * t;
    }
    let mut lead = |u0: f64, u1: f64, z0: f64, z1: f64| {
        if along_x { l.cuboid(TIN, u0, v0, z0, u1, v1, z1) } else { l.cuboid(TIN, v0, u0, z0, v1, u1, z1) }
    };
    lead(foot_in, outer - sgn * 0.05, 0.0, t);
    lead(foot_in, foot_in + sgn * t, 0.0, knee + t);
    lead(edge, foot_in + sgn * t, knee, knee + t);
}

/// A power package with a tab (SOT-223, DPAK, D2PAK): the pins in a row on one side, the
/// biggest pad the tab on the other. A SOT-223's tab is a wide lead like the pins; a DPAK's is
/// the metal slug under the body, showing past its back edge.
fn power_tab(l: &mut Local, smd: &[&&pcb::Pad], h: f64) {
    let area = |p: &pcb::Pad| pad_box(p).width() as f64 * pad_box(p).height() as f64;
    let ti = (0..smd.len()).max_by(|a, b| area(smd[*a]).total_cmp(&area(smd[*b]))).unwrap_or(0);
    let tab = rect_mm(pad_box(smd[ti]), 0.0);
    let pins: Vec<(f64, f64, f64, f64)> = smd.iter().enumerate().filter(|(i, _)| *i != ti).map(|(_, p)| rect_mm(pad_box(p), 0.0)).collect();
    let n = pins.len().max(1) as f64;
    let pc = pins.iter().fold((0.0, 0.0), |a, r| (a.0 + (r.0 + r.2) / 2.0 / n, a.1 + (r.1 + r.3) / 2.0 / n));
    let tc = ((tab.0 + tab.2) / 2.0, (tab.1 + tab.3) / 2.0);
    let along_x = (tc.0 - pc.0).abs() >= (tc.1 - pc.1).abs();
    let sgn = if along_x { (tc.0 - pc.0).signum() } else { (tc.1 - pc.1).signum() };
    // s runs from the pins towards the tab, v across.
    let sv = |r: (f64, f64, f64, f64)| if along_x { (sgn * r.0, sgn * r.2, r.1, r.3) } else { (sgn * r.1, sgn * r.3, r.0, r.2) };
    let span = |r: (f64, f64, f64, f64)| {
        let (a, b, v0, v1) = sv(r);
        (a.min(b), a.max(b), v0, v1)
    };
    let pin_in = pins.iter().map(|r| span(*r).1).fold(f64::MIN, f64::max);
    let (tab_in, tab_out, tv0, tv1) = span(tab);
    let (v0, v1) = pins.iter().map(|r| span(*r)).fold((tv0, tv1), |(a, b), r| (a.min(r.2), b.max(r.3)));
    let slug = tab_out - tab_in > 4.0;
    let s0 = pin_in + 0.4;
    let s1 = (if slug { tab_out - 1.9 } else { tab_in - 0.4 }).max(s0 + 0.8);
    let cub = |l: &mut Local, col: Rgb, (a, b): (f64, f64), (c, d): (f64, f64), z0: f64, z1: f64| {
        if along_x { l.cuboid(col, sgn * a, c, z0, sgn * b, d, z1) } else { l.cuboid(col, c, sgn * a, z0, d, sgn * b, z1) }
    };
    cub(l, PLASTIC, (s0, s1), (v0 - 0.2, v1 + 0.2), if slug { 0.0 } else { 0.1 }, h);
    let knee = if slug { 0.5 } else { (h * 0.4).clamp(0.3, 0.8) };
    for r in &pins {
        gull(l, along_x, -sgn, sgn * s0, *r, knee, 0.6);
    }
    if slug {
        let w = (tv1 - tv0) * 0.9;
        let vc = (tv0 + tv1) / 2.0;
        cub(l, METAL, (s1 - 0.6, tab_out - 0.4), (vc - w / 2.0, vc + w / 2.0), 0.0, 0.5);
    } else {
        gull(l, along_x, sgn, sgn * s1, tab, knee, 0.85);
    }
}

/// A crystal: an HC-49 oval metal can (on a plastic base when surface mount), or a ceramic SMD
/// package with a metal lid (3225, 2520, 5032).
fn crystal(l: &mut Local, c: &Component, ps: &[&pcb::Pad], h: f64, hc49: bool, through: f64) {
    let court = courtyard(&c.footprint);
    let pad_ext: Rect = ps.iter().flat_map(|p| [pad_box(p).min, pad_box(p).max]).collect();
    let (x0, y0, x1, y1) = if court.is_empty() { rect_mm(pad_ext, 0.0) } else { rect_mm(court, 0.25) };
    let th = ps.iter().any(|p| p.hole.is_some());
    if hc49 {
        let (w, d) = (x1 - x0, y1 - y0);
        let r = w.min(d) / 2.0;
        let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let nm = |v: f64| (v * 1e6).round() as i64;
        let (a, b) = if w >= d { (pt(nm(x0 + r), nm(cy)), pt(nm(x1 - r), nm(cy))) } else { (pt(nm(cx), nm(y0 + r)), pt(nm(cx), nm(y1 - r))) };
        let base = if th { 0.0 } else { (h * 0.15).min(0.6) };
        if !th {
            l.cuboid(PLASTIC, x0, y0, 0.0, x1, y1, base);
        }
        let mut can = vec![];
        geo::capsule(a, b, r * 1e6 * if th { 1.0 } else { 0.92 }, &mut can);
        l.piece(METAL).prism(&geo::union(&can), base, h);
        for p in ps {
            if th {
                let (x, y) = (mm(p.at.x), mm(p.at.y));
                l.cylinder(TIN, (x, y), 0.22, -through - 1.2, 0.2);
            } else {
                let (px0, py0, px1, py1) = rect_mm(pad_box(p), 0.1);
                l.cuboid(TIN, px0, py0, 0.0, px1, py1, 0.12);
            }
        }
    } else {
        let lid = h * 0.45;
        l.cuboid(CERAMIC, x0, y0, 0.0, x1, y1, lid);
        let inset = ((x1 - x0).min(y1 - y0) * 0.06).max(0.08);
        l.cuboid(METAL, x0 + inset, y0 + inset, lid, x1 - inset, y1 - inset, h);
        for p in ps.iter().filter(|p| p.hole.is_none()) {
            let (px0, py0, px1, py1) = rect_mm(pad_box(p), 0.15);
            l.cuboid(TIN, px0.max(x0 - 0.05), py0.max(y0 - 0.05), 0.0, px1.min(x1 + 0.05), py1.min(y1 + 0.05), 0.15);
        }
    }
}

/// A stadium (rounded ends left and right) from `u0` to `u1` and `z0` to `z1`, counter-clockwise.
fn stadium(u0: f64, u1: f64, z0: f64, z1: f64) -> Vec<(f64, f64)> {
    let r = ((z1 - z0) / 2.0).min((u1 - u0) / 2.0);
    let zc = (z0 + z1) / 2.0;
    let n = 10;
    let mut out = vec![];
    for (cu, a0) in [(u1 - r, -std::f64::consts::FRAC_PI_2), (u0 + r, std::f64::consts::FRAC_PI_2)] {
        for i in 0..=n {
            let a = a0 + std::f64::consts::PI * i as f64 / n as f64;
            out.push((cu + r * a.cos(), zc + r * a.sin()));
        }
    }
    out
}

/// A pin-1 mark on a package's top: a small dimple in the corner nearest pad 1.
fn pin_one(l: &mut Local, ps: &[&pcb::Pad], (x0, y0, x1, y1): (f64, f64, f64, f64), h: f64) {
    let Some(p) = ps.iter().find(|p| p.name == "1") else { return };
    let (px, py) = (mm(p.at.x), mm(p.at.y));
    let r = ((x1 - x0).min(y1 - y0) * 0.1).clamp(0.12, 0.5);
    let m = r * 1.8;
    let (cx, cy) = (if px < (x0 + x1) / 2.0 { x0 + m } else { x1 - m }, if py < (y0 + y1) / 2.0 { y0 + m } else { y1 - m });
    if x1 - x0 > 4.0 * r && y1 - y0 > 4.0 * r {
        l.cylinder(Rgb(78, 78, 84), (cx, cy), r, h, h + 0.01);
    }
}

/// Altium's BODYCOLOR3D, a decimal BGR integer.
fn altium_colour(s: &str) -> Option<Rgb> {
    let v: u32 = s.trim().parse().ok()?;
    Some(Rgb((v & 0xFF) as u8, ((v >> 8) & 0xFF) as u8, ((v >> 16) & 0xFF) as u8))
}

/// A model's placement in the footprint frame (mm), once it is sized ([`scaled`]): Altium's model
/// rotation about X, Y and Z, then the turn on the board, then the offset and height above the layer.
fn model_xf(body: Option<&pcb::Body>) -> impl Fn(Vec3) -> Vec3 + Clone {
    // An explicit placement offsets the STEP origin. The body standoff describes
    // its underside and is the placement fallback for bodies without that transform.
    let pl = body.map(pcb::Body::model_place).unwrap_or_default();
    let [rx, ry, rz] = pl.rotation.map(f64::to_radians);
    let a = pl.angle.to_radians();
    let (ox, oy, dz) = (mm(pl.offset.x), mm(pl.offset.y), mm(pl.dz));
    move |v: Vec3| {
        let (s, c) = rx.sin_cos();
        let v = Vec3::new(v.x, v.y * c - v.z * s, v.y * s + v.z * c);
        let (s, c) = ry.sin_cos();
        let v = Vec3::new(v.x * c + v.z * s, v.y, -v.x * s + v.z * c);
        let (s, c) = (rz + a).sin_cos();
        let v = Vec3::new(v.x * c - v.y * s, v.x * s + v.y * c, v.z);
        Vec3::new(v.x + ox, v.y + oy, v.z + dz)
    }
}

/// A mesh sized along its own axes, so the map that places it stays rigid.
fn scaled(m: &Mesh, [x, y, z]: [f64; 3]) -> Mesh {
    use solidcraft_viewport::vec::Vec3Ops;
    // A normal shrinks where its surface grows; an odd number of mirrored axes turns triangles over.
    let normal = |n: Vec3| Vec3::new(n.x / x, n.y / y, n.z / z).normalized().unwrap_or(n);
    let mut out = m.clone();
    out.positions.iter_mut().for_each(|p| *p = Vec3::new(p.x * x, p.y * y, p.z * z));
    out.normals.iter_mut().for_each(|n| *n = normal(*n));
    if x * y * z < 0.0 {
        out.triangles.iter_mut().for_each(|t| t.swap(1, 2));
    }
    out
}

/// A component's body in board space (mm): every model it has that can be read, else a body
/// made from its footprint.
pub fn body(c: &Component, frame: &Frame, models: &dyn Models) -> Body3d {
    body_of(c, frame, &placed(c, frame, models))
}

fn body_of(c: &Component, frame: &Frame, placed: &[Placed]) -> Body3d {
    let Some(first) = placed.first() else { return generated(c, frame) };
    let pieces = placed.iter().map(|pl| {
        let mut out = Builder::default();
        out.append(&pl.mesh, |p| pl.xf.p(p), |n| pl.xf.d(n), pl.xf.flips());
        (pl.colour, out.mesh)
    }).collect();
    Body3d { designator: c.designator.clone(), source: Source::Model(first.model.clone()), height: tallest(placed), bottom: frame.bottom, pieces }
}

/// How far the models of a part reach above the board, mm.
pub(crate) fn tallest(placed: &[Placed]) -> f64 {
    placed.iter().map(|p| p.height).fold(0.0, f64::max)
}

/// A component's model and where it goes: the mesh as read (sized, if its placement says so), in
/// the model's own frame, and the map from there to board space, so parts that share a model share its mesh too.
pub struct Placed {
    pub model: ModelRef,
    pub mesh: Arc<Mesh>,
    pub xf: Xf,
    pub colour: Rgb,
    /// Height above the board surface, mm.
    pub height: f64,
}

/// The component's models placed on the board, those that can be read.
pub fn placed(c: &Component, frame: &Frame, models: &dyn Models) -> Vec<Placed> {
    models_of(c).into_iter().filter_map(|(r, b)| models.mesh(&r).map(|mesh| place(c, frame, r, b, mesh))).collect()
}

pub(crate) fn place(c: &Component, frame: &Frame, r: ModelRef, b: Option<&pcb::Body>, mesh: Arc<Mesh>) -> Placed {
    let mxf = model_xf(b);
    let mesh = match b.and_then(|b| b.placement).filter(pcb::ModelPlacement::scaled) {
        Some(pl) => Arc::new(scaled(&mesh, pl.scale)),
        None => mesh,
    };
    // Measured over a metre so the nanometre rounding of board points does not show.
    let at = |v: Vec3| frame.p(mxf(v));
    let o = at(Vec3::new(0.0, 0.0, 0.0));
    let col = |e: Vec3| {
        let q = at(Vec3::new(e.x * 1000.0, e.y * 1000.0, e.z * 1000.0));
        Vec3::new((q.x - o.x) / 1000.0, (q.y - o.y) / 1000.0, (q.z - o.z) / 1000.0)
    };
    let xf = Xf { cols: [col(Vec3::X), col(Vec3::Y), col(Vec3::Z)], t: o };
    let height = mesh.positions.iter().map(|p| mxf(*p).z).fold(0.0_f64, f64::max);
    let colour = model_colour(b).unwrap_or_else(|| default_colour(c));
    Placed { model: r, mesh, xf, colour, height }
}

fn default_colour(c: &Component) -> Rgb {
    if c.footprint.name.to_ascii_uppercase().starts_with("R_") { RESISTOR } else { PLASTIC }
}

/// Whether a part with no model and no body of its own has nothing to see: one with no pads and no
/// height given, such as a logo, or a KiCad part that names no model, such as a test point.
fn flat(c: &Component) -> bool {
    let pads = c.footprint.items.iter().any(|i| matches!(i.kind, pcb::Kind::Pad(_)));
    let tall = ["Height", pcb::COMPONENT_HEIGHT].iter().any(|k| coppercraft_model::param(&c.params, k).and_then(length_mm).is_some_and(|h| h > 0.0));
    let printed = !pads && !tall;
    c.footprint.bodies.is_empty() && (printed || c.origin.as_ref().is_some_and(|o| o.is_kicad())) && models_of(c).is_empty()
}

/// The body made from the footprint, for a part with no model (or one that is not read yet).
pub fn generated(c: &Component, frame: &Frame) -> Body3d {
    if flat(c) {
        return Body3d { designator: c.designator.clone(), source: Source::Generated { from: "nothing" }, height: 0.0, bottom: frame.bottom, pieces: vec![] };
    }
    let h = default_height(c);
    let (local, from) = generate(c, h, frame.through);
    let pieces = local.on_board(frame);
    Body3d { designator: c.designator.clone(), source: Source::Generated { from }, height: h, bottom: frame.bottom, pieces }
}

/// Every shape the file gives for a part, and whether each of its bodies has one. The 3D view shows
/// the models alone; here an extruded body beside a model counts too, and so does the outline
/// Altium keeps round an embedded model that cannot be read (it holds all of the model).
pub(crate) fn shapes(c: &Component, frame: &Frame, models: &dyn Models) -> (Vec<Mesh>, bool) {
    // Each model is asked for once: looking one up reads all of its file.
    let mut read: Vec<&pcb::Body> = vec![];
    let placed: Vec<Placed> = models_of(c).into_iter().filter_map(|(r, b)| {
        let mesh = models.mesh(&r)?;
        read.extend(b);
        Some(place(c, frame, r, b, mesh))
    }).collect();
    let body = body_of(c, frame, &placed);
    let mut pieces = body.pieces;
    let own = &c.footprint.bodies;
    let all = match body.source {
        Source::Model(_) => {
            let (rest, none): (Vec<_>, Vec<_>) = own.iter().filter(|b| !read.iter().any(|r| std::ptr::eq(*r, *b))).partition(|b| b.file.is_empty() && b.outline.len() > 2);
            let mut l = Local { pieces: vec![] };
            extrude(&mut l, rest, default_height(c));
            pieces.extend(l.on_board(frame));
            none.is_empty()
        }
        Source::Generated { from: OUTLINES } => own.iter().all(|b| b.outline.len() > 2),
        _ => false,
    };
    (pieces.into_iter().map(|(_, m)| m).collect(), all && !own.is_empty())
}

/// A rigid map: rotation (and mirror) by its columns, then a move.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Xf {
    pub cols: [Vec3; 3],
    pub t: Vec3,
}

impl Xf {
    /// A direction mapped (no move).
    pub fn d(&self, v: Vec3) -> Vec3 {
        let [a, b, c] = self.cols;
        Vec3::new(a.x * v.x + b.x * v.y + c.x * v.z, a.y * v.x + b.y * v.y + c.y * v.z, a.z * v.x + b.z * v.y + c.z * v.z)
    }
    pub fn p(&self, v: Vec3) -> Vec3 {
        let d = self.d(v);
        Vec3::new(d.x + self.t.x, d.y + self.t.y, d.z + self.t.z)
    }
    /// Whether it turns the mesh inside out (a mirror), so triangles turn over.
    pub fn flips(&self) -> bool {
        let [a, b, c] = self.cols;
        a.x * (b.y * c.z - b.z * c.y) - a.y * (b.x * c.z - b.z * c.x) + a.z * (b.x * c.y - b.y * c.x) < 0.0
    }
    /// The way back: rigid, so the inverse of the turn is its transpose.
    pub fn inverse(&self) -> Xf {
        let [a, b, c] = self.cols;
        let r = Xf { cols: [Vec3::new(a.x, b.x, c.x), Vec3::new(a.y, b.y, c.y), Vec3::new(a.z, b.z, c.z)], t: Vec3::new(0.0, 0.0, 0.0) };
        let m = r.d(self.t);
        Xf { t: Vec3::new(-m.x, -m.y, -m.z), ..r }
    }
}

fn model_colour(b: Option<&pcb::Body>) -> Option<Rgb> {
    b.and_then(|b| coppercraft_model::param(&b.params, "BODYCOLOR3D")).and_then(altium_colour)
}

/// The package body size a footprint name gives, as `6x6mm` or `3x3MM` between underscores.
fn named_size(name: &str) -> Option<(f64, f64)> {
    name.split('_').find_map(|t| {
        let (w, d) = t.strip_suffix("mm").or_else(|| t.strip_suffix("MM"))?.split_once(['x', 'X'])?;
        let (w, d) = (w.parse::<f64>().ok()?, d.parse::<f64>().ok()?);
        (w > 0.0 && d > 0.0 && w < 100.0 && d < 100.0).then_some((w, d))
    })
}

#[cfg(test)]
mod placement_tests {
    use super::*;

    #[test]
    fn explicit_step_height_places_the_origin_without_adding_standoff() {
        let mut body = pcb::Body {
            model: None, layer: pcb::Layer::TopOverlay, outline: vec![], height: 5_732_412,
            standoff: 2_000_000, params: vec![], file: String::new(), origin: None,
            placement: Some(pcb::ModelPlacement { rotation: [90.0, 0.0, 90.0], dz: 3_000_000, ..Default::default() }),
        };
        let bottom = Vec3::new(0.0, -1.0, 0.0);
        assert!((model_xf(Some(&body))(bottom).z - 2.0).abs() < 1e-10);
        body.placement = None;
        assert!((model_xf(Some(&body))(Vec3::ZERO).z - 2.0).abs() < 1e-10);
    }
}
