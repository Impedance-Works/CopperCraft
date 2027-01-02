//! Silkscreen never prints on exposed copper: like a fab's CAM step, the legend files erase every
//! solder mask opening of their side, and [`silk_warnings`] reports where that cut something.

use crate::gbr::{Ap, Attr, Gerber, Prim};
use crate::collect::{self, Opener};
use crate::Options;
use coppercraft_geom::{Coord, Point, Polygon, Rect, distance_to_segment, pt, segment_distance, to_mm};
use coppercraft_model::Id;
use coppercraft_model::pcb::Board;
use std::collections::BTreeSet;

/// A legend file: the silk drawn dark, then the mask openings erased from it.
pub(crate) fn clipped_file(silk: &[Prim], mask: &[Prim], attrs: &[String]) -> String {
    let mut g = Gerber::new();
    for p in silk {
        g.add(p, &Attr::default());
    }
    let mut open: Vec<(Rect, &Prim)> = mask.iter().map(|m| (bbox(m), m)).collect();
    open.sort_by_key(|o| o.0.min.x);
    let widest = open.iter().map(|o| o.0.width()).max().unwrap_or(0);
    if silk.iter().any(|s| {
        let b = bbox(s);
        nearby(&open, widest, b).iter().any(|o| touches(s, o.1))
    }) {
        for m in mask {
            g.add_clear(m);
        }
    }
    g.finish(attrs)
}

/// A silkscreen stroke that crosses solder mask openings, so the Gerber has it clipped.
pub struct Cut {
    /// 0 for the top, 1 for the bottom.
    pub side: usize,
    /// The middle of where it meets the first of them.
    pub at: Point,
    /// What made the openings it crosses, each kind once.
    pub over: Vec<Opener>,
    /// The silkscreen object, and the index of its part.
    pub item: Id,
    pub part: Option<usize>,
}

/// Every silkscreen stroke the legend files clip, top side first. None when the board keeps silk
/// over mask openings.
pub fn silk_cuts(board: &Board, opts: &Options) -> Vec<Cut> {
    if board.silk_over_mask {
        return vec![];
    }
    let c = collect::collect(board, opts);
    let mut out = vec![];
    for side in [0, 1] {
        // Sorted from left to right, so a stroke is held against the few openings near it.
        let mut open: Vec<(Rect, (&Prim, Opener))> = c.mask[side].iter().zip(&c.mask_by[side]).map(|(m, by)| (bbox(m), (m, by.kind))).collect();
        open.sort_by_key(|o| o.0.min.x);
        let widest = open.iter().map(|o| o.0.width()).max().unwrap_or(0);
        for (s, by) in c.silk[side].iter().zip(&c.silk_by[side]) {
            let b = bbox(s);
            let hit: Vec<_> = nearby(&open, widest, b).iter().filter(|o| touches(s, o.1.0)).collect();
            let Some((r, _)) = hit.first() else { continue };
            let at = Rect::new(pt(b.min.x.max(r.min.x), b.min.y.max(r.min.y)), pt(b.max.x.min(r.max.x), b.max.y.min(r.max.y))).centre();
            let over: BTreeSet<Opener> = hit.iter().map(|h| h.1.1).collect();
            out.push(Cut { side, at, over: over.into_iter().collect(), item: by.item, part: by.part });
        }
    }
    out
}

/// One line per side where silk overlaps a solder mask opening and was clipped from the Gerber.
pub fn silk_warnings(board: &Board, opts: &Options) -> Vec<String> {
    let cuts = silk_cuts(board, opts);
    [(0, "top"), (1, "bottom")].into_iter().filter_map(|(side, name)| {
        let hits: Vec<&Cut> = cuts.iter().filter(|c| c.side == side).collect();
        let at: Vec<String> = hits.iter().take(5).map(|c| format!("({:.2}, {:.2})", to_mm(c.at.x), to_mm(c.at.y))).collect();
        let over: Vec<String> = [(Opener::Pad, "pads"), (Opener::Via, "vias"), (Opener::Drawn, "openings drawn on the mask layer")].into_iter()
            .map(|(kind, what)| (hits.iter().filter(|c| c.over.contains(&kind)).count(), what)).filter(|(n, _)| *n > 0).map(|(n, what)| format!("{n} over {what}")).collect();
        (!hits.is_empty()).then(|| format!(
            "{} {name} silkscreen stroke(s) cross solder mask openings ({}) near {}{}; they were clipped from the Gerber. Move the text (pcb.text.move) or the part, or cover the vias with solder mask; reports.silkscreen_cut lists each one.",
            hits.len(),
            over.join(", "),
            at.join(", "),
            if hits.len() > 5 { " and more" } else { "" }
        ))
    }).collect()
}

/// The openings whose left edge is close enough to `b` to meet it, from an x-sorted list.
fn nearby<T>(open: &[(Rect, T)], widest: Coord, b: Rect) -> &[(Rect, T)] {
    let from = open.partition_point(|o| o.0.min.x < b.min.x - widest);
    let to = open[from..].partition_point(|o| o.0.min.x <= b.max.x);
    &open[from..from + to]
}

fn flash_rect(at: Point, ap: &Ap) -> Rect {
    let (w, h) = match *ap {
        Ap::C(d) => (d, d),
        Ap::R(w, h) | Ap::O(w, h) | Ap::RoundRect(w, h, _) => (w, h),
    };
    Rect::new(at - pt(w / 2, h / 2), at + pt(w / 2, h / 2))
}

fn bbox(p: &Prim) -> Rect {
    match p {
        Prim::Flash(at, ap) => flash_rect(*at, ap),
        Prim::Draw(a, b, w) => Rect::new(*a, *b).inflate(w / 2),
        Prim::Arc(arc, w) => arc.bbox().inflate(w / 2),
        Prim::Region(poly) => poly.bbox(),
    }
}

/// Whether silk primitive `s` overlaps mask opening `m`: exact for straight strokes against round
/// and rectangular openings, by bounding box otherwise.
fn touches(s: &Prim, m: &Prim) -> bool {
    let (sb, mb) = (bbox(s), bbox(m));
    if !sb.intersects(&mb) {
        return false;
    }
    let Prim::Draw(a, b, w) = s else { return true };
    match m {
        Prim::Flash(c, Ap::C(d)) => distance_to_segment(*c, *a, *b) < (d + w) as f64 / 2.0,
        Prim::Region(poly) => stroke_hits_poly(*a, *b, *w, poly),
        _ => seg_hits_rect(*a, *b, mb.inflate(w / 2)),
    }
}

/// Whether a stroke `a`-`b` of width `w` overlaps `poly`, with its holes left open.
fn stroke_hits_poly(a: Point, b: Point, w: Coord, poly: &Polygon) -> bool {
    let r = w as f64 / 2.0;
    let near = |ring: &[Point]| (0..ring.len()).any(|i| segment_distance(a, b, ring[i], ring[(i + 1) % ring.len()]) < r);
    near(&poly.outline) || poly.holes.iter().any(|h| near(h)) || poly.contains(a)
}

/// Liang-Barsky: does segment a-b pass through (strictly inside) rectangle r?
fn seg_hits_rect(a: Point, b: Point, r: Rect) -> bool {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    let edges: [(f64, f64); 4] = [((a.x - r.min.x) as f64, -dx), ((r.max.x - a.x) as f64, dx), ((a.y - r.min.y) as f64, -dy), ((r.max.y - a.y) as f64, dy)];
    for (q, d) in edges {
        if d == 0.0 {
            if q <= 0.0 {
                return false;
            }
        } else {
            let t = q / d;
            if d < 0.0 { t0 = t0.max(t) } else { t1 = t1.min(t) }
        }
    }
    t0 < t1
}
