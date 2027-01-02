//! How Replace Component keeps each pin's connection: where the new symbol goes, the short wires
//! that bring its pins to where the old ones were, and the check of the nets afterwards.

use super::replace::{contact_points, contacts};
use super::sch_route::{Obstacles, route};
use coppercraft_connect::Netlist;
use coppercraft_model::geom::{Coord, Placement, Point, mil, pt};
use coppercraft_model::contact::ROUNDING;
use coppercraft_model::sch;
use std::collections::{BTreeMap, BTreeSet};

/// The new number of each old pin that gets another one.
pub(super) type PinMap = BTreeMap<String, String>;
/// A pin that would lose its connection, by its old number, and why.
pub(super) type Lost = (String, String);

pub(super) fn mapped<'a>(map: &'a PinMap, pin: &'a str) -> &'a str {
    map.get(pin).map_or(pin, String::as_str)
}

fn shown(c: &sch::Component) -> impl Iterator<Item = &sch::Pin> {
    c.symbol.pins.iter().filter(|p| p.part == 0 || p.part == c.part)
}

/// A connected pin of the old part: its number, where it was, what it was on, and the wire end of
/// the new pin that takes over, in the symbol's own frame.
struct Wanted {
    old: String,
    new: String,
    at: Point,
    on: BTreeSet<(u64, String)>,
    hot: Point,
}

fn far(a: Point, b: Point) -> Coord {
    (a.x - b.x).abs() + (a.y - b.y).abs()
}

/// Whether a pin at `at` that is on `now` is still on one of the wires in `was`, and joins nothing
/// to it that was not on it.
fn same_wire(sheet: &sch::Sheet, at: Point, now: &BTreeSet<(u64, String)>, was: &BTreeSet<(u64, String)>) -> bool {
    let wire = |id: u64| sheet.items.iter().find(|i| i.id.0 == id).and_then(|i| match &i.kind { sch::Kind::Wire { points, .. } => Some(points), _ => None });
    now.iter().any(|c| was.contains(c) && wire(c.0).is_some())
        // Two wires that only cross would be joined by a pin on the crossing.
        && now.iter().filter(|c| !was.contains(c)).all(|c| wire(c.0).is_none_or(|w| w.iter().any(|p| p.distance(at) <= ROUNDING)))
}

/// The places to try for the new symbol: as the old one, turned, and mirrored, each where it is or
/// with a pin where the old one was. With each, a cost no way of wiring it can be below.
fn places(was: Placement, wanted: &[Wanted]) -> Vec<(Coord, Placement)> {
    let mut out = vec![];
    for (mirror, turn) in [false, true].into_iter().flat_map(|m| [0.0, 90.0, 180.0, 270.0].map(|t| (m, t))) {
        let p = Placement { at: was.at, rotation: (was.rotation + turn).rem_euclid(360.0), mirror: was.mirror != mirror };
        let mut shifts: BTreeMap<(Coord, Coord), usize> = BTreeMap::new();
        for w in wanted {
            let s = w.at - p.apply(w.hot);
            *shifts.entry((s.x, s.y)).or_default() += 1;
        }
        let mut shifts: Vec<(Point, usize)> = shifts.into_iter().map(|((x, y), n)| (pt(x, y), n)).collect();
        shifts.sort_by_key(|(s, n)| (std::cmp::Reverse(*n), far(*s, pt(0, 0))));
        shifts.truncate(4);
        shifts.insert(0, (pt(0, 0), 0));
        for (s, _) in shifts {
            let p = Placement { at: p.at + s, ..p };
            let wires: Coord = wanted.iter().map(|w| far(p.apply(w.hot), w.at)).sum();
            out.push((wires + far(s, pt(0, 0)) / 8 + mil(300.0) * (turn != 0.0) as Coord + mil(600.0) * mirror as Coord, p));
        }
    }
    // The old placement stays first: when nothing works, that is what the refusal describes.
    out[1..].sort_by_key(|x| x.0);
    out
}

/// Place `new` (item `id` of `sheet`, now `old`) so that every connected pin of `old` keeps its
/// connection, and give the wires that takes. Else each pin that would lose it, and why. A locked
/// part stays where it is.
pub(super) fn fit(sheet: &sch::Sheet, id: u64, old: &sch::Component, new: &mut sch::Component, own: &[u64], map: &PinMap) -> Result<Vec<Vec<Point>>, Vec<Lost>> {
    let (mut wanted, mut lost): (Vec<Wanted>, Vec<Lost>) = (vec![], vec![]);
    for p in shown(old) {
        let at = old.placement.apply(p.hot());
        let touches = contact_points(sheet, at, own);
        // Where the thing itself is, which can be a little off the pin.
        let Some(at) = touches.first().map(|t| t.2) else { continue };
        let on = touches.into_iter().map(|(id, what, _)| (id, what)).collect();
        let number = mapped(map, &p.number);
        let same: Vec<_> = shown(new).filter(|n| n.number == number).collect();
        let nth = wanted.iter().filter(|w| w.new == number).count();
        match same.get(nth).or(same.first()) {
            Some(n) => wanted.push(Wanted { old: p.number.clone(), new: number.into(), at, on, hot: n.hot() }),
            None => lost.push((p.number.clone(), format!("{} has no pin {number}{}", new.lib_ref, if new.part_count > 1 { " in this unit" } else { "" }))),
        }
    }
    if !lost.is_empty() { return Err(lost) }

    let mut best: Option<(Coord, Placement, Vec<Vec<Point>>)> = None;
    let mut why: Vec<Lost> = vec![];
    let tried = if old.attrs.locked { 1 } else { usize::MAX };
    for (k, (least, place)) in places(old.placement, &wanted).into_iter().take(tried).enumerate() {
        if best.as_ref().is_some_and(|b| b.0 <= least) { continue }
        new.placement = place;
        let (mut stubs, mut fails) = (vec![], vec![]);
        for p in shown(new) {
            let at = place.apply(p.hot());
            let now = contacts(sheet, at, own);
            let of: Vec<&Wanted> = wanted.iter().filter(|w| w.new == p.number).collect();
            let touches = || now.iter().map(|c| c.1.as_str()).collect::<Vec<_>>().join(", ");
            match of.first() {
                None if !now.is_empty() => fails.push((p.number.clone(), format!("it was not connected, and would touch {}", touches()))),
                None => {}
                Some(w) if !now.is_empty() && !of.iter().any(|w| w.on.is_subset(&now) || same_wire(sheet, at, &now, &w.on)) => fails.push((w.old.clone(), format!("it would touch {}", touches()))),
                Some(_) => {}
            }
        }
        if k > 0 && !fails.is_empty() { continue }
        for w in &wanted {
            let at = place.apply(w.hot);
            let now = contacts(sheet, at, own);
            if !(w.on.is_subset(&now) || same_wire(sheet, at, &now, &w.on)) { stubs.push((at, w)) }
        }
        let mut drawn = sheet.clone();
        if let Some(it) = drawn.items.iter_mut().find(|it| it.id.0 == id) {
            it.kind = sch::Kind::Component(new.clone());
        }
        let mut cost = least + mil(1000.0) * Obstacles::of(&drawn).crowding(&new.designator) as Coord;
        let mut wires: Vec<Vec<Point>> = vec![];
        // The shortest first: it has the least room to go round the others.
        stubs.sort_by_key(|(at, w)| far(*at, w.at));
        for (at, w) in stubs {
            // No step of a few nanometres in the wire: its end is on what it joins all the same.
            let level = |a: Coord, b: Coord| if (a - b).abs() as f64 <= ROUNDING / 2.0 { a } else { b };
            match route(&Obstacles::of(&drawn), at, pt(level(at.x, w.at.x), level(at.y, w.at.y)), false, (&w.new, "the old place")) {
                Ok(points) => {
                    let length: Coord = points.windows(2).map(|s| far(s[0], s[1])).sum();
                    cost += length - far(at, w.at) + mil(100.0) * points.len() as Coord;
                    drawn.items.push(sch::Item { id: Default::default(), origin: None, style: Default::default(), kind: sch::Kind::Wire { points: points.clone(), style: Default::default() } }.into());
                    wires.push(points);
                }
                Err(_) => fails.push((w.old.clone(), "there is no room for a wire from the new pin to where the old one was".into())),
            }
        }
        if fails.is_empty() {
            if best.as_ref().is_none_or(|b| cost < b.0) { best = Some((cost, place, wires)) }
        } else if why.is_empty() || fails.len() < why.len() {
            why = fails;
        }
    }
    let Some((_, place, wires)) = best else {
        if old.attrs.locked {
            why.iter_mut().for_each(|(_, w)| w.push_str(" where the part is, and it is locked: untick Locked in its Properties, or sch.set_property locked false, to let it move"));
        }
        return Err(why);
    };
    new.placement = place;
    Ok(wires)
}

/// A replaced part, as the netlist names its pins.
pub(super) struct Swapped {
    /// R1, or R1.1 and R1.2 when its sheet is used twice.
    pub names: BTreeSet<String>,
    pub old_pins: BTreeSet<String>,
    pub new_pins: BTreeSet<String>,
    /// New pins that join a net by name, as a hidden power pin does.
    pub by_name: BTreeSet<String>,
    /// Old pin number to new, as this part is being swapped.
    pub map: PinMap,
}

type Pin = (String, String);

fn listed<'a>(pins: impl Iterator<Item = &'a Pin>) -> String {
    let mut names: Vec<String> = pins.map(|(d, p)| format!("{d}.{p}")).collect();
    let more = names.len().saturating_sub(4);
    names.truncate(4);
    names.join(", ") + &if more > 0 { format!(" and {more} more") } else { String::new() }
}

/// Every pin of the replaced parts whose net has other pins on it now: (part, old number, why).
pub(super) fn changed(before: &Netlist, after: &Netlist, parts: &[Swapped]) -> Vec<(String, String, String)> {
    let part = |d: &str| parts.iter().find(|p| p.names.contains(d));
    let is_new = |p: &Swapped, pin: &str| !p.old_pins.iter().any(|o| mapped(&p.map, o) == pin);
    let mut nets_of: BTreeMap<Pin, BTreeSet<usize>> = BTreeMap::new();
    let mut now: Vec<BTreeSet<Pin>> = vec![];
    let mut out = vec![];
    for n in &after.nets {
        let all: Vec<Pin> = n.pins.iter().map(|p| (p.designator.clone(), p.pin.clone())).collect();
        let named = |(d, pin): &Pin| part(d).is_some_and(|p| is_new(p, pin) && p.by_name.contains(pin));
        let kept: BTreeSet<Pin> = all.into_iter().filter(|p| !named(p)).collect();
        for (d, pin) in &kept {
            nets_of.entry((d.clone(), pin.clone())).or_default().insert(now.len());
            if kept.len() > 1 && part(d).is_some_and(|p| is_new(p, pin)) {
                out.push((d.clone(), pin.clone(), format!("it is new, and would be on {}", n.name)));
            }
        }
        now.push(kept);
    }
    for n in &before.nets {
        let ours: Vec<_> = n.pins.iter().filter(|p| part(&p.designator).is_some()).collect();
        let was: BTreeSet<Pin> = n.pins.iter().map(|p| {
            let pin = match part(&p.designator) { Some(x) => mapped(&x.map, &p.pin).to_string(), None => p.pin.clone() };
            (p.designator.clone(), pin)
        }).collect();
        if ours.is_empty() || was.len() < 2 { continue }
        // The net as it is now: the one with most of its pins.
        let none = BTreeSet::new();
        let is = was.iter().filter_map(|p| nets_of.get(p)).flatten().map(|k| &now[*k]).max_by_key(|k| k.intersection(&was).count()).unwrap_or(&none);
        if *is == was { continue }
        let foreign: BTreeSet<Pin> = was.difference(is).filter(|p| part(&p.0).is_none()).cloned().collect();
        for p in ours {
            let pin = match part(&p.designator) { Some(x) => mapped(&x.map, &p.pin).to_string(), None => p.pin.clone() };
            let key = (p.designator.clone(), pin);
            let why = if !is.contains(&key) {
                match nets_of.get(&key).and_then(|k| k.first()).filter(|k| now[**k].len() > 1) {
                    Some(k) => format!("it would be on {} instead", after.nets[*k].name),
                    None => "it would be connected to nothing".into(),
                }
            } else if is.difference(&was).next().is_some() {
                format!("it would also be connected to {}", listed(is.difference(&was)))
            } else if !foreign.is_empty() {
                format!("it would no longer be connected to {}", listed(foreign.iter()))
            } else {
                continue;
            };
            out.push((p.designator.clone(), p.pin.clone(), why));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Connected pins whose name is on another pin of the new part: (old number, name, new number).
pub(super) fn renumbered(old: &sch::Component, new: &sch::Component, map: &PinMap) -> Vec<(String, String, String)> {
    let named = |p: &sch::Pin| !p.name.is_empty() && p.name.parse::<u32>().is_err();
    shown(old).filter(|p| named(p) && !map.contains_key(&p.number)).filter_map(|p| {
        let same: Vec<_> = shown(new).filter(|n| n.name.eq_ignore_ascii_case(&p.name)).collect();
        let takes = shown(new).find(|n| n.number == p.number)?;
        (named(takes) && !same.is_empty() && same.iter().all(|n| n.number != p.number)).then(|| (p.number.clone(), p.name.clone(), same[0].number.clone()))
    }).collect()
}
