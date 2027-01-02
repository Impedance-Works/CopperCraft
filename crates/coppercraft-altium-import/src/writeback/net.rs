//! The last look at a document before it is written: it is read again, and each part and object the
//! design has there must be in it, but for those a warning says are left out. So a record that goes
//! though nobody deleted its object, or an object that no step wrote, stops the export instead of
//! being lost without a word.

use super::adding::kind_name;
use super::copper::Known;
use super::on_plane;
use super::sch::named;
use super::Report;
use crate::keepout;
use coppercraft_model::geom::Point;
use coppercraft_model::pcb::{self, Board, Edge, RegionKind};
use coppercraft_model::sch::{self, Shape, Sheet};
use coppercraft_model::{Id, Origin};
use std::collections::{BTreeSet, HashMap};

/// Two places this close are one: more than Altium's units and a turned part round off.
const NEAR: i64 = 1_000;

/// What kind of thing it is, the name of a part, and the place of anything else.
type Mark = (&'static str, String, Point);

struct Want {
    now: Mark,
    /// How the file had it. An edit that is not written leaves it so, which is not a loss.
    was: Option<Mark>,
    /// What to call it.
    say: String,
}

/// The things in `got` that are not taken yet, by kind, name and square of [`NEAR`].
struct Pile<'a>(HashMap<(&'static str, &'a str, i64, i64), Vec<Point>>);

impl<'a> Pile<'a> {
    fn of(got: &'a [Mark]) -> Self {
        let mut map: HashMap<_, Vec<Point>> = HashMap::with_capacity(got.len());
        for (kind, name, at) in got {
            map.entry((*kind, name.as_str(), at.x.div_euclid(NEAR), at.y.div_euclid(NEAR))).or_default().push(*at);
        }
        Pile(map)
    }

    /// Take the one nearest to `m`; false when none is near.
    fn take(&mut self, m: &'a Mark) -> bool {
        let (x, y) = (m.2.x.div_euclid(NEAR), m.2.y.div_euclid(NEAR));
        let squares = (x - 1..=x + 1).flat_map(|x| (y - 1..=y + 1).map(move |y| (m.0, m.1.as_str(), x, y)));
        let near = squares.flat_map(|k| self.0.get(&k).into_iter().flatten().enumerate().map(move |(i, p)| (p.distance(m.2), k, i))).min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((_, k, i)) = near.filter(|n| n.0 <= NEAR as f64) else { return false };
        self.0.get_mut(&k).map(|v| v.swap_remove(i)).is_some()
    }
}

/// The names of those in `wants` that `got` does not have, each of which stands for one only.
fn missing(wants: &[Want], got: &[Mark]) -> Vec<String> {
    let mut pile = Pile::of(got);
    let rest: Vec<&Want> = wants.iter().filter(|w| !pile.take(&w.now)).collect();
    rest.into_iter().filter(|w| !w.was.as_ref().is_some_and(|m| pile.take(m))).map(|w| w.say.clone()).collect()
}

fn on_sheet(kind: &sch::Kind) -> Option<Mark> {
    use sch::Kind;
    let what = match kind {
        Kind::Component(c) => return Some(("part", c.designator.clone(), Point::default())),
        Kind::Wire { .. } => "wire",
        Kind::Bus { .. } => "bus",
        Kind::BusEntry { .. } => "bus entry",
        Kind::Junction { .. } => "junction",
        Kind::NoErc { .. } => "no erc",
        Kind::NetLabel(_) => "net label",
        Kind::PowerPort(_) => "power port",
        Kind::Port(_) => "port",
        Kind::SheetSymbol(_) => "sheet symbol",
        Kind::HarnessConnector(_) => "harness connector",
        Kind::SignalHarness { .. } => "signal harness",
        Kind::Text(t) => return Some(("text", String::new(), t.at)),
        Kind::Shape(Shape::Text(t)) => return Some(("text", String::new(), t.at)),
        Kind::Shape(_) => "shape",
        Kind::TextFrame(_) => "text frame",
        Kind::ParameterSet(_) => "parameter set",
        Kind::CompileMask { .. } => "compile mask",
        Kind::Blanket(_) => "blanket",
        Kind::Image(_) => "image",
    };
    Some((what, String::new(), kind.anchor()?))
}

/// Compare `sheet` with `now`, its file as it will be read. `was` is what the file had for an item
/// that came from it, and `left` holds the items a warning speaks of.
pub(super) fn sheet<'a>(sheet: &Sheet, now: &Sheet, was: impl Fn(&sch::Item) -> Option<&'a sch::Item>, left: &BTreeSet<Id>, report: &mut Report) {
    let want = |i: &sch::Item| Some(Want { now: on_sheet(&i.kind)?, was: was(i).and_then(|w| on_sheet(&w.kind)), say: named(i) });
    // A directive on the edge of a blanket is read as the blanket's own.
    let mut blankets: Vec<Point> = now.items.iter().filter_map(|i| if let sch::Kind::Blanket(b) = &i.kind { Some(b.tag?.0) } else { None }).collect();
    let mut on_blanket = |i: &sch::Item| {
        let sch::Kind::ParameterSet(p) = &i.kind else { return false };
        blankets.iter().position(|b| b.distance(p.at) <= NEAR as f64).map(|k| blankets.swap_remove(k)).is_some()
    };
    let wants: Vec<Want> = sheet.items.iter().filter(|i| !left.contains(&i.id) && !on_blanket(i)).filter_map(|i| want(i)).collect();
    let got: Vec<Mark> = now.items.iter().filter_map(|i| on_sheet(&i.kind)).collect();
    report.missing.extend(missing(&wants, &got).into_iter().map(|what| format!("{what} ({})", sheet.file)));
}

/// An object of a board, of the part `of` or on its own. An outline has no first corner to go by,
/// so it is the lowest of its box.
fn on_board(i: &pcb::Item, of: Option<&pcb::Component>) -> Option<Mark> {
    let place = |p: Point| of.map_or(p, |c| c.placement.xf().apply(p));
    let low = |outline: &[Point]| {
        let corners = || outline.iter().map(|p| place(*p));
        Some(Point { x: corners().map(|p| p.x).min()?, y: corners().map(|p| p.y).min()? })
    };
    let at = match &i.kind {
        // Dimensions are not read from the file.
        pcb::Kind::Dimension(_) => return None,
        pcb::Kind::Region { polygon, .. } => low(&polygon.outline)?,
        pcb::Kind::Pour(p) => low(&p.outline)?,
        k => place(k.anchor()?),
    };
    Some((kind_name(&i.kind), String::new(), at))
}

/// An unboxed TrueType text made here, at the place its record gets: where its ink starts on the
/// baseline. One an older CopperCraft imported is there already, though it does not say so.
fn written_text(i: &pcb::Item, imported: u32) -> Option<pcb::Item> {
    let pcb::Kind::Text(t) = &i.kind else { return None };
    if i.origin.is_some() && imported < crate::pcb::BASELINE_REV {
        return None;
    }
    let at = coppercraft_shapes::font::altium_anchor(t);
    (at != t.at).then(|| pcb::Item { kind: pcb::Kind::Text(pcb::Text { at, ..t.clone() }), ..i.clone() })
}

/// Whether an object has a record of its own. A cutout made from a track or an arc shares that
/// one's, and the opening over a pad or a track is a number in a list.
fn own_record(i: &pcb::Item) -> bool {
    i.origin.as_ref().is_none_or(|o| o.stream != crate::mask::OPENINGS && (o.stream == "Regions6" || !matches!(i.kind, pcb::Kind::Region { kind: RegionKind::Cutout, .. })))
}

/// Everything on a board as it is matched, with its origin.
fn all(b: &Board) -> impl Iterator<Item = (&pcb::Item, Option<&pcb::Component>)> {
    let free = b.items.iter().chain(&b.shelved).map(|i| (&**i, None));
    free.chain(b.components.iter().flat_map(|c| c.footprint.items.iter().map(move |i| (i, Some(&**c)))))
}

/// The mark of a part. One without a designator is read with a made-up one.
fn part(c: &pcb::Component) -> Mark {
    ("part", if c.designator.is_empty() || c.designator.starts_with("U?") { "U?".into() } else { c.designator.clone() }, Point::default())
}

/// [`sheet`] for a board, which is written as `known` says. `was` is the board as its file had it.
pub(super) fn board(board: &Board, now: &Board, was: &Board, file: &str, known: &Known, left: &BTreeSet<Id>, report: &mut Report) {
    let key = |o: &Option<Origin>| o.as_ref().filter(|o| o.file == file).map(|o| (o.stream.clone(), o.index));
    let old: HashMap<_, Mark> = was.components.iter().filter_map(|c| Some((key(&c.origin)?, part(c)))).chain(all(was).filter_map(|(i, c)| Some((key(&i.origin)?, on_board(i, c)?)))).collect();
    let before = |o: &Option<Origin>| key(o).and_then(|k| old.get(&k).cloned());
    let parts: Vec<Want> = board.components.iter().filter(|c| !left.contains(&c.id)).map(|c| Want { now: part(c), was: before(&c.origin), say: if c.designator.is_empty() { "a part without a designator".into() } else { c.designator.clone() } }).collect();
    let mut gone = missing(&parts, &now.components.iter().map(|c| part(c)).collect::<Vec<_>>());
    // All that such a part has is missing too.
    let whole = |c: Option<&pcb::Component>| c.is_none_or(|c| !left.contains(&c.id) && !gone.contains(&c.designator));
    let say = |i: &pcb::Item, c: Option<&pcb::Component>, at: Point| {
        let of = c.map(|c| format!(" of {}", c.designator)).unwrap_or_default();
        let kind = kind_name(&i.kind);
        format!("{} {kind}{of} at {:.2}, {:.2} mm", if kind == "arc" { "an" } else { "a" }, at.x as f64 / 1e6, at.y as f64 / 1e6)
    };
    // What cuts an internal plane of a new file is made for it and is no object of the design.
    let cuts = |i: &pcb::Item| known.negative && on_plane(&i.kind).is_some();
    let wants: Vec<Want> = all(board).filter(|(i, c)| !left.contains(&i.id) && own_record(i) && !cuts(i) && whole(*c)).filter_map(|(i, c)| {
        let now = if let Some(t) = written_text(i, board.imported) { on_board(&t, c) } else if known.keepouts.contains(&i.id) { on_board(&pcb::Item { kind: keepout::read(i.kind.clone(), true, board.imported >= crate::pcb::KEEPOUT_ARC_REV), ..i.clone() }, c) } else { on_board(i, c) }?;
        Some(Want { was: before(&i.origin), say: say(i, c, now.2), now })
    }).collect();
    // A cutout drawn as a region is one of the board's own when it is read.
    let ring = |c: &Vec<Edge>| {
        let corners = || c.iter().filter_map(|e| if let Edge::Line { a, .. } = e { Some(*a) } else { None });
        Some(("region", String::new(), Point { x: corners().map(|p| p.x).min()?, y: corners().map(|p| p.y).min()? }))
    };
    let got: Vec<Mark> = all(now).filter_map(|(i, c)| on_board(i, c)).chain(now.cutouts.iter().filter_map(ring)).collect();
    gone.extend(missing(&wants, &got));
    report.missing.extend(gone.into_iter().map(|what| format!("{what} ({file})")));
    let texts: Vec<String> = all(board).filter(|(i, _)| i.net.is_some()).filter_map(|(i, _)| if let pcb::Kind::Text(t) = &i.kind { Some(format!("\"{}\"", t.text)) } else { None }).collect();
    if !texts.is_empty() {
        report.warnings.push(format!("{file}: the net of text {} is not read from Altium's files, where a text has none: it stays in CopperCraft only", texts.join(", ")));
    }
}
