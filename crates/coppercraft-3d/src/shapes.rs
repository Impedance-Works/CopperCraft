//! The bodies of parts with no 3D model, one drawing for each [`Kind`].

use coppercraft_geom::Rect;
use coppercraft_model::pcb::{Component, Pad};
use solidcraft_viewport::Rgb;

use crate::bodies::{BUTTON, CERAMIC, GOLD, LED, Local, METAL, PLASTIC, RESISTOR, TIN, courtyard, lead, named_size, pad_box, rect_mm};
use crate::cases;
use crate::geo::mm;
use crate::kinds::{self, Kind};

/// A part whose kind is not known: a plain grey block.
pub(crate) const NEUTRAL: Rgb = Rgb(128, 131, 136);
const COIL: Rgb = Rgb(74, 74, 78);
const TANTALUM: Rgb = Rgb(212, 158, 66);
const FUSE: Rgb = Rgb(226, 226, 218);
const BAND: Rgb = Rgb(206, 206, 208);
const IVORY: Rgb = Rgb(232, 226, 208);
const SLEEVE: Rgb = Rgb(34, 40, 62);
const AXIAL: Rgb = Rgb(214, 190, 150);
const GLASS: Rgb = Rgb(196, 110, 62);

/// A frame on the part: `u` runs the way `sgn` says along X or Y, `v` across, from `c`.
#[derive(Clone, Copy)]
pub(crate) struct Way {
    pub c: (f64, f64),
    pub along_x: bool,
    pub sgn: f64,
}

impl Way {
    pub fn at(self, u: f64, v: f64) -> (f64, f64) {
        if self.along_x { (self.c.0 + self.sgn * u, self.c.1 + v) } else { (self.c.0 + v, self.c.1 + self.sgn * u) }
    }
    pub fn uv(self, (x, y): (f64, f64)) -> (f64, f64) {
        let (x, y) = (x - self.c.0, y - self.c.1);
        if self.along_x { (self.sgn * x, y) } else { (self.sgn * y, x) }
    }
    /// A rectangle's `(u0, u1, v0, v1)`.
    fn span(self, (x0, y0, x1, y1): (f64, f64, f64, f64)) -> (f64, f64, f64, f64) {
        let (a, b) = (self.uv((x0, y0)), self.uv((x1, y1)));
        (a.0.min(b.0), a.0.max(b.0), a.1.min(b.1), a.1.max(b.1))
    }
    pub fn block(self, l: &mut Local, col: Rgb, (u0, u1): (f64, f64), (v0, v1): (f64, f64), (z0, z1): (f64, f64)) {
        let (a, b) = (self.at(u0, v0), self.at(u1, v1));
        l.cuboid(col, a.0, a.1, z0, b.0, b.1, z1);
    }
    /// A shape in `(u, z)`, drawn out along `v`.
    pub fn side(self, l: &mut Local, col: Rgb, (v0, v1): (f64, f64), ring: &[(f64, f64)]) {
        let (mid, across) = if self.along_x { (self.c.0, self.c.1) } else { (self.c.1, self.c.0) };
        let mut ring: Vec<(f64, f64)> = ring.iter().map(|(u, z)| (mid + self.sgn * u, *z)).collect();
        if self.sgn < 0.0 {
            ring.reverse();
        }
        l.sweep(col, &ring, across + v0, across + v1, !self.along_x);
    }
    /// A shape in `(v, z)`, drawn out along `u`.
    pub fn sweep(self, l: &mut Local, col: Rgb, (u0, u1): (f64, f64), ring: &[(f64, f64)]) {
        let mid = if self.along_x { self.c.1 } else { self.c.0 };
        let ring: Vec<(f64, f64)> = ring.iter().map(|(v, z)| (mid + v, *z)).collect();
        let (a, b) = (self.at(u0, 0.0), self.at(u1, 0.0));
        let (a, b) = if self.along_x { (a.0, b.0) } else { (a.1, b.1) };
        l.sweep(col, &ring, a, b, self.along_x);
    }
    /// A round bar lying along `u` at height `z`.
    fn bar(self, l: &mut Local, col: Rgb, u: (f64, f64), z: f64, r: f64) {
        let ring: Vec<(f64, f64)> = (0..24).map(|i| (i as f64 * std::f64::consts::TAU / 24.0).sin_cos()).map(|(s, c)| (r * c, z + r * s)).collect();
        self.sweep(l, col, u, &ring);
    }
}

pub(crate) fn middle(p: &Pad) -> (f64, f64) {
    (mm(p.at.x), mm(p.at.y))
}

/// Left, bottom, right and top in millimetres.
type Edges = (f64, f64, f64, f64);

/// The part's outline: its courtyard without the margin, else its pads.
fn outline(c: &Component, ps: &[&Pad]) -> Option<(Edges, &'static str)> {
    let court = courtyard(&c.footprint);
    if !court.is_empty() {
        return Some((rect_mm(court, 0.25), "courtyard"));
    }
    let pads: Rect = ps.iter().flat_map(|p| [pad_box(p).min, pad_box(p).max]).collect();
    (!pads.is_empty()).then(|| (rect_mm(pads, 0.0), "pads"))
}

/// The body for the part's kind, and what it was made from. `None` leaves it to the general
/// shapes: packages with leads, sockets and headers, and the plain block.
pub(crate) fn draw(l: &mut Local, c: &Component, ps: &[&Pad], h: f64, through: f64) -> Option<&'static str> {
    let name = c.footprint.name.to_ascii_uppercase();
    let kind = kinds::kind(c);
    let from = match kind {
        Kind::Button => button(l, c, ps, &name, h)?,
        Kind::Plug { side } => plug(l, c, ps, h, side)?,
        Kind::Ffc => flat_cable(l, c, ps, h, name.contains("BACKFLIP"))?,
        Kind::Hdmi => hdmi(l, c, ps, h)?,
        Kind::Chip => cases::draw(l, &name, ps, h)?,
        _ if kinds::lying_header(&name) => lying_header(l, c, ps, &name)?,
        _ => two_ends(l, c, ps, &name, h, kind)?,
    };
    for p in ps.iter().filter(|p| p.hole.is_some()) {
        lead(l, p, through);
    }
    Some(from)
}

/// A part with two different ends.
fn two_ends(l: &mut Local, c: &Component, ps: &[&Pad], name: &str, h: f64, kind: Kind) -> Option<&'static str> {
    let [a, b] = ps else { return None };
    let (pa, pb) = (middle(a), middle(b));
    let (dx, dy) = (pb.0 - pa.0, pb.1 - pa.1);
    let span = dx.hypot(dy);
    if a.name == b.name || span <= 0.05 {
        return None;
    }
    let along_x = dx.abs() >= dy.abs();
    let way = Way { c: ((pa.0 + pb.0) / 2.0, (pa.1 + pb.1) / 2.0), along_x, sgn: 1.0 };
    let band = kinds::banded(name, ps).map(|p| way.uv(middle(p)).0.signum());
    let flat = ps.iter().all(|p| p.hole.is_none());
    if !flat {
        return standing_or_lying(l, way, span, name, h, kind, band);
    }
    let pad = pad_box(a);
    let wide = mm(if along_x { pad.height() } else { pad.width() });
    let coded = ["0201", "0402", "0603", "0805", "1206", "1210", "1812", "2010", "2512"].iter().any(|s| name.contains(s));
    match kind {
        Kind::Resistor => chip(l, way, span, wide, h, RESISTOR),
        Kind::Ceramic => chip(l, way, span, wide, h, CERAMIC),
        Kind::Fuse => chip(l, way, span, wide, h, FUSE),
        Kind::Led => chip(l, way, span, wide, h, LED),
        Kind::Inductor if coded => chip(l, way, span, wide, h, COIL),
        Kind::Inductor => return wound(l, c, ps, way, name, h),
        Kind::Tantalum => {
            let (len, wid, _) = kinds::tantalum_size(name).unwrap_or((span, wide, h));
            moulded(l, way, (len, wid, h), wide, TANTALUM, RESISTOR, band);
        }
        Kind::Diode if name.contains("MELF") => {
            // MiniMELF from Vishay's drawing in 85557 rev. 2.2: 3.5 long, 1.5 across, ends of 0.47.
            let (half, r, end) = if name.contains("MINIMELF") { (1.75, 0.75, 0.47) } else { (span / 2.0 + 0.1, (wide / 2.0).min(span / 4.0), span * 0.12 + 0.1) };
            way.bar(l, GLASS, (-half, half), r, r * 0.94);
            for s in [-1.0, 1.0] {
                way.bar(l, TIN, (s * (half - end), s * half), r, r);
            }
            if let Some(s) = band {
                way.bar(l, PLASTIC, (s * half * 0.42, s * half * 0.62), r, r * 0.97);
            }
        }
        Kind::Diode => {
            let size = kinds::diode_size(name).unwrap_or((span * 0.8, wide, h));
            moulded(l, way, (size.0, size.1, h), wide, PLASTIC, BAND, band);
        }
        Kind::Can => {
            let (d, _) = kinds::can_size(name)?;
            way.block(l, PLASTIC, (-d / 2.0, d / 2.0), (-d / 2.0, d / 2.0), (0.1, (h * 0.12).min(0.8)));
            can(l, way.c, d, (h * 0.12).min(0.8), h, METAL);
            feet(l, ps);
        }
        _ => return None,
    }
    Some("pads")
}

/// A chip with metal end caps; an LED's is a clear lens over its base.
fn chip(l: &mut Local, way: Way, span: f64, wide: f64, h: f64, body: Rgb) {
    let (len, wid) = (span * 1.03, wide * 0.85);
    let (cap, hl, v) = ((len * 0.2).min(0.5), len / 2.0, (-wid / 2.0, wid / 2.0));
    way.block(l, TIN, (-hl, -hl + cap), v, (0.0, h));
    way.block(l, TIN, (hl - cap, hl), v, (0.0, h));
    let inside = (-hl + cap, hl - cap);
    if body == LED {
        way.block(l, LED, inside, v, (0.0, h * 0.6));
        way.block(l, Rgb(250, 250, 236), inside, v, (0.0, h));
    } else {
        way.block(l, body, inside, v, (0.0, h * 0.98));
    }
}

/// A moulded body with its two leads folded under it, and a band at one end.
fn moulded(l: &mut Local, way: Way, (len, wid, h): (f64, f64, f64), pad: f64, body: Rgb, mark: Rgb, band: Option<f64>) {
    let (hl, hw) = (len / 2.0, wid / 2.0);
    way.block(l, body, (-hl, hl), (-hw, hw), (0.1, h));
    let foot = (pad * 0.8).min(wid * 0.8) / 2.0;
    for s in [-1.0, 1.0] {
        way.block(l, TIN, (s * (hl - len * 0.15), s * (hl + 0.15)), (-foot, foot), (0.0, 0.12));
        way.block(l, TIN, (s * hl, s * (hl + 0.15)), (-foot, foot), (0.0, h * 0.5));
    }
    if let Some(s) = band {
        way.block(l, mark, (s * hl * 0.55, s * hl * 0.85), (-hw, hw), (h, h + 0.01));
    }
}

/// A wound inductor: a dark block over its two metal ends.
fn wound(l: &mut Local, c: &Component, ps: &[&Pad], way: Way, name: &str, h: f64) -> Option<&'static str> {
    let (x0, y0, x1, y1) = outline(c, ps)?.0;
    let (w, d) = named_size(name).unwrap_or((x1 - x0, y1 - y0));
    let (hu, hv) = if way.along_x { (w / 2.0, d / 2.0) } else { (d / 2.0, w / 2.0) };
    way.block(l, COIL, (-hu, hu), (-hv, hv), (0.1, h));
    for s in [-1.0, 1.0] {
        way.block(l, TIN, (s * hu * 0.7, s * (hu + 0.05)), (-hv * 0.6, hv * 0.6), (0.0, h * 0.35));
    }
    Some("outline")
}

/// An upright can, its negative side marked.
fn can(l: &mut Local, c: (f64, f64), d: f64, z0: f64, h: f64, colour: Rgb) {
    l.cylinder(colour, c, d / 2.0, z0, h);
    if colour != METAL {
        l.cylinder(METAL, c, d * 0.42, h, h + 0.01);
    }
}

/// A part on two wire leads: a can standing on them, or a body lying between them.
fn standing_or_lying(l: &mut Local, way: Way, span: f64, name: &str, h: f64, kind: Kind, band: Option<f64>) -> Option<&'static str> {
    if kind == Kind::Can {
        can(l, way.c, kinds::can_size(name)?.0, 0.0, h, SLEEVE);
        return Some("pads");
    }
    let (len, d) = kinds::axial_size(name)?;
    let body = match kind {
        Kind::Resistor => AXIAL,
        Kind::Diode if name.contains("DO-35") => GLASS,
        Kind::Diode => PLASTIC,
        _ => return None,
    };
    let r = d / 2.0;
    way.bar(l, body, (-len / 2.0, len / 2.0), r, r);
    if let Some(s) = band.filter(|_| kind == Kind::Diode) {
        way.bar(l, if body == GLASS { PLASTIC } else { BAND }, (s * len * 0.28, s * len * 0.4), r, r + 0.01);
    }
    for s in [-1.0, 1.0] {
        let wire = (d * 0.14).min(0.4);
        way.bar(l, TIN, (s * len / 2.0, s * (span / 2.0 + wire)), r, wire);
        way.block(l, TIN, (s * (span / 2.0 - wire), s * (span / 2.0 + wire)), (-wire, wire), (0.0, r));
    }
    Some("pads")
}

/// The metal feet of a surface mount part, flat on its pads.
fn feet<'a>(l: &mut Local, ps: impl IntoIterator<Item = &'a &'a Pad>) {
    for p in ps.into_iter().filter(|p| p.hole.is_none()) {
        let (x0, y0, x1, y1) = rect_mm(pad_box(p), 0.1);
        l.cuboid(TIN, x0, y0, 0.0, x1, y1, 0.12);
    }
}

/// A push button: a base, its metal top plate and a round plunger.
fn button(l: &mut Local, c: &Component, ps: &[&Pad], name: &str, h: f64) -> Option<&'static str> {
    let ((x0, y0, x1, y1), from) = outline(c, ps)?;
    let n = ps.len().max(1) as f64;
    let sum = ps.iter().map(|p| middle(p)).fold((0.0, 0.0), |a, p| (a.0 + p.0, a.1 + p.1));
    let (cx, cy) = (sum.0 / n, sum.1 / n);
    let (w, d) = if name.contains("6MM") || name.contains("6X6") {
        (6.0, 6.0)
    } else if let Some(size) = named_size(name) {
        size
    } else {
        // The legs of a surface mount one come out past its base, to the middle of their pads.
        let at: Vec<(f64, f64)> = ps.iter().filter(|p| p.hole.is_none()).map(|p| middle(p)).collect();
        let reach = |v: &dyn Fn(&(f64, f64)) -> f64, all: f64| {
            let (lo, hi) = at.iter().map(v).fold((f64::MAX, f64::MIN), |a, v| (a.0.min(v), a.1.max(v)));
            if hi - lo > all * 0.6 { hi - lo } else { all }
        };
        (reach(&|p| p.0, x1 - x0), reach(&|p| p.1, y1 - y0))
    };
    let base = h * 0.6;
    l.cuboid(PLASTIC, cx - w / 2.0, cy - d / 2.0, 0.0, cx + w / 2.0, cy + d / 2.0, base);
    l.cuboid(METAL, cx - w / 2.0 + 0.1, cy - d / 2.0 + 0.1, base, cx + w / 2.0 - 0.1, cy + d / 2.0 - 0.1, base + (h * 0.05).min(0.15));
    l.cylinder(BUTTON, (cx, cy), w.min(d) * 0.29, base, h);
    feet(l, ps);
    Some(from)
}

/// A connector's box: the way to its mouth, its `(u0, u1, v0, v1)` from the back to the mouth, and its
/// contacts.
struct Shell<'a> {
    way: Way,
    at: (f64, f64, f64, f64),
    contacts: Vec<&'a Pad>,
    from: &'static str,
}

fn shell<'a>(c: &Component, ps: &[&'a Pad]) -> Option<Shell<'a>> {
    let contacts: Vec<&Pad> = ps.iter().filter(|p| p.name.parse::<u32>().is_ok()).copied().collect();
    let (x0, y0, x1, y1) = outline(c, ps)?.0;
    let row: Rect = contacts.iter().map(|p| p.at).collect();
    if row.is_empty() {
        return None;
    }
    let along_x = if contacts.len() > 1 { row.height() > row.width() } else { y1 - y0 > x1 - x0 };
    let at = (mm(row.min.x + row.max.x) / 2.0, mm(row.min.y + row.max.y) / 2.0);
    let ahead = if along_x { (x0 + x1) / 2.0 - at.0 } else { (y0 + y1) / 2.0 - at.1 };
    let way = Way { c: at, along_x, sgn: if ahead < 0.0 { -1.0 } else { 1.0 } };
    let mut span = way.span((x0, y0, x1, y1));
    // Surface mount contacts come out behind the housing, which ends at its mounting tabs.
    let tabs: Vec<&&Pad> = ps.iter().filter(|p| p.hole.is_none() && p.name.parse::<u32>().is_err()).collect();
    if contacts.iter().all(|p| p.hole.is_none()) {
        let reach = |p: &Pad| way.span(rect_mm(pad_box(p), 0.0));
        span.0 = contacts.iter().map(|p| reach(p).1).fold(f64::MIN, f64::max);
        if let Some(front) = tabs.iter().map(|p| reach(p).1).reduce(f64::max).filter(|f| *f > span.0 + 0.5) {
            span.1 = front;
        }
        if span.1 < span.0 + 0.5 {
            return None;
        }
    }
    Some(Shell { way, at: span, contacts, from: "outline" })
}

impl Shell<'_> {
    /// Where the contacts are across the connector, each place once.
    fn places(&self) -> Vec<f64> {
        let mut v: Vec<f64> = self.contacts.iter().map(|p| self.way.uv(middle(p)).1).collect();
        v.sort_by(f64::total_cmp);
        v.dedup_by(|a, b| (*a - *b).abs() < 0.05);
        v
    }
}

/// A wire to board plug: an ivory housing open at its mouth, with the posts inside.
fn plug(l: &mut Local, c: &Component, ps: &[&Pad], h: f64, side: bool) -> Option<&'static str> {
    let s = shell(c, ps)?;
    let (way, (u0, u1, v0, v1)) = (s.way, s.at);
    let places = s.places();
    let wall = (h / 8.0).min((v1 - v0) / 8.0).min(0.7);
    let post = places.windows(2).map(|p| (p[1] - p[0]) * 0.13).fold(0.25, f64::min);
    let back = if side { u0 + (u1 - u0) * 0.35 } else { u0 + wall };
    let front = if side { u1 } else { u1 - wall };
    way.block(l, IVORY, (u0, back), (v0, v1), (0.0, h));
    way.block(l, IVORY, (back, front), (v0, v0 + wall), (0.0, h));
    way.block(l, IVORY, (back, front), (v1 - wall, v1), (0.0, h));
    if side {
        way.block(l, IVORY, (back, front), (v0 + wall, v1 - wall), (0.0, wall));
        way.block(l, IVORY, (back, front), (v0 + wall, v1 - wall), (h - wall, h));
    } else {
        way.block(l, IVORY, (front, u1), (v0, v1), (0.0, h));
        way.block(l, IVORY, (back, front), (v0 + wall, v1 - wall), (0.0, h * 0.25));
    }
    let (mid_u, mid_z) = ((u0 + u1) / 2.0, h / 2.0);
    for v in places {
        let across = (v - post, v + post);
        if side {
            way.block(l, TIN, (back, u1 - (u1 - back) * 0.3), across, (mid_z - post, mid_z + post));
        } else {
            way.block(l, TIN, (mid_u - post, mid_u + post), across, (h * 0.25, h * 0.8));
        }
    }
    feet(l, ps);
    Some(s.from)
}

/// A flat cable connector: a low ivory housing with a dark latch along the mouth, or along the
/// back over its contacts.
fn flat_cable(l: &mut Local, c: &Component, ps: &[&Pad], h: f64, back: bool) -> Option<&'static str> {
    let s = shell(c, ps)?;
    let (way, (u0, u1, v0, v1)) = (s.way, s.at);
    if back {
        // GCT's drawing FFC2B28 rev A5: the housing is 2.90 deep, its front 0.15 past the mounting
        // pads and its ends 0.1 past them; the closed latch lies behind the front 1.95, out to 3.80.
        let tabs = ps.iter().filter(|p| p.name.parse::<u32>().is_err()).map(|p| way.span(rect_mm(pad_box(p), 0.0)));
        let (u1, v0, v1) = tabs.fold((u1, 0.0, 0.0), |a: (f64, f64, f64), t| (a.0.max(t.1 + 0.15), a.1.min(t.2 - 0.1), a.2.max(t.3 + 0.1)));
        way.block(l, IVORY, (u1 - 2.90, u1), (v0, v1), (0.0, h * 0.4));
        way.block(l, IVORY, (u1 - 1.95, u1), (v0, v1), (h * 0.4, h));
        way.block(l, PLASTIC, (u1 - 3.80, u1 - 1.95), (v0 + 0.3, v1 - 0.3), (h * 0.4, h));
        way.block(l, PLASTIC, (u1 - 0.3, u1 + 0.01), (v0 + 0.7, v1 - 0.7), (h * 0.35, h * 0.65));
    } else {
        let latch = u1 - (u1 - u0) * 0.3;
        way.block(l, IVORY, (u0, latch), (v0, v1), (0.0, h));
        way.block(l, IVORY, (latch, u1), (v0, v1), (0.0, h * 0.25));
        // The slot the cable goes in, between the floor and the latch.
        way.block(l, PLASTIC, (latch, u1), (v0, v1), (h * 0.55, h));
    }
    feet(l, ps);
    Some(s.from)
}

/// An HDMI type A socket: a metal shell with two slanted corners below, and the tongue in its
/// mouth. Sizes from Switchcraft's drawing RAHHD19TR rev A; it gives the shell 15.00 x 5.55 outside
/// and 14.00 x 4.55 inside, the tongue 10.80 wide and 3.40 up. The slants and the length of the
/// shell have no dimension there and are as it draws them.
fn hdmi(l: &mut Local, c: &Component, ps: &[&Pad], h: f64) -> Option<&'static str> {
    let s = shell(c, ps)?;
    let (way, mouth) = (s.way, s.at.1);
    let low = (h - 5.55).max(0.0);
    let ring = |g: f64| [(-5.4, low + g), (5.4, low + g), (7.5 - g, h - 3.6), (7.5 - g, h - g), (g - 7.5, h - g), (g - 7.5, h - 3.6)];
    way.sweep(l, METAL, (mouth - 10.9, mouth), &ring(0.0));
    way.sweep(l, PLASTIC, (mouth - 0.8, mouth + 0.01), &ring(0.5));
    let tongue = h - 6.18 + 3.40;
    way.block(l, COIL, (mouth - 0.8, mouth + 0.02), (-5.4, 5.4), (tongue - 0.4, tongue + 0.4));
    way.block(l, PLASTIC, (mouth - 11.6, mouth - 1.45), (-6.6, 6.6), (0.0, low + 0.4));
    // The legs, 0.50 thick and 14.50 apart, go up to the sides of the shell.
    for (u, v) in ps.iter().filter(|p| p.hole.is_some()).map(|p| way.uv(middle(p))) {
        way.block(l, TIN, (u - 0.6, u + 0.6), (v - 0.25, v + 0.25), (0.0, h - 3.5));
    }
    feet(l, ps);
    Some(s.from)
}

/// A pin header lying down: the strip beside its pads, and the posts out along the board.
fn lying_header(l: &mut Local, c: &Component, ps: &[&Pad], name: &str) -> Option<&'static str> {
    let s = shell(c, ps)?;
    let way = s.way;
    let pitch = kinds::lettered(name, 'P')?;
    let mut rows: Vec<f64> = s.contacts.iter().map(|p| way.uv(middle(p)).0).collect();
    rows.sort_by(f64::total_cmp);
    rows.dedup_by(|a, b| (*a - *b).abs() < 0.05);
    let (places, tall) = (s.places(), pitch * rows.len() as f64);
    let edge = s.contacts.iter().map(|p| way.span(rect_mm(pad_box(p), 0.0)).1).fold(f64::MIN, f64::max);
    let (first, last) = (places.first()? - pitch / 2.0, places.last()? + pitch / 2.0);
    way.block(l, PLASTIC, (edge, edge + pitch), (first, last), (0.0, tall));
    let half = pitch / 8.0;
    for v in &places {
        for (i, u) in rows.iter().rev().enumerate() {
            let z = pitch * (i as f64 + 0.5);
            way.block(l, GOLD, (u - half, s.at.1.max(edge + pitch)), (v - half, v + half), (z - half, z + half));
            way.block(l, GOLD, (u - half, u + half), (v - half, v + half), (0.0, z));
        }
    }
    Some(s.from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bodies::pads;
    use coppercraft_model::pcb;
    use crate::bodies::{Body3d, Frame, generated, no_model};

    fn part(footprint: pcb::Footprint, designator: &str) -> Component {
        Component { id: coppercraft_model::Id(1), origin: None, part: String::new(), designator: designator.into(), placement: Default::default(), footprint, params: vec![], unique_id: String::new(), locked: false }
    }

    fn built_in(id: &str, designator: &str) -> Component {
        let lib = coppercraft_parts::Library::default();
        part(lib.get(id).unwrap_or_else(|| panic!("no part {id}")).footprint.clone(), designator)
    }

    /// The first built-in part with this footprint.
    fn with_footprint(name: &str, designator: &str) -> Component {
        let lib = coppercraft_parts::Library::default();
        part(lib.parts.iter().find(|p| p.footprint.name == name).unwrap_or_else(|| panic!("no footprint {name}")).footprint.clone(), designator)
    }

    /// A part with the pads of footprint `pads`, called `name`.
    fn called(name: &str, pads: &str, designator: &str) -> Component {
        let mut c = with_footprint(pads, designator);
        c.footprint.name = name.into();
        c
    }

    fn body(c: &Component) -> Body3d {
        generated(c, &Frame::new(c, 1.6, 0.0))
    }

    fn colours(c: &Component) -> Vec<Rgb> {
        body(c).pieces.iter().map(|p| p.0).collect()
    }

    /// The box round the pieces of one colour: low and high corner.
    fn extent(c: &Component, colour: Rgb) -> ([f64; 3], [f64; 3]) {
        let b = body(c);
        let at = b.pieces.iter().filter(|p| p.0 == colour).flat_map(|p| &p.1.positions);
        at.fold(([f64::MAX; 3], [f64::MIN; 3]), |(lo, hi), p| {
            let p = [p.x, p.y, p.z];
            (std::array::from_fn(|i| lo[i].min(p[i])), std::array::from_fn(|i| hi[i].max(p[i])))
        })
    }

    #[test]
    fn a_part_is_drawn_as_what_it_is() {
        let check = |name: &str, c: &Component, want: Rgb| {
            let got = colours(c);
            assert!(got.contains(&want), "{name}: {got:?}");
            assert!(!got.contains(&CERAMIC) && !got.contains(&NEUTRAL), "{name}: {got:?}");
        };
        for (name, d, want) in [
            ("L_SMD_4x4mm", "L1", COIL),
            ("SW_Push_6mm", "SW1", BUTTON),
            ("D_SMA", "D1", PLASTIC),
            ("CP_Elec_6.3x7.7", "C1", METAL),
            ("CP_Radial_D8mm_P5.00mm", "C1", SLEEVE),
            ("R_Axial_DIN0207_L6.3mm_D2.5mm_P10.16mm_Horizontal", "R1", AXIAL),
            ("JST_PH_S2B-PH-K_1x02_P2.00mm_Horizontal", "J1", IVORY),
            ("JST_SH_SM04B-SRSS-TB_1x04-1MP_P1.00mm_Horizontal", "J1", IVORY),
            ("PinHeader_1x03_P2.54mm_Horizontal", "J1", GOLD),
            ("FFC_GCT_FFC2B28-10_1x10-1MP_P0.50mm_BackFlip_Horizontal", "J1", IVORY),
            ("HDMI_A_Receptacle_Switchcraft_RAHHD19TR_Horizontal", "J1", METAL),
        ] {
            check(name, &with_footprint(name, d), want);
        }
        check("MiniMELF", &with_footprint("D_MiniMELF_SOD-80", "D1"), GLASS);
        check("DO-41", &called("D_DO-41_P10.16mm", "R_Axial_DIN0207_L6.3mm_D2.5mm_P10.16mm_Horizontal", "D1"), BAND);
    }

    #[test]
    fn a_chip_footprint_takes_its_part_from_the_designator() {
        let mut c = built_in("RES-0603", "R1");
        c.footprint.name = "Chip_0603_1608Metric".into();
        for (d, want) in [("R1", RESISTOR), ("C1", CERAMIC), ("L1", COIL), ("F1", FUSE), ("FB2", COIL)] {
            c.designator = d.into();
            assert!(colours(&c).contains(&want), "{d}");
        }
        c.footprint.name = "Mystery".into();
        c.designator = "Z1".into();
        assert_eq!(colours(&c), [NEUTRAL], "a part that does not say what it is gets a plain block");
    }

    #[test]
    fn a_plug_opens_away_from_its_pins_and_stands_as_tall_as_its_drawing() {
        let c = with_footprint("JST_PH_S2B-PH-K_1x02_P2.00mm_Horizontal", "J1");
        let (lo, hi) = extent(&c, IVORY);
        assert!((hi[2] - lo[2] - 4.8).abs() < 1e-6, "{lo:?} {hi:?}");
        assert!((hi[0] - lo[0] - 5.9).abs() < 0.6, "about the 5.9 mm of the drawing: {lo:?} {hi:?}");
        let c = with_footprint("JST_SH_SM04B-SRSS-TB_1x04-1MP_P1.00mm_Horizontal", "J1");
        let (lo, hi) = extent(&c, IVORY);
        assert!((hi[2] - lo[2] - 2.95).abs() < 1e-6, "{lo:?} {hi:?}");
        let contacts: Vec<f64> = pads(&c).iter().filter(|p| p.name == "1" || p.name == "4").map(|p| mm(p.at.y)).collect();
        assert!(contacts.iter().all(|y| *y < lo[1] || *y > hi[1]), "the contacts come out behind the housing: {contacts:?} {lo:?} {hi:?}");
    }

    #[test]
    fn an_hdmi_socket_hangs_over_the_board_edge_as_its_drawing_says() {
        let c = built_in("HDMI-A-RECEPTACLE", "J1");
        let (lo, hi) = extent(&c, METAL);
        assert!((hi[0] - lo[0] - 15.0).abs() < 1e-6 && (hi[2] - lo[2] - 5.55).abs() < 1e-6, "{lo:?} {hi:?}");
        let edge = c.footprint.items.iter().find_map(|i| match &i.kind { pcb::Kind::Track { layer, a, .. } if *layer == pcb::Layer::BOARD_EDGE => Some(mm(a.y)), _ => None }).unwrap();
        assert!((edge - lo[1] - 1.01).abs() < 1e-6, "4.60 + 5.96 - 9.55 in front of the edge: {edge} {lo:?}");
    }

    #[test]
    fn a_flat_cable_housing_is_as_wide_and_deep_as_gct_draws_it() {
        for (id, width) in [("FFC-4P-0.5", 4.00), ("FFC-10P-0.5", 7.00), ("FFC-40P-0.5", 22.00)] {
            let (lo, hi) = extent(&built_in(id, "J1"), IVORY);
            assert!((hi[0] - lo[0] - width).abs() < 1e-6 && (hi[0] + lo[0]).abs() < 1e-6 && (hi[1] - lo[1] - 2.90).abs() < 1e-6, "{id}: {lo:?} {hi:?}");
        }
    }

    #[test]
    fn a_diode_has_its_band_at_the_cathode_and_a_two_way_one_has_none() {
        let c = with_footprint("D_SMA", "D1");
        let k = pads(&c).into_iter().find(|p| matches!(p.name.as_str(), "K" | "1")).map(|p| mm(p.at.x)).unwrap();
        let (lo, hi) = extent(&c, BAND);
        assert!((lo[0] + hi[0]) * k > 0.0, "band {lo:?} {hi:?}, cathode at {k}");
        assert!(!colours(&called("D_SMA_TwoWay", "D_SMA", "D1")).contains(&BAND));
    }

    #[test]
    fn a_standing_transistor_case_is_as_its_drawing_says() {
        let near = |got: f64, want: f64, what: &str| assert!((got - want).abs() < 1e-3, "{what}: {got}, not {want}");
        let c = with_footprint("TO-220-3_Vertical", "Q1");
        let ((lo, hi), (tab, top)) = (extent(&c, PLASTIC), extent(&c, METAL));
        near(hi[0] - lo[0], 10.10, "width");
        near(hi[1] - lo[1], 4.45, "depth");
        near(lo[2] - 1.6, 3.45, "the plastic stands on the wide part of the leads");
        near(top[2] - lo[2], 15.12, "height");
        assert!(tab[1] > (lo[1] + hi[1]) / 2.0, "the tab is at the back: {tab:?}");
        near(crate::bodies::default_height(&c), 18.57, "the height the part reports");

        let c = with_footprint("TO-92-3_Formed_P2.60mm", "Q1");
        let (lo, hi) = extent(&c, PLASTIC);
        near(lo[2] - 1.6, 2.75, "formed leads hold it up");
        near(hi[2] - lo[2], 4.825, "height");
        near(hi[1] - lo[1], 3.685, "depth");
        near(hi[1], 2.35, "the round side is at the back");

        let (lo, hi) = extent(&with_footprint("D_MiniMELF_SOD-80", "D1"), TIN);
        near(hi[0] - lo[0], 3.5, "MiniMELF length");
        near(hi[2] - lo[2], 1.5, "MiniMELF diameter");
    }

    #[test]
    fn a_turned_case_keeps_its_tab_behind_pin_two() {
        let mut c = with_footprint("TO-220-3_Vertical", "Q1");
        for i in &mut c.footprint.items {
            if let pcb::Kind::Pad(p) = &mut i.kind {
                (p.at.x, p.at.y) = (-p.at.y, p.at.x);
            }
        }
        let ((lo, hi), (tab, _)) = (extent(&c, PLASTIC), extent(&c, METAL));
        assert!((hi[1] - lo[1] - 10.10).abs() < 1e-3 && tab[0] < lo[0] + 0.01, "{lo:?} {hi:?} {tab:?}");
    }

    #[test]
    fn a_case_that_may_lie_or_has_no_drawing_is_a_plain_block() {
        for name in ["TO-220-3_Horizontal_TabDown", "TO-220", "TO-220F-3_Vertical", "TO-247-3_Vertical"] {
            let got = colours(&called(name, "TO-220-3_Vertical", "Q1"));
            assert!(got.contains(&NEUTRAL) && !got.contains(&PLASTIC), "{name}: {got:?}");
        }
    }

    #[test]
    fn parts_without_a_model_are_told_apart_from_patterns_on_the_board() {
        let mut c = with_footprint("L_SMD_4x4mm", "L1");
        assert!(no_model(&c));
        c.footprint.bodies.push(pcb::Body { file: "coil.step".into(), ..pcb::Body::for_model(vec![], None) });
        assert!(!no_model(&c));
        assert!(!no_model(&with_footprint("Fiducial_1mm_Mask2mm", "FID1")));
    }
}
