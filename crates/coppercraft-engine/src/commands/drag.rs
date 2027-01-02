//! Dragging that keeps connections, as Altium's drag: wire ends follow a part's pins on a sheet;
//! track ends follow pads, vias and tracks on a board; one track dragged on its own slides
//! square to itself and its neighbours stretch along their own lines so corners keep their angle.

use super::follow::Held;
use super::{Len, P, Targets, board_mut, reflect, targets, transform};
use crate::{Command, Error, Result, Sel, Session, params};
use coppercraft_model::geom::{Point, pt};
use coppercraft_model::{Id, pcb, sch};
use serde::Deserialize;
use serde_json::json;

pub fn all() -> Vec<&'static Command> {
    vec![&SCH_DRAG, &PCB_DRAG]
}

#[derive(Deserialize)]
struct DragArgs {
    #[serde(flatten)]
    t: Targets,
    dx: Len,
    dy: Len,
    /// `shove` pushes other nets' tracks and vias out of the way (Push Obstacles).
    #[serde(default)]
    mode: Option<coppercraft_route::Mode>,
    /// Take the other half of a differential pair along.
    #[serde(default = "yes")]
    pair: bool,
}

const fn yes() -> bool {
    true
}

pub(super) fn on_segment(q: Point, (a, b): (Point, Point)) -> bool {
    coppercraft_model::geom::distance_to_segment(q, a, b) < 1.0
}

/// The point of the path `points` closest to `q`.
pub(super) fn nearest_on(points: &[Point], q: Point) -> Point {
    let on = points.windows(2).map(|w| {
        let (a, ab) = (w[0], w[1] - w[0]);
        let len = ab.dot(ab) as f64;
        let t = if len == 0.0 { 0.0 } else { ((q - a).dot(ab) as f64 / len).clamp(0.0, 1.0) };
        a + pt((ab.x as f64 * t).round() as i64, (ab.y as f64 * t).round() as i64)
    });
    on.min_by(|a, b| q.distance(*a).total_cmp(&q.distance(*b))).unwrap_or(q)
}

#[derive(Deserialize)]
struct SchDragArgs {
    #[serde(flatten)]
    t: Targets,
    #[serde(default)]
    dx: Option<Len>,
    #[serde(default)]
    dy: Option<Len>,
    /// Turn counter-clockwise (degrees) about `about` instead of moving.
    angle: Option<f64>,
    /// Flip about `about`: "x" swaps left and right, "y" top and bottom.
    mirror: Option<String>,
    about: Option<P>,
    /// Set two-pin parts in line with the wire they land on.
    #[serde(default)]
    inline: bool,
}

/// A component or board object whose Properties Locked box is ticked stays where it is until it is unticked.
pub(super) fn refuse_locked(s: &Session, items: &[Sel]) -> Result<()> {
    let mut held: std::collections::HashMap<usize, std::collections::HashSet<Id>> = Default::default();
    for &sel in items {
        if let Some(name) = locked_part(s, sel) {
            return Err(locked_error(&name));
        }
        let Sel::Board { board, id } = sel else { continue };
        let Some(b) = s.project.boards.get(board).map(|x| &**x) else { continue };
        if let Some(c) = b.components.iter().find(|c| c.id.0 == id) {
            if c.locked {
                return Err(Error::Refused(format!("{0} is locked; unlock it first with pcb.unlock {{\"designators\": [\"{0}\"]}}", c.designator)));
            }
        } else if held.entry(board).or_insert_with(|| b.locked_ids()).contains(&Id(id)) {
            return Err(super::locked_item_error(b, Id(id)));
        }
    }
    Ok(())
}

pub(super) fn locked_error(designator: &str) -> Error {
    Error::Refused(format!("{designator} is locked (untick Locked in its Properties, or sch.set_property locked false, to move, rotate or mirror it)"))
}

/// The designator of the schematic part `sel` when its Locked box is ticked.
pub(super) fn locked_part(s: &Session, sel: Sel) -> Option<String> {
    let Sel::Sheet { sheet, id } = sel else { return None };
    match &s.project.sheets.get(sheet)?.items.iter().find(|i| i.id == Id(id))?.kind {
        sch::Kind::Component(c) if c.attrs.locked => Some(c.designator.clone()),
        _ => None,
    }
}

cmd!(SCH_DRAG, "sch.drag", "Drag", "Move `items` (or the selection) by dx, dy, dragging the ends of wires, buses and signal harnesses attached to moved pins, ports, sheet entries and harness connectors, and of wires teed onto a moved wire, so they stay square. Where a part, wire, net label, power port, port, No ERC or directive sat straight on a pin, power port, port or entry with no wire to stretch, a new wire is added so it stays connected. Net labels, No ERC markers, parameter set directives and junctions on a moved pin, or on a wire that moves or stretches, stay on it, except that a net label or junction also on a wire that stays is left there. With `angle` (degrees counter-clockwise) or `mirror` (\"x\" swaps left and right, \"y\" top and bottom) about `about` it turns or flips them instead, the wires still following, as Space, X and Y do in the middle of a drag. With `inline` true a two-pin part that lands on a wire with both pins sits in line with it, as in sch.place.part, and `wires_split` says which wire was cut.", edits: true,
    example: json!({"dx": "100mil", "dy": 0}),
    run: |s, v| {
        let a: SchDragArgs = params("sch.drag", v)?;
        let c = a.about.map(P::pt).unwrap_or_default();
        let (horiz, angle) = match a.mirror.as_deref() {
            None => (None, a.angle.unwrap_or(0.0)),
            Some("x") => (Some(true), 0.0),
            Some("y") => (Some(false), 0.0),
            Some(other) => return Err(Error::Refused(format!("mirror `{other}` is not x or y (x swaps left and right)"))),
        };
        if (a.angle.is_some() || horiz.is_some()) && a.about.is_none() {
            return Err(Error::Refused("a turn or flip needs `about`, the point it turns about (for example the middle of the part)".into()));
        }
        let d = pt(a.dx.map_or(0, |l| l.0), a.dy.map_or(0, |l| l.0));
        let f = move |p: Point| match horiz {
            Some(true) => pt(2 * c.x - p.x, p.y) + d,
            Some(false) => pt(p.x, 2 * c.y - p.y) + d,
            None if angle != 0.0 => (p - c).rotated(angle) + c + d,
            None => p + d,
        };
        let items = targets(s, a.t)?;
        refuse_locked(s, &items)?;
        let (before, mut out) = (s.project.clone(), json!({"moved": items.len()}));
        let held = Held::of(s, &items);
        let links = held.links(s, &f);
        for sel in &items {
            if let Some(swap_x) = horiz {
                reflect(s, *sel, &f, swap_x)?;
            } else {
                transform(s, *sel, &f, angle)?;
            }
        }
        let (stretched, followed) = held.follow(s, &links, &f, angle)?;
        super::inline::landed(s, &before, &items, a.inline, &mut out)?;
        // Part text follows the part and steps clear of anything it now sits on.
        for sel in &items {
            let Sel::Sheet { sheet, id } = *sel else { continue };
            if let Some(sh) = s.project.sheets.get_mut(sheet) {
                super::labels::tidy_sheet(sh, Some(&[Id(id)]), false, &mut vec![], &mut vec![]);
            }
        }
        (out["wires_stretched"], out["wires_added"], out["followed"]) = (json!(stretched), json!(links.len()), json!(followed));
        Ok(out)
    });

/// Where the lines a+t*r and c+u*q cross, or None when parallel.
pub(super) fn cross_point(a: Point, r: Point, c: Point, q: Point) -> Option<Point> {
    let den = r.cross(q) as f64;
    if den == 0.0 {
        return None;
    }
    let t = (c - a).cross(q) as f64 / den;
    Some(pt(a.x + (r.x as f64 * t).round() as i64, a.y + (r.y as f64 * t).round() as i64))
}

/// Copper that track and arc ends can be plugged into: a pad, a via or the end of a line.
pub(super) struct Port {
    pub(super) at: Point,
    net: Option<pcb::NetId>,
    from: pcb::Layer,
    to: pcb::Layer,
    pad: Option<pcb::Pad>,
    /// Nothing farther from `at` than this, in x or in y, is in the port.
    pub(super) reach: i64,
}

/// Rounding between an arc's end and the track that meets it.
pub(super) const TOUCH: i64 = 2;

pub(super) fn same_net(a: Option<pcb::NetId>, b: Option<pcb::NetId>) -> bool {
    a.is_none() || b.is_none() || a == b
}

impl Port {
    fn line_end(at: Point, net: Option<pcb::NetId>, layer: pcb::Layer) -> Port {
        Port { at, net, from: layer, to: layer, pad: None, reach: TOUCH }
    }

    /// The pad or via `item` of the board, if it is one.
    fn of(kind: &pcb::Kind, net: Option<pcb::NetId>) -> Option<Port> {
        match kind {
            pcb::Kind::Via(v) => Some(Port { at: v.at, net, from: v.from, to: v.to, pad: None, reach: v.diameter / 2 }),
            pcb::Kind::Pad(p) => {
                let size = [p.mid, p.bottom].into_iter().flatten().fold(p.size, |a, (_, b)| pt(b.x.max(a.x), b.y.max(a.y)));
                Some(Port { at: p.at, net: p.net.or(net), from: p.layer, to: p.layer, pad: Some(p.clone()), reach: size.x.max(size.y) })
            }
            _ => None,
        }
    }

    fn on(&self, layer: pcb::Layer) -> bool {
        use pcb::Layer as L;
        match (self.from, self.to, layer) {
            (L::MultiLayer, _, L::Copper(_)) => true,
            (L::Copper(f), L::Copper(t), L::Copper(n)) => (f.min(t)..=f.max(t)).contains(&n),
            (f, t, l) => l == f || l == t,
        }
    }

    /// Whether anything on `layer` of `net` could be plugged into this.
    pub(super) fn reaches(&self, layer: pcb::Layer, net: Option<pcb::NetId>) -> bool {
        self.on(layer) && same_net(self.net, net)
    }

    /// Whether an end at `q` on `layer` of `net` is plugged into this.
    pub(super) fn holds(&self, layer: pcb::Layer, net: Option<pcb::NetId>, q: Point) -> bool {
        let off = q - self.at;
        if off.x.abs() > self.reach || off.y.abs() > self.reach || !self.on(layer) || !same_net(self.net, net) {
            return false;
        }
        if off.x.abs() <= TOUCH && off.y.abs() <= TOUCH {
            return true;
        }
        match &self.pad {
            Some(p) => in_pad(p, layer, q),
            None => self.at.distance(q) <= self.reach as f64,
        }
    }
}

/// Whether `q` is on the copper of pad `p` on `layer`. Below the top layer either of the pad's
/// inner and bottom shapes counts, as the layer alone does not say which of the two it is.
fn in_pad(p: &pcb::Pad, layer: pcb::Layer, q: Point) -> bool {
    let top = (p.shape, p.size);
    if p.layer == pcb::Layer::MultiLayer && layer != pcb::Layer::Copper(0) {
        [p.mid, p.bottom].into_iter().any(|s| in_shape(p, s.unwrap_or(top), q))
    } else {
        in_shape(p, top, q)
    }
}

/// Whether `q` is inside `shape` drawn at pad `p`'s place and angle.
fn in_shape(p: &pcb::Pad, (shape, size): (pcb::PadShape, Point), q: Point) -> bool {
    let (sin, cos) = (-p.angle).to_radians().sin_cos();
    let v = q - p.at;
    let x = (v.x as f64 * cos - v.y as f64 * sin).abs();
    let y = (v.x as f64 * sin + v.y as f64 * cos).abs();
    let (hw, hh) = (size.x as f64 / 2.0, size.y as f64 / 2.0);
    let m = hw.min(hh);
    let r = match shape {
        pcb::PadShape::Round => m,
        pcb::PadShape::RoundRect(pct) => f64::from(pct.min(100)) / 100.0 * m,
        _ => 0.0,
    };
    x <= hw + 0.5 && y <= hh + 0.5 && (x - (hw - r)).max(0.0).hypot((y - (hh - r)).max(0.0)) <= r + 0.5 && (shape != pcb::PadShape::Octagon || hw - x + hh - y >= m / 2.0)
}

/// The pads and vias of the board, footprints' included, leaving out the items `but`.
pub(super) fn ports(b: &pcb::Board, but: &[u64]) -> Vec<Port> {
    let mut out: Vec<Port> = b.items.iter().filter(|i| !but.contains(&i.id.0)).filter_map(|i| Port::of(&i.kind, i.net)).collect();
    for c in b.components.iter().filter(|c| !but.contains(&c.id.0)) {
        out.extend(part_ports(b, c));
    }
    out
}

fn part_ports<'a>(b: &pcb::Board, c: &'a pcb::Component) -> impl Iterator<Item = Port> + 'a {
    let (pl, flip) = (c.placement.xf(), b.flip());
    c.footprint.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Pad(_) | pcb::Kind::Via(_))).filter_map(move |i| Port::of(&super::convert::placed(&i.kind, &pl, flip, ""), i.net))
}

/// Whether `q` lies on the drawn line of `arc`.
pub(super) fn on_arc(arc: &coppercraft_model::geom::Arc, q: Point) -> bool {
    let near = |p: Point| (p.x - q.x).abs() <= TOUCH && (p.y - q.y).abs() <= TOUCH;
    let v = q - arc.centre;
    near(arc.start_point()) || near(arc.end_point()) || ((arc.centre.distance(q) - arc.radius as f64).abs() <= TOUCH as f64 && arc.covers((v.y as f64).atan2(v.x as f64).to_degrees()))
}

/// The tracks and arcs on `layer` of `net`, by index.
pub(super) fn wiring(b: &pcb::Board, layer: pcb::Layer, net: Option<pcb::NetId>) -> Vec<usize> {
    b.items.iter().enumerate().filter(|(_, i)| same_net(i.net, net) && matches!(&i.kind, pcb::Kind::Track { layer: l, .. } | pcb::Kind::Arc { layer: l, .. } if *l == layer)).map(|i| i.0).collect()
}

/// The place farthest from `far` where shortening or turning the track `far`-`end` to `far`-`x`
/// would leave behind something joined to it: the end of a track or arc of `wiring` less `but`, or
/// one of `lands`. None when nothing is.
pub(super) fn left_off(b: &pcb::Board, wiring: &[usize], lands: &[&Port], but: &[usize], layer: pcb::Layer, (far, end): (Point, Point), x: Point) -> Option<Point> {
    let ends = wiring.iter().filter(|j| !but.contains(j)).filter_map(|&j| match &b.items[j].kind {
        pcb::Kind::Track { a, b, .. } => Some([*a, *b]),
        pcb::Kind::Arc { arc, .. } => Some([arc.start_point(), arc.end_point()]),
        _ => None,
    });
    let lost = ends.flatten().filter(|&q| q != end && on_segment(q, (far, end)) && !on_segment(q, (far, x)));
    let on = lands.iter().filter(|p| !p.holds(layer, None, nearest_on(&[far, x], p.at))).map(|p| (p, nearest_on(&[far, end], p.at))).filter(|(p, q)| p.holds(layer, None, *q)).map(|(_, q)| q);
    lost.chain(on).max_by(|p, q| far.distance(*p).total_cmp(&far.distance(*q)))
}

cmd!(PCB_DRAG, "pcb.drag", "Drag", "Move `items` (or the selection) by dx, dy keeping connections: track ends of the same net and layer on moved pads, vias and tracks follow, as do arcs and a via in a moved pad, and ends of picked tracks on copper that stays get a piece to where they went, whatever order the items were picked in; a track left with both ends at one point goes, unless it was a dot before the drag. One track alone slides square to itself: its neighbours stretch and shrink along their own lines, one that is used up makes way for a straight piece to the pad at 45 degrees to the dragged track, and whatever is joined to it stays joined. A rounded corner at its end (an arc between it and one other track, smooth at both) moves along that track and keeps its radius, or gets a smaller one before it stops the drag; `round_corners` says so. The track beside it that is the other half of its differential pair moves with it, the gap and widths kept, unless `pair` is false; length matching bumps (where one half goes round while the other runs straight on) move along whole; a via of a pair takes the other one along, the same distance apart, the tracks on both following, unless `pair` is false, and both stop where either runs out of room; dragging a crest of a coupled U-shaped bump moves both crests' heights together with their feet fixed, and `length_delta` gives each dragged net's length change in nm. Such a drag ends for both halves at the first via, pad or branch on either, and stops short where a corner reaches a bump. Unless `mode` is \"ignore\", a drag of one track or of parts of a pair also stops short where it would come too close to other copper or narrow the gap of the pair; `note` says why. A drag that moves nothing says why in `note` too. With `mode` \"shove\" (Push Obstacles) other nets' tracks and vias in the way are pushed aside ahead of the drag, keeping the clearance rules and, when the partner of a dragged pair half is pushed, the pair's gap rule or the gap they had before, whichever is less; the drag is refused, naming it, when a pad, a part or the board edge is in the way, or when dragged tracks and vias of different nets would end up too close to each other and there is no way round. Dragging a part also moves its designator, when that was clear before and now lies on another part or on pads, to a clear spot beside the part, keeping its size and reading direction, unless it was placed by hand; one already crowded, or with no clear spot, stays where it is. A locked board object in `items` refuses to move, naming it, and locked copper in the way is not pushed.", edits: true,
    example: json!({"dx": "0.5mm", "dy": 0}),
    run: |s, v| {
        let a: DragArgs = params("pcb.drag", v)?;
        let d = pt(a.dx.0, a.dy.0);
        let mut items = super::bare::with_openings(s, targets(s, a.t)?);
        items.sort_by_key(|i| pick_key(*i));
        if let Some(out) = super::tuning::slide_moved(s, &items, d)? {
            return Ok(out);
        }
        let boards: std::collections::BTreeSet<usize> = items.iter().filter_map(|i| if let Sel::Board { board, .. } = i { Some(*board) } else { None }).collect();
        refuse_locked(s, &items)?;
        let mut locked_before: Vec<(usize, Id, pcb::Kind)> = vec![];
        for &board in &boards {
            if let Some(b) = s.project.boards.get(board) {
                let locked = b.locked_ids();
                locked_before.extend(b.items.iter().filter(|i| locked.contains(&i.id)).map(|i| (board, i.id, i.kind.clone())));
            }
        }
        let before: Vec<_> = if a.mode == Some(coppercraft_route::Mode::Shove) { boards.iter().filter_map(|&b| Some((b, s.project.boards.get(b)?.clone()))).collect() } else { vec![] };
        let had: Vec<_> = boards.iter().filter_map(|&bi| Some((bi, dots(s.project.boards.get(bi)?)))).collect();
        use super::drag_track::Check;
        let check = match a.mode {
            Some(coppercraft_route::Mode::Ignore) => Check::No,
            Some(coppercraft_route::Mode::Shove) => Check::Fixed,
            _ => Check::All,
        };
        let mut parts: std::collections::BTreeMap<usize, Vec<Id>> = Default::default();
        for sel in &items {
            let Sel::Board { board, id } = *sel else { continue };
            if s.project.boards.get(board).is_some_and(|b| b.components.iter().any(|c| c.id == Id(id))) {
                parts.entry(board).or_default().push(Id(id));
            }
        }
        // A designator already on something before the drag is where its designer put it.
        for (board, moved) in &mut parts {
            let b = &s.project.boards[*board];
            let crowded = super::silk::crowded_among(b, moved);
            moved.retain(|id| !crowded.contains(id));
        }
        let mut out = drag_board(s, &items, d, a.pair, check)?;
        let mut now: std::collections::HashMap<(usize, Id), &pcb::Kind> = Default::default();
        for &board in &boards {
            now.extend(s.project.boards.get(board).into_iter().flat_map(|b| &b.items).map(|i| ((board, i.id), &i.kind)));
        }
        if let Some(&(board, id, _)) = locked_before.iter().find(|(board, id, kind)| now.get(&(*board, *id)) != Some(&kind)) {
            let b = s.project.boards.get(board).ok_or_else(|| Error::Refused(format!("no board {board}")))?;
            return Err(super::locked_item_error(b, id));
        }
        let mut pushed = 0;
        for (b, was) in &before {
            // Tracks that stretch with a part may cross: a part is often put down before it is routed.
            let apart = items.iter().any(|i| matches!(i, Sel::Board { board, id } if board == b && was.items.iter().any(|t| t.id == Id(*id))));
            pushed += super::drag_push::push_changed(s, *b, was, d, apart, out["bumps"].is_number() || out["round_corners"] == true)?;
        }
        if !before.is_empty() {
            out["pushed"] = json!(pushed);
        }
        for (board, moved) in parts {
            super::silk::clear_crowded(board_mut(s, board)?, &moved);
        }
        if d != Point::ZERO && out["moved"].as_u64() != Some(0) {
            tidy_empty(s, &had);
        }
        Ok(out)
    });

/// Slide one track, or a differential pair picked by one or both of its halves; None when `items` are
/// anything else. `pairs` are those of the board, none when the other half of one is to stay.
fn drag_beside(s: &mut Session, items: &[Sel], d: Point, pairs: &super::drag_track::Pairs, check: super::drag_track::Check) -> Result<Option<serde_json::Value>> {
    use super::drag_track::{Dragging, NO_ROOM, bumpy, crests, drag_tracks, partner};
    if let [Sel::Board { board, id }, rest @ ..] = items
        && rest.len() < 2
        && let Some(b) = s.project.boards.get(*board)
        && let Some(i) = b.items.iter().position(|i| i.id == Id(*id) && matches!(i.kind, pcb::Kind::Track { .. }))
    {
        let lands = ports(b, &[]);
        let others: Vec<usize> = rest.iter().filter_map(|r| b.items.iter().position(|t| *r == Sel::Board { board: *board, id: t.id.0 })).collect();
        // Both crests of a coupled length matching bump change height together.
        if others.len() == rest.len() && let Some((name, what)) = crests(b, pairs, &lands, &[&[i][..], &others].concat()) {
            let mut out = match what {
                Ok(pair) => {
                    let mut out = drag_tracks(s, *board, Dragging::Tracks(&pair.items), &lands, d, (check, true), pairs)?;
                    out["bumps"] = json!(2);
                    out
                }
                Err(why) => json!({"moved": 0, "note": why}),
            };
            out["pair"] = json!(name);
            return Ok(Some(out));
        }
        // Both halves go with the length matching bumps on them, whatever of them was picked.
        if others.len() == rest.len() && let Some((name, what)) = bumpy(b, pairs, &lands, &[&[i][..], &others].concat()) {
            let mut out = match what {
                Ok(whole) => {
                    let mut out = drag_tracks(s, *board, Dragging::Whole(&whole), &lands, d, (check, false), pairs)?;
                    out["bumps"] = json!(whole.bumps());
                    out
                }
                Err(why) => json!({"moved": 0, "note": why}),
            };
            out["pair"] = json!(name);
            return Ok(Some(out));
        }
        // A pair's other half comes along, whether it was picked too or not.
        match partner(b, pairs, &lands, i) {
            Some(half) if rest.iter().all(|r| *r == Sel::Board { board: *board, id: half.id }) => {
                let mut out = drag_tracks(s, *board, Dragging::Tracks(&[*id, half.id]), &lands, d, (check, false), pairs)?;
                // No room for the two at their gap: the one that was picked moves alone.
                if out["note"] == NO_ROOM && rest.is_empty() {
                    return drag_tracks(s, *board, Dragging::Tracks(&[*id]), &lands, d, (check, false), pairs).map(Some);
                }
                out["pair"] = json!(half.name);
                return Ok(Some(out));
            }
            _ if rest.is_empty() => return drag_tracks(s, *board, Dragging::Tracks(&[*id]), &lands, d, (check, false), pairs).map(Some),
            _ => {}
        }
    }
    Ok(None)
}

/// A stable place in the pick order, so the same picks drag alike whatever their order.
fn pick_key(i: Sel) -> (u8, usize, u64, u64) {
    match i {
        Sel::Board { board, id } => (0, board, id, 0),
        Sel::Part { board, id, item } => (1, board, id, item),
        Sel::Sheet { sheet, id } => (2, sheet, id, 0),
    }
}

/// The zero-length tracks of `b`.
pub(super) fn dots(b: &pcb::Board) -> std::collections::HashSet<Id> {
    b.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Track { a, b, .. } if a == b)).map(|i| i.id).collect()
}

/// Remove the tracks the drag left with both ends at one point. A dot of copper that was there
/// before is someone's, and stays, moved or not.
fn tidy_empty(s: &mut Session, had: &[(usize, std::collections::HashSet<Id>)]) {
    for (bi, had) in had {
        let Some(b) = s.project.boards.get_mut(*bi) else { continue };
        let made: std::collections::HashSet<_> = dots(b).difference(had).copied().collect();
        if !made.is_empty() {
            b.items.retain(|i| !made.contains(&i.id));
        }
    }
}

/// Drag board `items` by `d`, keeping connections.
fn drag_board(s: &mut Session, items: &[Sel], d: Point, pair: bool, check: super::drag_track::Check) -> Result<serde_json::Value> {
    if items.iter().any(|i| matches!(i, Sel::Sheet { .. })) {
        return Err(Error::Refused("pcb.drag moves board objects only: use sch.drag for schematic items, or edit.move for both".into()));
    }
    // Picked in any order is the same drag.
    let mut order = items.to_vec();
    order.sort_by_key(|i| pick_key(*i));
    let items = order.as_slice();
    // Looked up once: that takes a while on a board of many nets.
    let pairs = match items {
        [Sel::Board { board, .. }] | [Sel::Board { board, .. }, _] if pair => s.project.boards.get(*board).map(|b| super::drag_track::Pairs::of(b)).unwrap_or_default(),
        _ => super::drag_track::Pairs::default(),
    };
    let mut out = drag_beside(s, items, d, &pairs, check)?;
    // A via of a pair takes the other one along.
    if out.is_none()
        && !pairs.is_empty()
        && let [Sel::Board { board, .. }, ..] = items
        && let picks = items.iter().filter_map(|i| if let Sel::Board { board: b, id } = i { (b == board).then_some(Id(*id)) } else { None }).collect::<Vec<_>>()
        && picks.len() == items.len()
    {
        out = super::drag_track::drag_vias(s, *board, &pairs, &picks, d, check)?;
    }
    if out.is_none()
        && !pairs.is_empty()
        && check != super::drag_track::Check::No
        && let [Sel::Board { board, .. }, ..] = items
        && let picks = items.iter().filter_map(|i| if let Sel::Board { board: b, id } = i { (b == board).then_some(Id(*id)) } else { None }).collect::<Vec<_>>()
        && picks.len() == items.len()
        && let Some(found) = super::drag_track::drag_loose(s, *board, &pairs, &picks, d, check, |s, d| drag_all(s, items, d))?
    {
        out = Some(found);
    }
    match out {
        Some(out) => Ok(out),
        None => drag_all(s, items, d),
    }
}

/// Move all of `items` by `d`, what is joined to them following.
fn drag_all(s: &mut Session, items: &[Sel], d: Point) -> Result<serde_json::Value> {
    // Every place a track may be plugged into, before it moves.
    let mut moving: Vec<(usize, Port)> = vec![];
    for sel in items {
        let Sel::Board { board, id } = *sel else { continue };
        let Some(b) = s.project.boards.get(board) else { continue };
        if let Some(c) = b.components.iter().find(|c| c.id == Id(id)) {
            moving.extend(part_ports(b, c).map(|p| (board, p)));
        } else if let Some(i) = b.items.iter().find(|i| i.id == Id(id)) {
            match &i.kind {
                pcb::Kind::Track { layer, a, b, .. } => moving.extend([*a, *b].map(|q| (board, Port::line_end(q, i.net, *layer)))),
                pcb::Kind::Arc { layer, arc, .. } => moving.extend([arc.start_point(), arc.end_point()].map(|q| (board, Port::line_end(q, i.net, *layer)))),
                k => moving.extend(Port::of(k, i.net).map(|p| (board, p))),
            }
        }
    }
    // Asked for every item of the board, so not searched for in `items` each time.
    let picked: std::collections::HashSet<(usize, u64)> = items.iter().filter_map(|i| if let Sel::Board { board, id } = *i { Some((board, id)) } else { None }).collect();
    let selected = |board: usize, id: Id| picked.contains(&(board, id.0));
    let one_via = super::drag_via::Before::of(s, items);
    // A via in a moved pad of its own net goes with it, and so does what ends on the via.
    let mut carried: Vec<(usize, Id)> = vec![];
    let boards: std::collections::BTreeSet<usize> = moving.iter().map(|e| e.0).collect();
    for &bi in &boards {
        let Some(b) = s.project.boards.get(bi) else { continue };
        let mut vias = vec![];
        for item in b.items.iter().filter(|i| !selected(bi, i.id)) {
            let pcb::Kind::Via(v) = &item.kind else { continue };
            let Some(via) = Port::of(&item.kind, item.net) else { continue };
            if moving.iter().any(|(pb, p)| *pb == bi && p.pad.as_ref().is_some_and(|pad| same_net(p.net, item.net) && (pad.layer == pcb::Layer::MultiLayer || via.on(pad.layer)) && v.at.distance(p.at) <= p.reach as f64 && in_pad(pad, pad.layer, v.at))) {
                carried.push((bi, item.id));
                vias.push((bi, via));
            }
        }
        moving.extend(vias);
    }
    let still: std::collections::BTreeMap<usize, Vec<Port>> = boards.iter().filter_map(|&bi| {
        let gone: Vec<u64> = items.iter().filter_map(|i| if let Sel::Board { board, id } = *i && board == bi { Some(id) } else { None }).chain(carried.iter().filter(|c| c.0 == bi).map(|c| c.1.0)).collect();
        Some((bi, ports(s.project.boards.get(bi)?, &gone).into_iter().filter(|p| p.pad.is_some()).collect()))
    }).collect();
    // Selected tracks move whole: where each was and where it goes.
    let taken_along: Vec<_> = items
        .iter()
        .filter_map(|sel| {
            let Sel::Board { board, id } = *sel else { return None };
            let item = s.project.boards.get(board)?.items.iter().find(|i| i.id == Id(id))?;
            match item.kind {
                pcb::Kind::Track { layer, a, b, width } if layer.is_copper() => Some((board, (item.net, layer, (a, b), vec![a + d, b + d], width))),
                _ => None,
            }
        })
        .collect();
    for sel in items {
        transform(s, *sel, &|p| p + d, 0.0)?;
    }
    let (mut followed, mut added) = (0, 0);
    for (bi, fixed) in &still {
        let here: Vec<&Port> = moving.iter().filter(|e| e.0 == *bi).map(|e| &e.1).collect();
        // Off the centre of what moves but on a pad that stays: it stays with that pad.
        let goes = |layer: pcb::Layer, net: Option<pcb::NetId>, q: Point| {
            let mut off_centre = false;
            for p in here.iter().filter(|p| p.holds(layer, net, q)) {
                if (p.at.x - q.x).abs() <= TOUCH && (p.at.y - q.y).abs() <= TOUCH {
                    return true;
                }
                off_centre = true;
            }
            off_centre && !fixed.iter().any(|p| p.holds(layer, net, q))
        };
        // A moving pad or via on the middle of a track splits it there and takes the middle with it.
        let mid_on = |p: &Port, layer: pcb::Layer, net: Option<pcb::NetId>, (from, to): (Point, Point)| (p.pad.is_some() || p.reach > TOUCH) && d != Point::ZERO && p.on(layer) && same_net(p.net, net) && on_segment(p.at, (from, to)) && !p.holds(layer, net, from) && !p.holds(layer, net, to) && !fixed.iter().any(|f| f.holds(layer, net, p.at));
        // What may be joined to the middle of a track and stays where it is.
        let b = &s.project.boards[*bi];
        let gone: Vec<u64> = items.iter().filter_map(|i| if let Sel::Board { board, id } = *i && board == *bi { Some(id) } else { None }).chain(carried.iter().filter(|c| c.0 == *bi).map(|c| c.1.0)).collect();
        let lands = ports(b, &gone);
        let mut stays: Vec<(Option<pcb::NetId>, pcb::Layer, Point)> = vec![];
        for item in b.items.iter().filter(|i| !selected(*bi, i.id)) {
            let (layer, ends) = match &item.kind {
                pcb::Kind::Track { layer, a, b, .. } => (*layer, [*a, *b]),
                pcb::Kind::Arc { layer, arc, .. } => (*layer, [arc.start_point(), arc.end_point()]),
                _ => continue,
            };
            stays.extend(ends.into_iter().filter(|&q| !goes(layer, item.net, q)).map(|q| (item.net, layer, q)));
        }
        // Ends of picked tracks on copper that stays get a piece across to where they went.
        let mut ends = vec![];
        for (_, (net, layer, (from, to), _, width)) in taken_along.iter().filter(|t| t.0 == *bi) {
            ends.extend([*from, *to].into_iter().filter(|&q| q + d != q).map(|q| (*net, *layer, q, *width)));
        }
        // By x, so each piece of copper is held only against the ends it can reach.
        let mut by_x: Vec<usize> = (0..ends.len()).collect();
        by_x.sort_by_key(|&e| ends[e].2.x);
        let within = |lo: i64, hi: i64| {
            let from = by_x.partition_point(|&e| ends[e].2.x < lo);
            let to = from + by_x[from..].partition_point(|&e| ends[e].2.x <= hi);
            by_x[from..to].iter().copied()
        };
        let mut joined = vec![false; ends.len()];
        for p in &lands {
            for e in within(p.at.x - p.reach, p.at.x + p.reach) {
                let (net, layer, q, _) = ends[e];
                joined[e] |= p.holds(layer, net, q);
            }
        }
        for i in b.items.iter().filter(|i| !selected(*bi, i.id) && !carried.contains(&(*bi, i.id))) {
            let (lo, hi) = match &i.kind {
                pcb::Kind::Track { a, b, .. } => (a.x.min(b.x), a.x.max(b.x)),
                pcb::Kind::Arc { arc, .. } => (arc.centre.x - arc.radius, arc.centre.x + arc.radius),
                _ => continue,
            };
            for e in within(lo - TOUCH, hi + TOUCH) {
                let (net, layer, q, _) = ends[e];
                if joined[e] || !same_net(i.net, net) {
                    continue;
                }
                joined[e] = match &i.kind {
                    pcb::Kind::Track { layer: l, a, b, .. } if *l == layer => on_segment(q, (*a, *b)) && !goes(*l, i.net, *a) && !goes(*l, i.net, *b) && !here.iter().copied().any(|p| mid_on(p, *l, i.net, (*a, *b))),
                    pcb::Kind::Arc { layer: l, arc, .. } if *l == layer => {
                        let (start, end) = (arc.start_point(), arc.end_point());
                        let (sg, eg) = (goes(*l, i.net, start), goes(*l, i.net, end));
                        let near = |p: Point| p.distance(q) <= TOUCH as f64;
                        let leaves = [(sg, eg), (sg, near(start)), (eg, near(end))].contains(&(true, true));
                        on_arc(arc, q) && (arc.is_circle() || !leaves)
                    }
                    _ => false,
                };
            }
        }
        let mut seen = std::collections::HashSet::new();
        let mut joins: Vec<_> = ends.iter().zip(joined).filter(|&(&(net, layer, q, _), joined)| joined && seen.insert((net, layer, q.x, q.y))).map(|(&(net, layer, q, width), _)| (net, layer, q, q + d, width)).collect();
        // Tracks that moved or bent: where each was and the path it takes now.
        let mut bent: Vec<_> = taken_along.iter().filter(|t| t.0 == *bi).map(|t| t.1.clone()).collect();
        for item in &mut board_mut(s, *bi)?.items {
            if selected(*bi, item.id) {
                continue;
            }
            let net = item.net;
            let taken = carried.contains(&(*bi, item.id));
            // Written only where something changes: a write copies the item off the undo step's, and a
            // copy counts as an edit of it to all who compare the two boards (every pour, here).
            match &item.kind {
                pcb::Kind::Via(_) if taken => {
                    if let pcb::Kind::Via(v) = &mut item.kind {
                        v.at = v.at + d;
                    }
                }
                pcb::Kind::Track { layer, a, b, width } => {
                    // Moved vias and pads on its middle: it is split there and goes with them.
                    let (layer, width, from, to) = (*layer, *width, *a, *b);
                    let (mut a, mut b) = (from, to);
                    let mut mids: Vec<Point> = here.iter().copied().filter(|&p| mid_on(p, layer, net, (from, to))).map(|p| p.at).collect();
                    mids.sort_by_key(|&m| (m - from).dot(to - from));
                    mids.dedup();
                    let mut hit = !mids.is_empty();
                    let mut chain: Vec<Point> = vec![];
                    for end in [&mut a, &mut b] {
                        if goes(layer, net, *end) {
                            *end = *end + d;
                            hit = true;
                        }
                    }
                    followed += usize::from(hit);
                    if hit {
                        chain = std::iter::once(a).chain(mids.iter().map(|&m| m + d)).chain([b]).collect();
                        if layer.is_copper() {
                            bent.push((net, layer, (from, to), chain.clone(), width));
                        }
                    }
                    if !mids.is_empty() {
                        b = chain[1];
                        joins.extend(chain[1..].windows(2).map(|w| (net, layer, w[0], w[1], width)));
                    }
                    if hit && let pcb::Kind::Track { a: x, b: y, .. } = &mut item.kind {
                        (*x, *y) = (a, b);
                    }
                }
                // An arc held at both ends moves whole; held at one, a new piece keeps it on.
                pcb::Kind::Arc { layer, arc, width } if !arc.is_circle() => {
                    let ends = [arc.start_point(), arc.end_point()];
                    match ends.map(|q| goes(*layer, net, q)) {
                        [true, true] => {
                            if let pcb::Kind::Arc { arc, .. } = &mut item.kind {
                                arc.centre = arc.centre + d;
                            }
                        }
                        [false, false] => {}
                        // Drawing never gains a piece.
                        [first, _] if layer.is_copper() => {
                            let q = ends[usize::from(!first)];
                            joins.push((net, *layer, q, q + d, *width));
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        // What was joined to the middle of one of those, and stayed, gets a piece across to it.
        for (net, layer, (from, to), chain, width) in &bent {
            let (net, layer, ends) = (*net, *layer, (*from, *to));
            let mid = |q: Point| q != ends.0 && q != ends.1 && on_segment(q, ends);
            let off = |q: Point| !chain.windows(2).any(|w| on_segment(q, (w[0], w[1])));
            let mut tees: Vec<Point> = lands.iter().filter(|p| p.on(layer) && same_net(p.net, net) && mid(p.at) && !p.holds(layer, net, nearest_on(chain, p.at))).map(|p| p.at).collect();
            tees.extend(stays.iter().filter(|&&(n, l, q)| l == layer && same_net(n, net) && mid(q) && off(q)).map(|s| s.2));
            tees.sort_by_key(|p| (p.x, p.y));
            tees.dedup();
            joins.extend(tees.into_iter().map(|q| (net, layer, q, nearest_on(chain, q), *width)));
        }
        if d != Point::ZERO {
            added += joins.len();
            for (net, layer, a, b, width) in joins {
                let id = s.project.new_id();
                board_mut(s, *bi)?.items.push(pcb::Item { id, origin: None, net, kind: pcb::Kind::Track { layer, a, b, width } }.into());
            }
        }
    }
    if let Some(before) = one_via {
        added += before.square_up(s, d)?;
    }
    Ok(json!({"moved": items.len(), "tracks_followed": followed, "tracks_added": added}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    pub(super) fn track(s: &Session, id: u64) -> (Point, Point) {
        match s.project.boards[0].items.iter().find(|i| i.id == Id(id)).map(|i| &i.kind) {
            Some(pcb::Kind::Track { a, b, .. }) => (*a, *b),
            _ => panic!("no track {id}"),
        }
    }
    fn ids(v: &Value) -> Vec<u64> {
        v["ids"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap()).collect()
    }

    #[test]
    fn a_dragged_track_keeps_its_corners() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        // A step: right, 45 up, right. Drag the diagonal one sideways.
        let out = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, 0], [1000, 0], [2000, 1000], [3000, 1000]], "width": 100})).unwrap();
        let t = ids(&out);
        let r = s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": t[1]}], "dx": 200, "dy": 0})).unwrap();
        assert_eq!(r["tracks_added"], 0);
        let (a, b) = track(&s, t[1]);
        // Neighbours stretched along their own (horizontal) lines; the diagonal stays at 45.
        assert_eq!(track(&s, t[0]), (pt(0, 0), a));
        assert_eq!(track(&s, t[2]).0, b);
        assert_eq!((a.y, b.y), (0, 1000));
        assert_eq!((b - a).x.abs(), (b - a).y.abs());
        assert_eq!(a.x, 1200);
        // One undo step puts it all back.
        s.undo();
        assert_eq!(track(&s, t[1]), (pt(1000, 0), pt(2000, 1000)));
    }

    #[test]
    fn a_drag_writes_only_the_items_it_changes() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let via = s.run("pcb.place.via", json!({"board": 0, "at": [0, 0], "diameter": 600, "hole": 300})).unwrap()["id"].as_u64().unwrap();
        // One track on the via, and far off a second one, a via and a pour.
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, 0], [5000, 0]], "width": 100})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, 90000], [5000, 90000]], "width": 100})).unwrap();
        s.run("pcb.place.via", json!({"board": 0, "at": [0, 50000], "diameter": 600, "hole": 300})).unwrap();
        s.run("pcb.pour.add", json!({"board": 0, "layer": 1, "net": null, "points": [[0, 0], [90000, 0], [90000, 90000]]})).unwrap();
        let after = s.preview("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": via}], "dx": 0, "dy": 700})).unwrap();
        let (was, now) = (&s.project.boards[0].items, &after.boards[0].items);
        let copied: Vec<bool> = was.iter().zip(now.iter()).map(|(a, b)| !coppercraft_model::Shared::same(a, b)).collect();
        assert_eq!(copied, was.iter().zip(now.iter()).map(|(a, b)| a != b).collect::<Vec<_>>());
        assert_eq!(copied, [true, true, false, false, false]);
    }

    #[test]
    fn a_dragged_track_stops_where_its_neighbours_meet() {
        // A flat top between two 45 degree sides, which meet 1000 above it.
        for (dy, len) in [(400, Some(1200)), (1000, None), (5000, None), (-300, Some(2600))] {
            let mut s = crate::session();
            s.run("pcb.board.add", json!({"name": "B"})).unwrap();
            let t = ids(&s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, 0], [2000, 2000], [4000, 2000], [6000, 0]], "width": 100})).unwrap());
            s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": t[1]}], "dx": 0, "dy": dy})).unwrap();
            let (left, right) = (track(&s, t[0]), track(&s, t[2]));
            assert_eq!((left.0, right.1), (pt(0, 0), pt(6000, 0)), "{dy}");
            match len {
                Some(len) => {
                    assert_eq!(track(&s, t[1]), (left.1, right.0), "{dy}");
                    assert_eq!(right.0.x - left.1.x, len, "{dy}");
                }
                None => {
                    assert_eq!((left.1, right.0), (pt(3000, 3000), pt(3000, 3000)), "{dy}");
                    assert_eq!(s.project.boards[0].items.len(), 2, "{dy}");
                }
            }
        }
    }

    #[test]
    fn a_track_from_a_via_gets_a_joining_segment() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.place.via", json!({"board": 0, "at": [0, 0], "diameter": 600, "hole": 300})).unwrap();
        let t = ids(&s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, 0], [5000, 0]], "width": 100})).unwrap());
        let r = s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": t[0]}], "dx": 30, "dy": 500})).unwrap();
        assert_eq!(r["tracks_added"], 1);
        // Moved square to itself only: the along-track part of the drag is dropped.
        assert_eq!(track(&s, t[0]), (pt(500, 500), pt(5000, 500)));
        let joins: Vec<_> = s.project.boards[0].items.iter().filter_map(|i| if let pcb::Kind::Track { a, b, .. } = i.kind { Some((a, b)) } else { None }).collect();
        assert!(joins.contains(&(pt(0, 0), pt(500, 500))));
    }

    #[test]
    fn tracks_follow_a_moved_via() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let via = s.run("pcb.place.via", json!({"board": 0, "at": [1000, 0], "diameter": 600, "hole": 300})).unwrap()["id"].as_u64().unwrap();
        let t = ids(&s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, 0], [1000, 0]], "width": 100})).unwrap());
        let r = s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": via}], "dx": 0, "dy": 400})).unwrap();
        assert_eq!(r["tracks_followed"], 1);
        // It leaves its far end as it did, and bends at 45 degrees into the via.
        assert_eq!(track(&s, t[0]), (pt(0, 0), pt(600, 0)));
        assert_eq!(r["tracks_added"], 1);
    }

    #[test]
    fn tracks_follow_a_moved_footprint() {
        let mut s = crate::session();
        let script: Value = serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap();
        s.run_script(&script).unwrap();
        let b = &s.project.boards[0];
        let r1 = b.components.iter().find(|c| c.designator == "R1").unwrap();
        let pads: Vec<Point> = r1.footprint.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(r1.placement.apply(p.at)) } else { None }).collect();
        let on_pads = |s: &Session| s.project.boards[0].items.iter().filter(|i| matches!(i.kind, pcb::Kind::Track { a, b, .. } if pads.iter().any(|p| [a, b].contains(&(*p + pt(0, 1_000_000)))))).count();
        let id = r1.id.0;
        s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": id}], "dx": 0, "dy": "1mm"})).unwrap();
        assert!(on_pads(&s) >= 2, "both R1 tracks follow the pads");
    }

    #[test]
    fn a_locked_part_refuses_to_move_and_the_type_is_set() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        let part = s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"]})).unwrap();
        let id = part["id"].clone();
        s.run("sch.set_property", json!({"sheet": 0, "id": id, "props": {"locked": true, "type": "Net Tie"}})).unwrap();
        let item = |s: &Session| match &s.project.sheets[0].items[0].kind {
            sch::Kind::Component(c) => c.attrs.clone(),
            _ => unreachable!(),
        };
        assert!(item(&s).locked && item(&s).kind == sch::PartType::NetTie);
        let moved = s.run("sch.drag", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}], "dx": "100mil", "dy": 0}));
        assert!(moved.unwrap_err().to_string().contains("locked"));
        let moved = s.run("edit.move", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}], "dx": "100mil", "dy": 0}));
        assert!(moved.unwrap_err().to_string().contains("locked"), "edit.move refuses a locked part too");
        let sel = json!([{"in": "sheet", "sheet": 0, "id": id}]);
        let placed = |s: &Session| match &s.project.sheets[0].items[0].kind {
            sch::Kind::Component(c) => c.placement,
            _ => unreachable!(),
        };
        let before = placed(&s);
        for (cmd, p) in [
            ("edit.rotate", json!({"items": sel, "angle": 90})),
            ("edit.mirror", json!({"items": sel, "axis": "x"})),
            ("sch.drag", json!({"items": sel, "angle": 90, "about": ["1000mil", "1000mil"]})),
            ("sch.drag", json!({"items": sel, "mirror": "x", "about": ["1000mil", "1000mil"]})),
            ("sch.set_property", json!({"sheet": 0, "id": id, "name": "rotation", "value": 90})),
            ("sch.set_property", json!({"sheet": 0, "id": id, "name": "mirror", "value": true})),
            ("sch.set_property", json!({"sheet": 0, "id": id, "name": "x", "value": "500mil"})),
        ] {
            let e = s.run(cmd, p).unwrap_err().to_string();
            assert!(e.contains("is locked") && e.contains("untick Locked"), "{cmd}: {e}");
            assert_eq!(placed(&s), before, "{cmd} left the part alone");
        }
        let r = s.run("edit.align.align_to_grid", json!({"items": sel, "grid": "70mil"})).unwrap();
        assert_eq!((r["moved"].as_u64(), r["locked"].as_array().map(Vec::len)), (Some(0), Some(1)), "{r}");
        s.run("sch.set_property", json!({"sheet": 0, "id": id, "name": "locked", "value": false})).unwrap();
        s.run("edit.rotate", json!({"items": sel, "angle": 90})).unwrap();
        s.run("edit.mirror", json!({"items": sel, "axis": "x"})).unwrap();
        s.run("sch.drag", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}], "dx": "100mil", "dy": 0})).unwrap();
    }

    #[test]
    fn wires_follow_a_dragged_part() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        let part = s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"]})).unwrap();
        let (id, pin) = (part["id"].as_u64().unwrap(), &part["pins"][0]["at"]);
        let p = pt(pin["x"].as_i64().unwrap(), pin["y"].as_i64().unwrap());
        // A wire leaving pin 1 to the left, then down.
        let far = p - pt(5_080_000, 5_080_000);
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[p.x, p.y], [far.x, p.y], [far.x, far.y]]})).unwrap();
        s.run("sch.drag", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}], "dx": 0, "dy": "200mil"})).unwrap();
        let sch::Kind::Wire { points, .. } = &s.project.sheets[0].items[1].kind else { panic!() };
        let p2 = p + pt(0, 5_080_000);
        // The end follows the pin and the wire stays square: the far leg is kept, the corner moves up.
        assert_eq!(points.as_slice(), [p2, pt(far.x, p2.y), far]);
    }

    #[test]
    fn turning_both_attached_ends_keeps_the_wire_intact() {
        use coppercraft_model::geom::mil;

        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        let (a, b) = (pt(mil(1000.0), mil(1000.0)), pt(mil(2000.0), mil(1000.0)));
        let anchor = |p: Point| [p.x, p.y];
        let first = s.run("sch.place.port", json!({"sheet": 0, "at": anchor(a), "name": "A"})).unwrap();
        let last = s.run("sch.place.port", json!({"sheet": 0, "at": anchor(b), "name": "B"})).unwrap();
        let wire = s.run("sch.place.wire", json!({"sheet": 0, "points": [anchor(a), anchor(b)]})).unwrap();
        let items = [first["id"].clone(), last["id"].clone()].map(|id| json!({"in": "sheet", "sheet": 0, "id": id}));
        s.run("sch.drag", json!({"items": items, "angle": 180, "about": ["1500mil", "1000mil"]})).unwrap();
        let item = s.project.sheets[0].items.iter().find(|i| Some(i.id.0) == wire["id"].as_u64()).unwrap();
        let sch::Kind::Wire { points, .. } = &item.kind else { panic!("expected the wire") };
        assert_eq!(points.as_slice(), [b, a]);
    }

    #[test]
    fn turning_an_implicitly_moved_wire_keeps_its_tee_connected() {
        use coppercraft_model::geom::mil;

        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        let a = [mil(1000.0), mil(1000.0)];
        let b = [mil(2000.0), mil(1000.0)];
        let first = s.run("sch.place.port", json!({"sheet": 0, "at": a, "name": "A"})).unwrap();
        let last = s.run("sch.place.port", json!({"sheet": 0, "at": b, "name": "B"})).unwrap();
        s.run("sch.place.wire", json!({"sheet": 0, "points": [a, b]})).unwrap();
        let tee = s.run("sch.place.wire", json!({"sheet": 0, "points": [["1250mil", "1000mil"], ["1250mil", "1800mil"]]})).unwrap();
        let items = [first["id"].clone(), last["id"].clone()].map(|id| json!({"in": "sheet", "sheet": 0, "id": id}));
        s.run("sch.drag", json!({"items": items, "angle": 90, "about": ["1500mil", "1000mil"]})).unwrap();
        let item = s.project.sheets[0].items.iter().find(|i| Some(i.id.0) == tee["id"].as_u64()).unwrap();
        let sch::Kind::Wire { points, .. } = &item.kind else { panic!("expected the tee") };
        assert_eq!(points[0], pt(mil(1500.0), mil(750.0)));
        assert_eq!(*points.last().unwrap(), pt(mil(1250.0), mil(1800.0)));
        assert!(square(&s));
    }

    /// Every wire leg is horizontal or vertical.
    fn square(s: &Session) -> bool {
        s.project.sheets[0].items.iter().all(|i| match &i.kind {
            sch::Kind::Wire { points, .. } => points.windows(2).all(|w| w[0].x == w[1].x || w[0].y == w[1].y),
            _ => true,
        })
    }

    #[test]
    fn diagonal_drag_keeps_wires_square_and_a_plain_move_breaks_them() {
        for (cmd, follows) in [("sch.drag", true), ("edit.move", false)] {
            let mut s = crate::session();
            s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
            let a = s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "1000mil"], "designator": "R2"})).unwrap();
            s.run("sch.connect", json!({"from": "R1.2", "to": "R2.1"})).unwrap();
            s.run("sch.connect", json!({"from": "R1.1", "to": [pt(0, 0).x + 5_080_000, 40_000_000]})).unwrap();
            let before = s.project.sheets[0].items.iter().filter_map(|i| if let sch::Kind::Wire { points, .. } = &i.kind { Some(points.clone()) } else { None }).collect::<Vec<_>>();
            s.run(cmd, json!({"items": [{"in": "sheet", "sheet": 0, "id": a["id"]}], "dx": "150mil", "dy": "250mil"})).unwrap();
            let after = s.project.sheets[0].items.iter().filter_map(|i| if let sch::Kind::Wire { points, .. } = &i.kind { Some(points.clone()) } else { None }).collect::<Vec<_>>();
            if follows {
                assert!(square(&s), "{cmd}: wires stay square: {after:?}");
                assert_ne!(before, after, "{cmd}: wires follow the part");
                let nl = s.run("design.netlist", json!({})).unwrap();
                assert!(nl["nets"].as_array().unwrap().iter().any(|n| n["pins"].as_array().unwrap().len() == 2), "R1.2 and R2.1 stay joined");
            } else {
                assert_eq!(before, after, "{cmd}: wires stay where they were (the connection breaks)");
                let nl = s.run("design.netlist", json!({})).unwrap();
                assert!(nl["nets"].as_array().unwrap().iter().all(|n| n["pins"].as_array().unwrap().len() < 2), "the move breaks the connection");
            }
        }
    }

    #[test]
    fn dedup_drops_repeats_and_straight_middles() {
        assert_eq!(coppercraft_route::dedup(vec![pt(0, 0), pt(0, 0), pt(5, 0), pt(10, 0), pt(10, 5)]), vec![pt(0, 0), pt(10, 0), pt(10, 5)]);
    }

    #[test]
    fn junction_dots_follow_the_wires() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.run("sch.place.wire", json!({"sheet": 0, "points": [["1000mil", "1000mil"], ["2000mil", "1000mil"]]})).unwrap();
        assert!(sch::junction_points(&s.project.sheets[0]).is_empty(), "a lone wire has no dot");
        let b = s.run("sch.place.wire", json!({"sheet": 0, "points": [["1500mil", "1000mil"], ["1500mil", "1500mil"]]})).unwrap();
        assert_eq!(sch::junction_points(&s.project.sheets[0]).len(), 1, "a branch off a wire's side gets a dot");
        let c = s.run("sch.place.wire", json!({"sheet": 0, "points": [["1500mil", "1000mil"], ["1500mil", "500mil"]]})).unwrap();
        assert_eq!(sch::junction_points(&s.project.sheets[0]).len(), 1, "still one dot with branches both sides");
        s.run("edit.delete", json!({"items": [{"in": "sheet", "sheet": 0, "id": b["id"]}]})).unwrap();
        assert_eq!(sch::junction_points(&s.project.sheets[0]).len(), 1, "the remaining branch is still a tee");
        s.run("edit.delete", json!({"items": [{"in": "sheet", "sheet": 0, "id": c["id"]}]})).unwrap();
        assert!(sch::junction_points(&s.project.sheets[0]).is_empty(), "no branches, no dot");
    }
}

#[cfg(test)]
mod follow_tests {
    use crate::Session;
    use coppercraft_model::geom::{Point, pt};
    use coppercraft_model::sch;
    use serde_json::{Value, json};

    const G: i64 = 2_540_000;

    fn place(s: &mut Session, id: &str, mut params: Value) -> u64 {
        params["sheet"] = json!(0);
        s.run(id, params).unwrap()["id"].as_u64().unwrap()
    }

    fn at(s: &Session, id: u64) -> Point {
        let item = s.project.sheets[0].items.iter().find(|i| i.id.0 == id).unwrap();
        match &item.kind {
            sch::Kind::NetLabel(l) => l.at,
            sch::Kind::NoErc { at, .. } | sch::Kind::Junction { at } => *at,
            sch::Kind::ParameterSet(p) => p.at,
            _ => unreachable!(),
        }
    }

    fn drag(s: &mut Session, id: u64, mut params: Value) -> Value {
        params["items"] = json!([{"in": "sheet", "sheet": 0, "id": id}]);
        s.run("sch.drag", params).unwrap()
    }

    /// One of each marker at `p`.
    fn marks(s: &mut Session, p: Point) -> [u64; 4] {
        let at = [p.x, p.y];
        [
            place(s, "sch.place.net_label", json!({"text": "A", "at": at})),
            place(s, "sch.place.no_erc", json!({"at": at})),
            place(s, "sch.place.manual_junction", json!({"at": at})),
            place(s, "sch.place.directives.parameter_set", json!({"at": at, "params": {"ClassName": "Power"}})),
        ]
    }

    /// A resistor with one pin end, and where that end is.
    fn resistor(s: &mut Session) -> (u64, Point) {
        let id = place(s, "sch.place.part", json!({"part": "RES-0603", "at": [10 * G, 10 * G]}));
        let item = s.project.sheets[0].items.iter().find(|i| i.id.0 == id).unwrap();
        let sch::Kind::Component(c) = &item.kind else { unreachable!() };
        (id, c.placement.apply(c.symbol.pins[0].hot()))
    }

    fn session() -> Session {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s
    }

    /// The pin ends of a part, by pin order.
    fn pins(s: &Session, id: u64) -> Vec<Point> {
        let item = s.project.sheets[0].items.iter().find(|i| i.id.0 == id).unwrap();
        let sch::Kind::Component(c) = &item.kind else { unreachable!() };
        c.symbol.pins.iter().map(|p| c.placement.apply(p.hot())).collect()
    }

    fn part(s: &mut Session, designator: &str, x: i64, y: i64) -> (u64, Vec<Point>) {
        let id = place(s, "sch.place.part", json!({"part": "RES-0603", "at": [x * G, y * G], "designator": designator}));
        (id, pins(s, id))
    }

    fn nets(s: &Session) -> Vec<(String, Vec<String>)> {
        let mut out: Vec<_> = coppercraft_connect::netlist(&s.project).nets.into_iter().map(|n| {
            let mut pins: Vec<_> = n.pins.iter().map(|p| format!("{}.{}", p.designator, p.pin)).collect();
            pins.sort();
            (n.name, pins)
        }).collect();
        out.sort();
        out
    }

    fn wires(s: &Session) -> Vec<Vec<Point>> {
        s.project.sheets[0].items.iter().filter_map(|i| if let sch::Kind::Wire { points, .. } = &i.kind { Some(points.clone()) } else { None }).collect()
    }

    fn wire(s: &mut Session, a: Point, b: Point) -> u64 {
        place(s, "sch.place.wire", json!({"points": [[a.x, a.y], [b.x, b.y]]}))
    }

    /// Sideways, along, and both, each way.
    fn drags() -> [Point; 6] {
        [pt(0, 3 * G), pt(0, -3 * G), pt(3 * G, 0), pt(-3 * G, 0), pt(2 * G, 3 * G), pt(-2 * G, -3 * G)]
    }

    /// Drag `id` by each of `drags`, and check the net list and that wires stay square.
    fn keeps_nets(build: impl Fn(&mut Session) -> u64) {
        for d in drags() {
            let mut s = session();
            let id = build(&mut s);
            let before = nets(&s);
            drag(&mut s, id, json!({"dx": d.x, "dy": d.y}));
            assert_eq!(nets(&s), before, "drag by {d:?}: {:?}", wires(&s));
            assert!(wires(&s).iter().all(|w| w.windows(2).all(|g| g[0] != g[1] && (g[0].x == g[1].x || g[0].y == g[1].y))), "drag by {d:?}: {:?}", wires(&s));
        }
    }

    #[test]
    fn a_wire_dragged_off_a_pin_stays_connected() {
        keeps_nets(|s| {
            let (_, p) = part(s, "R1", 10, 10);
            let (_, q) = part(s, "R2", 30, 10);
            let w = wire(s, p[1], p[1] + pt(4 * G, 0));
            wire(s, p[1] + pt(4 * G, 0), q[0]);
            w
        });
    }

    #[test]
    fn a_wire_between_two_pins_stays_connected() {
        keeps_nets(|s| {
            let (_, p) = part(s, "R1", 10, 10);
            let (_, q) = part(s, "R2", 30, 10);
            wire(s, p[1], q[0])
        });
    }

    #[test]
    fn a_marker_dragged_off_a_pin_stays_on_its_net() {
        for (cmd, params) in [
            ("sch.place.net_label", json!({"text": "A"})),
            ("sch.place.power_port", json!({"net": "GND"})),
            ("sch.place.port", json!({"name": "OUT"})),
            ("sch.place.no_erc", json!({})),
            ("sch.place.directives.parameter_set", json!({"params": {"ClassName": "Power"}})),
        ] {
            for d in drags() {
                let mut s = session();
                let (_, p) = part(&mut s, "R1", 10, 10);
                let mut params = params.clone();
                params["at"] = json!([p[1].x, p[1].y]);
                let id = place(&mut s, cmd, params);
                let before = nets(&s);
                drag(&mut s, id, json!({"dx": d.x, "dy": d.y}));
                assert_eq!(nets(&s), before, "{cmd} by {d:?}");
                let w = wires(&s);
                assert!(w.len() == 1 && w[0].first() == Some(&p[1]) && w[0].last() == Some(&(p[1] + d)), "{cmd} by {d:?}: {w:?}");
            }
        }
    }

    #[test]
    fn a_dragged_part_stays_connected_to_what_sits_on_its_pins() {
        for (cmd, params) in [
            ("sch.place.net_label", json!({"text": "A"})),
            ("sch.place.power_port", json!({"net": "GND"})),
            ("sch.place.port", json!({"name": "OUT"})),
        ] {
            keeps_nets(|s| {
                let (r, p) = part(s, "R1", 10, 10);
                let mut params = params.clone();
                params["at"] = json!([p[1].x, p[1].y]);
                place(s, cmd, params);
                r
            });
        }
    }

    #[test]
    fn parts_joined_pin_to_pin_stay_connected() {
        keeps_nets(|s| {
            let (r, p) = part(s, "R1", 10, 10);
            let q = part(s, "R2", 30, 10).0;
            let d = p[1] - pins(s, q)[0];
            drag(s, q, json!({"dx": d.x, "dy": d.y}));
            assert!(wires(s).is_empty());
            r
        });
    }

    #[test]
    fn dropping_back_and_a_plain_move_add_nothing() {
        let mut s = session();
        let (_, p) = part(&mut s, "R1", 10, 10);
        let id = place(&mut s, "sch.place.net_label", json!({"text": "A", "at": [p[1].x, p[1].y]}));
        drag(&mut s, id, json!({"dx": 0, "dy": 0}));
        assert!(wires(&s).is_empty());
        s.run("edit.move", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}], "dx": G, "dy": G})).unwrap();
        assert!(wires(&s).is_empty());
    }

    #[test]
    fn markers_on_a_moved_pin_follow_moves_turns_and_flips() {
        for (params, f) in [
            (json!({"dx": G, "dy": 2 * G}), (|p: Point, _: Point| p + pt(G, 2 * G)) as fn(Point, Point) -> Point),
            (json!({"angle": 90}), |p, c| (p - c).rotated(90.0) + c),
            (json!({"mirror": "x"}), |p, c| pt(2 * c.x - p.x, p.y)),
            (json!({"mirror": "y"}), |p, c| pt(p.x, 2 * c.y - p.y)),
        ] {
            let mut s = session();
            let (r, pin) = resistor(&mut s);
            let ids = marks(&mut s, pin);
            let about = pt(8 * G, 8 * G);
            let mut params = params;
            if params.get("dx").is_none() {
                params["about"] = json!([about.x, about.y]);
            }
            let out = drag(&mut s, r, params.clone());
            assert_eq!(out["followed"], 4, "{params}");
            for id in ids {
                assert_eq!(at(&s, id), f(pin, about), "{params}");
            }
        }
    }

    #[test]
    fn markers_stay_on_a_wire_that_moves_or_stretches() {
        let mut s = session();
        let (r, pin) = resistor(&mut s);
        // Out from the pin, up, then on: the first leg slides when the pin moves up.
        let way = [pin, pin - pt(4 * G, 0), pin + pt(-4 * G, 6 * G), pin + pt(-8 * G, 6 * G)];
        place(&mut s, "sch.place.wire", json!({"points": way.map(|p| [p.x, p.y])}));
        let on_leg = marks(&mut s, pin - pt(2 * G, 0));
        let on_riser = marks(&mut s, pin + pt(-4 * G, G));
        let on_far = marks(&mut s, pin + pt(-6 * G, 6 * G));
        drag(&mut s, r, json!({"dx": 0, "dy": 2 * G}));
        for i in 0..4 {
            assert_eq!(at(&s, on_leg[i]), pin + pt(-2 * G, 2 * G), "slid leg");
            // The riser now starts above it.
            assert_eq!(at(&s, on_riser[i]), pin + pt(-4 * G, 2 * G), "shortened riser");
            assert_eq!(at(&s, on_far[i]), pin + pt(-6 * G, 6 * G), "untouched leg");
        }

        // A wire dragged on its own takes its markers with it.
        let mut s = session();
        let a = pt(20 * G, 20 * G);
        let w = place(&mut s, "sch.place.wire", json!({"points": [[a.x, a.y], [a.x + 4 * G, a.y]]}));
        let ids = marks(&mut s, a + pt(G, 0));
        drag(&mut s, w, json!({"dx": 0, "dy": G}));
        for id in ids {
            assert_eq!(at(&s, id), a + pt(G, G));
        }

        // A straight wire that gains a corner keeps them, or takes them to its new end.
        let mut s = session();
        let (r, pin) = resistor(&mut s);
        let far = pin - pt(8 * G, 0);
        place(&mut s, "sch.place.wire", json!({"points": [[pin.x, pin.y], [far.x, far.y]]}));
        let near = marks(&mut s, pin - pt(G, 0));
        let further = marks(&mut s, pin - pt(5 * G, 0));
        drag(&mut s, r, json!({"dx": -2 * G, "dy": 2 * G}));
        for i in 0..4 {
            assert_eq!(at(&s, near[i]), pin - pt(2 * G, 0));
            assert_eq!(at(&s, further[i]), pin - pt(5 * G, 0));
        }
    }

    #[test]
    fn a_net_label_on_a_wire_that_stays_is_left_on_it() {
        let mut s = session();
        let (r, pin) = resistor(&mut s);
        // Passes through the pin end mid-segment.
        place(&mut s, "sch.place.wire", json!({"points": [[pin.x, pin.y - 4 * G], [pin.x, pin.y + 4 * G]]}));
        let label = place(&mut s, "sch.place.net_label", json!({"text": "A", "at": [pin.x, pin.y]}));
        let no_erc = place(&mut s, "sch.place.no_erc", json!({"at": [pin.x, pin.y]}));
        let out = drag(&mut s, r, json!({"dx": 2 * G, "dy": G}));
        assert_eq!(out["wires_stretched"], 0);
        assert_eq!(at(&s, label), pin);
        assert_eq!(at(&s, no_erc), pin + pt(2 * G, G), "the pin's own mark still follows");
    }

    #[test]
    fn the_junction_of_two_wires_that_stay_is_left_on_them() {
        let mut s = session();
        let (r, pin) = resistor(&mut s);
        place(&mut s, "sch.place.wire", json!({"points": [[pin.x, pin.y - 4 * G], [pin.x, pin.y + 4 * G]]}));
        place(&mut s, "sch.place.wire", json!({"points": [[pin.x - 4 * G, pin.y], [pin.x + 2 * G, pin.y]]}));
        let junction = place(&mut s, "sch.place.manual_junction", json!({"at": [pin.x, pin.y]}));
        let out = drag(&mut s, r, json!({"dx": 2 * G, "dy": G}));
        assert_eq!(out["wires_stretched"], 0);
        assert_eq!(at(&s, junction), pin);
    }
}

#[cfg(test)]
mod board_tests {
    use super::*;
    use super::tests::track as ends;
    use serde_json::Value;

    const MM: i64 = 1_000_000;

    fn board() -> Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s
    }
    fn pad(s: &mut Session) -> u64 {
        s.run("pcb.place.pad", json!({"board": 0, "at": [0, 0], "size": ["1.6mm", "1.6mm"], "shape": "rect", "name": "1", "net": "A"})).unwrap()["id"].as_u64().unwrap()
    }
    fn line(s: &mut Session, layer: u8, a: (i64, i64), b: (i64, i64), net: &str) -> u64 {
        s.run("pcb.place.line", json!({"board": 0, "layer": layer, "points": [[a.0, a.1], [b.0, b.1]], "width": "0.2mm", "net": net})).unwrap()["ids"][0].as_u64().unwrap()
    }
    fn arc(s: &mut Session, centre: (i64, i64), start: f64, end: f64) {
        s.run("pcb.place.arc", json!({"board": 0, "layer": 0, "centre": [centre.0, centre.1], "radius": "2mm", "start": start, "end": end, "width": "0.2mm", "net": "A"})).unwrap();
    }
    fn joined(s: &Session, p: Point, q: Point) -> bool {
        s.project.boards[0].items.iter().any(|i| matches!(i.kind, pcb::Kind::Track { a, b, .. } if (a, b) == (p, q) || (a, b) == (q, p)))
    }
    fn drag(s: &mut Session, id: u64, dy: i64) -> Value {
        s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": id}], "dx": 0, "dy": dy})).unwrap()
    }

    #[test]
    fn a_dragged_pad_takes_only_copper_of_its_net_and_layer() {
        let mut s = board();
        let p = pad(&mut s);
        let own = line(&mut s, 0, (-5 * MM, 0), (0, 0), "A");
        let other = line(&mut s, 1, (-5 * MM, MM), (0, 0), "B");
        let under = line(&mut s, 1, (-5 * MM, -MM), (0, 0), "A");
        let off = line(&mut s, 0, (-5 * MM, 3 * MM), (-300_000, 200_000), "A");
        let via = s.run("pcb.place.via", json!({"board": 0, "at": [500_000, 0], "diameter": "0.4mm", "hole": "0.2mm", "net": "A"})).unwrap()["id"].as_u64().unwrap();
        let below = line(&mut s, 1, (500_000, 0), (5 * MM, 0), "A");
        drag(&mut s, p, 2 * MM);
        assert_eq!(ends(&s, own).1, pt(0, 2 * MM), "own track");
        assert_eq!(ends(&s, other).1, pt(0, 0), "other net on the other layer");
        assert_eq!(ends(&s, under).1, pt(0, 0), "a top pad does not take a bottom track");
        assert_eq!(ends(&s, off).1, pt(-300_000, 2_200_000), "off-centre end");
        assert_eq!(ends(&s, below).0, pt(500_000, 2 * MM), "track on the via in the pad");
        assert!(s.project.boards[0].items.iter().any(|i| i.id == Id(via) && matches!(&i.kind, pcb::Kind::Via(v) if v.at == pt(500_000, 2 * MM))), "via in pad");
    }

    #[test]
    fn an_arc_on_a_dragged_pad_stays_joined_to_it() {
        let mut s = board();
        let p = pad(&mut s);
        arc(&mut s, (0, -2 * MM), 0.0, 90.0);
        drag(&mut s, p, 2 * MM);
        assert!(joined(&s, pt(0, 0), pt(0, 2 * MM)));
    }

    #[test]
    fn a_dragged_track_stays_on_the_arc_it_ended_on() {
        let mut s = board();
        let t = line(&mut s, 0, (0, 0), (5 * MM, 0), "A");
        arc(&mut s, (5 * MM, 2 * MM), 270.0, 0.0);
        drag(&mut s, t, -MM);
        assert!(joined(&s, pt(5 * MM, 0), pt(4 * MM, -MM)));
    }

    #[test]
    fn a_dragged_track_stays_in_the_pad_it_ended_off_centre_in() {
        let mut s = board();
        pad(&mut s);
        let t = line(&mut s, 0, (300_000, 200_000), (5 * MM, 200_000), "A");
        drag(&mut s, t, -2 * MM);
        assert!(joined(&s, pt(300_000, 200_000), pt(2_300_000, -1_800_000)));
    }

    /// The corners of the one path on the board from `from`, which must reach the last corner.
    fn path(s: &Session, from: Point) -> Vec<Point> {
        let mut left: Vec<(Point, Point)> = s.project.boards[0].items.iter().filter_map(|i| if let pcb::Kind::Track { a, b, .. } = i.kind { Some((a, b)) } else { None }).collect();
        let mut out = vec![from];
        while let Some(i) = left.iter().position(|t| t.0 == out[out.len() - 1] || t.1 == out[out.len() - 1]) {
            let (a, b) = left.remove(i);
            out.push(if a == out[out.len() - 1] { b } else { a });
        }
        assert!(left.is_empty(), "one path: {out:?}, and {left:?}");
        out
    }

    #[test]
    fn a_diagonal_into_a_pad_gets_a_straight_piece_and_no_doubled_back_corner() {
        // SUSP_IND of the USB hub: a diagonal with a short level piece into its pad.
        for far_end in [true, false] {
            for (dx, dy) in [(-1000, -1000), (-300, -300), (0, -2500), (300, 300), (1000, 1000), (2000, 2000), (0, 3000), (4000, 0)] {
                let mut s = board();
                pad(&mut s);
                let mut way = vec![(0, 0), (-1000, 0), (-4000, 3000)];
                if far_end {
                    way.push((-4000, 9000));
                }
                let ids: Vec<u64> = way.windows(2).map(|w| line(&mut s, 0, (w[0].0 * 1000, w[0].1 * 1000), (w[1].0 * 1000, w[1].1 * 1000), "A")).collect();
                let r = s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": ids[1]}], "dx": dx * 1000, "dy": dy * 1000})).unwrap();
                let p = path(&s, pt(0, 0));
                let tag = format!("{far_end} {dx},{dy}: {p:?} {r}");
                assert!(!far_end || p[p.len() - 1] == pt(-4 * MM, 9 * MM), "{tag}");
                for w in p.windows(2) {
                    let v = w[1] - w[0];
                    assert!(v.x == 0 || v.y == 0 || v.x.abs() == v.y.abs(), "{tag}");
                }
                for w in p.windows(3) {
                    assert!((w[1] - w[0]).dot(w[2] - w[1]) >= 0, "no sharp corner {tag}");
                }
            }
        }
        // Dragged a little up and right the level piece is used up: straight up out of the pad.
        let mut s = board();
        pad(&mut s);
        line(&mut s, 0, (0, 0), (-MM, 0), "A");
        let t = line(&mut s, 0, (-MM, 0), (-4 * MM, 3 * MM), "A");
        s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": t}], "dx": MM, "dy": MM})).unwrap();
        assert_eq!(path(&s, pt(0, 0)), [pt(0, 0), pt(0, MM), pt(-3 * MM, 4 * MM)]);
    }

    #[test]
    fn a_branch_from_the_middle_of_a_dragged_track_stays_joined() {
        let mut s = board();
        let t = line(&mut s, 0, (0, 0), (10 * MM, 0), "A");
        let branch = line(&mut s, 0, (5 * MM, 0), (7 * MM, 5 * MM), "A");
        drag(&mut s, t, -MM);
        // It stretches along its own line.
        assert_eq!(ends(&s, branch), (pt(4_600_000, -MM), pt(7 * MM, 5 * MM)));
    }

    #[test]
    fn a_track_slid_off_the_middle_of_a_trunk_stays_joined_to_it() {
        // At 45 degrees it slides along the trunk; past the trunk's end a piece joins it there.
        for (to, by, at, piece) in [((7 * MM, 2 * MM), (0, MM), pt(4 * MM, 0), None), ((5 * MM, 5 * MM), (6 * MM, 0), pt(11 * MM, MM), Some(pt(10 * MM, 0)))] {
            let mut s = board();
            line(&mut s, 0, (0, 0), (10 * MM, 0), "A");
            let t = line(&mut s, 0, (5 * MM, 0), to, "A");
            let r = s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": t}], "dx": by.0, "dy": by.1})).unwrap();
            assert_eq!(ends(&s, t).0, at, "{to:?}");
            assert_eq!(r["tracks_added"], usize::from(piece.is_some()));
            assert!(piece.is_none_or(|p| joined(&s, p, at)), "{to:?}");
        }
        // Slid along the trunk it is still on it, so nothing is added.
        let mut s = board();
        line(&mut s, 0, (0, 0), (10 * MM, 0), "A");
        let t = line(&mut s, 0, (5 * MM, 0), (5 * MM, 5 * MM), "A");
        let r = s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": t}], "dx": "2mm", "dy": 0})).unwrap();
        assert_eq!(r["tracks_added"], 0);
    }

    #[test]
    fn a_neighbour_is_not_shortened_past_what_is_joined_to_it() {
        for via in [false, true] {
            let mut s = board();
            let t = line(&mut s, 0, (0, 0), (5 * MM, 0), "A");
            let n = line(&mut s, 0, (5 * MM, 0), (5 * MM, 10 * MM), "A");
            if via {
                s.run("pcb.place.via", json!({"board": 0, "at": [5 * MM, MM], "diameter": "0.4mm", "hole": "0.2mm", "net": "A"})).unwrap();
            } else {
                line(&mut s, 0, (5 * MM, MM), (8 * MM, MM), "A");
            }
            drag(&mut s, t, 2 * MM);
            assert_eq!(ends(&s, n), (pt(5 * MM, MM), pt(5 * MM, 10 * MM)), "via {via}");
            assert_eq!(ends(&s, t).1, pt(5 * MM, 2 * MM), "it meets the neighbour's middle, via {via}");
        }
    }

    #[test]
    fn a_via_dragged_from_the_middle_of_a_track_takes_it_along() {
        let mut s = board();
        line(&mut s, 0, (0, 0), (10 * MM, 0), "A");
        let via = s.run("pcb.place.via", json!({"board": 0, "at": [5 * MM, 0], "diameter": "0.6mm", "hole": "0.3mm", "net": "A"})).unwrap()["id"].as_u64().unwrap();
        drag(&mut s, via, MM);
        // The track stays level and a 45 degree piece on each side reaches the via.
        let path = [pt(0, 0), pt(4 * MM, 0), pt(5 * MM, MM), pt(6 * MM, 0), pt(10 * MM, 0)];
        assert!(path.windows(2).all(|w| joined(&s, w[0], w[1])));
    }

    #[test]
    fn a_bent_track_keeps_what_joins_its_middle() {
        // A via at 5 mm splits the track; a branch at 2 mm and an arc at 8 mm hang on its middle.
        let mut s = board();
        line(&mut s, 0, (0, 0), (10 * MM, 0), "A");
        line(&mut s, 0, (2 * MM, -3 * MM), (2 * MM, 0), "A");
        arc(&mut s, (8 * MM, 2 * MM), 270.0, 0.0);
        let via = s.run("pcb.place.via", json!({"board": 0, "at": [5 * MM, 0], "diameter": "0.6mm", "hole": "0.3mm", "net": "A"})).unwrap()["id"].as_u64().unwrap();
        assert_eq!(drag(&mut s, via, MM)["tracks_added"], 3, "the split, and a piece for each joint");
        let joined = |q: Point| s.project.boards[0].items.iter().any(|i| matches!(i.kind, pcb::Kind::Track { a, b, .. } if a == q && b != q && b.y > 0));
        assert!(joined(pt(2 * MM, 0)));
        assert!(joined(pt(8 * MM, 0)));
    }

    #[test]
    fn a_track_dragged_along_keeps_what_joins_its_middle() {
        let mut s = board();
        let t = line(&mut s, 0, (0, 0), (10 * MM, 0), "A");
        let other = line(&mut s, 0, (10 * MM, 0), (10 * MM, 5 * MM), "A");
        line(&mut s, 0, (2 * MM, -3 * MM), (2 * MM, 0), "A");
        let r = s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": t}, {"in": "board", "board": 0, "id": other}], "dx": 0, "dy": "1mm"})).unwrap();
        assert_eq!(r["tracks_added"], 1);
        // The piece added goes on in a straight line from the branch, so they are one track.
        assert_eq!(r["joined"].as_array().map(Vec::len), Some(1), "{r}");
        let ends = [pt(2 * MM, -3 * MM), pt(2 * MM, MM)];
        assert!(s.project.boards[0].items.iter().any(|i| matches!(i.kind, pcb::Kind::Track { a, b, .. } if ends == [a, b] || ends == [b, a])));
    }

    fn to_overlay(s: &mut Session) {
        for i in &mut s.project.boards[0].items {
            i.net = None;
            if let pcb::Kind::Track { layer, .. } | pcb::Kind::Arc { layer, .. } = &mut i.kind {
                *layer = pcb::Layer::TopOverlay;
            }
        }
    }

    #[test]
    fn a_drawing_line_takes_its_neighbours_along_without_new_pieces() {
        let mut s = board();
        let t = line(&mut s, 0, (0, 0), (5 * MM, 0), "A");
        // One line carries straight on from one end, two meet the other.
        let on = line(&mut s, 0, (5 * MM, 0), (9 * MM, 0), "A");
        let up = line(&mut s, 0, (0, 0), (0, 3 * MM), "A");
        let left = line(&mut s, 0, (0, 0), (-3 * MM, 0), "A");
        to_overlay(&mut s);
        assert_eq!(drag(&mut s, t, MM)["tracks_added"], 0);
        assert_eq!(ends(&s, on).0, pt(5 * MM, MM));
        assert_eq!((ends(&s, up).0, ends(&s, left).0), (pt(0, MM), pt(0, MM)));
    }

    #[test]
    fn a_drawing_arc_between_dragged_lines_moves_with_them() {
        let mut s = board();
        let a = line(&mut s, 0, (0, 0), (5 * MM, 0), "A");
        let b = line(&mut s, 0, (7 * MM, 2 * MM), (7 * MM, 6 * MM), "A");
        arc(&mut s, (5 * MM, 2 * MM), 270.0, 0.0);
        to_overlay(&mut s);
        let r = s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": a}, {"in": "board", "board": 0, "id": b}], "dx": 0, "dy": "1mm"})).unwrap();
        assert_eq!(r["tracks_added"], 0);
        assert!(s.project.boards[0].items.iter().any(|i| matches!(&i.kind, pcb::Kind::Arc { arc, .. } if arc.centre == pt(5 * MM, 3 * MM))));
    }

    #[test]
    fn what_moved_in_the_same_drag_is_not_joined_again() {
        // The shorter track lands on the line the longer one has just left.
        let mut s = board();
        let long = line(&mut s, 0, (0, 0), (10 * MM, 0), "A");
        let short = line(&mut s, 0, (2 * MM, -MM), (8 * MM, -MM), "A");
        let r = s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": long}, {"in": "board", "board": 0, "id": short}], "dx": 0, "dy": "1mm"})).unwrap();
        assert_eq!(r["tracks_added"], 0);
    }

    #[test]
    fn a_dragged_drawing_line_gets_no_joining_pieces() {
        // Silk is drawing, not wiring: an arc, a line's middle or a branch on it is no connection.
        let mut s = board();
        // No command draws on silk (imports do): place on copper, then move it all to the overlay.
        let t = line(&mut s, 0, (0, 0), (5 * MM, 0), "A");
        line(&mut s, 0, (0, -5 * MM), (0, 5 * MM), "A");
        let other = line(&mut s, 0, (2 * MM, 0), (2 * MM, 3 * MM), "A");
        arc(&mut s, (5 * MM, 2 * MM), 270.0, 0.0);
        to_overlay(&mut s);
        assert_eq!(drag(&mut s, t, -MM)["tracks_added"], 0);
        // Nor when it goes as part of a selection.
        let r = s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": t}, {"in": "board", "board": 0, "id": other}], "dx": 0, "dy": "1mm"})).unwrap();
        assert_eq!(r["tracks_added"], 0);
    }

    #[test]
    fn a_picked_track_does_not_hang_a_piece_back_where_the_trunk_was() {
        let mut s = board();
        let left = line(&mut s, 0, (-5 * MM, 0), (0, 0), "A");
        let branch = line(&mut s, 0, (5 * MM, 0), (8 * MM, 3 * MM), "A");
        let right = line(&mut s, 0, (10 * MM, 0), (15 * MM, 0), "A");
        line(&mut s, 0, (0, 0), (10 * MM, 0), "A");
        let items: Vec<_> = [left, branch, right].iter().map(|id| json!({"in": "board", "board": 0, "id": id})).collect();
        let r = s.run("pcb.drag", json!({"items": items, "dx": 0, "dy": "5mm"})).unwrap();
        let old = pt(5 * MM, 0);
        assert!(s.project.boards[0].items.iter().all(|i| !matches!(i.kind, pcb::Kind::Track { a, b, .. } if a == old || b == old)), "no piece hangs back to where the trunk left ({r})");
        assert!(s.project.boards[0].items.iter().any(|i| matches!(i.kind, pcb::Kind::Track { a, b, .. } if on_segment(pt(5 * MM, 5 * MM), (a, b)))), "the branch stays on the trunk ({r})");
    }

    #[test]
    fn two_picked_tracks_stay_on_the_pad_they_leave() {
        let mut s = board();
        pad(&mut s);
        let t1 = line(&mut s, 0, (0, 0), (5 * MM, 0), "A");
        let t2 = line(&mut s, 0, (5 * MM, 0), (10 * MM, 0), "A");
        s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": t1}, {"in": "board", "board": 0, "id": t2}], "dx": 0, "dy": "2mm"})).unwrap();
        assert!(joined(&s, pt(0, 0), pt(0, 2 * MM)), "the pad is joined to the moved tracks");
    }

    #[test]
    fn a_drag_leaves_no_zero_length_track() {
        let mut s = board();
        let a = line(&mut s, 0, (0, 0), (5 * MM, 0), "A");
        let b = line(&mut s, 0, (0, 5 * MM), (10 * MM, 5 * MM), "A");
        line(&mut s, 0, (5 * MM, 0), (5 * MM, 5 * MM), "A");
        let r = s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": a}, {"in": "board", "board": 0, "id": b}], "dx": 0, "dy": "5mm"})).unwrap();
        let zero = s.project.boards[0].items.iter().filter(|i| matches!(i.kind, pcb::Kind::Track { a, b, .. } if a == b)).count();
        assert_eq!(zero, 0, "{r}");
    }

    #[test]
    fn a_picked_dot_of_copper_moves_with_the_drag() {
        let mut s = board();
        let a = line(&mut s, 0, (0, 0), (5 * MM, 0), "A");
        let dot = line(&mut s, 0, (20 * MM, 0), (25 * MM, 0), "B");
        for i in &mut s.project.boards[0].items {
            if i.id == Id(dot) && let pcb::Kind::Track { a, b, .. } = &mut i.kind {
                *b = *a;
            }
        }
        let r = s.run("pcb.drag", json!({"items": [{"in": "board", "board": 0, "id": a}, {"in": "board", "board": 0, "id": dot}], "dx": 0, "dy": "2mm"})).unwrap();
        assert!(r["moved"].as_u64() > Some(0), "{r}");
        let at = s.project.boards[0].items.iter().find(|i| i.id == Id(dot)).map(|i| i.kind.clone());
        assert!(matches!(at, Some(pcb::Kind::Track { a, b, .. }) if a == b && a == pt(20 * MM, 2 * MM)), "a dot moves and stays: {at:?}");
    }

    #[test]
    fn a_zero_length_track_the_drag_did_not_make_stays() {
        let mut s = board();
        let a = line(&mut s, 0, (0, 0), (5 * MM, 0), "A");
        let dot = line(&mut s, 0, (20 * MM, 0), (25 * MM, 0), "B");
        for i in &mut s.project.boards[0].items {
            if i.id == Id(dot) && let pcb::Kind::Track { a, b, .. } = &mut i.kind {
                *b = *a;
            }
        }
        drag(&mut s, a, 2 * MM);
        assert!(s.project.boards[0].items.iter().any(|i| i.id == Id(dot)), "it is not this drag's to remove");
    }

    #[test]
    fn the_order_of_picked_tracks_does_not_change_the_board() {
        let build = || {
            let mut s = board();
            let a = line(&mut s, 0, (0, 0), (10 * MM, 0), "A");
            let b = line(&mut s, 0, (0, 5 * MM), (10 * MM, 5 * MM), "A");
            line(&mut s, 0, (5 * MM, 0), (5 * MM, -3 * MM), "A");
            line(&mut s, 0, (5 * MM, 5 * MM), (5 * MM, 8 * MM), "A");
            (s, a, b)
        };
        let [first, second] = [false, true].map(|swap| {
            let (mut s, a, b) = build();
            let ids = if swap { [b, a] } else { [a, b] };
            let items: Vec<_> = ids.iter().map(|id| json!({"in": "board", "board": 0, "id": id})).collect();
            s.run("pcb.drag", json!({"items": items, "dx": 0, "dy": "2mm"})).unwrap();
            s.project.boards.clone()
        });
        assert_eq!(first, second);
    }

    #[test]
    fn a_dragged_part_leaves_another_nets_track_under_its_pad() {
        let mut s = crate::session();
        let script: Value = serde_json::from_str(include_str!("../../../../examples/led-board/design.json")).unwrap();
        s.run_script(&script).unwrap();
        let r1 = s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap();
        let p = r1.footprint.items.iter().find_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(r1.placement.apply(p.at)) } else { None }).unwrap();
        let id = r1.id.0;
        let other = line(&mut s, 1, (p.x - 3 * MM, p.y - 3 * MM), (p.x, p.y), "OTHER");
        drag(&mut s, id, MM);
        assert_eq!(ends(&s, other).1, p);
    }
}
