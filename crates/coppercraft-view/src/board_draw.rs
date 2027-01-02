//! Drawing a board: copper, pads, vias, drills and the net names on them.

use super::*;
use super::palette::Palette;

/// Every primitive on the board with its layer, footprints included, in board space.
pub(super) fn primitives(b: &pcb::Board, special: bool) -> Vec<Prim> {
    let flip = b.flip();
    let mut out: Vec<Prim> = vec![];
    for i in &b.items {
        out.push((layer_of(&i.kind), i.kind.clone(), i.net));
    }
    // Drill and layer stack tables, drawn from the board as the Gerber plots them.
    out.extend(coppercraft_gerber::table::board_kinds(b).into_iter().map(|k| (layer_of(&k), k, None)));
    for c in &b.components {
        out.extend(c.footprint.items.iter().map(|i| part_prim(c, i, flip, special)));
    }
    out
}

/// One primitive of a placed part's footprint.
pub(super) fn part_prim(c: &pcb::Component, i: &pcb::Item, flip: Flip, special: bool) -> Prim {
    let k = seen_kind(c, &i.kind, flip, special);
    let net = match &k {
        pcb::Kind::Pad(pad) => pad.net.or(i.net),
        _ => i.net,
    };
    (layer_of(&k), k, net)
}

/// What each of [`primitives`] belongs to, in the same order.
pub(super) fn owners(b: &pcb::Board, count: usize) -> Vec<Owner> {
    let parts: Vec<Owner> = b.components.iter().flat_map(|c| c.footprint.items.iter().map(|i| (c.id.0, i.id.0))).collect();
    let mut out: Vec<Owner> = b.items.iter().map(|i| (i.id.0, 0)).collect();
    // The tables come between the two and belong to nothing.
    out.resize(count.saturating_sub(parts.len()), (0, 0));
    out.extend(parts);
    out
}

/// Board-space bounds of a primitive, with its tessellation when it has one.
pub(super) fn bounds(k: &pcb::Kind, t: Option<&Tess>) -> coppercraft_model::geom::Rect {
    use coppercraft_model::geom::Rect;
    let at = |q: Point, d: Coord| Rect::new(q, q).inflate(d);
    let of = |pts: &[Point]| pts.iter().copied().collect::<Rect>();
    match k {
        pcb::Kind::Track { a, b, width, .. } => Rect::new(*a, *b).inflate(width / 2 + 1),
        pcb::Kind::Arc { width, .. } => of(t.map_or(&[][..], |t| &t.pts)).inflate(width / 2 + 1),
        pcb::Kind::Via(v) => at(v.at, v.diameter / 2 + 1),
        pcb::Kind::Pad(p) => {
            let reach = |size: Point| (size.x as f64).hypot(size.y as f64);
            let r = [Some(p.size), p.bottom.map(|b| b.1), p.mid.map(|m| m.1)].into_iter().flatten().map(reach).fold(0.0, f64::max);
            at(p.at, r as Coord / 2 + 1)
        }
        pcb::Kind::Fill { a, b, angle, .. } => of(&shape::fill_ring(*a, *b, *angle)),
        pcb::Kind::Region { polygon, .. } => of(&polygon.outline),
        pcb::Kind::Text(text) => t.map_or_else(|| text_box(text), |tess| {
            let r = of(&tess.pts);
            let r = if r.is_empty() { Rect::new(text.at, text.at) } else { r };
            r.inflate(text.stroke / 2 + 1)
        }),
        pcb::Kind::Pour(p) => of(&p.outline).union(t.map_or(Rect::EMPTY, |t| of(&t.pts))),
        pcb::Kind::Dimension(d) => d.bbox(),
    }
}

/// Draw the board, bottom layers first and the active layer on top, with what is `lit` as it is
/// and everything else dimmed.
pub fn board<'a>(p: &egui::Painter, xf: &Xf, b: &pcb::Board, layers: &[LayerLook], active: pcb::Layer, lit: impl Into<Lit<'a>>) {
    let mut cache = BoardCache::default();
    cache.update(0, b);
    painted(p, xf, &mut cache, b, &Looks::new(layers, active), lit.into());
}

/// How each layer of a board is drawn while `active` is worked on, and in what order.
pub(super) struct Looks<'a> {
    layers: &'a [LayerLook],
    pub palette: &'static Palette,
    pub active: pcb::Layer,
    pub order: Vec<pcb::Layer>,
    from_below: bool,
}

impl<'a> Looks<'a> {
    fn new(layers: &'a [LayerLook], active: pcb::Layer) -> Self {
        let order = paint_order(layers.iter().map(|l| l.layer).collect(), active);
        let from_below = bottom_side(active) || outer_copper(active, &order) == Some(true);
        Self { layers, palette: palette(), active, order, from_below }
    }

    fn of(&self, l: pcb::Layer) -> Option<&LayerLook> {
        self.layers.iter().find(|x| x.layer == l)
    }

    pub fn visible(&self, l: pcb::Layer) -> bool {
        self.of(l).is_none_or(|x| x.visible)
    }

    pub fn color(&self, l: pcb::Layer) -> Color32 {
        self.of(l).map_or(self.palette.metal(), |x| x.color)
    }

    fn dim(&self, l: pcb::Layer) -> f32 {
        self.of(l).map_or(1.0, |x| x.dim)
    }

    /// The layers drawn over the `n`th.
    pub fn later(&self, n: usize) -> Vec<pcb::Layer> {
        self.order[n + 1..].iter().copied().filter(|l| self.visible(*l)).collect()
    }

    /// What is on `l` is drawn in.
    pub fn inks(&self, l: pcb::Layer) -> gpu::Inks {
        // Bottom overlay, paste, mask and courtyards read dimmed through the board while working from the
        // top, as in Altium, so the far side's silk does not mix with top copper into a red ghost.
        let far = bottom_side(l) && !self.from_below;
        let (sheer, solid) = LayerLook::dimmed(self.color(l), self.dim(l) * if far { 0.35 } else { 1.0 }, self.palette.dim_ground(far));
        // Masks and paste lie over the copper of their side, which has to show through them.
        let over = matches!(l, pcb::Layer::TopSolder | pcb::Layer::BottomSolder | pcb::Layer::TopPaste | pcb::Layer::BottomPaste);
        let pour = self.palette.pour(self.dim(l) >= 1.0);
        // How strong a pour is says how far it is dimmed.
        gpu::Inks::new(if over { sheer } else { solid }, self.palette.metal(), (if pour.is_some() { self.color(l) } else { sheer }, pour))
    }

    /// Net names, to read on the copper they are written on, and how strong they are.
    pub fn label_ink(&self, l: pcb::Layer) -> (Color32, f32) {
        match l {
            pcb::Layer::MultiLayer => (self.palette.words_on(self.palette.metal()), 1.0),
            l => (self.palette.words_on(LayerLook::dimmed(self.color(l), self.dim(l), self.palette.dim_ground(false)).1), self.dim(l) * f32::from(self.color(l).a()) / 255.0),
        }
    }
}

/// [`board`] from a cache built from `b`: on the graphics card where the window has one
/// ([`gpu::install`]), else only the primitives inside the painter's clip rectangle are drawn.
pub fn board_cached<'a>(p: &egui::Painter, xf: &Xf, cache: &mut BoardCache, b: &pcb::Board, layers: &[LayerLook], active: pcb::Layer, lit: impl Into<Lit<'a>>) {
    let (looks, lit) = (Looks::new(layers, active), lit.into());
    cache.side = PadSide::of(b, Some(active));
    if !gpu::draw(p, xf, cache, b, &looks, lit) {
        painted(p, xf, cache, b, &looks, lit);
    }
}

/// [`board_cached`] with egui's painter.
fn painted(p: &egui::Painter, xf: &Xf, cache: &mut BoardCache, b: &pcb::Board, looks: &Looks, lit: Lit) {
    let palette = looks.palette;
    cache.side = PadSide::of(b, Some(looks.active));
    if !cache.edges.is_empty() {
        // Its cutouts are open: the workspace shows through them.
        p.add(cache.shape.mesh(xf, palette.board()));
        p.extend(cache.edges.iter().map(|e| closed_line(e.iter().map(|q| xf.p(*q)), Stroke::new(1.0, palette.edge()))));
    }
    let clip = p.clip_rect();
    let mut sink = Sink::new(p);
    let on_screen = cache.cull([xf.world(clip.left_top()), xf.world(clip.right_bottom())].into_iter().collect());
    let visible = |l: pcb::Layer| looks.visible(l);
    let show_holes = visible(pcb::Layer::MultiLayer);
    let bright = |i: usize| (i, lit.fade(cache.owners[i], cache.prims[i].2));
    let drawn = on_screen.iter().filter(|&&i| visible(cache.prims[i].0));
    let coarse = budget::heavy(cache.load).then(|| budget::Coarse::of(xf, drawn.map(|&i| (&cache.prims[i].1, cache.tess[i].as_ref(), cache.across[i])))).flatten();
    let label_ink = |l| looks.label_ink(l);
    for (n, &l) in looks.order.iter().enumerate() {
        if !visible(l) {
            continue;
        }
        let inks = looks.inks(l);
        let Some((_, indices)) = cache.layers.iter().find(|x| x.0 == l) else { continue };
        let pads_start = indices.partition_point(|&i| !matches!(cache.prims[i].1, pcb::Kind::Pad(_) | pcb::Kind::Via(_)));
        let (traces, pads) = indices.split_at(pads_start);
        sink.pour = inks.pour.1;
        let later = looks.later(n);
        for group in [traces, pads] {
            let shown = || group.iter().copied().filter(|&i| cache.shown[i]);
            for i in shown() {
                let (_, k, net) = &cache.prims[i];
                let a = opacity(k);
                let tess = cache.tess[i].as_ref();
                if a > 0.0 && !coarse.is_some_and(|d| d.leaves_out(xf, k, cache.across[i])) {
                    let c = if matches!(k, pcb::Kind::Pour(_)) { inks.pour.0 } else { inks.copper };
                    let (k, fade) = (cache.side.see(k), lit.fade(cache.owners[i], *net) * a);
                    match coarse {
                        Some(d) => d.prim(&mut sink, xf, &k, tess, c, fade),
                        None => prim(&mut sink, xf, &k, tess, c, fade),
                    }
                }
            }
            sink.flush(p);
            // Later layers and pads cover text just as they cover traces.
            let labels = shown().filter(|&i| !show_holes || drill(&cache.prims[i].1).is_none()).map(bright);
            net_labels(p, xf, b, cache, labels, &later, &label_ink);
        }
    }
    // 3D bodies as Altium draws them in 2D: each body's outline on its mechanical layer.
    if coarse.is_none() && SHOW_BODIES.load(std::sync::atomic::Ordering::Relaxed) {
        let flip = b.flip();
        for c in &b.components {
            let pl = c.placement.xf();
            for body in c.footprint.bodies.iter().filter(|x| x.outline.len() > 2) {
                let l = if pl.mirror { body.layer.other_side(flip) } else { body.layer };
                if visible(l) {
                    p.add(closed_line(body.outline.iter().map(|q| xf.p(pl.apply(*q))), Stroke::new(1.0, looks.color(l))));
                }
            }
        }
    }
    // Holes show through all display layers. The labels for drilled objects sit over their
    // holes, while the other labels stay attached to their own copper layers.
    if show_holes {
        let drilled = || on_screen.iter().copied().filter(|&i| {
            let (layer, kind, _) = &cache.prims[i];
            drill(kind).is_some() && visible(*layer) && opacity(kind) > 0.0 && !coarse.is_some_and(|d| d.leaves_out(xf, kind, cache.across[i]))
        });
        for i in drilled() {
            if let Some((at, diameter, slot)) = drill(&cache.prims[i].1) {
                sink.hole(xf, at, diameter, slot, palette.hole());
            }
        }
        sink.flush(p);
        net_labels(p, xf, b, cache, drilled().map(bright), &[], &label_ink);
    }
}

/// Where a hole is, how wide, and a slot's two ends.
pub(super) type Hole = (Point, Coord, Option<(Point, Point)>);

pub(super) fn drill(kind: &pcb::Kind) -> Option<Hole> {
    match kind {
        pcb::Kind::Via(v) => Some((v.at, v.hole, None)),
        pcb::Kind::Pad(pad) => {
            let h = pad.hole.as_ref()?;
            let slot = (coppercraft_shapes::slot_length(h) > h.diameter).then(|| coppercraft_shapes::hole_ends(pad.at, pad.angle, h));
            Some((pad.at, h.diameter, slot))
        }
        _ => None,
    }
}

/// Net names on copper, Altium style: pad number and net inside pads, the net along tracks and
/// inside vias, each only when it is big enough on screen to read. Each of `prims` (by its place in
/// `cache`) comes with how bright it is; the layers in `over` are drawn over them.
pub(super) fn net_labels(p: &egui::Painter, xf: &Xf, b: &pcb::Board, cache: &BoardCache, prims: impl Iterator<Item = (usize, f32)>, over: &[pcb::Layer], layer_ink: &dyn Fn(pcb::Layer) -> (Color32, f32)) {
    let on = |f: &std::sync::atomic::AtomicBool| f.load(std::sync::atomic::Ordering::Relaxed);
    let numbers = on(&SHOW_PAD_NUMBERS);
    let name = |n: Option<pcb::NetId>, k: &pcb::Kind| {
        let flag = match k {
            pcb::Kind::Pad(_) => &SHOW_PAD_NETS,
            pcb::Kind::Via(_) => &SHOW_VIA_NETS,
            _ => &SHOW_TRACK_NETS,
        };
        n.filter(|_| on(flag)).and_then(|n| b.net_name(n))
    };
    // Characters of the proportional font are about 0.6 of their height wide.
    let fit = |s: &str, room: f64| room / (s.chars().count().max(1) as f64 * 0.6);
    // The name of a track, its length on the board and the track's, when it is wide and long enough for one.
    let track = |i: usize| {
        let (_, k, net) = &cache.prims[i];
        let pcb::Kind::Track { a, b, width, .. } = k else { return None };
        let s = name(*net, k).filter(|s| !s.is_empty() && xf.len(*width) >= 9.0)?;
        let (label, length) = (s.chars().count() as f64 * 0.6 * track_names::height(*width), a.distance(*b));
        (length >= label * track_names::ROOM).then_some((s, label, length))
    };
    let prims: Vec<(usize, f32)> = prims.collect();
    cache.cover_tracks(prims.iter().map(|x| x.0).filter(|&i| track(i).is_some()));
    let mut written: Vec<track_names::Name> = vec![];
    for (i, bright) in prims {
        let (layer, k, net) = &cache.prims[i];
        let k = &*cache.side.see(k);
        if !matches!(k, pcb::Kind::Pad(_) | pcb::Kind::Via(_) | pcb::Kind::Track { .. }) {
            continue;
        }
        let (ink, strength) = layer_ink(*layer);
        let alpha = strength * opacity(k);
        if alpha == 0.0 {
            continue;
        }
        let col = ink.gamma_multiply(bright * alpha);
        match k {
            pcb::Kind::Pad(pad) => {
                let (long, short) = (pad.size.x.max(pad.size.y) as f64, pad.size.x.min(pad.size.y) as f64);
                if xf.len(short as Coord) < 12.0 {
                    continue;
                }
                // On a pad that is all hole the words stand in the hole, not on metal.
                let col = if pad.hole.as_ref().is_some_and(|h| h.diameter as f64 >= short) { palette().words_on(palette().hole()).gamma_multiply(bright * alpha) } else { col };
                let angle = upright(pad.angle + if pad.size.y > pad.size.x { 90.0 } else { 0.0 });
                let lines: Vec<&str> = [Some(pad.name.as_str()).filter(|s| numbers && !s.is_empty()), name(*net, k)].into_iter().flatten().collect();
                let n = lines.len() as f64;
                // A round pad holds its text in the square inside the circle.
                let room = if matches!(pad.shape, pcb::PadShape::Round) { 0.6 } else { 0.85 };
                // Capped, as Altium does, so a big pad (a mounting hole) gets small text in its
                // middle rather than letters as big as the pad.
                let size = lines.iter().map(|s| fit(s, long * room)).fold((short * room * 0.7 / n.max(1.0)).min(PAD_TEXT_MAX), f64::min);
                let mut middle = Some(pad.at);
                if over.contains(&pcb::Layer::MultiLayer) {
                    let widest = lines.iter().map(|s| s.chars().count()).max().unwrap_or(0) as f64 * 0.6 * size;
                    middle = cache.pad_spot(i, pad.at, angle, (long * room, short * room), (widest, n * size * 1.1));
                }
                let Some(middle) = middle else { continue };
                for (i, s) in lines.iter().enumerate() {
                    let at = Point::polar(middle, (((n - 1.0) / 2.0 - i as f64) * size * 1.1) as Coord, angle + 90.0);
                    text(p, xf, at, s, size as Coord, Align2::CENTER_CENTER, angle, col);
                }
            }
            pcb::Kind::Via(v) if xf.len(v.diameter) >= 16.0 => {
                if let Some(s) = name(*net, k) {
                    let size = fit(s, v.diameter as f64 * 0.7).min(v.diameter as f64 * 0.4);
                    text(p, xf, v.at, s, size as Coord, Align2::CENTER_CENTER, 0.0, col);
                }
            }
            pcb::Kind::Track { a, b: e, width, .. } => {
                let Some((s, label, length)) = track(i) else { continue };
                let size = track_names::height(*width);
                let angle = upright(((e.y - a.y) as f64).atan2((e.x - a.x) as f64).to_degrees());
                let half = vec2(xf.len(label as Coord), xf.len(size as Coord)) / 2.0;
                let view = track_names::in_view(xf, *a, *e, p.clip_rect());
                let [clear, free] = cache.free_spans(i, over).map(|free| track_names::places(&free, label, view));
                let (places, mut left) = if clear.0.is_empty() { free } else { clear };
                for along in places {
                    let t = along / length;
                    let at = Point { x: a.x + ((e.x - a.x) as f64 * t) as Coord, y: a.y + ((e.y - a.y) as f64 * t) as Coord };
                    let name = track_names::Name { at: xf.p(at), along: egui::Vec2::angled(-(angle as f32).to_radians()), half };
                    if left > 0 && !written.iter().any(|w| w.meets(&name)) {
                        text(p, xf, at, s, size as Coord, Align2::CENTER_CENTER, angle, col);
                        written.push(name);
                        left -= 1;
                    }
                }
            }
            _ => {}
        }
    }
}

/// The fill of poured copper drawn in `c`: as see-through as the colour set has it (`pour`), else
/// opaque and a little darker than the tracks.
pub(super) fn pour_fill(pour: Option<f32>, c: Color32) -> Color32 {
    let [r, g, b, _] = c.gamma_multiply(0.75).to_array();
    pour.map_or(Color32::from_rgba_premultiplied(r, g, b, c.a()), |strength| c.gamma_multiply(strength))
}

impl Sink {
    /// Shapes in a group: enough that a group is worth a thread, few enough to spread a view.
    const GROUP: usize = 1024;

    pub(super) fn new(p: &egui::Painter) -> Self {
        Self::over(p.clip_rect())
    }

    pub(super) fn over(clip: egui::Rect) -> Self {
        let palette = palette();
        Self { shapes: vec![], mesh: Default::default(), clip, metal: palette.metal(), pour: palette.pour(true) }
    }

    pub(super) fn pour_fill(&self, c: Color32) -> Color32 {
        pour_fill(self.pour, c)
    }

    fn clip_rect(&self) -> egui::Rect {
        self.clip
    }

    /// End the mesh being gathered: what comes next is drawn over it.
    pub(super) fn close(&mut self) {
        if !self.mesh.is_empty() {
            self.shapes.push(Shape::mesh(std::mem::take(&mut self.mesh)));
        }
    }

    fn add(&mut self, s: impl Into<Shape>) {
        self.close();
        self.shapes.push(s.into());
    }

    fn extend(&mut self, s: impl IntoIterator<Item = Shape>) {
        self.close();
        self.shapes.extend(s);
    }

    fn line_segment(&mut self, points: [Pos2; 2], stroke: Stroke) {
        self.add(Shape::LineSegment { points, stroke });
    }

    pub(super) fn circle_filled(&mut self, centre: Pos2, radius: f32, fill: Color32) {
        self.add(Shape::circle_filled(centre, radius, fill));
    }

    /// A drilled hole: round, or a slot along its end points.
    pub(super) fn hole(&mut self, xf: &Xf, at: Point, dia: Coord, slot: Option<(Point, Point)>, fill: Color32) {
        if let Some((a, b)) = slot {
            let (a, b) = (xf.p(a), xf.p(b));
            let w = xf.len(dia);
            self.line_segment([a, b], Stroke::new(w, fill));
            self.circle_filled(a, w / 2.0, fill);
            self.circle_filled(b, w / 2.0, fill);
        } else {
            self.circle_filled(xf.p(at), xf.len(dia / 2), fill);
        }
    }

    fn rect_filled(&mut self, rect: egui::Rect, radius: f32, fill: Color32) {
        self.add(egui::epaint::RectShape::filled(rect, radius, fill));
    }

    /// A fill: `tess` when the caller kept one, or else what `make` builds. Only the part in view
    /// (and a little around it) is drawn.
    pub(super) fn mesh(&mut self, xf: &Xf, c: Color32, tess: Option<&Tess>, make: impl FnOnce() -> Tess) {
        let view: coppercraft_model::geom::Rect = [self.clip.left_top(), self.clip.right_bottom()].into_iter().map(|q| xf.world(q)).collect();
        let view = view.inflate((2.0 / xf.zoom * NM_PER_MIL) as Coord + 1);
        let own;
        let tess = match tess {
            Some(t) => t,
            None => {
                own = make();
                &own
            }
        };
        tess.fill(&mut self.mesh, xf, c, pt(0, 0), Some(&view));
    }

    /// Hand what was drawn so far to the painter, under whatever it draws next.
    pub(super) fn flush(&mut self, p: &egui::Painter) {
        self.close();
        let mut group = vec![];
        let send = |group: &mut Vec<Shape>| {
            if !group.is_empty() {
                p.add(Shape::Vec(std::mem::take(group)));
            }
        };
        for s in self.shapes.drain(..) {
            // A big mesh goes as it is: in a group it would be copied once more.
            if matches!(&s, Shape::Mesh(m) if m.vertices.len() > Self::GROUP) {
                send(&mut group);
                p.add(s);
                continue;
            }
            group.push(s);
            if group.len() == Self::GROUP {
                send(&mut group);
            }
        }
        send(&mut group);
    }
}

/// Draw a board text the way the board itself draws it: the Gerber's own strokes or outlines, so
/// mirrored, turned and upside-down text looks the same in a preview and on the board.
pub fn board_text(p: &egui::Painter, xf: &Xf, t: &pcb::Text, color: Color32) {
    let mut sink = Sink::new(p);
    text_prim(&mut sink, xf, t, None, color);
    sink.flush(p);
}

fn text_prim(p: &mut Sink, xf: &Xf, t: &pcb::Text, tess: Option<&Tess>, c: Color32) {
    if xf.len(t.height) < 2.0 {
        return;
    }
    // TrueType text fills the outlines the Gerber plots as regions.
    if !t.font.is_stroke() {
        p.mesh(xf, c, tess, || Tess::polygons(&coppercraft_gerber::font::board_outline(t)));
        return;
    }
    // The stroke font the Gerber plots, so bottom text shows mirrored and every text sits
    // where the fab will print it. Round ends, as the plotter's round aperture draws them: butt
    // ends leave notches and corner spikes where the strokes of a curve meet.
    let stroke = Stroke::new(xf.len(t.stroke).max(1.0), c);
    let mut last = None;
    let mut draw = |a, b| {
        let (a, b) = (xf.p(a), xf.p(b));
        p.line_segment([a, b], stroke);
        for q in [a, b].into_iter().filter(|q| last != Some(*q)) {
            p.circle_filled(q, stroke.width / 2.0, c);
        }
        last = Some(b);
    };
    if let Some(tess) = tess {
        for pair in tess.pts.chunks_exact(2) {
            draw(pair[0], pair[1]);
        }
    } else {
        for (a, b) in coppercraft_gerber::font::board_text(t) {
            draw(a, b);
        }
    }
}

pub(super) fn prim(p: &mut Sink, xf: &Xf, k: &pcb::Kind, tess: Option<&Tess>, c: Color32, fade: f32) {
    let (c, metal) = (c.gamma_multiply(fade), p.metal.gamma_multiply(fade));
    match k {
        pcb::Kind::Track { a, b, width, .. } => {
            let w = xf.len(*width).max(1.0);
            p.line_segment([xf.p(*a), xf.p(*b)], Stroke::new(w, c));
            p.circle_filled(xf.p(*a), w / 2.0, c);
            p.circle_filled(xf.p(*b), w / 2.0, c);
        }
        pcb::Kind::Arc { arc, width, .. } => {
            let pts = match tess {
                Some(t) => t.pts.iter().map(|q| xf.p(*q)).collect(),
                None => arc.flatten(2_540).into_iter().map(|q| xf.p(q)).collect(),
            };
            p.add(Shape::line(pts, Stroke::new(xf.len(*width).max(1.0), c)));
        }
        pcb::Kind::Via(v) => {
            p.circle_filled(xf.p(v.at), xf.len(v.diameter / 2), metal);
        }
        pcb::Kind::Pad(pad) => draw_pad(p, xf, pad, c, metal),
        pcb::Kind::Fill { a, b, angle, .. } => {
            let ring = shape::fill_ring(*a, *b, *angle);
            // Square to the sheet it stays a rectangle, which egui draws crisper.
            if angle.rem_euclid(90.0) == 0.0 {
                let r: coppercraft_model::geom::Rect = ring.into_iter().collect();
                p.rect_filled(egui::Rect::from_two_pos(xf.p(r.min), xf.p(r.max)), 0.0, c);
            } else {
                p.add(Shape::convex_polygon(ring.into_iter().map(|q| xf.p(q)).collect(), c, Stroke::NONE));
            }
        }
        pcb::Kind::Region { polygon, kind, .. } if coppercraft_render::is_copper_region(*kind) => {
            p.mesh(xf, c, tess, || Tess::polygons([polygon]));
        }
        // No copper here: the edge and a light hatch, so copper, pads and names under it show.
        pcb::Kind::Region { polygon, .. } => {
            for ring in std::iter::once(&polygon.outline).chain(&polygon.holes) {
                p.add(closed_line(ring.iter().map(|q| xf.p(*q)), Stroke::new(1.0, c)));
            }
            // Zoomed far out the lines would run together into a fill: the edge is enough.
            if xf.len(coppercraft_render::hatch_pitch(polygon)) >= 4.0 {
                let own;
                let pts = match tess {
                    Some(t) => &t.pts,
                    None => {
                        own = coppercraft_render::hatch(polygon);
                        &own
                    }
                };
                let stroke = Stroke::new(1.0, c.gamma_multiply(f32::from(coppercraft_render::HATCH_ALPHA) / 255.0));
                let clip = p.clip_rect();
                p.extend(pts.chunks_exact(2).filter_map(|l| {
                    let (a, b) = (xf.p(l[0]), xf.p(l[1]));
                    clip.intersects(egui::Rect::from_two_pos(a, b)).then(|| Shape::line_segment([a, b], stroke))
                }));
            }
        }
        pcb::Kind::Text(t) => text_prim(p, xf, t, tess, c),
        pcb::Kind::Pour(pour) => {
            // The poured copper, with its clearance cutouts, a little darker than tracks so the
            // tracks and pads on top still read. Darkening the RGB keeps the layer's opacity.
            // Then draw the original outline, dashed.
            let fill = p.pour_fill(c);
            let c = p.pour.map_or(c, |strength| c.gamma_multiply(strength.max(0.4)));
            p.mesh(xf, fill, tess, || Tess::polygons(&pour.fill));
            let mut pts: Vec<Pos2> = pour.outline.iter().map(|q| xf.p(*q)).collect();
            if let Some(&first) = pts.first() {
                pts.push(first);
                p.extend(dashes(p.clip_rect(), &pts, Stroke::new(1.0, c), 6.0, 4.0));
            }
        }
        // Faded already: draw its lines, arrows and text at full strength of that colour.
        pcb::Kind::Dimension(d) => d.shapes().iter().for_each(|s| prim(p, xf, s, None, c, 1.0)),
    }
}

fn draw_pad(p: &mut Sink, xf: &Xf, pad: &pcb::Pad, c: Color32, metal: Color32) {
    let col = if pad.layer == pcb::Layer::MultiLayer { metal } else { c };
    let (hw, hh) = (xf.len(pad.size.x) / 2.0, xf.len(pad.size.y) / 2.0);
    let centre = xf.p(pad.at);
    match pad.shape {
        pcb::PadShape::Round if pad.size.x == pad.size.y => {
            p.circle_filled(centre, hw, col);
        }
        pcb::PadShape::Round => {
            // An oblong: a stroke with round caps.
            let (along, r) = if hw > hh { (hw - hh, hh) } else { (hh - hw, hw) };
            let d = if hw > hh { vec2(along, 0.0) } else { vec2(0.0, along) };
            let d = egui::emath::Rot2::from_angle(-(pad.angle as f32).to_radians()) * d;
            p.line_segment([centre - d, centre + d], Stroke::new(r * 2.0, col));
            p.circle_filled(centre - d, r, col);
            p.circle_filled(centre + d, r, col);
        }
        shape @ (pcb::PadShape::Rect | pcb::PadShape::RoundRect(_)) if (pad.angle.rem_euclid(90.0)).abs() < 1e-6 => {
            let radius = match shape {
                pcb::PadShape::RoundRect(pct) => hw.min(hh) * pct as f32 / 100.0,
                _ => 0.0,
            };
            let swap = (pad.angle.rem_euclid(180.0) - 90.0).abs() < 1e-6;
            let (w, h) = if swap { (hh, hw) } else { (hw, hh) };
            p.rect_filled(egui::Rect::from_center_size(centre, vec2(w * 2.0, h * 2.0)), radius, col);
        }
        shape => {
            let pts = coppercraft_render::pad_outline(pad.at, pad.angle, shape, pad.size);
            p.add(Shape::convex_polygon(pts.into_iter().map(|q| xf.p(q)).collect(), col, Stroke::NONE));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad_scene(shape: pcb::PadShape, angle: f64) -> Vec<Shape> {
        let mm = 1_000_000;
        let pad = pcb::Kind::Pad(pcb::Pad {
            name: "1".into(), at: pt(0, 0), angle, layer: pcb::Layer::Copper(0), shape, size: pt(4 * mm, 2 * mm),
            bottom: None, mid: None, expansion: Default::default(), hole: None, net: None,
        });
        let xf = Xf { screen: Pos2::new(200.0, 200.0), centre: Pos2::ZERO, zoom: 1.0 };
        scene(|p| {
            let mut sink = Sink::new(p);
            prim(&mut sink, &xf, &pad, None, Color32::WHITE, 1.0);
            sink.flush(p);
        })
    }

    #[test]
    fn a_pad_is_culled_by_the_size_of_its_largest_side() {
        let mm = 1_000_000;
        let pad = |bottom, mid| pcb::Kind::Pad(pcb::Pad {
            name: "1".into(), at: pt(0, 0), angle: 45.0, layer: pcb::Layer::MultiLayer,
            shape: pcb::PadShape::Rect, size: pt(mm, mm),
            bottom, mid, expansion: Default::default(), hole: None, net: None,
        });
        for kind in [pad(Some((pcb::PadShape::Rect, pt(4 * mm, 4 * mm))), None), pad(None, Some((pcb::PadShape::Rect, pt(4 * mm, 4 * mm))))] {
            let b = pcb::Board { items: vec![pcb::Item { id: coppercraft_model::Id(1), origin: None, net: None, kind }].into_iter().map(Into::into).collect(), ..Default::default() };
            let mut cache = BoardCache::default();
            cache.update(1, &b);
            let view = coppercraft_model::geom::Rect::new(pt(1_800_000, 0), pt(1_900_000, 100_000));
            assert_eq!(cache.cull(view), vec![0], "the larger side is in view");
        }
    }

    #[test]
    fn octagonal_pads_are_drawn_as_octagons() {
        for angle in [0.0, 45.0] {
            let drawn = pad_scene(pcb::PadShape::Octagon, angle);
            let [Shape::Path(path)] = &drawn[..] else { panic!("{angle}: {drawn:?}") };
            assert_eq!(path.points.len(), 8, "{angle}: an octagon has eight corners");
        }
    }

    #[test]
    fn a_slotted_hole_is_drawn_as_a_long_hole() {
        let mm = 1_000_000;
        let pad = pcb::Kind::Pad(pcb::Pad {
            name: "1".into(), at: pt(0, 0), angle: 0.0, layer: pcb::Layer::MultiLayer, shape: pcb::PadShape::Round,
            size: pt(3 * mm, mm), bottom: None, mid: None, expansion: Default::default(),
            hole: Some(pcb::Hole { diameter: mm / 2, slot: Some(2 * mm), plated: true }), net: None,
        });
        let b = pcb::Board { items: vec![pcb::Item { id: coppercraft_model::Id(1), origin: None, net: None, kind: pad }].into_iter().map(Into::into).collect(), ..Default::default() };
        let xf = Xf { screen: Pos2::new(400.0, 400.0), centre: Pos2::ZERO, zoom: 1.0 };
        let looks = [LayerLook::new(pcb::Layer::MultiLayer, rgb(0xC0C0C0), true)];
        let shapes = scene(|p| board(p, &xf, &b, &looks, pcb::Layer::Copper(0), None));
        let hole = palette().hole();
        let lines: Vec<_> = shapes.iter().filter_map(|s| match s {
            Shape::LineSegment { points, stroke } if stroke.color == hole => Some((points[0], points[1], stroke.width)),
            _ => None,
        }).collect();
        assert_eq!(lines.len(), 1, "the slot has one long line, not just a circle");
        let (a, e, w) = lines[0];
        assert_eq!(a.y, e.y, "the slot runs along its pad's X axis");
        assert!((a.distance(e) - xf.len(2 * mm - mm / 2)).abs() < 0.01);
        assert!((w - xf.len(mm / 2)).abs() < 0.01);
        assert_eq!(shapes.iter().filter(|s| matches!(s, Shape::Circle(c) if c.fill == hole)).count(), 2, "round ends");
    }

    #[test]
    fn rotated_round_rect_pads_keep_their_rounded_corners() {
        let drawn = pad_scene(pcb::PadShape::RoundRect(25), 45.0);
        let [Shape::Path(path)] = &drawn[..] else { panic!("{drawn:?}") };
        assert!(path.points.len() > 4, "a rotated rounded rectangle is more than its four corners: {}", path.points.len());
    }
}
