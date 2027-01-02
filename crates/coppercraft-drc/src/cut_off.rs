//! What of a board is no longer joined when its copper is made another way, as Altium makes the
//! planes of a file written here.

use super::*;
use coppercraft_shapes::Place;
use rats::{Joined, joined};
use std::collections::BTreeMap;

/// A pad with a plated hole, or a via, that has a net.
struct Hole<'a> {
    /// Its place among the board's objects, as [`joined`] counts them.
    object: usize,
    net: NetId,
    at: Point,
    /// The first and last copper layer it goes through.
    span: (usize, usize),
    part: Option<&'a Component>,
    pad: Option<&'a str>,
}

impl Hole<'_> {
    fn name(&self) -> String {
        let at = format!("at {:.3}, {:.3} mm", self.at.x as f64 / 1e6, self.at.y as f64 / 1e6);
        match (self.part, self.pad) {
            (Some(c), Some(p)) => format!("{} {at}", crate::names::pad_name(&c.designator, p)),
            (Some(c), None) => format!("a via of {} {at}", c.designator),
            (None, Some(p)) if !p.is_empty() => format!("pad {p} {at}"),
            (None, Some(_)) => format!("a pad {at}"),
            (None, None) => format!("a via {at}"),
        }
    }
}

fn holes(b: &Board) -> Vec<Hole<'_>> {
    let copper = Copper::of(b);
    let free = b.items.iter().map(|it| (&**it, None));
    let parts = b.components.iter().flat_map(|c| c.footprint.items.iter().map(move |it| (it, Some(&**c))));
    free.chain(parts).enumerate().filter_map(|(object, (it, part))| {
        let place = part.map_or(Place::FREE, Place::of);
        let (net, at, span, pad) = match &it.kind {
            pcb::Kind::Via(v) => (it.net, v.at, copper.via(v, place)?, None),
            pcb::Kind::Pad(p) if p.hole.as_ref().is_some_and(|h| h.plated) => (p.net.or(it.net), p.at, (0, copper.count() - 1), Some(p.name.as_str())),
            _ => return None,
        };
        Some(Hole { object, net: net?, at: place.p(at), span, part, pad })
    }).collect()
}

/// The planes of `b` that `h` goes through in an area of its net: their names. Beside a split its centre
/// can be out of that area, and then they are all those with one.
fn planes_at<'a>(b: &'a Board, copper: &Copper, areas: &[(usize, NetId, Polygon)], h: &Hole) -> Vec<&'a str> {
    let of = |all: bool| -> Vec<&'a str> {
        let on = |p: &usize| areas.iter().any(|(q, net, area)| q == p && *net == h.net && (all || area.contains(h.at)));
        (h.span.0..=h.span.1).filter(on).filter_map(|p| coppercraft_model::copper::plane(b, copper.0[p])).collect()
    };
    let at = of(false);
    if at.is_empty() { of(true) } else { at }
}

/// Holes that lose their net: the net, the planes on it that they go through, and each hole's name and place.
#[derive(Debug, Clone, PartialEq)]
pub struct CutOff {
    pub net: NetId,
    pub planes: Vec<String>,
    pub holes: Vec<String>,
}

/// The vias and plated pads on an internal plane of `there` that are joined to the rest of their net
/// on `here` and are not on `there`, the same board with other copper on its planes. Copper on every
/// layer counts, so one that is joined elsewhere is left out. None when the two do not have the same
/// pads and vias.
pub fn cut_off(here: &Board, there: &Board) -> Option<Vec<CutOff>> {
    let (was, now) = (holes(here), holes(there));
    if !was.iter().map(|h| (h.at, h.net)).eq(now.iter().map(|h| (h.at, h.net))) {
        return None;
    }
    let (here_to, there_to) = (joined(here), joined(there));
    let pairs: Vec<(&Hole, Joined, Joined)> = was.iter().zip(&now).filter_map(|(h, n)| Some((n, here_to[h.object].filter(|j| j.reach > 0)?, there_to[n.object]?))).collect();
    // Of what a pour joins on `here`, the largest piece is the net, and the others are cut off. A
    // piece of less than half the size is what is left round a hole, and is no net either, unless all
    // the holes are on it.
    let mut main: HashMap<usize, (Joined, usize, bool)> = HashMap::new();
    for &(_, from, to) in &pairs {
        let (best, holes, whole) = main.entry(from.group).or_insert((to, 0, true));
        *holes += 1;
        *whole &= to.group == best.group;
        if to.reach > best.reach {
            *best = to;
        }
    }
    let lost = |from: &Joined, to: &Joined| {
        let (best, holes, whole) = main[&from.group];
        to.group != best.group || 2 * best.reach < from.reach && !(whole && holes > 1)
    };
    let copper = Copper::of(there);
    let areas: Vec<(usize, NetId, Polygon)> = there.items.iter().filter_map(|it| {
        let pcb::Kind::Pour(p) = &it.kind else { return None };
        Some((copper.pos(p.layer)?, p.net.or(it.net)?, Polygon::new(p.outline.clone())))
    }).collect();
    let mut cut: BTreeMap<(NetId, Vec<&str>), Vec<String>> = BTreeMap::new();
    for (h, _, _) in pairs.iter().filter(|(_, from, to)| lost(from, to)) {
        let planes = planes_at(there, &copper, &areas, h);
        if !planes.is_empty() {
            cut.entry((h.net, planes)).or_default().push(h.name());
        }
    }
    Some(cut.into_iter().map(|((net, planes), holes)| CutOff { net, planes: planes.into_iter().map(String::from).collect(), holes }).collect())
}
