//! Tidying the silkscreen: each part's designator and comment goes where it can be read. A text
//! that is clear stays. Any other goes to the nearest clear spot beside its part, then smaller,
//! then to free space with a line to the part ([`callout`]).

pub(super) mod callout;
mod space;

use super::board_mut;
use crate::{Command, Error, Sel, params};
use callout::Callout;
use coppercraft_model::geom::{Coord, Rect, pt, to_mm};
use coppercraft_model::part_text::{self, silk_text};
use coppercraft_model::pcb::{Board, Component, Kind, Layer, Text};
use coppercraft_model::{Id, pcb};
use coppercraft_shapes::Place;
use serde::Deserialize;
use serde_json::{Value, json};
use space::{Hull, Space};
use std::collections::{BTreeMap, HashMap, HashSet};

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_SILK_TIDY]
}

/// Gap between a text and its own part's courtyard (or its body, where room is short).
const GAP: Coord = 150_000;
/// Text is made no smaller than this, or than the fab prints.
const SMALLEST: Coord = 800_000;
/// The line a callout is drawn with, or the fab's thinnest when that is more.
const LINE: Coord = 150_000;

/// What tidying may do.
#[derive(Clone, Copy)]
pub(super) struct Ways<'a> {
    /// Only these parts, wherever their text was put by hand; none is every part but those.
    pub(super) only: Option<&'a [Id]>,
    pub(super) comments: bool,
    /// Place each text afresh, clear or not, on locked parts too.
    pub(super) again: bool,
    /// Make text smaller, and set it in free space with a line to its part.
    pub(super) callouts: bool,
}

/// A designator or comment on the silkscreen.
struct Label {
    part: usize,
    item: usize,
    comment: bool,
    side: usize,
    text: Text,
    hull: Hull,
}

/// What became of the texts, each by its part's number and whether it is the comment.
#[derive(Default)]
pub(super) struct Done {
    pub(super) moved: Vec<(usize, bool, Rect)>,
    smaller: Vec<(usize, bool)>,
    callouts: Vec<(Vec<(usize, bool)>, Rect)>,
    pub(super) no_room: Vec<(usize, bool)>,
    clear: usize,
}

fn labels(b: &Board, comments: bool) -> Vec<Label> {
    let mut out = vec![];
    for (part, c) in b.components.iter().enumerate() {
        let mut seen = [false; 2];
        for (item, i) in c.footprint.items.iter().enumerate() {
            let Kind::Text(t) = &i.kind else { continue };
            let Some(comment) = silk_text(c, t).filter(|&k| (comments || !k) && !std::mem::replace(&mut seen[usize::from(k)], true)) else { continue };
            let Some(hull) = space::text_hull(t, Place::of(c)) else { continue };
            let side = usize::from((t.layer == Layer::BottomOverlay) != c.placement.mirror);
            out.push(Label { part, item, comment, side, text: t.clone(), hull });
        }
    }
    out
}

/// A part's text turned to read left to right on the board, or upwards with `extra` 90, and
/// `height` tall. No stroke gets thinner than `thinnest` half widths.
fn turned(c: &Component, t: &Text, extra: f64, height: Coord, thinnest: Coord) -> Option<(Text, Hull)> {
    let pl = c.placement;
    let mut t = t.clone();
    t.angle = (if pl.mirror { 180.0 + pl.rotation - extra } else { extra - pl.rotation }).rem_euclid(360.0);
    if height < t.height {
        t.stroke = t.stroke.min((t.stroke * height / t.height).max(2 * thinnest));
        t.height = height;
    }
    let hull = space::text_hull(&t, Place::of(c))?;
    Some((t, hull))
}

/// The spots round `about` for a text of that size, `gap` away: the middles of the sides, the
/// corners, then along each side.
fn round(about: Rect, w: Coord, h: Coord, gap: Coord) -> Vec<Rect> {
    let c = about.centre();
    let at = |x: Coord, y: Coord| Rect { min: pt(x, y), max: pt(x + w, y + h) };
    let (above, below, right, left) = (about.max.y + gap, about.min.y - gap - h, about.max.x + gap, about.min.x - gap - w);
    let mut out = vec![at(c.x - w / 2, above), at(right, c.y - h / 2), at(c.x - w / 2, below), at(left, c.y - h / 2), at(right, above), at(left, above), at(right, below), at(left, below)];
    for n in 1..=4 {
        let (dx, dy) = (n * w / 4, n * h / 2);
        out.extend([at(c.x - w / 2 + dx, above), at(c.x - w / 2 - dx, above), at(c.x - w / 2 + dx, below), at(c.x - w / 2 - dx, below)]);
        out.extend([at(right, c.y - h / 2 + dy), at(right, c.y - h / 2 - dy), at(left, c.y - h / 2 + dy), at(left, c.y - h / 2 - dy)]);
    }
    out
}

/// The nearest clear spot beside its part, each step out trying the text upright before turned.
/// With `anyhow`, when all else fails, one that is nearer another part.
fn beside(space: &Space, c: &Component, l: &Label, sizes: &[Coord], thinnest: Coord, anyhow: bool) -> Option<(Text, Hull)> {
    let courtyard = space.courtyards[l.part].bbox;
    let body = space.bodies[l.part].map_or(courtyard, |b| b.bbox);
    let ways = std::iter::once((true, true, l.text.height, courtyard)).chain(sizes.iter().map(|&h| (false, true, h, body))).chain(anyhow.then_some((false, false, l.text.height, body)));
    for (roomy, own, height, about) in ways {
        let both: Vec<_> = [0.0, 90.0].into_iter().filter_map(|extra| turned(c, &l.text, extra, height, thinnest)).collect();
        for step in 0..12 {
            for (t, hull) in &both {
                let clear = |r: &Rect| {
                    let h = hull.moved(r.min - hull.bbox.min);
                    space.clear(l.side, &h, l.part, roomy) && (!own || space.nearest(l.side, &h, l.part))
                };
                if let Some(r) = round(about, hull.bbox.width(), hull.bbox.height(), GAP + step * 250_000).into_iter().find(clear) {
                    return Some((t.clone(), hull.moved(r.min - hull.bbox.min)));
                }
            }
        }
    }
    None
}

/// Put the texts of a board's parts where they can be read; `id` gives the ids of new lines.
/// A second run finds every text where this one left it.
pub(super) fn tidy(b: &mut Board, ways: Ways, mut id: impl FnMut() -> Id) -> Done {
    let labels = labels(b, true);
    let named = |part: usize| ways.only.is_some_and(|o| o.contains(&b.components[part].id));
    let wanted = |l: &Label| (ways.comments || !l.comment) && if ways.only.is_some() { named(l.part) } else { (ways.again || !b.components[l.part].locked) && !part_text::by_hand(&b.components[l.part], l.comment) };
    let mut callouts: Vec<Vec<Callout>> = (0..b.components.len())
        .map(|p| Some(callout::of(&b.components[p])).filter(|k| !k.is_empty()).unwrap_or_else(|| callout::recognised(b, p, &labels)))
        .collect();
    let mut skip: HashSet<(usize, Id)> = labels.iter().map(|l| (l.part, b.components[l.part].footprint.items[l.item].id)).collect();
    skip.extend(callouts.iter().enumerate().flat_map(|(p, k)| k.iter().flat_map(move |k| k.lines.iter().map(move |i| (p, *i)))));
    let mut space = Space::of(b, &skip);
    let fab = b.fab.as_ref().and_then(|f| f.rules.as_ref());
    let half = fab.map_or(0, |r| r.silk_min_width).max(LINE) / 2;
    let thinnest = fab.map_or(0, |r| r.silk_min_width).max(100_000) / 2;
    let floor = fab.map_or(0, |r| r.silk_min_text_height).max(SMALLEST);
    let mut done = Done::default();
    let (mut settled, mut waiting) = (HashSet::new(), vec![]);

    // The callouts there are: kept while they work, else taken away.
    let number: HashMap<(Id, bool), usize> = labels.iter().enumerate().map(|(n, l)| ((b.components[l.part].id, l.comment), n)).collect();
    let mut freed = HashSet::new();
    for (owner, own) in callouts.iter_mut().enumerate() {
        let c = &b.components[owner];
        own.retain(|k| {
            let texts: Vec<usize> = k.texts.iter().filter_map(|t| number.get(t).copied()).filter(|n| !settled.contains(n)).collect();
            let of: Vec<&Label> = texts.iter().map(|&n| &labels[n]).collect();
            let (side, lines) = (usize::from(c.placement.mirror), callout::drawn(c, k));
            let asked = named(owner) || of.iter().any(|l| named(l.part));
            let holds = texts.len() == k.texts.len() && lines.as_ref().is_some_and(|l| callout::holds(&space, side, owner, l, &of));
            let keep = if ways.only.is_some() { !asked || holds && !ways.again } else { holds };
            if !keep {
                freed.extend(texts);
                return false;
            }
            for (a, b, half) in lines.into_iter().flatten() {
                space.ink(side, Hull::of(&[a, b]), half, owner);
            }
            for n in texts {
                space.set_down(labels[n].side, labels[n].hull, labels[n].part, n);
                settled.insert(n);
            }
            true
        });
    }
    let left = |n: &usize| !settled.contains(n);
    let (mine, others): (Vec<usize>, Vec<usize>) = (0..labels.len()).filter(left).partition(|&n| wanted(&labels[n]) || freed.contains(&n) && !part_text::by_hand(&b.components[labels[n].part], labels[n].comment));
    // The texts that may be moved, by part.
    let mut movable: HashMap<usize, Vec<usize>> = HashMap::new();
    mine.iter().for_each(|&n| movable.entry(labels[n].part).or_default().push(n));
    for n in others {
        space.set_down(labels[n].side, labels[n].hull, labels[n].part, n);
    }
    for n in mine {
        let l = &labels[n];
        if !ways.again && space.clear(l.side, &l.hull, l.part, false) && space.nearest(l.side, &l.hull, l.part) {
            space.set_down(l.side, l.hull, l.part, n);
        } else {
            waiting.push(n);
        }
    }
    for &n in waiting.iter().filter(|_| !ways.again) {
        space.waiting(labels[n].side, labels[n].hull, labels[n].part, n);
    }

    let mut texts: BTreeMap<usize, (Text, Hull)> = BTreeMap::new();
    let mut stuck = vec![];
    for n in waiting {
        let l = &labels[n];
        let mut sizes = vec![l.text.height];
        if ways.callouts {
            sizes.extend([l.text.height * 17 / 20, floor].into_iter().filter(|&h| h < l.text.height && h >= floor));
            sizes.dedup();
        }
        // Its own old spot is free to it.
        space.gone.insert(n);
        if let Some((t, hull)) = beside(&space, &b.components[l.part], l, &sizes, thinnest, ways.again) {
            space.set_down(l.side, hull, l.part, n);
            texts.insert(n, (t, hull));
        } else if ways.callouts {
            space.gone.remove(&n);
            stuck.push(n);
        } else {
            space.set_down(l.side, l.hull, l.part, n);
            done.no_room.push((l.part, l.comment));
        }
    }

    let mut lines: Vec<(usize, Vec<pcb::Item>)> = vec![];
    while let Some(&first) = stuck.first() {
        let side = labels[first].side;
        let on = |p: &usize| labels[movable[p][0]].side == side && space.bodies[*p].is_some();
        let mut pool: Vec<usize> = stuck.iter().map(|&n| labels[n].part).filter(on).collect();
        pool.dedup();
        pool.retain(|&p| p != labels[first].part);
        let mut near: Vec<usize> = movable.keys().copied().filter(on).collect();
        near.sort_unstable();
        // The stuck parts close by together, then with the parts round them, then each alone.
        let mut group = vec![labels[first].part];
        callout::grow(&space, &mut group, &mut pool, callout::MOST[0]);
        let mut tries = vec![group.clone()];
        let mut wider = group.clone();
        near.retain(|p| !group.contains(p));
        for most in callout::MOST {
            callout::grow(&space, &mut wider, &mut near, most);
            if tries.last() != Some(&wider) {
                tries.push(wider.clone());
            }
        }
        if group.len() > 1 {
            tries.push(vec![group[0]]);
        }
        let mut found = None;
        for parts in tries {
            // A box has all the texts of its parts; one part alone, the ones with no place.
            let take: Vec<usize> = parts.iter().flat_map(|p| &movable[p]).copied().filter(|n| parts.len() > 1 || stuck.contains(n)).collect();
            let was: Vec<(usize, Hull)> = take.iter().filter_map(|&n| Some((n, space.lift(n)?))).collect();
            found = callout::find(&space, &parts, &take, &labels, |p| (*b.components[p]).clone(), floor, half);
            if found.is_some() {
                break;
            }
            was.into_iter().for_each(|(n, hull)| space.set_down(side, hull, labels[n].part, n));
        }
        let Some(found) = found else {
            // It stays where it is, and the others keep off it.
            stuck.remove(0);
            let l = &labels[first];
            space.set_down(l.side, l.hull, l.part, first);
            done.no_room.push((l.part, l.comment));
            continue;
        };
        let items = found.items(&b.components[found.owner], half, &mut id);
        for (p, q) in &found.lines {
            space.ink(side, Hull::of(&[*p, *q]), half, found.owner);
        }
        let members = || found.texts.iter().map(|t| &labels[t.0]);
        callouts[found.owner].push(Callout { lines: items.iter().map(|i| i.id).collect(), texts: members().map(|l| (b.components[l.part].id, l.comment)).collect() });
        done.callouts.push((members().map(|l| (l.part, l.comment)).collect(), found.bbox));
        lines.push((found.owner, items));
        for (n, t, hull) in found.texts {
            space.set_down(side, hull, labels[n].part, n);
            stuck.retain(|&m| m != n);
            // In a box already, so in no other.
            movable.entry(labels[n].part).or_default().retain(|&m| m != n);
            texts.insert(n, (t, hull));
        }
        movable.retain(|_, texts| !texts.is_empty());
    }
    done.clear = labels.iter().enumerate().filter(|(n, l)| wanted(l) && !texts.contains_key(n) && !done.no_room.contains(&(l.part, l.comment))).count();

    // Everything is settled: write it down.
    for (n, (mut t, hull)) in texts {
        let l = &labels[n];
        let c = &mut b.components[l.part];
        let was = space::text_hull(&t, Place::of(c)).map_or(hull.bbox.min, |h| h.bbox.min);
        let pl = c.placement.xf();
        t.at = pl.unapply(pl.apply(t.at) + hull.bbox.min - was);
        if t.height < l.text.height {
            done.smaller.push((l.part, l.comment));
        }
        done.moved.push((l.part, l.comment, hull.bbox));
        c.footprint.items[l.item].kind = Kind::Text(t);
        part_text::set_by_hand(c, l.comment, false);
    }
    for (part, now) in callouts.iter().enumerate() {
        let before = callout::of(&b.components[part]);
        if before == *now {
            continue;
        }
        let c = &mut b.components[part];
        let gone: HashSet<Id> = before.iter().filter(|k| !now.contains(k)).flat_map(|k| k.lines.iter().copied()).collect();
        c.footprint.items.retain(|i| !gone.contains(&i.id));
        callout::set(c, now);
    }
    for (part, items) in lines {
        b.components[part].footprint.items.extend(items);
    }
    done
}

/// Designators that cannot be read once the board is built: on another part or on pads.
pub fn crowded(b: &Board) -> Vec<Value> {
    let labels = labels(b, false);
    let space = Space::of(b, &labels.iter().map(|l| (l.part, b.components[l.part].footprint.items[l.item].id)).collect());
    let said = |l: &Label| {
        let on: Vec<String> = space.under(l.side, &l.hull, l.part).into_iter().map(|(part, pads)| match b.components.get(part) {
            _ if part == l.part => "its own pads".to_string(),
            Some(c) if pads => format!("{}'s pads", c.designator),
            Some(c) => c.designator.clone(),
            None => "a pad".to_string(),
        }).collect();
        let c = &b.components[l.part];
        (!on.is_empty()).then(|| json!({"message": format!("{} designator overlaps {}", c.designator, on.join(", ")), "designator": c.designator, "at": l.hull.bbox.centre()}))
    };
    labels.iter().filter_map(said).collect()
}

cmd!(PCB_SILK_TIDY, "pcb.silk.tidy", "Tidy Silkscreen", "Move the designators and comments on the silkscreen to where they can be read: off pads, holes, parts, other silkscreen and the board edge, and nearer their own part than any other. Text that is clear stays. Other text goes to the nearest clear spot beside its part, then a little smaller (never under what the fab prints), then to free space with a line to its part; the texts of parts packed close together share one box, laid out as the parts are. It works on `designators`, else the selected parts, else every part but those locked or with text placed by hand. `callouts: false` only moves text, `comments: false` leaves the comments. Texts that fit nowhere stay and are listed in `no_room`.", edits: true,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct A { #[serde(default)] board: usize, designators: Option<Vec<String>>, #[serde(default = "yes")] comments: bool, #[serde(default = "yes")] callouts: bool }
        fn yes() -> bool { true }
        let a: A = params("pcb.silk.tidy", v)?;
        let selected: HashSet<u64> = s.selection.iter().filter_map(|x| if let Sel::Board { board, id } = x { (*board == a.board).then_some(*id) } else { None }).collect();
        let b = board_mut(s, a.board)?;
        let mut only: Vec<Id> = b.components.iter().map(|c| c.id).filter(|i| selected.contains(&i.0)).collect();
        if let Some(names) = &a.designators {
            let find = |n: &String| b.components.iter().find(|c| c.designator.eq_ignore_ascii_case(n)).map(|c| c.id).ok_or_else(|| Error::Refused(format!("no component {n} on the board (update the PCB first)")));
            only = names.iter().map(find).collect::<crate::Result<_>>()?;
        }
        let every = a.designators.is_none() && only.is_empty();
        let kept = |keep: fn(&Component) -> bool| -> Vec<String> { b.components.iter().filter(|c| every && keep(c)).map(|c| c.designator.clone()).collect() };
        let (by_hand, locked) = (kept(|c| part_text::by_hand(c, false) || part_text::by_hand(c, true)), kept(|c| c.locked));
        let mut b = std::mem::take(b);
        let done = tidy(&mut b, Ways { only: (!every).then_some(&only), comments: a.comments, again: false, callouts: a.callouts }, || s.project.new_id());
        *board_mut(s, a.board)? = b;
        let b = &s.project.boards[a.board];
        let named = |&(part, comment): &(usize, bool)| { let d = &b.components[part].designator; if comment { format!("{d} comment") } else { d.clone() } };
        let at = |r: &Rect| json!([to_mm(r.min.x), to_mm(r.min.y)]);
        let count = |n: usize, one: &str, many: &str| (n > 0).then(|| format!("{n} {}", if n == 1 { one } else { many }));
        let summary = [
            Some(count(done.moved.len(), "text moved", "texts moved").unwrap_or_else(|| "nothing to move".to_string())),
            count(done.smaller.len(), "made smaller", "made smaller"),
            count(done.callouts.len(), "callout", "callouts"),
            count(by_hand.len(), "part left as placed by hand", "parts left as placed by hand"),
            count(locked.len(), "locked part left", "locked parts left"),
            count(done.no_room.len(), "text has no room", "texts have no room"),
        ];
        let warnings: Vec<String> = done.no_room.iter().map(|t| format!("no clear spot for {}: move the parts apart, or place it by hand", named(t))).collect();
        Ok(json!({
            "summary": summary.into_iter().flatten().collect::<Vec<_>>().join(", "),
            "warnings": warnings,
            "clear": done.clear,
            "moved": done.moved.iter().map(|(d, c, r)| json!({"text": named(&(*d, *c)), "at": at(r)})).collect::<Vec<_>>(),
            "smaller": done.smaller.iter().map(named).collect::<Vec<_>>(),
            "callouts": done.callouts.iter().map(|(t, r)| json!({"texts": t.iter().map(named).collect::<Vec<_>>(), "at": at(r)})).collect::<Vec<_>>(),
            "no_room": done.no_room.iter().map(named).collect::<Vec<_>>(),
            "by_hand": by_hand,
            "locked": locked,
        }))
    });
