//! Where net names go on tracks and pads, so that nothing drawn later covers them.

use super::{BoardCache, Xf, drill, shape};
use coppercraft_model::geom::{Coord, Point, Rect};
use coppercraft_model::pcb;
use egui::{Pos2, Vec2};

/// A stretch of a track, in nm from its start.
pub(super) type Span = (f64, f64);

/// The height of the name on a track this wide, in nm.
pub(super) fn height(width: Coord) -> f64 {
    width as f64 * 0.7
}

/// How much longer than its name a stretch must be to take it.
pub(super) const ROOM: f64 = 1.3;

/// What is worked out the first time a name is drawn on a track or pad.
pub(super) enum Covers {
    /// The stretches covered, each with the layer of what covers it (MultiLayer for all that is drilled).
    Track(Vec<(pcb::Layer, Span)>),
    /// The size of the text on the pad, and where its middle goes.
    Pad(Span, Option<Point>),
}

/// Silkscreen, mechanical drawing and the like. Masks and paste are see-through, and lie on every pad.
fn drawing(l: pcb::Layer) -> bool {
    use pcb::Layer::{BottomPaste, BottomSolder, Copper, MultiLayer, Plane, TopPaste, TopSolder};
    !matches!(l, Copper(_) | Plane(_) | MultiLayer | TopSolder | BottomSolder | TopPaste | BottomPaste)
}

/// What can lie over a name: a [`BoardCache`]'s primitives, to read on any thread.
#[derive(Clone, Copy)]
struct Above<'a> {
    prims: &'a [super::Prim],
    tess: &'a [Option<super::Tess>],
    tree: &'a rstar::RTree<super::Entry>,
}

impl<'a> Above<'a> {
    fn near(self, i: usize, r: Rect) -> impl Iterator<Item = usize> + 'a {
        self.tree.locate_in_envelope_intersecting(&rstar::AABB::from_corners([r.min.x, r.min.y], [r.max.x, r.max.y])).map(|e| e.data).filter(move |n| *n != i)
    }

    fn rings(self, i: usize) -> Vec<Vec<Point>> {
        let k = &self.prims[i].1;
        if let pcb::Kind::Text(t) = k {
            // The strokes the cache holds are the ones `text_box` would lay out again.
            let r = if t.font.is_stroke() && self.tess[i].is_some() { super::bounds(k, self.tess[i].as_ref()) } else { super::text_box(t) };
            return vec![vec![r.min, Point { x: r.max.x, y: r.min.y }, r.max, Point { x: r.min.x, y: r.max.y }]];
        }
        shape::item_rings(k, 0).unwrap_or_default()
    }

    fn track_covers(self, i: usize) -> Covers {
        let (layer, pcb::Kind::Track { a, b, width, .. }, _) = &self.prims[i] else { return Covers::Track(vec![]) };
        let half = height(*width) / 2.0;
        let on = |(l, k, _): &super::Prim| match k {
            _ if drill(k).is_some() => Some(pcb::Layer::MultiLayer),
            pcb::Kind::Pad(_) if l == layer || *l == pcb::Layer::MultiLayer => Some(*l),
            pcb::Kind::Pad(_) | pcb::Kind::Pour(_) => None,
            _ => Some(*l).filter(|l| drawing(*l)),
        };
        let found = self.near(i, Rect::new(*a, *b).inflate(half as Coord + 1)).filter_map(|n| Some((on(&self.prims[n])?, self.rings(n))));
        Covers::Track(found.flat_map(|(l, rings)| rings.into_iter().filter_map(move |ring| Some((l, covered(&ring, *a, *b, half)?)))).collect())
    }
}

/// From this many tracks on it is worth starting threads for what covers them.
const MANY: usize = 64;

impl BoardCache {
    fn above(&self) -> Above<'_> {
        Above { prims: &self.prims, tess: &self.tess, tree: &self.tree }
    }

    /// Find what covers each of `tracks` not looked at before, on all cores when they are many: the
    /// first frame in which the names of a whole board are big enough to read has thousands.
    pub(super) fn cover_tracks(&self, tracks: impl Iterator<Item = usize>) {
        let mut known = self.free.borrow_mut();
        let new: Vec<usize> = tracks.filter(|i| !known.contains_key(i)).collect();
        if new.len() >= MANY {
            let above = self.above();
            known.extend(new.iter().copied().zip(super::par::each(&new, |i| above.track_covers(*i))));
        }
    }

    /// The parts of track `i` that nothing on the layers in `over` covers, and those that no pad or via covers.
    pub(super) fn free_spans(&self, i: usize, over: &[pcb::Layer]) -> [Vec<Span>; 2] {
        let (layer, pcb::Kind::Track { a, b, .. }, _) = &self.prims[i] else { return Default::default() };
        let mut known = self.free.borrow_mut();
        let Covers::Track(covers) = known.entry(i).or_insert_with(|| self.above().track_covers(i)) else { return Default::default() };
        let seen = |drawings: bool| covers.iter().filter(|(l, _)| l == layer || over.contains(l) && (drawings || !drawing(*l))).map(|c| c.1).collect();
        [true, false].map(|drawings| free(seen(drawings), a.distance(*b)))
    }

    /// The middle of the text on pad `i`: the pad's, or when a via covers that, the longest free part of
    /// the pad along its middle or either side. `room` is the space for the text along `angle` and across
    /// it, `text` its size. None when it fits nowhere.
    pub(super) fn pad_spot(&self, i: usize, at: Point, angle: f64, room: Span, text: Span) -> Option<Point> {
        let mut known = self.free.borrow_mut();
        if let Some(Covers::Pad(size, spot)) = known.get(&i)
            && *size == text
        {
            return *spot;
        }
        let spot = self.find_pad_spot(i, at, angle, room, text);
        known.insert(i, Covers::Pad(text, spot));
        spot
    }

    fn find_pad_spot(&self, i: usize, at: Point, angle: f64, room: Span, text: Span) -> Option<Point> {
        let above = self.above();
        let vias: Vec<_> = above.near(i, super::bounds(&self.prims[i].1, None)).filter(|&n| drill(&self.prims[n].1).is_some()).flat_map(|n| above.rings(n)).collect();
        if vias.is_empty() {
            return Some(at);
        }
        let aside = ((room.1 - text.1) / 2.0).max(0.0);
        let (mut best, mut spot) = (text.0 * 1.1, None);
        for row in [0.0, aside, -aside] {
            let mid = Point::polar(at, row as Coord, angle + 90.0);
            let [a, b] = [-0.5, 0.5].map(|t| Point::polar(mid, (room.0 * t) as Coord, angle));
            let spans = free(vias.iter().filter_map(|ring| covered(ring, a, b, text.1 / 2.0)).collect(), a.distance(b));
            if row == 0.0 && spans.iter().any(|(s, e)| *s <= (room.0 - text.0) / 2.0 && *e >= (room.0 + text.0) / 2.0) {
                return Some(at);
            }
            for (s, e) in spans {
                if e - s > best {
                    (best, spot) = (e - s, Some(Point::polar(a, ((s + e) / 2.0) as Coord, angle)));
                }
            }
        }
        spot
    }
}

/// The stretch of the line from `a` to `b` that `ring` covers, for writing `half` tall to each side.
fn covered(ring: &[Point], a: Point, b: Point, half: f64) -> Option<Span> {
    let (d, len) = (b - a, a.distance(b));
    if len == 0.0 {
        return None;
    }
    let (ux, uy) = (d.x as f64 / len, d.y as f64 / len);
    let pts: Vec<(f64, f64)> = ring.iter().map(|q| ((q.x - a.x) as f64, (q.y - a.y) as f64)).map(|(x, y)| (x * ux + y * uy, y * ux - x * uy)).collect();
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    for (i, &p) in pts.iter().enumerate() {
        let q = pts[(i + 1) % pts.len()];
        // The part of this edge within the band the writing takes.
        let Some((s, t)) = clip(p.1, q.1 - p.1, -half, half, (0.0, 1.0)) else { continue };
        for x in [s, t].map(|t| p.0 + (q.0 - p.0) * t) {
            (lo, hi) = (lo.min(x), hi.max(x));
        }
    }
    (lo < hi).then_some((lo, hi))
}

/// The part of `t` where `at + t * step` lies between `lo` and `hi`.
fn clip(at: f64, step: f64, lo: f64, hi: f64, t: Span) -> Option<Span> {
    if step == 0.0 {
        return (lo..=hi).contains(&at).then_some(t);
    }
    let (p, q) = ((lo - at) / step, (hi - at) / step);
    let (s, e) = (t.0.max(p.min(q)), t.1.min(p.max(q)));
    (s < e).then_some((s, e))
}

/// What is left of a track `len` long.
fn free(mut covered: Vec<Span>, len: f64) -> Vec<Span> {
    covered.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut out, mut from) = (vec![], 0.0f64);
    for (s, e) in covered {
        if s > from {
            out.push((from, s.min(len)));
        }
        from = from.max(e);
    }
    if from < len {
        out.push((from, len));
    }
    out.retain(|(s, e)| e > s);
    out
}

/// Where the names go, as the middle of each in nm along the track, best first, and how many of
/// them to write. Names `label` long keep their places while the view moves: one per stretch of about four label
/// lengths of each free part, or one in the middle of the longest. When none of those is whole in
/// `view` (the stretch of the track on screen), the longest free part in view gets one.
pub(super) fn places(free: &[Span], label: f64, view: Span) -> (Vec<f64>, usize) {
    let fits = |(s, e): &Span| e - s >= label * ROOM;
    let whole = |at: &f64| at - label / 2.0 >= view.0 && at + label / 2.0 <= view.1;
    let longest = |mut v: Vec<Span>| -> Vec<f64> {
        v.retain(fits);
        v.sort_by(|a, b| (b.1 - b.0).total_cmp(&(a.1 - a.0)));
        v.into_iter().map(|(s, e)| (s + e) / 2.0).collect()
    };
    let mut fixed: Vec<f64> = vec![];
    for (s, e) in free {
        let count = ((e - s) / (label * 4.0)).floor();
        fixed.extend((0..count as usize).map(|i| s + (e - s) * (i as f64 + 0.5) / count));
    }
    let one = fixed.is_empty();
    if one {
        // The first stands; the others wait in case another name is in its way.
        fixed = longest(free.to_vec());
    }
    if one && fixed.first().is_some_and(whole) || !one && fixed.iter().any(whole) {
        fixed.retain(whole);
        let count = if one { 1 } else { fixed.len() };
        return (fixed, count);
    }
    (longest(free.iter().map(|(s, e)| (s.max(view.0), e.min(view.1))).collect()), 1)
}

/// The stretch of the line from `a` to `b` inside the window `clip_to`, in nm from `a`.
pub(super) fn in_view(xf: &Xf, a: Point, b: Point, clip_to: egui::Rect) -> Span {
    let (p, q) = (xf.p(a), xf.p(b));
    let part = clip(p.x.into(), (q.x - p.x).into(), clip_to.min.x.into(), clip_to.max.x.into(), (0.0, 1.0))
        .and_then(|t| clip(p.y.into(), (q.y - p.y).into(), clip_to.min.y.into(), clip_to.max.y.into(), t));
    let len = a.distance(b);
    part.map_or((0.0, 0.0), |(s, e)| (s * len, e * len))
}

/// The box a name takes on screen, turned with its track.
pub(super) struct Name {
    pub at: Pos2,
    /// Along the writing, one long.
    pub along: Vec2,
    /// Half its length and half its height.
    pub half: Vec2,
}

impl Name {
    pub(super) fn meets(&self, other: &Name) -> bool {
        let d = other.at - self.at;
        if d.length() > self.half.length() + other.half.length() {
            return false;
        }
        let reach = |n: &Name, axis: Vec2| n.half.x * n.along.dot(axis).abs() + n.half.y * n.along.rot90().dot(axis).abs();
        [self.along, self.along.rot90(), other.along, other.along.rot90()].into_iter().all(|axis| d.dot(axis).abs() < reach(self, axis) + reach(other, axis))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LayerLook, board, rgb, scene};
    use coppercraft_model::geom::pt;
    use egui::{Shape, vec2};

    const MM: Coord = 1_000_000;

    fn item(id: u64, kind: pcb::Kind) -> pcb::Item {
        pcb::Item { id: coppercraft_model::Id(id), origin: None, net: Some(pcb::NetId(0)), kind }
    }

    fn track(id: u64, a: Point, b: Point) -> pcb::Item {
        item(id, pcb::Kind::Track { layer: pcb::Layer::Copper(0), a, b, width: MM / 2 })
    }

    fn pad(id: u64, at: Point, size: Point) -> pcb::Item {
        item(id, pcb::Kind::Pad(pcb::Pad {
            name: String::new(), at, angle: 0.0, layer: pcb::Layer::Copper(0), shape: pcb::PadShape::Rect,
            size, bottom: None, mid: None, expansion: Default::default(), hole: None, net: None,
        }))
    }

    /// The texts on a board of net PLLFILT, with their middles and heights in mm.
    fn texts(items: Vec<pcb::Item>) -> Vec<(String, [f32; 2], f32)> {
        let b = pcb::Board { nets: ["PLLFILT"].map(|name| pcb::Net { name: name.into() }).into(), items: items.into_iter().map(Into::into).collect(), ..Default::default() };
        let xf = Xf { screen: egui::pos2(400.0, 400.0), centre: Pos2::ZERO, zoom: 1.0 };
        let looks = [pcb::Layer::Copper(0), pcb::Layer::MultiLayer, pcb::Layer::TopOverlay].map(|l| LayerLook::new(l, rgb(0xFF0000), true));
        let mm = |p: Pos2| [(p.x - 400.0) * 0.0254, (400.0 - p.y) * 0.0254];
        scene(|p| board(p, &xf, &b, &looks, pcb::Layer::Copper(0), None))
            .iter()
            .filter_map(|s| match s {
                Shape::Text(t) => Some((t.galley.job.text.clone(), mm(t.pos + egui::emath::Rot2::from_angle(t.angle) * (t.galley.size() / 2.0)), t.galley.size().y * 0.0254)),
                _ => None,
            })
            .collect()
    }

    /// The middles of the names on tracks: those on pads and vias are smaller.
    fn names(items: Vec<pcb::Item>) -> Vec<[f32; 2]> {
        let mut out: Vec<_> = texts(items).into_iter().filter(|t| t.0 == "PLLFILT" && t.2 > 0.38).map(|t| t.1).collect();
        out.sort_by(|a, b| a.partial_cmp(b).unwrap());
        out
    }

    fn via(id: u64, at: Point, diameter: Coord) -> pcb::Item {
        item(id, pcb::Kind::Via(pcb::Via { at, diameter, hole: diameter / 2, from: pcb::Layer::Copper(0), to: pcb::Layer::Copper(1), mask: Default::default() }))
    }

    #[test]
    fn the_text_of_a_pad_keeps_clear_of_a_via_in_it() {
        let long = pad(1, pt(0, 0), pt(8 * MM, MM));
        let at = |items| texts(items).into_iter().map(|t| t.1).collect::<Vec<_>>();
        let alone = at(vec![long.clone()]);
        assert!(alone.len() == 1 && alone[0][0].abs() < 0.05, "in the middle: {alone:?}");
        let aside = at(vec![long.clone(), via(2, pt(MM * 27 / 10, 0), MM * 6 / 10)]);
        assert!(aside.iter().any(|q| q[0].abs() < 0.05), "a via clear of the middle does not move it: {aside:?}");
        let moved = at(vec![long, via(2, pt(0, 0), MM)]);
        assert!(moved.len() == 2 && moved.iter().any(|q| q[0].abs() > 1.2), "beside the via, which has its own: {moved:?}");
        assert_eq!(at(vec![pad(1, pt(0, 0), pt(MM, MM)), via(2, pt(0, 0), MM * 6 / 10)]).len(), 1, "no room: only the via's");
    }

    #[test]
    fn what_covers_many_tracks_at_once_is_what_covers_each() {
        let mut items: Vec<pcb::Item> = (0..2 * super::MANY as u64).map(|n| track(n + 1, pt(0, n as Coord * MM / 2), pt(20 * MM, n as Coord * MM / 2))).collect();
        items.extend((0..40).map(|n| via(1_000 + n, pt(n as Coord * MM / 2, n as Coord * MM * 3 / 2), MM * 6 / 10)));
        let note = pcb::Text { on_baseline: false, layer: pcb::Layer::TopOverlay, at: pt(3 * MM, 2 * MM), text: "A NOTE".into(), height: 9 * MM, width: None, stroke: MM / 5, angle: 20.0, mirror: false, font: Default::default(), text_box: None };
        items.push(item(2_000, pcb::Kind::Text(note)));
        let b = pcb::Board { items: items.into_iter().map(Into::into).collect(), ..Default::default() };
        let (one, all) = (BoardCache::build(1, &b), BoardCache::build(1, &b));
        let tracks = || (0..one.prims.len()).filter(|&i| matches!(one.prims[i].1, pcb::Kind::Track { .. }));
        all.cover_tracks(tracks());
        assert_eq!(all.free.borrow().len(), tracks().count());
        let over = [pcb::Layer::TopOverlay, pcb::Layer::MultiLayer];
        let mut short = 0;
        for i in tracks() {
            let free = one.free_spans(i, &over);
            assert_eq!(all.free_spans(i, &over), free, "track {i}");
            short += usize::from(free[0] != free[1]);
        }
        assert!(short > 10, "the text covers only {short}");
    }

    #[test]
    fn a_name_keeps_clear_of_silkscreen_when_it_can() {
        let silk = |a, b| item(9, pcb::Kind::Track { layer: pcb::Layer::TopOverlay, a, b, width: MM / 5 });
        let t = track(1, pt(0, 0), pt(5 * MM, 0));
        let at = names(vec![t.clone(), silk(pt(5 * MM / 2, -MM), pt(5 * MM / 2, MM))]);
        assert!(at.len() == 1 && (at[0][0] - 2.5).abs() > 1.0, "beside the line: {at:?}");
        let at = names(vec![t, silk(pt(-MM, 0), pt(6 * MM, 0))]);
        assert!(at.len() == 1 && (at[0][0] - 2.5).abs() < 0.1, "under it all along: where it was: {at:?}");
    }

    /// On the USB hub example, the track ends in a long pad, which cut its name off.
    #[test]
    fn a_name_moves_off_the_pad_its_track_ends_in() {
        let t = track(1, pt(0, 0), pt(5 * MM, 0));
        let at = names(vec![t.clone()]);
        assert!(at.len() == 1 && (at[0][0] - 2.5).abs() < 0.1, "alone, in the middle: {at:?}");
        let at = names(vec![t.clone(), pad(2, pt(4 * MM, 0), pt(3 * MM, MM / 2))]);
        assert!(at.len() == 1 && (at[0][0] - 1.25).abs() < 0.1, "in the middle of what the pad leaves: {at:?}");
        // A via over the middle leaves two halves too short for the name: it is left out.
        let via = via(3, pt(5 * MM / 2, 0), 2 * MM);
        assert!(names(vec![t, via]).iter().all(|q| q[0] > 1.6 && q[0] < 3.4), "only the via's own name");
    }

    #[test]
    fn names_on_tracks_that_cross_do_not_overlap() {
        let cross = vec![track(1, pt(-2 * MM, 0), pt(2 * MM, 0)), track(2, pt(0, -2 * MM), pt(0, 2 * MM))];
        assert_eq!(names(cross).len(), 1);
        // Side by side on a slope they are clear of each other.
        assert_eq!(names(vec![track(1, pt(0, 0), pt(3 * MM, 3 * MM)), track(2, pt(MM, 0), pt(4 * MM, 3 * MM))]).len(), 2);
    }

    #[test]
    fn a_name_keeps_its_place_until_it_leaves_the_view() {
        let all = (0.0, 100.0);
        assert_eq!(places(&[all], 20.0, all), (vec![50.0], 1));
        assert_eq!(places(&[all], 10.0, all), (vec![25.0, 75.0], 2));
        assert_eq!(places(&[all], 20.0, (30.0, 100.0)), (vec![50.0], 1), "still whole in view");
        assert_eq!(places(&[all], 20.0, (60.0, 100.0)), (vec![80.0], 1), "gone from view: the middle of what shows");
        assert_eq!(places(&[(0.0, 30.0), (40.0, 100.0)], 20.0, all).0[0], 70.0, "the longest free part");
        assert_eq!(places(&[(0.0, 25.0), (80.0, 100.0)], 20.0, all).0, [0.0; 0], "no part is long enough");
    }

    #[test]
    fn what_a_pad_covers_counts_only_where_the_writing_goes() {
        let ring = [pt(40, -5), pt(60, -5), pt(60, 50), pt(40, 50)];
        assert_eq!(covered(&ring, pt(0, 0), pt(100, 0), 10.0), Some((40.0, 60.0)));
        assert_eq!(covered(&ring, pt(0, -20), pt(100, -20), 10.0), None);
        assert_eq!(free(vec![(40.0, 60.0), (90.0, 120.0), (-5.0, 10.0)], 100.0), [(10.0, 40.0), (60.0, 90.0)]);
        let name = |x: f32, y: f32| Name { at: egui::pos2(x, y), along: vec2(1.0, 0.0), half: vec2(10.0, 2.0) };
        assert!(name(0.0, 0.0).meets(&name(15.0, 3.0)) && !name(0.0, 0.0).meets(&name(15.0, 5.0)));
    }
}
