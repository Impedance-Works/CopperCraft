//! "Designed in CopperCraft" marks: the CopperCraft logo and wording on silkscreen, with no pins or pads.

use super::generate::{Items, part};
use super::tidy::{COURTYARD_EXCESS, finish_footprint, push_courtyard};
use super::{LINE, Part, SILK, mils};
use coppercraft_model::Param;
use coppercraft_model::geom::{Coord, Point, Polygon, Rect, mm, pt};
use coppercraft_model::pcb::{self, Footprint, Layer, RegionKind};
use coppercraft_model::sch::{Justify, PartType, Shape, Symbol, Text};
use coppercraft_model::sch_look::TEXT_H;
use coppercraft_model::stroke_font::strokes_spaced;

/// The box of the logo artwork is 74 by 64, with its drawn height 56, in y-down units.
const BOX_MIDDLE: (f64, f64) = (37.0, 32.0);
const ART_HEIGHT: f64 = 56.0;

/// The three filled shapes of `logo-mono.svg`, in its box, y down.
const POLYGONS: &[&[(f64, f64)]] = &[
    &[(22.0, 4.0), (50.0, 4.0), (40.0, 20.0), (29.0, 20.0), (20.0, 32.0), (29.0, 44.0), (40.0, 44.0), (50.0, 60.0), (22.0, 60.0), (2.0, 32.0)],
    &[(54.0, 4.0), (72.0, 4.0), (62.0, 20.0), (44.0, 20.0)],
    &[(44.0, 44.0), (62.0, 44.0), (72.0, 60.0), (54.0, 60.0)],
];

fn logo(corners: &[(f64, f64)], height: Coord) -> Polygon {
    let at = |x: f64, y: f64| pt(((x - BOX_MIDDLE.0) * height as f64 / ART_HEIGHT).round() as Coord, ((BOX_MIDDLE.1 - y) * height as f64 / ART_HEIGHT).round() as Coord);
    Polygon::new(corners.iter().map(|&(x, y)| at(x, y)).collect())
}

fn ink(text: &str, height: Coord) -> Rect {
    strokes_spaced(text, height, false, false).into_iter().flat_map(|(a, b)| [a, b]).collect()
}

fn symbol() -> Symbol {
    Symbol {
        pins: vec![],
        shapes: vec![
            Shape::Rect { a: mils(-700.0, 150.0), b: mils(700.0, -150.0), width: LINE, filled: false },
            Shape::Text(Text { at: Point::ZERO, text: "Designed in CopperCraft".into(), size: TEXT_H, angle: 0.0, justify: Justify::MiddleCentre, font: Default::default() }),
        ],
        ..Default::default()
    }
}

fn footprint(name: &str, description: &str, logo_height: Coord, text_height: Coord) -> Footprint {
    let mut it = Items::default();
    let mut bounds = Rect::EMPTY;
    for &corners in POLYGONS {
        let polygon = logo(corners, logo_height);
        for p in &polygon.outline {
            bounds.add(*p);
        }
        it.add(pcb::Kind::Region { layer: Layer::TopOverlay, polygon, kind: RegionKind::Copper });
    }
    // The words sit to the right of the logo, in two lines centred on it.
    let left = (logo_height as f64 * 35.0 / ART_HEIGHT + text_height as f64 * 0.5).round() as Coord;
    let stroke = SILK.max(text_height / 10);
    let pitch = (text_height as f64 * 1.5).round() as Coord;
    let lines = ["Designed in", "CopperCraft"];
    let (top, bottom) = (ink(lines[0], text_height), ink(lines[1], text_height));
    let top_y = ((pitch as f64 - top.max.y as f64 - bottom.min.y as f64) / 2.0).round() as Coord;
    for (text, y, box_) in [(lines[0], top_y, top), (lines[1], top_y - pitch, bottom)] {
        let at = pt(left, y);
        let tb = Rect::new(box_.min + at, box_.max + at).inflate(stroke / 2);
        bounds.add(tb.min);
        bounds.add(tb.max);
        it.add(pcb::Kind::Text(pcb::Text {
            layer: Layer::TopOverlay,
            at,
            text: text.into(),
            height: text_height,
            stroke,
            angle: 0.0,
            mirror: false,
            font: Default::default(),
            text_box: None,
        }));
    }
    let mut fp = Footprint { name: name.into(), description: description.into(), items: it.0, bodies: vec![] };
    let g = mm(0.01);
    let r = bounds.inflate(COURTYARD_EXCESS);
    let r = Rect { min: pt(r.min.x.div_euclid(g) * g, r.min.y.div_euclid(g) * g), max: pt(-(-r.max.x).div_euclid(g) * g, -(-r.max.y).div_euclid(g) * g) };
    push_courtyard(&mut fp, r);
    finish_footprint(&mut fp);
    fp
}

/// The logo parts in S, M and L sizes.
pub fn all() -> Vec<Part> {
    [("S", 3u32, 1.0), ("M", 5, 1.5), ("L", 8, 2.4)]
        .into_iter()
        .map(|(size, logo_mm, text_mm)| {
            let id = format!("CopperCraft-Logo-{size}");
            let description = format!("Designed in CopperCraft, silkscreen logo, {logo_mm} mm high");
            let fp = footprint(&format!("CopperCraft_Logo_{size}"), &description, mm(logo_mm as f64), mm(text_mm));
            let mut p = part(&id, "LOGO", &description, "", symbol(), fp);
            p.params.push(Param { name: pcb::COMPONENT_KIND.into(), value: PartType::StandardNoBom.label().into() });
            p.params.push(Param { name: pcb::PICK_AND_PLACE.into(), value: "No".into() });
            p.checked_against = "CopperCraft brand artwork (apps/coppercraft/assets/brand/logo-mono.svg)".into();
            p
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_marks_are_starter_parts_with_their_logo_height_and_silk_width() {
        for (id, logo_mm) in [("CopperCraft-Logo-S", 3), ("CopperCraft-Logo-M", 5), ("CopperCraft-Logo-L", 8)] {
            let p = crate::starter().iter().find(|p| p.id == id).unwrap_or_else(|| panic!("no {id}"));
            assert!(p.symbol.pins.is_empty(), "{id} has pins");
            assert!(p.footprint.items.iter().all(|i| !matches!(&i.kind, pcb::Kind::Pad(_))), "{id} has pads");
            assert!(p.description.contains(&format!("{logo_mm} mm high")), "{}", p.description);
            assert!(p.symbol.shapes.iter().any(|s| matches!(s, Shape::Text(t) if t.text == "Designed in CopperCraft")), "{id} symbol text");
            let mut logo = Rect::EMPTY;
            for i in &p.footprint.items {
                match &i.kind {
                    pcb::Kind::Region { layer, polygon, .. } => {
                        assert_eq!(*layer, Layer::TopOverlay, "{id} region");
                        for c in &polygon.outline {
                            logo.add(*c);
                        }
                    }
                    pcb::Kind::Text(t) => {
                        assert_eq!(t.layer, Layer::TopOverlay, "{id} text");
                        assert!(t.text != ".Designator", "{id} prints its designator");
                        assert!(t.height >= mm(1.0), "{id} text height");
                        assert!(t.stroke >= mm(0.15), "{id} text stroke");
                    }
                    pcb::Kind::Track { layer, width, .. } => {
                        assert!(matches!(*layer, Layer::TopOverlay | Layer::COURTYARD), "{id} track layer");
                        if *layer == Layer::TopOverlay {
                            assert!(*width >= mm(0.15), "{id} silk width");
                        }
                    }
                    other => panic!("{id}: unexpected item {other:?}"),
                }
            }
            let widths: Vec<Coord> = p.symbol.shapes.iter().filter_map(|s| match s {
                Shape::Line { width, .. } | Shape::Rect { width, .. } => Some(*width),
                _ => None,
            }).collect();
            assert!(!widths.is_empty() && widths.iter().all(|&w| w >= mm(0.15)), "{id} symbol line width");
            assert!((logo.height() - mm(logo_mm as f64)).abs() <= 1, "{id}: logo height {} nm", logo.height());
        }
    }
}
