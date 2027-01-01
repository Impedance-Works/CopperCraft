//! Parametric generators for the starter library. Every part here is computed from a few
//! numbers (pitch, pad size, pin count); there is no hand-drawn per-part geometry.

use super::{LINE, Part, chip as chip_footprint, designator, item, mils, mms, pin, silk, smd, tht, two_pin_symbol};
use coppercraft_model::Param;
use crate::tidy::{MASK_EXPANSION, SILK_TO_MASK, crosses, pad_rect};
use coppercraft_model::geom::{Point, Polygon, Rect, mil, mm, pt};
use coppercraft_model::pcb::{self, Footprint, Hole, Item, Layer, Pad, PadShape, RegionKind};
use coppercraft_model::sch::{self, Justify, Shape, Symbol, Text};
use coppercraft_model::sch_look::TEXT_H;

/// Which edge of an IC symbol a pin sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

/// Collects footprint items with sequential ids.
#[derive(Default)]
pub(crate) struct Items(pub(crate) Vec<Item>);

impl Items {
    pub(crate) fn add(&mut self, kind: pcb::Kind) {
        let n = self.0.len() as u64 + 1;
        self.0.push(item(n, kind));
    }
    pub(crate) fn line(&mut self, a: (f64, f64), b: (f64, f64)) {
        self.add(silk(mms(a.0, a.1), mms(b.0, b.1)));
    }
    /// An unfilled silk rectangle.
    pub(crate) fn rect(&mut self, x0: f64, y0: f64, x1: f64, y1: f64) {
        self.line((x0, y0), (x1, y0));
        self.line((x1, y0), (x1, y1));
        self.line((x1, y1), (x0, y1));
        self.line((x0, y1), (x0, y0));
    }
    pub(crate) fn finish(mut self, name: &str, description: &str) -> Footprint {
        self.add(designator());
        let mut f = Footprint { name: name.into(), description: description.into(), items: self.0, bodies: vec![] };
        crate::tidy::finish_footprint(&mut f);
        crate::label::centre_designator(&mut f);
        f
    }
}

pub(crate) fn part(id: &str, prefix: &str, description: &str, value: &str, symbol: Symbol, footprint: Footprint) -> Part {
    let params = if value.is_empty() { vec![] } else { vec![Param { name: "Value".into(), value: value.into() }] };
    Part { id: id.into(), mpn: String::new(), manufacturer: String::new(), description: description.into(), prefix: prefix.into(), params, symbol, footprint, ..Default::default() }
}

pub(crate) fn label(s: &mut Symbol, y_mil: f64) {
    s.shapes.push(Shape::Text(Text { at: mils(0.0, y_mil), text: ".Designator".into(), size: TEXT_H, angle: 0.0, justify: Justify::BottomCentre, font: Default::default() }));
}

pub(crate) fn line(a: (f64, f64), b: (f64, f64)) -> Shape {
    Shape::Line { a: mils(a.0, a.1), b: mils(b.0, b.1), width: LINE }
}

// ---- symbols

/// Like [`ic_symbol`] but with each pin's electrical type, `(name, number, side, type)`.
pub fn typed_symbol(pins: &[(&str, &str, Side, coppercraft_model::sch::PinType)]) -> Symbol {
    let plain: Vec<(&str, &str, Side)> = pins.iter().map(|p| (p.0, p.1, p.2)).collect();
    let mut s = ic_symbol(&plain);
    for p in &mut s.pins {
        if let Some(t) = pins.iter().find(|q| q.1 == p.number) {
            p.electrical = t.3;
        }
    }
    s
}

/// A rectangle IC symbol from `(name, number, side)` pins. Pins are 200 mil long, spaced on the
/// 100 mil grid, in the order given along each side (left and right top to bottom, top and
/// bottom left to right). A pin with an empty number leaves a gap in its side.
pub fn ic_symbol(pins: &[(&str, &str, Side)]) -> Symbol {
    let on = |s: Side| pins.iter().filter(|p| p.2 == s).collect::<Vec<_>>();
    let (l, r, t, b) = (on(Side::Left), on(Side::Right), on(Side::Top), on(Side::Bottom));
    let rows = l.len().max(r.len()).max(1) as i64;
    // Pin numbers on top and bottom pins are drawn flat, so long ones (GND, SHIELD) need a wider pitch.
    let pitch_of = |list: &[&(&str, &str, Side)]| {
        let longest = list.iter().map(|p| p.1.chars().count()).max().unwrap_or(0) as i64;
        if longest <= 2 { 100 } else { (longest * 45 + 30 + 99) / 100 * 100 }
    };
    let (tp, bp) = (pitch_of(&t), pitch_of(&b));
    let offset = |n: usize, pitch: i64| 100 * (((n as i64 - 1).max(0) * pitch / 2) / 100);
    let reach = |n: usize, pitch: i64| {
        let o = offset(n, pitch);
        ((o.max((n as i64 - 1).max(0) * pitch - o) + 100) + 99) / 100 * 100
    };
    let cols = t.len().max(b.len()) as i64;
    // Left and right names run inward from the walls, so the body must be wide enough that they never meet.
    let longest = |list: &[&(&str, &str, Side)]| list.iter().filter(|p| p.0 != p.1).map(|p| p.0.chars().count()).max().unwrap_or(0) as i64;
    let inward = ((longest(&l) + longest(&r)) * 30 + 150 + 199) / 200 * 100;
    // How far a name reaches in from its edge as drawn (0 for none), and half its height, in mils.
    const CHAR: i64 = TEXT_H * 6 / 10 / 25_400 + 1;
    const HALF: i64 = TEXT_H / 2 / 25_400 + 1;
    let depth = |p: Option<&&(&str, &str, Side)>| p.filter(|p| p.0 != p.1 && !p.1.is_empty()).map_or(0, |p| 70 + sch::parse_overbar(p.0).0.chars().count() as i64 * CHAR);
    let round = |v: i64| (v + 99) / 100 * 100;
    // Two names on one row keep a character apart.
    let facing = (0..rows as usize).map(|i| (depth(l.get(i)), depth(r.get(i)))).filter(|d| d.0 > 0 && d.1 > 0).map(|d| round((d.0 + d.1 + CHAR + 1) / 2)).max().unwrap_or(0);
    let w = ((((cols + 3) / 2) * 100).max(300)).max(reach(t.len(), tp)).max(reach(b.len(), bp)).max(inward).max(facing);
    let y0 = 100 * (rows / 2);
    // Top and bottom names run vertically into the body; keep them clear of the first and last pin rows.
    let margin = |list: &[&(&str, &str, Side)]| (((longest(list) * 30 + 60) + 99) / 100 * 100).max(100);
    // The room a vertical name needs past the last row whose name crosses its column.
    let crosses = |x: i64, row: i64| depth(l.get(row as usize)) - w > x - HALF || w - depth(r.get(row as usize)) < x + HALF;
    let clear = |list: &[&(&str, &str, Side)], pitch: i64, from_top: bool| {
        let names = list.iter().enumerate().map(|(i, p)| (pitch * i as i64 - offset(list.len(), pitch), depth(Some(p)))).filter(|n| n.1 > 0);
        names.filter_map(|(x, d)| {
            let row = if from_top { (0..rows).find(|&i| crosses(x, i)) } else { (0..rows).find(|i| crosses(x, rows - 1 - i)) };
            row.map(|i| round(d + HALF - 100 * i))
        }).max().unwrap_or(0)
    };
    let (top, bottom) = (y0 + margin(&t).max(clear(&t, tp, true)), y0 - 100 * (rows - 1) - margin(&b).max(clear(&b, bp, false)));
    let len = mil(200.0);
    let mut out = vec![];
    let mut put = |list: &[&(&str, &str, Side)], f: &dyn Fn(i64, i64) -> (Point, f64)| {
        for (i, p) in list.iter().enumerate() {
            // A pin with no number holds its slot empty: a gap between pin groups.
            if p.1.is_empty() {
                continue;
            }
            let (at, angle) = f(i as i64, list.len() as i64);
            out.push(pin(p.1, p.0, at, angle, len));
        }
    };
    put(&l, &|i, _| (mils(-w as f64, (y0 - 100 * i) as f64), 180.0));
    put(&r, &|i, _| (mils(w as f64, (y0 - 100 * i) as f64), 0.0));
    put(&t, &|i, n| (mils((tp * i - offset(n as usize, tp)) as f64, top as f64), 90.0));
    put(&b, &|i, n| (mils((bp * i - offset(n as usize, bp)) as f64, bottom as f64), 270.0));
    let mut s = Symbol { pins: out, shapes: vec![Shape::Rect { a: mils(-w as f64, top as f64), b: mils(w as f64, bottom as f64), width: LINE, filled: false }], ..Default::default() };
    label(&mut s, top as f64 + if t.is_empty() { 20.0 } else { 250.0 });
    s
}

pub(crate) fn resistor_symbol() -> Symbol {
    two_pin_symbol(vec![Shape::Rect { a: mils(-100.0, 40.0), b: mils(100.0, -40.0), width: LINE, filled: false }], ["1", "2"], ["1", "2"], 100.0)
}

pub(crate) fn capacitor_symbol() -> Symbol {
    two_pin_symbol(
        vec![Shape::Line { a: mils(-20.0, 60.0), b: mils(-20.0, -60.0), width: LINE * 2 }, Shape::Line { a: mils(20.0, 60.0), b: mils(20.0, -60.0), width: LINE * 2 }],
        ["1", "2"],
        ["1", "2"],
        20.0,
    )
}

/// Anode on the left, cathode (pad 1, as on the footprint) on the right.
pub(crate) fn led_symbol() -> Symbol {
    two_pin_symbol(
        vec![
            Shape::Polygon { points: vec![mils(-40.0, 50.0), mils(-40.0, -50.0), mils(40.0, 0.0)], width: LINE, filled: true },
            Shape::Line { a: mils(40.0, 50.0), b: mils(40.0, -50.0), width: LINE },
            Shape::Line { a: mils(20.0, 70.0), b: mils(60.0, 110.0), width: LINE },
            Shape::Line { a: mils(50.0, 60.0), b: mils(90.0, 100.0), width: LINE },
        ],
        ["A", "K"],
        ["2", "1"],
        40.0,
    )
}

/// Three-terminal transistor: control pin left, upper and lower terminals at x = 100 mil.
pub(crate) fn transistor_symbol(control: (&str, &str), upper: (&str, &str), lower: (&str, &str), shapes: Vec<Shape>) -> Symbol {
    let mut s = Symbol {
        pins: vec![
            pin(control.1, control.0, mils(-100.0, 0.0), 180.0, mil(100.0)),
            pin(upper.1, upper.0, mils(100.0, 100.0), 90.0, mil(100.0)),
            pin(lower.1, lower.0, mils(100.0, -100.0), 270.0, mil(100.0)),
        ],
        shapes, ..Default::default() };
    s.shapes.push(Shape::Text(Text { at: mils(160.0, 0.0), text: ".Designator".into(), size: TEXT_H, angle: 0.0, justify: Justify::BottomLeft, font: Default::default() }));
    s
}

/// A bipolar transistor: base on the left, emitter and collector on the right, with the arrow at
/// `tip` pointing along `along`.
pub(crate) fn bjt_symbol(control: (&str, &str), upper: (&str, &str), lower: (&str, &str), along: (f64, f64), tip: (f64, f64)) -> Symbol {
    let (dx, dy) = along;
    let n = (dx * dx + dy * dy).sqrt();
    let (ux, uy) = (dx / n, dy / n);
    let back = (tip.0 - 30.0 * ux, tip.1 - 30.0 * uy);
    let (nx, ny) = (-uy, ux);
    let shapes = vec![
        Shape::Line { a: mils(-20.0, 60.0), b: mils(-20.0, -60.0), width: LINE * 2 },
        line((-100.0, 0.0), (-20.0, 0.0)),
        line((-20.0, 20.0), (100.0, 100.0)),
        line((-20.0, -20.0), (100.0, -100.0)),
        Shape::Polygon { points: vec![mils(tip.0, tip.1), mils(back.0 + 8.0 * nx, back.1 + 8.0 * ny), mils(back.0 - 8.0 * nx, back.1 - 8.0 * ny)], width: LINE, filled: true },
    ];
    transistor_symbol(control, upper, lower, shapes)
}

pub(crate) fn npn_symbol(b: &str, c: &str, e: &str) -> Symbol {
    // Arrow on the emitter, pointing out of the base bar.
    bjt_symbol(("B", b), ("C", c), ("E", e), (120.0, -80.0), (88.0, -92.0))
}

pub(crate) fn nmos_symbol(g: &str, d: &str, s: &str) -> Symbol {
    let shapes = vec![
        line((-100.0, 0.0), (-40.0, 0.0)),
        line((-40.0, 60.0), (-40.0, -60.0)),
        line((-20.0, 70.0), (-20.0, 30.0)),
        line((-20.0, 20.0), (-20.0, -20.0)),
        line((-20.0, -30.0), (-20.0, -70.0)),
        line((-20.0, 50.0), (100.0, 50.0)),
        line((100.0, 50.0), (100.0, 100.0)),
        line((-20.0, -50.0), (100.0, -50.0)),
        line((100.0, -50.0), (100.0, -100.0)),
        line((0.0, 0.0), (100.0, 0.0)),
        Shape::Polygon { points: vec![mils(-20.0, 0.0), mils(0.0, 10.0), mils(0.0, -10.0)], width: LINE, filled: true },
    ];
    transistor_symbol(("G", g), ("D", d), ("S", s), shapes)
}

pub(crate) fn crystal_symbol() -> Symbol {
    let mut s = Symbol {
        pins: vec![
            pin("1", "1", mils(-100.0, 0.0), 180.0, mil(100.0)),
            pin("3", "3", mils(100.0, 0.0), 0.0, mil(100.0)),
            // Both are the grounded case: a "GND" name would not fit inside the small body.
            pin("2", "2", mils(-100.0, -100.0), 270.0, mil(100.0)),
            pin("4", "4", mils(100.0, -100.0), 270.0, mil(100.0)),
        ],
        shapes: vec![
            Shape::Rect { a: mils(-100.0, 100.0), b: mils(100.0, -100.0), width: LINE, filled: false },
            line((-100.0, 0.0), (-50.0, 0.0)),
            line((50.0, 0.0), (100.0, 0.0)),
            Shape::Line { a: mils(-50.0, 40.0), b: mils(-50.0, -40.0), width: LINE * 2 },
            Shape::Line { a: mils(50.0, 40.0), b: mils(50.0, -40.0), width: LINE * 2 },
            Shape::Rect { a: mils(-20.0, 30.0), b: mils(20.0, -30.0), width: LINE, filled: false },
        ], ..Default::default() };
    label(&mut s, 120.0);
    s
}

fn switch_symbol() -> Symbol {
    let mut s = two_pin_symbol(vec![line((-100.0, 0.0), (-40.0, 0.0)), line((40.0, 0.0), (100.0, 0.0)), line((-40.0, 0.0), (30.0, 50.0))], ["1", "2"], ["1", "2"], 100.0);
    label(&mut s, 80.0);
    s
}

// ---- chip parts

/// `(pad spacing, pad w, pad h, body w, body h, metric code)` per imperial size, IPC-7351 nominal.
fn chip_dims(size: &str) -> Option<(f64, f64, f64, f64, f64, &'static str)> {
    Some(match size {
        "0402" => (1.02, 0.54, 0.64, 1.0, 0.5, "1005Metric"),
        "0603" => (1.65, 0.8, 0.95, 1.6, 0.8, "1608Metric"),
        "0805" => (1.825, 1.025, 1.4, 2.0, 1.25, "2012Metric"),
        "1206" => (2.925, 1.125, 1.75, 3.2, 1.6, "3216Metric"),
        _ => return None,
    })
}

/// A two-pad chip part. `prefix` is `R`, `C` or `LED`; `size_code` is `0402`, `0603`, `0805` or `1206`.
pub fn chip(prefix: &str, size_code: &str) -> Option<Part> {
    let (mut pitch, mut pw, ph, bw, bh, metric) = chip_dims(size_code)?;
    if prefix == "LED" && size_code == "1206" {
        (pitch, pw) = (2.8, 1.25);
    }
    let fp = |name: &str, polar: bool| chip_footprint(&format!("{name}_{size_code}_{metric}"), pitch, (pw, ph), (bw, bh), polar);
    let (mut symbol, p) = match prefix {
        "R" => (resistor_symbol(), part(&format!("RES-{size_code}"), "R", &format!("Resistor, {size_code}"), "10k", resistor_symbol(), fp("R", false))),
        "C" => (capacitor_symbol(), part(&format!("CAP-{size_code}"), "C", &format!("Capacitor, {size_code}"), "100n", capacitor_symbol(), fp("C", false))),
        "LED" => (led_symbol(), part(&format!("LED-{size_code}"), "D", &format!("LED, {size_code}"), "Red", led_symbol(), fp("LED", true))),
        _ => return None,
    };
    label(&mut symbol, 80.0);
    Some(Part { symbol, ..p })
}

// ---- SMD packages

/// The radius of the pin 1 dot (mm), and of the one a part with a body under [`SMALL_BODY`] gets.
const DOT_RADIUS: (f64, f64) = (0.2, 0.15);
const SMALL_BODY: f64 = 2.5;

/// Mark pin 1 (the first pad named `1` or `A1`) with a filled round silk dot beside it. Never a
/// line: a dash reads as part of the outline. The dot stays off every pad's mask clearance, off
/// the other silk, and outside `body` `(x0, y0, x1, y1)` so it still shows once the part is
/// soldered. Call it after the pads and silk lines are in.
pub(crate) fn pin1_marker(it: &mut Items, body: (f64, f64, f64, f64)) {
    let pads: Vec<&Pad> = it.0.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(p) } else { None }).collect();
    let Some(one) = pads.iter().find(|p| p.name == "1" || p.name == "A1") else { return };
    let one = pad_rect(one);
    let body = Rect { min: mms(body.0.min(body.2), body.1.min(body.3)), max: mms(body.0.max(body.2), body.1.max(body.3)) };
    let overlap = |a: Rect, b: Rect| a.min.x < b.max.x && b.min.x < a.max.x && a.min.y < b.max.y && b.min.y < a.max.y;
    let free = |mark: &[Point]| {
        let r: Rect = mark.iter().copied().collect();
        !overlap(r.inflate(mm(0.1)), body)
            && pads.iter().all(|p| !overlap(r.inflate(MASK_EXPANSION + SILK_TO_MASK + mm(0.01)), pad_rect(p)))
            && it.0.iter().all(|i| match &i.kind {
                pcb::Kind::Track { layer: Layer::TopOverlay, a, b, width } => !crosses(r.inflate(width / 2 + mm(0.15)), *a, *b),
                _ => true,
            })
    };
    // Work in the quadrant pad 1 is in: `u` runs outward in x, `v` outward in y.
    let mid = |a: i64, b: i64| (a + b) as f64 / 2e6;
    let (cx, cy) = (mid(one.min.x, one.max.x), mid(one.min.y, one.max.y));
    let (sx, sy) = (if cx <= 0.0 { -1.0 } else { 1.0 }, if cy >= 0.0 { 1.0 } else { -1.0 });
    let far = |s: f64, lo: i64, hi: i64| (s * lo as f64).max(s * hi as f64) / 1e6;
    let (pu, pv) = (far(sx, one.min.x, one.max.x), far(sy, one.min.y, one.max.y));
    let (bu, bv) = (far(sx, body.min.x, body.max.x), far(sy, body.min.y, body.max.y));
    let (u, v) = (sx * cx, sy * cy);
    let at = |u: f64, v: f64| mms(sx * u, sy * v);
    let r = if body.width().min(body.height()) < mm(SMALL_BODY) { DOT_RADIUS.1 } else { DOT_RADIUS.0 };
    let gap = 0.215;
    let (out_u, out_v) = ((pu + gap).max(bu + 0.15) + r, (pv + gap).max(bv + 0.15) + r);
    // Above (or below) pad 1, past the side of the body.
    let beside_body = u.max(bu + r + 0.15);
    let steps = || (0..30).map(|k| f64::from(k) * 0.05);
    let circle = |cu: f64, cv: f64| (0..32).map(|k| f64::from(k) * std::f64::consts::TAU / 32.0).map(|a| at(cu + r * a.cos(), cv + r * a.sin())).collect::<Vec<_>>();
    let mark = steps()
        .take(7)
        .filter(|_| beside_body <= pu)
        .map(|k| circle(beside_body, pv + gap + r + k))
        .chain(steps().take(13).map(|k| circle(out_u + k, v)))
        .chain(steps().take(13).map(|k| circle(u, out_v + k)))
        .chain(steps().flat_map(|k| [circle(out_u + k, v), circle(u, out_v + k), circle(out_u + k, out_v + k)]))
        .find(|m| free(m));
    if let Some(mut outline) = mark {
        // Counter-clockwise, whichever quadrant it was mirrored into.
        if sx * sy < 0.0 {
            outline.reverse();
        }
        it.add(pcb::Kind::Region { layer: Layer::TopOverlay, polygon: Polygon::new(outline), kind: RegionKind::Copper });
    }
}

/// SOT-23-3, -5 or -6 (0.95 mm pitch). Pin 1 top left, counting down the left side then up the right.
/// The pads come from the IPC-7351 generator (`ipc::generate("sot23")`), so this and the
/// `part.footprint.generate` route give the same land pattern for the same package; only the
/// name stays the short `SOT-23-N`.
pub fn sot23(pins: usize) -> Footprint {
    let (mut fp, _) = crate::ipc::generate("sot23", &serde_json::json!({ "pins": pins })).unwrap_or_else(|e| panic!("sot23 pins must be 3, 5 or 6: {e}"));
    fp.name = format!("SOT-23-{pins}");
    fp
}

/// Two rows of pads, pin 1 top left, counting down the left and up the right.
pub(crate) fn dual_row(name: &str, description: &str, n: usize, pitch: f64, x: f64, pad: (f64, f64), body: (f64, f64)) -> Footprint {
    assert!(n >= 4 && n.is_multiple_of(2), "{name}: pin count must be even and at least 4");
    let per = n / 2;
    let y0 = (per as f64 - 1.0) * pitch / 2.0;
    let mut it = Items::default();
    for i in 0..per {
        it.add(smd(&(i + 1).to_string(), mms(-x, y0 - i as f64 * pitch), mms(pad.0, pad.1)));
    }
    for i in 0..per {
        it.add(smd(&(per + i + 1).to_string(), mms(x, -y0 + i as f64 * pitch), mms(pad.0, pad.1)));
    }
    let ty = body.1 / 2.0 + 0.1;
    it.line((-body.0 / 2.0, ty), (body.0 / 2.0, ty));
    it.line((-body.0 / 2.0, -ty), (body.0 / 2.0, -ty));
    pin1_marker(&mut it, (-body.0 / 2.0, -body.1 / 2.0, body.0 / 2.0, body.1 / 2.0));
    it.finish(name, description)
}

/// SOIC with 1.27 mm pitch and a 3.9 mm wide body, 8 to 16 pins.
pub fn soic(pins: usize, pitch: f64) -> Footprint {
    assert!((pitch - 1.27).abs() < 1e-9, "soic is 1.27 mm pitch");
    let h = pins as f64 / 2.0 * pitch - 0.2;
    dual_row(&format!("SOIC-{pins}_3.9mm_P1.27mm"), &format!("SOIC, {pins} pins, 1.27 mm pitch, 3.9 mm body"), pins, pitch, 2.475, (1.95, 0.6), (3.9, h))
}

/// TSSOP with 0.65 mm pitch and a 4.4 mm wide body.
pub fn tssop(pins: usize) -> Footprint {
    let h = pins as f64 / 2.0 * 0.65;
    dual_row(&format!("TSSOP-{pins}_4.4mm_P0.65mm"), &format!("TSSOP, {pins} pins, 0.65 mm pitch, 4.4 mm body"), pins, 0.65, 2.8625, (1.475, 0.4), (4.4, h))
}

/// A generic IC symbol numbered like a two-row package: 1..n/2 down the left, the rest up the right.
pub(crate) fn package_symbol(pins: usize) -> Symbol {
    let per = if pins == 3 { 2 } else { pins / 2 };
    let names: Vec<String> = (1..=pins).map(|i| i.to_string()).collect();
    let mut list = vec![];
    for n in names.iter().take(per) {
        list.push((n.as_str(), n.as_str(), Side::Left));
    }
    for n in names.iter().skip(per).rev() {
        list.push((n.as_str(), n.as_str(), Side::Right));
    }
    ic_symbol(&list)
}

// ---- through hole

/// A 2.54 mm pin header. `rows` is 1 or 2, `cols` the pins per row. Two-row numbering runs
/// across then down (1 2 / 3 4 ...).
pub fn pin_header(rows: usize, cols: usize) -> Part {
    assert!(rows == 1 || rows == 2, "pin_header rows must be 1 or 2");
    let pitch = 2.54;
    let mut it = Items::default();
    for r in 0..cols {
        for c in 0..rows {
            let n = r * rows + c + 1;
            it.add(tht(&n.to_string(), mms(c as f64 * pitch, -(r as f64) * pitch), mm(1.7), mm(1.0), n == 1));
        }
    }
    let (x0, x1) = (-1.33, (rows as f64 - 1.0) * pitch + 1.33);
    let (top, bottom) = (1.33, -((cols - 1) as f64) * pitch - 1.33);
    it.rect(x0, top, x1, bottom);
    let symbol = if rows == 1 {
        let pins = (0..cols).map(|i| pin(&(i + 1).to_string(), &(i + 1).to_string(), mils(0.0, -100.0 * i as f64), 180.0, mil(100.0))).collect();
        let body = Shape::Rect { a: mils(0.0, 50.0), b: mils(100.0, -100.0 * (cols as f64 - 1.0) - 50.0), width: LINE, filled: false };
        Symbol { pins, shapes: vec![body], ..Default::default() }
    } else {
        let names: Vec<String> = (1..=cols * 2).map(|i| i.to_string()).collect();
        let list: Vec<_> = names.iter().enumerate().map(|(i, s)| (s.as_str(), s.as_str(), if i % 2 == 0 { Side::Left } else { Side::Right })).collect();
        ic_symbol(&list)
    };
    let id = format!("HDR-{rows}x{cols:02}-2.54");
    let desc = format!("Pin header, {rows}x{cols}, 2.54 mm");
    part(&id, "J", &desc, "", symbol, it.finish(&format!("PinHeader_{rows}x{cols:02}_P2.54mm"), ""))
}

/// JST PH series S-B-PH-K, 2.0 mm pitch through hole, side entry.
pub fn jst_ph(pins: usize) -> Part {
    let mut it = Items::default();
    for i in 0..pins {
        it.add(pcb::Kind::Pad(Pad {
            name: (i + 1).to_string(),
            at: mms(2.0 * i as f64, 0.0),
            angle: 0.0,
            layer: Layer::MultiLayer,
            shape: if i == 0 { PadShape::Rect } else { PadShape::RoundRect(100) },
            size: pt(mm(1.2), mm(1.75)),
            bottom: None, mid: None, expansion: Default::default(),
            hole: Some(Hole { diameter: mm(0.75), slot: None, plated: true }),
            net: None,
        }));
    }
    let w = 2.0 * (pins as f64 - 1.0);
    it.rect(-1.95, 1.35, w + 1.95, -6.25);
    let names: Vec<String> = (1..=pins).map(|i| i.to_string()).collect();
    let list: Vec<_> = names.iter().map(|s| (s.as_str(), s.as_str(), Side::Left)).collect();
    part(
        &format!("JST-PH-{pins}"),
        "J",
        &format!("JST PH, {pins} pins, 2.0 mm pitch, THT side entry, S{pins}B-PH-K"),
        "",
        ic_symbol(&list),
        it.finish(&format!("JST_PH_S{pins}B-PH-K_1x{pins:02}_P2.00mm_Horizontal"), ""),
    )
}

/// 6 x 6 mm through-hole tactile switch, 4 pins: the two in each row, 6.5 mm apart, are joined inside.
pub fn tactile_switch_6mm() -> Part {
    let mut it = Items::default();
    for (n, x, y) in [("1", -3.25, 2.25), ("1", 3.25, 2.25), ("2", -3.25, -2.25), ("2", 3.25, -2.25)] {
        it.add(tht(n, mms(x, y), mm(2.0), mm(1.1), false));
    }
    it.rect(-3.0, 3.0, 3.0, -3.0);
    pin1_marker(&mut it, (-3.0, -3.0, 3.0, 3.0));
    part("SW-TACT-6MM", "SW", "Tactile switch, 6 x 6 mm, through hole, 4 pins", "", switch_symbol(), it.finish("SW_Push_6mm", ""))
}

/// 3.2 x 2.5 mm 4-pad SMD crystal. Pins 1 and 3 are the crystal, 2 and 4 ground.
pub fn crystal_3225() -> Part {
    // The YXC YSX321SL Top View Suggested Layout: 1.4 x 1.2 pads, 0.8 apart across and 0.5 between the rows.
    let dims = serde_json::json!({"pins": 4, "pad_w": 1.4, "pad_h": 1.2, "gap_x": 0.8, "gap_y": 0.5, "body_l": 3.2, "body_w": 2.5, "name": "Crystal_SMD_3225-4Pin_3.2x2.5mm"});
    let (footprint, _) = crate::ipc::generate("osccc", &dims).expect("the 3225 crystal land builds");
    part("XTAL-3225", "Y", "Crystal, 3.2 x 2.5 mm, 4 pad SMD", "16M", crystal_symbol(), footprint)
}

/// USB Type-C receptacle, HRO TYPE-C-31-M-12 (16 pin, USB 2.0): 12 contact pads where the A/B
/// VBUS and GND pairs share a pad, 2 locating holes and 4 shield slots. Pad and pin numbers are
/// the contact labels on HRO's drawing (rev A, 2020-12-08, LCSC C165948), its "Recommend P.C.B
/// layout" and pin table; a shared pad is `A1B12` for A1/B12. The drawing gives the shell legs no
/// number: `S1` is ours.
pub fn usb_c_16p() -> Part {
    // The HRO TYPE-C-31-M-12 Recommend PCB Layout (drawing 2020.12.08 rev A), built by the `usbc`
    // generator, which names the pads as above.
    let dims = serde_json::json!({
        "pins": 16, "pitch": 0.5, "pad_w": 0.3, "power_w": 0.6, "pad_len": 1.14, "gnd_span": 6.4, "vbus_span": 4.8,
        "peg_span": 5.78, "peg_drill": 0.6, "peg_y": 0.5, "slot_span": 8.65,
        "rear_pad_w": 0.9, "rear_pad_l": 2.0, "rear_drill_w": 0.6, "rear_drill_l": 1.7, "rear_slot_y": 0,
        "front_pad_w": 0.9, "front_pad_l": 1.7, "front_drill_w": 0.6, "front_drill_l": 1.4, "front_slot_y": 4.18,
        "edge_y": 6.29, "body_w": 8.94, "body_l": 7.35, "body_front_y": 6.78, "name": "USB_C_Receptacle_HRO_TYPE-C-31-M-12"
    });
    let (footprint, mut source) = crate::ipc::generate("usbc", &dims).expect("the HRO TYPE-C-31-M-12 land builds");
    source["note"] = "HRO TYPE-C-31-M-12 drawing rev A, 2020.12.08 (LCSC C165948). \
        From its Recommend P.C.B Layout (component side, +/-0.05 mm): contact pads 0.30 and 0.60 wide at 0.50 pitch, VBUS 4.80 and GND 6.40 apart, 1.14 long \
        (1.64 to 0.50 behind the peg centres); pegs 0.60, 5.78 apart; shell slots 8.65 apart, rear 2.00 x 0.90 pad over 1.70 x 0.60, front 1.70 x 0.90 over 1.40 x 0.60, \
        front ones 4.18 from the contacts' front edge; PCB edge 5.79 in front of the peg centres. \
        From its outline views: shell 8.94 x 7.35, its front 6.28 from the pegs, so 0.49 overhangs the board edge. \
        The rear slots have no dimension of their own in the layout: they are where it draws them, on the line of the contacts' front edge, and the side view's leg spacing agrees. \
        The origin (middle of the shell) and the pad name S1 are ours; unverified".into();
    let pins = [
        ("VBUS", "A4B9", Side::Left),
        ("VBUS", "B4A9", Side::Left),
        ("CC1", "A5", Side::Left),
        ("CC2", "B5", Side::Left),
        ("SBU1", "A8", Side::Left),
        ("SBU2", "B8", Side::Left),
        ("D+", "A6", Side::Right),
        ("D+", "B6", Side::Right),
        ("D-", "A7", Side::Right),
        ("D-", "B7", Side::Right),
        ("GND", "A1B12", Side::Bottom),
        ("GND", "B1A12", Side::Bottom),
        ("SHIELD", "S1", Side::Bottom),
    ];
    let mut p = part(
        "USB-C-16P",
        "J",
        "USB Type-C receptacle, USB 2.0, 16 pin (12 contacts + 4 shield slots), HRO TYPE-C-31-M-12",
        "",
        ic_symbol(&pins),
        footprint,
    );
    p.mpn = "TYPE-C-31-M-12".into();
    p.datasheet = "https://www.lcsc.com/datasheet/C165948.pdf".into();
    p.datasheet_rev = "HRO drawing rev A, 2020-12-08, Recommend PCB Layout (contact numbers; the shell legs S1 are unnumbered there)".into();
    p.manufacturer = "HRO (Korean Hroparts)".into();
    p.footprint_source = Some(source);
    p
}

// ---- the registry

pub(crate) fn ic(id: &str, prefix: &str, description: &str, symbol: Symbol, footprint: Footprint) -> Part {
    part(id, prefix, description, "", symbol, footprint)
}

pub(crate) fn ldo(pins: usize) -> Part {
    let (symbol, desc) = if pins == 3 {
        (ic_symbol(&[("IN", "3", Side::Left), ("GND", "1", Side::Bottom), ("OUT", "2", Side::Right)]), "LDO regulator, SOT-23-3: 1 GND, 2 OUT, 3 IN (check against the chosen device)")
    } else {
        (
            ic_symbol(&[("IN", "1", Side::Left), ("EN", "3", Side::Left), ("GND", "2", Side::Bottom), ("NC", "4", Side::Bottom), ("OUT", "5", Side::Right)]),
            "LDO regulator, SOT-23-5: 1 IN, 2 GND, 3 EN, 4 NC, 5 OUT (check against the chosen device)",
        )
    };
    ic(&format!("LDO-SOT23-{pins}"), "U", desc, symbol, sot23(pins))
}

/// Every generated part.
pub fn all() -> Vec<Part> {
    let mut v = vec![];
    for size in ["0402", "0603", "0805", "1206"] {
        for prefix in ["R", "C", "LED"] {
            v.extend(chip(prefix, size));
        }
    }
    v.push(ic("SOT23-NPN", "Q", "NPN transistor, SOT-23: 1 base, 2 emitter, 3 collector", npn_symbol("1", "3", "2"), sot23(3)));
    v.push(ic("SOT23-NMOS", "Q", "N-channel MOSFET, SOT-23: 1 gate, 2 source, 3 drain", nmos_symbol("1", "3", "2"), sot23(3)));
    v.push(ldo(3));
    v.push(ldo(5));
    v.push(ic("SOT23-5", "U", "Generic IC, SOT-23-5", package_symbol(5), sot23(5)));
    v.push(ic("SOT23-6", "U", "Generic IC, SOT-23-6", package_symbol(6), sot23(6)));
    for n in [8, 14, 16] {
        v.push(ic(&format!("SOIC-{n}"), "U", &format!("Generic IC, SOIC-{n}, 1.27 mm pitch"), package_symbol(n), soic(n, 1.27)));
    }
    for n in [14, 20, 28] {
        v.push(ic(&format!("TSSOP-{n}"), "U", &format!("Generic IC, TSSOP-{n}, 0.65 mm pitch"), package_symbol(n), tssop(n)));
    }
    for n in 2..=4 {
        v.push(pin_header(1, n));
    }
    for n in [3, 4, 5, 8] {
        v.push(pin_header(2, n));
    }
    for n in [2, 3, 4, 5, 6] {
        v.push(jst_ph(n));
    }
    v.push(tactile_switch_6mm());
    v.push(crystal_3225());
    v.push(usb_c_16p());
    v.push(crate::multi::dual_opamp());
    v.extend(crate::devices::all());
    v.extend(crate::marks::all());
    v.extend(crate::generics::parts());
    v
}

// QFN, DFN and QFP generators live in `packages`.
pub use crate::packages::{dfn, qfn, qfp};

/// Generator names `footprint_for` knows, with their params, for help texts and pickers.
pub const GENERATORS: &[(&str, &str)] = &[
    ("soic", "pins (8..16, even); pitch 1.27"),
    ("tssop", "pins (8..28, even)"),
    ("sot23", "pins (3, 5 or 6)"),
    ("chip", "size (0201, 0402, 0603, 0805, 1206, 1210, 1812, 2010, 2512)"),
    ("pin_header", "rows (1 or 2), cols"),
    ("jst_ph", "pins (2..6)"),
    ("qfn", "pins (multiple of 4), pitch (mm), body (mm square), ep ([w, h] mm, optional)"),
    ("dfn", "pins (even), pitch (mm), body_w, body_h (mm), ep ([w, h] mm, optional)"),
    ("qfp", "pins (multiple of 4, 16 or more), pitch (0.5 or 0.8 mm), body (mm square), lead_span (mm, optional), ep ([w, h], optional)"),
];

/// The params a quick generator reads, after lowercasing.
pub fn params_of(generator: &str) -> &'static [&'static str] {
    match generator.to_ascii_lowercase().as_str() {
        "soic" => &["pins", "pitch"],
        "tssop" | "sot23" | "sot-23" | "jst_ph" => &["pins"],
        "chip" => &["size"],
        "pin_header" => &["rows", "cols"],
        "qfn" => &["pins", "pitch", "body", "ep"],
        "qfp" => &["pins", "pitch", "body", "lead_span", "ep"],
        "dfn" => &["pins", "pitch", "body_w", "body_h", "ep"],
        _ => &[],
    }
}

/// A footprint from a generator name and its params (see [`GENERATORS`]). The error says what is
/// wrong and what to send instead.
pub fn footprint_for(generator: &str, p: &serde_json::Value) -> Result<Footprint, String> {
    let get = |k: &str| {
        debug_assert!(params_of(generator).contains(&k), "`{k}` is not in params_of({generator})");
        p.get(k)
    };
    let num = |k: &str| get(k).and_then(|v| v.as_f64());
    let need = |k: &str| num(k).ok_or_else(|| format!("footprint `{generator}` needs `{k}` (a number); params: {}", GENERATORS.iter().find(|g| g.0 == generator).map(|g| g.1).unwrap_or("")));
    let int = |k: &str| need(k).map(|v| v as usize);
    let ep = || -> Result<Option<(f64, f64)>, String> {
        match get("ep") {
            None | Some(serde_json::Value::Null) => Ok(None),
            Some(v) => match v.as_array().map(|a| a.iter().filter_map(|x| x.as_f64()).collect::<Vec<_>>()) {
                Some(a) if a.len() == 2 => Ok(Some((a[0], a[1]))),
                _ => Err("`ep` is the exposed pad size as [width, height] in mm, e.g. [2.0, 2.0]".into()),
            },
        }
    };
    let even = |n: usize, lo: usize, hi: usize| if n >= lo && n <= hi && n.is_multiple_of(2) { Ok(n) } else { Err(format!("`{generator}` takes an even pin count from {lo} to {hi}, not {n}")) };
    let quad = |n: usize| if n >= 8 && n.is_multiple_of(4) { Ok(n) } else { Err(format!("`{generator}` takes a pin count that is a multiple of 4 and at least 8, not {n}")) };
    Ok(match generator.to_ascii_lowercase().as_str() {
        "soic" => {
            let pitch = num("pitch").unwrap_or(1.27);
            if (pitch - 1.27).abs() >= 1e-9 {
                return Err(format!("`soic` makes a 1.27 mm pitch only, not {pitch} mm: for this part, give its datasheet dimensions to part.footprint.generate"));
            }
            soic(even(int("pins")?, 8, 16)?, pitch)
        }
        "tssop" => tssop(even(int("pins")?, 8, 28)?),
        "sot23" | "sot-23" => match int("pins")? {
            n @ (3 | 5 | 6) => sot23(n),
            n => return Err(format!("`sot23` takes 3, 5 or 6 pins, not {n}")),
        },
        "chip" => {
            // The IPC-7351B chip land from the same size table the standard library uses.
            let size = get("size").and_then(|v| v.as_str().map(String::from).or_else(|| v.as_u64().map(|n| format!("{n:04}")))).ok_or("`chip` needs `size`: 0201 to 2512, such as 0603")?;
            crate::ipc::generate("chip", &serde_json::json!({"size": size}))?.0
        }
        "pin_header" => {
            let (rows, cols) = (int("rows")?, int("cols")?);
            if !(1..=2).contains(&rows) || cols == 0 || cols > 40 {
                return Err("`pin_header` takes rows 1 or 2 and cols 1 to 40".into());
            }
            pin_header(rows, cols).footprint
        }
        "jst_ph" => match int("pins")? {
            n @ 2..=16 => jst_ph(n).footprint,
            n => return Err(format!("`jst_ph` takes 2 to 16 pins, not {n}")),
        },
        "qfn" => qfn(quad(int("pins")?)?, need("pitch")?, need("body")?, ep()?),
        "qfp" => {
            let pins = int("pins")?;
            if pins < 16 || !pins.is_multiple_of(4) {
                return Err(format!("`qfp` takes a pin count that is a multiple of 4 and at least 16, not {pins}"));
            }
            let pitch = need("pitch")?;
            if (pitch - 0.5).abs() >= 1e-9 && (pitch - 0.8).abs() >= 1e-9 {
                return Err(format!("`qfp` makes a 0.5 or 0.8 mm pitch only, not {pitch} mm: for this part, give its datasheet dimensions to part.footprint.generate"));
            }
            qfp(pins, pitch, need("body")?, num("lead_span"), ep()?)
        }
        "dfn" => dfn(even(int("pins")?, 4, 40)?, need("pitch")?, need("body_w")?, need("body_h")?, ep()?),
        other => return Err(format!("no footprint generator `{other}`; use one of: {}", GENERATORS.iter().map(|g| g.0).collect::<Vec<_>>().join(", "))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn footprint_for_refuses_a_soic_pitch_it_cannot_build() {
        let err = footprint_for("soic", &serde_json::json!({"pins": 8, "pitch": 1.0})).unwrap_err();
        assert!(err.contains("1.27"), "{err}");
        assert_eq!(footprint_for("soic", &serde_json::json!({"pins": 8})).unwrap().name, "SOIC-8_3.9mm_P1.27mm");
    }

    #[test]
    fn footprint_for_refuses_qfp_pins_and_pitch_it_cannot_build() {
        let err = footprint_for("qfp", &serde_json::json!({"pins": 8, "pitch": 0.8, "body": 10})).unwrap_err();
        assert!(err.contains("16"), "{err}");
        let err = footprint_for("qfp", &serde_json::json!({"pins": 16, "pitch": 0.65, "body": 10})).unwrap_err();
        assert!(err.contains("0.5") && err.contains("0.8"), "{err}");
        assert!(footprint_for("qfp", &serde_json::json!({"pins": 32, "pitch": 0.8, "body": 7})).is_ok());
    }
}
