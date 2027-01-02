//! Finishing touches every generated footprint gets: silkscreen kept off the pads (as a fab would
//! clip it) and an IPC courtyard. [`finish_footprint`] is idempotent, so calling it twice is harmless.

use coppercraft_model::geom::{Coord, Point, Rect, mm, pt};
use coppercraft_model::pcb::{self, Footprint, Item, Layer, Pad, PadShape};

/// Solder mask opens this much around a pad by default.
pub const MASK_EXPANSION: Coord = coppercraft_model::expansion::MASK_GROWTH;
/// Silk keeps this far from the mask opening (pad plus [`MASK_EXPANSION`]): the 0.15 mm
/// SilkToSolderMaskClearance in every new board's starter rules, plus 2 um for rounding.
pub const SILK_TO_MASK: Coord = 152_000;
/// IPC-7351 nominal courtyard excess around body and pads.
pub const COURTYARD_EXCESS: Coord = 250_000;
/// Courtyard line width.
pub const COURTYARD_LINE: Coord = 50_000;

/// Clip the silkscreen away from the pads, then add a courtyard if the footprint has none.
pub fn finish_footprint(fp: &mut Footprint) {
    let had_courtyard = fp.items.iter().any(|i| matches!(&i.kind, pcb::Kind::Track { layer, .. } if *layer == Layer::COURTYARD));
    let box_ = (!had_courtyard).then(|| courtyard_rect(fp));
    clip_silk(fp, MASK_EXPANSION + SILK_TO_MASK);
    if let Some(r) = box_.filter(|r| !r.is_empty()) {
        push_courtyard(fp, r);
    }
}

pub(crate) fn push_courtyard(fp: &mut Footprint, r: Rect) {
    let first = fp.items.iter().map(|i| i.id.0).max().unwrap_or(0) + 1;
    let c = [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)];
    for (k, next) in (first..first + 4).enumerate() {
        fp.items.push(Item { id: coppercraft_model::Id(next), origin: None, net: None, kind: pcb::Kind::Track { layer: Layer::COURTYARD, a: c[k], b: c[(k + 1) % 4], width: COURTYARD_LINE } });
    }
}

/// A courtyard from the pads alone, for footprints whose silk outline hugs the pads (chips): the
/// silk sits just outside the pad mask clearance and must not widen the courtyard.
pub fn courtyard_from_pads(fp: &mut Footprint) {
    let pads = Footprint { name: String::new(), description: String::new(), items: fp.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Pad(_))).cloned().collect(), bodies: vec![] };
    let r = courtyard_rect(&pads);
    if !r.is_empty() {
        push_courtyard(fp, r);
    }
}

/// The box of the pads, with a fiducial's wider mask opening accounted for.
fn pads_rect(fp: &Footprint) -> Rect {
    fp.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(pad_rect(p).inflate((p.expansion.mask.unwrap_or(0) - COURTYARD_EXCESS).max(0))) } else { None }).fold(Rect::EMPTY, Rect::union)
}

/// Round a rectangle outward to the courtyard's 0.01 mm grid.
fn round_out(r: Rect) -> Rect {
    let g = mm(0.01);
    Rect { min: pt(r.min.x.div_euclid(g) * g, r.min.y.div_euclid(g) * g), max: pt(-(-r.max.x).div_euclid(g) * g, -(-r.max.y).div_euclid(g) * g) }
}

/// The courtyard rectangle used by generated footprints: pads and silk outline, including the pin 1
/// mark, plus [`COURTYARD_EXCESS`], on a 0.01 mm grid.
pub fn courtyard_rect(fp: &Footprint) -> Rect {
    let mut r = pads_rect(fp);
    for i in &fp.items {
        if let pcb::Kind::Track { layer: Layer::TopOverlay | Layer::BottomOverlay, a, b, .. } = &i.kind {
            r.add(*a);
            r.add(*b);
        }
    }
    if r.is_empty() {
        return r;
    }
    let mut r = r.inflate(COURTYARD_EXCESS);
    let mark = silk_regions(fp);
    if !mark.is_empty() {
        r = r.union(mark.inflate(MARK_MARGIN));
    }
    round_out(r)
}

/// The layers that draw a footprint's body outline: assembly or fabrication, top and bottom.
fn is_body_layer(l: Layer) -> bool {
    matches!(l, Layer::Mechanical(1) | Layer::Mechanical(12) | Layer::Mechanical(13))
}

/// The box of the body: outlines on an assembly or fabrication layer, or the 3D bodies.
fn body_rect(fp: &Footprint) -> Rect {
    let mut r = Rect::EMPTY;
    for b in fp.bodies.iter().filter(|b| b.outline.len() > 2) {
        b.outline.iter().for_each(|p| r.add(*p));
    }
    for i in &fp.items {
        match &i.kind {
            pcb::Kind::Track { layer, a, b, .. } if is_body_layer(*layer) => {
                r.add(*a);
                r.add(*b);
            }
            pcb::Kind::Arc { layer, arc, .. } if is_body_layer(*layer) => r = r.union(arc.bbox()),
            pcb::Kind::Region { layer, polygon, .. } if is_body_layer(*layer) => polygon.outline.iter().for_each(|p| r.add(*p)),
            pcb::Kind::Fill { layer, a, b, .. } if is_body_layer(*layer) => {
                r.add(*a);
                r.add(*b);
            }
            _ => {}
        }
    }
    r
}

/// The box of a silkscreen body outline: lines and arcs only, so pin 1 dots and other filled marks
/// do not count.
fn silk_body_rect(fp: &Footprint) -> Rect {
    let mut r = Rect::EMPTY;
    for i in &fp.items {
        match &i.kind {
            pcb::Kind::Track { layer: Layer::TopOverlay | Layer::BottomOverlay, a, b, .. } => {
                r.add(*a);
                r.add(*b);
            }
            pcb::Kind::Arc { layer: Layer::TopOverlay | Layer::BottomOverlay, arc, .. } => r = r.union(arc.bbox()),
            _ => {}
        }
    }
    r
}

/// The courtyard for an edited footprint: pads and the body outline, or the silk outline when there
/// is no other body, plus `margin`, on the 0.01 mm grid. Pin 1 marks never count.
pub fn fit_courtyard_rect(fp: &Footprint, margin: Coord) -> Rect {
    let mut r = pads_rect(fp);
    let body = body_rect(fp);
    r = r.union(if body.is_empty() { silk_body_rect(fp) } else { body });
    if r.is_empty() {
        return r;
    }
    round_out(r.inflate(margin))
}

/// Cut silk away from the pads and return the length removed, in nanometres.
pub fn trim_silk(fp: &mut Footprint, gap: Coord) -> Coord {
    let length = |fp: &Footprint| -> f64 {
        fp.items.iter().filter_map(|i| match &i.kind {
            pcb::Kind::Track { layer: Layer::TopOverlay | Layer::BottomOverlay, a, b, .. } => Some(((b.x - a.x) as f64).hypot((b.y - a.y) as f64)),
            _ => None,
        }).sum()
    };
    let before = length(fp);
    clip_silk(fp, gap);
    (before - length(fp)).max(0.0).round() as Coord
}

/// What the courtyard keeps beyond the pin 1 mark.
pub const MARK_MARGIN: Coord = 50_000;

/// The bounding box of the filled silk shapes (the pin 1 mark), empty when there are none.
pub fn silk_regions(fp: &Footprint) -> Rect {
    fp.items
        .iter()
        .filter_map(|i| match &i.kind {
            pcb::Kind::Region { layer: Layer::TopOverlay | Layer::BottomOverlay, polygon, .. } => Some(polygon.outline.iter().copied().collect::<Rect>()),
            _ => None,
        })
        .fold(Rect::EMPTY, Rect::union)
}

/// Whether segment a-b enters the box.
pub(crate) fn crosses(r: Rect, a: Point, b: Point) -> bool {
    let (cx, cy) = ((r.min.x + r.max.x) as f64 / 2.0, (r.min.y + r.max.y) as f64 / 2.0);
    let (hw, hh) = ((r.max.x - r.min.x) as f64 / 2.0, (r.max.y - r.min.y) as f64 / 2.0);
    let (t0, t1) = clip(a.x as f64 - cx, a.y as f64 - cy, (b.x - a.x) as f64, (b.y - a.y) as f64, hw, hh);
    t0 <= t1
}

/// A pad's bounding box in the footprint frame.
pub fn pad_rect(p: &Pad) -> Rect {
    let (hw, hh) = (p.size.x / 2, p.size.y / 2);
    [pt(-hw, -hh), pt(hw, -hh), pt(hw, hh), pt(-hw, hh)].into_iter().map(|c| c.rotated(p.angle) + p.at).collect()
}

/// Cut every silk track where it comes within `gap` of a pad (pad outline grown by `gap` plus half
/// the track width). Round pads clip as circles, the rest as their rotated rectangle.
pub fn clip_silk(fp: &mut Footprint, gap: Coord) {
    let pads: Vec<Pad> = fp.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(p.clone()) } else { None }).collect();
    let mut out = Vec::with_capacity(fp.items.len());
    let mut next = fp.items.iter().map(|i| i.id.0).max().unwrap_or(0) + 1;
    for item in std::mem::take(&mut fp.items) {
        let pcb::Kind::Track { layer: layer @ (Layer::TopOverlay | Layer::BottomOverlay), a, b, width } = item.kind else {
            out.push(item);
            continue;
        };
        let mut spans = vec![(0.0f64, 1.0f64)];
        for p in &pads {
            let (t0, t1) = hit(p, a, b, gap + width / 2);
            if t0 < t1 {
                spans = spans.into_iter().flat_map(|(s, e)| [(s, e.min(t0)), (s.max(t1), e)]).filter(|(s, e)| e - s > 1e-9).collect();
            }
        }
        let len = ((b.x - a.x) as f64).hypot((b.y - a.y) as f64);
        let at = |t: f64| pt(a.x + ((b.x - a.x) as f64 * t).round() as Coord, a.y + ((b.y - a.y) as f64 * t).round() as Coord);
        let mut first = true;
        for (s, e) in spans {
            // Drop crumbs shorter than the line is wide.
            if (e - s) * len < width as f64 {
                continue;
            }
            let id = if first { item.id } else { next += 1; coppercraft_model::Id(next - 1) };
            first = false;
            out.push(Item { id, origin: item.origin.clone(), net: None, kind: pcb::Kind::Track { layer, a: at(s), b: at(e), width } });
        }
    }
    fp.items = out;
}

/// The parameter interval of segment a-b that lies inside pad `p` grown by `grow`.
fn hit(p: &Pad, a: Point, b: Point, grow: Coord) -> (f64, f64) {
    // Work in the pad's frame.
    let la = (a - p.at).rotated(-p.angle);
    let lb = (b - p.at).rotated(-p.angle);
    let (ax, ay, dx, dy) = (la.x as f64, la.y as f64, (lb.x - la.x) as f64, (lb.y - la.y) as f64);
    if p.shape == PadShape::Round && p.size.x == p.size.y {
        let r = (p.size.x / 2 + grow) as f64;
        let (qa, qb, qc) = (dx * dx + dy * dy, 2.0 * (ax * dx + ay * dy), ax * ax + ay * ay - r * r);
        let disc = qb * qb - 4.0 * qa * qc;
        if qa == 0.0 || disc <= 0.0 {
            return (1.0, 0.0);
        }
        let sq = disc.sqrt();
        return (((-qb - sq) / (2.0 * qa)).max(0.0), ((-qb + sq) / (2.0 * qa)).min(1.0));
    }
    let (hw, hh) = ((p.size.x / 2 + grow) as f64, (p.size.y / 2 + grow) as f64);
    clip(ax, ay, dx, dy, hw, hh)
}

/// Liang-Barsky: the parameter interval of `(ax, ay) + t (dx, dy)` inside the box `±hw, ±hh`.
fn clip(ax: f64, ay: f64, dx: f64, dy: f64, hw: f64, hh: f64) -> (f64, f64) {
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (q, d) in [(ax + hw, -dx), (hw - ax, dx), (ay + hh, -dy), (hh - ay, dy)] {
        if d == 0.0 {
            if q < 0.0 {
                return (1.0, 0.0);
            }
        } else {
            let t = q / d;
            if d < 0.0 { t0 = t0.max(t) } else { t1 = t1.min(t) }
        }
    }
    (t0, t1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_has_a_courtyard_and_silk_off_its_pads() {
        for p in crate::builtin() {
            let fp = &p.footprint;
            let cy: Vec<_> = fp.items.iter().filter(|i| matches!(&i.kind, pcb::Kind::Track { layer, .. } if *layer == Layer::COURTYARD)).collect();
            assert_eq!(cy.len(), 4, "{} courtyard", p.id);
            let pads: Vec<&Pad> = fp.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(p) } else { None }).collect();
            for i in &fp.items {
                if let pcb::Kind::Track { layer: Layer::TopOverlay, a, b, width } = &i.kind {
                    for pad in &pads {
                        let (t0, t1) = hit(pad, *a, *b, MASK_EXPANSION + SILK_TO_MASK + width / 2 - 1000);
                        assert!(t0 >= t1, "{}: silk {a:?}-{b:?} over pad {}", p.id, pad.name);
                    }
                }
            }
            // Running it again changes nothing.
            let mut again = fp.clone();
            finish_footprint(&mut again);
            assert_eq!(&again, fp, "{}", p.id);
        }
    }

    #[test]
    fn leds_keep_their_cathode_mark() {
        for p in crate::builtin().into_iter().filter(|p| p.id.starts_with("LED-")) {
            let silk = p.footprint.items.iter().filter(|i| matches!(&i.kind, pcb::Kind::Track { layer: Layer::TopOverlay, .. })).count();
            assert!(silk >= 1, "{} lost its cathode mark to clipping", p.id);
        }
    }

    /// Across the whole library: pin 1 is marked with a filled round dot, never an arrow or a dash,
    /// and the dot keeps off the pads' mask clearance and the other silk, inside the courtyard.
    #[test]
    fn pin1_is_a_round_dot() {
        const MARKED: [&str; 16] = ["FFC_GCT", "SOIC", "TSSOP", "MSOP", "SSOP", "SOT", "TO-252", "TO-263", "QFN", "DFN", "WSON", "QFP", "LED_PLCC4", "Crystal_SMD", "SW_Push", "BGA"];
        let all = crate::starter();
        let mut marked = 0;
        for p in all {
            let fp = &p.footprint;
            let pads: Vec<&Pad> = fp.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(p) } else { None }).collect();
            let silk: Vec<(Point, Point, Coord)> = fp.items.iter().filter_map(|i| if let pcb::Kind::Track { layer: Layer::TopOverlay, a, b, width } = i.kind { Some((a, b, width)) } else { None }).collect();
            let marks: Vec<Vec<Point>> = fp.items.iter().filter_map(|i| if let pcb::Kind::Region { layer: Layer::TopOverlay, polygon, .. } = &i.kind { Some(polygon.outline.clone()) } else { None }).collect();
            // A part with no pads has no pin 1 to mark; its filled silk areas are the artwork.
            if pads.is_empty() {
                continue;
            }
            let wants = MARKED.iter().any(|m| fp.name.contains(m)) && pads.len() > 1;
            let expected_marks = if fp.name == "RaspberryPi_CM5" { 2 } else { usize::from(wants) };
            assert_eq!(marks.len(), expected_marks, "{} ({}) pin 1 marks", p.id, fp.name);
            // Outline lines are long, come in mirrored pairs, join other lines or carry on one (where
            // a pad cut them); a lone one-sided dash does none of that.
            if pads.iter().map(|q| &q.name).collect::<std::collections::HashSet<_>>().len() > 2 {
                for &(a, b, _) in &silk {
                    let near = |p: Point, q: Point| (p.x - q.x).abs() < mm(0.01) && (p.y - q.y).abs() < mm(0.01);
                    let joined = silk.iter().any(|&(c, d, _)| (c, d) != (a, b) && [c, d].iter().any(|&e| near(a, e) || near(b, e)));
                    let mirrored = [(-1, 1), (1, -1)].iter().any(|&(x, y)| {
                        let (ma, mb) = (pt(a.x * x, a.y * y), pt(b.x * x, b.y * y));
                        silk.iter().any(|&(c, d, _)| (c, d) != (a, b) && (near(ma, c) && near(mb, d) || near(ma, d) && near(mb, c)))
                    });
                    let long = ((b.x - a.x) as f64).hypot((b.y - a.y) as f64) > mm(2.0) as f64;
                    let vertical = (a.x - b.x).abs() < mm(0.01);
                    let in_line = silk.iter().any(|&(c, d, _)| (c, d) != (a, b) && if vertical { (c.x - a.x).abs() < mm(0.01) && (d.x - a.x).abs() < mm(0.01) } else { (c.y - a.y).abs() < mm(0.01) && (d.y - a.y).abs() < mm(0.01) });
                    assert!(long || joined || mirrored || in_line, "{} ({}): lone silk dash {a:?}-{b:?}", p.id, fp.name);
                }
            }
            for m in marks {
                marked += 1;
                let r: Rect = m.iter().copied().collect();
                // Round, and wide enough to print: 0.3 to 0.5 mm across.
                let (c, d) = (pt((r.min.x + r.max.x) / 2, (r.min.y + r.max.y) / 2), r.width());
                assert!(m.len() >= 24 && m.iter().all(|q| (((q.x - c.x) as f64).hypot((q.y - c.y) as f64) - d as f64 / 2.0).abs() < 2_000.0), "{} ({}): the pin 1 mark is not a round dot", p.id, fp.name);
                assert!((mm(0.3)..=mm(0.5)).contains(&d), "{}: a {d} nm dot", p.id);
                for q in &pads {
                    let c = r.inflate(MASK_EXPANSION + SILK_TO_MASK);
                    let o = pad_rect(q);
                    assert!(!(c.min.x < o.max.x && o.min.x < c.max.x && c.min.y < o.max.y && o.min.y < c.max.y), "{}: mark over pad {}", p.id, q.name);
                }
                for &(a, b, width) in &silk {
                    assert!(!crosses(r.inflate(width / 2 + mm(0.1)), a, b), "{}: mark touches silk {a:?}-{b:?}", p.id);
                }
                let cy: Rect = fp.items.iter().filter_map(|i| if let pcb::Kind::Track { layer, a, .. } = i.kind { (layer == Layer::COURTYARD).then_some(a) } else { None }).collect();
                assert!(cy.min.x <= r.min.x && cy.min.y <= r.min.y && cy.max.x >= r.max.x && cy.max.y >= r.max.y, "{}: mark outside the courtyard", p.id);
                // Near pad 1, and nearer to it than to any other pad.
                let centre = pt((r.min.x + r.max.x) / 2, (r.min.y + r.max.y) / 2);
                let from = |q: &Pad| {
                    let o = pad_rect(q);
                    let d = |v: Coord, lo: Coord, hi: Coord| (lo - v).max(v - hi).max(0) as f64;
                    d(centre.x, o.min.x, o.max.x).hypot(d(centre.y, o.min.y, o.max.y))
                };
                let first = |name: &str| name == "1" || name == "A1" || fp.name == "RaspberryPi_CM5" && name == "101";
                let one = pads.iter().filter(|q| first(&q.name)).map(|q| from(q)).fold(f64::MAX, f64::min);
                let other = pads.iter().filter(|q| !first(&q.name)).map(|q| from(q)).fold(f64::MAX, f64::min);
                assert!(one < other && one < mm(1.5) as f64, "{} ({}): mark does not point at pin 1 or the second connector's pin 101", p.id, fp.name);
            }
        }
        assert!(marked > 30, "only {marked} parts have a mark");
    }

    /// Every generated footprint has its designator in the same place: centred above the courtyard,
    /// just clear of it, one size, reading left to right.
    #[test]
    fn designators_are_centred_above_the_courtyard() {
        let library = crate::starter().iter().cloned().chain(crate::builtin()).map(|p| (p.id, p.footprint));
        let mut wrong = vec![];
        let mut seen = 0;
        for (what, fp) in library.chain(crate::ipc::tests::examples()) {
            let cy: Rect = fp.items.iter().filter_map(|i| if let pcb::Kind::Track { layer, a, .. } = i.kind { (layer == Layer::COURTYARD).then_some(a) } else { None }).collect();
            let texts: Vec<&pcb::Text> = fp.items.iter().filter_map(|i| if let pcb::Kind::Text(t) = &i.kind { (t.text == ".Designator").then_some(t) } else { None }).collect();
            let [t] = texts[..] else {
                if texts.len() > 1 || fp.items.iter().any(|i| matches!(&i.kind, pcb::Kind::Pad(_))) {
                    wrong.push(format!("{what} ({}): {} designator texts, want 1", fp.name, texts.len()));
                }
                continue;
            };
            seen += 1;
            let ink: Rect = coppercraft_model::stroke_font::strokes_spaced("U1", t.height, false, false).into_iter().flat_map(|(a, b)| [t.at + a, t.at + b]).collect::<Rect>().inflate(t.stroke / 2);
            let off = (ink.min.x + ink.max.x) / 2 - (cy.min.x + cy.max.x) / 2;
            let gap = ink.min.y - cy.max.y;
            if off.abs() > 2 || (gap - mm(0.25)).abs() > 2 || t.height != mm(1.0) || t.angle != 0.0 {
                wrong.push(format!("{what} ({}): {off} nm off centre, {gap} nm above, {} high", fp.name, t.height));
            }
        }
        assert!(seen > 100, "only {seen} footprints have a designator");
        assert!(wrong.is_empty(), "{} of {seen}:\n{}", wrong.len(), wrong.iter().take(20).cloned().collect::<Vec<_>>().join("\n"));
    }

    #[test]
    fn tact_switch_outline_is_cut_at_the_pads() {
        let sw = crate::builtin().into_iter().find(|p| p.id == "SW-TACT-6MM").unwrap();
        let silk: Vec<f64> = sw.footprint.items.iter().filter_map(|i| if let pcb::Kind::Track { layer: Layer::TopOverlay, a, b, .. } = i.kind { Some(((b.x - a.x) as f64).hypot((b.y - a.y) as f64)) } else { None }).collect();
        assert!(silk.len() >= 4 && silk.iter().all(|l| *l < mm(6.0) as f64), "the 6 mm square should be cut back at its four pads: {silk:?}");
    }
}
