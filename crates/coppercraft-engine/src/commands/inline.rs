//! Parts in line with a wire: a two-pin part that lands on a wire with both pins, or has a wire
//! drawn through it, would be shorted out by it, so the piece of wire between the pins goes. Only
//! commands given `inline: true` cut; without it they say in `warnings` that the part is shorted.

use super::break_wire::leave_pieces;
use crate::{Result, Sel, Session};
use coppercraft_model::contact::{CONTACT_REACH, ROUNDING, terminals};
use coppercraft_model::geom::{Point, Rect, RectGrid, distance_to_segment};
use coppercraft_model::{Id, Project, sch};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// The two pin ends of a part that goes in line with a wire: it has two pins and no more, both can
/// join a wire, and they point away from each other. The pins of a header or connector point the
/// same way, and a wire down them is meant to join them.
fn two_pins(item: &sch::Item, imported: bool) -> Option<(Point, Point)> {
    let sch::Kind::Component(c) = &item.kind else { return None };
    let [p, q] = &c.symbol.pins[..] else { return None };
    let [a, b] = terminals(item, imported)[..] else { return None };
    let across = p.hot() - q.hot();
    let along = |angle: f64| {
        let (sin, cos) = angle.to_radians().sin_cos();
        (across.x as f64 * cos + across.y as f64 * sin) / p.hot().distance(q.hot())
    };
    (a != b && c.part_count <= 1 && along(p.angle) > 0.99 && along(q.angle) < -0.99).then_some((a, b))
}

/// A two-pin part and what the sheet has near it.
struct Part {
    id: Id,
    name: String,
    a: Point,
    b: Point,
    /// The wires with a segment near the pins or between them.
    wires: Vec<Id>,
    /// Something that is not a wire joins between the pins.
    joined: bool,
    /// A No ERC mark between the pins: the wire is there on purpose.
    marked: bool,
    /// A No ERC mark on a pin, or one that was at the part before the command.
    held: bool,
    /// A wire was drawn to the pins of this part, or it was on the wire already: no cut.
    kept: bool,
    /// Where its pins were before the command, for a part that was there.
    was: Option<(Point, Point)>,
    /// Wires ran straight from pin to pin there.
    was_shorted: bool,
}

impl Part {
    fn of(item: &sch::Item, imported: bool) -> Option<Part> {
        let ((a, b), sch::Kind::Component(c)) = (two_pins(item, imported)?, &item.kind) else { return None };
        Some(Part { id: item.id, name: c.designator.clone(), a, b, wires: vec![], joined: false, marked: false, held: false, kept: false, was: None, was_shorted: false })
    }

    /// The straight line that holds this part where it is and where it was, if there is one.
    fn way(&self) -> Option<Part> {
        let (p, q) = self.was?;
        let all = [self.a, self.b, p, q];
        let (a, b) = all.iter().flat_map(|a| all.iter().map(move |b| (*a, *b))).max_by(|m, n| m.0.distance(m.1).total_cmp(&n.0.distance(n.1)))?;
        let line = Part { id: self.id, name: String::new(), a, b, wires: vec![], joined: false, marked: false, held: false, kept: false, was: None, was_shorted: false };
        all.iter().all(|p| distance_to_segment(*p, a, b) <= ROUNDING).then_some(line)
    }

    fn bounds(&self) -> Rect {
        Rect::new(self.a, self.b).inflate(CONTACT_REACH as i64 + 1)
    }

    fn between(&self, p: Point) -> bool {
        distance_to_segment(p, self.a, self.b) <= CONTACT_REACH && p.distance(self.a).min(p.distance(self.b)) > CONTACT_REACH
    }

    /// Whether `lines` together run straight from pin to pin, end to end or over each other.
    fn shorted(&self, lines: &[(Id, &[Point])]) -> bool {
        let (d, length) = (self.b - self.a, self.a.distance(self.b));
        // How far along from pin to pin a point is, and how far to the side.
        let place = |p: Point| ((p - self.a).dot(d) as f64 / length, d.cross(p - self.a) as f64 / length);
        let mut runs: Vec<(f64, f64)> = vec![];
        for w in lines.iter().flat_map(|l| l.1.windows(2)) {
            let (mut p, mut q) = (place(w[0]), place(w[1]));
            if p.0 > q.0 { std::mem::swap(&mut p, &mut q) }
            let (from, to) = (p.0.max(0.0), q.0.min(length));
            let side = |t: f64| p.1 + (q.1 - p.1) * (t - p.0) / (q.0 - p.0);
            if to > from && side(from).abs() <= ROUNDING && side(to).abs() <= ROUNDING { runs.push((from, to)) }
        }
        runs.sort_by(|m, n| m.0.total_cmp(&n.0));
        let end = runs.iter().fold(0.0, |end: f64, r| if r.0 <= end + ROUNDING { end.max(r.1) } else { end });
        end >= length - ROUNDING
    }
}

/// What is left of a wire's `points` with the straight run between `a` and `b` taken out, for each
/// place the wire makes that run; a piece with no length is empty.
fn without_run(points: &[Point], a: Point, b: Point) -> Vec<[Vec<Point>; 2]> {
    let on = |p: Point, k: usize| distance_to_segment(p, points[k - 1], points[k]) <= ROUNDING;
    // The wire up to segment `k` and on to `end`; None when that is no length at all.
    let piece = |mut v: Vec<Point>, end: Point| {
        while v.last().is_some_and(|p| p.distance(end) <= ROUNDING) { v.pop(); }
        if !v.is_empty() { v.push(end) }
        v
    };
    let mut out: Vec<[Vec<Point>; 2]> = vec![];
    for (p, q) in [(a, b), (b, a)] {
        for i in (1..points.len()).filter(|&i| on(p, i)) {
            for j in (i..points.len()).filter(|&j| on(q, j)) {
                let ahead = i < j || (points[i] - points[i - 1]).dot(q - p) > 0;
                if !ahead || points[i..j].iter().any(|v| distance_to_segment(*v, p, q) > ROUNDING) {
                    continue;
                }
                let mut second = piece(points[j..].iter().rev().copied().collect(), q);
                second.reverse();
                let left = [piece(points[..i].to_vec(), p), second];
                if !out.contains(&left) { out.push(left) }
            }
        }
    }
    out
}

#[cfg(test)]
thread_local! {
    /// How many things the search has looked at, for the test that it does not grow with the parts.
    static LOOKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn look<T>(thing: T) -> T {
    #[cfg(test)]
    LOOKED.set(LOOKED.get() + 1);
    thing
}

/// Fill in what is near each of `parts`, in one pass over the `items` of a sheet, and return the index of every
/// wire that is near one.
fn survey<'a>(items: impl Iterator<Item = &'a sch::Item>, parts: &mut [Part], imported: bool) -> HashMap<Id, usize> {
    let grid = RectGrid::from_entries(10_160_000, parts.iter().enumerate().map(|(k, p)| (k, p.bounds())).collect());
    let mut index = HashMap::new();
    for (ii, item) in items.map(look).enumerate() {
        let points = match &item.kind {
            sch::Kind::Wire { points, .. } => {
                for w in points.windows(2) {
                    grid.any_candidate(Rect::new(w[0], w[1]), |k, _| {
                        if parts[k].wires.last() != Some(&item.id) { parts[k].wires.push(item.id) }
                        index.insert(item.id, ii);
                        false
                    });
                }
                continue;
            }
            sch::Kind::Junction { at } | sch::Kind::NoErc { at, .. } => vec![*at],
            sch::Kind::BusEntry { a, b } => vec![*a, *b],
            _ => terminals(item, imported),
        };
        for p in points {
            for k in grid.candidates_at(p) {
                let part = &mut parts[k];
                match item.kind {
                    _ if part.id == item.id => {}
                    sch::Kind::NoErc { .. } if part.between(p) => part.marked = true,
                    sch::Kind::NoErc { .. } => part.held |= distance_to_segment(p, part.a, part.b) <= CONTACT_REACH,
                    _ => part.joined |= part.between(p),
                }
            }
        }
    }
    index
}

/// The points of those of `wires` that are on the sheet.
fn lines<'a>(sheet: &'a sch::Sheet, index: &HashMap<Id, usize>, wires: &[Id]) -> Vec<(Id, &'a [Point])> {
    wires.iter().map(look).filter_map(|w| match &sheet.items[*index.get(w)?].kind {
        sch::Kind::Wire { points, .. } => Some((*w, points.as_slice())),
        _ => None,
    }).collect()
}

/// The wire to cut for `part`, and the pieces to leave of it: the one of `lines` that runs straight
/// from pin to pin, with nothing else joined to it between them.
fn cut_for(part: &Part, lines: &[(Id, &[Point])]) -> Option<(Id, [Vec<Point>; 2])> {
    let mut runs = lines.iter().flat_map(|(id, points)| without_run(points, part.a, part.b).into_iter().map(move |left| (*id, *points, left)));
    // A second wire, or a second pass of this one, would still join the pins.
    let (Some((wire, cut, left)), None) = (runs.next(), runs.next()) else { return None };
    // A wire joins by its ends, and by a corner on a corner; one that only crosses does not.
    let joins = |points: &[Point]| [points.first(), points.last()].into_iter().flatten().any(|p| part.between(*p)) || points.iter().any(|p| part.between(*p) && cut.iter().any(|c| c.distance(*p) <= ROUNDING));
    let joined = part.joined || part.marked || part.held || lines.iter().any(|(id, points)| *id != wire && joins(points));
    (!joined).then_some((wire, left))
}

/// Whether both of `ends` are on the line through `points`.
fn on_line(points: &[Point], ends: (Point, Point)) -> bool {
    [ends.0, ends.1].iter().all(|p| points.windows(2).any(|w| distance_to_segment(*p, w[0], w[1]) <= ROUNDING))
}

/// The parts to set in line on one sheet, and the wires near them.
struct Work {
    parts: Vec<Part>,
    index: HashMap<Id, usize>,
    /// The wires that may be cut.
    wires: HashSet<Id>,
    /// What a compile mask takes out of the design: it joins nothing and is never cut.
    hidden: HashSet<Id>,
    masks: Vec<Rect>,
}

impl Work {
    /// The parts of `parts` that no mask covers, with what is near them on `sheet`.
    fn of(sheet: &sch::Sheet, mut parts: Vec<Part>) -> Work {
        let hidden = sch::masked(sheet);
        parts.retain(|p| !hidden.contains(&p.id));
        let imported = sheet.is_imported();
        let index = if parts.is_empty() { HashMap::new() } else { survey(sheet.items.iter().map(|i| &**i), &mut parts, imported) };
        Work { parts, index, wires: HashSet::new(), hidden, masks: sch::masks(sheet) }
    }

    /// Take in the sheet as it was before the command, in which `was` finds an item.
    fn compare<'a>(&mut self, old: &'a sch::Sheet, was: impl Fn(Id) -> Option<&'a sch::Item>) {
        let imported = old.is_imported();
        let mut before: Vec<Part> = self.parts.iter().filter_map(|p| Part::of(was(p.id)?, imported)).collect();
        if before.is_empty() { return }
        // Only wires and No ERC marks count here.
        let old_items = || old.items.iter().map(|i| &**i);
        let hidden = sch::masked(old);
        let shorted = |index: &HashMap<Id, usize>, part: &Part| {
            let mut near = lines(old, index, &part.wires);
            near.retain(|l| !hidden.contains(&l.0));
            part.shorted(&near)
        };
        let index = survey(old_items(), &mut before, imported);
        let before: HashMap<Id, Part> = before.into_iter().map(|p| (p.id, p)).collect();
        for part in &mut self.parts {
            let Some(b) = before.get(&part.id) else { continue };
            (part.was, part.was_shorted) = (Some((b.a, b.b)), shorted(&index, b));
            part.held |= b.marked || b.held;
        }
        // A part that slid along one straight run of wires, end to end, has not come from elsewhere.
        let mut ways: Vec<Part> = self.parts.iter().filter(|p| p.was_shorted && !p.wires.is_empty()).filter_map(Part::way).collect();
        if ways.is_empty() { return }
        let index = survey(old_items(), &mut ways, imported);
        let slid: HashSet<Id> = ways.iter().filter(|w| shorted(&index, w)).map(|w| w.id).collect();
        for part in &mut self.parts { part.kept |= slid.contains(&part.id) }
    }

    /// Mark the parts with a wire drawn to their pins, as `meant` tells from what a cut would leave,
    /// and those that were on the wire with both pins before the command.
    /// Asked before any cut: the end that a cut leaves on the next part is not drawn to it.
    fn keep(&mut self, sheet: &sch::Sheet, meant: impl Fn(&Part, &[Vec<Point>; 2]) -> bool) {
        for part in &mut self.parts {
            let near = lines(sheet, &self.index, &part.wires);
            part.kept |= near.iter().filter(|l| self.wires.contains(&l.0)).any(|l| {
                let runs = without_run(l.1, part.a, part.b);
                !runs.is_empty() && part.was.is_some_and(|was| on_line(l.1, was)) || runs.iter().any(|left| meant(part, left))
            });
        }
    }
}

/// Add `v` to the list `key` of a command's reply.
fn add(out: &mut Value, key: &str, v: Value) {
    match out[key].as_array_mut() {
        Some(list) => list.push(v),
        None => out[key] = json!([v]),
    }
}

/// Say in the reply that `name` is shorted out, and `why`.
fn say_shorted(out: &mut Value, name: &str, why: &str) {
    add(out, "shorted", json!(name));
    add(out, "warnings", json!(why));
}

/// Name the parts just set in line whose pins are one net all the same, by a loop of wire or a name.
/// This takes the whole netlist, so a preview goes without it.
fn still_shorted(s: &Session, parts: &[(usize, Id, String)], out: &mut Value) {
    if parts.is_empty() || !s.is_editing() { return }
    // Parts may share a designator (R?), so ask with names of their own.
    let mut design = s.project.clone();
    let own = |k: usize| format!("inline{k}part");
    let mut numbers = vec![];
    for (k, (si, id, _)) in parts.iter().enumerate() {
        if let Some(item) = design.sheets[*si].items.iter_mut().find(|i| i.id == *id) && let sch::Kind::Component(c) = &mut item.kind {
            c.designator = own(k);
            numbers.push((k, c.symbol.pins[0].number.clone(), c.symbol.pins[1].number.clone()));
        }
    }
    let netlist = coppercraft_connect::netlist(&design);
    let nets = coppercraft_connect::PinNets::new(&netlist);
    for (k, p, q) in numbers {
        let (Some(a), Some(b)) = (nets.get(&own(k), &p), nets.get(&own(k), &q)) else { continue };
        if std::ptr::eq(a, b) {
            let name = &parts[k].2;
            say_shorted(out, name, &format!("the wire between the pins of {name} was taken out, but both pins are still on one net another way (a wire round the part, or the same net name on both sides), so the part is shorted out: if that is not meant, cut that wire or change one of the names"));
        }
    }
}

/// Cut the wire under each part of `work` on sheet `si`, or with `inline` false only warn of it.
/// What was done goes into the command's reply `out`. Returns the parts that were set in line.
fn cut(s: &mut Session, si: usize, work: Work, inline: bool, out: &mut Value) -> Vec<(usize, Id, String)> {
    let Work { mut parts, mut index, mut wires, hidden, masks } = work;
    let mut done = vec![];
    for k in 0..parts.len() {
        let part = &parts[k];
        let near = lines(&s.project.sheets[si], &index, &part.wires);
        // A piece all under a mask would drop out of the design.
        let covered = |left: &[Vec<Point>; 2]| left.iter().any(|l| !l.is_empty() && masks.iter().any(|m| l.iter().all(|p| m.contains(*p))));
        let found = cut_for(part, &near).filter(|f| wires.contains(&f.0) && !part.kept && !covered(&f.1));
        let can = found.is_some();
        let Some((wire, left)) = found.filter(|_| inline) else {
            // Wires that came with the part are as they were; a No ERC mark between the pins says it is meant.
            let seen: Vec<_> = near.into_iter().filter(|l| !hidden.contains(&l.0)).collect();
            let news = seen.iter().any(|l| wires.contains(&l.0)) || part.was.is_some() && !part.was_shorted;
            if !part.marked && news && part.shorted(&seen) {
                let name = &part.name;
                let fix = if can {
                    "undo this and run it again with `inline`: true, which takes out the wire between the pins, or cut the wire there with edit.break_wire"
                } else {
                    "if that is not meant, move the part, or take out what joins its pins (edit.break_wire cuts a wire)"
                };
                say_shorted(out, name, &format!("a wire joins both pins of {name}, so the part is shorted out: {fix}"));
            }
            continue;
        };
        let ii = index.remove(&wire).expect("the wire was found by its index");
        let ids = leave_pieces(s, si, ii, left);
        for v in index.values_mut().filter(|v| **v > ii) { *v = *v + ids.len() - 1 }
        for (n, id) in ids.iter().map(|i| Id(*i)).enumerate() {
            index.insert(id, ii + n);
            wires.insert(id);
        }
        done.push((si, part.id, part.name.clone()));
        add(out, "wires_split", json!({"sheet": si, "wire": wire.0, "part": part.id.0, "designator": part.name, "wires": ids}));
        // The parts still to come are near one of the pieces, or no longer near the wire.
        let pieces = lines(&s.project.sheets[si], &index, &ids.into_iter().map(Id).collect::<Vec<_>>());
        for next in parts[k + 1..].iter_mut().filter(|p| p.wires.contains(&wire)) {
            next.wires.retain(|w| *w != wire);
            let bounds = next.bounds();
            next.wires.extend(pieces.iter().filter(|l| l.1.windows(2).any(|w| Rect::new(w[0], w[1]).intersects(&bounds))).map(|l| l.0));
        }
    }
    done
}

/// After a command put `parts` where they are: set each in line with the wire it has come to. Only
/// wires that are as they were in `before` count, not ones that came, moved or stretched with it.
/// A part that had both pins on that wire already is left, and so is a wire from pin to pin, and
/// one that starts or ends on a part that was there before: it may have been drawn to that pin,
/// and the part moved away and back.
pub(super) fn landed(s: &mut Session, before: &Project, parts: &[Sel], inline: bool, out: &mut Value) -> Result<()> {
    let mut sheets: std::collections::BTreeMap<usize, HashSet<Id>> = Default::default();
    for p in parts {
        if let Sel::Sheet { sheet, id } = *p { sheets.entry(sheet).or_default().insert(Id(id)); }
    }
    let mut done = vec![];
    for (si, here) in sheets {
        let (Some(old), Some(now)) = (before.sheets.get(si), s.project.sheets.get(si)) else { continue };
        let mut places: HashMap<Id, usize> = HashMap::new();
        let mut parts = vec![];
        let imported = now.is_imported();
        for (ii, i) in now.items.iter().map(look).enumerate().filter(|(_, i)| here.contains(&i.id)) {
            places.insert(i.id, ii);
            parts.extend(Part::of(i, imported));
        }
        let mut work = Work::of(now, parts);
        if work.index.is_empty() { continue }
        places.extend(&work.index);
        // Most commands leave the items in their order, so an item is found where it is now.
        let by_id = std::cell::LazyCell::new(|| old.items.iter().map(look).enumerate().map(|(k, i)| (i.id, k)).collect::<HashMap<_, _>>());
        let was = |id: Id| {
            let there = places.get(&id).and_then(|ii| old.items.get(*ii)).filter(|i| i.id == id);
            there.or_else(|| by_id.get(&id).map(|k| &old.items[*k])).map(|i| &**i)
        };
        work.wires = work.index.iter().filter(|(id, ii)| !work.hidden.contains(id) && was(**id).is_some_and(|w| w.kind == now.items[**ii].kind)).map(|w| *w.0).collect();
        work.compare(old, was);
        work.keep(now, |part, left| left.iter().all(Vec::is_empty) || part.was.is_some() && left.iter().any(Vec::is_empty));
        done.extend(cut(s, si, work, inline, out));
    }
    still_shorted(s, &done, out);
    Ok(())
}

/// After `wire` was drawn on sheet `si`: end it at the pins of every part it runs through. A wire
/// that starts or ends on the part itself is left, as it was drawn to that pin.
pub(super) fn drawn(s: &mut Session, si: usize, wire: Id, inline: bool, out: &mut Value) -> Result<()> {
    let sheet: &sch::Sheet = super::sheet_mut(s, si)?;
    let Some(sch::Kind::Wire { points, .. }) = sheet.items.iter().find(|i| i.id == wire).map(|i| &i.kind) else { return Ok(()) };
    let along = |part: &Part| points.windows(2).any(|w| Rect::new(w[0], w[1]).intersects(&part.bounds()));
    let imported = sheet.is_imported();
    let mut work = Work::of(sheet, sheet.items.iter().filter_map(|i| Part::of(i, imported)).filter(along).collect());
    if !work.hidden.contains(&wire) { work.wires.insert(wire); }
    work.keep(sheet, |_, left| left.iter().any(Vec::is_empty));
    let done = cut(s, si, work, inline, out);
    still_shorted(s, &done, out);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every part used to read the whole sheet again, so 300 parts over a big sheet were slow to move.
    #[test]
    fn many_parts_read_the_sheet_once() {
        const MIL: i64 = 25_400;
        let (parts, rows) = (100, 1000);
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        let mut ids = vec![];
        for k in 0..parts {
            let at = [k * 1000 * MIL, 0];
            let out = s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": at, "designator": format!("R{}", k + 1)})).unwrap();
            ids.push(json!({"in": "sheet", "sheet": 0, "id": out["id"]}));
        }
        for k in 0..rows {
            let y = (k + 1) * 500 * MIL;
            let kind = sch::Kind::Wire { points: vec![Point { x: -1000 * MIL, y }, Point { x: parts * 1000 * MIL, y }], style: Default::default() };
            super::super::push_sch(&mut s, 0, kind).unwrap();
        }
        let items = s.project.sheets[0].items.len();
        LOOKED.set(0);
        let out = s.run("edit.move", json!({"items": ids, "dx": 0, "dy": 500 * MIL, "inline": true})).unwrap();
        assert_eq!(out["wires_split"].as_array().map(Vec::len), Some(parts as usize));
        let looked = LOOKED.get();
        assert!(looked < 4 * items, "looked at {looked} things on a sheet of {items}");
    }
}
