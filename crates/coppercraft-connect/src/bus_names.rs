//! Bus ranges, repeated channels' bus members and messages' positions.

use super::*;
use coppercraft_model::geom::{Rect, RectGrid};

/// The most nets of a bus that are listed. A wider range is a slip or a hostile file:
/// `D[0..999999999]` would fill the memory.
pub const MAX_BUS: u64 = 4096;

pub(super) fn bus_range(name: &str) -> Option<(&str, i64, i64, &str)> {
    let (prefix, rest) = name.split_once('[')?;
    let (range, suffix) = rest.split_once(']')?;
    let (first, last) = range.split_once("..")?;
    Some((prefix, first.trim().parse().ok()?, last.trim().parse().ok()?, suffix))
}

/// `D[0..7]` -> D0..D7 (and `D[7..0]` -> D7..D0); a name without a range, or with one
/// wider than [`MAX_BUS`], is itself.
pub fn expand(name: &str) -> Vec<String> {
    let Some((prefix, first, last, suffix)) = bus_range(name).filter(|r| r.1.abs_diff(r.2) < MAX_BUS) else { return vec![name.to_string()] };
    let indices: Vec<_> = if first <= last { (first..=last).collect() } else { (last..=first).rev().collect() };
    indices.into_iter().map(|index| format!("{prefix}{index}{suffix}")).collect()
}

/// A point as messages give it.
pub(super) fn at_mm(p: Point) -> String {
    format!("({:.2}mm, {:.2}mm)", to_mm(p.x), to_mm(p.y))
}

/// The member of `bus` that channel `ch` of a Repeat takes. Channel 3 takes member 3; when the bus
/// counts differently (D[0..3] for channels 1 to 4), the third takes the third.
pub(super) fn fan_member(bus: &str, ch: &channels::Repeat) -> Option<String> {
    let (prefix, a, b, suffix) = bus_range(bus)?;
    let within = |n: i64| (a.min(b)..=a.max(b)).contains(&n);
    let k = if within(ch.first) && within(ch.last) { ch.index.abs_diff(a) } else { ch.index.abs_diff(ch.first) };
    let index = if a <= b { a.checked_add_unsigned(k) } else { a.checked_sub_unsigned(k) };
    index.filter(|i| within(*i)).map(|i| format!("{prefix}{i}{suffix}"))
}

/// The net label that names what the `Repeat(port)` entry `e` of `ss` gives channel `ch` on the
/// symbol's own sheet: a member of the bus the entry is wired to. `None` for any other entry, and
/// for one that reaches no bus.
pub fn repeat_net(sheet: &coppercraft_model::sch::Sheet, ss: &SheetSymbol, e: &SheetEntry, ch: &channels::Repeat) -> Option<String> {
    let port = channels::repeat_port(&e.name)?;
    fan_member(&fan_bus(sheet, entry_point(ss, e), port)?, ch)
}

/// The range name of the bus a `Repeat(port)` entry at `at` reaches: on the bus itself, or through
/// a wire (and bus entry) that ends on it. Without a drawn way there, a bus named after the port.
pub(super) fn fan_bus(sheet: &coppercraft_model::sch::Sheet, at: Point, port: &str) -> Option<String> {
    let touch = |p: Point, line: &[Point]| line.windows(2).any(|w| on(p, w[0], w[1]));
    let of = |bus: bool| {
        let mut out: Vec<Vec<Point>> = vec![];
        for i in &sheet.items {
            match &i.kind {
                Kind::Bus { points, .. } if bus => out.push(points.clone()),
                Kind::Wire { points, .. } if !bus => out.push(points.clone()),
                Kind::BusEntry { a, b } if !bus => out.push(vec![*a, *b]),
                _ => {}
            }
        }
        out
    };
    // Everything joined end to end with the lines already in `net`.
    let flood = |lines: &[Vec<Point>], mut net: Vec<bool>| {
        let grid = RectGrid::from_entries(10_160_000, lines.iter().enumerate().filter_map(|(i, line)| {
            let first = line.first()?;
            let mut rect = Rect::new(*first, *first);
            line.iter().for_each(|p| rect.add(*p));
            Some((i, rect.inflate(1)))
        }).collect());
        let mut adj = vec![vec![]; lines.len()];
        for (i, line) in lines.iter().enumerate() {
            for p in [line.first(), line.last()].into_iter().flatten() {
                for j in grid.candidates_at(*p) {
                    if j != i && meet(line, &lines[j]) {
                        adj[i].push(j);
                        adj[j].push(i);
                    }
                }
            }
        }
        let mut todo: Vec<usize> = (0..lines.len()).filter(|&i| net[i]).collect();
        while let Some(j) = todo.pop() {
            for &i in &adj[j] {
                if !net[i] {
                    net[i] = true;
                    todo.push(i);
                }
            }
        }
        net
    };
    let (wires, buses) = (of(false), of(true));
    let mine = flood(&wires, wires.iter().map(|w| touch(at, w)).collect());
    let reached = |b: &Vec<Point>| touch(at, b) || wires.iter().zip(&mine).any(|(w, m)| *m && [w.first(), w.last()].into_iter().flatten().any(|p| touch(*p, b)));
    let mine = flood(&buses, buses.iter().map(reached).collect());
    let ranges: Vec<(&str, Point)> = sheet.items.iter().filter_map(|i| if let Kind::NetLabel(l) = &i.kind { bus_range(&l.text).map(|_| (l.text.as_str(), l.at)) } else { None }).collect();
    let on_mine = |p: Point| buses.iter().zip(&mine).any(|(b, m)| *m && touch(p, b));
    ranges.iter().find(|r| on_mine(r.1)).or_else(|| ranges.iter().find(|r| bus_range(r.0).is_some_and(|b| same(b.0, port) && b.3.is_empty()))).map(|r| r.0.to_string())
}

/// Whether an end of one line lies on the other.
fn meet(a: &[Point], b: &[Point]) -> bool {
    let ends = |x: &[Point], y: &[Point]| [x.first(), x.last()].into_iter().flatten().any(|p| y.windows(2).any(|w| on(*p, w[0], w[1])));
    ends(a, b) || ends(b, a)
}
