//! "Designed in CopperCraft" badges: the mark in gold (bare copper, plated by the fab) with the words
//! and a frame on silkscreen. No pins or pads.

use super::generate::{Items, part};
use super::tidy::{COURTYARD_EXCESS, finish_footprint, push_courtyard};
use super::{LINE, Part, mils};
use coppercraft_model::Param;
use coppercraft_model::geom::{Arc, Coord, Point, Polygon, Rect, mm, pt, ring_contains};
use coppercraft_model::pcb::{self, Footprint, Kind, Layer, RegionKind};
use coppercraft_model::sch::{Justify, PartType, Shape, Symbol, Text};
use coppercraft_model::sch_look::TEXT_H;

/// The badge is drawn 364 by 88, y down, and the mark in its own box of 74 by 64, `MARK_AT` in it.
const BADGE: (f64, f64) = (364.0, 88.0);
const MARK: (f64, f64) = (74.0, 64.0);
const MARK_AT: (f64, f64) = (15.0, 12.0);
/// The mark is drawn from 4 to 60 in its box.
const MARK_HEIGHT: f64 = 56.0;
/// The frame's line, and the radius of its corners along the middle of it.
const FRAME: (f64, f64) = (3.0, 12.5);

/// The three shapes of `logo-mono.svg`.
const GOLD: &[&[(f64, f64)]] = &[
    &[(22.0, 4.0), (50.0, 4.0), (40.0, 20.0), (29.0, 20.0), (20.0, 32.0), (29.0, 44.0), (40.0, 44.0), (50.0, 60.0), (22.0, 60.0), (2.0, 32.0)],
    &[(54.0, 4.0), (72.0, 4.0), (62.0, 20.0), (44.0, 20.0)],
    &[(44.0, 44.0), (62.0, 44.0), (72.0, 60.0), (54.0, 60.0)],
];
/// The copper under them is one piece, so the thin gaps are only solder mask, whatever the size.
const COPPER: &[(f64, f64)] = &[(22.0, 4.0), (72.0, 4.0), (62.0, 20.0), (29.0, 20.0), (20.0, 32.0), (29.0, 44.0), (62.0, 44.0), (72.0, 60.0), (22.0, 60.0), (2.0, 32.0)];

/// Puts the artwork on the board: `middle` of it goes to 0, 0 and a unit is `unit` long.
struct Art {
    middle: (f64, f64),
    unit: f64,
}

impl Art {
    fn at(&self, x: f64, y: f64) -> Point {
        pt(((x - self.middle.0) * self.unit).round() as Coord, ((self.middle.1 - y) * self.unit).round() as Coord)
    }

    fn ring(&self, corners: &[(f64, f64)], shift: (f64, f64)) -> Vec<Point> {
        corners.iter().map(|&(x, y)| self.at(x + shift.0, y + shift.1)).collect()
    }

    /// The mark, with its box's corner at `corner`.
    fn mark(&self, it: &mut Items, corner: (f64, f64)) {
        let mut add = |layer, ring| it.add(Kind::Region { layer, polygon: Polygon::new(self.ring(ring, corner)), kind: RegionKind::Copper });
        add(Layer::Copper(0), COPPER);
        GOLD.iter().for_each(|ring| add(Layer::TopSolder, ring));
    }

    /// The words, as `brand.py` drew them.
    fn words(&self, it: &mut Items) {
        let rings = include_str!("badge.txt").lines().filter(|l| !l.starts_with('#')).map(|l| {
            let corners: Vec<(f64, f64)> = l.split(' ').filter_map(|p| p.split_once(',')).filter_map(|(x, y)| Some((x.parse::<f64>().ok()? / 100.0, y.parse::<f64>().ok()? / 100.0))).collect();
            self.ring(&corners, (0.0, 0.0))
        });
        // A ring inside another is the hole of its letter.
        let all: Vec<Polygon> = rings.map(Polygon::new).collect();
        let (inner, mut letters): (Vec<Polygon>, Vec<Polygon>) = all.iter().cloned().partition(|r| all.iter().any(|o| o != r && o.contains(r.outline[0])));
        for hole in inner {
            if let Some(l) = letters.iter_mut().find(|l| ring_contains(&l.outline, hole.outline[0])) {
                l.holes.push(hole.outline);
            }
        }
        for polygon in letters {
            it.add(Kind::Region { layer: Layer::TopOverlay, polygon, kind: RegionKind::Copper });
        }
    }

    fn frame(&self, it: &mut Items) {
        let ((line, r), (w, h)) = (FRAME, BADGE);
        let (width, radius) = ((line * self.unit).round() as Coord, (r * self.unit).round() as Coord);
        let (l, t, right, b) = (line / 2.0, line / 2.0, w - line / 2.0, h - line / 2.0);
        for (from, to) in [((l + r, t), (right - r, t)), ((right, t + r), (right, b - r)), ((right - r, b), (l + r, b)), ((l, b - r), (l, t + r))] {
            it.add(Kind::Track { layer: Layer::TopOverlay, a: self.at(from.0, from.1), b: self.at(to.0, to.1), width });
        }
        for (x, y, start) in [(right - r, t + r, 0.0), (l + r, t + r, 90.0), (l + r, b - r, 180.0), (right - r, b - r, 270.0)] {
            it.add(Kind::Arc { layer: Layer::TopOverlay, arc: Arc { centre: self.at(x, y), radius, start, sweep: 90.0 }, width });
        }
    }
}

fn symbol(words: &str) -> Symbol {
    Symbol {
        pins: vec![],
        shapes: vec![
            Shape::Rect { a: mils(-700.0, 150.0), b: mils(700.0, -150.0), width: LINE, filled: false },
            Shape::Text(Text { at: Point::ZERO, text: words.into(), size: TEXT_H, angle: 0.0, justify: Justify::MiddleCentre, font: Default::default() }),
        ],
        ..Default::default()
    }
}

/// A part from its artwork, `size` wide and high.
fn mark_part(id: &str, words: &str, description: &str, items: Items, size: (f64, f64)) -> Part {
    let mut fp = Footprint { name: id.replace('-', "_"), description: description.into(), items: items.0, bodies: vec![] };
    let g = mm(0.01);
    let half = |v: f64| -(-(v / 2.0).ceil() as Coord - COURTYARD_EXCESS).div_euclid(g) * g;
    let corner = pt(half(size.0), half(size.1));
    push_courtyard(&mut fp, Rect { min: pt(-corner.x, -corner.y), max: corner });
    finish_footprint(&mut fp);
    let mut p = part(id, "LOGO", description, "", symbol(words), fp);
    p.params.push(Param { name: pcb::COMPONENT_KIND.into(), value: PartType::StandardNoBom.label().into() });
    p.params.push(Param { name: pcb::PICK_AND_PLACE.into(), value: "No".into() });
    p.checked_against = "CopperCraft brand artwork (apps/coppercraft/assets/brand/brand.py)".into();
    p
}

/// The badge in S, M and L, by its height, and the mark alone for a small board.
pub fn all() -> Vec<Part> {
    let badge = |(size, high): (&str, u32)| {
        let unit = mm(high.into()) as f64 / BADGE.1;
        let art = Art { middle: (BADGE.0 / 2.0, BADGE.1 / 2.0), unit };
        let mut it = Items::default();
        art.mark(&mut it, MARK_AT);
        art.words(&mut it);
        art.frame(&mut it);
        let (w, h) = (BADGE.0 * unit, BADGE.1 * unit);
        let about = format!("Designed in CopperCraft, gold and silkscreen badge, {:.1} x {high} mm (gold needs an ENIG finish)", w / 1e6);
        mark_part(&format!("CopperCraft-Logo-{size}"), "Designed in CopperCraft", &about, it, (w, h))
    };
    let mark = {
        let unit = mm(4.0) as f64 / MARK_HEIGHT;
        let mut it = Items::default();
        Art { middle: (MARK.0 / 2.0, MARK.1 / 2.0), unit }.mark(&mut it, (0.0, 0.0));
        mark_part("CopperCraft-Mark", "CopperCraft", "CopperCraft mark in gold, 5 x 4 mm (gold needs an ENIG finish)", it, ((MARK.0 - 4.0) * unit, MARK_HEIGHT * unit))
    };
    [("S", 6), ("M", 8), ("L", 12)].into_iter().map(badge).chain([mark]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn starter(id: &str) -> &'static Part {
        crate::starter().iter().find(|p| p.id == id).unwrap_or_else(|| panic!("no {id}"))
    }

    fn regions(p: &Part, on: Layer) -> Vec<&Polygon> {
        p.footprint.items.iter().filter_map(|i| match &i.kind {
            Kind::Region { layer, polygon, .. } if *layer == on => Some(polygon),
            _ => None,
        }).collect()
    }

    #[test]
    fn a_badge_has_a_gold_mark_and_silk_words_a_fab_can_print() {
        for (id, high) in [("CopperCraft-Logo-S", 6.0), ("CopperCraft-Logo-M", 8.0), ("CopperCraft-Logo-L", 12.0)] {
            let p = starter(id);
            assert!(p.symbol.pins.is_empty() && !p.footprint.items.iter().any(|i| matches!(i.kind, Kind::Pad(_))), "{id} has pins or pads");
            // "Designed in" is 10 letters and a dot more for each i, "CopperCraft" 11 letters.
            let words = regions(p, Layer::TopOverlay);
            assert_eq!(words.len(), 23, "{id}");
            assert_eq!(words.iter().map(|w| w.holes.len()).sum::<usize>(), 11, "{id}: D, e, g, e, d, o, p, p, e and a have holes");
            let ink: Rect = words.iter().flat_map(|w| w.outline.iter().copied()).collect();
            let mut frame = Rect::EMPTY;
            for i in &p.footprint.items {
                if let Kind::Track { layer: Layer::TopOverlay, a, b, width } = i.kind {
                    assert!(width >= mm(0.15), "{id} frame");
                    frame = frame.union(Rect::new(a, b).inflate(width / 2));
                }
            }
            assert!((frame.height() - mm(high)).abs() <= 2, "{id} is {} nm high", frame.height());
            assert!(frame.inflate(-mm(0.3)).union(ink) == frame.inflate(-mm(0.3)), "{id}: the words touch the frame");
            // The words keep the solder mask clearance from the gold.
            let gold: Rect = regions(p, Layer::TopSolder).iter().flat_map(|w| w.outline.iter().copied()).collect();
            assert!(ink.min.x - gold.max.x >= mm(0.15) && gold.min.x - frame.min.x >= mm(0.5), "{id}");
        }
    }

    #[test]
    fn every_opening_of_the_mark_is_over_its_copper() {
        for id in ["CopperCraft-Logo-S", "CopperCraft-Logo-M", "CopperCraft-Logo-L", "CopperCraft-Mark"] {
            let p = starter(id);
            let (copper, gold) = (regions(p, Layer::Copper(0)), regions(p, Layer::TopSolder));
            assert_eq!((copper.len(), gold.len()), (1, 3), "{id}");
            for g in gold {
                let c = g.outline.iter().fold(Point::ZERO, |s, p| s + *p);
                let n = g.outline.len() as Coord;
                // Each corner, moved a little towards the middle where the shape is convex.
                if n == 4 {
                    let c = pt(c.x / n, c.y / n);
                    assert!(g.outline.iter().all(|q| copper[0].contains(pt(q.x + (c.x - q.x) / 50, q.y + (c.y - q.y) / 50))), "{id}");
                }
            }
        }
        let gold: Rect = regions(starter("CopperCraft-Mark"), Layer::TopSolder).iter().flat_map(|w| w.outline.iter().copied()).collect();
        assert!((gold.width() - mm(5.0)).abs() <= 2 && (gold.height() - mm(4.0)).abs() <= 2);
    }
}
