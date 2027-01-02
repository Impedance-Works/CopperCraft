//! Fabrication checks on the outer layers and the drills: silkscreen near solder mask openings
//! (SilkToSolderMaskClearance) and near other silkscreen (SilkToSilkClearance), thin solder mask
//! webs between openings (MinimumSolderMaskSliver), track ends that connect to nothing (NetAntennae) and parts taller than
//! allowed (Height).

use super::*;
use coppercraft_model::expansion::MASK_GROWTH;
use coppercraft_model::pcb::Sides;

/// A shape on the silk or solder mask layer of one side. Shapes of one `group` are one object
/// (a footprint's silk, a pad) and are not checked against each other.
pub(crate) struct Shape {
    pub(crate) geo: Geo,
    pub(crate) key: ItemRef,
    info: Info,
    group: usize,
    /// The copper of a part's pad that shows through this mask opening.
    copper: Option<Geo>,
}

/// Silk and mask shapes by side (0 top, 1 bottom, as seen in the world).
#[derive(Default)]
pub(crate) struct Outer {
    pub(crate) silk: [Vec<Shape>; 2],
    pub(crate) mask: [Vec<Shape>; 2],
}

/// Every pair of bounding boxes (by index) that come within `margin` of each other.
pub(crate) fn near_pairs(boxes: &[Rect], margin: Coord, mut f: impl FnMut(usize, usize)) {
    let mut idx: Vec<usize> = (0..boxes.len()).collect();
    idx.sort_by_key(|&i| boxes[i].min.x);
    for (a, &i) in idx.iter().enumerate() {
        let bi = boxes[i].inflate(margin);
        for &j in &idx[a + 1..] {
            let bj = boxes[j];
            if bj.min.x > bi.max.x {
                break;
            }
            if bi.intersects(&bj) {
                f(i, j);
            }
        }
    }
}

fn boxes(shapes: &[&Shape]) -> Vec<Rect> {
    shapes.iter().map(|s| s.geo.bbox).collect()
}

/// The largest length `key` of any rule of `kind`, so a sweep can skip pairs further apart.
pub(crate) fn widest(rules: &[Rule], kind: &RuleKind, key: &str) -> Coord {
    of_kind(rules, kind).iter().filter_map(|r| r.length(key)).map(|l| l.0).max().unwrap_or(0).max(0)
}

/// Whether a SilkToSolderMaskClearance rule is in Altium's Check Clearance To Exposed Copper mode.
fn to_exposed_copper(r: &Rule) -> bool {
    r.get("CLEARANCETOEXPOSEDCOPPER").is_some_and(|v| v.eq_ignore_ascii_case("true"))
}

/// Pairs are reported once whichever way round they were found.
pub(crate) fn ordered(a: &ItemRef, b: &ItemRef) -> (ItemRef, ItemRef) {
    if a <= b { (a.clone(), b.clone()) } else { (b.clone(), a.clone()) }
}

/// The box a text's strokes (or TrueType outlines) fill, grown by half the stroke, in the world.
/// Altium checks text by its rectangle too, and the box does not change when upside down text is
/// turned to read.
pub fn text_box(t: &Text, xf: Place) -> Option<Vec<Point>> {
    let t = &xf.words(t);
    let mut r = Rect::EMPTY;
    for (line, off) in font::text_lines(t) {
        let q: Rect = match &t.font {
            coppercraft_model::pcb::TextFont::Stroke | coppercraft_model::pcb::TextFont::StrokeAltium => font::strokes_sized(&line, t.height, t.wide(), t.mirror, t.font.altium_spacing()).iter().flat_map(|(a, b)| [*a + off, *b + off]).collect(),
            coppercraft_model::pcb::TextFont::TrueType { family, bold, italic } => {
                shapes::ttf::outlines_sized(&line, family, *bold, *italic, t.height, t.wide(), t.mirror).iter().flat_map(|p| p.outline.iter().map(|&q| q + off)).collect()
            }
        };
        r = r.union(q);
    }
    if r.is_empty() {
        return None;
    }
    let r = if t.font.is_stroke() { r.inflate(t.stroke / 2) } else { r };
    let from = font::cell_corner(t);
    Some([r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)].iter().map(|p| xf.p(from + p.rotated(t.angle))).collect())
}

impl Ctx<'_> {
    pub(crate) fn mfg(&mut self, board: &Board) {
        let outer = self.outer(board);
        if !self.switched_off(&RuleKind::SilkToSolderMaskClearance) {
            self.silk_to_mask(&outer);
        }
        self.silk_to_silk(&outer);
        self.slivers(&outer);
        self.hole_to_hole();
        self.antennae();
        self.heights(board);
    }

    /// The silk and solder mask shapes of both sides, as the Gerbers draw them: pad openings
    /// and those of vias left bare grow by their own mask expansion (else their SolderMaskExpansion
    /// rule's); a tented side has none.
    pub(crate) fn outer(&self, board: &Board) -> Outer {
        let expansions = coppercraft_model::expansion::Expansions::of(board);
        let mut out = Outer::default();
        let mut groups = 1;
        let mut visit = |cx: &Self, item: &Item, xf: Place, comp: Option<&Component>, outline: usize| {
            let key = match (&item.kind, comp) {
                (pcb::Kind::Pad(p), Some(c)) => ItemRef::Pad { designator: c.designator.clone(), pad: p.name.clone() },
                (_, Some(c)) => ItemRef::Part { designator: c.designator.clone(), id: item.id },
                (_, None) => ItemRef::Item(item.id),
            };
            // Pads, mask shapes and free text are each one object.
            let own = groups;
            groups += 1;
            let side = |top: bool| usize::from(top == xf.mirror());
            let (layer, geos, group) = match &item.kind {
                pcb::Kind::Pad(p) => {
                    let drawn = match p.layer {
                        Layer::TopSolder => Some(side(true)),
                        Layer::BottomSolder => Some(side(false)),
                        _ => None,
                    };
                    let sides: Vec<usize> = match p.layer {
                        Layer::MultiLayer => vec![0, 1],
                        l => cx.copper.targets(l, xf.mirror()).into_iter().filter_map(|q| cx.copper.side(q)).chain(drawn).collect(),
                    };
                    // A pad on the mask layer is the opening itself.
                    let own_exp = expansions.of_item(item, comp);
                    let e = if drawn.is_some() { 0 } else { own_exp.mask.unwrap_or(MASK_GROWTH) };
                    let size = p.size + pt(2 * e, 2 * e);
                    let Some(g) = pad_geo(xf.p(p.at), xf.angle(p.angle), p.shape, size) else { return };
                    // Mask over the pad's edge hides that much of its copper.
                    let shown = p.size + pt(2 * e.min(0), 2 * e.min(0));
                    let copper = if comp.is_some() && drawn.is_none() { pad_geo(xf.p(p.at), xf.angle(p.angle), p.shape, shown) } else { None };
                    let info = cx.info(item, comp);
                    for s in sides.into_iter().filter(|&s| drawn.is_some() || !own_exp.tented.on(s, xf.mirror())) {
                        out.mask[s].push(Shape { geo: g.clone(), key: key.clone(), info: info.clone(), group: own, copper: copper.clone() });
                    }
                    return;
                }
                pcb::Kind::Via(v) => {
                    let e = expansions.of_item(item, comp);
                    let d = v.diameter + 2 * e.mask.unwrap_or(MASK_GROWTH);
                    let Some((a, z)) = cx.copper.via(v, xf).filter(|_| e.tented != Sides { top: true, bottom: true }) else { return };
                    let Some(g) = pad_geo(xf.p(v.at), 0.0, PadShape::Round, pt(d, d)) else { return };
                    let info = cx.info(item, comp);
                    for s in (a..=z).filter_map(|q| cx.copper.side(q)).filter(|&s| !e.tented.on(s, xf.mirror())) {
                        out.mask[s].push(Shape { geo: g.clone(), key: key.clone(), info: info.clone(), group: own, copper: None });
                    }
                    return;
                }
                pcb::Kind::Text(t) => {
                    let Some(ring) = text_box(t, xf) else { return };
                    // A footprint's own text is part of it; free text stands alone.
                    (t.layer, vec![Geo::polygon(vec![ring])], if comp.is_some() { outline } else { own })
                }
                kind => {
                    let Some((layer, shape)) = shapes::Shape::of(kind, xf) else { return };
                    (layer, geos(shape, ARC_TOLERANCE), outline)
                }
            };
            let (list, s) = match layer {
                Layer::TopOverlay => (&mut out.silk, side(true)),
                Layer::BottomOverlay => (&mut out.silk, side(false)),
                Layer::TopSolder => (&mut out.mask, side(true)),
                Layer::BottomSolder => (&mut out.mask, side(false)),
                _ => return,
            };
            // Mask shapes drawn by hand are each their own opening.
            let group = if matches!(layer, Layer::TopSolder | Layer::BottomSolder) { own } else { group };
            let info = cx.info(item, comp);
            list[s].extend(geos.into_iter().map(|geo| Shape { geo, key: key.clone(), info: info.clone(), group, copper: None }));
        };
        // Free strokes are group 0, so a box drawn from four lines is one object.
        for item in &board.items {
            visit(self, item, Place::FREE, None, 0);
        }
        // A footprint's strokes are one object, numbered down from the top so they never meet the per-item ones.
        for (k, comp) in board.components.iter().enumerate() {
            for item in &comp.footprint.items {
                visit(self, item, Place::of(comp), Some(comp), usize::MAX - k);
            }
        }
        out
    }

    /// Silkscreen closer to a solder mask opening than SilkToSolderMaskClearance's
    /// MINSILKSCREENTOMASKGAP (0, touching, when no rule applies). Fabs clip such silk, so the
    /// marking is lost. A rule with CLEARANCETOEXPOSEDCOPPER measures to the copper of a part's
    /// pad that shows through the opening instead; Altium names no other object for that mode, so
    /// anything else is still measured to its opening.
    fn silk_to_mask(&mut self, outer: &Outer) {
        let margin = widest(self.rules, &RuleKind::SilkToSolderMaskClearance, "MINSILKSCREENTOMASKGAP");
        let mut seen: HashSet<(ItemRef, ItemRef)> = HashSet::new();
        let mut found = vec![];
        for s in 0..2 {
            let all: Vec<&Shape> = outer.silk[s].iter().chain(&outer.mask[s]).collect();
            let silk = outer.silk[s].len();
            near_pairs(&boxes(&all), margin, |i, j| {
                let (g, o) = match (i < silk, j < silk) {
                    (true, false) => (all[i], all[j]),
                    (false, true) => (all[j], all[i]),
                    _ => return,
                };
                // Altium's default rule scopes the pad first (IsPad) and the silk second.
                let rule = applicable(self.rules, &RuleKind::SilkToSolderMaskClearance, &o.info, Some(&g.info));
                let gap = rule.and_then(|r| r.length("MINSILKSCREENTOMASKGAP")).map_or(0, |l| l.0);
                let copper = o.copper.as_ref().filter(|_| rule.is_some_and(to_exposed_copper));
                let to = copper.unwrap_or(&o.geo);
                if !g.geo.bbox.inflate(gap).intersects(&to.bbox) {
                    return;
                }
                let (d, at) = distance(&g.geo, to);
                if (d > 0.0 && d + SLACK >= gap as f64) || !seen.insert((g.key.clone(), o.key.clone())) {
                    return;
                }
                let name = rule.map_or_else(|| format!("SilkToSolderMaskClearance {}", mm_str(gap)), |r| label(r, &mm_str(gap)));
                let what = if d <= 0.0 { "runs onto".to_string() } else { format!("is {:.3} mm from", to_mm(d.round() as Coord)) };
                let target = if copper.is_some() { "exposed copper" } else { "mask opening" };
                let message = format!("{name}: silkscreen {} {what} the {target} of {}; fabs clip it, so move the silk away", g.key, o.key);
                found.push(Violation { kind: Kind::SilkToSolderMask, message, at, items: vec![g.key.clone(), o.key.clone()] });
            });
        }
        self.out.extend(found);
    }

    /// Silkscreen of different objects closer than SilkToSilkClearance's gap: printed marks
    /// that run into each other cannot be read. Checked only where a rule applies.
    fn silk_to_silk(&mut self, outer: &Outer) {
        let margin = widest(self.rules, &RuleKind::SilkToSilkClearance, "SILKTOSILKCLEARANCE");
        let mut seen: HashSet<(ItemRef, ItemRef)> = HashSet::new();
        let mut found = vec![];
        for s in 0..2 {
            let all: Vec<&Shape> = outer.silk[s].iter().collect();
            near_pairs(&boxes(&all), margin, |i, j| {
                let (a, b) = (all[i], all[j]);
                if a.group == b.group {
                    return;
                }
                let Some(rule) = applicable(self.rules, &RuleKind::SilkToSilkClearance, &a.info, Some(&b.info)) else { return };
                let Some(gap) = rule.length("SILKTOSILKCLEARANCE").map(|l| l.0) else { return };
                let (d, at) = distance(&a.geo, &b.geo);
                if d + SLACK >= gap as f64 {
                    return;
                }
                let (ka, kb) = ordered(&a.key, &b.key);
                if !seen.insert((ka.clone(), kb.clone())) {
                    return;
                }
                let what = if d <= 0.0 { "overlap".to_string() } else { format!("are {:.3} mm apart", to_mm(d.round() as Coord)) };
                let message = format!("{}: silkscreen {ka} and {kb} {what}; move one of them (pcb.move) so both stay readable", label(rule, &mm_str(gap)));
                found.push(Violation { kind: Kind::SilkToSilk, message, at, items: vec![ka, kb] });
            });
        }
        self.out.extend(found);
    }

    /// Solder mask webs between two openings thinner than MinimumSolderMaskSliver's width: the
    /// fab cannot hold them and they flake off. Openings that touch merge into one and are fine.
    fn slivers(&mut self, outer: &Outer) {
        let margin = widest(self.rules, &RuleKind::MinimumSolderMaskSliver, "MINSOLDERMASKWIDTH");
        let mut seen: HashSet<(ItemRef, ItemRef)> = HashSet::new();
        let mut found = vec![];
        for s in 0..2 {
            let all: Vec<&Shape> = outer.mask[s].iter().collect();
            near_pairs(&boxes(&all), margin, |i, j| {
                let (a, b) = (all[i], all[j]);
                if a.group == b.group || a.key == b.key {
                    return;
                }
                let Some(rule) = applicable(self.rules, &RuleKind::MinimumSolderMaskSliver, &a.info, Some(&b.info)) else { return };
                let Some(min) = rule.length("MINSOLDERMASKWIDTH").map(|l| l.0) else { return };
                let (d, at) = distance(&a.geo, &b.geo);
                if d <= TOUCH || d + SLACK >= min as f64 {
                    return;
                }
                let (ka, kb) = ordered(&a.key, &b.key);
                if !seen.insert((ka.clone(), kb.clone())) {
                    return;
                }
                let message = format!(
                    "{}: the solder mask between {ka} and {kb} is {:.3} mm wide; shrink the mask expansion (SolderMaskExpansion rule or the pads' own) or lower this rule to what the fab can hold",
                    label(rule, &mm_str(min)),
                    to_mm(d.round() as Coord)
                );
                found.push(Violation { kind: Kind::MaskSliver, message, at, items: vec![ka, kb] });
            });
        }
        self.out.extend(found);
    }

    /// Track and arc ends on a net that touch no other copper of that net on their layer:
    /// stubs left over from routing, which act as antennas. NetAntennae's tolerance lets an end
    /// fall that far short of what it should reach.
    fn antennae(&mut self) {
        const CELL: Coord = 1_000_000;
        let mut grids = HashMap::new();
        // The free ends of each track or arc: points one of its segments ends on an odd number of times.
        let mut ends: HashMap<(usize, usize), Vec<(Point, u32)>> = HashMap::new();
        let mut widths: HashMap<usize, Coord> = HashMap::new();
        for (i, o) in self.objs.iter().enumerate() {
            if o.net.is_none() {
                continue;
            }
            grids.entry(o.layer).or_insert_with(|| coppercraft_geom::RectGrid::new(CELL)).insert(i, o.geo.bbox);
            if matches!(self.infos[o.info].kind, ObjectKind::Track | ObjectKind::Arc) {
                widths.insert(o.owner, (2.0 * o.geo.r).round() as Coord);
                let list = ends.entry((o.owner, o.layer)).or_default();
                for &(a, b) in &o.geo.segs {
                    if a == b {
                        continue;
                    }
                    for p in [a, b] {
                        match list.iter_mut().find(|(q, _)| *q == p) {
                            Some(e) => e.1 += 1,
                            None => list.push((p, 1)),
                        }
                    }
                }
            }
        }
        let mut first: HashMap<usize, usize> = HashMap::new();
        for (i, o) in self.objs.iter().enumerate() {
            first.entry(o.owner).or_insert(i);
        }
        let mut keys: Vec<_> = ends.keys().copied().collect();
        keys.sort_unstable();
        let mut found = vec![];
        for (owner, layer) in keys {
            let Some(rule) = applicable(self.rules, &RuleKind::NetAntennae, &self.infos[owner], None) else { continue };
            let head = &self.objs[first[&owner]];
            let (net, key) = (head.net, head.key.clone());
            let tolerance = rule.length("NETANTENNAETOLERANCE").map_or(0, |l| l.0) as f64;
            for &(p, count) in &ends[&(owner, layer)] {
                if count % 2 == 0 {
                    continue;
                }
                // The end's round cap is copper too: it joins whatever it overlaps.
                let probe = Geo::capsule(p, p, widths[&owner]);
                let reach = probe.bbox.inflate((tolerance + TOUCH).ceil() as Coord);
                let joined = grids.get(&layer).is_some_and(|grid| {
                    grid.any_candidate(reach, |j, _| {
                        let o = &self.objs[j];
                        o.owner != owner && o.net == net && distance(&probe, &o.geo).0 <= TOUCH + tolerance
                    })
                });
                if joined {
                    continue;
                }
                let message = format!(
                    "{}: {key} ends at ({:.3}, {:.3}) mm on {} without reaching anything else on its net; route it on to a pad, via or track, or delete the stub (edit.delete)",
                    label(rule, ""),
                    to_mm(p.x),
                    to_mm(p.y),
                    self.layer_label(layer)
                );
                found.push(Violation { kind: Kind::NetAntenna, message, at: p, items: vec![key.clone()] });
            }
        }
        self.out.extend(found);
    }

    /// Components whose tallest 3D body is outside the Height rule's min..max. Parts without
    /// bodies have no height and are skipped.
    fn heights(&mut self, board: &Board) {
        for c in &board.components {
            let Some(h) = c.footprint.bodies.iter().map(|b| b.height.max(b.standoff)).max().filter(|h| *h > 0) else { continue };
            let info = Info::part(board, c);
            let Some(rule) = applicable(self.rules, &RuleKind::Height, &info, None) else { continue };
            let RuleValues::Height(v) = rule.values() else { continue };
            let (msg, limit) = if let Some(m) = v.max.map(|l| l.0).filter(|m| h > *m) {
                ("over the maximum", m)
            } else if let Some(m) = v.min.map(|l| l.0).filter(|m| h < *m) {
                ("under the minimum", m)
            } else {
                continue;
            };
            let message = format!("{}: {} is {:.3} mm tall, {msg} {}; choose another part or change the rule", label(rule, ""), c.designator, to_mm(h), mm_str(limit));
            let at = c.placement.at;
            self.out.push(Violation { kind: Kind::Height, message, at, items: vec![ItemRef::Part { designator: c.designator.clone(), id: Id(0) }] });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(kind: RuleKind, key: &str, len: Coord) -> Rule {
        let mut r = Rule::new(kind, "R", 1);
        r.set(key, coppercraft_rules::format_length(len));
        r
    }

    fn item(id: u64, net: Option<NetId>, kind: pcb::Kind) -> Item {
        Item { id: Id(id), origin: None, net, kind }
    }

    fn pad(name: &str, at: Point, size: Coord, hole: Option<Coord>) -> Item {
        let hole = hole.map(|d| Hole { diameter: d, slot: None, plated: true });
        let layer = if hole.is_some() { Layer::MultiLayer } else { Layer::Copper(0) };
        item(1, None, pcb::Kind::Pad(Pad { name: name.into(), at, angle: 0.0, layer, shape: PadShape::Rect, size: pt(size, size), bottom: None, mid: None, expansion: Default::default(), hole, net: None }))
    }

    fn silk(id: u64, a: Point, b: Point) -> Item {
        item(id, None, pcb::Kind::Track { layer: Layer::TopOverlay, a, b, width: mm(0.15) })
    }

    fn part(designator: &str, at: Point, items: Vec<Item>) -> Component {
        let footprint = Footprint { name: "X".into(), description: String::new(), items, bodies: vec![] };
        Component { part: Default::default(), id: Id(0), origin: None, designator: designator.into(), placement: coppercraft_model::geom::BoardPlacement { at, rotation: 0.0, mirror: false }, footprint, params: vec![], unique_id: String::new(), locked: false }
    }

    fn kinds(b: &Board) -> Vec<Kind> {
        check(b).into_iter().map(|v| v.kind).collect()
    }

    #[test]
    fn silk_text_and_mask_layer_openings_count_for_silk_to_mask() {
        let mut b = Board::default();
        let text = Text { layer: Layer::TopOverlay, at: pt(mm(-1.0), mm(-0.2)), text: "R1".into(), height: mm(1.0), width: None, stroke: mm(0.15), angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false };
        b.components.push(part("R1", pt(0, 0), vec![pad("1", pt(0, 0), mm(1.0), None), item(2, None, pcb::Kind::Text(text))]).into());
        assert_eq!(kinds(&b), vec![Kind::SilkToSolderMask]);
        b.components[0].footprint.items.truncate(1);
        assert!(kinds(&b).is_empty());
        // An opening drawn on the solder mask layer is exposed copper too.
        let opening = coppercraft_geom::Polygon { outline: vec![pt(mm(4.0), 0), pt(mm(6.0), 0), pt(mm(6.0), mm(2.0)), pt(mm(4.0), mm(2.0))], holes: vec![] };
        b.items.push(item(3, None, pcb::Kind::Region { layer: Layer::TopSolder, polygon: opening, kind: RegionKind::Copper }).into());
        b.items.push(silk(4, pt(mm(3.0), mm(1.0)), pt(mm(7.0), mm(1.0))).into());
        assert_eq!(kinds(&b), vec![Kind::SilkToSolderMask]);
        // So is a pad on that layer; one on the paste layer opens no mask.
        for (layer, found) in [(Layer::TopSolder, 1), (Layer::TopPaste, 0)] {
            let mut window = pad("0", pt(mm(5.0), mm(1.0)), mm(1.0), None);
            if let pcb::Kind::Pad(p) = &mut window.kind {
                p.layer = layer;
            }
            b.items[0] = window.into();
            assert_eq!(kinds(&b).len(), found, "{layer:?}");
        }
    }

    #[test]
    fn a_boxed_text_box_wraps_and_follows_its_letter_width() {
        use coppercraft_model::pcb::{Text, TextBox, TextFont};
        let height = 1_000_000;
        let words = "AA AA";
        let normal = coppercraft_model::stroke_font::width_spaced(words, height, true);
        let text = |width, text_box| Text {
            layer: Layer::TopOverlay,
            at: pt(0, 0),
            text: words.into(),
            height,
            width,
            stroke: 0,
            angle: 0.0,
            mirror: false,
            font: TextFont::StrokeAltium,
            text_box,
            on_baseline: false,
        };
        let plain = Rect::new(pt(0, 0), pt(normal, height));
        let b = |t: &Text| super::text_box(t, Place::FREE).unwrap().into_iter().collect::<Rect>();
        let boxed = text(None, Some(TextBox { width: normal * 6 / 10, height: 5_000_000, justify: 3 }));
        let narrow = b(&boxed);
        assert!(narrow.width() < plain.width() && narrow.height() > plain.height(), "{narrow:?} vs {plain:?}");
        let wider = text(Some(2 * height), Some(TextBox { width: normal * 15 / 10, height: 5_000_000, justify: 3 }));
        let one = b(&text(None, Some(TextBox { width: normal * 15 / 10, height: 5_000_000, justify: 3 })));
        let two = b(&wider);
        assert!(two.width() < one.width() && two.height() > one.height(), "{two:?} vs {one:?}");
    }

    #[test]
    fn a_rule_to_exposed_copper_measures_to_the_pad_and_not_its_opening() {
        // A 1 mm pad opened 0.1 mm a side, and a 0.15 mm stroke whose near edge is `gap` from the copper.
        let line = |gap: f64| silk(2, pt(mm(-1.0), mm(0.575 + gap)), pt(mm(1.0), mm(0.575 + gap)));
        let mut p = pad("1", pt(0, 0), mm(1.0), None);
        let expand = |p: &mut Item, e: f64| {
            let pcb::Kind::Pad(p) = &mut p.kind else { panic!() };
            p.expansion.mask = Some(mm(e));
        };
        expand(&mut p, 0.1);
        let mut b = Board::default();
        b.components.push(part("R1", pt(0, 0), vec![p.clone(), line(0.05)]).into());
        let mut r = rule(RuleKind::SilkToSolderMaskClearance, "MINSILKSCREENTOMASKGAP", mm(0.02));
        r.set_scope1("IsPad");
        b.rules.push(r);
        let opening = check(&b);
        assert_eq!(opening.len(), 1, "without the key the opening counts");
        assert!(opening[0].message.contains("the mask opening of Pad R1-1"), "{}", opening[0].message);
        b.rules[0].set("CLEARANCETOEXPOSEDCOPPER", "TRUE");
        assert!(kinds(&b).is_empty(), "0.05 mm from the copper, 0.02 mm asked");
        // Closer than the gap, and on the copper, are still errors.
        for (gap, words) in [(0.01, "is 0.010 mm from the exposed copper of Pad R1-1"), (-0.1, "runs onto the exposed copper of Pad R1-1")] {
            b.components[0].footprint.items[1] = line(gap);
            let v = check(&b);
            assert_eq!(v.len(), 1, "{gap}");
            assert!(v[0].message.contains(words), "{}", v[0].message);
        }
        // Mask over the pad's edge hides that copper: only what shows through counts.
        expand(&mut p, -0.1);
        b.components[0].footprint.items = vec![p.clone(), line(-0.05)];
        assert!(kinds(&b).is_empty());
        // Altium names the pads of parts only, so a free pad is still measured to its opening.
        expand(&mut p, 0.1);
        b.components.clear();
        b.items = vec![p.into(), line(0.05).into()];
        assert_eq!(kinds(&b), vec![Kind::SilkToSolderMask]);
    }

    #[test]
    fn a_bare_via_and_no_tented_pad_is_an_opening_for_silk_to_mask() {
        let mut b = Board::default();
        let via = |open| item(1, None, pcb::Kind::Via(Via { at: pt(0, 0), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: pcb::ViaMask { open, expansion: None, protection: None } }));
        b.items = vec![via(Sides::default()).into(), silk(2, pt(mm(-1.0), 0), pt(mm(1.0), 0)).into()];
        assert!(kinds(&b).is_empty(), "a via is covered unless it says otherwise");
        for (open, found) in [(Sides { top: true, bottom: false }, 1), (Sides { top: false, bottom: true }, 0)] {
            b.items[0] = via(open).into();
            assert_eq!(kinds(&b).len(), found, "{open:?}");
        }
        let mut p = pad("1", pt(0, 0), mm(1.0), None);
        b.items[0] = p.clone().into();
        assert_eq!(kinds(&b), vec![Kind::SilkToSolderMask]);
        if let pcb::Kind::Pad(p) = &mut p.kind {
            p.expansion.tented.top = true;
        }
        b.items[0] = p.into();
        assert!(kinds(&b).is_empty());
    }

    #[test]
    fn silk_of_two_parts_too_close_is_flagged_only_under_a_rule() {
        let outline = |x: f64| silk(5, pt(mm(x), mm(-1.0)), pt(mm(x), mm(1.0)));
        let mut b = Board::default();
        // Each part's own strokes may cross; the parts' strokes 0.2 mm apart edge to edge.
        b.components.push(part("U1", pt(0, 0), vec![outline(0.0), silk(6, pt(mm(-0.5), 0), pt(mm(-0.1), 0))]).into());
        b.components.push(part("U2", pt(mm(0.35), 0), vec![outline(0.0)]).into());
        assert!(kinds(&b).is_empty(), "Altium default silk to silk gap is 0, so strokes 0.2 mm apart are fine");
        b.rules.push(rule(RuleKind::SilkToSilkClearance, "SILKTOSILKCLEARANCE", mm(0.254)));
        let v = check(&b);
        assert_eq!(v.iter().map(|v| v.kind).collect::<Vec<_>>(), vec![Kind::SilkToSilk]);
        assert!(v[0].message.contains("0.200 mm apart"), "{}", v[0].message);
        b.components[1].placement.at = pt(mm(0.45), 0);
        assert!(kinds(&b).is_empty());
    }

    #[test]
    fn silk_arcs_are_measured_to_within_the_clearance_slack() {
        let arc = item(1, None, pcb::Kind::Arc { layer: Layer::TopOverlay, arc: coppercraft_geom::Arc { centre: pt(0, 0), radius: mm(10.0), start: 0.0, sweep: 360.0 }, width: mm(0.1) });
        // Its edge is 1.5 um inside the 0.254 mm rule from the top of the arc.
        let line = item(2, None, pcb::Kind::Track { layer: Layer::TopOverlay, a: pt(mm(-5.0), mm(10.3525)), b: pt(mm(5.0), mm(10.3525)), width: mm(0.1) });
        let mut b = Board::default();
        b.components.push(part("U1", pt(0, 0), vec![arc]).into());
        b.components.push(part("U2", pt(0, 0), vec![line]).into());
        b.rules.push(rule(RuleKind::SilkToSilkClearance, "SILKTOSILKCLEARANCE", mm(0.254)));
        let v = check(&b);
        let silk: Vec<_> = v.iter().filter(|v| v.kind == Kind::SilkToSilk).collect();
        assert_eq!(silk.len(), 1, "{v:?}");
        assert!(silk[0].message.contains("apart"), "{}", silk[0].message);
    }

    #[test]
    fn a_scoped_mask_expansion_rule_sets_the_openings_of_its_pads() {
        // 0.3 mm pads at 0.8 mm pitch: a 0.4 mm web at the default 0.05 mm expansion.
        let mut b = Board::default();
        b.components.push(part("U1", pt(0, 0), vec![pad("1", pt(0, 0), mm(0.3), None), pad("2", pt(mm(0.8), 0), mm(0.3), None)]).into());
        b.rules.push(rule(RuleKind::MinimumSolderMaskSliver, "MINSOLDERMASKWIDTH", mm(0.254)));
        assert!(kinds(&b).is_empty());
        // A rule for U1's pads opens them 0.15 mm a side: a 0.2 mm web. One for another part does not.
        let mut wide = rule(RuleKind::SolderMaskExpansion, "EXPANSION", mm(0.15));
        wide.set_scope1("InComponent('U2')");
        b.rules.push(wide);
        assert!(kinds(&b).is_empty());
        b.rules[1].set_scope1("InComponent('U1')");
        let v = check(&b);
        assert_eq!(v.iter().map(|v| v.kind).collect::<Vec<_>>(), vec![Kind::MaskSliver]);
        assert!(v[0].message.contains("is 0.200 mm wide"), "{}", v[0].message);
    }

    #[test]
    fn thin_mask_webs_are_flagged_but_merged_openings_are_not() {
        // 0.3 mm pads at 0.5 mm pitch with 0.05 mm expansion leave a 0.1 mm web.
        let mut b = Board::default();
        b.components.push(part("U1", pt(0, 0), vec![pad("1", pt(0, 0), mm(0.3), None), pad("2", pt(mm(0.5), 0), mm(0.3), None)]).into());
        b.rules.push(rule(RuleKind::MinimumSolderMaskSliver, "MINSOLDERMASKWIDTH", mm(0.254)));
        let v = check(&b);
        assert_eq!(v.iter().map(|v| v.kind).collect::<Vec<_>>(), vec![Kind::MaskSliver]);
        assert!(v[0].message.contains("Pad U1-1 and Pad U1-2 is 0.100 mm wide"), "{}", v[0].message);
        b.rules[0] = rule(RuleKind::MinimumSolderMaskSliver, "MINSOLDERMASKWIDTH", mm(0.1));
        assert!(kinds(&b).is_empty());
        b.rules[0] = rule(RuleKind::MinimumSolderMaskSliver, "MINSOLDERMASKWIDTH", mm(0.254));
        b.components[0].footprint.items[1] = pad("2", pt(mm(0.35), 0), mm(0.3), None);
        assert!(kinds(&b).is_empty(), "openings that touch merge into one");
    }

    #[test]
    fn holes_too_close_are_flagged_unless_their_spans_miss() {
        let via = |id: u64, x: f64, from: Layer, to: Layer| item(id, None, pcb::Kind::Via(Via { at: pt(mm(x), 0), diameter: mm(0.6), hole: mm(0.3), from, to, mask: Default::default() }));
        let stack = LayerStack {
            layers: (0..4)
                .map(|i| StackLayer { name: format!("L{i}"), kind: StackKind::Signal, layer: Some(Layer::Copper(i)), thickness: 0, material: String::new(), dielectric_constant: None, ply: None, altium: None })
                .collect(),
        };
        let mut b = Board { stack, ..Default::default() };
        b.items = vec![via(1, 0.0, Layer::Copper(0), Layer::Copper(1)), via(2, 0.5, Layer::Copper(0), Layer::Copper(3))].into_iter().map(Into::into).collect();
        b.rules.push(rule(RuleKind::HoleToHoleClearance, "GAP", mm(0.254)));
        b.rules.push(rule(RuleKind::Clearance, "GAP", 0));
        let v = check(&b);
        assert_eq!(v.iter().map(|v| v.kind).collect::<Vec<_>>(), vec![Kind::HoleToHole]);
        assert!(v[0].message.contains("0.200 mm apart"), "{}", v[0].message);
        // A buried via under a top blind via is drilled separately.
        b.items[1] = via(2, 0.5, Layer::Copper(2), Layer::Copper(3)).into();
        assert!(kinds(&b).is_empty());
        b.items[1] = via(2, 0.6, Layer::Copper(0), Layer::Copper(3)).into();
        assert!(kinds(&b).is_empty());
    }

    /// Two parts that share a designator have holes with the same reference, but they are still
    /// two holes to compare.
    #[test]
    fn duplicate_part_designators_do_not_hide_a_hole_pair() {
        let mut b = Board::default();
        b.components.push(part("R?", pt(0, 0), vec![pad("1", pt(0, 0), mm(1.0), Some(mm(0.5)))]).into());
        b.components.push(part("R?", pt(mm(0.6), 0), vec![pad("1", pt(0, 0), mm(1.0), Some(mm(0.5)))]).into());
        let found: Vec<_> = check(&b).into_iter().filter(|v| v.kind == Kind::HoleToHole).collect();
        assert_eq!(found.len(), 1, "{found:?}");
    }

    #[test]
    fn hole_to_hole_and_mask_sliver_default_to_ten_mil_without_a_rule() {
        let mut b = Board::default();
        // Two plated holes 1.0 mm apart centre to centre, 0.8 mm drills: 0.2 mm wall, under 10 mil.
        b.components.push(part("J1", pt(0, 0), vec![pad("1", pt(0, 0), mm(0.6), Some(mm(0.8))), pad("2", pt(mm(1.0), 0), mm(0.6), Some(mm(0.8)))]).into());
        assert!(kinds(&b).contains(&Kind::HoleToHole), "{:?}", kinds(&b));
        // The default can be overridden: a rule of 0.1 mm lets the 0.2 mm wall pass.
        b.rules.push(rule(RuleKind::HoleToHoleClearance, "GAP", mm(0.1)));
        assert!(!kinds(&b).contains(&Kind::HoleToHole));
        let kinds_listed: Vec<_> = crate::effective_rules(&Board::default()).iter().map(|r| r.kind()).collect();
        for k in [RuleKind::HoleToHoleClearance, RuleKind::MinimumSolderMaskSliver, RuleKind::SilkToSolderMaskClearance, RuleKind::SilkToSilkClearance] {
            assert!(kinds_listed.contains(&k), "{k} has a default");
        }
    }

    #[test]
    fn a_track_end_reaching_nothing_is_an_antenna() {
        let mut b = Board { nets: vec![Net { name: "A".into() }], ..Default::default() };
        let mut p = pad("1", pt(0, 0), mm(1.0), None);
        if let pcb::Kind::Pad(x) = &mut p.kind {
            x.net = Some(NetId(0));
        }
        b.components.push(part("R1", pt(0, 0), vec![p.clone()]).into());
        b.components.push(part("R2", pt(mm(5.0), 0), vec![p]).into());
        let t = |id: u64, a: Point, b: Point| item(id, Some(NetId(0)), pcb::Kind::Track { layer: Layer::Copper(0), a, b, width: mm(0.25) });
        // Routed pad to pad through a corner, plus a stub off the corner.
        b.items = vec![t(1, pt(0, 0), pt(mm(2.5), mm(2.0))), t(2, pt(mm(2.5), mm(2.0)), pt(mm(5.0), 0)), t(3, pt(mm(2.5), mm(2.0)), pt(mm(2.5), mm(4.0)))].into_iter().map(Into::into).collect();
        assert!(kinds(&b).is_empty(), "no NetAntennae rule, no check");
        b.rules.push(rule(RuleKind::NetAntennae, "NETANTENNAETOLERANCE", 0));
        let v = check(&b);
        assert_eq!(v.iter().map(|v| v.kind).collect::<Vec<_>>(), vec![Kind::NetAntenna]);
        assert_eq!(v[0].items, vec![ItemRef::Item(Id(3))]);
        assert_eq!(v[0].at, pt(mm(2.5), mm(4.0)));
        b.items.pop();
        assert!(kinds(&b).is_empty());
        // An end whose cap falls short of the pad by less than the tolerance passes.
        b.items[1] = t(2, pt(mm(2.5), mm(2.0)), pt(mm(4.2), 0)).into();
        assert_eq!(kinds(&b), vec![Kind::Unrouted, Kind::NetAntenna]);
        b.rules[0] = rule(RuleKind::NetAntennae, "NETANTENNAETOLERANCE", mm(0.2));
        assert_eq!(kinds(&b), vec![Kind::Unrouted]);
    }

    #[test]
    fn parts_taller_than_the_height_rule_are_flagged() {
        let mut b = Board::default();
        let mut c = part("C1", pt(0, 0), vec![]);
        c.footprint.bodies.push(Body { model: None, layer: Layer::Mechanical(13), outline: vec![], standoff: 0, height: mm(12.0), params: vec![], placement: None, file: String::new(), origin: None });
        b.components.push(c.into());
        assert!(kinds(&b).is_empty(), "no Height rule, no check");
        let mut r = Rule::new(RuleKind::Height, "Tall", 1);
        r.set("MAXHEIGHT", coppercraft_rules::format_length(mm(10.0)));
        b.rules.push(r);
        let v = check(&b);
        assert_eq!(v.iter().map(|v| v.kind).collect::<Vec<_>>(), vec![Kind::Height]);
        assert!(v[0].message.contains("C1 is 12.000 mm tall, over the maximum 10mm"), "{}", v[0].message);
        b.rules[0].set("MAXHEIGHT", coppercraft_rules::format_length(mm(15.0)));
        assert!(kinds(&b).is_empty());
    }
}
