//! Transistor cases that stand on their leads, each from the manufacturer's drawing named beside
//! it: the middle of its limits, in millimetres.

use std::f64::consts::{PI, TAU};

use coppercraft_model::pcb::{Component, Pad};

use crate::bodies::{Local, METAL, PLASTIC, TIN};
use crate::kinds;
use crate::shapes::{Way, middle};

/// TO-220, onsemi 98ASB42148B issue AL (case 221A).
mod to220 {
    pub const WIDTH: f64 = 10.10;
    pub const DEPTH: f64 = 4.45;
    /// From the bottom of the plastic to the top of the tab.
    pub const TALL: f64 = 15.12;
    pub const TAB_THICK: f64 = 1.28;
    /// How far the tab stands above the plastic.
    pub const TAB_TALL: f64 = 6.22;
    /// The tab's metal on the back: its width, and how far it goes down.
    pub const BACK: (f64, f64) = (8.63, 12.78);
    /// How far the slope at the top of the plastic comes down.
    pub const SLOPE: f64 = 1.27;
    /// From the middle of the leads to the back of the tab.
    pub const LEADS_TO_BACK: f64 = 2.42;
    /// The hole in the tab: its diameter, and its middle below the top.
    pub const HOLE: (f64, f64) = (3.85, 2.79);
    /// The leads are wider down to here below the plastic, and that wide part rests on the board.
    pub const SHOULDER: f64 = 3.45;
    /// A lead: its width where it is wide, its width below, and its thickness.
    pub const LEAD: (f64, f64, f64) = (1.34, 0.80, 0.49);
}

/// TO-92, onsemi 98ASB42022B issue AM (case 29-11).
mod to92 {
    pub const DIAMETER: f64 = 4.825;
    pub const TALL: f64 = 4.825;
    /// From the flat face to the round back.
    pub const DEPTH: f64 = 3.685;
    /// From the middle of the leads to the round back.
    pub const LEADS_TO_BACK: f64 = 2.35;
    /// How far formed leads hold the body above the board.
    pub const FORMED_UP: f64 = 2.75;
    /// From lead to lead where they leave the body.
    pub const PITCH: f64 = 1.27;
    /// A lead's width and thickness.
    pub const LEAD: (f64, f64) = (0.47, 0.445);
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Case {
    To220,
    /// `formed` when its outer leads are bent out to a wider pitch.
    To92 { formed: bool },
}

/// The case, when its name and its three leads in a row both say which it is and that it stands.
fn case(name: &str, ps: &[&Pad]) -> Option<(Case, Way)> {
    let words: Vec<&str> = kinds::words(name).collect();
    let is = |n: &str| words.first() == Some(&format!("TO{n}").as_str()) || words.starts_with(&["TO", n]);
    let [a, b, c] = ["1", "2", "3"].map(|n| ps.iter().find(|p| p.name == n));
    let (a, b, c) = (middle(a?), middle(b?), middle(c?));
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let straight = (c.0 - b.0 - dx).abs() < 0.01 && (c.1 - b.1 - dy).abs() < 0.01 && dx.abs().min(dy.abs()) < 0.01;
    if ps.len() != 3 || !straight || ps.iter().any(|p| p.hole.is_none()) || name.contains("HORIZONTAL") {
        return None;
    }
    let pitch = dx.abs().max(dy.abs());
    let case = if is("220") && name.contains("VERTICAL") && (2.42..=2.66).contains(&pitch) {
        Case::To220
    } else if is("92") && (1.15..=1.39).contains(&pitch) {
        Case::To92 { formed: false }
    } else if is("92") && (2.40..=2.80).contains(&pitch) {
        Case::To92 { formed: true }
    } else {
        return None;
    };
    // Seen from the front with the leads down, the pins count from left to right.
    let along_x = dx.abs() < dy.abs();
    Some((case, Way { c: b, along_x, sgn: if along_x { -dy.signum() } else { dx.signum() } }))
}

/// How tall the case stands on its leads.
pub(crate) fn height(c: &Component, ps: &[&Pad]) -> Option<f64> {
    Some(match case(&c.footprint.name.to_ascii_uppercase(), ps)?.0 {
        Case::To220 => to220::SHOULDER + to220::TALL,
        Case::To92 { formed: true } => to92::FORMED_UP + to92::TALL,
        Case::To92 { formed: false } => to92::TALL,
    })
}

pub(crate) fn draw(l: &mut Local, name: &str, ps: &[&Pad], h: f64) -> Option<&'static str> {
    let (case, way) = case(name, ps)?;
    match case {
        Case::To220 => to_220(l, way, ps, h),
        Case::To92 { .. } => to_92(l, way, ps, h),
    }
    Some("case drawing")
}

/// Plastic in front of a metal tab with a hole in it. `u` runs from the front to the back.
fn to_220(l: &mut Local, way: Way, ps: &[&Pad], h: f64) {
    use to220::*;
    let (back, front, half) = (LEADS_TO_BACK, LEADS_TO_BACK - DEPTH, WIDTH / 2.0);
    let (low, top) = ((h - TALL).max(0.0), h);
    let (body, tab) = (top - TAB_TALL, (back - TAB_THICK, back));
    way.side(l, PLASTIC, (-half, half), &[(front, low), (back, low), (back, body), (tab.0, body), (front, body - SLOPE)]);
    way.block(l, METAL, (back, back + 0.01), (-BACK.0 / 2.0, BACK.0 / 2.0), (top - BACK.1, body));
    // The tab: a square round the hole, and what is left beside and below it.
    let (r, z, edge) = (HOLE.0 / 2.0, top - HOLE.1, HOLE.1);
    way.block(l, METAL, tab, (-half, -edge), (body, top));
    way.block(l, METAL, tab, (edge, half), (body, top));
    way.block(l, METAL, tab, (-edge, edge), (body, z - edge));
    let on = |k: u32| {
        let (s, c) = (f64::from(k) * TAU / 32.0).sin_cos();
        let out = edge / s.abs().max(c.abs());
        ((r * c, z + r * s), (out * c, z + out * s))
    };
    for k in 0..32 {
        let ((a, b), (c, d)) = (on(k), on(k + 1));
        way.sweep(l, METAL, tab, &[a, b, d, c]);
    }
    let t = LEAD.2 / 2.0;
    for v in ps.iter().map(|p| way.uv(middle(p)).1) {
        way.block(l, TIN, (-t, t), (v - LEAD.0 / 2.0, v + LEAD.0 / 2.0), (0.0, low));
    }
}

/// A round body with a flat front, on straight leads or on formed ones.
fn to_92(l: &mut Local, way: Way, ps: &[&Pad], h: f64) {
    use to92::*;
    let (low, r) = ((h - TALL).max(0.0), DIAMETER / 2.0);
    let (centre, flat) = (LEADS_TO_BACK - r, LEADS_TO_BACK - DEPTH);
    let start = ((flat - centre) / r).asin();
    let ring: Vec<(f64, f64)> = (0..=32).map(|k| start + (PI - 2.0 * start) * f64::from(k) / 32.0).map(|a| way.at(centre + r * a.sin(), r * a.cos())).collect();
    l.upright(PLASTIC, &ring, low, h);
    let (w, t) = (LEAD.0 / 2.0, LEAD.1 / 2.0);
    for v in ps.iter().map(|p| way.uv(middle(p)).1).filter(|_| low > 0.0) {
        let top = if v.abs() < 0.01 { 0.0 } else { v.signum() * PITCH };
        way.sweep(l, TIN, (-t, t), &[(v - w, 0.0), (v + w, 0.0), (top + w, low), (top - w, low)]);
    }
}
