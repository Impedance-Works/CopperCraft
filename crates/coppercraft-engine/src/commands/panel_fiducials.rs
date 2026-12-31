//! The fiducials on a panel's tooling strips (`fiducials` of pcb.panel.new and pcb.panel.auto):
//! how large they are, where they go, and what a panel laid out again keeps of them.

use super::Len;
use super::panelize::Rules;
use crate::{Error, Result};
use coppercraft_model::geom::{Coord, Point, Rect, pt, to_mm};
use coppercraft_model::panel;
use coppercraft_model::pcb::{Board, Expansion, Kind, Layer, Pad, PadShape};
use serde::Deserialize;
use serde_json::Value;

/// Fiducials as a command takes them: on or off, or on with these measures. One not named stays as
/// the panel has it; "preset" (or "centre" for `from_edge`) goes back to the default.
#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Arg {
    On(bool),
    Set(Measures),
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(super) struct Measures {
    size: Option<Value>,
    mask: Option<Value>,
    from_edge: Option<Value>,
    from_end: Option<Value>,
}

/// A panel's fiducials: a measure is None where nobody chose one.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Fiducials {
    /// Across the copper dot.
    pub size: Option<Coord>,
    /// Across the solder mask opening.
    pub mask: Option<Coord>,
    /// From the panel's long edge to the dot's centre. None: the middle of the strip.
    pub from_edge: Option<Coord>,
    /// From the end of the strip to the dot's centre.
    pub from_end: Option<Coord>,
}

/// Set in a fiducial's [`coppercraft_model::Origin::index`] when the strips run up the panel's sides.
const UPRIGHT: u32 = 16;

impl Fiducials {
    /// What was chosen for the fiducials panel `b` has: their origin's index says which measures were.
    pub fn of(b: &Board) -> Self {
        let at = panel::outline_box(b);
        let made = |i: &coppercraft_model::pcb::Item| match &i.kind {
            Kind::Pad(p) if p.name == "Fiducial" && panel::is_auto(i) => Some((p.at, p.size.x, p.size.x + 2 * p.expansion.mask.unwrap_or(0), i.origin.as_ref()?.index)),
            _ => None,
        };
        let all: Vec<_> = b.items.iter().filter_map(|i| made(i)).collect();
        let Some(&(_, size, mask, chosen)) = all.first() else { return Self::default() };
        let near = |up: bool| all.iter().map(|(p, ..)| if up { (p.y - at.min.y).min(at.max.y - p.y) } else { (p.x - at.min.x).min(at.max.x - p.x) }).min();
        let upright = chosen & UPRIGHT != 0;
        let when = |bit: u32, v: Option<Coord>| v.filter(|_| chosen & bit != 0);
        Self { size: when(1, Some(size)), mask: when(2, Some(mask)), from_edge: when(4, near(!upright)), from_end: when(8, near(upright)) }
    }

    /// What the command asks for, on a panel that has `self`. None: no fiducials.
    pub(super) fn asked(self, a: Option<&Arg>) -> Result<Option<Self>> {
        let m = match a {
            Some(Arg::On(false)) => return Ok(None),
            Some(Arg::Set(m)) => m,
            _ => return Ok(Some(self)),
        };
        let read = |name: &str, v: &Option<Value>, had: Option<Coord>| -> Result<Option<Coord>> {
            match v {
                None => Ok(had),
                Some(Value::String(s)) if matches!(s.trim().to_ascii_lowercase().as_str(), "" | "preset" | "centre" | "center") => Ok(None),
                Some(v) => match serde_json::from_value::<Len>(v.clone()) {
                    Ok(l) if l.0 > 0 => Ok(Some(l.0)),
                    _ => Err(Error::Refused(format!("fiducials.{name} is {v}: give a length above zero such as \"1mm\", or \"{}\" for the default", if name == "from_edge" { "centre" } else { "preset" }))),
                },
            }
        };
        Ok(Some(Self { size: read("size", &m.size, self.size)?, mask: read("mask", &m.mask, self.mask)?, from_edge: read("from_edge", &m.from_edge, self.from_edge)?, from_end: read("from_end", &m.from_end, self.from_end)? }))
    }

    fn chosen(&self) -> u32 {
        [self.size, self.mask, self.from_edge, self.from_end].iter().enumerate().filter(|(_, v)| v.is_some()).map(|(i, _)| 1 << i).sum()
    }
}

/// The strips fiducials go on.
pub(super) struct Strips {
    pub panel: Rect,
    pub width: Coord,
    /// Along the bottom and top, not up the sides.
    pub level: bool,
    /// The strip at the low side and the one at the high side.
    pub there: [bool; 2],
    /// The tooling holes on them.
    pub holes: Vec<(Point, Coord)>,
}

/// Fiducials, each with its origin's index.
type Dots = Vec<(Kind, u32)>;

/// The fiducials for those strips, and what to tell the person.
pub(super) fn place(f: &Fiducials, s: &Strips, r: &Rules, layers: &[Layer], warnings: &mut Vec<String>) -> Result<(Dots, Option<String>)> {
    let size = f.size.unwrap_or(r.len("fiducial"));
    // A larger dot keeps the preset's clear ring round it.
    let mask = f.mask.unwrap_or(size + r.len("fiducial_mask") - r.len("fiducial"));
    let (end, inset) = (f.from_end.unwrap_or(r.len("fiducial_from_end")), f.from_edge.unwrap_or(s.width / 2));
    let refuse = |m: String| Err(Error::Refused(m));
    let mm = |v: Coord| format!("{}", (to_mm(v) * 100.0).round() / 100.0);
    if mask < size {
        return refuse(format!("the fiducials' mask opening ({} mm) is smaller than the dot ({} mm): make fiducials.mask {} mm or more", mm(mask), mm(size), mm(size)));
    }
    if inset < size / 2 || inset + size / 2 > s.width {
        return refuse(format!("a {} mm fiducial {} mm from the edge does not fit on a {} mm strip: set fiducials.from_edge to \"centre\", or make it smaller", mm(size), mm(inset), mm(s.width)));
    }
    if inset < mask / 2 || inset + mask / 2 > s.width {
        warnings.push(format!("the fiducials' {} mm mask opening runs over the edge of the {} mm strip: make the strip wider or fiducials.mask smaller", mm(mask), mm(s.width)));
    }
    let span = if s.level { s.panel.width() } else { s.panel.height() };
    let deep = if s.level { s.panel.height() } else { s.panel.width() };
    let at = |along: Coord, far: bool| {
        let across = if far { deep - inset } else { inset };
        s.panel.min + if s.level { pt(along, across) } else { pt(across, along) }
    };
    // Three, two on one strip and one on the other, so the panel's turn is unambiguous.
    let spots = match s.there {
        [true, true] => [(end, false), (end, true), (span - end, true)],
        [low, _] => [(end, !low), (span - end, !low), (2 * end, !low)],
    }.map(|(along, far)| at(along, far));
    if end < mask / 2 || end + mask / 2 > span {
        return refuse(format!("fiducials {} mm from the end do not fit on a {} mm strip: use a smaller fiducials.from_end", mm(end), mm(span)));
    }
    if let Some((_, dia)) = s.holes.iter().find(|(h, dia)| spots.iter().any(|p| p.distance(*h) < ((mask + dia) / 2) as f64)) {
        return refuse(format!("a fiducial {} mm from the end meets a {} mm tooling hole: move it with fiducials.from_end, or leave out `tooling_holes`", mm(end), mm(*dia)));
    }
    if (0..3).any(|i| spots[i].distance(spots[(i + 1) % 3]) < mask as f64) {
        warnings.push("the panel is so short that two fiducials meet: use a smaller fiducials.from_end".into());
    }
    let index = f.chosen() | if s.level { 0 } else { UPRIGHT };
    let expansion = Expansion { mask: Some((mask - size) / 2), paste: Some(-size), tented: Default::default() };
    let dot = |at: Point, layer: Layer| Kind::Pad(Pad { name: "Fiducial".into(), at, angle: 0.0, layer, shape: PadShape::Round, size: pt(size, size), bottom: None, mid: None, mid_layers: None, expansion, hole: None, net: None });
    let kinds = spots.iter().flat_map(|p| layers.iter().map(|l| (dot(*p, *l), index))).collect();
    let fab = r.len("fiducial_inset");
    let advice = (inset != fab).then(|| format!("{} asks for fiducials {} mm from the panel edge on panels it assembles, and these are {} mm in. For that, set From edge to {} mm (fiducials.from_edge)", r.name, mm(fab), mm(inset), mm(fab)));
    Ok((kinds, advice))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;
    use coppercraft_model::geom::mm;
    use serde_json::json;

    fn session() -> Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "R"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
        s
    }

    fn dots(s: &Session, b: usize) -> Vec<(Point, Coord, Coord)> {
        s.project.boards[b].items.iter().filter_map(|i| match &i.kind {
            Kind::Pad(p) if p.name == "Fiducial" => Some((p.at, p.size.x, p.size.x + 2 * p.expansion.mask.unwrap())),
            _ => None,
        }).collect()
    }

    #[test]
    fn fiducials_are_centred_on_the_strip_in_line_with_the_holes() {
        for (preset, width) in [("JLCPCB", 5.0), ("PCBWay", 7.0)] {
            for sides in ["top_bottom", "left_right", "all", "top", "right"] {
                let mut s = session();
                let r = s.run("pcb.panel.new", json!({"board": 0, "rows": 2, "cols": 2, "preset": preset, "rails": {"sides": sides}})).unwrap();
                let b = &s.project.boards[1];
                let (at, half) = (panel::outline_box(b), mm(width) / 2);
                let holes: Vec<Point> = b.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { (p.name == "Tooling").then_some(p.at) } else { None }).collect();
                assert_eq!(dots(&s, 1).len(), 3, "{sides}");
                for (p, size, _) in dots(&s, 1) {
                    assert_eq!(size, mm(1.0));
                    let up = matches!(sides, "left_right" | "right");
                    let (v, lo, hi) = if up { (p.x, at.min.x, at.max.x) } else { (p.y, at.min.y, at.max.y) };
                    assert_eq!((v - lo).min(hi - v), half, "{preset} {sides}");
                    assert!(holes.iter().any(|h| if up { h.x == p.x } else { h.y == p.y }));
                }
                assert!(r["fiducial_advice"].as_str().unwrap().contains(preset), "{r}");
            }
        }
    }

    #[test]
    fn what_was_chosen_is_made_and_kept_when_laid_out_again() {
        for sides in ["top_bottom", "left_right"] {
            let mut s = session();
            let set = json!({"size": "1.5mm", "mask": "3.5mm", "from_edge": "3.85mm", "from_end": "12mm"});
            let r = s.run("pcb.panel.new", json!({"board": 0, "rows": 2, "cols": 2, "rails": {"width": "8mm", "sides": sides}, "fiducials": set})).unwrap();
            assert!(r["fiducial_advice"].is_null(), "the fab's own distance needs no advice");
            let made = dots(&s, 1);
            assert_eq!((made[0].1, made[0].2), (mm(1.5), mm(3.5)));
            let want = pt(mm(12.0), mm(3.85));
            assert_eq!(made[0].0, if sides == "top_bottom" { want } else { pt(want.y, want.x) });
            let again = |s: &mut Session, f: Value| {
                let mut p = json!({"board": 1, "rows": 2, "cols": 2, "rails": {"width": "8mm", "sides": sides}});
                if !f.is_null() {
                    p["fiducials"] = f;
                }
                s.run("pcb.panel.auto", p).unwrap();
                dots(s, 1)
            };
            assert_eq!(again(&mut s, Value::Null), made);
            // One goes back to the default; the rest stay.
            let centred = again(&mut s, json!({"from_edge": "centre"}));
            assert_eq!(centred[0].1, mm(1.5));
            assert_eq!(Fiducials::of(&s.project.boards[1]), Fiducials { size: Some(mm(1.5)), mask: Some(mm(3.5)), from_edge: None, from_end: Some(mm(12.0)) });
            assert!(again(&mut s, json!(false)).is_empty());
        }
    }

    #[test]
    fn a_size_that_cannot_be_made_is_refused_with_the_fix() {
        for (f, says) in [
            (json!({"size": "6mm"}), "does not fit"),
            (json!({"size": "2mm", "mask": "1mm"}), "fiducials.mask"),
            (json!({"from_edge": "4.8mm"}), "centre"),
            (json!({"from_end": "5mm"}), "tooling hole"),
            (json!({"size": 0}), "above zero"),
            (json!({"from_end": "500mm"}), "from_end"),
        ] {
            let mut s = session();
            let e = s.run("pcb.panel.new", json!({"board": 0, "cols": 2, "fiducials": f})).unwrap_err().to_string();
            assert!(e.contains(says), "{e}");
            assert_eq!(s.project.boards.len(), 1, "nothing is left behind");
        }
        let mut s = session();
        let r = s.run("pcb.panel.new", json!({"board": 0, "cols": 2, "fiducials": {"size": "2mm"}})).unwrap();
        assert_eq!(dots(&s, 1)[0].2, mm(3.0), "a larger dot keeps its clear ring: {r}");
    }
}
