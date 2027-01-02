//! Tidying the silkscreen: each part's designator and comment goes where it can be read, close to
//! its part and as those of matching parts do ([`place`]). Where there is no room it goes to free
//! space with a line to the part, and the texts of parts packed together share a box ([`callout`]).

pub(super) mod callout;
mod place;
mod space;

use super::board_mut;
use crate::{Command, Error, Sel, params};
use callout::{Callout, Found};
use coppercraft_model::geom::{Coord, Rect, ring_contains, to_mm};
use coppercraft_model::part_text::{self, silk_text};
use coppercraft_model::pcb::{Board, Component, Kind, Layer, Text};
use coppercraft_model::{Id, pcb};
use coppercraft_shapes::Place;
use serde::Deserialize;
use serde_json::{Value, json};
use place::{Placer, beside, turned};
use space::{Hull, Space};
use std::collections::{BTreeMap, HashMap, HashSet};

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_SILK_TIDY]
}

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
    /// Texts that may not be moved, and whose box is gone.
    pub(super) adrift: Vec<(usize, bool)>,
    /// Texts that were fine where they are.
    clear: Vec<(usize, bool)>,
}

fn labels(b: &Board, comments: bool) -> Vec<Label> {
    b.components.iter().enumerate().flat_map(|(part, c)| labels_of(part, c, comments)).collect()
}

/// Those of one part, number `part`.
fn labels_of(part: usize, c: &Component, comments: bool) -> Vec<Label> {
    let mut out = vec![];
    let mut seen = [false; 2];
    for (item, i) in c.footprint.items.iter().enumerate() {
        let Kind::Text(t) = &i.kind else { continue };
        let Some(comment) = silk_text(c, t).filter(|&k| (comments || !k) && !std::mem::replace(&mut seen[usize::from(k)], true)) else { continue };
        let Some(hull) = space::text_hull(t, Place::of(c)) else { continue };
        let side = usize::from((t.layer == Layer::BottomOverlay) != c.placement.mirror);
        out.push(Label { part, item, comment, side, text: t.clone(), hull });
    }
    out
}

/// The parts of `only` whose designator lies on another part or on pads, and may be moved. It
/// looks no further than round those texts.
pub(super) fn crowded_among(b: &Board, only: &[Id]) -> Vec<Id> {
    let labels: Vec<Label> = b.components.iter().enumerate()
        .filter(|(_, c)| only.contains(&c.id) && !c.locked && !part_text::by_hand(c, false))
        .flat_map(|(part, c)| labels_of(part, c, false))
        .collect();
    if labels.is_empty() {
        return vec![];
    }
    let space = Space::around(b, &labels.iter().map(|l| l.hull.bbox).collect::<Vec<_>>());
    labels.iter().filter(|l| !space.under_text(l.side, &l.text, Place::of(&b.components[l.part]), &l.hull, l.part).is_empty()).map(|l| b.components[l.part].id).collect()
}

/// Move the designators of the parts `only` that lie on another part or on pads to a clear spot
/// beside their own part, as they are; one with no spot stays where it is, and text placed by
/// hand is left wherever it was put. A part off the board, as a new one waits, may use spots there.
pub(super) fn clear_crowded(b: &mut Board, only: &[Id]) {
    let only = crowded_among(b, only);
    if only.is_empty() {
        return;
    }
    let labels = labels(b, false);
    let skip: HashSet<(usize, Id)> = labels.iter().map(|l| (l.part, b.components[l.part].footprint.items[l.item].id)).collect();
    let mut space = Space::of(b, &skip);
    let mine: Vec<usize> = (0..labels.len()).filter(|&n| {
        let l = &labels[n];
        only.contains(&b.components[l.part].id)
    }).collect();
    for (n, l) in labels.iter().enumerate() {
        space.set_down(l.side, l.hull, l.part, n);
    }
    let outline = std::mem::take(&mut space.outline);
    for n in mine {
        let l = &labels[n];
        space.lift(n);
        let about = space.bodies[l.part].map_or(space.courtyards[l.part].bbox, |h| h.bbox);
        let on_board = outline.len() < 3 || ring_contains(&outline, about.centre());
        space.outline = if on_board { outline.clone() } else { vec![] };
        let found = beside(about, l.hull.bbox.width(), l.hull.bbox.height())
            .map(|r| l.hull.moved(r.min - l.hull.bbox.min))
            .find(|h| space.apart(l.side, h, 0, l.part) && space.open(l.side, h, l.part, false) && space.nearest(l.side, h, l.part));
        space.set_down(l.side, found.unwrap_or(l.hull), l.part, n);
        let Some(hull) = found else { continue };
        let c = &mut b.components[l.part];
        let pl = c.placement.xf();
        if let Kind::Text(t) = &mut c.footprint.items[l.item].kind {
            t.at = pl.unapply(pl.apply(t.at) + hull.bbox.min - l.hull.bbox.min);
        }
    }
}

/// Set the `stuck` ones of the labels `mine` in free space with a line to their parts. The ones with
/// no room there either stay where they were, and go to `no_room`.
fn set_apart(b: &Board, placer: &mut Placer, mine: Vec<usize>, mut stuck: Vec<usize>, floor: Coord, half: Coord, no_room: &mut Vec<(usize, bool)>) -> Vec<Found> {
    let labels = placer.labels;
    let (mut out, mut failed) = (vec![], vec![]);
    // The texts that may be moved, by part.
    let mut movable: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    mine.iter().for_each(|&n| movable.entry(labels[n].part).or_default().push(n));
    while let Some(&first) = stuck.first() {
        let mut found = None;
        for parts in if placer.ways.callouts { groups(b, placer, &movable, &stuck) } else { vec![] } {
            // A box has all the texts of its parts; one part alone, the ones with no place.
            let take: Vec<usize> = parts.iter().flat_map(|p| &movable[p]).copied().filter(|n| parts.len() > 1 || stuck.contains(n)).collect();
            let was: Vec<_> = take.iter().map(|&n| (n, placer.take(n))).collect();
            found = callout::find(&placer.space, &parts, &take, labels, |p| (*b.components[p]).clone(), (floor, half), &mut failed);
            if found.is_some() {
                break;
            }
            was.into_iter().for_each(|(n, spot)| placer.put_back(n, spot));
        }
        let Some(found) = found else {
            // It stays where it is, and the others keep off it.
            stuck.remove(0);
            let l = &labels[first];
            placer.leave(first);
            placer.space.set_down(l.side, l.hull, l.part, first);
            no_room.push((l.part, l.comment));
            continue;
        };
        let side = labels[first].side;
        for (p, q) in &found.lines {
            placer.draw(side, Hull::of(&[*p, *q]), half, found.owner);
        }
        for (n, _, hull) in &found.texts {
            placer.leave(*n);
            placer.space.set_down(side, *hull, labels[*n].part, *n);
            // In a box already, so in no other.
            movable.entry(labels[*n].part).or_default().retain(|m| m != n);
            stuck.retain(|m| m != n);
            no_room.retain(|t| *t != (labels[*n].part, labels[*n].comment));
        }
        movable.retain(|_, texts| !texts.is_empty());
        stuck.retain(|&n| !placer.improve(n));
        out.push(found);
    }
    out
}

/// The groups of parts to try a box for, for the first of the `stuck` labels: the whole block of
/// matching parts it is in, the stuck parts close by, those with the parts round them, then its part alone.
fn groups(b: &Board, placer: &Placer, movable: &BTreeMap<usize, Vec<usize>>, stuck: &[usize]) -> Vec<Vec<usize>> {
    let (labels, space) = (placer.labels, &placer.space);
    let (first, side) = (labels[stuck[0]].part, labels[stuck[0]].side);
    let on = |p: &usize| *p != first && labels[movable[p][0]].side == side && space.bodies[*p].is_some();
    let mut near: Vec<usize> = movable.keys().copied().filter(on).collect();
    let mut pool: Vec<usize> = stuck.iter().map(|&n| labels[n].part).filter(on).collect();
    pool.dedup();
    let kind = |p: usize| (&b.components[p].footprint.name, (b.components[p].placement.rotation * 10.0).round() as i64 % 900);
    let mut block = vec![first];
    let mut alike: Vec<usize> = near.iter().copied().filter(|&p| kind(p) == kind(first)).collect();
    callout::grow(space, &mut block, &mut alike, callout::MOST[2]);
    let without = block.iter().filter(|p| **p == first || pool.contains(p)).count();
    let mut group = vec![first];
    callout::grow(space, &mut group, &mut pool, callout::MOST[0]);
    let mut tries = vec![];
    if block.len() >= 4 && without * 9 >= block.len() {
        tries.push(block);
    }
    tries.push(group.clone());
    let mut wider = group.clone();
    near.retain(|p| !group.contains(p));
    for most in callout::MOST {
        callout::grow(space, &mut wider, &mut near, most);
        if tries.last() != Some(&wider) {
            tries.push(wider.clone());
        }
    }
    if group.len() > 1 {
        tries.push(vec![first]);
    }
    tries
}

/// What a text is called in results.
pub(super) fn name(b: &Board, &(part, comment): &(usize, bool)) -> String {
    let d = &b.components[part].designator;
    if comment { format!("{d} comment") } else { d.clone() }
}

/// What to say of a text by its name, when its box went away and it had to stay.
pub(super) fn adrift(text: &str) -> String {
    format!("{text} has lost its callout and may not be moved: unlock it, or name it in `designators`")
}

/// Passes over a board at most, for text that found no room in the one before.
const PASSES: usize = 6;

/// Put the texts of a board's parts where they can be read; `id` gives the ids of new lines.
/// A second run finds every text where this one left it.
pub(super) fn tidy(b: &mut Board, ways: Ways, mut id: impl FnMut() -> Id) -> Done {
    let mut done = pass(b, ways, &mut id);
    // What moved after a text was given up may have left room for it.
    for _ in 1..PASSES {
        if done.no_room.is_empty() || done.moved.is_empty() {
            break;
        }
        let more = pass(b, ways, &mut id);
        done.no_room = more.no_room;
        if more.moved.is_empty() {
            break;
        }
        let again = |t: &(usize, bool)| more.moved.iter().any(|m| (m.0, m.1) == *t);
        done.moved.retain(|m| !again(&(m.0, m.1)));
        done.clear.retain(|t| !again(t));
        done.smaller.retain(|t| !more.smaller.contains(t));
        done.adrift.retain(|t| !more.adrift.contains(t));
        done.moved.extend(more.moved);
        done.smaller.extend(more.smaller);
        done.callouts.extend(more.callouts);
        done.adrift.extend(more.adrift);
    }
    done
}

fn pass(b: &mut Board, ways: Ways, mut id: impl FnMut() -> Id) -> Done {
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
    let mut settled = HashSet::new();

    // The callouts there are: kept while they work, else taken away.
    let number: HashMap<(Id, bool), usize> = labels.iter().enumerate().map(|(n, l)| ((b.components[l.part].id, l.comment), n)).collect();
    let mut freed = HashSet::new();
    for (owner, own) in callouts.iter_mut().enumerate() {
        let c = &b.components[owner];
        own.retain_mut(|k| {
            let mut texts: Vec<usize> = k.texts.iter().filter_map(|t| number.get(t).copied()).filter(|n| !settled.contains(n)).collect();
            let (side, lines) = (usize::from(c.placement.mirror), callout::drawn(c, k));
            let holds = |of: &[usize]| lines.as_ref().is_some_and(|l| callout::holds(&space, side, owner, l, &of.iter().map(|&n| &labels[n]).collect::<Vec<_>>()));
            let asked = ways.only.is_none() || named(owner) || texts.iter().any(|&n| named(labels[n].part));
            if asked && (texts.len() != k.texts.len() || !holds(&texts)) {
                // One with text that must stay, as of a locked part, is kept for what is still in it.
                let (within, out): (Vec<usize>, Vec<usize>) = texts.iter().copied().partition(|&n| holds(&[n]));
                let fixed = c.locked && !ways.again && !named(owner);
                let kept = within.iter().any(|&n| !wanted(&labels[n])) && holds(&within);
                if !fixed && !kept {
                    freed.extend(texts);
                    return false;
                }
                freed.extend(out);
                k.texts = within.iter().map(|&n| (b.components[labels[n].part].id, labels[n].comment)).collect();
                texts = within;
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
    // Text out of a box that is gone finds a new place, unless it must stay.
    let may = |n: usize| {
        let (l, c) = (&labels[n], &b.components[labels[n].part]);
        wanted(l) || freed.contains(&n) && (ways.comments || !l.comment) && !c.locked && !part_text::by_hand(c, l.comment)
    };
    let (mine, others): (Vec<usize>, Vec<usize>) = (0..labels.len()).filter(|n| !settled.contains(n)).partition(|&n| may(n));
    done.adrift = others.iter().filter(|n| freed.contains(n)).map(|&n| (labels[n].part, labels[n].comment)).collect();
    for n in others {
        space.set_down(labels[n].side, labels[n].hull, labels[n].part, n);
    }
    let mut placer = Placer::new(b, &labels, space, ways, &mine, floor, thinnest);
    let stuck = placer.settle();
    let mut texts: BTreeMap<usize, (Text, Hull)> = BTreeMap::new();
    let mut lines: Vec<(usize, Vec<pcb::Item>)> = vec![];
    for found in set_apart(b, &mut placer, mine, stuck, floor, half, &mut done.no_room) {
        let items = found.items(&b.components[found.owner], half, &mut id);
        let members = || found.texts.iter().map(|t| &labels[t.0]);
        callouts[found.owner].push(Callout { lines: items.iter().map(|i| i.id).collect(), texts: members().map(|l| (b.components[l.part].id, l.comment)).collect() });
        done.callouts.push((members().map(|l| (l.part, l.comment)).collect(), found.bbox));
        lines.push((found.owner, items));
        texts.extend(found.texts.into_iter().map(|(n, t, hull)| (n, (t, hull))));
    }
    // The boxes took texts away from beside the parts, so there is more room.
    placer.settle();
    for (n, l) in labels.iter().enumerate() {
        if let Some(spot) = placer.at[n] {
            let t = placer.text(n, &spot);
            if spot.hull.bbox != l.hull.bbox || t.height != l.text.height || (t.angle - l.text.angle).abs() > 0.01 {
                texts.insert(n, (t.clone(), spot.hull));
            }
        }
    }
    let key = |l: &Label| (l.part, l.comment);
    done.clear = labels.iter().enumerate().filter(|(n, l)| wanted(l) && !texts.contains_key(n) && !done.no_room.contains(&key(l))).map(|(_, l)| key(l)).collect();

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
        let on: Vec<String> = space.under_text(l.side, &l.text, Place::of(&b.components[l.part]), &l.hull, l.part).into_iter().map(|(part, pads)| match b.components.get(part) {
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

cmd!(PCB_SILK_TIDY, "pcb.silk.tidy", "Tidy Silkscreen", "Move the designators and comments on the silkscreen to where they can be read: off pads, holes, parts, other silkscreen and the board edge, and nearer their own part than any other. Text reads along its part: level beside a wide one, upwards beside a tall one. The texts of matching parts in a row or column go to the same side of each. Text with no such spot is turned, then made a little smaller (never under what the fab prints), then goes to free space with a line to its part; the texts of parts packed close together share one box, laid out as the parts are. A second run changes nothing. It works on `designators`, else the selected parts, else every part but those locked or with text placed by hand. `callouts: false` only moves text, `comments: false` leaves the comments. Texts that fit nowhere stay and are listed in `no_room`.", edits: true,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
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
        let named = |t: &(usize, bool)| name(b, t);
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
        let stays = done.adrift.iter().map(|t| adrift(&named(t)));
        let warnings: Vec<String> = done.no_room.iter().map(|t| format!("no clear spot for {}: move the parts apart, or place it by hand", named(t))).chain(stays).collect();
        Ok(json!({
            "summary": summary.into_iter().flatten().collect::<Vec<_>>().join(", "),
            "warnings": warnings,
            "clear": done.clear.len(),
            "moved": done.moved.iter().map(|(d, c, r)| json!({"text": named(&(*d, *c)), "at": at(r)})).collect::<Vec<_>>(),
            "smaller": done.smaller.iter().map(named).collect::<Vec<_>>(),
            "callouts": done.callouts.iter().map(|(t, r)| json!({"texts": t.iter().map(named).collect::<Vec<_>>(), "at": at(r)})).collect::<Vec<_>>(),
            "no_room": done.no_room.iter().map(named).collect::<Vec<_>>(),
            "by_hand": by_hand,
            "locked": locked,
        }))
    });
