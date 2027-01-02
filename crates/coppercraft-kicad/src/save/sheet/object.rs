//! What was done to the plain things of a sheet, written into their KiCad objects.

use super::nodes::{Page, effects, net_class, plain, port};
use super::part::{field, hide, value};
use super::{nanometres, same_look};
use crate::labels::escaped;
use crate::save::merge::{identified, merge, place};
use crate::sexpr::{Edits, Node, Ref, node};
use crate::symbols::justify_str;
use coppercraft_model::contact::port_ends;
use coppercraft_model::geom::Point;
use coppercraft_model::sch::{FrameAlign, Item, Kind, Port, Text, TextFrame};
use coppercraft_model::sch_look::TEXT_H;
use std::collections::HashSet;

/// A thing as it was read, and as it is now.
pub(super) type Piece<'a> = (&'a Item, Option<&'a Item>);

/// How far `new` is from `old` in the file.
pub(super) fn step(pg: Page, old: Point, new: Point) -> (i64, i64) {
    let (a, b) = (nanometres(pg.p(old)), nanometres(pg.p(new)));
    (b.0 - a.0, b.1 - a.1)
}

/// Move the place of `n` by `by`.
fn shift<'a>(e: &mut Edits<'a>, n: Ref<'a>, by: (i64, i64)) {
    if let Some(at) = n.find("at").filter(|_| by != (0, 0)) {
        place(e, at, (at.nm(0).unwrap_or(0) + by.0, at.nm(1).unwrap_or(0) + by.1), at.num(2).unwrap_or(0.0));
    }
}

/// Write the changed thing `was` over `n`, and what it is more than one of after it. Returns whether KiCad has
/// what it is now.
pub(super) fn one<'a>(e: &mut Edits<'a>, n: Ref<'a>, was: &Item, now: &Item, pg: Page, ids: &mut dyn FnMut(Node) -> Node) -> bool {
    let (old, new) = (plain(was, pg), plain(now, pg));
    // The piece of a line that stays as it is keeps its place in the file.
    let same = new.iter().position(|x| Some(x) == old.first()).unwrap_or(0);
    let Some(mine) = new.get(same) else { return false };
    match &old[..] {
        [was] if was.head() == mine.head() && mine.head() == Some(n.head()) => merge(e, n, was, mine),
        _ => e.replace(n, &identified(mine.clone(), &n.value("uuid").unwrap_or_default())),
    }
    for x in new.iter().enumerate().filter(|x| x.0 != same).map(|x| x.1) {
        let x = ids(x.clone());
        e.insert_after(n, &x);
    }
    true
}

/// An area, whose line inside can be what has the id.
pub(super) fn area<'a>(e: &mut Edits<'a>, n: Ref<'a>, points: &[Point], pg: Page) {
    let ring: Vec<Point> = points.iter().chain(points.first()).copied().collect();
    if let Some(old) = n.find("polyline").and_then(|l| l.find("pts")) {
        e.replace(old, &super::nodes::corners(&ring, pg));
    }
}

/// The text of a KiCad text object, which is a line, several lines or a frame here.
pub(super) fn text<'a>(e: &mut Edits<'a>, n: Ref<'a>, pieces: &[Piece], pg: Page, ids: &mut dyn FnMut(Node) -> Node) -> bool {
    match pieces {
        [(was, Some(now))] => match (&was.kind, &now.kind) {
            (Kind::TextFrame(a), Kind::TextFrame(b)) if n.head() == "text" => {
                paragraph(e, n, a, b, pg);
                true
            }
            _ => one(e, n, was, now, pg, ids),
        },
        _ => {
            lines(e, n, pieces, pg);
            true
        }
    }
}

/// A text that reads upwards, whose lines are each a thing here: lines that were taken out, and a move of
/// all that are left.
fn lines<'a>(e: &mut Edits<'a>, n: Ref<'a>, pieces: &[Piece], pg: Page) {
    let moves: HashSet<Option<(i64, i64)>> = pieces.iter().filter_map(|(was, now)| Some(match (&was.kind, &(*now)?.kind) {
        (Kind::Text(a), Kind::Text(b)) => Some(step(pg, a.at, b.at)),
        _ => None,
    })).collect();
    let mut by = if let [Some(by)] = moves.into_iter().collect::<Vec<_>>()[..] { by } else { (0, 0) };
    let (said, at) = (n.word(0), n.find("at").map(|a| pg.ours((a.nm(0).unwrap_or(0), a.nm(1).unwrap_or(0)))));
    let mut left: Vec<&str> = said.trim_end_matches('\n').split('\n').collect();
    let full: Vec<usize> = (0..left.len()).filter(|&i| !left[i].trim().is_empty()).collect();
    if let (Some(at), Some((Item { kind: Kind::Text(first), .. }, _)), Some(old)) = (at, pieces.first(), n.arg(0))
        && full.len() == pieces.len() && pieces.iter().any(|p| p.1.is_none())
    {
        // An empty line in its place keeps the others in theirs, and the text ends at the last one.
        full.iter().zip(pieces).filter(|(_, p)| p.1.is_none()).for_each(|(&i, _)| left[i] = "");
        let count = left.len() as i64;
        while left.last().is_some_and(|l| l.trim().is_empty()) { left.pop(); }
        e.replace(old, &Node::Str(left.join("\n")));
        // How far the first line is above the place of the text, which goes with the number of lines.
        let pitch = if first.size > 0 { first.size } else { TEXT_H } * 3 / 2;
        let above = (first.at - at).rotated(-first.angle).y + pitch * full[0] as i64;
        let off = Point { x: 0, y: above - above * (left.len() as i64 - 1) / (count - 1).max(1) }.rotated(first.angle);
        let more = step(pg, at, at + off);
        by = (by.0 + more.0, by.1 + more.1);
    }
    shift(e, n, by);
}

fn frame_look(f: &TextFrame) -> Node {
    let side = match f.style.align {
        FrameAlign::Left => "left",
        FrameAlign::Centre => "",
        FrameAlign::Right => "right",
    };
    effects(f.size, &f.font, f.color, side)
}

fn paragraph<'a>(e: &mut Edits<'a>, n: Ref<'a>, a: &TextFrame, b: &TextFrame, pg: Page) {
    let corner = |f: &TextFrame| Point { x: f.a.x.min(f.b.x), y: f.a.y.max(f.b.y) };
    shift(e, n, step(pg, corner(a), corner(b)));
    if a.text != b.text && let Some(old) = n.arg(0) {
        e.replace(old, &Node::Str(b.text.clone()));
    }
    if let Some(l) = n.find("effects") { merge(e, l, &frame_look(a), &frame_look(b)) }
}

/// A cell of a table: only what it says.
pub(super) fn cell<'a>(e: &mut Edits<'a>, n: Ref<'a>, now: Option<&Item>) {
    let new = match now.map(|i| &i.kind) {
        Some(Kind::TextFrame(f)) => f.text.clone(),
        _ => String::new(),
    };
    if let Some(old) = n.arg(0) { e.replace(old, &Node::Str(new)) }
}

pub(super) fn image<'a>(e: &mut Edits<'a>, n: Ref<'a>, was: &Item, now: &Item, pg: Page) {
    if let (Kind::Image(a), Kind::Image(b)) = (&was.kind, &now.kind) && a.hash == b.hash && a.b - a.a == b.b - b.a {
        shift(e, n, step(pg, a.a, b.a));
    }
}

/// The classes that a directive gives.
fn classes(i: &Item) -> Vec<&str> {
    let Kind::ParameterSet(p) = &i.kind else { return vec![] };
    p.params.iter().filter(|q| q.name == "ClassName" && !q.value.is_empty()).map(|q| q.value.as_str()).collect()
}

/// The net classes on a label or directive, each a property of its own.
pub(super) fn label_class<'a>(e: &mut Edits<'a>, n: Ref<'a>, pieces: &[Piece], pg: Page) {
    for (was, now) in pieces {
        let (old, new) = (classes(was), now.map(classes).unwrap_or_default());
        if old.is_empty() || old == new {
            continue;
        }
        let on: Vec<Ref> = n.find_all("property").filter(|p| p.word(0) == "Netclass" && !p.word(1).is_empty()).collect();
        // KiCad lists them in order: those at the start and the end that are the same stay as they are.
        let start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let end = if new.len() > old.len() { 0 } else { old[start..].iter().rev().zip(new[start..].iter().rev()).take_while(|(a, b)| a == b).count() };
        let mut new = new[start..new.len() - end].iter();
        for &p in on.iter().take(old.len() - end).skip(start) {
            match new.next() {
                Some(class) => value(e, p, class),
                None => e.remove(p),
            }
        }
        if let Some(Kind::ParameterSet(set)) = now.map(|i| &i.kind) {
            new.for_each(|class| e.append(n, &net_class(class, set.at, pg)));
        }
    }
}

/// A directive: its place and its class.
pub(super) fn directive<'a>(e: &mut Edits<'a>, n: Ref<'a>, was: &Item, now: &Item, pg: Page) {
    let (Kind::ParameterSet(a), Kind::ParameterSet(b)) = (&was.kind, &now.kind) else { return };
    if a.at != b.at || a.angle != b.angle {
        shift(e, n, step(pg, a.at, b.at));
        if let Some(at) = n.find("at").filter(|_| a.angle != b.angle) {
            let to = nanometres(pg.p(b.at));
            place(e, at, to, crate::util::norm_angle(crate::util::quarter(b.angle) - 90.0));
        }
        for p in n.find_all("property").filter(|p| p.word(0) == "Netclass") { shift(e, p, step(pg, a.at, b.at)) }
    }
    label_class(e, n, &[(was, Some(now))], pg);
}

/// Which end of a port KiCad's label is at. `touches` says whether something is at a point.
pub(super) fn far_end(p: &Port, was: Option<bool>, touches: &dyn Fn(Point) -> bool) -> bool {
    let back = was.unwrap_or(false);
    let ends = port_ends(p);
    let on = |back: bool| touches(ends[usize::from(back)]);
    if !on(back) && on(!back) { !back } else { back }
}

/// Whether the label `n` of a port is at its far end.
pub(super) fn is_back(n: Ref) -> bool {
    n.find("at").and_then(|a| a.num(2)).is_some_and(|a| crate::util::quarter(a) >= 180.0)
}

pub(super) fn edit_port<'a>(e: &mut Edits<'a>, n: Ref<'a>, was: &Port, now: &Port, back: [bool; 2], pg: Page) {
    let (old, new) = (port(was, back[0], pg), port(now, back[1], pg));
    let (a, b) = (port_ends(was)[usize::from(back[0])], port_ends(now)[usize::from(back[1])]);
    if old.head() == new.head() && old.head() == Some(n.head()) {
        merge(e, n, &old, &new);
    } else {
        // Its other fields stay with it.
        let more = n.find_all("property").map(|p| p.to_node());
        e.replace(n, &identified(new, &n.value("uuid").unwrap_or_default()).children(more));
        return;
    }
    if let Some(p) = field(n, "Intersheetrefs") { shift(e, p, step(pg, a, b)) }
}

/// The drawn field of a label or sheet that is the text `was`, if it is one that is not in `used`.
pub(super) fn drawn_field<'a>(root: Ref<'a>, was: &Text, pg: Page, used: &mut HashSet<usize>) -> Option<Ref<'a>> {
    let heads = ["label", "global_label", "hierarchical_label", "directive_label", "netclass_flag", "sheet"];
    let there = |p: &Ref| p.find("at").is_some_and(|a| pg.ours((a.nm(0).unwrap_or(0), a.nm(1).unwrap_or(0))) == was.at);
    let says = |p: &Ref| was.text.ends_with(&*p.word(1)) || p.word(1).contains("${");
    let all = || root.lists().filter(|n| heads.contains(&n.head())).flat_map(|n| n.find_all("property"));
    let found = all().find(|p| !p.word(1).is_empty() && there(p) && says(p) && !used.contains(&p.range().start))?;
    used.insert(found.range().start);
    Some(found)
}

/// Write what was done to the drawn field `p` of a label or sheet.
pub(super) fn edit_field<'a>(e: &mut Edits<'a>, p: Ref<'a>, was: &Item, now: Option<&Item>, pg: Page) {
    let (Kind::Text(a), Some(Kind::Text(b))) = (&was.kind, now.map(|n| &n.kind)) else { return hide(e, p, true) };
    shift(e, p, step(pg, a.at, b.at));
    if a.text != b.text {
        let lead = format!("{}: ", p.word(0));
        let shown = p.flag("show_name");
        value(e, p, if shown { b.text.strip_prefix(&lead).unwrap_or(&b.text) } else { &b.text });
    }
    if let Some(l) = p.find("effects") {
        let look = |t: &Text, i: &Item| effects(t.size, &t.font, i.style.color, justify_str(t.justify));
        merge(e, l, &look(a, was), &look(b, now.unwrap_or(was)));
    }
}

/// A net label that KiCad has as a power symbol of its own sheet.
pub(super) fn local_power<'a>(e: &mut Edits<'a>, n: Ref<'a>, was: &Item, now: &Item, pg: Page) {
    let (Kind::NetLabel(a), Kind::NetLabel(b)) = (&was.kind, &now.kind) else { return };
    let by = step(pg, a.at, b.at);
    shift(e, n, by);
    n.find_all("property").for_each(|p| shift(e, p, by));
    if a.text != b.text && let Some(p) = field(n, "Value") {
        value(e, p, &escaped(&b.text));
    }
}

/// The title block of a sheet.
pub(super) fn title<'a>(e: &mut Edits<'a>, root: Ref<'a>, was: &[coppercraft_model::Param], now: &[coppercraft_model::Param]) {
    let t = root.find("title_block");
    let of = |p: &[coppercraft_model::Param], name: &str| coppercraft_model::param(p, name).unwrap_or("").to_string();
    let mut new = vec![];
    let mut removed = vec![];
    let mut added = false;
    for (name, head, k) in [("Title", "title", 0), ("Date", "date", 0), ("Revision", "rev", 0), ("Company", "company", 0), ("DocumentNumber", "comment", 1), ("DrawnBy", "comment", 2), ("CheckedBy", "comment", 3), ("Comment4", "comment", 4), ("Comment5", "comment", 5), ("Comment6", "comment", 6), ("Comment7", "comment", 7), ("Comment8", "comment", 8), ("Comment9", "comment", 9)] {
        let v = of(now, name);
        if of(was, name) == v {
            continue;
        }
        let old = t.and_then(|t| t.find_all(head).find(|c| k == 0 || c.word(0) == k.to_string()));
        if v.is_empty() {
            if let Some(old) = old {
                removed.push(old.range().start);
                e.remove(old);
            }
            continue;
        }
        let n = node(head);
        let n = if k > 0 { n.int(k).str(&v) } else { n.str(&v) };
        match (t, old) {
            (_, Some(old)) => e.replace(old, &n),
            (Some(t), None) => {
                e.append(t, &n);
                added = true;
            }
            (None, None) => new.push(n),
        }
    }
    if let Some(t) = t && !removed.is_empty() && !added && t.lists().all(|c| removed.contains(&c.range().start)) {
        e.remove(t);
    }
    if let (false, Some(before)) = (new.is_empty(), root.find("paper")) {
        e.insert_after(before, &node("title_block").children(new));
    }
}

/// Whether nothing was done to these.
pub(super) fn untouched(pieces: &[Piece]) -> bool {
    pieces.iter().all(|(was, now)| now.is_some_and(|n| same_look(was, n)))
}
