//! The RS-274X writer: apertures, flashes, draws, arcs and regions.

use coppercraft_geom::{Arc, Coord, Point, Polygon, pt, ring_area};
use std::fmt::Write;

/// An aperture, in nanometres.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ap {
    C(Coord),
    R(Coord, Coord),
    O(Coord, Coord),
    /// Width, height, corner radius.
    RoundRect(Coord, Coord, Coord),
}

/// Something to put on a layer.
#[derive(Debug, Clone)]
pub enum Prim {
    Flash(Point, Ap),
    Draw(Point, Point, Coord),
    Arc(Arc, Coord),
    Region(Polygon),
}

/// X2 attributes of one object: the aperture function (`SMDPad,CuDef`, `Conductor`...) and the
/// object attributes `.N` (net), `.P` (component pad) and `.C` (component).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Attr {
    pub func: Option<&'static str>,
    pub net: Option<String>,
    pub pad: Option<(String, String)>,
    pub comp: Option<String>,
}

/// An attribute field value: characters that would end the field are written as `\uXXXX`.
fn field(s: &str) -> String {
    s.chars().map(|c| if matches!(c, ',' | '*' | '%' | '\\') || c.is_control() { format!("\\u{:04X}", c as u32) } else { c.to_string() }).collect()
}

/// Nanometres as millimetres with six decimals.
pub fn mm6(nm: Coord) -> String {
    let a = nm.unsigned_abs();
    format!("{}{}.{:06}", if nm < 0 { "-" } else { "" }, a / 1_000_000, a % 1_000_000)
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Linear,
    Cw,
    Ccw,
}

pub struct Gerber {
    body: String,
    aps: Vec<(Ap, Option<&'static str>)>,
    /// The object attributes in force: net, pad, component.
    obj: (Option<String>, Option<(String, String)>, Option<String>),
    cur_ap: Option<usize>,
    pos: Option<Point>,
    mode: Option<Mode>,
    clear: bool,
}

impl Gerber {
    pub fn new() -> Gerber {
        Gerber { body: String::new(), aps: vec![], obj: (None, None, None), cur_ap: None, pos: None, mode: None, clear: false }
    }

    fn select(&mut self, ap: Ap, func: Option<&'static str>) {
        let idx = match self.aps.iter().position(|a| *a == (ap, func)) {
            Some(i) => i,
            None => {
                self.aps.push((ap, func));
                self.aps.len() - 1
            }
        };
        if self.cur_ap != Some(idx) {
            let _ = writeln!(self.body, "D{}*", idx + 10);
            self.cur_ap = Some(idx);
        }
    }

    fn set_mode(&mut self, m: Mode) {
        if self.mode != Some(m) {
            self.body.push_str(match m {
                Mode::Linear => "G01*\n",
                Mode::Cw => "G02*\n",
                Mode::Ccw => "G03*\n",
            });
            self.mode = Some(m);
        }
    }

    fn polarity(&mut self, clear: bool) {
        if self.clear != clear {
            self.body.push_str(if clear { "%LPC*%\n" } else { "%LPD*%\n" });
            self.clear = clear;
        }
    }

    fn move_to(&mut self, p: Point) {
        if self.pos != Some(p) {
            let _ = writeln!(self.body, "X{}Y{}D02*", p.x, p.y);
            self.pos = Some(p);
        }
    }

    fn contour(&mut self, ring: &[Point]) {
        self.set_mode(Mode::Linear);
        self.body.reserve(26 * (ring.len() + 2));
        self.body.push_str("G36*\n");
        let _ = writeln!(self.body, "X{}Y{}D02*", ring[0].x, ring[0].y);
        for p in &ring[1..] {
            let _ = writeln!(self.body, "X{}Y{}D01*", p.x, p.y);
        }
        let _ = writeln!(self.body, "X{}Y{}D01*", ring[0].x, ring[0].y);
        self.body.push_str("G37*\n");
        self.pos = Some(ring[0]);
    }

    /// Set the object attributes for what follows, deleting the old ones when they change.
    fn objects(&mut self, a: &Attr) {
        if (&a.net, &a.pad, &a.comp) == (&self.obj.0, &self.obj.1, &self.obj.2) {
            return;
        }
        let want = (a.net.clone(), a.pad.clone(), a.comp.clone());
        if self.obj != (None, None, None) {
            self.body.push_str("%TD*%\n");
        }
        if let Some(n) = &want.0 {
            let _ = writeln!(self.body, "%TO.N,{}*%", field(n));
        }
        if let Some((d, p)) = &want.1 {
            let _ = writeln!(self.body, "%TO.P,{},{}*%", field(d), field(p));
        }
        if let Some(c) = &want.2 {
            let _ = writeln!(self.body, "%TO.C,{}*%", field(c));
        }
        self.obj = want;
    }

    pub fn add(&mut self, prim: &Prim, attr: &Attr) {
        self.objects(attr);
        let func = attr.func;
        match prim {
            Prim::Flash(p, ap) => {
                self.select(*ap, func);
                let _ = writeln!(self.body, "X{}Y{}D03*", p.x, p.y);
                self.pos = Some(*p);
            }
            Prim::Draw(a, b, w) => {
                self.select(Ap::C((*w).max(1)), func);
                self.set_mode(Mode::Linear);
                self.move_to(*a);
                let _ = writeln!(self.body, "X{}Y{}D01*", b.x, b.y);
                self.pos = Some(*b);
            }
            Prim::Arc(arc, w) if arc.is_dot() => {
                let at = arc.start_point();
                self.add(&Prim::Draw(at, at, *w), attr);
            }
            Prim::Arc(arc, w) => {
                self.select(Ap::C((*w).max(1)), func);
                let s = arc.start_point();
                let e = if arc.is_circle() { s } else { arc.end_point() };
                self.move_to(s);
                self.set_mode(if arc.sweep < 0.0 { Mode::Cw } else { Mode::Ccw });
                let _ = writeln!(self.body, "X{}Y{}I{}J{}D01*", e.x, e.y, arc.centre.x - s.x, arc.centre.y - s.y);
                self.pos = Some(e);
            }
            Prim::Region(poly) => {
                if poly.outline.len() < 3 {
                    return;
                }
                if let Some(f) = func {
                    let _ = writeln!(self.body, "%TA.AperFunction,{f}*%");
                }
                // Holes join the outline by cut-ins, so the region is one contour that erases
                // nothing else on the layer (clear polarity would also erase copper drawn
                // earlier inside a hole: another pour, a region, a pad).
                let (ring, left) = bridged(poly);
                self.polarity(false);
                self.contour(&ring);
                for h in &left {
                    self.polarity(true);
                    self.contour(h);
                }
                self.polarity(false);
                if func.is_some() {
                    self.body.push_str("%TD.AperFunction*%\n");
                }
            }
        }
    }

    /// Erase `prim` from everything drawn so far (clear polarity); used to clip silk off pad openings.
    pub fn add_clear(&mut self, prim: &Prim) {
        match prim {
            Prim::Region(poly) if poly.outline.len() >= 3 => {
                // Its holes joined by cut-ins, so what is drawn inside them stays.
                self.polarity(true);
                self.contour(&bridged(poly).0);
            }
            Prim::Region(_) => {}
            other => {
                self.polarity(true);
                self.add(other, &Attr::default());
            }
        }
    }

    /// The finished file: attributes, format, aperture definitions, then the body.
    pub fn finish(self, attrs: &[String]) -> String {
        let mut s = String::new();
        s.push_str("G04 Generated by CopperCraft*\n");
        s.push_str(concat!("%TF.GenerationSoftware,CopperCraft,CopperCraft,", env!("CARGO_PKG_VERSION"), "*%\n"));
        for a in attrs {
            let _ = writeln!(s, "%TF.{a}*%");
        }
        s.push_str("%FSLAX46Y46*%\n%MOMM*%\n");
        for (i, (ap, func)) in self.aps.iter().enumerate() {
            let d = i + 10;
            if let Some(f) = func {
                let _ = writeln!(s, "%TA.AperFunction,{f}*%");
            }
            match *ap {
                Ap::C(c) => {
                    let _ = writeln!(s, "%ADD{d}C,{}*%", mm6(c));
                }
                Ap::R(w, h) => {
                    let _ = writeln!(s, "%ADD{d}R,{}X{}*%", mm6(w), mm6(h));
                }
                Ap::O(w, h) => {
                    let _ = writeln!(s, "%ADD{d}O,{}X{}*%", mm6(w), mm6(h));
                }
                Ap::RoundRect(w, h, r) => {
                    let (hw, hh) = (w / 2 - r, h / 2 - r);
                    let _ = writeln!(s, "%AMRR{d}*");
                    let _ = writeln!(s, "21,1,{},{},0,0,0*", mm6(w - 2 * r), mm6(h));
                    let _ = writeln!(s, "21,1,{},{},0,0,0*", mm6(w), mm6(h - 2 * r));
                    for (sx, sy) in [(1, 1), (-1, 1), (1, -1), (-1, -1)] {
                        let _ = writeln!(s, "1,1,{},{},{}*", mm6(2 * r), mm6(sx * hw), mm6(sy * hh));
                    }
                    let _ = writeln!(s, "%\n%ADD{d}RR{d}*%");
                }
            }
            if func.is_some() {
                s.push_str("%TD.AperFunction*%\n");
            }
        }
        s.push_str("G75*\nG01*\n%LPD*%\n");
        s.push_str(&self.body);
        if self.obj != (None, None, None) {
            s.push_str("%TD*%\n");
        }
        s.push_str("M02*\n");
        s
    }
}

/// `poly` as one contour: each hole is joined to the outline by a cut-in, a bridge drawn out and
/// back along the same line (Gerber regions allow these). The outline runs counter-clockwise and
/// the holes clockwise, so the bridged contour stays simple. Holes processed right to left, each
/// bridged along a ray to the right from its rightmost point to the nearest edge already in the
/// contour, which no unprocessed hole can lie across. Holes that find no edge (outside the
/// outline: bad input) come back separately.
pub(crate) fn bridged(poly: &Polygon) -> (Vec<Point>, Vec<Vec<Point>>) {
    fn ring(r: &[Point], ccw: bool) -> Vec<Point> {
        let mut r: Vec<Point> = r.to_vec();
        r.dedup();
        if r.len() > 1 && r.first() == r.last() {
            r.pop();
        }
        if (ring_area(&r) > 0.0) != ccw {
            r.reverse();
        }
        r
    }
    let out = ring(&poly.outline, true);
    let mut holes: Vec<Vec<Point>> = poly.holes.iter().map(|h| ring(h, false)).filter(|h| h.len() >= 3).collect();
    let right = |h: &Vec<Point>| (0..h.len()).max_by_key(|&i| (h[i].x, h[i].y)).unwrap_or(0);
    holes.sort_by_key(|h| std::cmp::Reverse(h[right(h)].x));
    let mut left = vec![];
    let mut out = Chain::new(out, &holes);
    for h in holes {
        let m = right(&h);
        let mp = h[m];
        let Some((x, i)) = out.right_of(mp) else {
            left.push(h);
            continue;
        };
        let at = pt((x.round() as Coord).max(mp.x), mp.y);
        out.insert(i, [at].into_iter().chain(h[m..].iter().chain(&h[..m]).copied()).chain([mp, at]));
    }
    (out.points(), left)
}

/// A growing contour that finds the edges level with a point without looking at them all: a pour
/// can have thousands of holes, and a hundred thousand edges once they are joined.
struct Chain {
    /// Each point with the number of the one after it. An edge goes by the number of its start.
    points: Vec<(Point, usize)>,
    /// The edges that reach into each band of heights, from `low` up.
    bands: Vec<Vec<usize>>,
    low: Coord,
    height: Coord,
}

impl Chain {
    fn new(outline: Vec<Point>, holes: &[Vec<Point>]) -> Chain {
        let ys = || outline.iter().map(|p| p.y);
        let (low, high) = (ys().min().unwrap_or(0), ys().max().unwrap_or(0));
        let bands = ((outline.len() + holes.iter().map(Vec::len).sum::<usize>()) / 8).clamp(1, 4096);
        let n = outline.len();
        let mut c = Chain { points: outline.into_iter().enumerate().map(|(i, p)| (p, (i + 1) % n)).collect(), bands: vec![vec![]; bands], low, height: (high - low) / bands as Coord + 1 };
        (0..n).for_each(|i| c.index(i));
        c
    }

    fn band(&self, y: Coord) -> usize {
        ((y - self.low) / self.height).clamp(0, self.bands.len() as Coord - 1) as usize
    }

    fn index(&mut self, i: usize) {
        let (a, next) = self.points[i];
        let (a, b) = (self.band(a.y), self.band(self.points[next].0.y));
        self.bands[a.min(b)..=a.max(b)].iter_mut().for_each(|e| e.push(i));
    }

    /// Where the ray to the right from `p` first crosses an edge, and which edge.
    fn right_of(&self, p: Point) -> Option<(f64, usize)> {
        let mut best: Option<(f64, usize)> = None;
        for &i in &self.bands[self.band(p.y)] {
            let (a, next) = self.points[i];
            let b = self.points[next].0;
            if (a.y <= p.y) == (b.y <= p.y) {
                continue;
            }
            let x = a.x as f64 + (p.y - a.y) as f64 * (b.x - a.x) as f64 / (b.y - a.y) as f64;
            if x >= p.x as f64 && best.is_none_or(|(bx, _)| x < bx) {
                best = Some((x, i));
            }
        }
        best
    }

    /// Puts points in the middle of edge `i`.
    fn insert(&mut self, i: usize, new: impl Iterator<Item = Point>) {
        let (from, after) = (self.points.len(), self.points[i].1);
        self.points.extend(new.enumerate().map(|(k, p)| (p, from + k + 1)));
        let last = self.points.len() - 1;
        self.points[last].1 = after;
        self.points[i].1 = from;
        // What is left of the edge itself stays in the bands it was in.
        (from..=last).for_each(|i| self.index(i));
    }

    fn points(self) -> Vec<Point> {
        let mut at = 0;
        self.points.iter().map(|_| { let (p, next) = self.points[at]; at = next; p }).collect()
    }
}
