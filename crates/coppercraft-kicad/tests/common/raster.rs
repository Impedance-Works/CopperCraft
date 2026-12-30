//! Fab files as pictures, to compare what two programs plot by the area it covers.

use coppercraft_gerber::read::{Geom, Kind, Layer, Side};
use coppercraft_model::geom::{Point, Rect, distance_to_segment, pt};
use std::path::Path;

pub struct Raster {
    pub width: usize,
    pub bits: Vec<bool>,
}

fn span(lo: i64, hi: i64, zero: i64, pixel: i64, n: usize) -> std::ops::Range<usize> {
    let at = |v: i64| ((v - zero) / pixel).clamp(0, n as i64) as usize;
    at(lo)..at(hi + 2 * pixel)
}

/// `layer` over `area` with pixels of `pixel` nanometres.
pub fn raster(layer: &Layer, area: Rect, pixel: i64) -> Raster {
    let (w, h) = (((area.max.x - area.min.x) / pixel + 1) as usize, ((area.max.y - area.min.y) / pixel + 1) as usize);
    let mut bits = vec![false; w * h];
    let mid = |i: usize, zero: i64| zero + i as i64 * pixel + pixel / 2;
    // In the order of the file: a clear object erases only what was drawn before it.
    for o in &layer.objs {
        let on = !o.clear;
        let mut thick = |a: Point, b: Point, width: i64| {
            let r = width as f64 / 2.0;
            let k = r.ceil() as i64;
            for y in span(a.y.min(b.y) - k, a.y.max(b.y) + k, area.min.y, pixel, h) {
                for x in span(a.x.min(b.x) - k, a.x.max(b.x) + k, area.min.x, pixel, w) {
                    if distance_to_segment(pt(mid(x, area.min.x), mid(y, area.min.y)), a, b) <= r {
                        bits[y * w + x] = on;
                    }
                }
            }
        };
        match &o.geom {
            Geom::Disc { at, d } => thick(*at, *at, *d),
            Geom::Stroke { width, pts } if pts.len() == 1 => thick(pts[0], pts[0], *width),
            Geom::Stroke { width, pts } => pts.windows(2).for_each(|p| thick(p[0], p[1], *width)),
            Geom::Poly(ring) => {
                let (lo, hi) = ring.iter().fold((i64::MAX, i64::MIN), |(l, h), p| (l.min(p.y), h.max(p.y)));
                for y in span(lo, hi, area.min.y, pixel, h) {
                    let at = mid(y, area.min.y);
                    let mut cross: Vec<f64> = (0..ring.len()).filter_map(|i| {
                        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
                        ((a.y > at) != (b.y > at)).then(|| a.x as f64 + (at - a.y) as f64 * (b.x - a.x) as f64 / (b.y - a.y) as f64)
                    }).collect();
                    cross.sort_by(f64::total_cmp);
                    for c in cross.chunks_exact(2) {
                        for x in span(c[0] as i64, c[1] as i64, area.min.x, pixel, w) {
                            let m = mid(x, area.min.x) as f64;
                            if m >= c[0] && m < c[1] {
                                bits[y * w + x] = on;
                            }
                        }
                    }
                }
            }
        }
    }
    Raster { width: w, bits }
}

/// Where two pictures differ over a square of three pixels: more than the rounding of an edge. Each
/// result is its position and whether `a` has the pixel on there.
pub fn differing(a: &Raster, b: &Raster) -> Vec<(usize, usize, bool)> {
    let w = a.width;
    let off: Vec<bool> = a.bits.iter().zip(&b.bits).map(|(a, b)| a != b).collect();
    let h = off.len() / w;
    let mut out = vec![];
    for y in 1..h.saturating_sub(1) {
        for x in 1..w - 1 {
            if off[y * w + x] && (0..9).all(|k| off[(y + k / 3 - 1) * w + x + k % 3 - 1]) {
                out.push((x, y, a.bits[y * w + x]));
            }
        }
    }
    out
}

/// Where two pictures differ over a square of three pixels: more than the rounding of an edge.
pub fn differences(a: &Raster, b: &Raster) -> Vec<(usize, usize)> {
    differing(a, b).into_iter().map(|(x, y, _)| (x, y)).collect()
}

/// Missing and extra pixels between a reference picture and another, beyond edge rounding.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DifferenceCounts {
    /// Pixels the reference has and the other picture lacks.
    pub missing: usize,
    /// Pixels the other picture has and the reference lacks.
    pub extra: usize,
}

impl DifferenceCounts {
    /// Count one differing pixel, saying whether the reference has it.
    pub fn add(&mut self, reference: bool) {
        if reference {
            self.missing += 1;
        } else {
            self.extra += 1;
        }
    }
}

/// The differing pixels of `reference` and `other` beyond edge rounding, counted by side.
pub fn difference_counts(reference: &Raster, other: &Raster) -> DifferenceCounts {
    let mut counts = DifferenceCounts::default();
    for (_, _, reference) in differing(reference, other) {
        counts.add(reference);
    }
    counts
}

/// The keys [`layers`] gives the copper layers of a board with `count` copper layers, top to bottom.
pub fn copper_keys(count: usize) -> Vec<String> {
    (0..count).map(|i| if i == 0 { "Copper Top".to_string() } else if i + 1 == count { "Copper Bottom".to_string() } else { format!("Copper Inner {}", i + 1) }).collect()
}

/// The files in `dir` that are layers of the board, each by what it is.
pub fn layers(dir: &Path) -> Vec<((String, String), Layer)> {
    let name = |l: &Layer| {
        let what = format!("{:?} {:?}", l.kind, l.side);
        if l.kind == Kind::Copper && l.side == Side::Inner { format!("{what} {}", l.copper.unwrap_or(0)) } else { what }
    };
    let mut out: Vec<_> = coppercraft_gerber::read::read_path(dir).unwrap().into_iter().filter(|l| !matches!(l.kind, Kind::Other | Kind::Drill)).map(|l| ((name(&l), l.name.clone()), l)).collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}
